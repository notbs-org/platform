//! The window: which page shows, what the person does there and what comes back from the
//! network. Slow work runs on threads that report through a channel.

mod client;
mod server;
#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    time::Instant,
};

use eframe::egui::{self, Align, CentralPanel, Frame, Layout, Margin, Panel, ScrollArea, Ui};

use crate::{
    address::Address,
    certificate::Certificate,
    config::{Config, Store},
    desktop::{BrowserSetup, Desktop},
    discovery::{Discovered, Discovery, Search},
    network::{Found, Network, NetworkError},
    server::Workshop,
    texts::{Language, Text, fill},
    theme::{self, Logo, Tone},
};

use self::server::{Installing, Management, ServerEvent, Wizard};

pub const DEMO: &str = "https://demo.notbs.org";

/// The page that shows.
enum Page {
    Welcome,
    /// Why this computer cannot be the server.
    InstallElsewhere,
    /// The installation wizard: what the computer needs, settings, progress.
    Requirements,
    Settings,
    Installing,
    /// The server on this computer.
    Manage,
    Connect,
    /// Compare the security code of a certificate the computer does not know.
    Trust(Address, Certificate),
    Home,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Checking,
    Online { maintenance: bool },
    Problem(NetworkError),
}

/// What a thread reports back.
enum Event {
    /// The answer to one attempt to connect; an older attempt is ignored.
    Connected {
        attempt: u64,
        address: Address,
        certificate: Option<Certificate>,
        result: Result<Found, NetworkError>,
    },
    Presented {
        attempt: u64,
        address: Address,
        result: Result<Certificate, NetworkError>,
    },
    Status(Address, Result<Found, NetworkError>),
    Browser(Address, BrowserSetup),
    Discovered(Vec<Discovered>),
    Server(ServerEvent),
}

/// A message at the top of the page until the person goes on.
struct Notice {
    tone: Tone,
    text: String,
    /// An address or file the person can copy.
    detail: Option<String>,
}

pub struct App {
    network: Arc<dyn Network>,
    desktop: Arc<dyn Desktop>,
    store: Store,
    config: Config,
    language: Language,
    logo: Logo,
    page: Page,
    notice: Option<Notice>,
    events: (Sender<Event>, Receiver<Event>),
    /// The address as typed on the connect page.
    input: String,
    /// The connect page has just opened, so the person can type at once.
    focus_input: bool,
    attempt: u64,
    connecting: Option<Address>,
    status: HashMap<Address, Status>,
    /// When each server was last asked.
    checked: HashMap<Address, Instant>,
    preparing_browser: bool,
    removing: Option<Address>,
    discovery: Arc<dyn Discovery>,
    /// While a page needs it; the inner one is missing when the computer cannot search.
    search: Option<Option<Search>>,
    discovered: Vec<Discovered>,
    workshop: Workshop,
    /// The launcher was started as root and installs nothing.
    root: bool,
    wizard: Wizard,
    installing: Option<Installing>,
    management: Management,
    warned_on_close: bool,
    /// A message or another page starts at the top.
    scroll_up: bool,
}

impl App {
    pub fn new(
        ctx: &egui::Context,
        store: Store,
        network: Arc<dyn Network>,
        desktop: Arc<dyn Desktop>,
        discovery: Arc<dyn Discovery>,
        workshop: Workshop,
        desktop_language: Language,
    ) -> Self {
        theme::install(ctx);
        let (config, damaged) = store.load();
        let mut app = Self {
            network,
            desktop,
            store,
            language: config.language.unwrap_or(desktop_language),
            config,
            logo: Logo::load(ctx),
            page: Page::Welcome,
            notice: None,
            events: channel(),
            input: String::new(),
            focus_input: false,
            attempt: 0,
            connecting: None,
            status: HashMap::new(),
            checked: HashMap::new(),
            preparing_browser: false,
            removing: None,
            discovery,
            search: None,
            discovered: Vec::new(),
            workshop,
            root: crate::server::runs_as_root(),
            wizard: Wizard::new(crate::server::Settings::suggested(std::path::Path::new(
                "/",
            ))),
            installing: None,
            management: Management::default(),
            warned_on_close: false,
            scroll_up: false,
        };
        app.page = app.start_page();
        if damaged {
            app.notify(Tone::Warning, app.text(Text::SettingsDamaged).to_owned());
        }
        for server in app.config.servers.clone() {
            app.check(ctx, &server.address);
        }
        app
    }

