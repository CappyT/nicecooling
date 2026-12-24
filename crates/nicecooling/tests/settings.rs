mod support;

use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use nicecooling::app_settings::{
    AppSettings, HINT_APPINDICATOR, HINT_IMMEDIATE_SWITCHING, SettingsStore,
};
use nicecooling::autostart;
use nicecooling::graphs::secrets::Secrets;
use nicecooling::history::delete::HistoryCount;
use nicecooling::history::prefs::{MinutePeriod, SamplePeriod};
use nicecooling::history::request::HistoryHandle;
use nicecooling::history::service::{HistoryService, StepInput};
use nicecooling::history::{HistoryDb, SampleRow};
use nicecooling::i18n::{DE, EN, IT, Language, Locale};
use nicecooling::model::{AppState, BoardInfo, Link};
use nicecooling::mqtt::client::{FailureClass, MqttFailure, MqttHandle, MqttStatus};
use nicecooling::screens::format::size_text;
use nicecooling::screens::history_tools::reply_notice;
use nicecooling::screens::settings::{
    APP_VERSION, BrokerState, Change, ConnectionKind, DeleteHistoryDialog, HistoryCard,
    NetworkCard, NetworkChange, NetworkError, NetworkField, NetworkRow, NetworkUi, PASSWORD_DOTS,
    PeriodChange, PeriodStep, RowCount, STATE_DIRECTORY, SettingsModel, SettingsUi, StoreState,
    SwitchKey, apply, broker_config, change_network, read_store, set_recorded,
};
use nicecooling::screens::{Feedback, ScreenInput};
use nicecooling::smtp::settings::SmtpSecurity;
use support::fixtures::{NOW_US, full};
use support::labels;
use support::mqtt_broker::{Behavior, MqttBroker};

/// A new empty directory for one test.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "nicecooling-settings-{name}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("test directory");
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn model_of(state: &AppState, store: &SettingsStore) -> SettingsModel {
    let feedback = Feedback::default();
    SettingsModel::build(
        &ScreenInput {
            state,
            now_us: NOW_US,
            locale: EN,
            down_since_us: None,
            feedback: &feedback,
        },
        store,
        &SettingsUi::default(),
    )
}

fn with_board() -> AppState {
    let mut state = full();
    state.snapshot.board = Some(BoardInfo {
        vendor: "ASUSTeK COMPUTER INC.".into(),
        model: "ROG CROSSHAIR VIII DARK HERO".into(),
        board_file: "asus_rog_crosshair_viii_dark_hero".into(),
    });
    state.snapshot.daemon_version = APP_VERSION.into();
    state
}

#[test]
fn settings_states() {
    let store = SettingsStore::default();

    // Connected: the rows of the Daemon card, the About card and the switches.
    let state = with_board();
    let model = model_of(&state, &store);
    assert_eq!(model.language.shown, "System");
    assert_eq!(
        model
            .language
            .options
            .iter()
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>(),
        ["System", "English", "Italiano", "Deutsch", "Français"]
    );
    assert_eq!(model.daemon.connection.kind, ConnectionKind::Connected);
    assert_eq!(model.daemon.connection.value, "Connected");
    assert!(model.daemon.connection.try_again.is_none());
    assert!(model.daemon.mismatch.is_none() && model.daemon.board_note.is_none());
    let rows: Vec<(&str, &str)> = model
        .daemon
        .rows
        .iter()
        .map(|r| (r.label.as_str(), r.value.as_str()))
        .collect();
    assert_eq!(
        rows[2],
        (
            "Board",
            "ROG CROSSHAIR VIII DARK HERO, asus_rog_crosshair_viii_dark_hero"
        )
    );
    assert_eq!(model.about.rows[1].value, APP_VERSION);
    assert_eq!(
        model.about.note,
        "nicecooling is not a product of Aqua Computer. LEAKSHIELD and aquasuite are names of Aqua Computer GmbH & Co. KG."
    );
    assert_eq!(
        model.about.firmware,
        "nicecooling does not update the firmware of any device."
    );
    assert_eq!(model.start.label, "Start at login");
    assert_eq!(
        model.start.text.as_deref(),
        Some("The app starts without a window and shows its tray icon.")
    );
    assert!(model.tray.on && model.tray.text.is_none());
    assert_eq!(
        model.notifications.iter().map(|r| r.on).collect::<Vec<_>>(),
        [true, false, true],
        "Warnings on, Profile switched by a rule off, External change on"
    );
    assert_eq!(
        model.notifications_note,
        "Alarm notifications are always on."
    );

    // Loading: grey bars for the daemon rows.
    let mut loading = with_board();
    loading.link = Link::Connecting;
    assert!(model_of(&loading, &store).daemon.loading);

    // Offline: the text with the command. The app settings still work.
    let mut offline = with_board();
    offline.link = Link::Offline;
    let model = model_of(&offline, &store);
    assert_eq!(model.daemon.connection.kind, ConnectionKind::Offline);
    assert_eq!(model.daemon.connection.value, "Offline");
    assert_eq!(
        model.daemon.connection.text.as_deref(),
        Some("Start the daemon: systemctl start nicecoolingd")
    );
    assert_eq!(
        model.daemon.connection.try_again.as_deref(),
        Some("Try again")
    );
    assert!(model.language.options.len() == 5 && model.notifications.len() == 3);

    // Down: the text and the two commands.
    let mut down = with_board();
    down.link = Link::Down;
    let model = model_of(&down, &store);
    assert_eq!(model.daemon.connection.kind, ConnectionKind::Down);
    assert_eq!(
        model.daemon.connection.text.as_deref(),
        Some(
            "systemd stopped the restarts of the daemon. nicecooling protection is off. The Board runs its Hardware curves from the BIOS snapshot."
        )
    );
    assert_eq!(
        model.daemon.connection.commands,
        [
            "systemctl status nicecoolingd",
            "systemctl restart nicecoolingd"
        ]
    );

    // A daemon of another version.
    let mut mismatch = with_board();
    mismatch.snapshot.daemon_version = "1.1.0".into();
    assert_eq!(
        model_of(&mismatch, &store).daemon.mismatch,
        Some(format!(
            "The daemon is version 1.1.0 and the app is version {APP_VERSION}. Update both to the same version."
        ))
    );

    // No Board file.
    let mut bare = with_board();
    bare.snapshot.board.as_mut().unwrap().board_file.clear();
    assert_eq!(
        model_of(&bare, &store).daemon.board_note.as_deref(),
        Some(
            "Board: ROG CROSSHAIR VIII DARK HERO. No Board file: Channels and sensors have the names of the kernel."
        )
    );

    // The tray hint shows when no host takes the icon, and "Do not show this again" hides it.
    let mut hidden_tray = SettingsStore::default();
    hidden_tray.tray_visible.store(false, Ordering::Relaxed);
    let model = model_of(&state, &hidden_tray);
    assert_eq!(
        model.tray_hint.as_ref().map(|h| h.text.as_str()),
        Some("The tray icon is not visible. On GNOME, turn on the AppIndicator extension.")
    );
    assert_eq!(model.tray_hint.unwrap().link, "How to turn it on");
    apply(&mut hidden_tray, Change::DismissTrayHint);
    assert!(model_of(&state, &hidden_tray).tray_hint.is_none());
    assert!(hidden_tray.values.hint_dismissed(HINT_APPINDICATOR));

    // The tray off: the text under the switch, and no hint.
    let mut no_tray = SettingsStore::default();
    apply(&mut no_tray, Change::Tray(false));
    let model = model_of(&state, &no_tray);
    assert_eq!(
        model.tray.text.as_deref(),
        Some("Without the tray icon, open the window from the app list.")
    );
    assert!(!model.tray.on);
}

#[test]
fn settings_file_roundtrip() {
    let dir = Dir::new("roundtrip");
    let path = dir.0.join("nicecooling/settings.toml");
    let mut settings = AppSettings {
        language: "it".into(),
        tray: false,
        ..AppSettings::default()
    };
    settings.notifications.warnings = false;
    settings.notifications.profile_switched_by_rule = true;
    settings.notifications.external_change = false;
    settings.dismiss_hint(HINT_IMMEDIATE_SWITCHING);
    settings.sensors.hidden = vec!["asusec_fan1".into(), "nct6798_temp1".into()];
    settings.save(&path).expect("the file is written");

    // The format of docs/storage.md.
    let text = std::fs::read_to_string(&path).unwrap();
    let parsed: toml::Table = text.parse().unwrap();
    assert_eq!(parsed["schema_version"].as_integer(), Some(1));
    assert_eq!(parsed["language"].as_str(), Some("it"));
    assert_eq!(parsed["tray"].as_bool(), Some(false));
    assert_eq!(parsed["notifications"]["warnings"].as_bool(), Some(false));
    assert_eq!(
        parsed["hints"]["dismissed"][0].as_str(),
        Some("immediate_switching_warning")
    );
    assert_eq!(parsed["sensors"]["hidden"].as_array().unwrap().len(), 2);
    assert!(
        !path.with_extension("toml.tmp").exists(),
        "the rename leaves no temporary file"
    );

    assert_eq!(AppSettings::load(&path), settings);
    assert_eq!(AppSettings::load(&path).language(), Language::Italian);
    assert!(!AppSettings::load(&path).notify_prefs().warnings);

    // A file that an older app wrote has no `[sensors]`: the other keys still load.
    std::fs::write(
        &path,
        "schema_version = 1\nlanguage = \"en\"\n[notifications]\nwarnings = false\n",
    )
    .unwrap();
    let older = AppSettings::load(&path);
    assert_eq!(older.language(), Language::English);
    assert!(!older.notifications.warnings);
    assert!(
        older.notifications.external_change,
        "a missing key has its default"
    );
    assert!(older.sensors.hidden.is_empty());
}

