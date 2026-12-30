//! The windows as people use them, with a synthetic network and desktop.

use std::{io, path::Path, sync::Mutex, time::Duration};

use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

use super::*;

/// Servers that answer: trusted by everyone, with an own certificate, or with a problem.
#[derive(Default)]
struct FakeNetwork {
    public: Vec<&'static str>,
    private: Vec<(&'static str, &'static [u8])>,
    broken: Vec<(&'static str, NetworkError)>,
}

impl Network for FakeNetwork {
    fn check(
        &self,
        address: &Address,
        certificate: Option<&Certificate>,
        _: bool,
    ) -> Result<Found, NetworkError> {
        let found = Found {
            release: None,
            maintenance: false,
        };
        let host = address.host();
        if let Some((_, error)) = self.broken.iter().find(|(name, _)| *name == host) {
            return Err(*error);
        }
        if self.public.contains(&host) {
            return Ok(found);
        }
        match self.private.iter().find(|(name, _)| *name == host) {
            Some((_, der)) if certificate.is_some_and(|c| c.der() == *der) => Ok(found),
            Some(_) => Err(NetworkError::Untrusted),
            None => Err(NetworkError::NameNotFound),
        }
    }

    fn presented(&self, address: &Address) -> Result<Certificate, NetworkError> {
        self.private
            .iter()
            .find(|(name, _)| *name == address.host())
            .map(|(_, der)| Certificate::new(der.to_vec()))
            .ok_or(NetworkError::NoAnswer)
    }
}

#[derive(Default)]
struct FakeDesktop {
    opened: Mutex<Vec<String>>,
    trusted: Mutex<Vec<String>>,
    announced: Mutex<Option<String>>,
}

impl Desktop for FakeDesktop {
    fn open_url(&self, url: &str) -> io::Result<()> {
        self.opened.lock().unwrap().push(url.into());
        Ok(())
    }

    fn open_directory(&self, path: &Path) -> io::Result<()> {
        self.opened
            .lock()
            .unwrap()
            .push(path.to_str().unwrap().into());
        Ok(())
    }

    fn create_shortcut(&self) -> io::Result<()> {
        Ok(())
    }

    fn trust_in_browsers(&self, _: &Path, name: &str) -> BrowserSetup {
        self.trusted.lock().unwrap().push(name.into());
        BrowserSetup::Done
    }

    fn announces(&self) -> bool {
        self.announced.lock().unwrap().is_some()
    }

    fn announce(&self, nabsctl: &Path, _: &Path) -> io::Result<()> {
        *self.announced.lock().unwrap() = Some(nabsctl.to_str().unwrap().into());
        Ok(())
    }

    fn stop_announcing(&self) -> io::Result<()> {
        *self.announced.lock().unwrap() = None;
        Ok(())
    }
}

/// Servers that announce themselves in the network.
#[derive(Default)]
struct FakeDiscovery(Vec<Discovered>);

impl Discovery for FakeDiscovery {
    fn search(&self, report: Box<dyn Fn(Vec<Discovered>) + Send>) -> Option<Search> {
        report(self.0.clone());
        Some(Search::finished())
    }
}

struct Computer {
    discovery: Arc<FakeDiscovery>,
    settings: tempfile::TempDir,
    network: Arc<FakeNetwork>,
    desktop: Arc<FakeDesktop>,
    /// The launcher's own files and, for the server's pages, the nabsctl it uses.
    workshop: tempfile::TempDir,
    nabsctl: Option<std::path::PathBuf>,
}

impl Computer {
    fn new(network: FakeNetwork) -> Self {
        Self {
            settings: tempfile::tempdir().unwrap(),
            network: Arc::new(network),
            desktop: Arc::default(),
            discovery: Arc::default(),
            workshop: tempfile::tempdir().unwrap(),
            nabsctl: None,
        }
    }

