//! The menu "Chart" of the History screen, its dialogs and their work.

mod support;

use std::io;
use std::path::Path;

use nicecooling::history::csv::Column;
use nicecooling::history::export::{ExportError, Outcome};
use nicecooling::history::query::Resolution;
use nicecooling::i18n::{EN, IT};
use nicecooling::screens::history::HistoryUi;
use nicecooling::screens::history_tools::{
    ChartCommand, ExportDialog, ExportRunning, ExportUi, MenuEntry, chart_menu, export_dialog,
    export_notice, export_row, shown_columns,
};
use support::fixtures::full;

/// The time of the tests, in Unix seconds.
const NOW: i64 = 1_795_623_185;
const DAY: i64 = 86_400;

/// `text` with the no-break spaces of its numbers as plain spaces.
fn plain(text: &str) -> String {
    text.replace('\u{a0}', " ")
}

fn selecting(sensors: &[&str]) -> HistoryUi {
    HistoryUi {
        selected: sensors.iter().map(|id| (*id).to_owned()).collect(),
        ..HistoryUi::default()
    }
}

fn entry(menu: Vec<MenuEntry>, command: ChartCommand) -> MenuEntry {
    let found = menu.into_iter().find(|entry| entry.command == command);
    found.expect("the entry of the menu")
}

fn columns(count: usize) -> Vec<Column> {
    (0..count)
        .map(|i| Column {
            sensor: format!("s{i}"),
            name: format!("Sensor {i}"),
            unit: "°C".into(),
        })
        .collect()
}

/// The dialog of `series` Series over the last `seconds`.
fn export_ui(series: usize, seconds: i64, holds_samples: bool) -> ExportUi {
    let mut ui = ExportUi::new(columns(series), (NOW - seconds, NOW), NOW);
    ui.holds_samples = Some(Ok(holds_samples));
    ui
}

fn dialog(ui: &ExportUi) -> ExportDialog {
    export_dialog(EN, ui)
}

fn kinds(dialog: &ExportDialog) -> Vec<(&str, bool)> {
    let kinds = dialog.kinds.iter();
    kinds.map(|(_, text, on)| (text.as_str(), *on)).collect()
}

#[test]
fn chart_menu_has_the_export_entry() {
    let menu = chart_menu(EN, &selecting(&["nct6798_temp1"]), true);
    let export = entry(menu, ChartCommand::Export);
    assert_eq!(export.label, "Export to CSV");
    assert_eq!(export.reason, None);
    let menu = chart_menu(EN, &selecting(&["nct6798_temp1"]), false);
    assert_eq!(
        entry(menu, ChartCommand::Export).reason.as_deref(),
        Some("The history database is not open.")
    );
}

#[test]
fn export_is_off_without_a_shown_series() {
    let mut ui = selecting(&[]);
    let reason = |ui: &HistoryUi| entry(chart_menu(EN, ui, true), ChartCommand::Export).reason;
    assert_eq!(reason(&ui).as_deref(), Some("Select sensors to export."));
    ui.toggle_sensor("nct6798_temp1");
    ui.toggle_series("nct6798_temp1");
    assert_eq!(reason(&ui).as_deref(), Some("Select sensors to export."));
    ui.toggle_series("nct6798_temp1");
    assert_eq!(reason(&ui), None);
}

#[test]
fn export_uses_the_shown_series_in_the_order_of_the_legend() {
    let mut ui = selecting(&["nct6798_pwm6", "k10temp_tctl", "nct6798_temp1", "gone"]);
    ui.toggle_series("k10temp_tctl");
    let columns = shown_columns(&full(), &ui, &[]);
    let ids: Vec<&str> = columns.iter().map(|c| c.sensor.as_str()).collect();
    assert_eq!(ids, ["nct6798_pwm6", "nct6798_temp1", "gone"]);
    assert_eq!(columns[0].unit, "%");
    assert_eq!(
        (columns[1].name.as_str(), columns[1].unit.as_str()),
        ("Water temperature", "°C")
    );
}

