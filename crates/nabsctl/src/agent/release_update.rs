//! The whole-stack update to the newest release, as one fixed sequence: backup, fast-forward
//! the platform checkout to the release tag, fetch the matching nabsctl, `nabsctl update`
//! (which waits for health). On failure the previous checkout and images come back.

use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{Agent, Change, Operation, Reason, Record, record, unix_ms};
use crate::{
    backup,
    docker::free_bytes,
    release, requirements,
    stack::{
        self, IMAGES, Selection, Stack, StackError,
        maintenance::{Step, Update},
    },
};

const NABSCTL_URL: &str =
    "https://github.com/notbs-org/platform/releases/download/nabsctl-latest/nabsctl";
/// Free space the backup and the new images need at least.
const MIN_FREE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const UPDATE_TIMEOUT: Duration = Duration::from_secs(45 * 60);
const DOWNLOAD_TIMEOUT: &str = "300";
/// `history` names whole-stack operations with this service ID.
pub(super) const STACK: &str = "stack";

/// What an update to `to` would change, for the confirmation.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct Plan {
    from: Option<String>,
    to: String,
    /// Images whose reference changes.
    images: Vec<&'static str>,
    /// compose.yaml or files under infrastructure/ change.
    configuration_changed: bool,
    /// nabsctl itself changes.
    nabsctl_changed: bool,
}

/// What `nabsctl release install` did.
#[derive(Debug, Serialize)]
pub struct Installed {
    pub state: &'static str,
    pub release: Option<String>,
}

/// The newest release and what it brings, for `nabsctl release check`.
#[derive(Debug, Serialize)]
pub struct Available {
    pub installed: Option<String>,
    pub latest: String,
    pub update_available: bool,
    pub whats_new: Vec<release::Notes>,
}

/// Look for a newer release; changes nothing but the checkout's knowledge of the releases.
pub fn check(root: &Path, platform: &Path) -> Result<Available, StackError> {
    let stack = Stack::open(root, platform)?;
    let installed = stack.selection()?.release;
    let latest = release::fetch_latest(&stack.platform).ok_or(StackError::ReleaseUnavailable)?;
    let update_available = release::newer(&latest, installed.as_deref());
    Ok(Available {
        whats_new: if update_available {
            release::notes(&stack.platform, installed.as_deref(), Some(&latest))
                .into_iter()
                .filter(|notes| Some(&notes.release) != installed.as_ref())
                .collect()
        } else {
            Vec::new()
        },
        installed,
        latest,
        update_available,
    })
}

/// The update that the admin panel offers, started by the operator on the host: the same
/// fixed sequence with backup and rollback. The administrator stands for it in the history.
pub fn install(root: &Path, platform: &Path) -> Result<Installed, StackError> {
    let available = check(root, platform)?;
    if !available.update_available {
        return Ok(Installed {
            state: "current",
            release: available.installed,
        });
    }
    let stack = Stack::open(root, platform)?;
    let agent = Agent {
        root: root.to_path_buf(),
        platform: stack.platform.clone(),
        latest: Arc::new(Mutex::new(Some(available.latest.clone()))),
        restart: Cell::new(false),
    };
    let failed = |code, message| Err(StackError::ReleaseUpdate(code, message));
    match agent.update_release(
        stack.administrator(),
        stack.deployment_id,
        &available.latest,
    ) {
        Reason::UpdateVerified => Ok(Installed {
            state: "updated",
            release: Some(available.latest),
        }),
        Reason::InsufficientSpace => failed(
            "insufficient_space",
            "too little free disk space for the backup and the new images; nothing was changed",
        ),
        Reason::RolledBack => failed(
            "update_rolled_back",
            "the new release did not start; the previous one runs again",
        ),
        Reason::RecoveryRequired => failed(
            "recovery_required",
            "the update failed and the previous release did not start either; check nabsctl status and the backup",
        ),
        _ => failed(
            "update_not_started",
            "the update stopped during preparation: another operation is running, the backup failed or the platform checkout has local changes",
        ),
    }
}