    /// Start the launcher as the person does; settings stay between starts.
    fn start(&self, language: Language) -> Harness<'static, App> {
        let store = Store::at(self.settings.path());
        let (network, desktop) = (self.network.clone(), self.desktop.clone());
        let discovery = self.discovery.clone();
        let workshop = Workshop::at(self.workshop.path(), self.nabsctl.clone());
        Harness::builder()
            .with_size([640.0, 1600.0])
            .build_eframe(move |context| {
                let mut app = App::new(
                    &context.egui_ctx,
                    store,
                    network,
                    desktop,
                    discovery,
                    workshop,
                    language,
                );
                // Containers run the tests as root.
                app.root = false;
                app
            })
    }
}

/// Run until the text shows; background threads need a moment.
fn wait_for(window: &mut Harness<'_, App>, text: &str) {
    for _ in 0..200 {
        window.run_steps(2);
        if window.query_all_by_label_contains(text).next().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{text:?} did not show: {:?}", window.root());
}

/// The button or field with this label, not the text next to it.
fn control<'a>(window: &'a Harness<'_, App>, label: &'a str) -> egui_kittest::Node<'a> {
    window
        .query_all_by_label(label)
        .find(|node| node.accesskit_node().role() != egui::Role::Label)
        .unwrap_or_else(|| panic!("no {label:?} to click"))
}

fn click(window: &mut Harness<'_, App>, label: &str) {
    control(window, label).click();
    window.run_steps(3);
}

fn connect_to(window: &mut Harness<'_, App>, address: &str) {
    control(window, "Address of the server").focus();
    window.run_steps(2);
    control(window, "Address of the server").type_text(address);
    window.run_steps(2);
    click(window, "Connect");
}

#[test]
fn the_first_start_offers_three_choices_and_installs_nothing() {
    let computer = Computer::new(FakeNetwork::default());
    let mut window = computer.start(Language::English);
    window.run_steps(2);
    for choice in [
        "Install a new server",
        "Connect to an existing server",
        "Try the demo",
    ] {
        assert!(
            window.query_all_by_label(choice).next().is_some(),
            "{choice}"
        );
    }
    click(&mut window, "Try the demo");
    assert_eq!(*computer.desktop.opened.lock().unwrap(), [DEMO]);
    assert_eq!(std::fs::read_dir(&computer.settings).unwrap().count(), 0);
}

#[test]
fn german_is_kept_for_the_next_start() {
    let computer = Computer::new(FakeNetwork::default());
    let mut window = computer.start(Language::English);
    window.run_steps(2);
    click(&mut window, "Deutsch");
    assert!(
        window
            .query_all_by_label("Neuen Server installieren")
            .next()
            .is_some()
    );
    let mut window = computer.start(Language::English);
    window.run_steps(2);
    assert!(
        window
            .query_all_by_label("Demo ausprobieren")
            .next()
            .is_some()
    );
}

#[test]
fn a_returning_person_opens_the_server_with_one_click() {
    let computer = Computer::new(FakeNetwork {
        public: vec!["nabs.example.com"],
        ..FakeNetwork::default()
    });
    let mut window = computer.start(Language::English);
    window.run_steps(2);
    click(&mut window, "Connect to an existing server");
    connect_to(&mut window, "https://nabs.example.com/orders");
    wait_for(&mut window, "Ready");

    let mut window = computer.start(Language::English);
    wait_for(&mut window, "Ready");
    click(&mut window, "Open");
    assert_eq!(
        *computer.desktop.opened.lock().unwrap(),
        ["https://nabs.example.com"]
    );
}

