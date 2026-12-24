//! The Views file of the History screen.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use nicecooling::history::views::{
    AxisLimits, NameError, Problem, SaveError, SeriesColor, View, ViewSeries, ViewStore,
};
use nicecooling::screens::history::Range;

/// A new empty directory for one test.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "nicecooling-history-views-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("test directory");
        Self(path)
    }

    fn file(&self) -> PathBuf {
        self.0.join("history-views.toml")
    }

    fn store(&self) -> ViewStore {
        ViewStore::load(&self.file())
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.file()).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn series(sensor: &str, color: SeriesColor) -> ViewSeries {
    ViewSeries {
        sensor: sensor.into(),
        name: format!("Name of {sensor}"),
        color,
        width: 2,
        fill: false,
        hidden: false,
    }
}

fn view(name: &str) -> View {
    View {
        name: name.into(),
        range: Range::Day,
        series: vec![
            series("water", SeriesColor::Series(0)),
            ViewSeries {
                width: 4,
                fill: true,
                hidden: true,
                ..series("gpu", SeriesColor::Custom(0x21_90A4))
            },
        ],
        axes: vec![AxisLimits {
            unit: "degC".into(),
            min: 20.0,
            max: 45.0,
        }],
    }
}

fn names(store: &ViewStore) -> Vec<&str> {
    store
        .views()
        .iter()
        .map(|view| view.name.as_str())
        .collect()
}

#[test]
fn views_file_roundtrip() {
    let dir = Dir::new();
    let mut store = dir.store();
    assert!(store.views().is_empty() && store.problem().is_none());
    store.add(view("Loop temperatures")).unwrap();
    store
        .add(View {
            range: Range::Year,
            series: Vec::new(),
            axes: Vec::new(),
            ..view("Empty")
        })
        .unwrap();
    let loaded = dir.store();
    assert_eq!(loaded, store);
    assert_eq!(loaded.views()[0], view("Loop temperatures"));
    let text = dir.text();
    for line in [
        "schema_version = 1",
        "last_view = \"Empty\"",
        "[[views]]",
        "range = \"24h\"",
        "color = \"s1\"",
        "color = \"#2190A4\"",
        "unit = \"degC\"",
        "min = 20.0",
    ] {
        assert!(text.lines().any(|l| l == line), "{line} in {text}");
    }
    // A value that the chart cannot draw does not come out of a file.
    let odd = text
        .replace("width = 4", "width = 200")
        .replace("min = 20.0", "min = nan");
    std::fs::write(dir.file(), odd).unwrap();
    let odd = dir.store();
    assert_eq!(odd.views()[0].series[1].width, 4);
    assert!(odd.views()[0].axes.is_empty());
}

#[test]
fn view_holds_no_zoom_and_no_end() {
    let text = toml::to_string(&view("a")).unwrap();
    let table: toml::Table = text.parse().unwrap();
    let keys: Vec<&str> = table.keys().map(String::as_str).collect();
    assert_eq!(keys, ["axes", "name", "range", "series"]);
}

#[test]
fn name_is_trimmed() {
    let dir = Dir::new();
    let mut store = dir.store();
    store.add(view(" Loop temperatures ")).unwrap();
    assert_eq!(names(&store), ["Loop temperatures"]);
    assert_eq!(store.last().unwrap().name, "Loop temperatures");
    assert_eq!(store.check_name("   ", None), Err(NameError::Empty));
}

#[test]
fn name_in_use_without_case_is_refused() {
    let dir = Dir::new();
    let mut store = dir.store();
    store.add(view("Loop temperatures")).unwrap();
    assert_eq!(
        store.check_name("loop Temperatures", None),
        Err(NameError::InUse)
    );
    assert!(matches!(
        store.add(view("loop Temperatures")),
        Err(SaveError::Name(NameError::InUse))
    ));
    // A rename can change the case of its own name.
    let own = Some("Loop temperatures");
    assert!(store.check_name("loop Temperatures", own).is_ok());
}

#[test]
fn name_of_49_characters_is_refused() {
    let dir = Dir::new();
    let store = dir.store();
    // A character can have more than one byte.
    assert!(store.check_name(&"\u{e8}".repeat(48), None).is_ok());
    assert_eq!(
        store.check_name(&"\u{e8}".repeat(49), None),
        Err(NameError::TooLong)
    );
}

#[test]
fn thirty_third_view_is_refused() {
    let dir = Dir::new();
    let mut store = dir.store();
    for i in 0..32 {
        store.add(view(&format!("View {i}"))).unwrap();
    }
    assert!(matches!(
        store.add(view("One more")),
        Err(SaveError::TooManyViews)
    ));
    assert_eq!(dir.store().views().len(), 32);
}

#[test]
fn view_of_33_series_is_refused() {
    let dir = Dir::new();
    let mut store = dir.store();
    let of = |count: usize| View {
        series: (0..count)
            .map(|i| series(&format!("s{i}"), SeriesColor::Series(0)))
            .collect(),
        ..view("Many")
    };
    assert!(matches!(store.add(of(33)), Err(SaveError::TooManySeries)));
    store.add(of(32)).unwrap();
    assert!(matches!(
        store.replace(of(33)),
        Err(SaveError::TooManySeries)
    ));
    assert_eq!(dir.store().views()[0].series.len(), 32);
}

const DAMAGED: &str = "schema_version = 1\n[[views]\nname = 3";