impl Agent {
    /// The release is the newest one the agent found itself, newer than the installed one.
    fn target(&self, deployment_id: Uuid, wanted: &str) -> Result<(Stack, Selection), Reason> {
        let (stack, selection) = self.open()?;
        if deployment_id != stack.deployment_id {
            return Err(Reason::TargetDenied);
        }
        if selection.build {
            return Err(Reason::TargetDenied);
        }
        let latest = self.latest.lock().ok().and_then(|latest| latest.clone());
        match latest {
            Some(latest)
                if latest == wanted && release::newer(&latest, selection.release.as_deref()) =>
            {
                Ok((stack, selection))
            }
            _ => Err(Reason::NoChange),
        }
    }

    pub(super) fn release_plan(&self, deployment_id: Uuid, wanted: &str) -> Result<Plan, Reason> {
        let (stack, selection) = self.target(deployment_id, wanted)?;
        let lock = release::lock_text(&stack.platform, wanted)
            .and_then(|text| stack::parse_lock(&text).ok())
            .ok_or(Reason::HostUnavailable)?;
        let images = IMAGES
            .iter()
            .map(|(name, _, _)| *name)
            .filter(|name| {
                lock.get(name).cloned().flatten().as_ref()
                    != selection.images.get(&stack::variable(name))
            })
            .collect();
        let changed = git(
            &stack.platform,
            &[
                "diff",
                "--name-only",
                "HEAD",
                &format!("refs/tags/{wanted}"),
            ],
        )
        .ok_or(Reason::HostUnavailable)?;
        let changed: Vec<&str> = changed.lines().collect();
        Ok(Plan {
            from: selection.release,
            to: wanted.to_owned(),
            images,
            configuration_changed: changed
                .iter()
                .any(|path| path.starts_with("compose") || path.starts_with("infrastructure/")),
            nabsctl_changed: changed.iter().any(|path| path.starts_with("crates/")),
        })
    }

    /// Runs the fixed sequence; the reply follows its outcome. After a verified update the
    /// agent exits so that its service manager starts the new nabsctl.
    pub(super) fn update_release(
        &self,
        actor_id: Uuid,
        deployment_id: Uuid,
        wanted: &str,
    ) -> Reason {
        let (stack, selection) = match self.target(deployment_id, wanted) {
            Ok(target) => target,
            Err(reason) => return reason,
        };
        if free_bytes(&stack.dir).is_none_or(|free| free < MIN_FREE_BYTES) {
            return Reason::InsufficientSpace;
        }
        if !requirements::available("curl") {
            eprintln!(
                "nabsctl: curl is not installed; the update downloads the new nabsctl with it"
            );
            return Reason::HostUnavailable;
        }
        let Ok(hold) = Update::begin(
            &stack,
            actor_id.to_string(),
            &[Step::Backup, Step::Download, Step::Services],
        ) else {
            return Reason::HostUnavailable;
        };
        let mut reason = self.run_update(&stack, wanted, &hold);
        let failure = match reason {
            // The previous release runs and has passed its health check.
            Reason::UpdateVerified | Reason::RolledBack => None,
            Reason::RecoveryRequired => Some(
                "Update failed. Recovery required. / Update fehlgeschlagen. Wiederherstellung erforderlich.",
            ),
            // Nothing was changed. The services run again unless the backup could not start them.
            _ if stack::health(&self.root, &stack.platform)
                .is_ok_and(|health| health.condition == stack::Condition::Running) =>
            {
                None
            }
            _ => Some(
                "Update stopped during preparation. / Update bei der Vorbereitung abgebrochen.",
            ),
        };
        if hold.finish(failure).is_err() {
            reason = Reason::RecoveryRequired;
        }
        super::log(json_event(
            actor_id,
            selection.release.as_deref(),
            wanted,
            reason,
        ));
        if let Ok(at_unix_ms) = unix_ms() {
            record(
                &stack,
                Record {
                    at_unix_ms,
                    actor_id,
                    service_id: STACK.to_owned(),
                    operation: Operation::ReleaseUpdate,
                    change: selection.release.map(|from| Change {
                        from,
                        to: wanted.to_owned(),
                    }),
                    outcome: reason,
                },
            );
        }
        if reason == Reason::UpdateVerified {
            self.restart.set(true);
        }
        reason
    }