#[test]
fn an_unknown_certificate_needs_the_persons_confirmation() {
    let computer = Computer::new(FakeNetwork {
        private: vec![("nabs-shop.local", b"synthetic")],
        ..FakeNetwork::default()
    });
    let code = Certificate::new(b"synthetic".to_vec()).security_code();
    let mut window = computer.start(Language::English);
    window.run_steps(2);
    click(&mut window, "Connect to an existing server");
    connect_to(&mut window, "nabs-shop.local");
    wait_for(&mut window, &code);
    // Cancelling remembers nothing.
    click(&mut window, "Cancel");
    assert!(window.state().config.servers.is_empty());
    click(&mut window, "Connect");
    wait_for(&mut window, &code);
    click(&mut window, "The codes match");
    wait_for(&mut window, "Ready");

    // After a restart the server is still trusted, and only this one.
    let mut window = computer.start(Language::English);
    wait_for(&mut window, "Ready");
    click(&mut window, "Prepare the browser");
    wait_for(&mut window, "Restart the browser");
    assert!(computer.desktop.trusted.lock().unwrap()[0].ends_with("nabs-shop.local"));
    window.run_steps(2);
    assert!(
        window
            .query_all_by_label("Prepare the browser")
            .next()
            .is_none()
    );
}

#[test]
fn a_changed_certificate_is_not_taken_silently() {
    let mut computer = Computer::new(FakeNetwork {
        private: vec![("nabs-shop.local", b"first")],
        ..FakeNetwork::default()
    });
    let mut window = computer.start(Language::English);
    window.run_steps(2);
    click(&mut window, "Connect to an existing server");
    connect_to(&mut window, "nabs-shop.local");
    wait_for(&mut window, "The codes match");
    click(&mut window, "The codes match");
    wait_for(&mut window, "Ready");

    computer.network = Arc::new(FakeNetwork {
        private: vec![("nabs-shop.local", b"second")],
        ..FakeNetwork::default()
    });
    let mut window = computer.start(Language::English);
    wait_for(&mut window, "has changed");
    click(&mut window, "Compare the security code");
    let code = Certificate::new(b"second".to_vec()).security_code();
    wait_for(&mut window, &code);
}

#[test]
fn problems_are_explained_and_nothing_is_saved() {
    let computer = Computer::new(FakeNetwork {
        broken: vec![
            ("off.example.com", NetworkError::NoAnswer),
            ("old.example.com", NetworkError::Expired),
            ("other.example.com", NetworkError::WrongName),
            ("router.example.com", NetworkError::NotNabs),
        ],
        ..FakeNetwork::default()
    });
    for (address, message) in [
        ("http://nabs.example.com", "must start with https"),
        ("admin:secret@nabs.example.com", "Leave out the user name"),
        ("nabs example", "not a valid address"),
        ("off.example.com", "does not answer"),
        ("old.example.com", "has expired"),
        ("other.example.com", "does not belong"),
        ("router.example.com", "not Not Another Business System"),
        ("missing.example.com", "cannot find the name"),
    ] {
        let mut window = computer.start(Language::English);
        window.run_steps(2);
        click(&mut window, "Connect to an existing server");
        connect_to(&mut window, address);
        wait_for(&mut window, message);
        assert!(window.state().config.servers.is_empty(), "{address}");
    }
}

#[test]
fn several_servers_with_one_default() {
    let computer = Computer::new(FakeNetwork {
        public: vec!["one.example.com", "two.example.com"],
        ..FakeNetwork::default()
    });
    let mut window = computer.start(Language::English);
    window.run_steps(2);
    click(&mut window, "Connect to an existing server");
    connect_to(&mut window, "one.example.com");
    wait_for(&mut window, "Ready");
    click(&mut window, "Add a server");
    connect_to(&mut window, "two.example.com");
    wait_for(&mut window, "Other servers");
    click(&mut window, "Use as default");

    let mut window = computer.start(Language::English);
    wait_for(&mut window, "Ready");
    let config = &window.state().config;
    assert_eq!(config.servers.len(), 2);
    assert_eq!(
        config.default_server().unwrap().address.host(),
        "two.example.com"
    );
    // Removing asks first and touches only this computer's list.
    click(&mut window, "Remove");
    assert_eq!(window.state().config.servers.len(), 2);
    click(&mut window, "Remove");
    assert_eq!(window.state().config.servers.len(), 1);
}

