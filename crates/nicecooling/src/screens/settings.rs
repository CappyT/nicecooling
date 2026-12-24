//! The Settings screen (`docs/ui/screens/settings.md`). The switches write `settings.toml` and
//! the autostart override at once (`docs/storage.md`).

use std::fmt;
use std::path::Path;
use std::sync::mpsc::Receiver;

use crate::app::now_us;
use crate::app_settings::{HINT_APPINDICATOR, SettingsStore};
use crate::graphs::secrets::PasswordEdit;
use crate::history::HistoryDb;
use crate::history::delete::{HistoryCount, Table, disk_size};
use crate::history::prefs::{ESTIMATE_WARNING_BYTES, MinutePeriod, SamplePeriod};
use crate::history::request::{HistoryHandle, HistoryReply, HistoryRequest};
use crate::i18n::{Language, Locale};
use crate::model::Link;
use crate::mqtt::client::{FailureClass, MqttConfig, MqttFailure, MqttHandle, MqttStatus};
use crate::mqtt::settings::{
    DEFAULT_BASE_TOPIC, DEFAULT_INTERVAL_S, MqttSettings, check_base_topic, check_interval,
    hostname,
};
use crate::screens::ScreenInput;
use crate::screens::format::{rows_text, size_text};
use crate::smtp::settings::SmtpSecurity;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PROJECT_URL: &str = "https://github.com/CappyT/nicecooling";
/// The directory of the daemon state. It has no setting: the unit file sets it.
pub const STATE_DIRECTORY: &str = "/var/lib/nicecooling/";

/// What the user can change on this screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Language(Language),
    StartAtLogin(bool),
    Tray(bool),
    Warnings(bool),
    ProfileSwitchedByRule(bool),
    ExternalChange(bool),
    /// "Do not show this again" on the AppIndicator hint.
    DismissTrayHint,
}

/// Apply a change to the store. The store writes its file.
pub fn apply(store: &mut SettingsStore, change: Change) {
    match change {
        Change::Language(language) => store.update(|s| {
            s.language = match language {
                Language::System => "system",
                Language::English => "en",
                Language::Italian => "it",
                Language::German => "de",
                Language::French => "fr",
            }
            .to_owned();
        }),
        Change::StartAtLogin(on) => store.set_start_at_login(on),
        Change::Tray(on) => store.update(|s| s.tray = on),
        Change::Warnings(on) => store.update(|s| s.notifications.warnings = on),
        Change::ProfileSwitchedByRule(on) => {
            store.update(|s| s.notifications.profile_switched_by_rule = on);
        }
        Change::ExternalChange(on) => store.update(|s| s.notifications.external_change = on),
        Change::DismissTrayHint => store.update(|s| s.dismiss_hint(HINT_APPINDICATOR)),
    }
}

/// An input of the group "Network".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NetworkField {
    MqttHost,
    MqttPort,
    MqttUser,
    MqttPassword,
    MqttClientId,
    MqttBaseTopic,
    MqttInterval,
    SmtpHost,
    SmtpPort,
    SmtpUser,
    SmtpPassword,
    SmtpSender,
}

impl NetworkField {
    pub fn is_password(self) -> bool {
        matches!(self, Self::MqttPassword | Self::SmtpPassword)
    }

    /// The field is a setting of the MQTT broker: a change opens a new connection.
    pub fn is_broker(self) -> bool {
        matches!(
            self,
            Self::MqttHost
                | Self::MqttPort
                | Self::MqttUser
                | Self::MqttPassword
                | Self::MqttClientId
                | Self::MqttBaseTopic
                | Self::MqttInterval
        )
    }
}

/// What the user can change in the group "Network". The app holds these settings: they work
/// while the daemon is offline.
#[derive(Clone, PartialEq, Eq)]
pub enum NetworkChange {
    /// The text of an input, as the user confirmed it.
    Field(NetworkField, String),
    MqttTls(bool),
    /// The path of the CA file. Empty: the system certificates only.
    MqttCaFile(String),
    Security(SmtpSecurity),
}

impl fmt::Debug for NetworkChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // The text of a password input never reaches a log.
            Self::Field(field, _) if field.is_password() => write!(f, "Field({field:?}, ..)"),
            Self::Field(field, text) => write!(f, "Field({field:?}, {text:?})"),
            Self::MqttTls(on) => write!(f, "MqttTls({on})"),
            Self::MqttCaFile(path) => write!(f, "MqttCaFile({path:?})"),
            Self::Security(security) => write!(f, "Security({security:?})"),
        }
    }
}

/// Why the app refuses the text of an input. The setting stays as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkError {
    Port,
    Interval,
    BaseTopic,
}

impl NetworkError {
    pub fn text(self, locale: Locale) -> String {
        locale.tr(match self {
            Self::Port => "settings.network.error.port",
            Self::Interval => "settings.network.error.interval",
            Self::BaseTopic => "settings.network.error.base_topic",
        })
    }
}

/// The state of the group "Network" that the user changes.
#[derive(Clone, Debug, Default)]
pub struct NetworkUi {
    /// The input whose last text the app refused, with the reason.
    pub refused: Option<(NetworkField, NetworkError)>,
}

/// A port as the user types it. An empty text gives the default port.
fn parse_port(text: &str) -> Result<Option<u16>, NetworkError> {
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<u16>() {
        Ok(port) if port > 0 => Ok(Some(port)),
        _ => Err(NetworkError::Port),
    }
}

/// The config that the settings give to the MQTT client. `None` while the host is empty.
pub fn broker_config(store: &SettingsStore) -> Option<MqttConfig> {
    MqttConfig::new(&store.values.mqtt, &store.secrets.mqtt, &hostname())
}

