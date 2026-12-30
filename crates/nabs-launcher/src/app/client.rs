//! First start, connecting to a server and opening it.

use std::time::Instant;

use eframe::egui::{self, Align, Key, Layout, TextEdit, Ui};

use super::{App, DEMO, Event, Notice, Page, Status, server::REFRESH};
use crate::{
    address::{Address, AddressError},
    certificate::Certificate,
    config::Server,
    desktop::BrowserSetup,
    network::{Found, NetworkError},
    texts::{Text, fill},
    theme::{self, Tone},
};

impl App {
    pub(super) fn welcome(&mut self, ui: &mut Ui) {
        theme::heading(ui, self.text(Text::Welcome));
        theme::muted(ui, self.text(Text::WelcomeQuestion));
        ui.add_space(10.0);
        let (install, hint) = match self.config.pending {
            Some(_) => (Text::ResumeTitle, Text::ResumeHint),
            None => (Text::Install, Text::InstallHint),
        };
        if theme::choice(ui, self.text(install), self.text(hint)).clicked() {
            self.begin_wizard(ui.ctx());
        }
        if theme::choice(ui, self.text(Text::Connect), self.text(Text::ConnectHint)).clicked() {
            self.go(Page::Connect);
        }
        if theme::choice(ui, self.text(Text::Demo), self.text(Text::DemoHint)).clicked() {
            self.open_url(DEMO);
        }
    }