#[test]
fn damaged_file_gives_no_views_and_stays_unchanged() {
    let dir = Dir::new();
    std::fs::write(dir.file(), DAMAGED).unwrap();
    let store = dir.store();
    assert!(store.views().is_empty() && store.last().is_none());
    assert!(matches!(store.problem(), Some(Problem::Damaged(_))));
    assert_eq!(store.path(), Some(dir.file().as_path()));
    assert_eq!(dir.text(), DAMAGED);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn save_after_a_damaged_file_keeps_a_bad_copy() {
    let dir = Dir::new();
    std::fs::write(dir.file(), DAMAGED).unwrap();
    let mut store = dir.store();
    store.add(view("New")).unwrap();
    assert_eq!(store.problem(), None);
    let copy = dir.0.join("history-views.toml.bad");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), DAMAGED);
    assert_eq!(names(&dir.store()), ["New"]);
    // The next save makes no copy.
    std::fs::remove_file(&copy).unwrap();
    store.add(view("Second")).unwrap();
    assert!(!copy.exists());
}

#[test]
fn newer_views_file_is_not_written() {
    let dir = Dir::new();
    let newer = "schema_version = 2\nviews = \"another form\"\n";
    std::fs::write(dir.file(), newer).unwrap();
    let mut store = dir.store();
    assert_eq!(store.problem(), Some(&Problem::Newer));
    assert!(store.views().is_empty());
    assert!(matches!(store.add(view("New")), Err(SaveError::Newer)));
    assert!(matches!(store.set_last("New"), Err(SaveError::Newer)));
    assert_eq!(dir.text(), newer);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn last_view_survives_a_restart() {
    let dir = Dir::new();
    let mut store = dir.store();
    store.add(view("First")).unwrap();
    store.add(view("Second")).unwrap();
    store.set_last("First").unwrap();
    assert_eq!(dir.store().last().unwrap().name, "First");
}

#[test]
fn rename_of_the_last_view_changes_last_view() {
    let dir = Dir::new();
    let mut store = dir.store();
    store.add(view("First")).unwrap();
    store.add(view("Second")).unwrap();
    store.rename("Second", " Newer ").unwrap();
    assert_eq!(dir.store().last().unwrap().name, "Newer");
    store.rename("First", "Older").unwrap();
    let loaded = dir.store();
    assert_eq!(names(&loaded), ["Older", "Newer"]);
    assert_eq!(loaded.last().unwrap().name, "Newer");
}

#[test]
fn deleted_last_view_gives_no_view() {
    let dir = Dir::new();
    let mut store = dir.store();
    store.add(view("First")).unwrap();
    store.add(view("Second")).unwrap();
    store.delete("Second").unwrap();
    let loaded = dir.store();
    assert_eq!(loaded.last(), None);
    assert_eq!(names(&loaded), ["First"]);
    // The user can remove a View from the file by hand.
    let text = dir.text() + "";
    let text = text.replacen(
        "schema_version = 1",
        "schema_version = 1\nlast_view = \"Gone\"",
        1,
    );
    std::fs::write(dir.file(), text).unwrap();
    assert_eq!(dir.store().last(), None);
}

fn custom(text: &str) -> SeriesColor {
    SeriesColor::parse_custom(text).expect(text)
}

#[test]
fn series_color_and_hex_color_parse() {
    let parse = |text: &str| SeriesColor::try_from(text.to_owned());
    assert_eq!(parse("s1"), Ok(SeriesColor::Series(0)));
    assert_eq!(parse("s6"), Ok(SeriesColor::Series(5)));
    assert_eq!(parse("#2190A4"), Ok(SeriesColor::Custom(0x21_90A4)));
    assert_eq!(parse("#2190a4"), parse("#2190A4"));
    assert_eq!(String::from(SeriesColor::Series(5)), "s6");
    assert_eq!(String::from(custom("#00000f")), "#00000F");
    for text in [
        "s0", "s7", "s", "", "2190A4", "#2190A", "#2190A40", "#+190A4", "#2190G4",
    ] {
        assert!(parse(text).is_err(), "{text:?}");
    }
}

#[test]
fn text_blue_is_not_a_color() {
    assert_eq!(SeriesColor::parse_custom("blue"), None);
    // The input takes a custom color only.
    assert_eq!(SeriesColor::parse_custom("s1"), None);
}

#[test]
fn color_c01c28_is_red_or_amber() {
    assert!(custom("#C01C28").is_red_or_amber());
    assert!(custom("#E5A50A").is_red_or_amber(), "amber");
    // Hue 345 is in, a little below it is out.
    assert!(custom("#FF003F").is_red_or_amber());
    assert!(!custom("#FF0040").is_red_or_amber());
}

#[test]
fn color_2190a4_is_not_red_or_amber() {
    assert!(!custom("#2190A4").is_red_or_amber());
    assert!(!custom("#808080").is_red_or_amber(), "grey has no hue");
    assert!(!SeriesColor::Series(1).is_red_or_amber());
}

#[test]
fn hue_55_with_saturation_40_is_red_or_amber() {
    // 168, 160, 72: the hue is 60 * 88 / 96 = 55 and the saturation is 96 / 240 = 40%.
    assert!(custom("#A8A048").is_red_or_amber());
    assert!(!custom("#A8A148").is_red_or_amber(), "hue above 55");
    assert!(!custom("#A8A049").is_red_or_amber(), "saturation below 40%");
}

#[test]
fn save_works_after_the_user_removed_the_damaged_file() {
    let dir = Dir::new();
    std::fs::write(dir.file(), DAMAGED).unwrap();
    let mut store = dir.store();
    std::fs::remove_file(dir.file()).unwrap();
    store.add(view("New")).unwrap();
    assert_eq!(store.problem(), None);
    assert_eq!(names(&dir.store()), ["New"]);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
}