fn announced(name: &str, host: &str) -> Discovered {
    Discovered {
        name: name.into(),
        address: Address::new(host, 443).unwrap(),
        ip: Some([192, 168, 1, 5].into()),
    }
}

#[test]
fn a_server_found_in_the_network_is_not_trusted_for_that() {
    let mut computer = Computer::new(FakeNetwork {
        private: vec![("office.local", b"office"), ("shop.local", b"shop")],
        ..FakeNetwork::default()
    });
    computer.discovery = Arc::new(FakeDiscovery(vec![
        announced("office", "office.local"),
        announced("shop", "shop.local"),
    ]));
    let mut window = computer.start(Language::English);
    window.run_steps(2);
    // Finding a server neither connects nor installs anything.
    assert!(window.query_all_by_label("shop").next().is_none());
    click(&mut window, "Connect to an existing server");
    wait_for(&mut window, "office");
    click(&mut window, "shop");
    wait_for(&mut window, "Is this your server?");
    wait_for(
        &mut window,
        &Certificate::new(b"shop".to_vec()).security_code(),
    );
    click(&mut window, "The codes match");
    wait_for(&mut window, "Ready");
    assert!(window.state().config.servers.len() == 1 && window.state().search.is_none());
}

#[test]
fn a_found_server_with_an_unknown_name_comes_with_its_address() {
    let mut computer = Computer::new(FakeNetwork::default());
    computer.discovery = Arc::new(FakeDiscovery(vec![announced("shop", "shop.local")]));
    let mut window = computer.start(Language::English);
    window.run_steps(2);
    click(&mut window, "Connect to an existing server");
    wait_for(&mut window, "shop.local");
    click(&mut window, "shop");
    wait_for(&mut window, "does not find the name shop.local itself");
    wait_for(&mut window, "192.168.1.5 shop.local");
}

/// The pages for the server on this computer, with a script in place of nabsctl.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod server_pages {
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

    use super::*;

    /// Answers like nabsctl, remembers what it was asked to change in `calls`, and does what
    /// the files `doctor.json`, `status.json`, `release.json` and `fail-COMMAND` say.
    const NABSCTL: &str = r#"#!/bin/sh
here=$(dirname "$0")
platform=$6
shift 6
case "$1 $2" in
  "doctor "*) cat "$here/doctor.json"; exit 0 ;;
  "status "*) cat "$here/status.json"; exit 0 ;;
  "release check") cat "$here/release.json"; exit 0 ;;
esac
echo "$*" >> "$here/calls"
if [ -f "$here/fail-$1" ]; then
  echo "pulling images, password first-password" >&2
  cat "$here/fail-$1" >&2
  exit 9
fi
case "$1 $2" in
  "init "*)
    mkdir -p "$platform/.nabs/stack/tls"
    echo first-password > "$platform/.nabs/stack/admin-password"
    cp "$here/ca.pem" "$platform/.nabs/stack/tls/ca.pem" ;;
  "backup create")
    mkdir -p "$platform/.nabs/backups/20261230T100000Z"
    echo '{}' > "$platform/.nabs/backups/20261230T100000Z/backup.json" ;;
