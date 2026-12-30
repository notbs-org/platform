//! Installing the server on this computer and looking after it.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use eframe::egui::{self, CollapsingHeader, TextEdit, Ui};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use super::{App, Event, Page};
use crate::{
    address::Address,
    certificate::Certificate,
    config::{LocalServer, Server},
    network,
    server::{
        self, Condition, Failure, HostReport, Nabsctl, Problem, Release, ServerStatus, Settings,
        Step,
    },
    texts::{Text, fill},
    theme::{self, Tone},
};

/// How often the pages ask how the services are.
pub(super) const REFRESH: Duration = Duration::from_secs(10);
/// nabsctl always publishes the sign-in administration here, for this computer only.
const ADMIN_PORT: u16 = 8444;
const DOCKER_GUIDE: &str = "https://docs.docker.com/engine/install/";

/// The installation wizard.
pub(super) struct Wizard {
    /// None while the check runs.
    host: Option<Result<HostReport, Failure>>,
    pub(super) settings: Settings,
    port: String,
    directory: String,
}

impl Wizard {
    pub(super) fn new(settings: Settings) -> Self {
        Self {
            host: None,
            port: settings.port.to_string(),
            directory: settings.directory.display().to_string(),
            settings,
        }
    }
}

pub(super) struct Installing {
    step: Step,
    started: Instant,
    /// Ready and all services.
    services: Option<(usize, usize)>,
    failure: Option<(Failure, String)>,
}

/// What the person starts on the server's page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Job {
    Start,
    Stop,
    Restart,
    Backup,
    VerifyBackup,
    CheckUpdates,
    Update,
    /// End the maintenance.
    Reopen,
}

/// The server's page.
#[derive(Default)]
pub(super) struct Management {
    nabsctl: Option<Nabsctl>,
    status: Option<ServerStatus>,
    asked: Option<Instant>,
    asking: bool,
    pub(super) busy: Option<Job>,
    confirm: Option<Job>,
    release: Option<Release>,
    failure: Option<Failure>,
    /// Shown only after the person asked for it, never logged or copied.
    password: Option<String>,
    details: Option<String>,
    name_known: bool,
    announces: bool,
}

/// What the threads of these pages report.
pub(super) enum ServerEvent {
    Host(Result<HostReport, Failure>),
    Step(Step),
    Services(usize, usize),
    Installed(Result<Certificate, (Failure, String)>),
    /// An existing installation the person wants to manage here.
    Adopted(Result<(LocalServer, Option<Certificate>), Failure>),
    /// Also whether this computer finds the server's name.
    Status(Result<(Nabsctl, ServerStatus), Failure>, bool),
    Done(Job, Result<Option<Release>, Failure>),
}

