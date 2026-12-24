#![allow(dead_code)]
//! A copy of the type `AppSettings` before the table `[history]`: what an older app reads and saves.

use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use nicecooling::app_settings::write_atomic;
use nicecooling::i18n::Language;
use nicecooling::mqtt::settings::MqttSettings;
use nicecooling::notify::NotifyPrefs;
use nicecooling::smtp::settings::SmtpSettings;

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

/// Read a value of any shape. A value of the wrong type gives the default of the field.
fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let value = toml::Value::deserialize(deserializer)?;
    Ok(T::deserialize(value).unwrap_or_default())
}