#[test]
fn hidden_sensors_persist_in_settings_file() {
    let dir = Dir::new("hidden");
    let path = dir.0.join("settings.toml");
    let mut store = SettingsStore::new(AppSettings::default(), Some(path.clone()), None);
    let hidden = std::collections::BTreeSet::from(["asusec_fan1".to_owned()]);
    store.update(|values| values.set_hidden_sensors(&hidden));
    assert!(store.error.is_none());
    assert_eq!(AppSettings::load(&path).hidden_sensors(), hidden);
    store.update(|values| values.set_hidden_sensors(&Default::default()));
    assert!(AppSettings::load(&path).hidden_sensors().is_empty());
}

#[test]
fn missing_settings_file_uses_defaults() {
    let dir = Dir::new("missing");
    let missing = dir.0.join("nicecooling/settings.toml");
    let defaults = AppSettings::load(&missing);
    assert_eq!(defaults, AppSettings::default());
    // The defaults of docs/storage.md.
    assert_eq!(defaults.schema_version, 1);
    assert_eq!(defaults.language, "system");
    assert!(defaults.tray);
    assert!(defaults.notifications.warnings);
    assert!(!defaults.notifications.profile_switched_by_rule);
    assert!(defaults.notifications.external_change);
    assert!(defaults.hints.dismissed.is_empty() && defaults.sensors.hidden.is_empty());
    assert!(!missing.exists(), "reading does not create the file");

    // A file that is not TOML gives the defaults too.
    std::fs::create_dir_all(missing.parent().unwrap()).unwrap();
    std::fs::write(&missing, "this is [not toml").unwrap();
    assert_eq!(AppSettings::load(&missing), AppSettings::default());

    // A store without a path keeps the values in memory and writes no file.
    let mut store = SettingsStore::default();
    for (language, stored) in [
        (Language::Italian, "it"),
        (Language::German, "de"),
        (Language::French, "fr"),
    ] {
        apply(&mut store, Change::Language(language));
        assert_eq!(store.values.language, stored);
        assert_eq!(store.values.language(), language);
    }
    assert!(store.error.is_none());
}

#[test]
fn start_at_login_off_writes_hidden_override() {
    let dir = Dir::new("autostart-off");
    let autostart_dir = dir.0.join("autostart");
    // No override file: the switch is on.
    assert!(autostart::is_enabled(&autostart_dir));
    autostart::set_enabled(&autostart_dir, false).expect("the override is written");
    let file = autostart_dir.join("io.github.cappyt.NiceCooling.desktop");
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(
        text,
        "[Desktop Entry]\nType=Application\nName=NiceCooling\nHidden=true\n"
    );
    assert!(!autostart::is_enabled(&autostart_dir));

    // The same through the store of the Settings screen.
    let dir = Dir::new("autostart-store");
    let mut store = SettingsStore::new(AppSettings::default(), None, Some(dir.0.clone()));
    assert!(model_of(&full(), &store).start.on);
    apply(&mut store, Change::StartAtLogin(false));
    assert!(!model_of(&full(), &store).start.on);
    assert!(dir.0.join("io.github.cappyt.NiceCooling.desktop").exists());
    // The switch is not in `settings.toml`.
    assert!(!toml::to_string(&store.values).unwrap().contains("login"));
}

#[test]
fn start_at_login_on_removes_override() {
    let dir = Dir::new("autostart-on");
    let autostart_dir = dir.0.join("autostart");
    autostart::set_enabled(&autostart_dir, false).unwrap();
    let file = autostart_dir.join("io.github.cappyt.NiceCooling.desktop");
    assert!(file.exists());
    autostart::set_enabled(&autostart_dir, true).expect("the override goes");
    assert!(!file.exists());
    assert!(autostart::is_enabled(&autostart_dir));
    // On again with no file is not an error.
    autostart::set_enabled(&autostart_dir, true).expect("nothing to remove");

    // An override without `Hidden=true` leaves the switch on.
    std::fs::write(
        &file,
        "[Desktop Entry]\nType=Application\nName=NiceCooling\n",
    )
    .unwrap();
    assert!(autostart::is_enabled(&autostart_dir));
}

#[test]
fn state_directory_shown_read_only() {
    let store = SettingsStore::default();
    let model = model_of(&with_board(), &store);
    let row = model
        .daemon
        .rows
        .iter()
        .find(|row| row.label == "State directory")
        .expect("the row");
    assert_eq!(row.value, "/var/lib/nicecooling/");
    assert_eq!(row.value, STATE_DIRECTORY);
    assert!(row.read_only && !row.from_daemon);
    // Every switch of the screen is one of the five keys: none writes the directory.
    let keys = [
        SwitchKey::StartAtLogin,
        SwitchKey::Tray,
        SwitchKey::Warnings,
        SwitchKey::ProfileSwitchedByRule,
        SwitchKey::ExternalChange,
    ];
    for key in keys {
        assert!(!matches!(key.change(true), Change::Language(_)));
    }
    assert_eq!(model.daemon.rows.len(), 4);
    // The directory shows while the daemon is away, too.
    let mut offline = with_board();
    offline.link = Link::Offline;
    assert!(
        model_of(&offline, &store)
            .daemon
            .rows
            .iter()
            .any(|r| r.value == STATE_DIRECTORY)
    );
}

#[test]
fn switches_apply_at_once() {
    let mut store = SettingsStore::default();
    let prefs = store.notify_prefs.clone();
    assert!(prefs.lock().unwrap().warnings);
    apply(&mut store, Change::Warnings(false));
    apply(&mut store, Change::ProfileSwitchedByRule(true));
    apply(&mut store, Change::ExternalChange(false));
    let now = *prefs.lock().unwrap();
    assert!(!now.warnings && now.profile_switched_by_rule && !now.external_change);
    apply(&mut store, Change::Language(Language::English));
    assert_eq!(store.values.language, "en");
}

#[test]
fn settings_labels() {
    let en = labels::load("en");
    let it = labels::load("it");
    // The copy tables of docs/ui/screens/settings.md.
    let table = [
        ("settings.language.label", "Language", "Lingua"),
        (
            "settings.start.login",
            "Start at login",
            "Avvia all'accesso",
        ),
        (
            "settings.start.tray",
            "Tray icon",
            "Icona nell'area di notifica",
        ),
        ("settings.notifications.warnings", "Warnings", "Avvisi"),
        (
            "settings.notifications.profile",
            "Profile switched by a rule",
            "Profilo cambiato da una regola",
        ),
        (
            "settings.notifications.external",
            "External change on a Leakshield",
            "Modifica esterna su un Leakshield",
        ),
        (
            "settings.notifications.note",
            "Alarm notifications are always on.",
            "Le notifiche degli Allarmi sono sempre attive.",
        ),
        ("settings.daemon.connection", "Connection", "Connessione"),
        (
            "settings.daemon.version",
            "Daemon version",
            "Versione del demone",
        ),
        (
            "settings.daemon.app_version",
            "App version",
            "Versione dell'app",
        ),
        (
            "settings.daemon.state_directory",
            "State directory",
            "Cartella di stato",
        ),
        ("settings.daemon.try_again", "Try again", "Riprova"),
        (
            "settings.start.login_text",
            "The app starts without a window and shows its tray icon.",
            "L'app parte senza finestra e mostra la sua icona nell'area di notifica.",
        ),
        (
            "settings.start.tray_off",
            "Without the tray icon, open the window from the app list.",
            "Senza l'icona, apri la finestra dall'elenco delle app.",
        ),
        (
            "settings.hint.tray",
            "The tray icon is not visible. On GNOME, turn on the AppIndicator extension.",
            "L'icona nell'area di notifica non è visibile. Su GNOME, attiva l'estensione AppIndicator.",
        ),
        (
            "settings.hint.tray_link",
            "How to turn it on",
            "Come attivarla",
        ),
        (
            "settings.history.not_valid",
            "The stored period is not valid. Choose a period.",
            "Il periodo salvato non è valido. Scegli un periodo.",
        ),
        (
            "settings.history.not_open",
            "The history database is not open.",
            "Il database della cronologia non è aperto.",
        ),
        (
            "settings.about.note",
            "nicecooling is not a product of Aqua Computer. LEAKSHIELD and aquasuite are names of Aqua Computer GmbH & Co. KG.",
            "nicecooling non è un prodotto di Aqua Computer. LEAKSHIELD e aquasuite sono nomi di Aqua Computer GmbH & Co. KG.",
        ),
        (
            "settings.about.firmware",
            "nicecooling does not update the firmware of any device.",
            "nicecooling non aggiorna il firmware di nessun dispositivo.",
        ),
        (
            "settings.daemon.offline_text",
            "Start the daemon: systemctl start nicecoolingd",
            "Avvia il demone: systemctl start nicecoolingd",
        ),
    ];
    for (key, english, italian) in table {
        assert_eq!(en[key], english, "English text of {key}");
        assert_eq!(it[key], italian, "Italian text of {key}");
    }
    for key in en.keys().filter(|key| key.starts_with("settings.")) {
        assert!(it.contains_key(key), "Italian text of {key}");
    }
    // The model uses the language of its input.
    let state = with_board();
    let feedback = Feedback::default();
    let italian = SettingsModel::build(
        &ScreenInput {
            state: &state,
            now_us: NOW_US,
            locale: IT,
            down_since_us: None,
            feedback: &feedback,
        },
        &SettingsStore::default(),
        &SettingsUi::default(),
    );
    assert_eq!(italian.language.label, "Lingua");
    assert_eq!(italian.daemon.connection.value, "Connesso");
    let german = SettingsModel::build(
        &ScreenInput {
            state: &state,
            now_us: NOW_US,
            locale: DE,
            down_since_us: None,
            feedback: &feedback,
        },
        &SettingsStore::default(),
        &SettingsUi::default(),
    );
    assert_eq!(german.language.label, "Sprache");
    assert_eq!(german.daemon.connection.value, "Verbunden");
    assert_eq!(german.start.label, "Beim Anmelden starten");
}

