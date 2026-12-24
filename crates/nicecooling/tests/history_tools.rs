//! The menu "Chart" of the History screen, its dialogs and their work.

mod support;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use nicecooling::history::csv::Column;
use nicecooling::history::delete::{HistoryRange, RangeCount};
use nicecooling::history::export::{ExportError, Outcome};
use nicecooling::history::query::Resolution;
use nicecooling::history::request::{HistoryHandle, HistoryRequests};
use nicecooling::history::service::{HistoryService, StepInput};
use nicecooling::history::{HistoryDb, SampleRow};
use nicecooling::i18n::{EN, IT};
use nicecooling::screens::history::HistoryUi;
use nicecooling::screens::history_tools::{
    ChartCommand, DeleteDataDialog, DeleteUi, ExportDialog, ExportRunning, ExportUi, MenuEntry,
    ToolsUi, chart_menu, delete_data_dialog, export_dialog, export_notice, export_row,
    shown_columns,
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
    let menu = chart_menu(EN, &selecting(&["nct6798_temp1"]), true, false);
    let export = entry(menu, ChartCommand::Export);
    assert_eq!(export.label, "Export to CSV");
    assert_eq!(export.reason, None);
    let menu = chart_menu(EN, &selecting(&["nct6798_temp1"]), false, false);
    assert_eq!(
        entry(menu, ChartCommand::Export).reason.as_deref(),
        Some("The history database is not open.")
    );
}