#[test]
fn export_of_a_zoomed_window_has_its_start_and_its_end() {
    let mut history = selecting(&["nct6798_temp1"]);
    history.zoom_to(NOW - 3600, NOW - 3000);
    let mut ui = ExportUi::new(columns(1), history.window(NOW), NOW);
    ui.holds_samples = Some(Ok(true));
    let plan = ui.plan().unwrap();
    assert_eq!(plan.range, (NOW - 3600, NOW - 3000));
    assert_eq!(plan.rows, 601);
}

#[test]
fn export_dialog_reads_up_to_86_401_rows_about_5_4_mb() {
    let shown = dialog(&export_ui(4, DAY, true));
    assert_eq!(plain(&shown.estimate), "Up to 86 401 rows, about 5.4 MB");
    assert_eq!(shown.series, "4");
    assert!(shown.enabled && !shown.large);
    assert!(shown.range.contains(" to "), "{}", shown.range);
    assert_eq!(
        plain(&export_dialog(IT, &export_ui(4, DAY, true)).estimate),
        "Fino a 86 401 righe, circa 5,4 MB"
    );
    // Before the check of the store ends, the dialog knows no kind and no estimate.
    let waiting = dialog(&ExportUi::new(columns(4), (NOW - DAY, NOW), NOW));
    assert!(!waiting.enabled && waiting.kinds.is_empty());
}

#[test]
fn export_dialog_offers_minute_rows_when_samples_exist() {
    let mut ui = export_ui(1, 7 * DAY, true);
    assert_eq!(
        kinds(&dialog(&ui)),
        [("1 s samples", true), ("1 minute rows", false)]
    );
    ui.kind = Some(Resolution::Minutes);
    let shown = dialog(&ui);
    assert_eq!(
        kinds(&shown),
        [("1 s samples", false), ("1 minute rows", true)]
    );
    assert!(plain(&shown.estimate).starts_with("Up to 10 081 rows,"));
    // The Samples of the range are gone: no choice.
    let old = dialog(&export_ui(1, 7 * DAY, false));
    assert_eq!(kinds(&old), [("1 minute rows", true)]);
}

#[test]
fn min_max_switch_shows_for_minute_rows_only_and_is_off() {
    let mut ui = export_ui(1, DAY, true);
    assert_eq!(dialog(&ui).min_max, None);
    ui.kind = Some(Resolution::Minutes);
    assert_eq!(
        dialog(&ui).min_max,
        Some(("Minimum and maximum".to_owned(), false))
    );
    let before = ui.plan().unwrap().bytes;
    ui.min_max = true;
    assert_eq!(ui.plan().unwrap().bytes, before + 1441 * 18);
}

#[test]
fn export_stays_on_above_the_icon_limit() {
    let shown = dialog(&export_ui(60, 30 * DAY, true));
    assert_eq!(plain(&shown.estimate), "Up to 2 592 001 rows, about 1.5 GB");
    assert!(shown.large && shown.enabled);
}

#[test]
fn export_shows_progress_and_cancel() {
    let running = ExportRunning {
        percent: 40,
        ..ExportRunning::default()
    };
    let row = export_row(EN, &running);
    assert_eq!(row.text, "Exporting to CSV");
    assert_eq!((row.percent, row.percent_text.as_str()), (40, "40 %"));
    assert_eq!(row.cancel, "Cancel");
    let cancelled = export_notice(EN, Path::new("/x.csv"), &Ok(Outcome::Cancelled));
    assert_eq!(cancelled, None);
}

#[test]
fn export_done_message_names_the_rows_and_the_path() {
    let result = Ok(Outcome::Complete { rows: 86_400 });
    let notice = export_notice(EN, Path::new("/home/u/out.csv"), &result).unwrap();
    assert_eq!(plain(&notice.title), "Exported 86 400 rows");
    assert_eq!(notice.text, "/home/u/out.csv");
    assert!(!notice.failure);
}

#[test]
fn export_error_message_names_the_path_and_the_error() {
    let denied = io::Error::from(io::ErrorKind::PermissionDenied);
    let text = denied.to_string();
    let result = Err(ExportError::File(denied));
    let notice = export_notice(EN, Path::new("/root/out.csv"), &result).unwrap();
    assert_eq!(notice.title, "The file cannot be written");
    assert_eq!(notice.text, format!("/root/out.csv: {text}"));
    assert!(notice.failure, "it stays until the user closes it");
}