impl App {
    /// Start with the settings of an installation that was interrupted, or the suggestions.
    pub(super) fn begin_wizard(&mut self, ctx: &egui::Context) {
        if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            self.go(Page::InstallElsewhere);
            return;
        }
        let home = directories::BaseDirs::new()
            .map(|dirs| dirs.home_dir().to_path_buf())
            .unwrap_or_default();
        let settings = self
            .config
            .pending
            .clone()
            .unwrap_or_else(|| Settings::suggested(&home));
        self.wizard = Wizard::new(settings);
        self.go(Page::Requirements);
        self.check_host(ctx);
    }

    #[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
    pub(super) fn wizard_port(&self) -> &str {
        &self.wizard.port
    }

    #[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
    pub(super) fn is_idle(&self) -> bool {
        self.management.busy.is_none()
            && self
                .management
                .status
                .as_ref()
                .is_some_and(|status| status.health.is_some())
    }

    fn check_host(&mut self, ctx: &egui::Context) {
        self.wizard.host = None;
        let (workshop, port) = (self.workshop.clone(), self.wizard.settings.port);
        self.work(ctx, move || {
            let report = workshop.newest_nabsctl().and_then(|program| {
                let port = port.to_string();
                let answer = Nabsctl::new(program, Path::new("/nonexistent")).ask(&[
                    "doctor",
                    "--new-installation",
                    "--port",
                    &port,
                ])?;
                server::read(answer)
            });
            Event::Server(ServerEvent::Host(report))
        });
    }

    pub(super) fn requirements(&mut self, ui: &mut Ui) {
        self.back(ui);
        theme::muted(ui, fill(self.text(Text::StepOf), 1));
        theme::heading(ui, self.text(Text::WizardTitle));
        ui.add_space(6.0);
        if self.root {
            theme::note(ui, Tone::Problem, self.text(Text::RunAsUser));
            return;
        }
        theme::note(ui, Tone::Warning, self.text(Text::EarlyDevelopment));
        ui.add_space(6.0);
        let Some(host) = self.wizard.host.take() else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(self.text(Text::HostChecking));
            });
            return;
        };
        let mut again = false;
        let mut proceed = false;
        match &host {
            Err(failure) => {
                theme::note(ui, Tone::Problem, self.text(failure_text(failure)));
                theme::muted(ui, failure.message.as_str());
                again = theme::primary(ui, self.text(Text::CheckAgain)).clicked();
            }
            Ok(report) => {
                // The one that is being continued runs partly and may already use its ports.
                let pending = self
                    .config
                    .pending
                    .as_ref()
                    .map(|pending| &pending.directory);
                let ours =
                    |directory: Option<&PathBuf>| directory.is_some() && directory == pending;
                let (begun, others): (Vec<_>, Vec<_>) = report
                    .installations
                    .iter()
                    .partition(|installation| ours(installation.directory.as_ref()));
                let resumes = !begun.is_empty();
                for installation in others {
                    self.existing(ui, installation.directory.as_deref());
                }
                // The HTTPS port can be changed in the next step; the other one cannot.
                let own_port = |problem: &&Problem| {
                    problem.code == "port_in_use" && problem.port != Some(ADMIN_PORT)
                };
                let (blocking, warnings): (Vec<_>, Vec<_>) = report
                    .problems
                    .iter()
                    .filter(|problem| !(resumes && problem.code == "port_in_use"))
                    .partition(|problem| problem.blocking && !own_port(problem));
                if blocking.is_empty() {
                    theme::status(ui, Tone::Good, self.text(Text::HostReady));
                } else {
                    theme::title(ui, self.text(Text::HostNotReady));
                    theme::muted(ui, self.text(Text::HostNotReadyHint));
                    for problem in blocking.iter().copied() {
                        self.problem_card(ui, problem);
                    }
                }
                if !warnings.is_empty() {
                    ui.add_space(6.0);
                    ui.label(self.text(Text::HostWarnings));
                    for problem in warnings {
                        self.problem_card(ui, problem);
                    }
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if blocking.is_empty() {
                        proceed = theme::primary(ui, self.text(Text::ContinueNext)).clicked();
                    } else {
                        again = theme::primary(ui, self.text(Text::CheckAgain)).clicked();
                    }
                });
                if proceed
                    && resumes
                    && let Some(settings) = self.config.pending.clone()
                {
                    self.install(ui.ctx(), settings);
                    return;
                }
                if proceed && report.problems.iter().any(|p| own_port(&p)) {
                    self.wizard.port = if self.wizard.settings.port == 443 {
                        "8443".into()
                    } else {
                        self.wizard.port.clone()
                    };
                }
            }
        }
        self.wizard.host = Some(host);
        if again {
            self.check_host(ui.ctx());
        } else if proceed {
            self.go(Page::Settings);
        }
    }

    fn existing(&mut self, ui: &mut Ui, directory: Option<&Path>) {
        theme::card(ui, |ui| match directory {
            Some(directory) => {
                theme::title(ui, self.text(Text::AlreadyInstalled));
                theme::muted(ui, directory.display().to_string());
                if ui.button(self.text(Text::ManageExisting)).clicked() {
                    self.adopt(ui.ctx(), directory.to_path_buf());
                }
            }
            None => {
                ui.label(self.text(Text::AlreadyInstalledUnknown));
            }
        });
    }

    /// Manage an installation that was made without the launcher.
    fn adopt(&mut self, ctx: &egui::Context, directory: PathBuf) {
        self.notice = None;
        let workshop = self.workshop.clone();
        self.work(ctx, move || {
            let adopted = workshop.nabsctl_of(&directory).and_then(|nabsctl| {
                let status: ServerStatus = server::read(nabsctl.ask(&["status"])?)?;
                let address = Address::parse(&status.url)
                    .map_err(|error| Failure::new("nabsctl_answer", error))?;
                Ok((
                    LocalServer {
                        network: !address.host().ends_with(".localhost"),
                        directory,
                        address,
                        first_sign_in: false,
                    },
                    nabsctl.authority(),
                ))
            });
            Event::Server(ServerEvent::Adopted(adopted))
        });
    }

    fn problem_card(&self, ui: &mut Ui, problem: &Problem) {
        // What to run is for Debian and Ubuntu and shown next to the general guide.
        let (text, command) = match problem.code.as_str() {
            "unsupported_system" => (Text::NeedSystem, None),
            "docker_missing" => (Text::NeedDocker, Some(DOCKER_GUIDE)),
            "compose_unavailable" | "compose_too_old" => (Text::NeedCompose, Some(DOCKER_GUIDE)),
            "docker_too_old" => (Text::NeedNewerDocker, Some(DOCKER_GUIDE)),
            "docker_permission" => (
                Text::NeedPermission,
                Some("sudo usermod -aG docker \"$USER\""),
            ),
            "docker_daemon_unavailable" | "docker_timeout" | "docker_io" => {
                (Text::NeedDaemon, Some("sudo systemctl enable --now docker"))
            }
            "git_missing" => (Text::NeedGit, Some("sudo apt install git")),
            "curl_missing" => (Text::NeedCurl, Some("sudo apt install curl")),
            "port_in_use" if problem.port == Some(ADMIN_PORT) => (Text::NeedAdminPort, None),
            "port_in_use" => (Text::NeedPort, None),
            "low_memory" => (Text::LowMemory, None),
            "low_disk" => (Text::LowDisk, None),
            _ => (Text::FailOther, Some(problem.message.as_str())),
        };
        let text = fill(self.text(text), problem.port.unwrap_or_default());
        let tone = if problem.blocking {
            Tone::Problem
        } else {
            Tone::Warning
        };
        theme::note(ui, tone, &text);
        match command {
            Some(DOCKER_GUIDE) => {
                if theme::quiet(ui, DOCKER_GUIDE).clicked() {
                    let _ = self.desktop.open_url(DOCKER_GUIDE);
                }
            }
            Some(command) => theme::code(ui, command),
            None => {}
        }
    }

    pub(super) fn settings(&mut self, ui: &mut Ui) {
        if theme::quiet(ui, self.text(Text::Back)).clicked() {
            self.go(Page::Requirements);
            return;
        }
        theme::muted(ui, fill(self.text(Text::StepOf), 2));
        theme::heading(ui, self.text(Text::SettingsTitle));
        ui.add_space(6.0);
        for (network, title, hint) in [
            (false, Text::OnlyHere, Text::OnlyHereHint),
            (true, Text::WholeNetwork, Text::WholeNetworkHint),
        ] {
            let chosen = self.wizard.settings.network == network;
            if theme::option(ui, chosen, self.text(title), self.text(hint)).clicked() && !chosen {
                // A name typed by hand stays.
                if self.wizard.settings.host == Settings::host(!network) {
                    self.wizard.settings.host = Settings::host(network);
                }
                self.wizard.settings.network = network;
            }
        }
        if self.wizard.settings.network {
            let label = self.text(Text::Announce);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.checkbox(&mut self.wizard.settings.announce, label);
                theme::muted(ui, self.text(Text::AnnounceHint));
            });
        }
        let label = self.text(Text::DemoData);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.checkbox(&mut self.wizard.settings.demo_data, label);
            theme::muted(ui, self.text(Text::DemoDataHint));
        });
        ui.add_space(4.0);
        CollapsingHeader::new(self.text(Text::Advanced))
            .id_salt("advanced")
            .show(ui, |ui| {
                for (text, field) in [
                    (Text::HostName, &mut self.wizard.settings.host),
                    (Text::Port, &mut self.wizard.port),
                    (Text::Directory, &mut self.wizard.directory),
                ] {
                    let label = ui.label(text.get(self.language));
                    ui.add(
                        TextEdit::singleline(field)
                            .char_limit(300)
                            .margin(egui::Margin::symmetric(12, 8))
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(label.id);
                }
            });
        ui.add_space(4.0);
        theme::muted(ui, self.text(Text::SettingsFixed));
        ui.add_space(8.0);
        if theme::primary(ui, self.text(Text::InstallNow)).clicked() {
            match self.checked_settings() {
                Ok(settings) => self.install(ui.ctx(), settings),
                Err(text) => self.notify(Tone::Problem, self.text(text).to_owned()),
            }
        }
    }

    fn checked_settings(&self) -> Result<Settings, Text> {
        let port = self
            .wizard
            .port
            .trim()
            .parse()
            .ok()
            .filter(|port| *port > 0 && *port != ADMIN_PORT)
            .ok_or(Text::PortInvalid)?;
        let directory = PathBuf::from(self.wizard.directory.trim());
        let valid = directory.is_absolute()
            && directory.file_name().is_some()
            && directory
                .to_str()
                .is_some_and(|text| !text.contains(['\'', '"', ':', '\n', '\r']));
        if !valid {
            return Err(Text::DirectoryInvalid);
        }
        let settings = Settings {
            directory,
            port,
            host: self.wizard.settings.host.trim().to_ascii_lowercase(),
            ..self.wizard.settings.clone()
        };
        settings.address().ok_or(Text::HostNameInvalid)?;
        Ok(settings)
    }

    /// Install, or go on where an earlier attempt stopped.
    pub(super) fn install(&mut self, ctx: &egui::Context, settings: Settings) {
        self.wizard.settings = settings.clone();
        self.config.pending = Some(settings.clone());
        self.go(Page::Installing);
        self.save();
        self.installing = Some(Installing {
            step: Step::Release,
            started: Instant::now(),
            services: None,
            failure: None,
        });
        let (workshop, network) = (self.workshop.clone(), self.network.clone());
        let (sender, ctx) = (self.events.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let send = |event| {
                let _ = sender.send(Event::Server(event));
                ctx.request_repaint();
            };
            let result = install(&workshop, network.as_ref(), &settings, &send);
            send(ServerEvent::Installed(result));
        });
    }

    pub(super) fn show_installing(&mut self, ui: &mut Ui) {
        let Some(installing) = &self.installing else {
            self.go(self.start_page());
            return;
        };
        theme::muted(ui, fill(self.text(Text::StepOf), 3));
        let failed = installing.failure.clone();
        theme::heading(
            ui,
            self.text(match failed {
                Some(_) => Text::InstallFailed,
                None => Text::ProgressTitle,
            }),
        );
        if failed.is_none() {
            theme::muted(ui, self.text(Text::ProgressHint));
        }
        ui.add_space(6.0);
        theme::card(ui, |ui| {
            for (step, text) in [
                (Step::Release, Text::StepRelease),
                (Step::Configuration, Text::StepConfiguration),
                (Step::Services, Text::StepServices),
                (Step::DemoData, Text::StepDemoData),
                (Step::Verification, Text::StepVerification),
            ] {
                if step == Step::DemoData && !self.wizard.settings.demo_data {
                    continue;
                }
                let state = match step.cmp(&installing.step) {
                    std::cmp::Ordering::Less => theme::Mark::Done,
                    std::cmp::Ordering::Greater => theme::Mark::Open,
                    std::cmp::Ordering::Equal if failed.is_some() => theme::Mark::Failed,
                    std::cmp::Ordering::Equal => theme::Mark::Now,
                };
                theme::step(ui, state, self.text(text));
                if state == theme::Mark::Now && step == Step::Services {
                    let detail = match installing.services {
                        Some((ready, total)) if total > 0 => {
                            fill(&fill(self.text(Text::ServicesReady), ready), total)
                        }
                        _ => self.text(Text::Downloading).to_owned(),
                    };
                    ui.horizontal(|ui| {
                        ui.add_space(28.0);
                        theme::muted(ui, detail);
                    });
                }
            }
        });
        match failed {
            None => {
                let minutes = installing.started.elapsed().as_secs() / 60;
                if minutes > 0 {
                    theme::muted(ui, fill(self.text(Text::Elapsed), minutes));
                }
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
            Some((failure, details)) => {
                theme::note(ui, Tone::Problem, self.text(failure_text(&failure)));
                theme::muted(ui, self.text(Text::InstallFailedHint));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if theme::primary(ui, self.text(Text::TryAgain)).clicked() {
                        self.install(ui.ctx(), self.wizard.settings.clone());
                    }
                    if theme::quiet(ui, self.text(Text::Back)).clicked() {
                        self.installing = None;
                        self.go(Page::Settings);
                    }
                });
                self.technical_details(ui, &format!("{}\n{details}", failure.message));
            }
        }
    }

    fn technical_details(&self, ui: &mut Ui, text: &str) {
        CollapsingHeader::new(self.text(Text::ShowDetails))
            .id_salt("details")
            .show(ui, |ui| theme::code(ui, text));
    }

    fn installed(&mut self, ctx: &egui::Context, certificate: &Certificate) {
        let Some(settings) = self.config.pending.take() else {
            return;
        };
        let Some(address) = settings.address() else {
            return;
        };
        self.installing = None;
        let program = server::managed_program(&settings.directory);
        let announced = !(settings.network && settings.announce)
            || self.desktop.announce(&program, &settings.directory).is_ok();
        self.use_local(
            ctx,
            LocalServer {
                directory: settings.directory,
                address,
                network: settings.network,
                first_sign_in: true,
            },
            Some(certificate),
        );
        match announced {
            true => self.notify(Tone::Good, self.text(Text::Installed).to_owned()),
            false => self.notify(
                Tone::Warning,
                format!(
                    "{} {}",
                    self.text(Text::Installed),
                    self.text(Text::AnnounceFailed)
                ),
            ),
        }
    }

    /// Remember the server of this computer like any other, and manage it.
    fn use_local(
        &mut self,
        ctx: &egui::Context,
        local: LocalServer,
        certificate: Option<&Certificate>,
    ) {
        let saved = certificate
            .filter(|certificate| self.store.save_certificate(certificate).is_ok())
            .map(Certificate::fingerprint);
        self.config.save_server(Server {
            address: local.address.clone(),
            certificate: saved,
            browser_ready: false,
        });
        self.config.default = Some(local.address.clone());
        self.config.local = Some(local.clone());
        self.check(ctx, &local.address);
        self.manage(ctx);
        self.save();
    }

    /// Open the page of the server on this computer.
    pub(super) fn manage(&mut self, ctx: &egui::Context) {
        self.go(Page::Manage);
        self.management = Management {
            busy: self.management.busy,
            announces: self.desktop.announces(),
            ..Management::default()
        };
        if let Some(local) = &self.config.local {
            self.management.name_known = network::resolves(&local.address);
        }
        self.ask_status(ctx, true);
    }

    fn ask_status(&mut self, ctx: &egui::Context, look_for_nabsctl: bool) {
        let Some(local) = &self.config.local else {
            return;
        };
        self.management.asking = true;
        self.management.asked = Some(Instant::now());
        let (workshop, directory) = (self.workshop.clone(), local.directory.clone());
        let address = local.address.clone();
        let name_known = self.management.name_known;
        let known = self
            .management
            .nabsctl
            .clone()
            .filter(|_| !look_for_nabsctl);
        self.work(ctx, move || {
            let status = known
                .map_or_else(|| workshop.nabsctl_of(&directory), Ok)
                .and_then(|nabsctl| {
                    let status = server::read(nabsctl.ask(&["status", "--services"])?)?;
                    Ok((nabsctl, status))
                });
            let name_known = name_known || network::resolves(&address);
            Event::Server(ServerEvent::Status(status, name_known))
        });
    }

    fn ask_first(&mut self, job: Job) {
        self.notice = None;
        self.management.confirm = Some(job);
    }

    fn start_job(&mut self, ctx: &egui::Context, job: Job) {
        let Some(nabsctl) = self.management.nabsctl.clone() else {
            return;
        };
        self.notice = None;
        self.management.confirm = None;
        self.management.failure = None;
        self.management.details = None;
        self.management.busy = Some(job);
        let workshop = self.workshop.clone();
        self.work(ctx, move || {
            let result = run_job(&workshop, &nabsctl, job);
            Event::Server(ServerEvent::Done(job, result))
        });
    }

    fn job_done(
        &mut self,
        ctx: &egui::Context,
        job: Job,
        result: Result<Option<Release>, Failure>,
    ) {
        self.management.busy = None;
        match result {
            Ok(release) => {
                let text = match (job, &release) {
                    (Job::Backup, _) => Some(Text::BackupDone),
                    (Job::VerifyBackup, _) => Some(Text::BackupIntact),
                    (Job::Update, _) => Some(Text::UpdateDone),
                    (Job::CheckUpdates, Some(release)) if !release.update_available => {
                        Some(Text::UpToDate)
                    }
                    _ => None,
                };
                if let Some(text) = text {
                    self.notify(Tone::Good, self.text(text).to_owned());
                }
                self.management.release = release.filter(|release| release.update_available);
            }
            Err(failure) => self.management.failure = Some(failure),
        }
        // What was known about the services is outdated now.
        if let Some(status) = &mut self.management.status {
            status.health = None;
        }
        // An update may have brought another nabsctl.
        self.ask_status(ctx, job == Job::Update);
        if let Some(local) = self.config.local.clone() {
            self.check(ctx, &local.address);
        }
    }

    pub(super) fn handle_server(&mut self, ctx: &egui::Context, event: ServerEvent) {
        match event {
            ServerEvent::Host(report) => self.wizard.host = Some(report),
            ServerEvent::Step(step) => {
                if let Some(installing) = &mut self.installing {
                    installing.step = step;
                }
            }
            ServerEvent::Services(ready, total) => {
                if let Some(installing) = &mut self.installing {
                    installing.services = Some((ready, total));
                }
            }
            ServerEvent::Installed(Ok(certificate)) => self.installed(ctx, &certificate),
            ServerEvent::Installed(Err(failure)) => {
                if let Some(installing) = &mut self.installing {
                    installing.failure = Some(failure);
                }
            }
            ServerEvent::Adopted(Ok((local, certificate))) => {
                self.use_local(ctx, local, certificate.as_ref());
            }
            ServerEvent::Adopted(Err(failure)) => {
                self.notify(Tone::Problem, self.text(failure_text(&failure)).to_owned());
            }
            ServerEvent::Status(result, name_known) => {
                self.management.asking = false;
                self.management.name_known = name_known;
                match result {
                    Ok((nabsctl, status)) => {
                        self.management.nabsctl = Some(nabsctl);
                        self.management.status = Some(status);
                    }
                    // While an operation runs, its own result counts.
                    Err(failure) if self.management.busy.is_none() => {
                        self.management.status = None;
                        self.management.failure = Some(failure);
                    }
                    Err(_) => {}
                }
            }
            ServerEvent::Done(job, result) => self.job_done(ctx, job, result),
        }
    }

    pub(super) fn show_management(&mut self, ui: &mut Ui) {
        let Some(local) = self.config.local.clone() else {
            self.go(self.start_page());
            return;
        };
        if self
            .management
            .asked
            .is_none_or(|asked| asked.elapsed() > REFRESH)
            && !self.management.asking
        {
            self.ask_status(ui.ctx(), false);
        }
        ui.ctx().request_repaint_after(REFRESH);
        if let Some(job) = self.management.confirm {
            self.confirm_job(ui, job);
            return;
        }
        self.back(ui);
        theme::heading(ui, self.text(Text::ManageTitle));
        theme::card(ui, |ui| self.overview(ui, &local));
        if let Some(failure) = self.management.failure.clone() {
            theme::note(ui, Tone::Problem, self.text(failure_text(&failure)));
            theme::muted(ui, failure.message.as_str());
        }
        if !self.management.name_known {
            theme::card(ui, |ui| {
                ui.label(fill(self.text(Text::NameUnknownHere), local.address.host()));
                theme::code(
                    ui,
                    &format!(
                        "echo '127.0.0.1 {}' | sudo tee -a /etc/hosts",
                        local.address.host()
                    ),
                );
            });
        }
        if let Some(server) = self.config.server(&local.address).cloned()
            && server.certificate.is_some()
            && !server.browser_ready
        {
            self.browser_card(ui, &server);
        }
        if local.first_sign_in {
            theme::card(ui, |ui| self.first_sign_in(ui));
        }
        if let Some(release) = self.management.release.clone() {
            theme::card(ui, |ui| self.update_card(ui, &release));
        }
        theme::card(ui, |ui| self.upkeep(ui, &local));
        theme::card(ui, |ui| self.other_computers(ui, &local));
    }

    fn overview(&mut self, ui: &mut Ui, local: &LocalServer) {
        theme::title(ui, local.address.to_string());
        let status = self.management.status.as_ref();
        let health = status.and_then(|status| status.health.as_ref());
        let maintenance = status.is_some_and(|status| status.maintenance);
        let condition = health.map(|health| health.condition);
        let (tone, text) = match health {
            None => (Tone::Neutral, self.text(Text::StatusChecking).to_owned()),
            Some(_) if maintenance => {
                (Tone::Warning, self.text(Text::StatusMaintenance).to_owned())
            }
            Some(health) => match health.condition {
                Condition::Stopped => (Tone::Neutral, self.text(Text::ConditionStopped).to_owned()),
                Condition::Starting => (
                    Tone::Warning,
                    fill(
                        &fill(self.text(Text::ConditionStarting), health.ready),
                        health.total,
                    ),
                ),
                Condition::Running => (Tone::Good, self.text(Text::ConditionRunning).to_owned()),
                Condition::Degraded => (
                    Tone::Problem,
                    fill(self.text(Text::ConditionDegraded), health.failed.join(", ")),
                ),
            },
        };
        // An operation that stops services shows its own progress.
        if matches!(
            self.management.busy,
            None | Some(Job::CheckUpdates | Job::VerifyBackup)
        ) {
            theme::status(ui, tone, &text);
        }
        if let Some(status) = status {
            let release = status
                .release
                .as_deref()
                .unwrap_or(self.text(Text::UnknownVersion));
            let backup = status
                .last_backup_at
                .as_deref()
                .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok())
                .map_or(self.text(Text::NoBackup).to_owned(), |at| {
                    self.ago((OffsetDateTime::now_utc() - at).whole_minutes())
                });
            theme::muted(
                ui,
                format!(
                    "{} {release}  ·  {}: {backup}",
                    self.text(Text::Version),
                    self.text(Text::LastBackup),
                ),
            );
        }
        ui.add_space(6.0);
        if let Some(job) = self.management.busy {
            let progress = self
                .management
                .nabsctl
                .as_ref()
                .filter(|_| job == Job::Update)
                .and_then(Nabsctl::update_progress);
            let text = match progress {
                Some((step, _, _)) if step == "backup" => self.text(Text::WorkingBackup).to_owned(),
                Some((_, ready, total)) if total > 0 => {
                    fill(&fill(self.text(Text::ServicesReady), ready), total)
                }
                Some(_) => self.text(Text::WorkingDownload).to_owned(),
                None if job == Job::Backup => self.text(Text::WorkingBackup).to_owned(),
                None => self.text(Text::Working).to_owned(),
            };
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(text);
            });
            return;
        }
        ui.horizontal(|ui| match condition {
            Some(Condition::Stopped) => {
                if theme::primary(ui, self.text(Text::Start)).clicked() {
                    self.start_job(ui.ctx(), Job::Start);
                }
            }
            Some(_) => {
                if theme::primary(ui, self.text(Text::Open)).clicked() {
                    self.open_url(&local.address.url());
                }
                if ui.button(self.text(Text::Restart)).clicked() {
                    self.ask_first(Job::Restart);
                }
                if ui.button(self.text(Text::Stop)).clicked() {
                    self.ask_first(Job::Stop);
                }
            }
            None => {}
        });
        if maintenance && condition == Some(Condition::Running) {
            ui.add_space(6.0);
            theme::muted(ui, self.text(Text::ReopenHint));
            if ui.button(self.text(Text::Reopen)).clicked() {
                self.start_job(ui.ctx(), Job::Reopen);
            }
        }
    }

    fn ago(&self, minutes: i64) -> String {
        match minutes {
            ..2 => self.text(Text::JustNow).to_owned(),
            2..120 => fill(self.text(Text::MinutesAgo), minutes),
            120..2880 => fill(self.text(Text::HoursAgo), minutes / 60),
            _ => fill(self.text(Text::DaysAgo), minutes / 1440),
        }
    }

    fn first_sign_in(&mut self, ui: &mut Ui) {
        theme::title(ui, self.text(Text::FirstSignIn));
        ui.label(self.text(Text::FirstSignInHint));
        if let Some(password) = &self.management.password {
            theme::code(ui, password);
        }
        ui.horizontal(|ui| {
            let shown = self.management.password.is_some();
            let text = if shown {
                Text::HidePassword
            } else {
                Text::ShowPassword
            };
            let readable = self.management.nabsctl.is_some();
            let button = egui::Button::new(self.text(text));
            if ui.add_enabled(readable, button).clicked() {
                self.management.password = match shown {
                    true => None,
                    false => self
                        .management
                        .nabsctl
                        .as_ref()
                        .and_then(Nabsctl::first_password),
                };
            }
            if theme::quiet(ui, self.text(Text::SignedIn)).clicked() {
                self.management.password = None;
                if let Some(local) = &mut self.config.local {
                    local.first_sign_in = false;
                }
                self.save();
            }
        });
    }

    fn upkeep(&mut self, ui: &mut Ui, local: &LocalServer) {
        let idle = self.management.busy.is_none() && self.management.nabsctl.is_some();
        let running = self
            .management
            .status
            .as_ref()
            .and_then(|status| status.health.as_ref())
            .is_some_and(|health| health.condition != Condition::Stopped);
        let backup = self
            .management
            .nabsctl
            .as_ref()
            .and_then(Nabsctl::newest_backup);
        theme::title(ui, self.text(Text::Upkeep));
        ui.add_enabled_ui(idle, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(running, |ui| {
                    if ui.button(self.text(Text::Backup)).clicked() {
                        self.ask_first(Job::Backup);
                    }
                });
                if ui.button(self.text(Text::CheckUpdates)).clicked() {
                    self.start_job(ui.ctx(), Job::CheckUpdates);
                }
            });
            ui.horizontal_wrapped(|ui| {
                if backup.is_some() {
                    if theme::quiet(ui, self.text(Text::VerifyBackup)).clicked() {
                        self.start_job(ui.ctx(), Job::VerifyBackup);
                    }
                    if theme::quiet(ui, self.text(Text::OpenBackups)).clicked()
                        && let Some(nabsctl) = &self.management.nabsctl
                    {
                        let _ = self.desktop.open_directory(&nabsctl.backups());
                    }
                }
                if theme::quiet(ui, self.text(Text::OpenDirectory)).clicked() {
                    let _ = self.desktop.open_directory(&local.directory);
                }
                if theme::quiet(ui, self.text(Text::Diagnostics)).clicked() {
                    self.management.details = match self.management.details {
                        Some(_) => None,
                        None => Some(self.diagnostics()),
                    };
                }
            });
        });
        if let Some(details) = &self.management.details {
            theme::muted(ui, self.text(Text::DiagnosticsHint));
            theme::code(ui, details);
        }
    }

    /// For someone who helps: versions, the state and the last operation, without secrets.
    fn diagnostics(&self) -> String {
        let mut lines = vec![concat!("nabs-launcher ", env!("CARGO_PKG_VERSION")).to_owned()];
        lines.extend(
            std::fs::read_to_string("/etc/os-release")
                .unwrap_or_default()
                .lines()
                .find_map(|line| line.strip_prefix("PRETTY_NAME="))
                .map(|name| name.trim_matches('"').to_owned()),
        );
        if let Some(status) = &self.management.status {
            lines.push(format!(
                "release: {}",
                status.release.as_deref().unwrap_or("-")
            ));
            if let Some(health) = &status.health {
                lines.push(format!(
                    "services: {:?}, {} of {} ready, failed: {}",
                    health.condition,
                    health.ready,
                    health.total,
                    match health.failed.is_empty() {
                        true => "-".to_owned(),
                        false => health.failed.join(", "),
                    }
                ));
            }
        }
        if let Some(failure) = &self.management.failure {
            lines.push(format!(
                "last problem: {} ({})",
                failure.code, failure.message
            ));
        }
        if let Some(nabsctl) = &self.management.nabsctl {
            lines.push(String::new());
            lines.push(nabsctl.sanitized_log(&self.workshop));
        }
        lines.join("\n")
    }

    fn update_card(&mut self, ui: &mut Ui, release: &Release) {
        theme::title(ui, fill(self.text(Text::UpdateQuestion), &release.latest));
        let changes: Vec<&str> = release
            .whats_new
            .iter()
            .flat_map(|notes| &notes.changes)
            .map(|change| change.text.as_str())
            .collect();
        if !changes.is_empty() {
            CollapsingHeader::new(self.text(Text::WhatsNew))
                .id_salt("news")
                .show(ui, |ui| {
                    for change in changes {
                        ui.add(egui::Label::new(format!("•  {change}")).wrap());
                    }
                });
        }
        if self.management.busy.is_none() && ui.button(self.text(Text::InstallUpdate)).clicked() {
            self.ask_first(Job::Update);
        }
    }

    fn other_computers(&mut self, ui: &mut Ui, local: &LocalServer) {
        theme::title(ui, self.text(Text::OtherComputers));
        if !local.network {
            theme::muted(ui, self.text(Text::OnlyHereNote));
            return;
        }
        ui.label(fill(self.text(Text::OtherComputersHint), &local.address));
        if let Some(authority) = self
            .management
            .nabsctl
            .as_ref()
            .and_then(Nabsctl::authority)
        {
            theme::code(ui, &authority.security_code());
        }
        let Some(nabsctl) = &self.management.nabsctl else {
            return;
        };
        let mut announces = self.management.announces;
        if ui
            .checkbox(&mut announces, self.text(Text::Announce))
            .changed()
        {
            let changed = match announces {
                true => self.desktop.announce(nabsctl.program(), &local.directory),
                false => self.desktop.stop_announcing(),
            };
            if changed.is_err() && announces {
                self.notify(Tone::Warning, self.text(Text::AnnounceFailed).to_owned());
            }
            self.management.announces = self.desktop.announces();
        }
        theme::muted(ui, self.text(Text::AnnounceHint));
    }

    fn confirm_job(&mut self, ui: &mut Ui, job: Job) {
        let latest = self
            .management
            .release
            .as_ref()
            .map(|release| release.latest.clone())
            .unwrap_or_default();
        let (question, hint, action) = match job {
            Job::Stop => (Text::StopQuestion, Text::InterruptsWork, Text::Stop),
            Job::Backup => (Text::BackupQuestion, Text::BackupHint, Text::Backup),
            Job::Update => (Text::UpdateQuestion, Text::UpdateHint, Text::InstallUpdate),
            _ => (Text::RestartQuestion, Text::InterruptsWork, Text::Restart),
        };
        theme::heading(ui, &fill(self.text(question), latest));
        ui.label(self.text(hint));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, self.text(action)).clicked() {
                self.start_job(ui.ctx(), job);
            }
            if theme::quiet(ui, self.text(Text::Cancel)).clicked() {
                self.management.confirm = None;
            }
        });
    }

    /// Closing the window while something runs needs a second click.
    pub(super) fn keep_open_while_working(&mut self, ctx: &egui::Context) {
        let working = self.management.busy.is_some()
            || self
                .installing
                .as_ref()
                .is_some_and(|installing| installing.failure.is_none());
        if working && !self.warned_on_close && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.warned_on_close = true;
            self.notify(Tone::Warning, self.text(Text::StillWorking).to_owned());
        }
    }
}