    pub(super) fn install_elsewhere(&mut self, ui: &mut Ui) {
        self.back(ui);
        theme::heading(ui, self.text(Text::InstallElsewhere));
        ui.label(self.text(Text::InstallElsewhereDetails));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, self.text(Text::InstallGuide)).clicked() {
                self.open_url(self.text(Text::InstallGuideUrl));
            }
            if theme::quiet(ui, self.text(Text::Connect)).clicked() {
                self.go(Page::Connect);
            }
        });
    }

    pub(super) fn connect(&mut self, ui: &mut Ui) {
        self.back(ui);
        theme::heading(ui, self.text(Text::Connect));
        ui.add_space(6.0);
        theme::card(ui, |ui| self.show_discovered(ui));
        theme::card(ui, |ui| {
            let label = theme::title(ui, self.text(Text::ServerAddress));
            let idle = self.connecting.is_none();
            let hint = self.text(Text::AddressExample);
            let field = ui
                .add_enabled(
                    idle,
                    TextEdit::singleline(&mut self.input)
                        .hint_text(hint)
                        .char_limit(300)
                        .margin(egui::Margin::symmetric(12, 10))
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(label.id);
            if std::mem::take(&mut self.focus_input) {
                field.request_focus();
            }
            theme::muted(ui, self.text(Text::AddressHelp));
            ui.add_space(8.0);
            if let Some(address) = &self.connecting {
                let text = fill(self.text(Text::Checking), address);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(text);
                    if theme::quiet(ui, self.text(Text::Cancel)).clicked() {
                        self.connecting = None;
                        self.attempt += 1;
                    }
                });
                return;
            }
            let entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            if theme::primary(ui, self.text(Text::ConnectNow)).clicked() || entered {
                match Address::parse(&self.input) {
                    Ok(address) => self.try_connect(ui.ctx(), address, None),
                    Err(error) => {
                        let text = match error {
                            AddressError::Empty => Text::AddressEmpty,
                            AddressError::NotHttps => Text::AddressNotHttps,
                            AddressError::SignInData => Text::AddressSignInData,
                            AddressError::Invalid => Text::AddressInvalid,
                        };
                        self.notify(Tone::Problem, self.text(text).to_owned());
                    }
                }
            }
        });
    }

    /// Choosing one is the same as typing its address: nothing is trusted because it was found.
    fn show_discovered(&mut self, ui: &mut Ui) {
        theme::title(ui, self.text(Text::InNetwork));
        if let Some(None) = self.search {
            theme::muted(ui, self.text(Text::SearchUnavailable));
            return;
        }
        let mut chosen = None;
        ui.add_enabled_ui(self.connecting.is_none(), |ui| {
            for server in &self.discovered {
                if theme::choice(ui, &server.name, &server.address.to_string()).clicked() {
                    chosen = Some(server.address.clone());
                }
            }
        });
        if self.discovered.is_empty() {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(16.0));
                ui.label(self.text(Text::Searching));
            });
        }
        theme::muted(ui, self.text(Text::SearchHint));
        if let Some(address) = chosen {
            self.input = address.to_string();
            self.try_connect(ui.ctx(), address, None);
        }
    }

    /// Check the server; it is remembered only when the check succeeds.
    pub(super) fn try_connect(
        &mut self,
        ctx: &egui::Context,
        address: Address,
        certificate: Option<Certificate>,
    ) {
        self.notice = None;
        self.attempt += 1;
        self.connecting = Some(address.clone());
        let (network, attempt) = (self.network.clone(), self.attempt);
        let here = self.config.is_local(&address);
        self.work(ctx, move || Event::Connected {
            attempt,
            result: network.check(&address, certificate.as_ref(), here),
            address,
            certificate,
        });
    }

    pub(super) fn connected(
        &mut self,
        ctx: &egui::Context,
        address: Address,
        certificate: Option<Certificate>,
        result: Result<Found, NetworkError>,
    ) {
        match result {
            Ok(found) => {
                if let Some(certificate) = &certificate
                    && self.store.save_certificate(certificate).is_err()
                {
                    self.connecting = None;
                    self.notify(Tone::Problem, self.text(Text::SettingsNotSaved).to_owned());
                    return;
                }
                self.config.save_server(Server {
                    address: address.clone(),
                    certificate: certificate.map(|certificate| certificate.fingerprint()),
                    browser_ready: false,
                });
                self.status.insert(
                    address,
                    Status::Online {
                        maintenance: found.maintenance,
                    },
                );
                self.input.clear();
                self.go(Page::Home);
                self.save();
            }
            // Ask the person about a certificate this computer does not know.
            Err(NetworkError::Untrusted) if certificate.is_none() => {
                self.ask_trust(ctx, address);
            }
            Err(error) => self.refused(&address, error),
        }
    }

    fn ask_trust(&mut self, ctx: &egui::Context, address: Address) {
        self.attempt += 1;
        self.connecting = Some(address.clone());
        let (network, attempt) = (self.network.clone(), self.attempt);
        self.work(ctx, move || Event::Presented {
            attempt,
            result: network.presented(&address),
            address,
        });
    }

    pub(super) fn refused(&mut self, address: &Address, error: NetworkError) {
        self.connecting = None;
        self.notify(Tone::Problem, self.problem(address, error));
        if error == NetworkError::NameNotFound {
            self.explain_name(address);
        }
    }

    pub(super) fn trust(&mut self, ui: &mut Ui, address: Address, certificate: Certificate) {
        theme::heading(ui, self.text(Text::TrustTitle));
        ui.label(fill(self.text(Text::TrustDetails), &address));
        ui.add_space(4.0);
        theme::muted(ui, self.text(Text::SecurityCode));
        theme::code(ui, &certificate.security_code());
        ui.add_space(4.0);
        theme::note(ui, Tone::Warning, self.text(Text::TrustWarning));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if self.connecting.is_some() {
                ui.spinner();
            } else if theme::primary(ui, self.text(Text::TrustConfirm)).clicked() {
                self.try_connect(ui.ctx(), address, Some(certificate));
            }
            if theme::quiet(ui, self.text(Text::Cancel)).clicked() {
                self.go(Page::Connect);
            }
        });
    }

    /// Ask a saved server how it is.
    pub(super) fn check(&mut self, ctx: &egui::Context, address: &Address) {
        if self.config.server(address).is_some() {
            self.status.insert(address.clone(), Status::Checking);
        }
        self.check_quietly(ctx, address);
    }

    /// The last answer stays on screen until the new one is there.
    fn check_quietly(&mut self, ctx: &egui::Context, address: &Address) {
        let Some(server) = self.config.server(address) else {
            return;
        };
        let certificate = self.saved_certificate(server);
        let here = self.config.is_local(address);
        self.checked.insert(address.clone(), Instant::now());
        let (network, address) = (self.network.clone(), address.clone());
        self.work(ctx, move || {
            let result = network.check(&address, certificate.as_ref(), here);
            Event::Status(address, result)
        });
    }

    fn saved_certificate(&self, server: &Server) -> Option<Certificate> {
        self.store.certificate(server.certificate.as_deref()?)
    }

    pub(super) fn home(&mut self, ui: &mut Ui) {
        let Some(server) = self
            .config
            .default_server()
            .or(self.config.servers.first())
            .cloned()
        else {
            self.go(Page::Welcome);
            return;
        };
        if let Some(address) = self.removing.clone() {
            self.confirm_remove(ui, address);
            return;
        }
        if self.config.pending.is_some()
            && theme::choice(
                ui,
                self.text(Text::ResumeTitle),
                self.text(Text::ResumeHint),
            )
            .clicked()
        {
            self.begin_wizard(ui.ctx());
            return;
        }
        theme::card(ui, |ui| {
            theme::heading(ui, &server.address.to_string());
            self.show_status(ui, &server.address);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if theme::primary(ui, self.text(Text::Open)).clicked() {
                    self.open_url(&server.address.url());
                }
                theme::muted(ui, self.text(Text::OpenHint));
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if self.config.is_local(&server.address)
                    && theme::quiet(ui, self.text(Text::Manage)).clicked()
                {
                    self.manage(ui.ctx());
                }
                if theme::quiet(ui, self.text(Text::Shortcut)).clicked() {
                    match self.desktop.create_shortcut() {
                        Ok(()) => {
                            self.notify(Tone::Good, self.text(Text::ShortcutDone).to_owned());
                        }
                        Err(_) => {
                            self.notify(Tone::Problem, self.text(Text::ShortcutFailed).to_owned());
                        }
                    }
                }
                if !self.config.is_local(&server.address)
                    && theme::quiet(ui, self.text(Text::Remove)).clicked()
                {
                    self.removing = Some(server.address.clone());
                }
            });
        });
        if server.certificate.is_some() && !server.browser_ready {
            self.browser_card(ui, &server);
        }
        self.other_servers(ui, &server.address);
        ui.add_space(4.0);
        if theme::quiet(ui, self.text(Text::AddServer)).clicked() {
            self.go(Page::Connect);
        }
    }

    fn show_status(&mut self, ui: &mut Ui, address: &Address) {
        if self
            .checked
            .get(address)
            .is_some_and(|checked| checked.elapsed() > REFRESH)
        {
            self.check_quietly(ui.ctx(), address);
        }
        ui.ctx().request_repaint_after(REFRESH);
        let status = self
            .status
            .get(address)
            .copied()
            .unwrap_or(Status::Checking);
        let (tone, text) = match status {
            Status::Checking => (Tone::Neutral, self.text(Text::StatusChecking).to_owned()),
            Status::Online { maintenance: false } => {
                (Tone::Good, self.text(Text::StatusOnline).to_owned())
            }
            Status::Online { maintenance: true } => {
                (Tone::Warning, self.text(Text::StatusMaintenance).to_owned())
            }
            Status::Problem(error) => {
                let tone = match error {
                    NetworkError::NotReady => Tone::Warning,
                    _ => Tone::Problem,
                };
                let text = if error == NetworkError::NoAnswer && self.config.is_local(address) {
                    self.text(Text::LocalNoAnswer).to_owned()
                } else {
                    self.problem(address, error)
                };
                (tone, text)
            }
        };
        theme::status(ui, tone, &text);
        if let Status::Problem(error) = status {
            ui.horizontal(|ui| {
                if theme::quiet(ui, self.text(Text::CheckAgain)).clicked() {
                    self.check(ui.ctx(), address);
                }
                // A renewed certificate is compared like a new one, never taken silently.
                if error == NetworkError::Untrusted
                    && theme::quiet(ui, self.text(Text::CompareAgain)).clicked()
                {
                    self.ask_trust(ui.ctx(), address.clone());
                }
            });
        }
    }

    fn other_servers(&mut self, ui: &mut Ui, shown: &Address) {
        let others: Vec<Address> = self
            .config
            .servers
            .iter()
            .map(|server| server.address.clone())
            .filter(|address| address != shown)
            .collect();
        if others.is_empty() {
            return;
        }
        ui.add_space(10.0);
        theme::title(ui, self.text(Text::OtherServers));
        for address in others {
            theme::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(self.text(Text::Open)).clicked() {
                            self.open_url(&address.url());
                        }
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            theme::title(ui, address.to_string());
                            self.show_status(ui, &address);
                        });
                    });
                });
                ui.horizontal(|ui| {
                    if self.config.is_local(&address)
                        && theme::quiet(ui, self.text(Text::Manage)).clicked()
                    {
                        self.manage(ui.ctx());
                    }
                    if theme::quiet(ui, self.text(Text::MakeDefault)).clicked() {
                        self.config.default = Some(address.clone());
                        self.save();
                    }
                    if !self.config.is_local(&address)
                        && theme::quiet(ui, self.text(Text::Remove)).clicked()
                    {
                        self.removing = Some(address.clone());
                    }
                });
            });
        }
    }

    fn confirm_remove(&mut self, ui: &mut Ui, address: Address) {
        theme::heading(ui, &fill(self.text(Text::RemoveQuestion), &address));
        ui.label(self.text(Text::RemoveDetails));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if theme::primary(ui, self.text(Text::Remove)).clicked() {
                self.config.remove_server(&address);
                self.status.remove(&address);
                self.go(self.start_page());
                self.save();
            }
            if theme::quiet(ui, self.text(Text::Cancel)).clicked() {
                self.removing = None;
            }
        });
    }

    /// Offer to make the browser accept the certificate the person has compared.
    pub(super) fn browser_card(&mut self, ui: &mut Ui, server: &Server) {
        theme::card(ui, |ui| {
            theme::title(ui, self.text(Text::BrowserTitle));
            ui.label(self.text(Text::BrowserDetails));
            if self.preparing_browser {
                ui.spinner();
                return;
            }
            if ui.button(self.text(Text::BrowserSetUp)).clicked()
                && let Some(fingerprint) = &server.certificate
            {
                self.preparing_browser = true;
                self.notice = None;
                let desktop = self.desktop.clone();
                let file = self.store.certificate_path(fingerprint);
                let address = server.address.clone();
                let intact = self.store.certificate(fingerprint).is_some();
                self.work(ui.ctx(), move || {
                    let name = format!("Not Another Business System {address}");
                    let outcome = match intact {
                        true => desktop.trust_in_browsers(&file, &name),
                        false => BrowserSetup::Failed,
                    };
                    Event::Browser(address, outcome)
                });
            }
        });
    }

    pub(super) fn browser_prepared(&mut self, address: &Address, outcome: BrowserSetup) {
        self.preparing_browser = false;
        self.scroll_up = true;
        let (tone, text) = match outcome {
            BrowserSetup::Done => (Tone::Good, Text::BrowserDone),
            BrowserSetup::NoTool => (Tone::Warning, Text::BrowserNoTool),
            BrowserSetup::Failed => (Tone::Problem, Text::BrowserFailed),
        };
        let Some(server) = self
            .config
            .servers
            .iter_mut()
            .find(|server| server.address == *address)
        else {
            return;
        };
        let file = server
            .certificate
            .as_deref()
            .map(|fingerprint| self.store.certificate_path(fingerprint));
        server.browser_ready = outcome == BrowserSetup::Done;
        self.notice = Some(Notice {
            tone,
            text: self.text(text).to_owned(),
            detail: file
                .filter(|_| outcome != BrowserSetup::Done)
                .map(|file| file.display().to_string()),
        });
        if outcome == BrowserSetup::Done && self.store.save(&self.config).is_err() {
            self.notify(Tone::Problem, self.text(Text::SettingsNotSaved).to_owned());
        }
    }
}