/// The card "Network" for a state of the daemon link and of the MQTT connection.
fn network_in(
    locale: Locale,
    state: &AppState,
    store: &SettingsStore,
    status: &MqttStatus,
    ui: &NetworkUi,
) -> NetworkCard {
    let feedback = Feedback::default();
    SettingsModel::build_with(
        &ScreenInput {
            state,
            now_us: NOW_US,
            locale,
            down_since_us: None,
            feedback: &feedback,
        },
        store,
        status,
        ui,
        &SettingsUi::default(),
    )
    .network
}

fn network_of(store: &SettingsStore, status: &MqttStatus) -> NetworkCard {
    network_in(EN, &with_board(), store, status, &NetworkUi::default())
}

/// The user confirms `text` in an input of the group. No MQTT client runs.
fn confirm(store: &mut SettingsStore, field: NetworkField, text: &str) -> Result<(), NetworkError> {
    change_network(store, None, NetworkChange::Field(field, text.to_owned()))
}

fn row_label(row: &NetworkRow) -> &str {
    match row {
        NetworkRow::Input(input) => &input.label,
        NetworkRow::Tls { label, .. }
        | NetworkRow::CaFile { label, .. }
        | NetworkRow::Security { label, .. } => label,
    }
}

#[test]
fn network_group_shows_connected() {
    let mut store = SettingsStore::default();

    // MQTT is off while the host is empty.
    let card = network_of(&store, &MqttStatus::Off);
    assert_eq!(card.title, "Network");
    assert_eq!(
        (card.mqtt_title.as_str(), card.smtp_title.as_str()),
        ("MQTT broker", "SMTP account")
    );
    assert_eq!(card.connection.label, "Connection");
    assert_eq!(card.connection.state, BrokerState::Off);
    assert_eq!(card.connection.value, "Off");
    assert_eq!(card.connection.caption, None);

    // The rows of the two halves, in the order of the screen file.
    let labels = |rows: &[NetworkRow]| {
        rows.iter()
            .map(row_label)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(&card.mqtt),
        [
            "Host",
            "Port",
            "TLS",
            "CA file",
            "User name",
            "Password",
            "Client id",
            "Base topic",
            "Value interval"
        ]
    );
    assert_eq!(
        labels(&card.smtp),
        [
            "Host",
            "Security",
            "Port",
            "User name",
            "Password",
            "Sender"
        ]
    );
    assert_eq!(
        card.note,
        "The app publishes the sensor values and the Alarm events while it runs. It reads nothing from the broker."
    );
    // The defaults show as the dim text of the empty inputs.
    let port = card.input(NetworkField::MqttPort).unwrap();
    assert_eq!(
        (port.value.as_str(), port.placeholder.as_str()),
        ("", "8883")
    );
    assert!(port.short);
    let client = card.input(NetworkField::MqttClientId).unwrap();
    assert!(client.value.is_empty() && client.placeholder.starts_with("nicecooling-"));
    let topic = card.input(NetworkField::MqttBaseTopic).unwrap();
    assert_eq!(
        (topic.value.as_str(), topic.placeholder.as_str()),
        ("", "nicecooling")
    );
    let interval = card.input(NetworkField::MqttInterval).unwrap();
    assert_eq!(interval.value, "10");
    assert_eq!(interval.unit.as_deref(), Some("s"));
    assert!(matches!(
        &card.mqtt[3],
        NetworkRow::CaFile { path: None, none, choose, .. } if none == "None" && choose == "Choose"
    ));
    assert!(matches!(
        &card.smtp[1],
        NetworkRow::Security { value: SmtpSecurity::Starttls, shown, options, .. }
            if shown == "STARTTLS" && options.len() == 3
    ));

    // The states of the connection.
    confirm(&mut store, NetworkField::MqttHost, "broker.lan").unwrap();
    change_network(&mut store, None, NetworkChange::MqttTls(false)).unwrap();
    let card = network_of(&store, &MqttStatus::Connecting);
    assert_eq!(card.connection.state, BrokerState::Connecting);
    assert_eq!(card.connection.value, "Connecting");
    let card = network_of(&store, &MqttStatus::Connected);
    assert_eq!(card.connection.state, BrokerState::Connected);
    assert_eq!(card.connection.value, "Connected");
    assert_eq!(card.connection.caption.as_deref(), Some("broker.lan:1883"));
    assert_eq!(
        card.input(NetworkField::MqttPort).unwrap().placeholder,
        "1883"
    );
    // "Failed" shows the text of the error class, never the raw text of the client.
    let failed = |class: FailureClass| {
        MqttStatus::Failed(MqttFailure {
            class,
            text: "Connection refused, return code: `BadUserNamePassword`".to_owned(),
        })
    };
    let card = network_of(&store, &failed(FailureClass::Login));
    assert_eq!(card.connection.state, BrokerState::Failed);
    assert_eq!(card.connection.value, "Failed");
    assert_eq!(
        card.connection.caption.as_deref(),
        Some("The broker refused the login.")
    );
    for (class, english, italian) in [
        (
            FailureClass::Unreachable,
            "The app cannot reach the host.",
            "L'app non riesce a raggiungere l'host.",
        ),
        (
            FailureClass::Untrusted,
            "The certificate of the broker is not trusted.",
            "Il certificato del broker non è attendibile.",
        ),
        (
            FailureClass::NameMismatch,
            "The host name does not match the certificate of the broker.",
            "Il nome dell'host non corrisponde al certificato del broker.",
        ),
        (
            FailureClass::Timeout,
            "The broker did not answer in time.",
            "Il broker non ha risposto in tempo.",
        ),
        (
            FailureClass::CaFile,
            "The app cannot read the CA file.",
            "L'app non riesce a leggere il file della CA.",
        ),
    ] {
        let card = network_of(&store, &failed(class));
        assert_eq!(card.connection.caption.as_deref(), Some(english));
        let card = network_in(
            IT,
            &with_board(),
            &store,
            &failed(class),
            &NetworkUi::default(),
        );
        assert_eq!(card.connection.caption.as_deref(), Some(italian));
    }
    // An error without a class: a general sentence, then the raw text as its detail.
    let other = MqttStatus::Failed(MqttFailure {
        class: FailureClass::Other,
        text: "Mqtt state: Connection closed by peer abruptly".to_owned(),
    });
    assert_eq!(
        network_of(&store, &other).connection.caption.as_deref(),
        Some("The connection failed. Detail: Mqtt state: Connection closed by peer abruptly")
    );
    let italian = network_in(IT, &with_board(), &store, &other, &NetworkUi::default());
    assert_eq!(
        italian.connection.caption.as_deref(),
        Some(
            "La connessione non è riuscita. Dettaglio: Mqtt state: Connection closed by peer abruptly"
        )
    );

    // The card uses the language of its input.
    let italian = network_in(
        IT,
        &with_board(),
        &store,
        &MqttStatus::Connected,
        &NetworkUi::default(),
    );
    assert_eq!(italian.title, "Rete");
    assert_eq!(italian.connection.value, "Connesso");
    assert_eq!(row_label(&italian.mqtt[8]), "Intervallo dei valori");
}

