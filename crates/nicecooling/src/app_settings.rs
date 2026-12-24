//! The app settings file `$XDG_CONFIG_HOME/nicecooling/settings.toml` (`docs/storage.md`).
//! The app is the only writer. A missing or unreadable file gives the defaults.

use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::graphs::secrets::Secrets;
use crate::history::prefs::HistoryPrefs;
use crate::i18n::Language;
use crate::mqtt::settings::{MqttSettings, lenient};
use crate::notify::NotifyPrefs;
use crate::smtp::settings::SmtpSettings;

pub const SCHEMA_VERSION: u32 = 1;

/// Hint ids that "Do not show this again" stores.
pub const HINT_APPINDICATOR: &str = "appindicator";
pub const HINT_IMMEDIATE_SWITCHING: &str = "immediate_switching_warning";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub warnings: bool,
    pub profile_switched_by_rule: bool,
    pub external_change: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        let prefs = NotifyPrefs::default();
        Self {
            warnings: prefs.warnings,
            profile_switched_by_rule: prefs.profile_switched_by_rule,
            external_change: prefs.external_change,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hints {
    pub dismissed: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HiddenSensors {
    /// The sensors that the Sensors screen hides.
    pub hidden: Vec<String>,
}

/// The table `[history]`. The two periods are not here: they are in `history.db`, so a settings
/// file that is absent or broken deletes no row.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistorySettings {
    /// The sensors and the Channels that the app does not record.
    pub excluded: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub schema_version: u32,
    /// `system`, `en` or `it`.
    pub language: String,
    pub tray: bool,
    pub notifications: Notifications,
    pub hints: Hints,
    pub sensors: HiddenSensors,
    /// A bad table gives the default table and leaves the other settings.
    #[serde(deserialize_with = "lenient")]
    pub mqtt: MqttSettings,
    #[serde(deserialize_with = "lenient")]
    pub smtp: SmtpSettings,
    #[serde(deserialize_with = "lenient")]
    pub history: HistorySettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            language: "system".to_owned(),
            tray: true,
            notifications: Notifications::default(),
            hints: Hints::default(),
            sensors: HiddenSensors::default(),
            mqtt: MqttSettings::default(),
            smtp: SmtpSettings::default(),
            history: HistorySettings::default(),
        }
    }
}

impl AppSettings {
    /// Read the file. Any failure gives the defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Write the file atomically (`write_atomic`).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        write_atomic(path, text.as_bytes(), 0o666)
    }

    pub fn language(&self) -> Language {
        Language::from_setting(&self.language)
    }

    pub fn notify_prefs(&self) -> NotifyPrefs {
        NotifyPrefs {
            warnings: self.notifications.warnings,
            profile_switched_by_rule: self.notifications.profile_switched_by_rule,
            external_change: self.notifications.external_change,
        }
    }

    pub fn history_prefs(&self) -> HistoryPrefs {
        HistoryPrefs {
            excluded: self.history.excluded.iter().cloned().collect(),
        }
    }

    pub fn hint_dismissed(&self, id: &str) -> bool {
        self.hints.dismissed.iter().any(|hint| hint == id)
    }

    pub fn dismiss_hint(&mut self, id: &str) {
        if !self.hint_dismissed(id) {
            self.hints.dismissed.push(id.to_owned());
        }
    }

    pub fn hidden_sensors(&self) -> std::collections::BTreeSet<String> {
        self.sensors.hidden.iter().cloned().collect()
    }

    pub fn set_hidden_sensors(&mut self, hidden: &std::collections::BTreeSet<String>) {
        self.sensors.hidden = hidden.iter().cloned().collect();
    }
}

/// Write a file atomically: a new temporary file in the directory of the target, `fsync`, rename,
/// `fsync` of the directory. The temporary file has a name of its own, `.<name>.<pid>.<n>.tmp`,
/// and is created with `O_EXCL`: two writers never share it, a file `<name>.tmp` of the user
/// stays, and `mode` (before the umask) holds at no moment wider. A settings file passes 0o666 and
/// a file with a secret passes 0o600. A path that is a symbolic link writes to the target of the
/// link, and the link stays a link. A write removes the temporary files that killed writers of the
/// same file left.
pub fn write_atomic(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    let path = link_target(path);
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    remove_leftovers(dir, &path);
    let (file, temporary) = create_temporary(&path, mode)?;
    if let Err(error) = fill_and_rename(file, &temporary, &path, bytes) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    std::fs::File::open(dir)?.sync_all()
}

fn fill_and_rename(
    mut file: std::fs::File,
    temporary: &Path,
    path: &Path,
    bytes: &[u8],
) -> std::io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(temporary, path)
}

/// The file that a chain of symbolic links ends on. A path that is not a link, or that does not
/// exist, is its own target.
fn link_target(path: &Path) -> PathBuf {
    let mut path = path.to_path_buf();
    // The same limit as the kernel: a loop of links ends here.
    for _ in 0..40 {
        let Ok(target) = std::fs::read_link(&path) else {
            break;
        };
        path = match path.parent() {
            Some(dir) => dir.join(target),
            None => target,
        };
    }
    path
}

/// A temporary file lives for one write. After this time its writer is gone.
const LEFTOVER_AGE: Duration = Duration::from_secs(60 * 60);

