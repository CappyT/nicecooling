//! The settings of the history: the list of not recorded sensors in `settings.toml`, and the two
//! periods, which are in `history.db`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use nicecooling::app_settings::{AppSettings, SettingsStore};
use nicecooling::history::HistoryDb;
use nicecooling::history::prefs::{
    ESTIMATE_WARNING_BYTES, HistoryPrefs, MinutePeriod, SamplePeriod,
};

/// A new empty directory for one test.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "nicecooling-history-prefs-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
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

#[test]
fn excluded_list_is_empty_by_default() {
    assert!(AppSettings::default().history.excluded.is_empty());
    assert!(HistoryPrefs::default().excluded.is_empty());
    // A settings file of an earlier version has no table `[history]`.
    let dir = Dir::new();
    let path = dir.0.join("settings.toml");
    std::fs::write(&path, "schema_version = 1\nlanguage = \"it\"\n").unwrap();
    let loaded = AppSettings::load(&path);
    assert_eq!(loaded.language, "it");
    assert!(loaded.history_prefs().excluded.is_empty());
}

#[test]
fn excluded_list_roundtrip() {
    let dir = Dir::new();
    let path = dir.0.join("settings.toml");
    let mut store = SettingsStore::new(AppSettings::default(), Some(path.clone()), None);
    store.update(|s| s.history.excluded = vec!["gpu_temp".into(), "nct6798_pwm6".into()]);
    assert_eq!(store.error, None);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("[history]\nexcluded = [\"gpu_temp\", \"nct6798_pwm6\"]"),
        "{text}"
    );
    assert_eq!(AppSettings::load(&path), store.values);
}

#[test]
fn settings_file_holds_no_period() {
    let text = toml::to_string(&AppSettings::default()).unwrap();
    assert!(text.contains("[history]"), "{text}");
    assert!(!text.contains("period"), "{text}");
}

#[test]
fn period_text_roundtrip() {
    let samples: Vec<_> = SamplePeriod::ALL.iter().map(|p| p.text()).collect();
    assert_eq!(samples, ["24h", "48h", "7d", "30d"]);
    for period in SamplePeriod::ALL {
        assert_eq!(SamplePeriod::parse(period.text()), Some(period));
    }
    let minutes: Vec<_> = MinutePeriod::ALL.iter().map(|p| p.text()).collect();
    assert_eq!(minutes, ["30d", "90d", "1y", "2y", "5y"]);
    for period in MinutePeriod::ALL {
        assert_eq!(MinutePeriod::parse(period.text()), Some(period));
    }
    for text in ["", "3d", "48H", " 48h", "90d", "1y"] {
        assert_eq!(SamplePeriod::parse(text), None, "{text:?}");
    }
    assert_eq!(MinutePeriod::parse("48h"), None);
    assert_eq!(SamplePeriod::default().text(), "48h");
    assert_eq!(MinutePeriod::default().text(), "1y");
}

#[test]
fn period_seconds_table() {
    const DAY: u64 = 86_400;
    let samples: Vec<_> = SamplePeriod::ALL.iter().map(|p| p.seconds()).collect();
    assert_eq!(samples, [DAY, 2 * DAY, 7 * DAY, 30 * DAY]);
    let minutes: Vec<_> = MinutePeriod::ALL.iter().map(|p| p.seconds()).collect();
    assert_eq!(
        minutes,
        [30 * DAY, 90 * DAY, 365 * DAY, 730 * DAY, 1825 * DAY]
    );
}

#[test]
fn estimate_60_series_48h_is_238_464_000_bytes() {
    assert_eq!(SamplePeriod::TwoDays.estimate(60), 238_464_000);
    assert!(SamplePeriod::TwoDays.estimate(60) <= ESTIMATE_WARNING_BYTES);
}

#[test]
fn estimate_60_series_1y_is_1_387_584_000_bytes() {
    assert_eq!(MinutePeriod::Year.estimate(60), 1_387_584_000);
    assert!(MinutePeriod::Year.estimate(60) <= ESTIMATE_WARNING_BYTES);
}

#[test]
fn estimate_30d_samples_is_above_the_icon_limit() {
    assert_eq!(ESTIMATE_WARNING_BYTES, 2_000_000_000);
    assert_eq!(SamplePeriod::Month.estimate(60), 3_576_960_000);
    assert!(SamplePeriod::Month.estimate(60) > ESTIMATE_WARNING_BYTES);
}

#[test]
fn store_update_shares_the_excluded_list() {
    let mut store = SettingsStore::default();
    let shared = store.history_prefs.clone();
    assert!(shared.lock().unwrap().excluded.is_empty());
    store.update(|s| s.history.excluded = vec!["gpu_temp".into()]);
    assert!(shared.lock().unwrap().excluded.contains("gpu_temp"));
    store.update(|s| s.history.excluded.clear());
    assert!(shared.lock().unwrap().excluded.is_empty());
    // The list of a file is there from the start.
    let mut values = AppSettings::default();
    values.history.excluded = vec!["gpu_temp".into()];
    let store = SettingsStore::new(values, None, None);
    assert!(
        store
            .history_prefs
            .lock()
            .unwrap()
            .excluded
            .contains("gpu_temp")
    );
}

/// The periods 30 days and 5 years stay when the app starts with this settings file.
fn periods_stay_with(settings: Option<&str>) {
    let dir = Dir::new();
    let database = dir.0.join("history.db");
    let db = HistoryDb::open(&database).unwrap();
    db.set_sample_period(SamplePeriod::Month).unwrap();
    db.set_minute_period(MinutePeriod::FiveYears).unwrap();
    drop(db);
    let path = dir.0.join("settings.toml");
    if let Some(text) = settings {
        std::fs::write(&path, text).unwrap();
    }
    let store = SettingsStore::new(AppSettings::load(&path), Some(path), None);
    assert_eq!(store.values, AppSettings::default());
    let db = HistoryDb::open(&database).unwrap();
    assert_eq!(db.sample_period().unwrap(), Some(SamplePeriod::Month));
    assert_eq!(db.minute_period().unwrap(), Some(MinutePeriod::FiveYears));
}

#[test]
fn absent_settings_file_changes_no_stored_period() {
    periods_stay_with(None);
}

#[test]
fn broken_settings_file_changes_no_stored_period() {
    periods_stay_with(Some("language = \"it\"\n[history\nexcluded = 3"));
}