#[test]
fn password_field_shows_a_placeholder_never_the_value() {
    let dir = Dir::new("network-password");
    let path = dir.0.join("settings.toml");
    let secrets_path = dir.0.join("secrets.toml");
    let mut store = SettingsStore::new(AppSettings::default(), Some(path.clone()), None);

    // No password is set: the input is empty and has no placeholder.
    let card = network_of(&store, &MqttStatus::Off);
    let row = card.input(NetworkField::MqttPassword).unwrap();
    assert!(row.password && row.value.is_empty() && row.placeholder.is_empty());

    confirm(&mut store, NetworkField::MqttHost, "broker.lan").unwrap();
    confirm(&mut store, NetworkField::MqttPassword, "hunter2").unwrap();
    confirm(&mut store, NetworkField::SmtpPassword, "s3cret").unwrap();
    assert!(store.error.is_none());
    assert_eq!(Secrets::open(&secrets_path).mqtt.expose(), "hunter2");
    assert_eq!(Secrets::open(&secrets_path).smtp.expose(), "s3cret");
    let mode = std::fs::metadata(&secrets_path)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    // A password is set: eight dots as the placeholder, and never the stored text.
    assert_eq!(PASSWORD_DOTS.chars().count(), 8);
    let card = network_of(&store, &MqttStatus::Off);
    for field in [NetworkField::MqttPassword, NetworkField::SmtpPassword] {
        let row = card.input(field).unwrap();
        assert!(row.password && row.value.is_empty());
        assert_eq!(row.placeholder, PASSWORD_DOTS);
    }
    let shown = format!("{card:?} {store:?}");
    assert!(
        !shown.contains("hunter2") && !shown.contains("s3cret"),
        "{shown}"
    );
    let settings = std::fs::read_to_string(&path).unwrap();
    assert!(!settings.contains("hunter2") && !settings.contains("password"));
    let change = NetworkChange::Field(NetworkField::MqttPassword, "hunter2".to_owned());
    assert!(!format!("{change:?}").contains("hunter2"));

    // An untouched password input keeps the password: other fields change, and it stays.
    confirm(&mut store, NetworkField::MqttInterval, "30").unwrap();
    confirm(&mut store, NetworkField::SmtpHost, "mail.lan").unwrap();
    assert_eq!(Secrets::open(&secrets_path).mqtt.expose(), "hunter2");
    assert_eq!(Secrets::open(&secrets_path).smtp.expose(), "s3cret");
    // The app that starts again reads it, and shows the dots.
    let again = SettingsStore::new(AppSettings::load(&path), Some(path.clone()), None);
    assert_eq!(again.values.mqtt.interval_s, 30);
    let card = network_of(&again, &MqttStatus::Off);
    assert_eq!(
        card.input(NetworkField::MqttPassword).unwrap().placeholder,
        PASSWORD_DOTS
    );

    // An empty input that the user confirms clears the password.
    confirm(&mut store, NetworkField::MqttPassword, "").unwrap();
    assert!(!Secrets::open(&secrets_path).mqtt.is_set());
    assert!(Secrets::open(&secrets_path).smtp.is_set());
    let card = network_of(&store, &MqttStatus::Off);
    assert!(
        card.input(NetworkField::MqttPassword)
            .unwrap()
            .placeholder
            .is_empty()
    );
    assert_eq!(
        card.input(NetworkField::SmtpPassword).unwrap().placeholder,
        PASSWORD_DOTS
    );
}

#[test]
fn network_tls_off_with_password_warning() {
    let mut store = SettingsStore::default();
    confirm(&mut store, NetworkField::MqttHost, "broker.lan").unwrap();
    confirm(&mut store, NetworkField::MqttPassword, "hunter2").unwrap();

    // TLS is on: no warning.
    assert!(store.values.mqtt.tls);
    assert_eq!(network_of(&store, &MqttStatus::Off).mqtt_warning, None);

    // TLS off with a password: the warning shows, and the app refuses nothing.
    assert_eq!(
        change_network(&mut store, None, NetworkChange::MqttTls(false)),
        Ok(())
    );
    assert!(!store.values.mqtt.tls);
    let card = network_of(&store, &MqttStatus::Off);
    assert_eq!(
        card.mqtt_warning.as_deref(),
        Some("The password goes over the network in clear text")
    );
    assert_eq!(
        confirm(&mut store, NetworkField::MqttUser, "nicecooling"),
        Ok(())
    );
    assert_eq!(store.values.mqtt.user, "nicecooling");
    assert!(broker_config(&store).is_some(), "MQTT stays on");
    let italian = network_in(
        IT,
        &with_board(),
        &store,
        &MqttStatus::Off,
        &NetworkUi::default(),
    );
    assert_eq!(
        italian.mqtt_warning.as_deref(),
        Some("La password passa sulla rete in chiaro")
    );

    // Without a password there is no warning.
    confirm(&mut store, NetworkField::MqttPassword, "").unwrap();
    assert_eq!(network_of(&store, &MqttStatus::Off).mqtt_warning, None);
}