/// Removes the files `.<name>.<pid>.<n>.tmp` of `path` that are older than `LEFTOVER_AGE`. An
/// error does not stop the write.
fn remove_leftovers(dir: &Path, path: &Path) {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let is_temporary = |file: &str| {
        file.strip_prefix('.')
            .and_then(|rest| rest.strip_prefix(name))
            .and_then(|rest| rest.strip_prefix('.'))
            .and_then(|rest| rest.strip_suffix(".tmp"))
            .and_then(|rest| rest.split_once('.'))
            .is_some_and(|(pid, n)| pid.parse::<u32>().is_ok() && n.parse::<u32>().is_ok())
    };
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = || {
            entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > LEFTOVER_AGE))
        };
        if entry.file_name().to_str().is_some_and(is_temporary) && old() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// A new file next to `path`, with a name that no other writer has.
fn create_temporary(path: &Path, mode: u32) -> std::io::Result<(std::fs::File, PathBuf)> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    for _ in 0..16 {
        let mut name = std::ffi::OsString::from(".");
        name.push(path.file_name().unwrap_or_default());
        name.push(format!(
            ".{}.{}.tmp",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let temporary = path.with_file_name(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&temporary)
        {
            Ok(file) => return Ok((file, temporary)),
            // A file that an earlier crash left: the next number is free.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

pub fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(std::env::temp_dir)
}

pub fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir)
}

/// `$XDG_CONFIG_HOME/nicecooling/settings.toml`.
pub fn settings_path() -> PathBuf {
    config_home().join("nicecooling/settings.toml")
}

/// The user autostart directory: `$XDG_CONFIG_HOME/autostart`.
pub fn autostart_dir() -> PathBuf {
    config_home().join("autostart")
}

/// The settings file, the autostart override and the values that the service threads share.
/// A store without paths (a test, or a failed start) keeps the values in memory only.
#[derive(Clone, Debug)]
pub struct SettingsStore {
    pub values: AppSettings,
    pub path: Option<PathBuf>,
    pub autostart_dir: Option<PathBuf>,
    /// The notification thread reads these at each event.
    pub notify_prefs: std::sync::Arc<std::sync::Mutex<NotifyPrefs>>,
    /// The history thread reads these at each step.
    pub history_prefs: std::sync::Arc<std::sync::Mutex<HistoryPrefs>>,
    /// The MQTT publisher reads these at each interval.
    pub hidden_sensors: std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// False when no StatusNotifier host takes the tray icon.
    pub tray_visible: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The passwords of the MQTT broker and of the SMTP account: `secrets.toml` next to the
    /// settings file. A store without a path keeps them in memory only.
    pub secrets: Secrets,
    /// The last write that failed.
    pub error: Option<String>,
}

impl Default for SettingsStore {
    fn default() -> Self {
        Self::new(AppSettings::default(), None, None)
    }
}

impl SettingsStore {
    pub fn new(values: AppSettings, path: Option<PathBuf>, autostart_dir: Option<PathBuf>) -> Self {
        let prefs = values.notify_prefs();
        let history = values.history_prefs();
        let hidden = values.hidden_sensors();
        // A store without a path reads no file: the empty path does not exist.
        let secrets = Secrets::open(
            &path
                .as_ref()
                .map_or_else(PathBuf::new, |path| path.with_file_name("secrets.toml")),
        );
        Self {
            values,
            secrets,
            path,
            autostart_dir,
            notify_prefs: std::sync::Arc::new(std::sync::Mutex::new(prefs)),
            history_prefs: std::sync::Arc::new(std::sync::Mutex::new(history)),
            hidden_sensors: std::sync::Arc::new(std::sync::Mutex::new(hidden)),
            tray_visible: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            error: None,
        }
    }

    /// The store of the user: the real settings file and autostart directory.
    pub fn open() -> Self {
        let path = settings_path();
        Self::new(AppSettings::load(&path), Some(path), Some(autostart_dir()))
    }

    /// Change a value and write the file at once.
    pub fn update(&mut self, change: impl FnOnce(&mut AppSettings)) {
        change(&mut self.values);
        if let Ok(mut prefs) = self.notify_prefs.lock() {
            *prefs = self.values.notify_prefs();
        }
        if let Ok(mut history) = self.history_prefs.lock() {
            *history = self.values.history_prefs();
        }
        if let Ok(mut hidden) = self.hidden_sensors.lock() {
            *hidden = self.values.hidden_sensors();
        }
        self.error = self
            .path
            .as_ref()
            .and_then(|path| self.values.save(path).err())
            .map(|error| error.to_string());
    }

    /// Change a password and write `secrets.toml` at once. A store without a path writes no file.
    pub fn edit_secrets(&mut self, change: impl FnOnce(&mut Secrets)) {
        change(&mut self.secrets);
        if self.path.is_some() {
            self.error = self.secrets.save().err().map(|error| error.to_string());
        }
    }

    /// The "Start at login" switch. It follows the override file when the store has a directory.
    pub fn start_at_login(&self) -> bool {
        self.autostart_dir
            .as_ref()
            .is_none_or(|dir| crate::autostart::is_enabled(dir))
    }

    pub fn set_start_at_login(&mut self, enabled: bool) {
        if let Some(dir) = &self.autostart_dir {
            self.error = crate::autostart::set_enabled(dir, enabled)
                .err()
                .map(|error| error.to_string());
        }
    }

    pub fn tray_hint_needed(&self) -> bool {
        self.values.tray
            && !self.tray_visible.load(std::sync::atomic::Ordering::Relaxed)
            && !self.values.hint_dismissed(HINT_APPINDICATOR)
    }
}