#[test]
fn export_is_off_without_a_shown_series() {
    let mut ui = selecting(&[]);
    let reason =
        |ui: &HistoryUi| entry(chart_menu(EN, ui, true, false), ChartCommand::Export).reason;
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

/// The Unix time of a clock time on the day of `NOW`, in the time zone of the system.
fn today(clock: &str) -> i64 {
    use chrono::{Local, NaiveTime, TimeZone as _};
    let time = NaiveTime::parse_from_str(clock, "%H:%M:%S").unwrap();
    let now = Local.timestamp_opt(NOW, 0).unwrap();
    now.with_time(time).unwrap().timestamp()
}

const THREE_SERIES: RangeCount = RangeCount {
    samples: 1800,
    minutes: 30,
    series: 3,
};

/// The dialog of three shown Series from 14:00:00 to 14:09:59 of the present day.
fn delete_ui() -> DeleteUi {
    let shown = ["a", "b", "c"].map(str::to_owned).to_vec();
    let range = (today("14:00:00"), today("14:09:59"));
    DeleteUi::new(shown, range, today("23:59:59"))
}

fn delete_dialog(ui: &DeleteUi) -> DeleteDataDialog {
    delete_data_dialog(EN, ui, today("23:59:59"))
}

#[test]
fn chart_menu_has_the_delete_entry() {
    // The scope "All series" needs no selected sensor.
    let delete = entry(
        chart_menu(EN, &selecting(&[]), true, false),
        ChartCommand::Delete,
    );
    assert_eq!(delete.label, "Delete data");
    assert_eq!(delete.reason, None);
    let delete = entry(
        chart_menu(EN, &selecting(&[]), false, false),
        ChartCommand::Delete,
    );
    assert_eq!(
        delete.reason.as_deref(),
        Some("The history database is not open.")
    );
}

#[test]
fn delete_dialog_names_1_800_samples_30_minute_rows_3_series() {
    let mut ui = delete_ui();
    ui.counted(false, Ok(THREE_SERIES));
    let dialog = delete_dialog(&ui).dialog;
    assert_eq!(
        plain(&dialog.text),
        "Delete 1 800 samples and 30 minute rows of 3 series from 14:00:00 to 14:09:59? \
         You cannot undo this."
    );
    assert_eq!(dialog.confirm, "Delete");
    assert!(dialog.enabled);
    // A range of another day has its dates.
    let text = delete_data_dialog(EN, &ui, today("23:59:59") + DAY)
        .dialog
        .text;
    assert!(
        text.contains("from 2026-11-25 14:00:00 to 2026-11-25"),
        "{text}"
    );
}

#[test]
fn scope_change_counts_again() {
    let mut ui = delete_ui();
    assert_eq!(ui.scope(), Some(ui.shown.clone()));
    ui.counted(false, Ok(THREE_SERIES));
    ui.set_scope(true);
    assert_eq!(ui.scope(), None);
    let dialog = delete_dialog(&ui);
    assert!(dialog.dialog.counting && !dialog.dialog.enabled);
    // A count of the old scope that ends now changes nothing.
    ui.counted(false, Ok(THREE_SERIES));
    assert!(delete_dialog(&ui).dialog.counting);
    ui.counted(
        true,
        Ok(RangeCount {
            samples: 37_200,
            minutes: 620,
            series: 62,
        }),
    );
    let dialog = delete_dialog(&ui).dialog;
    assert!(plain(&dialog.text).starts_with("Delete 37 200 samples and 620 minute rows of 62"));
    assert!(dialog.enabled);
}

#[test]
fn delete_is_off_while_counting_and_at_zero() {
    let handle = HistoryHandle::channel().0;
    let mut tools = ToolsUi::default();
    let mut ui = delete_ui();
    let dialog = delete_dialog(&ui).dialog;
    assert_eq!(dialog.text, "Counting the rows.");
    assert!(dialog.counting && !dialog.enabled);
    tools.delete = Some(ui.clone());
    assert!(tools.confirm_delete(&handle).is_none());
    ui.counted(false, Ok(RangeCount::default()));
    assert!(!delete_dialog(&ui).dialog.enabled);
    tools.delete = Some(ui);
    assert!(tools.confirm_delete(&handle).is_none());
    assert!(!handle.busy());
}

#[test]
fn delete_dialog_reads_no_rows_in_this_range() {
    let mut ui = delete_ui();
    ui.counted(false, Ok(RangeCount::default()));
    assert_eq!(delete_dialog(&ui).dialog.text, "No rows in this range.");
}

#[test]
fn shown_series_scope_is_off_without_a_selection() {
    let ui = DeleteUi::new(Vec::new(), (NOW - 60, NOW), NOW);
    assert_eq!(ui.scope(), None);
    let dialog = delete_dialog(&ui);
    let scopes: Vec<(&str, bool, bool)> = dialog
        .scopes
        .iter()
        .map(|scope| (scope.text.as_str(), scope.selected, scope.enabled))
        .collect();
    assert_eq!(
        scopes,
        [("Shown series", false, false), ("All series", true, true)]
    );
    assert_eq!(dialog.scope_reason.as_deref(), Some("No series is shown."));
    assert_eq!(delete_dialog(&delete_ui()).scope_reason, None);
}

#[test]
fn delete_dialog_says_that_edge_minutes_go() {
    assert_eq!(
        delete_dialog(&delete_ui()).note,
        "A minute row that is partly in the range is deleted too."
    );
}

/// The History screen in a window, with a history service that the test steps.
struct Screen {
    dir: PathBuf,
    handle: HistoryHandle,
    service: HistoryService,
    window: gpui::WindowHandle<nicecooling::screen_view::ScreenView>,
    _runtime: tokio::runtime::Runtime,
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The last second of the stored rows of `Screen`.
fn end() -> i64 {
    (nicecooling::app::now_us() / 1_000_000) as i64 - 1000
}

impl Screen {
    /// The sensors "a" and "b" have one Sample per second in the 600 s that end 1000 s ago. The
    /// chart is zoomed to these 600 s.
    fn open(cx: &mut gpui::TestAppContext) -> (Self, i64) {
        use gpui::AppContext as _;
        use nicecooling::app::{self, Backend, StartMode};
        use nicecooling::screen_view::ScreenView;
        use tokio::sync::{broadcast, mpsc};

        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "nicecooling-history-tools-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.db");
        let end = end();
        let mut db = HistoryDb::open(&path).unwrap();
        let rows: Vec<_> = (end - 599..=end)
            .flat_map(|t| {
                ["a", "b"].map(|sensor| SampleRow {
                    sensor: sensor.into(),
                    unit: "degC".into(),
                    t,
                    value: Some(1.0),
                })
            })
            .collect();
        db.write_batch(&rows, &[]).unwrap();
        let (handle, requests): (HistoryHandle, HistoryRequests) = HistoryHandle::channel();
        let service = HistoryService::new(Ok(db), Default::default(), requests);

        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let (_events, events_rx) = broadcast::channel(64);
        let (commands, inbox) = mpsc::unbounded_channel();
        let backend = Backend {
            events: events_rx,
            commands: commands.clone(),
            inbox,
            client: None,
            graphs: None,
            history: Some(handle.clone()),
            runtime: runtime.handle().clone(),
            language: nicecooling::i18n::Language::English,
            settings: Default::default(),
            dashboards: Default::default(),
        };
        let model = cx.update(|cx| app::init(cx, StartMode::Normal, backend));
        cx.update(|cx| {
            model.update(cx, |app, cx| {
                app.history_path = Some(path);
                app.page = nicecooling::shell::Page::History;
                cx.notify();
            });
        });
        let window = cx.update(|cx| {
            cx.open_window(gpui::WindowOptions::default(), |_, cx| {
                cx.new(|cx| {
                    let mut view = ScreenView::new(model, commands, cx);
                    let history = view.history_ui();
                    history.selected = vec!["a".into(), "b".into()];
                    history.zoom_to(end - 599, end);
                    view
                })
            })
            .expect("a window")
        });
        let screen = Self {
            dir,
            handle,
            service,
            window,
            _runtime: runtime,
        };
        screen.draw(cx);
        (screen, end)
    }

    fn draw(&self, cx: &mut gpui::TestAppContext) {
        for _ in 0..2 {
            cx.run_until_parked();
            let mut visual = gpui::VisualTestContext::from_window(self.window.into(), cx);
            visual.update(|window, cx| window.draw(cx).clear(cx));
        }
    }

    fn update<R>(
        &self,
        cx: &mut gpui::TestAppContext,
        f: impl FnOnce(
            &mut nicecooling::screen_view::ScreenView,
            &mut gpui::Context<nicecooling::screen_view::ScreenView>,
        ) -> R,
    ) -> R {
        let result = self.window.update(cx, |view, _, cx| f(view, cx)).unwrap();
        self.draw(cx);
        result
    }

    /// The service thread answers, and the app looks for the reply.
    fn answer(&mut self, cx: &mut gpui::TestAppContext) {
        let now = (nicecooling::app::now_us() / 1_000_000) as i64;
        self.service.step(StepInput::NoEvent, now);
        cx.executor().advance_clock(Duration::from_millis(200));
        self.draw(cx);
    }

    fn samples(&self, sensor: &str) -> usize {
        let db = HistoryDb::open_reader(&self.dir.join("history.db"));
        let db = db.unwrap().unwrap();
        db.samples(sensor, 0, i64::MAX).unwrap().len()
    }
}

#[gpui::test]
fn shown_series_scope_leaves_a_hidden_series_out(cx: &mut gpui::TestAppContext) {
    let (screen, end) = Screen::open(cx);
    screen.update(cx, |view, cx| {
        view.history_ui().toggle_series("b");
        view.open_delete_data(cx);
    });
    let delete = screen.update(cx, |view, _| view.tools_ui().delete.clone().unwrap());
    assert_eq!(delete.scope(), Some(vec!["a".to_owned()]));
    assert_eq!(
        delete.range,
        HistoryRange {
            from: end - 599,
            to: end
        }
    );
    assert_eq!(
        delete.rows,
        nicecooling::screens::settings::RowCount::Rows(RangeCount {
            samples: 600,
            minutes: 0,
            series: 1
        })
    );
    cx.update(|cx| cx.quit());
}

#[gpui::test]
fn delete_cancel_sends_no_request(cx: &mut gpui::TestAppContext) {
    let (mut screen, _) = Screen::open(cx);
    screen.update(cx, |view, cx| view.open_delete_data(cx));
    screen.update(cx, |view, cx| {
        view.tools_ui().delete = None;
        view.confirm_delete_data(cx);
    });
    assert!(!screen.handle.busy());
    screen.answer(cx);
    assert_eq!((screen.samples("a"), screen.samples("b")), (600, 600));
    cx.update(|cx| cx.quit());
}

#[gpui::test]
fn delete_confirm_sends_the_range_and_the_scope(cx: &mut gpui::TestAppContext) {
    let (mut screen, end) = Screen::open(cx);
    screen.update(cx, |view, cx| {
        view.history_ui().toggle_series("b");
        view.history_ui().zoom_to(end - 99, end);
        view.open_delete_data(cx);
    });
    screen.update(cx, |view, cx| view.confirm_delete_data(cx));
    assert!(screen.handle.busy());
    screen.answer(cx);
    assert!(!screen.handle.busy());
    assert_eq!((screen.samples("a"), screen.samples("b")), (500, 600));
    cx.update(|cx| cx.quit());
}

#[gpui::test]
fn chart_reads_again_after_a_delete(cx: &mut gpui::TestAppContext) {
    let (mut screen, _) = Screen::open(cx);
    // The window is fixed: only the reply starts a new read.
    let points = |screen: &Screen, cx: &mut gpui::TestAppContext| -> usize {
        let model = screen.update(cx, |view, cx| view.history_model(cx));
        model.series.iter().map(|s| s.segments.len()).sum()
    };
    assert_eq!(points(&screen, cx), 2);
    screen.update(cx, |view, cx| view.open_delete_data(cx));
    screen.update(cx, |view, cx| view.confirm_delete_data(cx));
    assert_eq!(points(&screen, cx), 2);
    screen.answer(cx);
    assert_eq!(points(&screen, cx), 0);
    cx.update(|cx| cx.quit());
}

#[gpui::test]
fn export_writes_the_file_that_the_user_picks(cx: &mut gpui::TestAppContext) {
    let (screen, _) = Screen::open(cx);
    screen.update(cx, |view, cx| view.open_export(cx));
    screen.update(cx, |view, cx| view.start_export(cx));
    assert!(
        screen.handle.busy(),
        "the file dialog is a part of the operation"
    );
    assert!(cx.did_prompt_for_new_path());
    let file = screen.dir.join("out.csv");
    let picked = file.clone();
    cx.simulate_new_path_selection(move |_| Some(picked));
    screen.draw(cx);
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text.lines().count(), 601);
    assert!(text.starts_with("time,a (°C),b (°C)\n"), "{}", &text[..40]);
    assert!(!screen.handle.busy());
    let notices = screen.update(cx, |view, _| view.notices().to_vec());
    assert_eq!(notices[0].title, "Exported 600 rows");
    cx.update(|cx| cx.quit());
}

#[test]
fn chart_commands_are_off_while_an_operation_runs() {
    let (handle, _requests) = HistoryHandle::channel();
    let ui = selecting(&["nct6798_temp1"]);
    let reasons = |busy: bool| -> Vec<Option<String>> {
        let menu = chart_menu(EN, &ui, true, busy);
        [ChartCommand::Export, ChartCommand::Delete]
            .map(|command| entry(menu.clone(), command).reason)
            .to_vec()
    };
    let guard = handle.begin();
    let busy = Some("A history operation is running.".to_owned());
    assert_eq!(reasons(handle.busy()), [busy.clone(), busy]);
    // A dialog that is open already starts no second operation, and it stays open.
    let mut delete = delete_ui();
    delete.counted(false, Ok(THREE_SERIES));
    let mut tools = ToolsUi {
        delete: Some(delete),
        ..ToolsUi::default()
    };
    assert!(tools.confirm_delete(&handle).is_none());
    assert!(tools.delete.is_some());
    drop(guard);
    assert_eq!(reasons(handle.busy()), [None, None]);
}