#[test]
fn network_smtp_none_login_warning() {
    let mut store = SettingsStore::default();
    confirm(&mut store, NetworkField::SmtpHost, "mail.lan").unwrap();

    // "None" without a user name: no warning.
    assert_eq!(
        change_network(
            &mut store,
            None,
            NetworkChange::Security(SmtpSecurity::None)
        ),
        Ok(())
    );
    let card = network_of(&store, &MqttStatus::Off);
    assert_eq!(card.smtp_warning, None);
    assert_eq!(
        card.input(NetworkField::SmtpPort).unwrap().placeholder,
        "25"
    );

    // "None" with a user name: the warning shows, and the app refuses nothing.
    assert_eq!(
        confirm(&mut store, NetworkField::SmtpUser, "alerts"),
        Ok(())
    );
    assert_eq!(store.values.smtp.security, SmtpSecurity::None);
    assert_eq!(store.values.smtp.user, "alerts");
    let card = network_of(&store, &MqttStatus::Off);
    assert_eq!(
        card.smtp_warning.as_deref(),
        Some(
            "The login is not encrypted. The user name and the password go over the network in clear text."
        )
    );
    assert_eq!(
        confirm(&mut store, NetworkField::SmtpSender, "nicecooling@desk.lan"),
        Ok(())
    );
    assert!(matches!(
        &card.smtp[1],
        NetworkRow::Security { shown, .. } if shown == "None"
    ));

    // A security with encryption has no warning.
    for (security, port) in [(SmtpSecurity::Starttls, "587"), (SmtpSecurity::Tls, "465")] {
        change_network(&mut store, None, NetworkChange::Security(security)).unwrap();
        let card = network_of(&store, &MqttStatus::Off);
        assert_eq!(card.smtp_warning, None);
        assert_eq!(
            card.input(NetworkField::SmtpPort).unwrap().placeholder,
            port
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn network_fields_work_while_the_daemon_is_offline() {
    let dir = Dir::new("network-offline");
    let path = dir.0.join("settings.toml");
    let mut store = SettingsStore::new(AppSettings::default(), Some(path.clone()), None);
    let mut offline = with_board();
    offline.link = Link::Offline;
    let card_offline = |store: &SettingsStore, ui: &NetworkUi| {
        network_in(EN, &offline, store, &MqttStatus::Off, ui)
    };

    // The daemon has no part in the card: it is the same with the daemon and without it.
    assert_eq!(
        card_offline(&store, &NetworkUi::default()),
        network_of(&store, &MqttStatus::Off)
    );

    // The host `broker.lan` without TLS: the app stores it, and the client gets the port 1883.
    change_network(&mut store, None, NetworkChange::MqttTls(false)).unwrap();
    confirm(&mut store, NetworkField::MqttHost, " broker.lan ").unwrap();
    assert!(store.error.is_none());
    assert_eq!(AppSettings::load(&path).mqtt.host, "broker.lan");
    let config = broker_config(&store).expect("MQTT is on");
    assert_eq!(
        (config.host.as_str(), config.port, config.tls),
        ("broker.lan", 1883, false)
    );
    assert_eq!(
        card_offline(&store, &NetworkUi::default())
            .input(NetworkField::MqttHost)
            .unwrap()
            .value,
        "broker.lan"
    );

    // The SMTP host `mail.lan` with the security "TLS": both are in the file, and the port is 465.
    confirm(&mut store, NetworkField::SmtpHost, "mail.lan").unwrap();
    change_network(&mut store, None, NetworkChange::Security(SmtpSecurity::Tls)).unwrap();
    let loaded = AppSettings::load(&path);
    assert_eq!(loaded.smtp.host, "mail.lan");
    assert_eq!(loaded.smtp.security, SmtpSecurity::Tls);
    assert_eq!(loaded.smtp.effective_port(), 465);

    // A value that the app refuses does not apply, and the input shows the reason.
    assert_eq!(
        confirm(&mut store, NetworkField::MqttInterval, "7200"),
        Err(NetworkError::Interval)
    );
    assert_eq!(store.values.mqtt.interval_s, 10);
    for topic in ["home/#", "home/+/pc", "home//pc", "/home"] {
        assert_eq!(
            confirm(&mut store, NetworkField::MqttBaseTopic, topic),
            Err(NetworkError::BaseTopic),
            "{topic}"
        );
    }
    assert_eq!(store.values.mqtt.base_topic, "nicecooling");
    for port in ["0", "70000", "mqtt"] {
        assert_eq!(
            confirm(&mut store, NetworkField::MqttPort, port),
            Err(NetworkError::Port),
            "{port}"
        );
    }
    assert_eq!(store.values.mqtt.port, None);
    let refused = NetworkUi {
        refused: Some((NetworkField::MqttInterval, NetworkError::Interval)),
    };
    let card = card_offline(&store, &refused);
    assert_eq!(
        card.input(NetworkField::MqttInterval)
            .unwrap()
            .error
            .as_deref(),
        Some("The interval is 1 to 3600 s.")
    );
    assert_eq!(card.input(NetworkField::MqttHost).unwrap().error, None);
    assert_eq!(
        NetworkError::BaseTopic.text(EN),
        "A base topic has no wildcard and no empty level."
    );
    confirm(&mut store, NetworkField::MqttBaseTopic, "home/pc").unwrap();
    assert_eq!(AppSettings::load(&path).mqtt.base_topic, "home/pc");
    // An empty input gives the default.
    confirm(&mut store, NetworkField::MqttBaseTopic, "").unwrap();
    assert_eq!(store.values.mqtt.base_topic, "nicecooling");
    confirm(&mut store, NetworkField::MqttInterval, "").unwrap();
    assert_eq!(store.values.mqtt.interval_s, 10);

    // A change of a broker setting gives the MQTT client the new config: it opens a connection.
    let broker = MqttBroker::start(Behavior::plain());
    let (client, _ends) = MqttHandle::spawn(&tokio::runtime::Handle::current());
    confirm(&mut store, NetworkField::MqttPort, &broker.port.to_string()).unwrap();
    change_network(
        &mut store,
        Some(&client),
        NetworkChange::Field(NetworkField::MqttHost, "127.0.0.1".to_owned()),
    )
    .unwrap();
    assert!(broker.wait_until(|broker| broker.connects().len() == 1));
    let mut status = client.watch_status();
    tokio::time::timeout(
        Duration::from_secs(10),
        status.wait_for(|status| *status == MqttStatus::Connected),
    )
    .await
    .expect("the client connects in time")
    .expect("the status channel is open");
    let card = network_in(
        EN,
        &offline,
        &store,
        &client.status(),
        &NetworkUi::default(),
    );
    assert_eq!(card.connection.value, "Connected");
    assert_eq!(
        card.connection.caption,
        Some(format!("127.0.0.1:{}", broker.port))
    );

    // Another client id: the client closes the connection and opens a new one.
    change_network(
        &mut store,
        Some(&client),
        NetworkChange::Field(NetworkField::MqttClientId, "other".to_owned()),
    )
    .unwrap();
    assert!(broker.wait_until(|broker| broker.connects().len() == 2));
    assert_eq!(broker.connects()[1].client_id, "other");
    // A change of the SMTP account leaves the connection.
    change_network(
        &mut store,
        Some(&client),
        NetworkChange::Field(NetworkField::SmtpUser, "alerts".to_owned()),
    )
    .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(broker.connects().len(), 2);

    // The host is cleared: MQTT is off.
    change_network(
        &mut store,
        Some(&client),
        NetworkChange::Field(NetworkField::MqttHost, String::new()),
    )
    .unwrap();
    assert!(broker_config(&store).is_none());
    let mut status = client.watch_status();
    tokio::time::timeout(
        Duration::from_secs(10),
        status.wait_for(|status| *status == MqttStatus::Off),
    )
    .await
    .expect("the client stops in time")
    .expect("the status channel is open");
}

#[test]
fn size_text_uses_mb_and_gb_with_the_base_1000() {
    assert_eq!(size_text(EN, 238_464_000), "238 MB");
    assert_eq!(size_text(EN, 1_387_584_000), "1.4 GB");
    assert_eq!(size_text(EN, 999_000_000), "999 MB");
    assert_eq!(size_text(EN, 1_000_000_000), "1.0 GB");
    assert_eq!(size_text(EN, 0), "0.0 MB");
}

#[test]
fn size_text_has_one_decimal_below_10() {
    assert_eq!(size_text(EN, 5_356_862), "5.4 MB");
    assert_eq!(size_text(EN, 9_940_000), "9.9 MB");
    assert_eq!(size_text(EN, 9_960_000), "10 MB");
    assert_eq!(size_text(EN, 10_400_000), "10 MB");
}

#[test]
fn size_text_has_the_decimal_comma_in_italian() {
    assert_eq!(size_text(IT, 5_356_862), "5,4 MB");
}

/// A snapshot with `count` sensors and no Channel.
fn with_series(count: usize) -> AppState {
    let mut state = full();
    let sensor = state.snapshot.sensors.values().next().unwrap().clone();
    state.snapshot.channels.clear();
    state.snapshot.sensors = (0..count)
        .map(|i| {
            let mut sensor = sensor.clone();
            sensor.id = format!("s{i}");
            sensor.name = format!("Sensor {i}");
            (sensor.id.clone(), sensor)
        })
        .collect();
    state
}

fn open_store(sample: Option<SamplePeriod>, minute: Option<MinutePeriod>) -> SettingsUi {
    SettingsUi {
        store: Some(StoreState::Open { sample, minute }),
        ..SettingsUi::default()
    }
}

/// The state of a new store: 48 hours and 1 year.
fn default_store() -> SettingsUi {
    open_store(Some(SamplePeriod::default()), Some(MinutePeriod::default()))
}

fn history_of(state: &AppState, store: &SettingsStore, ui: &SettingsUi) -> HistoryCard {
    let feedback = Feedback::default();
    let input = ScreenInput {
        state,
        now_us: NOW_US,
        locale: EN,
        down_since_us: None,
        feedback: &feedback,
    };
    SettingsModel::build(&input, store, ui).history
}

/// The card of a snapshot with 60 sensors.
fn card_of(ui: &SettingsUi) -> HistoryCard {
    history_of(&with_series(60), &SettingsStore::default(), ui)
}

/// `text` with the no-break spaces of its numbers as plain spaces.
fn plain(text: &str) -> String {
    text.replace('\u{a0}', " ")
}

#[test]
fn history_card_shows_periods_and_estimates() {
    let card = card_of(&default_store());
    assert_eq!(card.title, "History");
    assert_eq!(card.sample.label, "Sample period");
    assert_eq!(card.sample.shown, "48 hours");
    assert_eq!(card.sample.estimate, "about 238 MB");
    assert_eq!(card.minute.label, "Minute period");
    assert_eq!(card.minute.shown, "1 year");
    assert_eq!(card.minute.estimate, "about 1.4 GB");
    assert!(!card.sample.large && !card.minute.large);
    let names: Vec<&str> = card
        .sample
        .options
        .iter()
        .chain(&card.minute.options)
        .map(|option| option.text.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "24 hours", "48 hours", "7 days", "30 days", "30 days", "90 days", "1 year", "2 years",
            "5 years"
        ]
    );
    assert_eq!(card.sample.options[0].estimate, "about 119 MB");
    // A sensor that the app does not record has no part in the estimate.
    let mut store = SettingsStore::default();
    store.update(|s| s.history.excluded = (0..30).map(|i| format!("s{i}")).collect());
    let card = history_of(&with_series(60), &store, &default_store());
    assert_eq!(card.sample.estimate, "about 119 MB");
}

#[test]
fn estimate_above_2_gb_has_the_warning_icon() {
    let card = card_of(&open_store(
        Some(SamplePeriod::Month),
        Some(MinutePeriod::Year),
    ));
    assert_eq!(card.sample.estimate, "about 3.6 GB");
    assert!(card.sample.large && card.sample.enabled);
    let large: Vec<bool> = card.sample.options.iter().map(|o| o.large).collect();
    assert_eq!(large, [false, false, false, true]);
}

#[test]
fn estimate_shows_dashes_without_a_snapshot() {
    let state = AppState {
        link: Link::Offline,
        ..AppState::default()
    };
    let card = history_of(&state, &SettingsStore::default(), &default_store());
    assert_eq!(card.sample.estimate, "--");
    assert_eq!(card.minute.estimate, "--");
    assert_eq!(card.sample.shown, "48 hours");
    assert!(card.sample.enabled);
}

#[test]
fn period_rows_show_the_periods_of_the_database() {
    let dir = Dir::new("history");
    let path = dir.0.join("history.db");
    let db = HistoryDb::open(&path).unwrap();
    db.set_sample_period(SamplePeriod::Week).unwrap();
    db.set_minute_period(MinutePeriod::TwoYears).unwrap();
    let ui = SettingsUi {
        store: Some(read_store(&path).1),
        ..SettingsUi::default()
    };
    let card = card_of(&ui);
    assert_eq!(card.sample.shown, "7 days");
    assert_eq!(card.minute.shown, "2 years");
    let selected = card.sample.options.iter().find(|o| o.selected).unwrap();
    assert_eq!(selected.change, PeriodChange::Sample(SamplePeriod::Week));
}

/// A history service with a database in a test directory. The test runs its steps.
struct History {
    dir: Dir,
    handle: HistoryHandle,
    service: HistoryService,
}

impl History {
    fn new() -> Self {
        let dir = Dir::new("history");
        let (handle, requests) = HistoryHandle::channel();
        let path = dir.0.join("history.db");
        let open = move || HistoryDb::open(&path);
        Self {
            dir,
            handle,
            service: HistoryService::new(open, Default::default(), requests),
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.0.join("history.db")
    }

    fn step(&mut self) {
        self.service.step(StepInput::NoEvent, now_s());
    }

    fn sample_period(&self) -> Option<SamplePeriod> {
        let db = HistoryDb::open_reader(&self.path()).unwrap().unwrap();
        db.sample_period().unwrap()
    }
}

fn now_s() -> i64 {
    (nicecooling::app::now_us() / 1_000_000) as i64
}

const DAY: PeriodChange = PeriodChange::Sample(SamplePeriod::Day);

#[test]
fn shorter_period_asks_with_5_184_000_samples() {
    let handle = HistoryHandle::channel().0;
    let mut ui = default_store();
    assert!(matches!(
        ui.pick_period(DAY, &handle),
        PeriodStep::Count(DAY)
    ));
    let dialog = card_of(&ui).confirm.expect("a dialog");
    assert!(dialog.counting && !dialog.enabled);
    assert_eq!(dialog.text, "Counting the rows.");
    assert!(ui.confirm_period(&handle).is_none(), "still counting");
    assert!(ui.counted(DAY, Ok(5_184_000), &handle).is_none());
    let dialog = card_of(&ui).confirm.expect("a dialog");
    assert_eq!(
        plain(&dialog.text),
        "This deletes 5 184 000 samples older than 24 hours."
    );
    assert_eq!(dialog.cancel, "Cancel");
    assert_eq!(dialog.confirm, "Delete samples");
    assert!(dialog.enabled && !dialog.counting);
    let quarter = PeriodChange::Minute(MinutePeriod::ThreeMonths);
    ui.pick_period(quarter, &handle);
    ui.counted(quarter, Ok(1_576_800), &handle);
    let dialog = card_of(&ui).confirm.expect("a dialog");
    assert_eq!(
        plain(&dialog.text),
        "This deletes 1 576 800 minute rows older than 90 days."
    );
    assert_eq!(dialog.confirm, "Delete minute rows");
    assert!(!handle.busy(), "no request before the confirmation");
}

#[test]
fn cancel_sends_no_request_and_keeps_the_period() {
    let mut history = History::new();
    let mut ui = default_store();
    ui.pick_period(DAY, &history.handle);
    // "Cancel" while the app counts: the count that ends later applies nothing.
    ui.confirm = None;
    assert!(ui.counted(DAY, Ok(0), &history.handle).is_none());
    assert_eq!(ui.confirm, None);
    ui.pick_period(DAY, &history.handle);
    ui.counted(DAY, Ok(3), &history.handle);
    ui.confirm = None;
    assert!(!history.handle.busy());
    history.step();
    assert_eq!(history.sample_period(), Some(SamplePeriod::TwoDays));
}

#[test]
fn confirm_sends_the_period_request() {
    let mut history = History::new();
    let mut ui = default_store();
    ui.pick_period(DAY, &history.handle);
    ui.counted(DAY, Ok(3), &history.handle);
    let answer = ui.confirm_period(&history.handle).expect("a request");
    assert!(history.handle.busy());
    assert_eq!(ui.confirm, None);
    history.step();
    assert!(answer.try_recv().unwrap().is_ok());
    assert_eq!(history.sample_period(), Some(SamplePeriod::Day));
}

#[test]
fn longer_period_sends_the_period_request_with_no_question() {
    let mut history = History::new();
    let mut ui = default_store();
    let week = PeriodChange::Sample(SamplePeriod::Week);
    let step = ui.pick_period(week, &history.handle);
    assert!(matches!(step, PeriodStep::Sent(_)));
    assert_eq!(ui.confirm, None);
    history.step();
    assert_eq!(history.sample_period(), Some(SamplePeriod::Week));
    // A pick of the stored period is no change.
    let same = PeriodChange::Minute(MinutePeriod::Year);
    let step = ui.pick_period(same, &history.handle);
    assert!(matches!(step, PeriodStep::Nothing));
}

#[test]
fn period_change_with_no_old_rows_sends_the_period_request_with_no_question() {
    let mut history = History::new();
    let mut ui = default_store();
    ui.pick_period(DAY, &history.handle);
    assert!(ui.counted(DAY, Ok(0), &history.handle).is_some());
    assert_eq!(ui.confirm, None);
    history.step();
    assert_eq!(history.sample_period(), Some(SamplePeriod::Day));
}

#[test]
fn period_that_is_not_valid_shows_the_default_and_the_text() {
    let card = card_of(&open_store(None, Some(MinutePeriod::ThreeMonths)));
    assert_eq!(card.sample.shown, "48 hours");
    assert!(card.sample.not_valid && card.sample.enabled);
    assert_eq!(
        card.sample.note.as_deref(),
        Some("The stored period is not valid. Choose a period.")
    );
    assert_eq!(card.minute.shown, "90 days");
    assert!(!card.minute.not_valid);
    assert_eq!(card.minute.note, None);
}

#[test]
fn pick_of_the_default_for_a_period_that_is_not_valid_asks_and_sends_the_request() {
    let mut history = History::new();
    HistoryDb::open(&history.path())
        .unwrap()
        .connection()
        .execute_batch("UPDATE meta SET value = '3d' WHERE key = 'sample_period'")
        .unwrap();
    assert_eq!(history.sample_period(), None);
    let mut ui = open_store(None, Some(MinutePeriod::Year));
    let default = PeriodChange::Sample(SamplePeriod::default());
    let step = ui.pick_period(default, &history.handle);
    assert!(matches!(step, PeriodStep::Count(_)));
    ui.counted(default, Ok(5_184_000), &history.handle);
    assert_eq!(
        ui.confirm.as_ref().map(|confirm| confirm.rows.clone()),
        Some(RowCount::Rows(5_184_000))
    );
    assert_eq!(
        plain(&card_of(&ui).confirm.unwrap().text),
        "This deletes 5 184 000 samples older than 48 hours."
    );
    assert!(ui.confirm_period(&history.handle).is_some());
    history.step();
    assert_eq!(history.sample_period(), Some(SamplePeriod::TwoDays));
}

fn not_open() -> SettingsUi {
    SettingsUi {
        store: Some(StoreState::NotOpen),
        ..SettingsUi::default()
    }
}

#[test]
fn period_rows_are_off_when_the_store_is_not_open() {
    let dir = Dir::new("history");
    let path = dir.0.join("history.db");
    let db = HistoryDb::open(&path).unwrap();
    db.connection()
        .execute_batch("UPDATE meta SET value = '3' WHERE key = 'schema_version'")
        .unwrap();
    drop(db);
    assert_eq!(read_store(&path).1, StoreState::NotOpen);
    assert_eq!(
        read_store(&dir.0.join("none.db")).1,
        StoreState::NotOpen,
        "a reader open that gives no database"
    );
    let card = card_of(&not_open());
    for row in [&card.sample, &card.minute] {
        assert!(!row.enabled && !row.not_valid);
        assert_eq!(
            row.note.as_deref(),
            Some("The history database is not open.")
        );
    }
    let step = not_open().pick_period(DAY, &HistoryHandle::channel().0);
    assert!(matches!(step, PeriodStep::Nothing));
}

#[test]
fn estimates_show_dashes_when_the_store_is_not_open() {
    let card = card_of(&not_open());
    assert_eq!(card.sample.estimate, "--");
    assert_eq!(card.minute.estimate, "--");
}

#[test]
fn size_on_disk_row_reads_238_mb() {
    let dir = Dir::new("history");
    for (name, bytes) in [
        ("history.db", 230_000_000),
        ("history.db-wal", 8_000_000),
        ("history.db-shm", 32_000),
    ] {
        // The files are sparse: they take no space.
        let file = std::fs::File::create(dir.0.join(name)).unwrap();
        file.set_len(bytes).unwrap();
    }
    let ui = SettingsUi {
        size: Some(read_store(&dir.0.join("history.db")).0),
        ..SettingsUi::default()
    };
    let card = card_of(&ui);
    assert_eq!(card.size_label, "Size on disk");
    assert_eq!(card.size, "238 MB");
}

/// The Settings screen in a window, with a history service that the test steps.
struct Screen {
    history: History,
    window: gpui::WindowHandle<nicecooling::screen_view::ScreenView>,
    _runtime: tokio::runtime::Runtime,
}

impl Screen {
    fn open(cx: &mut gpui::TestAppContext, history: History) -> Self {
        use gpui::AppContext as _;
        use nicecooling::app::{self, Backend, StartMode};
        use nicecooling::screen_view::ScreenView;
        use tokio::sync::{broadcast, mpsc};

        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let (_events, events_rx) = broadcast::channel(64);
        let (commands, inbox) = mpsc::unbounded_channel();
        let backend = Backend {
            events: events_rx,
            commands: commands.clone(),
            inbox,
            client: None,
            graphs: None,
            history: Some(history.handle.clone()),
            runtime: runtime.handle().clone(),
            language: Language::English,
            settings: Default::default(),
            dashboards: Default::default(),
        };
        let model = cx.update(|cx| app::init(cx, StartMode::Normal, backend));
        cx.update(|cx| {
            model.update(cx, |app, cx| {
                app.history_path = Some(history.path());
                app.page = nicecooling::shell::Page::Settings;
                cx.notify();
            });
        });
        let window = cx.update(|cx| {
            cx.open_window(gpui::WindowOptions::default(), |_, cx| {
                cx.new(|cx| ScreenView::new(model, commands, cx))
            })
            .expect("a window")
        });
        let screen = Self {
            history,
            window,
            _runtime: runtime,
        };
        screen.draw(cx);
        screen
    }

    fn draw(&self, cx: &mut gpui::TestAppContext) {
        for _ in 0..2 {
            cx.run_until_parked();
            let mut visual = gpui::VisualTestContext::from_window(self.window.into(), cx);
            visual.update(|window, cx| window.draw(cx).clear(cx));
        }
    }

    fn card(&self, cx: &mut gpui::TestAppContext) -> HistoryCard {
        self.window
            .update(cx, |view, _, cx| view.settings_model(cx).history)
            .unwrap()
    }

    fn pick(&self, change: PeriodChange, cx: &mut gpui::TestAppContext) {
        self.window
            .update(cx, |view, _, cx| view.pick_period(change, cx))
            .unwrap();
        self.draw(cx);
    }

    /// The service thread answers, and the app looks for the reply.
    fn answer(&mut self, cx: &mut gpui::TestAppContext) {
        self.history.step();
        cx.executor().advance_clock(Duration::from_millis(200));
        self.draw(cx);
    }
}

fn sample(t: i64) -> SampleRow {
    SampleRow {
        sensor: "s0".into(),
        unit: "degC".into(),
        t,
        value: Some(1.0),
    }
}

#[gpui::test]
fn periods_are_read_again_after_a_reply(cx: &mut gpui::TestAppContext) {
    let history = History::new();
    HistoryDb::open(&history.path())
        .unwrap()
        .write_batch(&[sample(now_s() - 36 * 3600), sample(now_s() - 60)], &[])
        .unwrap();
    let mut screen = Screen::open(cx, history);
    assert_eq!(screen.card(cx).sample.shown, "48 hours");
    screen.pick(DAY, cx);
    let card = screen.card(cx);
    assert_eq!(card.sample.shown, "48 hours", "the user did not confirm");
    assert_eq!(
        card.confirm.expect("a dialog").text,
        "This deletes 1 sample older than 24 hours."
    );
    screen
        .window
        .update(cx, |view, _, cx| view.confirm_period(cx))
        .unwrap();
    screen.answer(cx);
    let card = screen.card(cx);
    assert_eq!(card.confirm, None);
    assert_eq!(card.sample.shown, "24 hours");
    cx.update(|cx| cx.quit());
}

/// The number of a text as "3.2 MB".
fn megabytes(card: &HistoryCard) -> f64 {
    let number = card.size.strip_suffix(" MB").expect("a size in MB");
    number.parse().unwrap()
}

#[gpui::test]
fn size_on_disk_is_read_again_after_a_reply(cx: &mut gpui::TestAppContext) {
    let mut screen = Screen::open(cx, History::new());
    assert!(megabytes(&screen.card(cx)) < 1.0);
    // The store grows while the screen is open: the row keeps the value of its last read.
    let rows: Vec<_> = (0..100_000).map(|i| sample(now_s() - i)).collect();
    HistoryDb::open(&screen.history.path())
        .unwrap()
        .write_batch(&rows, &[])
        .unwrap();
    screen.draw(cx);
    assert!(megabytes(&screen.card(cx)) < 1.0);
    screen.pick(PeriodChange::Sample(SamplePeriod::Week), cx);
    screen.answer(cx);
    let size = megabytes(&screen.card(cx));
    assert!(size > 1.0, "{size} MB");
    cx.update(|cx| cx.quit());
}

/// The card with the dialog "Recorded sensors" open.
fn recorded_of(state: &AppState, store: &SettingsStore, search: &str) -> HistoryCard {
    let ui = SettingsUi {
        recorded: Some(search.to_owned()),
        ..default_store()
    };
    history_of(state, store, &ui)
}

/// The id and the switch of each row of the dialog.
fn switches(card: &HistoryCard) -> Vec<(String, bool)> {
    let dialog = card.recorded_dialog.as_ref().expect("the dialog");
    let rows = dialog.rows.iter();
    rows.map(|row| (row.id.clone(), row.on)).collect()
}

fn not_recording(ids: &[&str]) -> SettingsStore {
    let mut store = SettingsStore::default();
    for id in ids {
        set_recorded(&mut store, id, false);
    }
    store
}

/// A state of an app that started with the daemon offline.
fn never_connected() -> AppState {
    AppState {
        link: Link::Offline,
        ..AppState::default()
    }
}

#[test]
fn recorded_dialog_lists_sensors_and_channels() {
    let state = full();
    let card = recorded_of(&state, &not_recording(&["nct6798_pwm6"]), "");
    let rows = switches(&card);
    let snapshot = &state.snapshot;
    assert_eq!(rows.len(), snapshot.sensors.len() + snapshot.channels.len());
    assert!(rows.contains(&("nct6798_temp1".into(), true)));
    assert!(rows.contains(&("nct6798_pwm6".into(), false)));
    let dialog = card.recorded_dialog.unwrap();
    assert_eq!(dialog.title, "Recorded sensors");
    assert_eq!(dialog.offline, None);
    let row = dialog.rows.iter().find(|row| row.id == "nct6798_temp1");
    let row = row.expect("a row");
    assert_eq!(
        (row.name.as_str(), row.device.as_str()),
        ("Water temperature", "nct6798")
    );
}

#[test]
fn recorded_dialog_lists_an_id_that_the_snapshot_does_not_hold() {
    let card = recorded_of(&with_series(2), &not_recording(&["gpu_temp"]), "");
    let rows = &card.recorded_dialog.as_ref().unwrap().rows;
    assert_eq!(rows.len(), 3);
    assert_eq!((rows[2].name.as_str(), rows[2].on), ("gpu_temp", false));
    // It is no sensor of the count.
    assert_eq!(card.recorded, "2 of 2 recorded");
}

#[test]
fn recorded_dialog_keeps_its_rows_while_the_daemon_is_offline() {
    let mut state = with_series(62);
    state.link = Link::Offline;
    let card = recorded_of(&state, &SettingsStore::default(), "");
    assert_eq!(switches(&card).len(), 62);
    assert_eq!(card.recorded_dialog.unwrap().offline, None);
}

#[test]
fn recorded_dialog_without_a_snapshot_has_the_list_and_the_offline_text() {
    let card = recorded_of(&never_connected(), &not_recording(&["gpu_temp"]), "");
    assert_eq!(switches(&card), [("gpu_temp".to_owned(), false)]);
    assert_eq!(
        card.recorded_dialog.unwrap().offline.as_deref(),
        Some("The daemon is offline. The other sensors show when it connects.")
    );
}

#[test]
fn switch_off_adds_the_id_to_the_list() {
    let mut store = SettingsStore::default();
    set_recorded(&mut store, "s1", false);
    set_recorded(&mut store, "s1", false);
    assert_eq!(store.values.history.excluded, ["s1"]);
    // The history thread reads the shared list.
    assert!(store.history_prefs.lock().unwrap().excluded.contains("s1"));
    let rows = switches(&recorded_of(&with_series(2), &store, ""));
    assert_eq!(rows, [("s0".to_owned(), true), ("s1".to_owned(), false)]);
}

#[test]
fn switch_on_removes_the_id() {
    let mut store = not_recording(&["s0", "s1"]);
    set_recorded(&mut store, "s0", true);
    assert_eq!(store.values.history.excluded, ["s1"]);
    assert!(!store.history_prefs.lock().unwrap().excluded.contains("s0"));
}

#[test]
fn recorded_dialog_search_filters_the_rows() {
    let store = not_recording(&["gpu_temp"]);
    let ids = |search: &str| -> Vec<String> {
        let rows = switches(&recorded_of(&full(), &store, search));
        rows.into_iter().map(|row| row.0).collect()
    };
    assert_eq!(ids("water temp"), ["nct6798_temp1"]);
    assert_eq!(ids("GPU"), ["gpu_temp"]);
    assert!(ids("nothing like this").is_empty());
    // The search changes the rows of the dialog, not the count of the card.
    let count = |search: &str| recorded_of(&full(), &store, search).recorded;
    assert_eq!(count("water temp"), count(""));
}

#[test]
fn recorded_row_reads_61_of_62() {
    let card = history_of(&with_series(62), &not_recording(&["s7"]), &default_store());
    assert_eq!(card.recorded_label, "Recorded sensors");
    assert_eq!(card.recorded, "61 of 62 recorded");
    assert_eq!(card.recorded_dialog, None);
}

#[test]
fn recorded_row_reads_1_not_recorded_without_a_snapshot() {
    let store = not_recording(&["gpu_temp"]);
    let card = history_of(&never_connected(), &store, &default_store());
    assert_eq!(card.recorded, "1 not recorded");
}

#[test]
fn recorded_dialog_says_that_the_rows_stay() {
    let card = recorded_of(&with_series(1), &SettingsStore::default(), "");
    assert_eq!(
        card.recorded_dialog.unwrap().note,
        "The stored rows of a sensor stay when its switch goes off. \
         Delete them in the History screen."
    );
}

/// The store of the scenario: 62 series and 12 Notes.
const WHOLE: HistoryCount = HistoryCount {
    samples: 10_368_000,
    minutes: 525_600,
    series: 62,
    notes: 12,
};

fn delete_dialog_of(ui: &SettingsUi) -> DeleteHistoryDialog {
    card_of(ui).delete_dialog.expect("the dialog")
}

#[test]
fn delete_history_dialog_names_the_three_counts() {
    let mut ui = default_store();
    let card = card_of(&ui);
    assert_eq!(card.delete_label, "Delete the whole history");
    assert_eq!(
        card.delete_caption,
        "It deletes every sample and every minute row. The Views stay."
    );
    assert!(card.delete_enabled && card.delete_dialog.is_none());
    ui.open_delete();
    ui.history_counted(Ok(WHOLE));
    let dialog = delete_dialog_of(&ui).dialog;
    assert_eq!(
        plain(&dialog.text),
        "Delete about 10 368 000 samples and 525 600 minute rows of 62 series? You cannot undo this."
    );
    assert_eq!(dialog.confirm, "Delete history");
    assert_eq!(dialog.cancel, "Cancel");
    assert!(dialog.enabled);
    let card = card_of(&not_open());
    assert!(!card.delete_enabled);
    assert_eq!(card.delete_caption, "The history database is not open.");
}

#[test]
fn notes_switch_is_off_and_reads_12_notes() {
    let mut ui = default_store();
    ui.open_delete();
    ui.history_counted(Ok(WHOLE));
    let dialog = delete_dialog_of(&ui);
    assert_eq!(
        dialog.notes_label.as_deref(),
        Some("Also delete the 12 Notes")
    );
    assert!(!dialog.notes);
}

#[test]
fn delete_history_is_off_while_counting() {
    let handle = HistoryHandle::channel().0;
    let mut ui = default_store();
    ui.open_delete();
    let dialog = delete_dialog_of(&ui);
    assert!(dialog.dialog.counting && !dialog.dialog.enabled);
    assert_eq!(dialog.dialog.text, "Counting the rows.");
    assert_eq!(dialog.notes_label, None);
    assert!(ui.confirm_delete(&handle).is_none());
    assert!(ui.delete.is_some() && !handle.busy());
    // A count that fails keeps the button off and shows the error.
    ui.history_counted(Err("disk I/O error".into()));
    let dialog = delete_dialog_of(&ui).dialog;
    assert_eq!(dialog.text, "disk I/O error");
    assert!(!dialog.enabled);
}

fn note_count(path: &std::path::Path) -> i64 {
    let db = HistoryDb::open_reader(path).unwrap().unwrap();
    db.connection()
        .query_row("SELECT count(*) FROM notes", [], |row| row.get(0))
        .unwrap()
}

/// A history with one Sample and one Note.
fn history_with_a_note() -> History {
    let history = History::new();
    let mut db = HistoryDb::open(&history.path()).unwrap();
    db.write_batch(&[sample(now_s() - 60)], &[]).unwrap();
    db.connection()
        .execute_batch("INSERT INTO notes (t, text) VALUES (1, 'pump')")
        .unwrap();
    history
}

#[test]
fn delete_history_sends_the_request_with_the_switch() {
    for notes in [false, true] {
        let mut history = history_with_a_note();
        let mut ui = default_store();
        ui.open_delete();
        ui.history_counted(Ok(WHOLE));
        ui.delete.as_mut().unwrap().notes = notes;
        let answer = ui.confirm_delete(&history.handle).expect("a request");
        assert!(history.handle.busy() && ui.delete.is_none());
        history.step();
        let done = answer.try_recv().unwrap().unwrap();
        assert_eq!((done.samples, done.notes), (1, u64::from(notes)));
        assert_eq!(note_count(&history.path()), i64::from(!notes));
    }
}

#[test]
fn delete_history_cancel_sends_nothing() {
    let mut history = history_with_a_note();
    let mut ui = default_store();
    ui.open_delete();
    ui.delete = None;
    // The count ends after "Cancel".
    ui.history_counted(Ok(WHOLE));
    assert_eq!(ui.delete, None);
    assert!(ui.confirm_delete(&history.handle).is_none());
    assert!(!history.handle.busy());
    history.step();
    let db = HistoryDb::open_reader(&history.path()).unwrap().unwrap();
    assert_eq!(db.count("samples").unwrap(), 1);
}

#[test]
fn period_rows_are_off_while_an_operation_runs() {
    let ui = SettingsUi {
        busy: true,
        ..default_store()
    };
    let card = card_of(&ui);
    for row in [&card.sample, &card.minute] {
        assert!(!row.enabled);
        assert_eq!(row.note.as_deref(), Some("A history operation is running."));
    }
    assert_eq!(card.sample.shown, "48 hours");
    assert!(!card.delete_enabled);
    assert_eq!(card.delete_caption, "A history operation is running.");
    // The switches of the recorded sensors work.
    assert_eq!(card.recorded, "60 of 60 recorded");
}

#[test]
fn compaction_that_did_not_run_shows_the_message_with_the_reason() {
    use nicecooling::history::request::Done;
    let done = Done {
        samples: 5,
        not_compacted: Some("database or disk is full".into()),
        ..Done::default()
    };
    let notice = reply_notice(EN, &Ok(done)).expect("a message");
    assert_eq!(notice.title, "The file was not compacted");
    assert_eq!(notice.text, "database or disk is full");
    assert!(notice.failure, "it stays until the user closes it");
    assert_eq!(reply_notice(EN, &Ok(Done::default())), None);
}

#[test]
fn confirm_sends_the_time_that_was_counted() {
    let mut history = History::new();
    let mut ui = default_store();
    ui.pick_period(DAY, &history.handle);
    let before = ui.confirm.as_ref().unwrap().before;
    assert!((now_s() - 24 * 3600 - before).abs() <= 2, "{before}");
    HistoryDb::open(&history.path())
        .unwrap()
        .write_batch(&[sample(before - 1), sample(before)], &[])
        .unwrap();
    ui.counted(DAY, Ok(1), &history.handle);
    let answer = ui.confirm_period(&history.handle).unwrap();
    history.step();
    assert_eq!(answer.try_recv().unwrap().unwrap().samples, 1);
}

#[gpui::test]
fn card_says_that_the_app_does_not_record(cx: &mut gpui::TestAppContext) {
    // A directory has the name of the database: the open fails.
    let dir = Dir::new("no-record");
    let path = dir.0.join("history.db");
    std::fs::create_dir(&path).unwrap();
    let (handle, requests) = HistoryHandle::channel();
    let store = path.clone();
    let open = move || HistoryDb::open(&store);
    let service = HistoryService::new(open, Default::default(), requests);
    let mut screen = Screen::open(
        cx,
        History {
            dir,
            handle,
            service,
        },
    );
    let tick = |screen: &mut Screen, cx: &mut gpui::TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        screen.draw(cx);
    };
    tick(&mut screen, cx);
    let (text, reason) = screen.card(cx).not_recording.expect("the text");
    assert_eq!(
        text,
        "The app does not record the history. It tries again once per minute."
    );
    assert!(!reason.is_empty());
    assert!(!screen.card(cx).sample.enabled);
    // The open works at the next try: the text goes, and the card reads the store again.
    std::fs::remove_dir(&path).unwrap();
    screen.history.service.step(StepInput::NoEvent, now_s());
    screen
        .history
        .service
        .step(StepInput::NoEvent, now_s() + 60);
    tick(&mut screen, cx);
    let card = screen.card(cx);
    assert_eq!(card.not_recording, None);
    assert!(card.sample.enabled);
    cx.update(|cx| cx.quit());
}