    fn text(&self, text: Text) -> &'static str {
        text.get(self.language)
    }

    /// Where "back" leads and where the launcher starts.
    fn start_page(&self) -> Page {
        if self.config.servers.is_empty() {
            Page::Welcome
        } else {
            Page::Home
        }
    }

    fn go(&mut self, page: Page) {
        self.focus_input = matches!(page, Page::Connect);
        self.page = page;
        self.scroll_up = true;
        self.notice = None;
        self.connecting = None;
        self.removing = None;
        self.attempt += 1;
    }

    fn notify(&mut self, tone: Tone, text: String) {
        self.scroll_up = true;
        self.notice = Some(Notice {
            tone,
            text,
            detail: None,
        });
    }

    /// The server's address in the network when its name did not help.
    fn explain_name(&mut self, address: &Address) {
        let found = self
            .discovered
            .iter()
            .find(|server| server.address == *address);
        let Some(ip) = found.and_then(|server| server.ip) else {
            return;
        };
        let hosts = match cfg!(windows) {
            true => r"C:\Windows\System32\drivers\etc\hosts",
            false => "/etc/hosts",
        };
        let text = self.text(Text::NameUnknownClient);
        self.notice = Some(Notice {
            tone: Tone::Warning,
            text: fill(&fill(text, address.host()), hosts),
            detail: Some(format!("{ip} {}", address.host())),
        });
    }

    /// Run slow work on a thread and wake the window for its result.
    fn work(&self, ctx: &egui::Context, work: impl FnOnce() -> Event + Send + 'static) {
        let (sender, ctx) = (self.events.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = sender.send(work());
            ctx.request_repaint();
        });
    }

    /// Look for servers only while the person chooses one.
    fn search_while_needed(&mut self, ctx: &egui::Context) {
        if !matches!(self.page, Page::Connect | Page::Trust(..)) {
            self.search = None;
            self.discovered.clear();
        } else if self.search.is_none() {
            let (sender, ctx) = (self.events.0.clone(), ctx.clone());
            self.search = Some(self.discovery.search(Box::new(move |servers| {
                let _ = sender.send(Event::Discovered(servers));
                ctx.request_repaint();
            })));
        }
    }

    fn save(&mut self) {
        if self.store.save(&self.config).is_err() {
            self.notify(Tone::Problem, self.text(Text::SettingsNotSaved).to_owned());
        }
    }

    fn open_url(&mut self, url: &str) {
        if self.desktop.open_url(url).is_err() {
            self.notice = Some(Notice {
                tone: Tone::Problem,
                text: self.text(Text::BrowserNotOpened).to_owned(),
                detail: Some(url.to_owned()),
            });
        }
    }

    fn handle(&mut self, ctx: &egui::Context, event: Event) {
        match event {
            Event::Connected {
                attempt,
                address,
                certificate,
                result,
            } => {
                if attempt == self.attempt {
                    self.connected(ctx, address, certificate, result);
                }
            }
            Event::Presented {
                attempt,
                address,
                result,
            } => {
                if attempt == self.attempt {
                    self.connecting = None;
                    match result {
                        Ok(certificate) => self.go(Page::Trust(address, certificate)),
                        Err(error) => self.refused(&address, error),
                    }
                }
            }
            Event::Status(address, result) => {
                self.status.insert(
                    address,
                    match result {
                        Ok(found) => Status::Online {
                            maintenance: found.maintenance,
                        },
                        Err(error) => Status::Problem(error),
                    },
                );
            }
            Event::Discovered(servers) => self.discovered = servers,
            Event::Server(event) => self.handle_server(ctx, event),
            Event::Browser(address, outcome) => self.browser_prepared(&address, outcome),
        }
    }

    /// The sentence for a problem with a server.
    fn problem(&self, address: &Address, error: NetworkError) -> String {
        let text = match error {
            NetworkError::NameNotFound => Text::NameNotFound,
            NetworkError::NoAnswer => Text::NoAnswer,
            NetworkError::Untrusted => Text::Untrusted,
            NetworkError::Expired => Text::Expired,
            NetworkError::WrongName => Text::WrongName,
            NetworkError::BadCertificate => Text::BadCertificate,
            NetworkError::NotReady => Text::NotReady,
            NetworkError::NotNabs => Text::NotNabs,
        };
        fill(self.text(text), address)
    }

    fn footer(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            theme::muted(ui, concat!("Launcher ", env!("CARGO_PKG_VERSION")));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (language, name) in [
                    (Language::English, "English"),
                    (Language::German, "Deutsch"),
                ] {
                    if ui
                        .selectable_label(self.language == language, name)
                        .clicked()
                    {
                        self.language = language;
                        self.config.language = Some(language);
                        // Its text is in the old language.
                        self.notice = None;
                        self.save();
                    }
                }
            });
        });
    }

    fn show_notice(&self, ui: &mut Ui) {
        if let Some(notice) = &self.notice {
            theme::note(ui, notice.tone, &notice.text);
            if let Some(detail) = &notice.detail {
                theme::code(ui, detail);
            }
            ui.add_space(6.0);
        }
    }

    /// "Back" to the start page.
    fn back(&mut self, ui: &mut Ui) {
        if theme::quiet(ui, self.text(Text::Back)).clicked() {
            self.go(self.start_page());
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        while let Ok(event) = self.events.1.try_recv() {
            self.handle(&ui.ctx().clone(), event);
        }
        self.keep_open_while_working(&ui.ctx().clone());
        self.search_while_needed(ui.ctx());
        let fill = theme::palette(ui).background;
        let margin = |y| {
            Frame::new()
                .fill(fill)
                .inner_margin(Margin::symmetric(32, y))
        };
        Panel::bottom("footer")
            .frame(margin(10))
            .show_separator_line(false)
            .show(ui, |ui| self.footer(ui));
        // The scroll bar stands beside the content, not on it.
        let mut around = margin(24);
        around.inner_margin.right = 8;
        let beside = Frame::new().inner_margin(Margin {
            right: 24,
            ..Margin::ZERO
        });
        CentralPanel::default().frame(around).show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                beside.show(ui, |ui| {
                    if std::mem::take(&mut self.scroll_up) {
                        ui.scroll_to_cursor(Some(Align::TOP));
                    }
                    self.logo.show(ui);
                    ui.add_space(18.0);
                    self.show_notice(ui);
                    match &self.page {
                        Page::Welcome => self.welcome(ui),
                        Page::InstallElsewhere => self.install_elsewhere(ui),
                        Page::Requirements => self.requirements(ui),
                        Page::Settings => self.settings(ui),
                        Page::Installing => self.show_installing(ui),
                        Page::Manage => self.show_management(ui),
                        Page::Connect => self.connect(ui),
                        Page::Trust(address, certificate) => {
                            let (address, certificate) = (address.clone(), certificate.clone());
                            self.trust(ui, address, certificate);
                        }
                        Page::Home => self.home(ui),
                    }
                })
            });
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.show(ui);
    }
}
