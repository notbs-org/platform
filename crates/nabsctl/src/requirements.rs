//! `nabsctl doctor --new-installation`: what a host still lacks for a new installation and
//! which installations it already has, for people and for the desktop launcher.

use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde::Serialize;

use crate::{
    docker::{self, ProbeError},
    stack::KEYCLOAK_ADMIN_PORT,
};

const DOCKER_SOCKET: &str = "/var/run/docker.sock";

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub code: &'static str,
    pub message: String,
    /// The installation cannot work; otherwise it is a recommendation.
    pub blocking: bool,
    /// The port that is taken.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

/// An installation this host already has.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Installation {
    pub project: String,
    /// Its platform directory; unknown while its containers are removed.
    pub directory: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub ready: bool,
    pub problems: Vec<Problem>,
    pub installations: Vec<Installation>,
}

/// Check this host for a new installation on `port`.
pub fn check(port: u16) -> Report {
    let mut problems = Vec::new();
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        problems.push(blocking(
            "unsupported_system",
            "the images need Linux on an x86-64 processor".into(),
        ));
    }
    let docker = docker::probe_local();
    if let Err(error) = &docker {
        problems.push(docker_problem(error, daemon_refuses_this_user()));
    }
    if !available("git") {
        problems.push(blocking(
            "git_missing",
            "Git is not installed; nabsctl fetches releases with it".into(),
        ));
    }
    if !available("curl") {
        problems.push(blocking(
            "curl_missing",
            "curl is not installed; updates download the new nabsctl with it".into(),
        ));
    }
    let listening: String = ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .filter_map(|path| fs::read_to_string(path).ok())
        .collect();
    for port in [port, KEYCLOAK_ADMIN_PORT] {
        if in_use(&listening, port) {
            problems.push(Problem {
                port: Some(port),
                ..blocking(
                    "port_in_use",
                    format!("another program already uses port {port}"),
                )
            });
        }
    }
    // Memory and disk are recommendations, as for `init`.
    problems.extend(
        docker::low_resources(docker.is_ok())
            .into_iter()
            .map(|(code, message)| Problem {
                code,
                message,
                blocking: false,
                port: None,
            }),
    );
    Report {
        ready: !problems.iter().any(|problem| problem.blocking),
        problems,
        installations: if docker.is_ok() {
            installations()
        } else {
            Vec::new()
        },
    }
}

fn blocking(code: &'static str, message: String) -> Problem {
    Problem {
        code,
        message,
        blocking: true,
        port: None,
    }
}

fn docker_problem(error: &ProbeError, refused: bool) -> Problem {
    let code = match error {
        ProbeError::DaemonUnavailable if refused => {
            return blocking(
                "docker_permission",
                format!(
                    "this user may not use Docker ({DOCKER_SOCKET}); add it to the group docker and sign in again"
                ),
            );
        }
        error => error.code(),
    };
    blocking(code, error.to_string())
}

fn daemon_refuses_this_user() -> bool {
    UnixStream::connect(DOCKER_SOCKET)
        .is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied)
}

pub(crate) fn available(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Whether a line of /proc/net/tcp is a listening socket (state 0A) on `port`.
fn in_use(table: &str, port: u16) -> bool {
    let port = format!("{port:04X}");
    table.lines().any(|line| {
        let mut fields = line.split_whitespace().skip(1);
        fields
            .next()
            .and_then(|local| local.rsplit(':').next())
            .is_some_and(|local| local == port)
            && fields.nth(1) == Some("0A")
    })
}

/// Volumes stay when a stack is stopped, so they show every installation; its containers
/// know the platform directory.
fn installations() -> Vec<Installation> {
    let list = |args: &[&str]| {
        Command::new("docker")
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .unwrap_or_default()
    };
    found(
        &list(&[
            "volume",
            "ls",
            "--filter",
            "label=com.docker.compose.project",
            "--format",
            "{{.Label \"com.docker.compose.project\"}}",
        ]),
        &list(&[
            "ps",
            "--all",
            "--filter",
            "label=com.docker.compose.project",
            "--format",
            "{{.Label \"com.docker.compose.project\"}}\t{{.Label \"com.docker.compose.project.working_dir\"}}",
        ]),
    )
}

fn found(volumes: &str, containers: &str) -> Vec<Installation> {
    let ours = |project: &str| {
        project
            .strip_prefix("nabs-")
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
    };
    let mut projects: BTreeMap<&str, Option<&Path>> = volumes
        .lines()
        .filter(|project| ours(project))
        .map(|project| (project, None))
        .collect();
    for (project, directory) in containers.lines().filter_map(|line| line.split_once('\t')) {
        if ours(project) {
            projects.insert(
                project,
                (!directory.is_empty()).then(|| Path::new(directory)),
            );
        }
    }
    projects
        .into_iter()
        .map(|(project, directory)| Installation {
            project: project.to_owned(),
            directory: directory.map(Path::to_path_buf),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listening_sockets_occupy_a_port() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue\n\
             0: 0100007F:01BB 00000000:0000 0A 00000000:00000000 00:00000000\n\
             1: 0100007F:1F90 0100007F:01BC 01 00000000:00000000 00:00000000\n\
             2: 00000000000000000000000000000000:20FC 00000000000000000000000000000000:0000 0A\n";
        assert!(in_use(table, 443));
        assert!(in_use(table, 8444));
        assert!(!in_use(table, 8080), "a connection, not a listener");
        assert!(!in_use(table, 444), "a remote port");
        assert!(!in_use("", 443));
    }

    #[test]
    fn an_occupied_port_is_found_on_this_host() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let report = check(listener.local_addr().unwrap().port());
        assert!(!report.ready);
        assert!(report.problems.iter().any(|p| p.code == "port_in_use"));
    }

    #[test]
    fn installations_are_found_running_and_stopped() {
        let id = "0123456789abcdef0123456789abcdef";
        let other = "fedcba9876543210fedcba9876543210";
        assert_eq!(
            found(
                &format!("nabs-{id}\nnabs-{id}\nnabs-{other}\nshop\nnabs-test\n"),
                &format!("nabs-{id}\t/home/shop/nabs\nshop\t/srv/shop\n"),
            ),
            [
                Installation {
                    project: format!("nabs-{id}"),
                    directory: Some("/home/shop/nabs".into()),
                },
                Installation {
                    project: format!("nabs-{other}"),
                    directory: None,
                },
            ]
        );
    }

    #[test]
    fn a_refused_user_is_told_apart_from_a_stopped_daemon() {
        let error = ProbeError::DaemonUnavailable;
        assert_eq!(docker_problem(&error, true).code, "docker_permission");
        assert_eq!(
            docker_problem(&error, false).code,
            "docker_daemon_unavailable"
        );
        assert_eq!(
            docker_problem(&ProbeError::DockerMissing, false).code,
            "docker_missing"
        );
    }
}
