//! Every text of the launcher in English and German; a missing translation does not compile.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "en")]
    English,
    #[serde(rename = "de")]
    German,
}

impl Language {
    /// The desktop's language; English unless it is German.
    pub fn of_desktop() -> Self {
        Self::of_locale(&sys_locale::get_locale().unwrap_or_default())
    }

    fn of_locale(locale: &str) -> Self {
        match locale.split(['-', '_', '.']).next() {
            Some(language) if language.eq_ignore_ascii_case("de") => Self::German,
            _ => Self::English,
        }
    }
}

/// `text` with `{}` replaced by `value`.
pub fn fill(text: &str, value: impl std::fmt::Display) -> String {
    text.replacen("{}", &value.to_string(), 1)
}

macro_rules! texts {
    ($($name:ident: $english:literal, $german:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Text { $($name),* }

        impl Text {
            pub fn get(self, language: Language) -> &'static str {
                match (self, language) {
                    $((Self::$name, Language::English) => $english,
                      (Self::$name, Language::German) => $german,)*
                }
            }

            #[cfg(test)]
            const ALL: &[Self] = &[$(Self::$name),*];
        }
    };
}

texts! {
    // First start
    Welcome: "Welcome", "Willkommen";
    WelcomeQuestion: "How would you like to start?", "Wie möchtest du starten?";
    Install: "Install a new server", "Neuen Server installieren";
    InstallHint: "Set up Not Another Business System on this computer.",
        "Richte Not Another Business System auf diesem Computer ein.";
    Connect: "Connect to an existing server", "Mit einem vorhandenen Server verbinden";
    ConnectHint: "Someone in your company has already set it up.",
        "In deiner Firma ist er schon eingerichtet.";
    Demo: "Try the demo", "Demo ausprobieren";
    DemoHint: "Opens in your browser. Nothing is installed.",
        "Öffnet sich im Browser. Es wird nichts installiert.";
    Back: "Back", "Zurück";
    Cancel: "Cancel", "Abbrechen";

    // Install on a computer that cannot be a server
    InstallElsewhere: "This computer cannot be the server", "Dieser Computer kann nicht der Server sein";
    InstallElsewhereDetails: "The server runs on a Linux computer with Docker: a small PC in the office, a server or a rented one. Set it up there once, then connect this computer to it.",
        "Der Server läuft auf einem Linux-Computer mit Docker: einem kleinen PC im Büro, einem Server oder einem gemieteten. Richte ihn dort einmal ein und verbinde dann diesen Computer damit.";
    InstallGuide: "Open the installation guide", "Installationsanleitung öffnen";
    InstallGuideUrl: "https://notbs.org/en/docs/install/", "https://notbs.org/de/docs/install/";

    // Installation: what the computer needs
    WizardTitle: "Install a server", "Server installieren";
    StepOf: "Step {} of 3", "Schritt {} von 3";
    HostChecking: "Checking this computer …", "Dieser Computer wird geprüft …";
    HostReady: "This computer is ready.", "Dieser Computer ist bereit.";
    HostNotReady: "Something is still missing", "Es fehlt noch etwas";
    HostNotReadyHint: "Do the following, then check again. The launcher does not install or change anything on the system itself.",
        "Erledige Folgendes und prüfe dann erneut. Der Launcher installiert oder ändert selbst nichts am System.";
    HostWarnings: "It can work anyway, but:", "Es geht trotzdem, aber:";
    ContinueNext: "Continue", "Weiter";
    AlreadyInstalled: "Not Another Business System is already installed on this computer.",
        "Not Another Business System ist auf diesem Computer schon installiert.";
    AlreadyInstalledUnknown: "This computer still holds the data of an installation whose folder is not known. The launcher does not touch it.",
        "Auf diesem Computer liegen noch Daten einer Installation, deren Ordner nicht bekannt ist. Der Launcher rührt sie nicht an.";
    ManageExisting: "Manage it here", "Hier verwalten";
    RunAsUser: "Start the launcher with your own account, not as administrator (root).",
        "Starte den Launcher mit deinem eigenen Konto, nicht als Administrator (root).";
    NeedSystem: "The server needs Linux on a computer with an Intel or AMD processor (x86-64).",
        "Der Server braucht Linux auf einem Computer mit Intel- oder AMD-Prozessor (x86-64).";
    NeedDocker: "Docker is missing. Install Docker Engine with the Compose plugin:",
        "Docker fehlt. Installiere die Docker Engine mit dem Compose-Plugin:";
    NeedCompose: "The Compose plugin of Docker is missing or older than 2.22. Install the current one:",
        "Das Compose-Plugin von Docker fehlt oder ist älter als 2.22. Installiere das aktuelle:";
    NeedNewerDocker: "Docker is older than version 24. Install the current one:",
        "Docker ist älter als Version 24. Installiere die aktuelle:";
    NeedDaemon: "Docker is installed but not running. Start it:", "Docker ist installiert, läuft aber nicht. Starte es:";
    NeedPermission: "Your account may not use Docker yet. Add it to the group “docker”, then sign out and in again. Members of this group can control the whole computer.",
        "Dein Konto darf Docker noch nicht benutzen. Nimm es in die Gruppe „docker“ auf, dann melde dich ab und wieder an. Mitglieder dieser Gruppe können den ganzen Computer steuern.";
    NeedGit: "Git is missing. Install it:", "Git fehlt. Installiere es:";
    NeedCurl: "curl is missing. Install it:", "curl fehlt. Installiere es:";
    NeedPort: "Another program already uses port {}. Close it, or keep the other port that the advanced settings now suggest.",
        "Ein anderes Programm benutzt schon den Port {}. Beende es, oder lass den anderen Port stehen, den die erweiterten Einstellungen dann vorschlagen.";
    NeedAdminPort: "Another program already uses port {}, which the server needs. Close that program.",
        "Ein anderes Programm benutzt schon den Port {}, den der Server braucht. Beende dieses Programm.";
    LowMemory: "This computer has less than 8 GB of memory. Not Another Business System may be slow.",
        "Dieser Computer hat weniger als 8 GB Arbeitsspeicher. Not Another Business System kann langsam sein.";
    LowDisk: "Less than 20 GB of disk space are free.", "Es sind weniger als 20 GB Speicherplatz frei.";

    // Installation: settings
    SettingsTitle: "Who will use it?", "Wer soll damit arbeiten?";
    OnlyHere: "Only this computer", "Nur dieser Computer";
    OnlyHereHint: "No other computer can reach it.", "Kein anderer Computer kommt heran.";
    WholeNetwork: "This and other computers in the network", "Dieser und andere Computer im Netzwerk";
    WholeNetworkHint: "Everyone still needs a user account to sign in.",
        "Zum Anmelden braucht trotzdem jeder ein Benutzerkonto.";
    Announce: "Other computers find it by themselves", "Andere Computer finden ihn von selbst";
    AnnounceHint: "The launcher there then shows it. The network learns its name and port, nothing else.",
        "Der Launcher dort zeigt ihn dann an. Das Netzwerk erfährt seinen Namen und Port, sonst nichts.";
    AnnounceFailed: "Other computers cannot find the server by themselves: the service could not be started. They can still connect with its address.",
        "Andere Computer finden den Server nicht von selbst: Der Dienst ließ sich nicht starten. Mit seiner Adresse können sie sich trotzdem verbinden.";
    DemoData: "Add example data to try it out", "Beispieldaten zum Ausprobieren anlegen";
    DemoDataHint: "Invented companies with articles, customers and orders.",
        "Erfundene Firmen mit Artikeln, Kunden und Aufträgen.";
    Advanced: "Advanced settings", "Erweiterte Einstellungen";
    HostName: "Name in the network", "Name im Netzwerk";
    Port: "Port", "Port";
    Directory: "Folder", "Ordner";
    SettingsFixed: "The name, port and access cannot be changed later without installing again.",
        "Name, Port und Zugriff lassen sich später nur mit einer neuen Installation ändern.";
    EarlyDevelopment: "Not Another Business System is still in early development. Use invented data only.",
        "Not Another Business System ist noch in früher Entwicklung. Benutze nur erfundene Daten.";
    InstallNow: "Install now", "Jetzt installieren";
    HostNameInvalid: "The name needs at least one dot, such as nabs.example.com.",
        "Der Name braucht mindestens einen Punkt, zum Beispiel nabs.example.com.";
    PortInvalid: "The port is a number from 1 to 65535.", "Der Port ist eine Zahl von 1 bis 65535.";
    DirectoryInvalid: "Give the full path of a folder without quotation marks or colons.",
        "Gib den ganzen Pfad eines Ordners ohne Anführungszeichen und Doppelpunkte an.";

    // Installation: progress
    ProgressTitle: "Installing", "Wird installiert";
    ProgressHint: "This takes 5 to 20 minutes, depending on your internet connection. You can keep working meanwhile.",
        "Das dauert je nach Internetverbindung 5 bis 20 Minuten. Du kannst solange weiterarbeiten.";
    StepRelease: "Fetch the current release", "Aktuelle Version holen";
    StepConfiguration: "Create passwords and certificates", "Passwörter und Zertifikate erzeugen";
    StepServices: "Download and start the services", "Dienste herunterladen und starten";
    StepDemoData: "Add example data", "Beispieldaten anlegen";
    StepVerification: "Check that everything works", "Prüfen, ob alles läuft";
    Downloading: "Downloading …", "Wird heruntergeladen …";
    ServicesReady: "{} of {} services are ready", "{} von {} Diensten sind bereit";
    Elapsed: "{} min so far", "Bisher {} min";
    InstallFailed: "The installation stopped", "Die Installation wurde unterbrochen";
    InstallFailedHint: "Nothing is lost. Try again and it goes on where it stopped.",
        "Es ist nichts verloren. Versuche es noch einmal, dann geht es an derselben Stelle weiter.";
    TryAgain: "Try again", "Noch einmal versuchen";
    ShowDetails: "Technical details", "Technische Einzelheiten";
    ResumeTitle: "Continue the installation", "Installation fortsetzen";
    ResumeHint: "It has begun but not finished.", "Sie wurde begonnen, aber nicht beendet.";
    StillWorking: "The launcher is still working. If you close it now, the current step goes on in the background. Close it again to leave.",
        "Der Launcher arbeitet noch. Wenn du ihn jetzt schließt, läuft der aktuelle Schritt im Hintergrund weiter. Schließe ihn noch einmal, um ihn zu verlassen.";

    // The server on this computer
    ManageTitle: "Server on this computer", "Server auf diesem Computer";
    Manage: "Manage the server", "Server verwalten";
    Installed: "Not Another Business System is installed.", "Not Another Business System ist installiert.";
    FirstSignIn: "Sign in for the first time", "Zum ersten Mal anmelden";
    FirstSignInHint: "Open Not Another Business System and sign in as “admin” with this password. It asks you for a new one at once.",
        "Öffne Not Another Business System und melde dich als „admin“ mit diesem Passwort an. Du wirst gleich nach einem neuen gefragt.";
    ShowPassword: "Show the password", "Passwort anzeigen";
    HidePassword: "Hide the password", "Passwort verbergen";
    SignedIn: "Done, hide this", "Erledigt, ausblenden";
    OtherComputers: "Connect other computers", "Andere Computer verbinden";
    OtherComputersHint: "Start the launcher there, choose “Connect to an existing server” and take {}. Compare this security code:",
        "Starte dort den Launcher, wähle „Mit einem vorhandenen Server verbinden“ und nimm {}. Vergleiche diesen Sicherheitscode:";
    OnlyHereNote: "Only this computer can open the server. Other computers need a new installation with access from the network.",
        "Nur dieser Computer kann den Server öffnen. Für andere Computer braucht es eine neue Installation mit Zugriff aus dem Netzwerk.";
    NameUnknownHere: "This computer does not find the name {} itself. Run this once in a terminal so that the browser here opens it:",
        "Dieser Computer findet den Namen {} selbst nicht. Führe das einmal in einem Terminal aus, damit der Browser hier ihn öffnet:";
    ConditionStopped: "Stopped", "Angehalten";
    ConditionStarting: "Starting: {} of {} services are ready", "Startet: {} von {} Diensten sind bereit";
    ConditionRunning: "Running, all services are ready", "Läuft, alle Dienste sind bereit";
    ConditionDegraded: "Running with problems: {}", "Läuft mit Problemen: {}";
    Version: "Version", "Version";
    UnknownVersion: "unknown", "unbekannt";
    LastBackup: "Last backup", "Letzte Sicherung";
    NoBackup: "none yet", "noch keine";
    JustNow: "just now", "gerade eben";
    MinutesAgo: "{} min ago", "vor {} min";
    HoursAgo: "{} h ago", "vor {} Std.";
    DaysAgo: "{} days ago", "vor {} Tagen";
    Start: "Start", "Starten";
    Stop: "Stop", "Anhalten";
    Restart: "Restart", "Neu starten";
    StopQuestion: "Stop the server?", "Server anhalten?";
    RestartQuestion: "Restart the server?", "Server neu starten?";
    InterruptsWork: "Nobody can work with Not Another Business System meanwhile. The data stays.",
        "Solange kann niemand mit Not Another Business System arbeiten. Die Daten bleiben erhalten.";
    Upkeep: "Backup and updates", "Sicherung und Updates";
    Backup: "Back up now", "Jetzt sichern";
    BackupQuestion: "Back up now?", "Jetzt sichern?";
    BackupHint: "The server stops for a few minutes during the backup and then starts again.",
        "Der Server hält für die Sicherung ein paar Minuten an und startet dann wieder.";
    VerifyBackup: "Check the last backup", "Letzte Sicherung prüfen";
    OpenBackups: "Open the backups", "Sicherungen öffnen";
    BackupDone: "The backup is complete. Copy its folder to another disk or computer. It contains all data and passwords, so keep it safe.",
        "Die Sicherung ist fertig. Kopiere ihren Ordner auf eine andere Platte oder einen anderen Computer. Er enthält alle Daten und Passwörter, also bewahre ihn sicher auf.";
    BackupIntact: "The last backup is complete and unchanged.", "Die letzte Sicherung ist vollständig und unverändert.";
    CheckUpdates: "Look for updates", "Nach Updates suchen";
    UpToDate: "The server has the newest version.", "Der Server hat die neueste Version.";
    UpdateQuestion: "Install version {}?", "Version {} installieren?";
    UpdateHint: "The launcher first makes a backup. Nobody can work meanwhile; this takes about 10 to 20 minutes. If the new version does not start, the previous one comes back.",
        "Der Launcher legt zuerst eine Sicherung an. Solange kann niemand arbeiten; das dauert etwa 10 bis 20 Minuten. Startet die neue Version nicht, kommt die bisherige zurück.";
    WhatsNew: "What is new", "Das ist neu";
    InstallUpdate: "Install the update", "Update installieren";
    UpdateDone: "The update is installed.", "Das Update ist installiert.";
    OpenDirectory: "Open the folder", "Ordner öffnen";
    Diagnostics: "Details for support", "Angaben für die Hilfe";
    DiagnosticsHint: "Without passwords. Check the text before you pass it on.",
        "Ohne Passwörter. Sieh dir den Text an, bevor du ihn weitergibst.";
    Working: "Working … this can take a few minutes.", "Läuft … das kann ein paar Minuten dauern.";
    WorkingBackup: "Backing up …", "Wird gesichert …";
    WorkingDownload: "Fetching the new version …", "Die neue Version wird geholt …";

    // Problems of the server on this computer
    FailDownload: "The download failed. Check the internet connection.",
        "Das Herunterladen hat nicht geklappt. Prüfe die Internetverbindung.";
    FailChecksum: "The downloaded program does not match its checksum and was not used. Try again in a few minutes.",
        "Das heruntergeladene Programm passt nicht zu seiner Prüfsumme und wurde nicht benutzt. Versuche es in ein paar Minuten noch einmal.";
    FailOldProgram: "The published installation program is older than this launcher needs. Try again later, or use an older launcher.",
        "Das veröffentlichte Installationsprogramm ist älter, als dieser Launcher es braucht. Versuche es später noch einmal oder nimm einen älteren Launcher.";
    FailRunning: "Another operation is still running. Wait until it has finished.",
        "Ein anderer Vorgang läuft noch. Warte, bis er fertig ist.";
    FailConflict: "This folder already holds an installation with other settings. It stays unchanged. Use its settings or choose another folder.",
        "In diesem Ordner gibt es schon eine Installation mit anderen Einstellungen. Die bleibt unverändert. Nimm deren Einstellungen oder wähle einen anderen Ordner.";
    FailDirectory: "This folder already contains other files. Choose a new one.",
        "In diesem Ordner liegen schon andere Dateien. Wähle einen neuen.";
    FailServices: "Some services did not start. The technical details say which.",
        "Einige Dienste sind nicht gestartet. In den technischen Einzelheiten steht, welche.";
    FailDocker: "Docker does not answer. Is it running, and may your account use it?",
        "Docker antwortet nicht. Läuft es, und darf dein Konto es benutzen?";
    FailNoInstallation: "There is no installation the launcher can manage in this folder.",
        "In diesem Ordner gibt es keine Installation, die der Launcher verwalten kann.";
    FailBackupDamaged: "The backup is damaged or incomplete. Make a new one.",
        "Die Sicherung ist beschädigt oder unvollständig. Lege eine neue an.";
    FailSpace: "There is too little disk space. Nothing was changed.",
        "Es ist zu wenig Speicherplatz frei. Es wurde nichts geändert.";
    FailRolledBack: "The new version did not start, so the previous one runs again. Nothing is lost.",
        "Die neue Version ist nicht gestartet, deshalb läuft die bisherige wieder. Es ist nichts verloren.";
    FailRecovery: "The update failed and the previous version did not start either. Your data is in the backup made before. Ask for help with the details below.",
        "Das Update ist fehlgeschlagen und auch die bisherige Version ist nicht gestartet. Deine Daten sind in der Sicherung von vorher. Hol dir Hilfe mit den Angaben unten.";
    FailNotStarted: "The update did not start: another operation is running, the backup failed or files in the server's folder were changed. The version stays as it was.",
        "Das Update hat nicht begonnen: Ein anderer Vorgang läuft, die Sicherung ist fehlgeschlagen oder Dateien im Ordner des Servers wurden geändert. Die Version ist unverändert.";
    FailVerification: "The services run, but the server does not answer under its address yet. Try again in a minute.",
        "Die Dienste laufen, aber der Server antwortet noch nicht unter seiner Adresse. Versuche es in einer Minute noch einmal.";
    FailOther: "That did not work.", "Das hat nicht geklappt.";

    // Connect
    InNetwork: "Servers in this network", "Server in diesem Netzwerk";
    Searching: "Searching …", "Es wird gesucht …";
    SearchUnavailable: "This computer cannot search the network. Enter the address instead.",
        "Dieser Computer kann das Netzwerk nicht durchsuchen. Gib stattdessen die Adresse ein.";
    SearchHint: "A server shows here if finding it was turned on there. Otherwise, or from another network, enter its address.",
        "Ein Server erscheint hier, wenn das dort eingeschaltet wurde. Sonst oder aus einem anderen Netzwerk gibst du seine Adresse ein.";
    NameUnknownClient: "This computer does not find the name {} itself, but the server answered in the network. Add this line to the file {}, then connect again:",
        "Dieser Computer findet den Namen {} selbst nicht, aber der Server hat sich im Netzwerk gemeldet. Ergänze diese Zeile in der Datei {} und verbinde dich dann noch einmal:";
    ServerAddress: "Address of the server", "Adresse des Servers";
    AddressExample: "for example nabs.example.com", "zum Beispiel nabs.example.com";
    AddressHelp: "The person who installed the server knows it. It is the address you would open in the browser.",
        "Wer den Server installiert hat, kennt sie. Es ist die Adresse, die du im Browser öffnest.";
    ConnectNow: "Connect", "Verbinden";
    Checking: "Checking {} …", "{} wird geprüft …";

    // Trust
    TrustTitle: "Is this your server?", "Ist das dein Server?";
    TrustDetails: "{} uses its own certificate, which this computer does not know yet. Compare this security code with the one the launcher shows on the server, or ask the person who installed it.",
        "{} hat ein eigenes Zertifikat, das dieser Computer noch nicht kennt. Vergleiche diesen Sicherheitscode mit dem, den der Launcher auf dem Server zeigt, oder frag die Person, die ihn installiert hat.";
    SecurityCode: "Security code", "Sicherheitscode";
    TrustWarning: "If the codes differ, do not connect: another computer may be posing as your server.",
        "Sind die Codes verschieden, verbinde dich nicht: Ein anderer Computer könnte sich als dein Server ausgeben.";
    TrustConfirm: "The codes match", "Die Codes stimmen überein";

    // Home
    Open: "Open", "Öffnen";
    OpenHint: "Opens Not Another Business System in your browser.",
        "Öffnet Not Another Business System im Browser.";
    StatusChecking: "Checking …", "Wird geprüft …";
    StatusOnline: "Ready", "Bereit";
    StatusMaintenance: "Under maintenance", "Wird gerade gewartet";
    Reopen: "End the maintenance", "Wartung beenden";
    ReopenHint: "The services run, but everybody sees the maintenance page.",
        "Die Dienste laufen, aber alle sehen die Wartungsseite.";
    CheckAgain: "Check again", "Erneut prüfen";
    CompareAgain: "Compare the security code", "Sicherheitscode vergleichen";
    OtherServers: "Other servers", "Weitere Server";
    MakeDefault: "Use as default", "Als Standard verwenden";
    Remove: "Remove", "Entfernen";
    RemoveQuestion: "Remove {} from this list?", "{} aus dieser Liste entfernen?";
    RemoveDetails: "Only the entry on this computer goes away. The server and its data stay as they are.",
        "Nur der Eintrag auf diesem Computer verschwindet. Der Server und seine Daten bleiben, wie sie sind.";
    AddServer: "Add a server", "Server hinzufügen";
    Shortcut: "Create a shortcut", "Verknüpfung anlegen";
    ShortcutDone: "Shortcut created.", "Verknüpfung angelegt.";
    ShortcutFailed: "The shortcut could not be created.", "Die Verknüpfung konnte nicht angelegt werden.";

    // Browser certificate
    BrowserTitle: "Prepare the browser once", "Browser einmal vorbereiten";
    BrowserDetails: "Your browser does not know the certificate of this server yet and would show a warning.",
        "Dein Browser kennt das Zertifikat dieses Servers noch nicht und würde eine Warnung zeigen.";
    BrowserSetUp: "Prepare the browser", "Browser vorbereiten";
    BrowserDone: "Done. Restart the browser if it is open.", "Fertig. Starte den Browser neu, falls er offen ist.";
    BrowserNoTool: "This computer lacks the program “certutil” (package libnss3-tools). Install it and try again, or import this file in the certificate settings of your browser as an authority for websites:",
        "Auf diesem Computer fehlt das Programm „certutil“ (Paket libnss3-tools). Installiere es und versuche es noch einmal, oder importiere diese Datei in den Zertifikatseinstellungen deines Browsers als Zertifizierungsstelle für Websites:";
    BrowserFailed: "The browser could not be prepared. Import this file in the certificate settings of your browser as an authority for websites:",
        "Der Browser konnte nicht vorbereitet werden. Importiere diese Datei in den Zertifikatseinstellungen deines Browsers als Zertifizierungsstelle für Websites:";

    // Problems
    AddressEmpty: "Enter the address of the server.", "Gib die Adresse des Servers ein.";
    AddressNotHttps: "The address must start with https://.", "Die Adresse muss mit https:// beginnen.";
    AddressSignInData: "Leave out the user name and password. You sign in later in the browser.",
        "Lass Benutzername und Passwort weg. Du meldest dich später im Browser an.";
    AddressInvalid: "This is not a valid address.", "Das ist keine gültige Adresse.";
    NameNotFound: "This computer cannot find the name {}. Check the spelling and that you are in the same network.",
        "Dieser Computer findet den Namen {} nicht. Prüfe die Schreibweise und ob du im selben Netzwerk bist.";
    LocalNoAnswer: "The server on this computer is not running. You can start it under “Manage the server”.",
        "Der Server auf diesem Computer läuft nicht. Du kannst ihn unter „Server verwalten“ starten.";
    NoAnswer: "{} does not answer. Is the server switched on and in the same network?",
        "{} antwortet nicht. Ist der Server eingeschaltet und im selben Netzwerk?";
    Untrusted: "The certificate of {} has changed or is not known here.",
        "Das Zertifikat von {} hat sich geändert oder ist hier nicht bekannt.";
    Expired: "The certificate of {} has expired, or the clock of this computer is wrong.",
        "Das Zertifikat von {} ist abgelaufen, oder die Uhr dieses Computers geht falsch.";
    WrongName: "The certificate does not belong to {}. Use the address with which the server was installed.",
        "Das Zertifikat gehört nicht zu {}. Nimm die Adresse, mit der der Server installiert wurde.";
    BadCertificate: "The certificate of {} cannot be checked, so the launcher does not connect.",
        "Das Zertifikat von {} lässt sich nicht prüfen, deshalb verbindet sich der Launcher nicht.";
    NotReady: "{} is starting or being updated. Try again in a few minutes.",
        "{} startet gerade oder wird aktualisiert. Versuche es in ein paar Minuten noch einmal.";
    NotNabs: "Something answers at {}, but it is not Not Another Business System.",
        "Unter {} antwortet etwas, aber nicht Not Another Business System.";
    BrowserNotOpened: "The browser could not be opened. Open this address yourself:",
        "Der Browser ließ sich nicht öffnen. Öffne diese Adresse selbst:";
    SettingsDamaged: "The saved settings were damaged. The launcher kept them as config.json.damaged and started with empty ones.",
        "Die gespeicherten Einstellungen waren beschädigt. Der Launcher hat sie als config.json.damaged aufgehoben und mit leeren begonnen.";
    SettingsNotSaved: "The settings could not be saved.", "Die Einstellungen konnten nicht gespeichert werden.";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_say_everything_with_the_same_gaps() {
        for text in Text::ALL {
            let (english, german) = (text.get(Language::English), text.get(Language::German));
            assert!(!english.trim().is_empty() && !german.trim().is_empty());
            assert_eq!(
                english.matches("{}").count(),
                german.matches("{}").count(),
                "{text:?}"
            );
        }
    }

    #[test]
    fn german_says_du() {
        for text in Text::ALL {
            let german = text.get(Language::German);
            for word in german.split(|c: char| !c.is_alphabetic()) {
                assert!(
                    !["Ihr", "Ihre", "Ihren", "Ihnen"].contains(&word),
                    "{german}"
                );
            }
            assert!(!german.contains(" Sie "), "{german}");
        }
    }

    #[test]
    fn german_desktops_start_in_german() {
        assert_eq!(Language::of_locale("de_DE.UTF-8"), Language::German);
        assert_eq!(Language::of_locale("de-AT"), Language::German);
        assert_eq!(Language::of_locale("en-GB"), Language::English);
        assert_eq!(Language::of_locale(""), Language::English);
    }
}