/// The whole installation on its thread; the details of a failure come without secrets.
fn install(
    workshop: &server::Workshop,
    network: &dyn network::Network,
    settings: &Settings,
    send: &(dyn Fn(ServerEvent) + Sync),
) -> Result<Certificate, (Failure, String)> {
    let mut operation = workshop
        .begin()
        .map_err(|failure| (failure, String::new()))?;
    let program = workshop
        .newest_nabsctl()
        .map_err(|failure| (failure, String::new()))?;
    let nabsctl = Nabsctl::new(program, &settings.directory);
    let starting = AtomicBool::new(false);
    let (running, ended) = mpsc::channel::<()>();
    let result = std::thread::scope(|scope| {
        // Count the services while they start.
        let (nabsctl, starting) = (&nabsctl, &starting);
        scope.spawn(move || {
            let pause = Duration::from_secs(2);
            while ended.recv_timeout(pause) == Err(RecvTimeoutError::Timeout) {
                if !starting.load(Ordering::Relaxed) {
                    continue;
                }
                let health = nabsctl
                    .ask(&["status", "--services"])
                    .and_then(server::read::<ServerStatus>)
                    .ok()
                    .and_then(|status| status.health);
                if let Some(health) = health {
                    send(ServerEvent::Services(health.ready, health.total));
                }
            }
        });
        let result = nabsctl.install(&mut operation, settings, |step| {
            starting.store(step == Step::Services, Ordering::Relaxed);
            send(ServerEvent::Step(step));
        });
        drop(running);
        result
    });
    result
        .and_then(|()| verify(network, &nabsctl, settings))
        .map_err(|failure| {
            let details = nabsctl.sanitized_log(workshop);
            (failure, details)
        })
}