/// Apply a change of the group "Network": the store writes `settings.toml`, and `secrets.toml`
/// for a password. After a change of a broker setting the MQTT client gets the new config: it
/// closes its connection and opens a new one. A text that the app refuses changes nothing.
pub fn change_network(
    store: &mut SettingsStore,
    mqtt: Option<&MqttHandle>,
    change: NetworkChange,
) -> Result<(), NetworkError> {
    let broker = match &change {
        NetworkChange::Field(field, _) => field.is_broker(),
        NetworkChange::MqttTls(_) | NetworkChange::MqttCaFile(_) => true,
        NetworkChange::Security(_) => false,
    };
    match change {
        NetworkChange::Field(field, text) => {
            let trimmed = text.trim().to_owned();
            match field {
                NetworkField::MqttHost => store.update(|s| s.mqtt.host = trimmed),
                NetworkField::MqttPort => {
                    let port = parse_port(&trimmed)?;
                    store.update(|s| s.mqtt.port = port);
                }
                NetworkField::MqttUser => store.update(|s| s.mqtt.user = trimmed),
                // A password is taken as typed. An empty text clears it.
                NetworkField::MqttPassword => {
                    store.edit_secrets(|secrets| secrets.edit_mqtt(PasswordEdit::Set(text)));
                }
                NetworkField::MqttClientId => store.update(|s| s.mqtt.client_id = trimmed),
                NetworkField::MqttBaseTopic => {
                    let topic = if trimmed.is_empty() {
                        DEFAULT_BASE_TOPIC.to_owned()
                    } else {
                        trimmed
                    };
                    if check_base_topic(&topic).is_err() || topic.split('/').any(str::is_empty) {
                        return Err(NetworkError::BaseTopic);
                    }
                    store.update(|s| s.mqtt.base_topic = topic);
                }
                NetworkField::MqttInterval => {
                    let seconds = if trimmed.is_empty() {
                        DEFAULT_INTERVAL_S
                    } else {
                        trimmed
                            .parse::<u32>()
                            .ok()
                            .and_then(|seconds| check_interval(seconds).ok())
                            .ok_or(NetworkError::Interval)?
                    };
                    store.update(|s| s.mqtt.interval_s = seconds);
                }
                NetworkField::SmtpHost => store.update(|s| s.smtp.host = trimmed),
                NetworkField::SmtpPort => {
                    let port = parse_port(&trimmed)?;
                    store.update(|s| s.smtp.port = port);
                }
                NetworkField::SmtpUser => store.update(|s| s.smtp.user = trimmed),
                NetworkField::SmtpPassword => {
                    store.edit_secrets(|secrets| secrets.edit_smtp(PasswordEdit::Set(text)));
                }
                NetworkField::SmtpSender => store.update(|s| s.smtp.sender = trimmed),
            }
        }
        NetworkChange::MqttTls(on) => store.update(|s| s.mqtt.tls = on),
        NetworkChange::MqttCaFile(path) => store.update(|s| s.mqtt.ca_file = path),
        NetworkChange::Security(security) => store.update(|s| s.smtp.security = security),
    }
    if broker && let Some(mqtt) = mqtt {
        mqtt.configure(broker_config(store));
    }
    Ok(())
}

/// The text that the input of `field` shows for the stored setting. A password input shows none.
pub fn stored_text(store: &SettingsStore, field: NetworkField) -> String {
    let (mqtt, smtp) = (&store.values.mqtt, &store.values.smtp);
    let port = |port: Option<u16>| port.map(|port| port.to_string()).unwrap_or_default();
    match field {
        NetworkField::MqttHost => mqtt.host.clone(),
        NetworkField::MqttPort => port(mqtt.port),
        NetworkField::MqttUser => mqtt.user.clone(),
        NetworkField::MqttPassword | NetworkField::SmtpPassword => String::new(),
        NetworkField::MqttClientId => mqtt.client_id.clone(),
        // The default shows as the dim text of the empty input.
        NetworkField::MqttBaseTopic if mqtt.base_topic == DEFAULT_BASE_TOPIC => String::new(),
        NetworkField::MqttBaseTopic => mqtt.base_topic.clone(),
        NetworkField::MqttInterval => mqtt.interval_s.to_string(),
        NetworkField::SmtpHost => smtp.host.clone(),
        NetworkField::SmtpPort => port(smtp.port),
        NetworkField::SmtpUser => smtp.user.clone(),
        NetworkField::SmtpSender => smtp.sender.clone(),
    }
}

/// The placeholder of a password input while a password is set: eight dots. The input never
/// shows the stored password.
pub const PASSWORD_DOTS: &str = "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";