    fn run_update(&self, stack: &Stack, wanted: &str, hold: &Update) -> Reason {
        let platform = &stack.platform;
        if backup::create(&self.root, platform).is_err() {
            return Reason::HostUnavailable;
        }
        hold.step(Step::Download);
        let Some(previous) = git(platform, &["rev-parse", "HEAD"]) else {
            return Reason::HostUnavailable;
        };
        let previous = previous.trim().to_owned();
        // The download may replace the file this process was started from, so keep a copy of
        // it for the way back.
        let Some(own) = keep_running_nabsctl(&stack.dir) else {
            return Reason::HostUnavailable;
        };
        // Nothing has changed if the checkout cannot fast-forward (local commits or edits).
        if git(
            platform,
            &[
                "merge",
                "--ff-only",
                "--quiet",
                &format!("refs/tags/{wanted}"),
            ],
        )
        .is_none()
        {
            return Reason::HostUnavailable;
        }
        let updated = download_nabsctl(&stack.dir)
            .is_some_and(|nabsctl| nabsctl_update(&nabsctl, &self.root, platform))
            && release::checkout(platform).as_deref() == Some(wanted);
        if updated {
            return Reason::UpdateVerified;
        }
        hold.rollback();
        let restored = git(platform, &["reset", "--keep", "--quiet", &previous]).is_some()
            && nabsctl_update(&own, &self.root, platform);
        if restored {
            Reason::RolledBack
        } else {
            Reason::RecoveryRequired
        }
    }
}

fn json_event(actor: Uuid, from: Option<&str>, to: &str, outcome: Reason) -> serde_json::Value {
    serde_json::json!({
        "event": "release_update",
        "actor_id": actor,
        "from": from,
        "to": to,
        "outcome": outcome,
    })
}

fn git(platform: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(platform)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8(output.stdout).ok())
        .flatten()
}

fn keep_running_nabsctl(dir: &Path) -> Option<PathBuf> {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).ok()?;
    let copy = bin.join("nabsctl.previous");
    // Not through the open file of an earlier copy, which could still run.
    let _ = fs::remove_file(&copy);
    fs::copy(std::env::current_exe().ok()?, &copy).ok()?;
    Some(copy)
}

/// The nabsctl published with platform main, checked against its published SHA-256.
fn download_nabsctl(dir: &Path) -> Option<PathBuf> {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).ok()?;
    let fetch = |url: &str| {
        Command::new("curl")
            .args([
                "-fsSL",
                "--proto",
                "=https",
                "--max-time",
                DOWNLOAD_TIMEOUT,
                url,
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::inherit())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| output.stdout)
    };
    let binary = fetch(NABSCTL_URL)?;
    let expected = String::from_utf8(fetch(&format!("{NABSCTL_URL}.sha256"))?).ok()?;
    let digest: String = Sha256::digest(&binary)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if expected.split_whitespace().next() != Some(digest.as_str()) {
        return None;
    }
    let path = bin.join("nabsctl");
    let pending = tempfile::NamedTempFile::new_in(&bin).ok()?;
    fs::write(pending.path(), binary).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(pending.path(), fs::Permissions::from_mode(0o755)).ok()?;
    }
    pending.persist(&path).ok()?;
    Some(path)
}

fn nabsctl_update(nabsctl: &Path, root: &Path, platform: &Path) -> bool {
    let mut command = Command::new(nabsctl);
    command
        .env("NABSCTL_AGENT_UPDATE", "1")
        .arg("--root")
        .arg(root)
        .arg("--platform-dir")
        .arg(platform)
        .arg("update");
    stack::run(command, "update", UPDATE_TIMEOUT).is_ok()
}