esac
echo '{}'
"#;
    const STATUS: &str = r#"{"url":"https://nabs.localhost","release":"2026.12.30.1","maintenance":false,"last_backup_at":null,"health":{"condition":"CONDITION","ready":30,"total":31,"failed":["sales"]}}"#;

    struct Host {
        computer: Computer,
        dir: tempfile::TempDir,
    }

    impl Host {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let program = dir.path().join("nabsctl");
            fs::write(&program, NABSCTL).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            let ca = b"synthetic authority";
            fs::write(
                dir.path().join("ca.pem"),
                "-----BEGIN CERTIFICATE-----\nc3ludGhldGljIGF1dGhvcml0eQ==\n-----END CERTIFICATE-----\n",
            )
            .unwrap();
            let mut computer = Computer::new(FakeNetwork {
                private: vec![("nabs.localhost", ca)],
                ..FakeNetwork::default()
            });
            computer.nabsctl = Some(program);
            let host = Self { computer, dir };
            host.doctor("");
            host.condition("running");
            host
        }

        fn write(&self, name: &str, text: &str) {
            // Replaced at once: the launcher may be reading it.
            let pending = self.dir.path().join("pending");
            fs::write(&pending, text).unwrap();
            fs::rename(pending, self.dir.path().join(name)).unwrap();
        }

        fn doctor(&self, problems: &str) {
            self.write(
                "doctor.json",
                &format!(r#"{{"ready":true,"problems":[{problems}],"installations":[]}}"#),
            );
        }

        fn condition(&self, condition: &str) {
            self.write("status.json", &STATUS.replace("CONDITION", condition));
        }

        fn calls(&self) -> Vec<String> {
            fs::read_to_string(self.dir.path().join("calls"))
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
        }

        fn platform(&self) -> PathBuf {
            self.dir.path().join("shop/nabs")
        }

        /// Go through the wizard to the installation.
        fn install(&self) -> Harness<'static, App> {
            let mut window = self.computer.start(Language::English);
            window.run_steps(2);
            click(&mut window, "Install a new server");
            wait_for(&mut window, "This computer is ready");
            click(&mut window, "Continue");
            click(&mut window, "Advanced settings");
            window.run_steps(30);
            replace(&mut window, "Folder", self.platform().to_str().unwrap());
            click(&mut window, "Install now");
            window
        }
    }

    fn replace(window: &mut Harness<'_, App>, label: &str, text: &str) {
        control(window, label).focus();
        window.run_steps(2);
        window.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        window.run_steps(2);
        control(window, label).type_text(text);
        window.run_steps(2);
    }

    /// Wait until the server's page can take the next order.
    fn finished(window: &mut Harness<'_, App>) {
        for _ in 0..500 {
            window.run_steps(2);
            if window.state().is_idle() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the operation did not end");
    }

    fn shows(window: &Harness<'_, App>, text: &str) -> bool {
        window.query_all_by_label_contains(text).next().is_some()
    }

    #[test]
    fn a_server_is_installed_and_explains_the_first_sign_in() {
        let host = Host::new();
        let mut window = host.install();
        wait_for(&mut window, "Not Another Business System is installed");
        assert_eq!(
            host.calls(),
            [
                "release fetch",
                // Without a choice, only this computer gets access.
                "init --host nabs.localhost --port 443 --listen 127.0.0.1",
                "up --profile all --wait-timeout 1200",
            ]
        );
        finished(&mut window);
        assert!(!shows(&window, "first-password"));
        click(&mut window, "Show the password");
        assert!(shows(&window, "first-password"));
        click(&mut window, "Done, hide this");
        assert!(!shows(&window, "first-password"));
        assert!(shows(&window, "Only this computer can open the server"));
        assert!(host.computer.desktop.announced.lock().unwrap().is_none());

        // The next start shows the server like any other, with its page one click away.
        let mut window = host.computer.start(Language::English);
        wait_for(&mut window, "Ready");
        click(&mut window, "Manage the server");
        wait_for(&mut window, "Running, all services are ready");
        assert!(!shows(&window, "Sign in for the first time"));
    }

    #[test]
    fn access_from_the_network_is_the_persons_choice() {
        let host = Host::new();
        let mut window = host.computer.start(Language::English);
        window.run_steps(2);
        click(&mut window, "Install a new server");
        wait_for(&mut window, "This computer is ready");
        click(&mut window, "Continue");
        click(&mut window, "This and other computers in the network");
        click(&mut window, "Advanced settings");
        window.run_steps(30);
        replace(&mut window, "Name in the network", "nabs.localhost");
        replace(&mut window, "Port", "0");
        replace(&mut window, "Folder", host.platform().to_str().unwrap());
        click(&mut window, "Install now");
        assert!(shows(&window, "from 1 to 65535"));
        assert!(host.calls().is_empty());
        replace(&mut window, "Port", "443");
        click(&mut window, "Other computers find it by themselves");
        click(&mut window, "Install now");
        wait_for(&mut window, "Not Another Business System is installed");
        assert_eq!(
            host.calls()[1],
            "init --host nabs.localhost --port 443 --listen 0.0.0.0"
        );
        let code = Certificate::new(b"synthetic authority".to_vec()).security_code();
        wait_for(&mut window, &code);
        let announced = || host.computer.desktop.announced.lock().unwrap().clone();
        assert!(announced().unwrap().ends_with("stack/bin/nabsctl"));
        click(&mut window, "Other computers find it by themselves");
        assert_eq!(announced(), None);
    }

    #[test]
    fn missing_requirements_stop_the_wizard_with_a_way_out() {
        let host = Host::new();
        host.doctor(
            r#"{"code":"docker_missing","message":"","blocking":true},
               {"code":"docker_permission","message":"","blocking":true},
               {"code":"curl_missing","message":"","blocking":true},
               {"code":"port_in_use","message":"","blocking":true,"port":443},
               {"code":"low_memory","message":"","blocking":false}"#,
        );
        let mut window = host.computer.start(Language::English);
        window.run_steps(2);
        click(&mut window, "Install a new server");
        wait_for(&mut window, "Docker is missing");
        assert!(shows(&window, "usermod -aG docker"));
        assert!(shows(&window, "sudo apt install curl"));
        assert!(shows(&window, "less than 8 GB"));
        assert!(!shows(&window, "Continue"));

        // The person installed Docker; a taken port is no obstacle, another one is suggested.
        host.doctor(r#"{"code":"port_in_use","message":"","blocking":true,"port":443}"#);
        click(&mut window, "Check again");
        wait_for(&mut window, "This computer is ready");
        assert!(shows(&window, "already uses port 443"));
        click(&mut window, "Continue");
        assert_eq!(window.state().wizard_port(), "8443");
        assert!(host.calls().is_empty());
    }

    #[test]
    fn an_interrupted_installation_goes_on_without_replacing_anything() {
        let host = Host::new();
        host.write(
            "fail-up",
            r#"{"code":"compose_failed","message":"docker compose up failed"}"#,
        );
        let mut window = host.install();
        wait_for(&mut window, "The installation stopped");
        assert!(shows(&window, "Some services did not start"));
        click(&mut window, "Technical details");
        window.run_steps(30);
        assert!(shows(&window, "pulling images"));
        assert!(!shows(&window, "first-password"), "details show no secret");
        let settings = host.computer.settings.path().join("config.json");
        assert!(
            !fs::read_to_string(&settings)
                .unwrap()
                .contains("first-password")
        );

        // The launcher starts again later and goes on with the same settings. The services
        // that did start hold the ports.
        fs::remove_file(host.dir.path().join("fail-up")).unwrap();
        host.write(
            "doctor.json",
            &format!(
                r#"{{"problems":[
                    {{"code":"port_in_use","message":"","blocking":true,"port":443}},
                    {{"code":"port_in_use","message":"","blocking":true,"port":8444}}
                ],"installations":[{{"directory":{:?}}}]}}"#,
                host.platform()
            ),
        );
        let mut window = host.computer.start(Language::English);
        window.run_steps(2);
        click(&mut window, "Continue the installation");
        wait_for(&mut window, "This computer is ready");
        assert!(!shows(&window, "already"));
        click(&mut window, "Continue");
        wait_for(&mut window, "Not Another Business System is installed");
        let calls = host.calls();
        assert_eq!(calls[..3], calls[3..]);
        assert!(!fs::read_to_string(&settings).unwrap().contains("pending"));
    }

    #[test]
    fn an_existing_installation_is_managed_and_not_replaced() {
        let host = Host::new();
        let platform = host.platform();
        fs::create_dir_all(platform.join(".nabs/stack/tls")).unwrap();
        fs::copy(
            host.dir.path().join("ca.pem"),
            platform.join(".nabs/stack/tls/ca.pem"),
        )
        .unwrap();
        host.write(
            "doctor.json",
            &format!(
                r#"{{"problems":[],"installations":[{{"directory":{platform:?}}},{{"directory":null}}]}}"#
            ),
        );
        let mut window = host.computer.start(Language::English);
        window.run_steps(2);
        click(&mut window, "Install a new server");
        wait_for(&mut window, "is already installed on this computer");
        assert!(shows(&window, "The launcher does not touch it"));
        click(&mut window, "Manage it here");
        wait_for(&mut window, "Running, all services are ready");
        assert!(host.calls().is_empty());
    }

    #[test]
    fn a_maintenance_left_on_is_ended_with_a_click() {
        let host = Host::new();
        let mut window = host.install();
        wait_for(&mut window, "Running, all services are ready");
        assert!(!shows(&window, "End the maintenance"));
        host.write(
            "status.json",
            &STATUS
                .replace("CONDITION", "running")
                .replace(r#""maintenance":false"#, r#""maintenance":true"#),
        );
        click(&mut window, "Look for updates");
        wait_for(&mut window, "End the maintenance");
        host.condition("running");
        click(&mut window, "End the maintenance");
        wait_for(&mut window, "Running, all services are ready");
        assert_eq!(host.calls().last().unwrap(), "maintenance off");
    }

    #[test]
    fn the_server_stops_starts_backs_up_and_updates_after_a_question() {
        let host = Host::new();
        let mut window = host.install();
        wait_for(&mut window, "Running, all services are ready");
        let before = host.calls().len();

        click(&mut window, "Stop");
        assert!(shows(&window, "Stop the server?"));
        click(&mut window, "Cancel");
        assert_eq!(host.calls().len(), before);
        click(&mut window, "Stop");
        host.condition("stopped");
        click(&mut window, "Stop");
        wait_for(&mut window, "Stopped");
        host.condition("running");
        click(&mut window, "Start");
        finished(&mut window);
        click(&mut window, "Restart");
        click(&mut window, "Restart");
        finished(&mut window);

        click(&mut window, "Back up now");
        click(&mut window, "Back up now");
        wait_for(&mut window, "The backup is complete");
        click(&mut window, "Check the last backup");
        wait_for(&mut window, "complete and unchanged");
        click(&mut window, "Open the backups");
        assert!(host.computer.desktop.opened.lock().unwrap()[0].ends_with("nabs/.nabs/backups"));

        host.write(
            "release.json",
            r#"{"latest":"2026.12.31.1","update_available":true,"whats_new":[{"changes":[{"text":"Orders open faster."}]}]}"#,
        );
        click(&mut window, "Look for updates");
        wait_for(&mut window, "Install version 2026.12.31.1?");
        host.write(
            "fail-release",
            r#"{"code":"update_rolled_back","message":"the previous one runs again"}"#,
        );
        click(&mut window, "Install the update");
        assert!(shows(&window, "first makes a backup"));
        click(&mut window, "Install the update");
        wait_for(&mut window, "the previous one runs again. Nothing is lost");
        click(&mut window, "Details for support");
        assert!(shows(&window, "update_rolled_back"));
        assert!(!shows(&window, "first-password"));

        let bundle = host.platform().join(".nabs/backups/20261230T100000Z");
        assert_eq!(
            host.calls()[before..],
            [
                "down",
                "start",
                "down",
                "start",
                "backup create",
                &format!("backup verify {}", bundle.display()),
                "release install",
            ]
        );
    }

    #[test]
    fn root_installs_nothing() {
        let host = Host::new();
        let mut window = host.computer.start(Language::English);
        window.state_mut().root = true;
        window.run_steps(2);
        click(&mut window, "Install a new server");
        window.run_steps(5);
        assert!(shows(&window, "not as administrator"));
        assert!(!shows(&window, "Continue"));
    }
}