/// A text input of the group "Network".
#[derive(Clone, Debug, PartialEq)]
pub struct NetworkInput {
    pub field: NetworkField,
    pub label: String,
    /// The stored setting. Always empty for a password.
    pub value: String,
    /// The default that shows as dim text in the empty input, or the dots of a password.
    pub placeholder: String,
    pub unit: Option<String>,
    /// A number input: it is narrower.
    pub short: bool,
    pub password: bool,
    /// Why the app refused the last text of this input.
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NetworkRow {
    Input(NetworkInput),
    Tls {
        label: String,
        on: bool,
    },
    CaFile {
        label: String,
        /// `None` without a file: the row shows `none`.
        path: Option<String>,
        none: String,
        choose: String,
    },
    Security {
        label: String,
        value: SmtpSecurity,
        shown: String,
        options: Vec<(SmtpSecurity, String)>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrokerState {
    Off,
    Connecting,
    Connected,
    Failed,
}

/// The row "Connection" of the MQTT broker.
#[derive(Clone, Debug, PartialEq)]
pub struct BrokerRow {
    pub label: String,
    pub state: BrokerState,
    pub value: String,
    /// The host and the port of a connection, or the last error text.
    pub caption: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NetworkCard {
    pub title: String,
    pub mqtt_title: String,
    pub connection: BrokerRow,
    pub mqtt: Vec<NetworkRow>,
    /// "The password goes over the network in clear text". It blocks nothing.
    pub mqtt_warning: Option<String>,
    pub smtp_title: String,
    pub smtp: Vec<NetworkRow>,
    /// The login without encryption. It blocks nothing.
    pub smtp_warning: Option<String>,
    pub note: String,
}

impl NetworkCard {
    /// The inputs of both halves, in the order of the rows.
    pub fn inputs(&self) -> impl Iterator<Item = &NetworkInput> {
        self.mqtt
            .iter()
            .chain(&self.smtp)
            .filter_map(|row| match row {
                NetworkRow::Input(input) => Some(input),
                _ => None,
            })
    }

    pub fn input(&self, field: NetworkField) -> Option<&NetworkInput> {
        self.inputs().find(|input| input.field == field)
    }
}

fn security_name(locale: Locale, security: SmtpSecurity) -> String {
    match security {
        SmtpSecurity::Starttls => locale.tr("settings.network.security_starttls"),
        SmtpSecurity::Tls => locale.tr("settings.network.security_tls"),
        SmtpSecurity::None => locale.tr("settings.network.security_none"),
    }
}

/// The text of a failed connection to the broker. Each class of error has its own sentence. An
/// error without a class shows after a general sentence, as its detail.
fn failure_text(locale: Locale, failure: &MqttFailure) -> String {
    match failure.class {
        FailureClass::Login => locale.tr("settings.network.failure.login"),
        FailureClass::Unreachable => locale.tr("settings.network.failure.unreachable"),
        FailureClass::Untrusted => locale.tr("settings.network.failure.untrusted"),
        FailureClass::NameMismatch => locale.tr("settings.network.failure.name_mismatch"),
        FailureClass::Timeout => locale.tr("settings.network.failure.timeout"),
        FailureClass::CaFile => locale.tr("settings.network.failure.ca_file"),
        FailureClass::Other => locale.fmt(
            "settings.network.failure.other",
            &[("detail", &failure.text)],
        ),
    }
}

fn network_card(
    locale: Locale,
    store: &SettingsStore,
    status: &MqttStatus,
    ui: &NetworkUi,
) -> NetworkCard {
    let (mqtt, smtp) = (&store.values.mqtt, &store.values.smtp);
    let secrets = &store.secrets;
    let input = |field: NetworkField, key: &str, placeholder: String| NetworkInput {
        field,
        label: locale.tr(key),
        value: stored_text(store, field),
        placeholder,
        unit: None,
        short: matches!(
            field,
            NetworkField::MqttPort | NetworkField::MqttInterval | NetworkField::SmtpPort
        ),
        password: field.is_password(),
        error: ui
            .refused
            .filter(|(refused, _)| *refused == field)
            .map(|(_, error)| error.text(locale)),
    };
    let dots = |set: bool| {
        if set {
            PASSWORD_DOTS.to_owned()
        } else {
            String::new()
        }
    };
    // The default of the port follows the TLS switch.
    let default_port = MqttSettings {
        port: None,
        ..mqtt.clone()
    }
    .effective_port();
    let label = locale.tr("settings.network.connection");
    let connection = match status {
        MqttStatus::Off => BrokerRow {
            label,
            state: BrokerState::Off,
            value: locale.tr("settings.network.state_off"),
            caption: None,
        },
        MqttStatus::Connecting => BrokerRow {
            label,
            state: BrokerState::Connecting,
            value: locale.tr("settings.network.state_connecting"),
            caption: None,
        },
        MqttStatus::Connected => BrokerRow {
            label,
            state: BrokerState::Connected,
            value: locale.tr("settings.network.state_connected"),
            caption: Some(format!("{}:{}", mqtt.host.trim(), mqtt.effective_port())),
        },
        MqttStatus::Failed(failure) => BrokerRow {
            label,
            state: BrokerState::Failed,
            value: locale.tr("settings.network.state_failed"),
            caption: Some(failure_text(locale, failure)),
        },
    };
    NetworkCard {
        title: locale.tr("settings.network.title"),
        mqtt_title: locale.tr("settings.network.mqtt"),
        connection,
        mqtt: vec![
            NetworkRow::Input(input(
                NetworkField::MqttHost,
                "settings.network.host",
                String::new(),
            )),
            NetworkRow::Input(input(
                NetworkField::MqttPort,
                "settings.network.port",
                default_port.to_string(),
            )),
            NetworkRow::Tls {
                label: locale.tr("settings.network.tls"),
                on: mqtt.tls,
            },
            NetworkRow::CaFile {
                label: locale.tr("settings.network.ca_file"),
                path: (!mqtt.ca_file.trim().is_empty()).then(|| mqtt.ca_file.clone()),
                none: locale.tr("settings.network.no_file"),
                choose: locale.tr("settings.network.choose"),
            },
            NetworkRow::Input(input(
                NetworkField::MqttUser,
                "settings.network.user",
                String::new(),
            )),
            NetworkRow::Input(input(
                NetworkField::MqttPassword,
                "settings.network.password",
                dots(secrets.mqtt.is_set()),
            )),
            NetworkRow::Input(input(
                NetworkField::MqttClientId,
                "settings.network.client_id",
                format!("nicecooling-{}", hostname()),
            )),
            NetworkRow::Input(input(
                NetworkField::MqttBaseTopic,
                "settings.network.base_topic",
                DEFAULT_BASE_TOPIC.to_owned(),
            )),
            NetworkRow::Input(NetworkInput {
                unit: Some(locale.tr("settings.network.seconds")),
                ..input(
                    NetworkField::MqttInterval,
                    "settings.network.interval",
                    DEFAULT_INTERVAL_S.to_string(),
                )
            }),
        ],
        mqtt_warning: mqtt
            .warns_plain_password(&secrets.mqtt)
            .then(|| locale.tr("settings.network.warning_mqtt")),
        smtp_title: locale.tr("settings.network.smtp"),
        smtp: vec![
            NetworkRow::Input(input(
                NetworkField::SmtpHost,
                "settings.network.host",
                String::new(),
            )),
            NetworkRow::Security {
                label: locale.tr("settings.network.security"),
                value: smtp.security,
                shown: security_name(locale, smtp.security),
                options: [
                    SmtpSecurity::Starttls,
                    SmtpSecurity::Tls,
                    SmtpSecurity::None,
                ]
                .into_iter()
                .map(|security| (security, security_name(locale, security)))
                .collect(),
            },
            NetworkRow::Input(input(
                NetworkField::SmtpPort,
                "settings.network.port",
                smtp.security.default_port().to_string(),
            )),
            NetworkRow::Input(input(
                NetworkField::SmtpUser,
                "settings.network.user",
                String::new(),
            )),
            NetworkRow::Input(input(
                NetworkField::SmtpPassword,
                "settings.network.password",
                dots(secrets.smtp.is_set()),
            )),
            NetworkRow::Input(input(
                NetworkField::SmtpSender,
                "settings.network.sender",
                String::new(),
            )),
        ],
        smtp_warning: smtp
            .warns_plain_login()
            .then(|| locale.tr("settings.network.warning_smtp")),
        note: locale.tr("settings.network.note"),
    }
}

/// A switch of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchKey {
    StartAtLogin,
    Tray,
    Warnings,
    ProfileSwitchedByRule,
    ExternalChange,
}

impl SwitchKey {
    pub fn change(self, on: bool) -> Change {
        match self {
            Self::StartAtLogin => Change::StartAtLogin(on),
            Self::Tray => Change::Tray(on),
            Self::Warnings => Change::Warnings(on),
            Self::ProfileSwitchedByRule => Change::ProfileSwitchedByRule(on),
            Self::ExternalChange => Change::ExternalChange(on),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SwitchRow {
    pub key: SwitchKey,
    pub label: String,
    pub on: bool,
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LanguageRow {
    pub label: String,
    pub value: Language,
    pub shown: String,
    pub options: Vec<(Language, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    pub text: String,
    pub link: String,
    pub dismiss: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionKind {
    Connecting,
    Connected,
    Offline,
    Down,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConnectionRow {
    pub label: String,
    pub kind: ConnectionKind,
    pub value: String,
    pub text: Option<String>,
    /// The commands of the "Daemon down" state.
    pub commands: Vec<String>,
    pub try_again: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InfoRow {
    pub label: String,
    pub value: String,
    /// The row has no control: every row of Daemon and About.
    pub read_only: bool,
    /// The daemon gives the value: it shows grey bars while the app waits for it.
    pub from_daemon: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DaemonCard {
    pub title: String,
    pub connection: ConnectionRow,
    /// Grey bars in place of the values of the daemon rows.
    pub loading: bool,
    pub rows: Vec<InfoRow>,
    pub mismatch: Option<String>,
    pub board_note: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AboutCard {
    pub title: String,
    pub rows: Vec<InfoRow>,
    pub project_label: String,
    pub project_url: &'static str,
    pub note: String,
    pub firmware: String,
}

/// A choice of one of the two periods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeriodChange {
    Sample(SamplePeriod),
    Minute(MinutePeriod),
}

impl PeriodChange {
    pub fn seconds(self) -> u64 {
        match self {
            Self::Sample(period) => period.seconds(),
            Self::Minute(period) => period.seconds(),
        }
    }

    /// The table whose rows the period keeps.
    pub fn table(self) -> Table {
        match self {
            Self::Sample(_) => Table::Samples,
            Self::Minute(_) => Table::Minutes,
        }
    }

    /// The text of the database, as the identifier of the choice.
    pub fn id(self) -> &'static str {
        match self {
            Self::Sample(period) => period.text(),
            Self::Minute(period) => period.text(),
        }
    }

    fn estimate(self, series: usize) -> u64 {
        match self {
            Self::Sample(period) => period.estimate(series),
            Self::Minute(period) => period.estimate(series),
        }
    }

    fn request(self, delete_before: Option<i64>) -> HistoryRequest {
        match self {
            Self::Sample(period) => HistoryRequest::SetSamplePeriod {
                period,
                delete_before,
            },
            Self::Minute(period) => HistoryRequest::SetMinutePeriod {
                period,
                delete_before,
            },
        }
    }

    fn name(self, locale: Locale) -> String {
        locale.tr(&format!("settings.history.period_{}", self.id()))
    }
}

/// What the last read of the history database gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreState {
    /// The database is from a newer version, or the app cannot open it.
    NotOpen,
    /// The two periods. `None` is a stored value that is not a choice.
    Open {
        sample: Option<SamplePeriod>,
        minute: Option<MinutePeriod>,
    },
}

/// Read the size of the store on disk and the two periods.
pub fn read_store(path: &Path) -> (u64, StoreState) {
    let periods = HistoryDb::open_reader(path)
        .ok()
        .flatten()
        .and_then(|db| Some((db.sample_period().ok()?, db.minute_period().ok()?)));
    let state = periods.map_or(StoreState::NotOpen, |(sample, minute)| StoreState::Open {
        sample,
        minute,
    });
    (disk_size(path), state)
}

/// The count of the rows that a confirmation names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowCount<T> {
    Counting,
    Rows(T),
    Failed(String),
}

/// The confirmation of a change to a shorter period.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodConfirm {
    pub change: PeriodChange,
    /// The rows from before this Unix time are counted, and then deleted.
    pub before: i64,
    pub rows: RowCount<u64>,
}

/// What the pick of a period needs next.
#[derive(Debug)]
pub enum PeriodStep {
    Nothing,
    /// Count the rows that are older than the period, then call `counted`.
    Count(PeriodChange),
    Sent(Receiver<HistoryReply>),
}

/// The state of the card "History" and of its dialogs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsUi {
    /// The bytes on disk. `None` until the first read ends, as `store`.
    pub size: Option<u64>,
    pub store: Option<StoreState>,
    /// A history operation runs.
    pub busy: bool,
    /// Why the app records nothing.
    pub store_error: Option<String>,
    pub confirm: Option<PeriodConfirm>,
    /// The dialog "Recorded sensors" is open, with this text in its search.
    pub recorded: Option<String>,
    pub delete: Option<HistoryDelete>,
}

/// The dialog "Delete the whole history".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryDelete {
    pub rows: RowCount<HistoryCount>,
    /// The switch "Also delete the Notes".
    pub notes: bool,
}

impl SettingsUi {
    /// "Delete" of the whole history opens its dialog. The caller then counts the rows.
    pub fn open_delete(&mut self) {
        self.delete = Some(HistoryDelete {
            rows: RowCount::Counting,
            notes: false,
        });
    }

    pub fn history_counted(&mut self, rows: Result<HistoryCount, String>) {
        if let Some(delete) = &mut self.delete {
            delete.rows = match rows {
                Ok(rows) => RowCount::Rows(rows),
                Err(error) => RowCount::Failed(error),
            };
        }
    }

    /// The button "Delete history".
    pub fn confirm_delete(&mut self, history: &HistoryHandle) -> Option<Receiver<HistoryReply>> {
        let delete = self
            .delete
            .take_if(|delete| matches!(delete.rows, RowCount::Rows(_)) && !history.busy())?;
        let notes = delete.notes;
        send(HistoryRequest::DeleteHistory { notes }, history)
    }

    /// The user picks a period. A choice that can delete rows waits for their count.
    pub fn pick_period(&mut self, change: PeriodChange, history: &HistoryHandle) -> PeriodStep {
        let Some(StoreState::Open { sample, minute }) = self.store else {
            return PeriodStep::Nothing;
        };
        let stored = match change {
            PeriodChange::Sample(_) => sample.map(SamplePeriod::seconds),
            PeriodChange::Minute(_) => minute.map(MinutePeriod::seconds),
        };
        match stored {
            Some(stored) if stored == change.seconds() => PeriodStep::Nothing,
            Some(stored) if stored < change.seconds() => {
                send(change.request(None), history).map_or(PeriodStep::Nothing, PeriodStep::Sent)
            }
            _ => {
                self.confirm = Some(PeriodConfirm {
                    change,
                    before: (now_us() / 1_000_000) as i64 - change.seconds() as i64,
                    rows: RowCount::Counting,
                });
                PeriodStep::Count(change)
            }
        }
    }

    /// The count for `change` is there. With no row, the change applies with no question.
    pub fn counted(
        &mut self,
        change: PeriodChange,
        rows: Result<u64, String>,
        history: &HistoryHandle,
    ) -> Option<Receiver<HistoryReply>> {
        let confirm = self.confirm.as_mut().filter(|confirm| {
            // The user can have closed the dialog, or picked another period.
            confirm.change == change && confirm.rows == RowCount::Counting
        })?;
        match rows {
            Ok(0) => {
                self.confirm = None;
                return send(change.request(None), history);
            }
            Ok(rows) => confirm.rows = RowCount::Rows(rows),
            Err(error) => confirm.rows = RowCount::Failed(error),
        }
        None
    }

    /// The destructive button of the confirmation of a period.
    pub fn confirm_period(&mut self, history: &HistoryHandle) -> Option<Receiver<HistoryReply>> {
        let confirm = self
            .confirm
            .take_if(|confirm| matches!(confirm.rows, RowCount::Rows(_)) && !history.busy())?;
        send(confirm.change.request(Some(confirm.before)), history)
    }
}

/// Send a request as the one history operation. `None` while another one runs.
pub fn send(request: HistoryRequest, history: &HistoryHandle) -> Option<Receiver<HistoryReply>> {
    let guard = history.begin()?;
    Some(history.send(request, Some(guard)))
}

/// One choice in the list of a period.
#[derive(Clone, Debug, PartialEq)]
pub struct PeriodOption {
    pub change: PeriodChange,
    pub text: String,
    pub estimate: String,
    /// The estimate has the Warning icon.
    pub large: bool,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PeriodRow {
    pub label: String,
    pub caption: String,
    pub shown: String,
    pub estimate: String,
    pub large: bool,
    pub options: Vec<PeriodOption>,
    pub enabled: bool,
    /// The stored period is not a choice: `note` has the Warning icon.
    pub not_valid: bool,
    pub note: Option<String>,
}

/// A dialog that deletes rows.
#[derive(Clone, Debug, PartialEq)]
pub struct DeleteDialog {
    pub title: String,
    pub text: String,
    /// The app counts: a spinner shows before the text.
    pub counting: bool,
    pub confirm: String,
    pub enabled: bool,
    pub cancel: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryCard {
    pub title: String,
    /// "The app does not record the history.", and the reason.
    pub not_recording: Option<(String, String)>,
    pub sample: PeriodRow,
    pub minute: PeriodRow,
    pub recorded_label: String,
    /// "61 of 62 recorded".
    pub recorded: String,
    pub choose: String,
    pub size_label: String,
    pub size: String,
    pub delete_label: String,
    pub delete_caption: String,
    pub delete_button: String,
    pub delete_enabled: bool,
    pub confirm: Option<DeleteDialog>,
    pub recorded_dialog: Option<RecordedDialog>,
    pub delete_dialog: Option<DeleteHistoryDialog>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeleteHistoryDialog {
    pub dialog: DeleteDialog,
    /// "Also delete the 12 Notes". `None` until the count is there.
    pub notes_label: Option<String>,
    pub notes: bool,
}

/// One sensor or Channel of the dialog "Recorded sensors".
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedRow {
    pub id: String,
    pub name: String,
    pub device: String,
    pub on: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecordedDialog {
    pub title: String,
    pub search: String,
    pub rows: Vec<RecordedRow>,
    /// The daemon did not report its sensors yet.
    pub offline: Option<String>,
    pub note: String,
    pub close: String,
}

/// The sensors and the Channels of the snapshot, then the ids of the list of not recorded sensors
/// that the snapshot does not hold. The second value is the number of the rows of the snapshot.
fn recorded_rows(input: &ScreenInput<'_>, store: &SettingsStore) -> (Vec<RecordedRow>, usize) {
    let snapshot = &input.state.snapshot;
    let mut excluded = store.values.history_prefs().excluded;
    let mut row = |id: &str, name: &str, device: String| RecordedRow {
        id: id.to_owned(),
        name: name.to_owned(),
        device,
        on: !excluded.remove(id),
    };
    let mut rows: Vec<RecordedRow> = snapshot
        .sensors
        .values()
        .map(|sensor| row(&sensor.id, &sensor.name, sensor.driver.clone()))
        .collect();
    let channels = input.locale.tr("nav.channels");
    rows.extend(
        snapshot
            .channels
            .values()
            .map(|channel| row(&channel.id, &channel.name, channels.clone())),
    );
    let known = rows.len();
    rows.extend(excluded.into_iter().map(|id| RecordedRow {
        name: id.clone(),
        id,
        device: String::new(),
        on: false,
    }));
    (rows, known)
}

/// A switch of the dialog "Recorded sensors". The history thread reads the list at each step.
pub fn set_recorded(store: &mut SettingsStore, id: &str, on: bool) {
    store.update(|s| {
        s.history.excluded.retain(|other| other != id);
        if !on {
            s.history.excluded.push(id.to_owned());
        }
    });
}

fn recorded_dialog(
    locale: Locale,
    search: &str,
    mut rows: Vec<RecordedRow>,
    known: usize,
) -> RecordedDialog {
    let query = search.trim().to_lowercase();
    rows.retain(|row| {
        [&row.name, &row.device, &row.id]
            .iter()
            .any(|text| text.to_lowercase().contains(&query))
    });
    RecordedDialog {
        title: locale.tr("settings.history.recorded"),
        search: locale.tr("settings.history.search"),
        rows,
        offline: (known == 0).then(|| locale.tr("settings.history.offline")),
        note: locale.tr("settings.history.recorded_note"),
        close: locale.tr("settings.history.close"),
    }
}

/// The row of one period. `stored` is the period of the database, or `None` when the stored value
/// is not a choice.
fn period_row(
    locale: Locale,
    key: &str,
    choices: &[PeriodChange],
    default: PeriodChange,
    stored: Option<PeriodChange>,
    ui: &SettingsUi,
    series: Option<usize>,
) -> PeriodRow {
    let open = matches!(ui.store, Some(StoreState::Open { .. }));
    let estimate = |change: PeriodChange| match series.filter(|_| open) {
        Some(series) => {
            let bytes = change.estimate(series);
            let size = size_text(locale, bytes);
            (
                locale.fmt("settings.history.about", &[("size", &size)]),
                bytes > ESTIMATE_WARNING_BYTES,
            )
        }
        None => ("--".to_owned(), false),
    };
    let shown = stored.unwrap_or(default);
    let not_valid = open && stored.is_none();
    let (text, large) = estimate(shown);
    PeriodRow {
        label: locale.tr(&format!("settings.history.{key}")),
        caption: locale.tr(&format!("settings.history.{key}_text")),
        shown: if open {
            shown.name(locale)
        } else {
            "--".to_owned()
        },
        estimate: text,
        large,
        options: choices
            .iter()
            .map(|change| {
                let (estimate, large) = estimate(*change);
                PeriodOption {
                    change: *change,
                    text: change.name(locale),
                    estimate,
                    large,
                    selected: *change == shown,
                }
            })
            .collect(),
        enabled: open && !ui.busy,
        not_valid,
        note: if open && ui.busy {
            Some(locale.tr("history.busy"))
        } else if not_valid {
            Some(locale.tr("settings.history.not_valid"))
        } else if ui.store == Some(StoreState::NotOpen) {
            Some(locale.tr("settings.history.not_open"))
        } else {
            None
        },
    }
}

/// The confirmation of a shorter period.
fn period_dialog(locale: Locale, confirm: &PeriodConfirm) -> DeleteDialog {
    let key = match confirm.change {
        PeriodChange::Sample(_) => "sample",
        PeriodChange::Minute(_) => "minute",
    };
    let period = confirm.change.name(locale);
    DeleteDialog {
        title: locale.tr(&format!("settings.history.{key}")),
        text: match &confirm.rows {
            RowCount::Counting => locale.tr("settings.history.counting"),
            RowCount::Rows(rows) => rows_text(
                locale,
                &format!("settings.history.deletes_{key}"),
                *rows,
                &[("period", &period)],
            ),
            RowCount::Failed(error) => error.clone(),
        },
        counting: confirm.rows == RowCount::Counting,
        confirm: locale.tr(&format!("settings.history.delete_{key}")),
        enabled: matches!(confirm.rows, RowCount::Rows(_)),
        cancel: locale.tr("settings.history.cancel"),
    }
}

fn delete_history_dialog(locale: Locale, delete: &HistoryDelete) -> DeleteHistoryDialog {
    let (text, notes_label) = match &delete.rows {
        RowCount::Counting => (locale.tr("settings.history.counting"), None),
        RowCount::Rows(rows) => {
            let samples = rows_text(locale, "history.rows.samples", rows.samples, &[]);
            let minutes = rows_text(locale, "history.rows.minutes", rows.minutes, &[]);
            let series = rows_text(locale, "history.rows.series", rows.series as u64, &[]);
            (
                locale.fmt(
                    "settings.history.delete_question",
                    &[
                        ("samples", &samples),
                        ("minutes", &minutes),
                        ("series", &series),
                    ],
                ),
                Some(rows_text(
                    locale,
                    "settings.history.delete_notes",
                    rows.notes,
                    &[],
                )),
            )
        }
        RowCount::Failed(error) => (error.clone(), None),
    };
    DeleteHistoryDialog {
        dialog: DeleteDialog {
            title: locale.tr("settings.history.delete_all"),
            text,
            counting: delete.rows == RowCount::Counting,
            confirm: locale.tr("settings.history.delete_history"),
            enabled: matches!(delete.rows, RowCount::Rows(_)),
            cancel: locale.tr("settings.history.cancel"),
        },
        notes_label,
        notes: delete.notes,
    }
}

fn history_card(input: &ScreenInput<'_>, store: &SettingsStore, ui: &SettingsUi) -> HistoryCard {
    let locale = input.locale;
    let (rows, known) = recorded_rows(input, store);
    let recorded = rows.iter().filter(|row| row.on).count();
    let series = (known > 0).then_some(recorded);
    let (sample, minute) = match ui.store {
        Some(StoreState::Open { sample, minute }) => (sample, minute),
        _ => (None, None),
    };
    HistoryCard {
        title: locale.tr("settings.history.title"),
        not_recording: ui
            .store_error
            .clone()
            .map(|reason| (locale.tr("settings.history.not_recording"), reason)),
        sample: period_row(
            locale,
            "sample",
            &SamplePeriod::ALL.map(PeriodChange::Sample),
            PeriodChange::Sample(SamplePeriod::default()),
            sample.map(PeriodChange::Sample),
            ui,
            series,
        ),
        minute: period_row(
            locale,
            "minute",
            &MinutePeriod::ALL.map(PeriodChange::Minute),
            PeriodChange::Minute(MinutePeriod::default()),
            minute.map(PeriodChange::Minute),
            ui,
            series,
        ),
        recorded_label: locale.tr("settings.history.recorded"),
        recorded: if known > 0 {
            locale.fmt(
                "settings.history.recorded_count",
                &[
                    ("recorded", &recorded.to_string()),
                    ("all", &known.to_string()),
                ],
            )
        } else {
            let count = rows.len().to_string();
            locale.fmt("settings.history.not_recorded_count", &[("count", &count)])
        },
        choose: locale.tr("settings.history.choose"),
        size_label: locale.tr("settings.history.size"),
        size: ui
            .size
            .map_or_else(|| "--".to_owned(), |bytes| size_text(locale, bytes)),
        delete_label: locale.tr("settings.history.delete_all"),
        delete_caption: match ui.store {
            Some(StoreState::NotOpen) => locale.tr("settings.history.not_open"),
            Some(_) if ui.busy => locale.tr("history.busy"),
            _ => locale.tr("settings.history.delete_all_text"),
        },
        delete_button: locale.tr("settings.history.delete"),
        delete_enabled: matches!(ui.store, Some(StoreState::Open { .. })) && !ui.busy,
        delete_dialog: ui
            .delete
            .as_ref()
            .map(|delete| delete_history_dialog(locale, delete)),
        confirm: ui
            .confirm
            .as_ref()
            .map(|confirm| period_dialog(locale, confirm)),
        recorded_dialog: ui
            .recorded
            .as_ref()
            .map(|search| recorded_dialog(locale, search, rows, known)),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingsModel {
    pub language_title: String,
    pub language: LanguageRow,
    pub start_title: String,
    pub start: SwitchRow,
    pub tray: SwitchRow,
    pub tray_hint: Option<Hint>,
    pub notifications_title: String,
    pub notifications: Vec<SwitchRow>,
    pub notifications_note: String,
    pub network: NetworkCard,
    pub history: HistoryCard,
    pub daemon: DaemonCard,
    pub about: AboutCard,
    /// The last write of the settings file or the autostart override that failed.
    pub error: Option<String>,
}

impl SettingsModel {
    pub fn build(input: &ScreenInput<'_>, store: &SettingsStore, ui: &SettingsUi) -> Self {
        Self::build_with(input, store, &MqttStatus::Off, &NetworkUi::default(), ui)
    }

    /// As `build`, with the state of the MQTT connection and the state of the group "Network".
    pub fn build_with(
        input: &ScreenInput<'_>,
        store: &SettingsStore,
        status: &MqttStatus,
        network: &NetworkUi,
        ui: &SettingsUi,
    ) -> Self {
        let locale = input.locale;
        let values = &store.values;
        let language = values.language();
        let language_name = |language| match language {
            Language::System => locale.tr("settings.language.system"),
            Language::English => locale.tr("settings.language.en"),
            Language::Italian => locale.tr("settings.language.it"),
            Language::German => locale.tr("settings.language.de"),
            Language::French => locale.tr("settings.language.fr"),
        };
        let switch = |switch: SwitchKey, key: &str, on: bool, text: Option<&str>| SwitchRow {
            key: switch,
            label: locale.tr(key),
            on,
            text: text.map(|key| locale.tr(key)),
        };
        Self {
            language_title: locale.tr("settings.language.title"),
            language: LanguageRow {
                label: locale.tr("settings.language.label"),
                value: language,
                shown: language_name(language),
                options: [
                    Language::System,
                    Language::English,
                    Language::Italian,
                    Language::German,
                    Language::French,
                ]
                .into_iter()
                .map(|l| (l, language_name(l)))
                .collect(),
            },
            start_title: locale.tr("settings.start.title"),
            start: switch(
                SwitchKey::StartAtLogin,
                "settings.start.login",
                store.start_at_login(),
                Some("settings.start.login_text"),
            ),
            tray: switch(
                SwitchKey::Tray,
                "settings.start.tray",
                values.tray,
                (!values.tray).then_some("settings.start.tray_off"),
            ),
            tray_hint: store.tray_hint_needed().then(|| Hint {
                text: locale.tr("settings.hint.tray"),
                link: locale.tr("settings.hint.tray_link"),
                dismiss: locale.tr("settings.hint.dismiss"),
            }),
            notifications_title: locale.tr("settings.notifications.title"),
            notifications: vec![
                switch(
                    SwitchKey::Warnings,
                    "settings.notifications.warnings",
                    values.notifications.warnings,
                    None,
                ),
                switch(
                    SwitchKey::ProfileSwitchedByRule,
                    "settings.notifications.profile",
                    values.notifications.profile_switched_by_rule,
                    None,
                ),
                switch(
                    SwitchKey::ExternalChange,
                    "settings.notifications.external",
                    values.notifications.external_change,
                    None,
                ),
            ],
            notifications_note: locale.tr("settings.notifications.note"),
            network: network_card(locale, store, status, network),
            history: history_card(input, store, ui),
            daemon: daemon_card(input),
            about: AboutCard {
                title: locale.tr("settings.about.title"),
                rows: vec![
                    InfoRow {
                        label: locale.tr("settings.about.name"),
                        value: "NiceCooling".to_owned(),
                        read_only: true,
                        from_daemon: false,
                    },
                    InfoRow {
                        label: locale.tr("settings.about.version"),
                        value: APP_VERSION.to_owned(),
                        read_only: true,
                        from_daemon: false,
                    },
                    InfoRow {
                        label: locale.tr("settings.about.license"),
                        value: locale.tr("settings.about.license_value"),
                        read_only: true,
                        from_daemon: false,
                    },
                ],
                project_label: locale.tr("settings.about.project"),
                project_url: PROJECT_URL,
                note: locale.tr("settings.about.note"),
                firmware: locale.tr("settings.about.firmware"),
            },
            error: store.error.clone(),
        }
    }
}

fn daemon_card(input: &ScreenInput<'_>) -> DaemonCard {
    let locale: Locale = input.locale;
    let state = input.state;
    let snapshot = &state.snapshot;
    let connecting = state.link == Link::Connecting;
    let connection = match state.link {
        Link::Connecting => ConnectionRow {
            label: locale.tr("settings.daemon.connection"),
            kind: ConnectionKind::Connecting,
            value: locale.tr("status.connecting"),
            text: None,
            commands: Vec::new(),
            try_again: None,
        },
        Link::Online => ConnectionRow {
            label: locale.tr("settings.daemon.connection"),
            kind: ConnectionKind::Connected,
            value: locale.tr("settings.daemon.connected"),
            text: None,
            commands: Vec::new(),
            try_again: None,
        },
        Link::Offline => ConnectionRow {
            label: locale.tr("settings.daemon.connection"),
            kind: ConnectionKind::Offline,
            value: locale.tr("settings.daemon.offline"),
            text: Some(locale.tr("settings.daemon.offline_text")),
            commands: Vec::new(),
            try_again: Some(locale.tr("settings.daemon.try_again")),
        },
        Link::Down => ConnectionRow {
            label: locale.tr("settings.daemon.connection"),
            kind: ConnectionKind::Down,
            value: locale.tr("settings.daemon.down"),
            text: Some(locale.tr("settings.daemon.down_text")),
            commands: vec![
                "systemctl status nicecoolingd".to_owned(),
                "systemctl restart nicecoolingd".to_owned(),
            ],
            try_again: Some(locale.tr("settings.daemon.try_again")),
        },
    };
    let board = snapshot.board.as_ref().map(|board| {
        if board.model.is_empty() {
            board.vendor.clone()
        } else {
            board.model.clone()
        }
    });
    let board_file = snapshot
        .board
        .as_ref()
        .map(|b| b.board_file.clone())
        .filter(|file| !file.is_empty());
    let dash = || "--".to_owned();
    let rows = vec![
        InfoRow {
            label: locale.tr("settings.daemon.version"),
            value: if snapshot.daemon_version.is_empty() {
                dash()
            } else {
                snapshot.daemon_version.clone()
            },
            read_only: true,
            from_daemon: true,
        },
        InfoRow {
            label: locale.tr("settings.daemon.app_version"),
            value: APP_VERSION.to_owned(),
            read_only: true,
            from_daemon: false,
        },
        InfoRow {
            label: locale.tr("settings.daemon.board"),
            value: match (&board, &board_file) {
                (Some(name), Some(file)) => format!("{name}, {file}"),
                (Some(name), None) => name.clone(),
                _ => dash(),
            },
            read_only: true,
            from_daemon: true,
        },
        InfoRow {
            label: locale.tr("settings.daemon.state_directory"),
            value: STATE_DIRECTORY.to_owned(),
            read_only: true,
            from_daemon: false,
        },
    ];
    let mismatch = (!snapshot.daemon_version.is_empty() && snapshot.daemon_version != APP_VERSION)
        .then(|| {
            locale.fmt(
                "settings.daemon.mismatch",
                &[("daemon", &snapshot.daemon_version), ("app", APP_VERSION)],
            )
        });
    DaemonCard {
        title: locale.tr("settings.daemon.title"),
        connection,
        loading: connecting,
        rows,
        mismatch,
        board_note: (board.is_some() && board_file.is_none()).then(|| {
            locale.fmt(
                "settings.daemon.no_board_file",
                &[("board", board.as_deref().unwrap_or_default())],
            )
        }),
    }
}