/// The server must answer under its address with the certificate just created.
fn verify(
    network: &dyn network::Network,
    nabsctl: &Nabsctl,
    settings: &Settings,
) -> Result<Certificate, Failure> {
    let unreachable = |error: &dyn ToString| Failure::new("not_verified", error.to_string());
    let authority = nabsctl
        .authority()
        .ok_or_else(|| unreachable(&"no certificate"))?;
    let address = settings
        .address()
        .ok_or_else(|| unreachable(&"no address"))?;
    let mut attempts = 0;
    loop {
        match network.check(&address, Some(&authority), true) {
            Ok(_) => return Ok(authority),
            Err(error) if attempts >= 5 => return Err(unreachable(&error)),
            Err(_) => {
                attempts += 1;
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    }
}

fn run_job(
    workshop: &server::Workshop,
    nabsctl: &Nabsctl,
    job: Job,
) -> Result<Option<Release>, Failure> {
    if job == Job::CheckUpdates {
        return nabsctl
            .ask(&["release", "check"])
            .and_then(server::read)
            .map(Some);
    }
    let mut operation = workshop.begin()?;
    let mut run = |args: &[&str]| nabsctl.run(&mut operation, args).map(drop);
    match job {
        Job::Start => run(&["start"]),
        Job::Stop => run(&["down"]),
        Job::Restart => run(&["down"]).and_then(|()| run(&["start"])),
        Job::Reopen => run(&["maintenance", "off"]),
        Job::Backup => run(&["backup", "create"]),
        Job::Update => run(&["release", "install"]),
        Job::VerifyBackup | Job::CheckUpdates => {
            let bundle = nabsctl
                .newest_backup()
                .and_then(|bundle| bundle.to_str().map(str::to_owned))
                .ok_or_else(|| Failure::new("backup_integrity", "no backup"))?;
            run(&["backup", "verify", &bundle])
        }
    }
    .map(|()| None)
}

/// The sentence for a failure of nabsctl.
fn failure_text(failure: &Failure) -> Text {
    match failure.code.as_str() {
        "download_failed" | "release_unavailable" => Text::FailDownload,
        "checksum_mismatch" => Text::FailChecksum,
        "nabsctl_too_old" => Text::FailOldProgram,
        "operation_running" => Text::FailRunning,
        "deployment_conflict" => Text::FailConflict,
        "directory_not_empty" => Text::FailDirectory,
        "compose_failed" => Text::FailServices,
        "docker_missing" | "docker_daemon_unavailable" | "docker_timeout" => Text::FailDocker,
        "not_initialized" | "invalid_stack_input" => Text::FailNoInstallation,
        "backup_integrity" => Text::FailBackupDamaged,
        "insufficient_space" => Text::FailSpace,
        "update_rolled_back" => Text::FailRolledBack,
        "recovery_required" => Text::FailRecovery,
        "update_not_started" => Text::FailNotStarted,
        "not_verified" => Text::FailVerification,
        _ => Text::FailOther,
    }
}
