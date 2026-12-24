//! The menu "Chart" of the History screen, its dialogs and their work.

mod support;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use nicecooling::history::csv::Column;
use nicecooling::history::delete::{HistoryRange, RangeCount};
use nicecooling::history::export::{ExportError, Outcome};
use nicecooling::history::notes::Note;
use nicecooling::history::query::{ChartPoint, Resolution, SeriesData};
use nicecooling::history::request::{HistoryHandle, HistoryRequest, HistoryRequests};
use nicecooling::history::service::{HistoryService, StepInput};
use nicecooling::history::views::{SaveError, SeriesColor, ViewStore};
use nicecooling::history::{HistoryDb, SampleRow};
use nicecooling::i18n::{EN, IT};
use nicecooling::screens::history::{ChartData, HistoryModel, HistoryUi, Range};
use nicecooling::screens::history_layout::{Ink, Shape, layout};
use nicecooling::screens::history_tools::{
    AxesUi, ChartCommand, DeleteDataDialog, DeleteUi, ExportDialog, ExportRunning, ExportUi, Limit,
    MenuEntry, NoteMenu, NoteUi, NotesWait, StyleUi, ToolsUi, ViewCommand, ViewDialog, ViewMenu,
    add_note_entry, axes_dialog, chart_menu, confirm_view_dialog, delete_data_dialog,
    export_dialog, export_notice, export_row, image_notice, note_dialog, note_tooltip,
    notes_dialog, save_view, shown_columns, style_popover, time_at, view_dialog, view_menu,
};
use nicecooling::screens::{Feedback, ScreenInput};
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
    let menu = chart_menu(EN, &selecting(&["nct6798_temp1"]), true, false, true);
    let export = entry(menu, ChartCommand::Export);
    assert_eq!(export.label, "Export to CSV");
    assert_eq!(export.reason, None);
    let menu = chart_menu(EN, &selecting(&["nct6798_temp1"]), false, false, true);
    assert_eq!(
        entry(menu, ChartCommand::Export).reason.as_deref(),
        Some("The history database is not open.")
    );
}

#[test]
fn export_is_off_without_a_shown_series() {
    let mut ui = selecting(&[]);
    let reason =
        |ui: &HistoryUi| entry(chart_menu(EN, ui, true, false, true), ChartCommand::Export).reason;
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
        chart_menu(EN, &selecting(&[]), true, false, true),
        ChartCommand::Delete,
    );
    assert_eq!(delete.label, "Delete data");
    assert_eq!(delete.reason, None);
    let delete = entry(
        chart_menu(EN, &selecting(&[]), false, false, true),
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
    ui.counted(0, Ok(THREE_SERIES));
    let dialog = delete_dialog(&ui).dialog;
    assert_eq!(
        plain(&dialog.text),
        "Delete about 1 800 samples and 30 minute rows of 3 series from 14:00:00 to 14:09:59? \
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
    ui.counted(0, Ok(THREE_SERIES));
    ui.set_scope(true);
    ui.count = 1;
    assert_eq!(ui.scope(), None);
    let dialog = delete_dialog(&ui);
    assert!(dialog.dialog.counting && !dialog.dialog.enabled);
    // A count of the old scope that ends now changes nothing.
    ui.counted(0, Ok(THREE_SERIES));
    assert!(delete_dialog(&ui).dialog.counting);
    ui.counted(
        1,
        Ok(RangeCount {
            samples: 37_200,
            minutes: 620,
            series: 62,
        }),
    );
    let dialog = delete_dialog(&ui).dialog;
    assert!(
        plain(&dialog.text).starts_with("Delete about 37 200 samples and 620 minute rows of 62")
    );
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
    ui.counted(0, Ok(RangeCount::default()));
    assert!(!delete_dialog(&ui).dialog.enabled);
    tools.delete = Some(ui);
    assert!(tools.confirm_delete(&handle).is_none());
    assert!(!handle.busy());
}

#[test]
fn delete_dialog_reads_no_rows_in_this_range() {
    let mut ui = delete_ui();
    ui.counted(0, Ok(RangeCount::default()));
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
        drop(db);
        let store = path.clone();
        let open = move || HistoryDb::open(&store);
        let service = HistoryService::new(open, Default::default(), requests);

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
    assert!(!screen.handle.busy(), "the file dialog blocks nothing");
    assert!(cx.did_prompt_for_new_path());
    let file = screen.dir.join("out.csv");
    let picked = file.clone();
    cx.simulate_new_path_selection(move |_| Some(picked));
    screen.draw(cx);
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text.lines().count(), 601);
    assert!(text.starts_with("time,a (°C),b (°C)\n"), "{}", &text[..40]);
    assert!(!screen.handle.busy());
    let notices = screen.update(cx, |view, cx| view.notices(cx));
    assert_eq!(notices[0].title, "Exported 600 rows");
    cx.update(|cx| cx.quit());
}

#[test]
fn chart_commands_are_off_while_an_operation_runs() {
    let (handle, _requests) = HistoryHandle::channel();
    let ui = selecting(&["nct6798_temp1"]);
    let reasons = |busy: bool| -> Vec<Option<String>> {
        let menu = chart_menu(EN, &ui, true, busy, true);
        [ChartCommand::Export, ChartCommand::Delete]
            .map(|command| entry(menu.clone(), command).reason)
            .to_vec()
    };
    let guard = handle.begin();
    let busy = Some("A history operation is running.".to_owned());
    assert_eq!(reasons(handle.busy()), [busy.clone(), busy]);
    // A dialog that is open already starts no second operation, and it stays open.
    let mut delete = delete_ui();
    delete.counted(0, Ok(THREE_SERIES));
    let mut tools = ToolsUi {
        delete: Some(delete),
        ..ToolsUi::default()
    };
    assert!(tools.confirm_delete(&handle).is_none());
    assert!(tools.delete.is_some());
    drop(guard);
    assert_eq!(reasons(handle.busy()), [None, None]);
}

/// A store of Views in memory.
fn store(names: &[&str]) -> ViewStore {
    let mut store = ViewStore::default();
    for name in names {
        let ui = selecting(&["nct6798_temp1"]);
        store.add(ui.as_view(name, &full())).unwrap();
    }
    store
}

/// The screen with the View "Loop temperatures" loaded.
fn with_view() -> (HistoryUi, ViewStore) {
    let store = store(&["Quiet", "Loop temperatures"]);
    let mut ui = HistoryUi::default();
    ui.load(store.get("Loop temperatures").unwrap());
    (ui, store)
}

fn menu_of(ui: &HistoryUi, store: &ViewStore) -> ViewMenu {
    view_menu(EN, ui, &full(), store)
}

fn view_reason(menu: &ViewMenu, command: ViewCommand) -> Option<&str> {
    let found = menu.commands.iter().find(|entry| entry.0 == command);
    found.expect("the command").2.as_deref()
}

/// Confirm the open dialog of the View menu.
fn confirm(dialog: ViewDialog, ui: &mut HistoryUi, store: &mut ViewStore) -> Result<(), SaveError> {
    let mut tools = ToolsUi {
        view_dialog: Some(dialog),
        ..ToolsUi::default()
    };
    let result = confirm_view_dialog(&mut tools, ui, store, &full());
    assert_eq!(tools.view_dialog.is_none(), result.is_ok());
    result
}

#[test]
fn view_button_shows_the_name_and_changed() {
    let none = menu_of(&HistoryUi::default(), &ViewStore::default());
    assert_eq!((none.button.as_str(), none.changed), ("View", None));
    assert_eq!(none.commands[0].2.as_deref(), Some("No View is loaded."));
    let (mut ui, mut store) = with_view();
    let menu = menu_of(&ui, &store);
    assert_eq!(menu.button, "Loop temperatures");
    assert_eq!(menu.changed, None);
    assert_eq!(
        menu.views,
        [
            ("Quiet".to_owned(), false),
            ("Loop temperatures".to_owned(), true)
        ]
    );
    assert_eq!(
        view_reason(&menu, ViewCommand::Save),
        Some("The View has no change.")
    );
    ui.toggle_sensor("loop_1_flow");
    let menu = menu_of(&ui, &store);
    assert_eq!(menu.button, "Loop temperatures");
    assert_eq!(menu.changed.as_deref(), Some("(changed)"));
    assert_eq!(view_reason(&menu, ViewCommand::Save), None);
    save_view(&mut ui, &mut store, &full()).unwrap();
    assert_eq!(menu_of(&ui, &store).changed, None);
    assert_eq!(store.get("Loop temperatures").unwrap().series.len(), 2);
}

#[test]
fn save_as_is_off_for_a_name_in_use() {
    let (mut ui, mut store) = with_view();
    let open = ViewDialog::SaveAs("loop Temperatures".into());
    let dialog = view_dialog(EN, &open, &ui, &store);
    assert_eq!(dialog.title, "Save view as");
    assert!(!dialog.enabled);
    assert_eq!(
        dialog.reason.as_deref(),
        Some("A View with this name exists.")
    );
    assert!(confirm(open, &mut ui, &mut store).is_err());
    let empty = view_dialog(EN, &ViewDialog::SaveAs(" ".into()), &ui, &store);
    assert_eq!((empty.enabled, empty.reason), (false, None));
    ui.toggle_sensor("loop_1_flow");
    confirm(ViewDialog::SaveAs(" New ".into()), &mut ui, &mut store).unwrap();
    assert_eq!(ui.view.as_ref().unwrap().name, "New");
    assert_eq!(store.last().unwrap().name, "New");
    assert!(!ui.changed(&full()));
}

#[test]
fn save_as_is_off_at_32_views() {
    let names: Vec<String> = (0..32).map(|i| format!("View {i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let menu = menu_of(&selecting(&["nct6798_temp1"]), &store(&names));
    assert_eq!(
        view_reason(&menu, ViewCommand::SaveAs),
        Some("32 Views exist. Delete a View to save a new one.")
    );
}

#[test]
fn save_as_is_off_at_33_series() {
    let sensors: Vec<String> = (0..33).map(|i| format!("s{i}")).collect();
    let mut sensors: Vec<&str> = sensors.iter().map(String::as_str).collect();
    let menu = menu_of(&selecting(&sensors), &ViewStore::default());
    assert_eq!(
        view_reason(&menu, ViewCommand::SaveAs),
        Some("A View holds 32 series at most.")
    );
    sensors.pop();
    let menu = menu_of(&selecting(&sensors), &ViewStore::default());
    assert_eq!(view_reason(&menu, ViewCommand::SaveAs), None);
}

#[test]
fn rename_follows_the_name_rules() {
    let (mut ui, mut store) = with_view();
    let enabled = |name: &str| {
        let open = ViewDialog::Rename(name.into());
        view_dialog(EN, &open, &ui, &store).enabled
    };
    assert!(!enabled("quiet") && !enabled("") && !enabled(&"x".repeat(49)));
    assert!(enabled("Loop temperatures") && enabled("LOOP temperatures"));
    confirm(ViewDialog::Rename(" Water ".into()), &mut ui, &mut store).unwrap();
    assert_eq!(menu_of(&ui, &store).button, "Water");
    assert_eq!(menu_of(&ui, &store).changed, None);
    assert_eq!(store.last().unwrap().name, "Water");
}

#[test]
fn delete_view_asks_with_the_name_and_keeps_the_chart() {
    let (mut ui, mut store) = with_view();
    let dialog = view_dialog(EN, &ViewDialog::Delete, &ui, &store);
    assert_eq!(dialog.title, "Delete the View Loop temperatures?");
    assert_eq!(
        dialog.note.as_deref(),
        Some("The chart and the history do not change.")
    );
    assert_eq!(dialog.confirm, "Delete view");
    assert_eq!(dialog.name, None);
    confirm(ViewDialog::Delete, &mut ui, &mut store).unwrap();
    assert_eq!(ui.selected, ["nct6798_temp1"]);
    let menu = menu_of(&ui, &store);
    assert_eq!(menu.button, "View");
    assert_eq!(menu.views, [("Quiet".to_owned(), false)]);
}

/// The store of a file with this text, and the path of the file.
fn views_file(name: &str, text: &str) -> (ViewStore, PathBuf) {
    let path = std::env::temp_dir().join(format!(
        "nicecooling-history-tools-{name}-{}.toml",
        std::process::id()
    ));
    std::fs::write(&path, text).unwrap();
    let store = ViewStore::load(&path);
    std::fs::remove_file(&path).unwrap();
    (store, path)
}

#[test]
fn views_file_error_shows_the_path() {
    let (store, path) = views_file("damaged", "views = 3");
    let menu = menu_of(&selecting(&["nct6798_temp1"]), &store);
    assert_eq!(
        menu.error,
        Some((
            "The saved Views cannot be read.".to_owned(),
            path.display().to_string()
        ))
    );
    assert!(menu.views.is_empty());
    assert_eq!(view_reason(&menu, ViewCommand::SaveAs), None);
}

#[test]
fn newer_views_file_turns_save_off() {
    let (store, _) = views_file("newer", "schema_version = 2");
    let menu = menu_of(&selecting(&["nct6798_temp1"]), &store);
    let text = Some("The Views file is from a newer version of nicecooling.");
    assert_eq!(view_reason(&menu, ViewCommand::Save), text);
    assert_eq!(view_reason(&menu, ViewCommand::SaveAs), text);
    assert_eq!(menu.error, None);
}

#[test]
fn view_commands_stay_on_while_an_operation_runs() {
    let (handle, _requests) = HistoryHandle::channel();
    let _guard = handle.begin();
    let (mut ui, mut store) = with_view();
    ui.toggle_sensor("loop_1_flow");
    let chart = chart_menu(EN, &ui, true, handle.busy(), true);
    assert!(chart.iter().any(|entry| entry.reason.is_some()));
    let menu = menu_of(&ui, &store);
    assert!(menu.commands.iter().all(|entry| entry.2.is_none()));
    save_view(&mut ui, &mut store, &full()).unwrap();
    assert!(handle.busy());
}

#[test]
fn chart_menu_has_the_axis_limits_entry() {
    for (open, busy) in [(true, false), (false, false), (true, true)] {
        let menu = chart_menu(EN, &selecting(&[]), open, busy, true);
        let axes = entry(menu, ChartCommand::AxisLimits);
        assert_eq!(axes.label, "Axis limits");
        assert_eq!(axes.reason, None);
    }
}

/// The style popover of the second of two sensors.
fn styled() -> (HistoryUi, StyleUi) {
    let ui = selecting(&["k10temp_tctl", "nct6798_temp1"]);
    let style = StyleUi::new(&ui, "nct6798_temp1");
    (ui, style)
}

#[test]
fn style_popover_sets_4_px_and_the_fill() {
    let (mut ui, mut style) = styled();
    let model = style_popover(EN, &style, &ui);
    assert_eq!(
        model.widths,
        [(1, false), (2, true), (3, false), (4, false)]
    );
    assert!(!model.fill);
    let selected: Vec<bool> = model.swatches.iter().map(|swatch| swatch.1).collect();
    assert_eq!(selected, [false, true, false, false, false, false]);
    ui.setup_mut("nct6798_temp1").width = 4;
    ui.setup_mut("nct6798_temp1").fill = true;
    style.set_series_color(&mut ui, SeriesColor::Series(5));
    let model = style_popover(EN, &style, &ui);
    assert_eq!(model.widths[3], (4, true));
    assert!(model.fill && model.swatches[5].1);
    assert_eq!(ui.setup("k10temp_tctl"), Default::default());
}

#[test]
fn bad_color_text_keeps_the_color_and_shows_the_text() {
    let (mut ui, mut style) = styled();
    style.set_custom_color(&mut ui, "#2190a4");
    let model = style_popover(EN, &style, &ui);
    assert_eq!((model.reason, model.caption), (None, None));
    style.set_custom_color(&mut ui, "blue");
    assert_eq!(ui.color_of("nct6798_temp1"), SeriesColor::Custom(0x21_90A4));
    let model = style_popover(EN, &style, &ui);
    assert_eq!(model.reason.as_deref(), Some("Enter a color as #RRGGBB."));
    assert_eq!(model.custom, "blue");
    // The popover shows the present color when it opens again.
    assert_eq!(StyleUi::new(&ui, "nct6798_temp1").text, "#2190A4");
}

#[test]
fn red_color_shows_the_caption_and_applies() {
    let (mut ui, mut style) = styled();
    style.set_custom_color(&mut ui, " #C01C28 ");
    assert_eq!(ui.color_of("nct6798_temp1"), SeriesColor::Custom(0xC0_1C28));
    let model = style_popover(EN, &style, &ui);
    assert_eq!(
        model.caption.as_deref(),
        Some("Red and amber mark Alarms and Warnings.")
    );
    assert_eq!(model.reason, None);
}

/// The dialog of a chart with degC from 28 to 36 and % from 0 to 100.
fn axes() -> (HistoryUi, AxesUi) {
    let axes = AxesUi {
        units: vec![("degC".into(), (28.0, 36.0)), ("%".into(), (0.0, 100.0))],
        ..AxesUi::default()
    };
    (HistoryUi::default(), axes)
}

/// The dialog with the limits 20 to 45 for degC.
fn fixed_axes() -> (HistoryUi, AxesUi) {
    let (mut ui, mut axes) = axes();
    axes.set_automatic(&mut ui, "degC", false);
    axes.set_limit(&mut ui, "degC", Limit::Maximum, "45");
    axes.set_limit(&mut ui, "degC", Limit::Minimum, "20");
    assert_eq!(ui.limits["degC"], (20.0, 45.0));
    (ui, axes)
}

#[test]
fn axis_dialog_lists_each_unit_of_the_chart() {
    let (mut ui, mut axes) = axes();
    let dialog = axes_dialog(EN, &axes, &ui);
    let units: Vec<&str> = dialog.rows.iter().map(|r| r.unit_text.as_str()).collect();
    assert_eq!(units, ["°C", "%"]);
    assert!(dialog.rows.iter().all(|row| row.automatic));
    // "Automatic" off takes the limits that the axis shows.
    axes.set_automatic(&mut ui, "degC", false);
    assert_eq!(ui.limits["degC"], (28.0, 36.0));
    let dialog = axes_dialog(EN, &axes, &ui);
    assert!(!dialog.rows[0].automatic && dialog.rows[1].automatic);
    assert_eq!(
        (dialog.rows[0].min.as_str(), dialog.rows[0].max.as_str()),
        ("28", "36")
    );
    axes.set_limit(&mut ui, "degC", Limit::Minimum, "20,25");
    assert_eq!(ui.limits["degC"].0, 20.25);
    assert_eq!(axes_dialog(IT, &axes, &ui).rows[0].min, "20,25");
}

#[test]
fn minimum_50_above_maximum_45_keeps_the_limits() {
    let (mut ui, mut axes) = fixed_axes();
    for text in ["50", "45"] {
        axes.set_limit(&mut ui, "degC", Limit::Minimum, text);
        assert_eq!(ui.limits["degC"], (20.0, 45.0));
        let row = &axes_dialog(EN, &axes, &ui).rows[0];
        assert_eq!(row.min, text);
        assert_eq!(
            row.reason.as_deref(),
            Some("The minimum must be below the maximum.")
        );
    }
    axes.set_limit(&mut ui, "degC", Limit::Minimum, "30");
    assert_eq!(axes_dialog(EN, &axes, &ui).rows[0].reason, None);
}

#[test]
fn limit_2_000_000_is_refused_with_the_text() {
    let (mut ui, mut axes) = fixed_axes();
    for text in ["2000000", "warm", "", "NaN", "inf"] {
        axes.set_limit(&mut ui, "degC", Limit::Maximum, text);
        assert_eq!(ui.limits["degC"], (20.0, 45.0), "{text}");
        assert_eq!(
            axes_dialog(EN, &axes, &ui).rows[0].reason.as_deref(),
            Some("Enter a number from -1 000 000 to 1 000 000.")
        );
    }
    axes.set_limit(&mut ui, "degC", Limit::Maximum, "1000000");
    assert_eq!(ui.limits["degC"], (20.0, 1_000_000.0));
}

#[test]
fn automatic_switch_restores_the_axis() {
    let (mut ui, mut axes) = fixed_axes();
    axes.set_automatic(&mut ui, "degC", true);
    assert!(ui.limits.is_empty());
    assert!(axes_dialog(EN, &axes, &ui).rows[0].automatic);
}

#[gpui::test]
fn click_on_the_row_still_hides_the_series(cx: &mut gpui::TestAppContext) {
    let (screen, _) = Screen::open(cx);
    let click = |cx: &mut gpui::TestAppContext, x: f32| {
        let mut visual = gpui::VisualTestContext::from_window(screen.window.into(), cx);
        let mark = visual.debug_bounds("color-mark-a").expect("the color mark");
        let position = mark.center() + gpui::point(gpui::px(x), gpui::px(0.));
        visual.simulate_click(position, gpui::Modifiers::default());
        screen.draw(cx);
    };
    click(cx, 0.);
    let (open, hidden) = screen.update(cx, |view, _| {
        let hidden = view.history_ui().hidden.clone();
        (view.tools_ui().style.clone(), hidden)
    });
    assert_eq!(open.map(|style| style.sensor), Some("a".to_owned()));
    assert!(hidden.is_empty(), "the mark does not hide the Series");
    // A click on the mark closes the popover again.
    click(cx, 0.);
    assert!(screen.update(cx, |view, _| view.tools_ui().style.is_none()));
    click(cx, 200.);
    let hidden = screen.update(cx, |view, _| view.history_ui().hidden.clone());
    assert_eq!(hidden, ["a".to_owned()].into());
    cx.update(|cx| cx.quit());
}

fn note(id: i64, t: i64) -> Note {
    Note {
        id,
        t,
        text: format!("Note {id}"),
    }
}

#[test]
fn chart_menu_has_the_notes_entry() {
    // The list opens while an operation runs.
    let menu = chart_menu(EN, &selecting(&[]), true, true, true);
    assert_eq!(menu[0].command, ChartCommand::Notes);
    assert_eq!(menu[0].label, "Notes");
    assert_eq!(menu[0].reason, None);
}

#[test]
fn secondary_click_offers_add_note_here_at_14_03_20() {
    let window = (today("14:00:00"), today("15:00:00"));
    let menu = NoteMenu::new(window, 0, 200.0 / 3600.0, 10.0);
    assert_eq!(menu.t, today("14:03:20"));
    let (label, reason) = add_note_entry(EN, 0, true, false);
    assert_eq!((label.as_str(), reason), ("Add note here", None));
    let dialog = note_dialog(EN, &NoteUi::new(menu.t), false);
    assert_eq!(dialog.title, "Add note");
    assert_eq!(dialog.time, "2026-11-25 14:03:20");
    assert_eq!(dialog.delete, None);
}

#[gpui::test]
fn key_n_adds_at_the_cursor(cx: &mut gpui::TestAppContext) {
    let (screen, end) = Screen::open(cx);
    let press_n = |cx: &mut gpui::TestAppContext| {
        let mut visual = gpui::VisualTestContext::from_window(screen.window.into(), cx);
        visual.simulate_keystrokes("n");
        screen.draw(cx);
        screen.update(cx, |view, _| view.tools_ui().note.clone())
    };
    // The chart took the focus when it first drew.
    assert_eq!(press_n(cx), None, "no cursor");
    screen.update(cx, |view, _| view.history_ui().cursor = Some(end - 100));
    assert_eq!(press_n(cx), Some(NoteUi::new(end - 100)));
    cx.update(|cx| cx.quit());
}

#[test]
fn add_note_is_off_at_500_notes() {
    assert_eq!(add_note_entry(EN, 499, true, false).1, None);
    assert_eq!(
        add_note_entry(EN, 500, true, false).1.as_deref(),
        Some("500 Notes exist. Delete a Note to add a new one.")
    );
}

#[test]
fn note_commands_are_off_while_an_operation_runs() {
    let (handle, _requests) = HistoryHandle::channel();
    let _guard = handle.begin();
    let busy = Some("A history operation is running.");
    let entry = add_note_entry(EN, 0, true, handle.busy());
    assert_eq!(entry.1.as_deref(), busy);
    let dialog = note_dialog(EN, &NoteUi::edit(&note(1, NOW)), handle.busy());
    assert!(!dialog.save_enabled && !dialog.delete_enabled);
    assert_eq!(dialog.reason.as_deref(), busy);
    let list = notes_dialog(EN, &[note(1, NOW)], handle.busy(), NotesWait::Nothing);
    assert!(!list.delete_enabled);
    assert_eq!(list.reason.as_deref(), busy);
}

/// The model of a chart of three units over the hour that ends at `NOW`, so of two charts.
fn charts(ui: &HistoryUi) -> HistoryModel {
    let state = full();
    let feedback = Feedback::default();
    let data = ui.selected.iter().map(|id| SeriesData {
        sensor: id.clone(),
        unit: String::new(),
        resolution: Resolution::Samples,
        segments: vec![
            [NOW - 100, NOW]
                .map(|t| ChartPoint {
                    t,
                    mean: 1.0,
                    min: 1.0,
                    max: 1.0,
                })
                .to_vec(),
        ],
    });
    let input = ScreenInput {
        state: &state,
        now_us: NOW as u64 * 1_000_000,
        locale: EN,
        down_since_us: None,
        feedback: &feedback,
    };
    HistoryModel::build(&input, ui, &ChartData::Loaded(data.collect()), NOW, 800)
}

/// The number of Note lines in each chart.
fn note_lines(model: &HistoryModel) -> Vec<usize> {
    let count = |chart| {
        let shapes = layout(model, chart, (800.0, 100.0)).shapes;
        let notes = shapes
            .iter()
            .filter(|shape| matches!(shape, Shape::Line { ink: Ink::Note, .. }));
        notes.count()
    };
    model.charts.iter().map(count).collect()
}

#[test]
fn note_shows_in_every_chart_of_the_window() {
    let mut ui = selecting(&["nct6798_temp1", "nct6798_pwm6", "loop_1_flow"]);
    ui.notes = vec![note(1, NOW - 1800)];
    assert_eq!(note_lines(&charts(&ui)), [1, 1]);
}

#[test]
fn note_outside_the_window_is_not_drawn() {
    let mut ui = selecting(&["nct6798_temp1"]);
    ui.notes = vec![note(1, NOW - 3601), note(2, NOW + 1)];
    assert_eq!(note_lines(&charts(&ui)), [0]);
}

#[test]
fn note_stays_after_a_view_load() {
    let (mut ui, _) = with_view();
    let view = ui.view.clone().unwrap();
    ui.notes = vec![note(1, NOW - 1800)];
    ui.toggle_sensor("loop_1_flow");
    ui.load(&view);
    assert_eq!(note_lines(&charts(&ui)), [1]);
}

#[test]
fn note_tooltip_has_the_text_and_the_time() {
    let note = Note {
        text: "Fan curve changed".into(),
        ..note(1, today("14:03:20"))
    };
    assert_eq!(
        note_tooltip(&note),
        "Fan curve changed\n2026-11-25 14:03:20"
    );
}

#[gpui::test]
fn click_on_a_note_icon_opens_its_dialog(cx: &mut gpui::TestAppContext) {
    let (mut screen, end) = Screen::open(cx);
    screen.update(cx, |view, cx| {
        view.open_note(NoteUi::new(end - 300), cx);
        view.tools_ui().note.as_mut().unwrap().text = "Pump".into();
        view.save_note(cx);
    });
    screen.answer(cx);
    let notes = screen.update(cx, |view, _| view.history_ui().notes.clone());
    assert_eq!((notes.len(), notes[0].t), (1, end - 300));
    let mut visual = gpui::VisualTestContext::from_window(screen.window.into(), cx);
    let icon = visual.debug_bounds("note-0-1").expect("the icon");
    visual.simulate_click(icon.center(), gpui::Modifiers::default());
    screen.draw(cx);
    let open = screen.update(cx, |view, _| view.tools_ui().note.clone());
    assert_eq!(open, Some(NoteUi::edit(&notes[0])));
    // "Delete note" removes it at once.
    screen.update(cx, |view, cx| view.delete_note(notes[0].id, cx));
    screen.answer(cx);
    assert!(screen.update(cx, |view, _| view.history_ui().notes.is_empty()));
    cx.update(|cx| cx.quit());
}

#[test]
fn note_dialog_save_is_off_for_an_empty_text() {
    let mut ui = NoteUi::new(NOW);
    for (text, enabled) in [("", false), ("   ", false), ("a", true)] {
        ui.text = text.into();
        assert_eq!(
            note_dialog(EN, &ui, false).save_enabled,
            enabled,
            "{text:?}"
        );
        assert_eq!(ui.save().is_some(), enabled);
    }
}

#[test]
fn note_dialog_saves_and_deletes() {
    let mut new = NoteUi::new(NOW);
    new.text = " Fan curve changed ".into();
    assert_eq!(
        new.save(),
        Some(HistoryRequest::AddNote {
            t: NOW,
            text: "Fan curve changed".into()
        })
    );
    let mut edit = NoteUi::edit(&note(7, NOW));
    edit.text = "Fan curve changed, 40% floor".into();
    assert_eq!(
        edit.save(),
        Some(HistoryRequest::EditNote {
            id: 7,
            text: "Fan curve changed, 40% floor".into()
        })
    );
    let dialog = note_dialog(EN, &edit, false);
    assert_eq!(dialog.title, "Edit note");
    assert_eq!(dialog.delete.as_deref(), Some("Delete note"));
    assert!(dialog.delete_enabled && dialog.save_enabled);
}

#[test]
fn notes_list_show_moves_the_window() {
    let dialog = notes_dialog(
        EN,
        &[note(2, NOW), note(1, NOW - 60)],
        false,
        NotesWait::Nothing,
    );
    let ids: Vec<i64> = dialog.rows.iter().map(|row| row.0.id).collect();
    assert_eq!(ids, [2, 1]);
    assert_eq!((dialog.show.as_str(), dialog.empty), ("Show", None));
    let mut ui = selecting(&["nct6798_temp1"]);
    ui.set_range(Range::Day);
    ui.zoom_to(NOW - 700, NOW - 100);
    let old = NOW - 15 * DAY;
    ui.show_note(old, NOW);
    assert_eq!(ui.window(NOW), (old - DAY / 2, old + DAY / 2));
    assert_eq!(ui.zoom, None);
    ui.show_note(NOW - 1800, NOW);
    assert!(ui.follows_now());
}

#[test]
fn notes_list_empty_text() {
    let dialog = notes_dialog(EN, &[], false, NotesWait::Nothing);
    assert_eq!(
        dialog.empty.as_deref(),
        Some("No Notes. Make a secondary click in the chart to add one.")
    );
    assert_eq!(dialog.close, "Close");
}

#[test]
fn chart_menu_has_five_entries() {
    let menu = chart_menu(EN, &selecting(&["nct6798_temp1"]), true, false, true);
    let labels: Vec<&str> = menu.iter().map(|entry| entry.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Notes",
            "Axis limits",
            "Export to CSV",
            "Save as image",
            "Delete data"
        ]
    );
    assert!(menu.iter().all(|entry| entry.reason.is_none()));
}

#[test]
fn save_as_image_is_off_without_a_chart() {
    let reason = |busy: bool, chart: bool| {
        let menu = chart_menu(EN, &selecting(&["nct6798_temp1"]), true, busy, chart);
        entry(menu, ChartCommand::SaveImage).reason
    };
    assert_eq!(reason(false, false).as_deref(), Some("No chart to save."));
    assert_eq!(reason(true, true), None, "it works during an operation");
}

#[test]
fn image_saved_message_has_the_path() {
    let notice = image_notice(EN, Path::new("/home/u/out.png"), &Ok(()));
    assert_eq!(notice.title, "Image saved");
    assert_eq!(notice.text, "/home/u/out.png");
    assert!(!notice.failure);
}

#[test]
fn image_error_message_has_the_path_and_the_error() {
    let denied = io::Error::from(io::ErrorKind::PermissionDenied);
    let text = denied.to_string();
    let notice = image_notice(EN, Path::new("/root/out.png"), &Err(denied));
    assert_eq!(notice.title, "The file cannot be written");
    assert_eq!(notice.text, format!("/root/out.png: {text}"));
    assert!(notice.failure);
}

#[gpui::test]
fn save_as_image_writes_the_file_that_the_user_picks(cx: &mut gpui::TestAppContext) {
    let (screen, _) = Screen::open(cx);
    screen.update(cx, |view, cx| view.save_image(cx));
    let file = screen.dir.join("out.png");
    let picked = file.clone();
    cx.simulate_new_path_selection(move |_| Some(picked));
    screen.draw(cx);
    assert!(std::fs::read(&file).unwrap().starts_with(b"\x89PNG"));
    let notices = screen.update(cx, |view, cx| view.notices(cx));
    assert_eq!(notices[0].title, "Image saved");
    cx.update(|cx| cx.quit());
}

#[gpui::test]
fn export_does_not_start_when_a_delete_began_during_the_file_dialog(cx: &mut gpui::TestAppContext) {
    let (screen, _) = Screen::open(cx);
    screen.update(cx, |view, cx| view.open_export(cx));
    screen.update(cx, |view, cx| view.start_export(cx));
    let guard = screen.handle.begin();
    assert!(guard.is_some());
    let file = screen.dir.join("out.csv");
    let picked = file.clone();
    cx.simulate_new_path_selection(move |_| Some(picked));
    screen.draw(cx);
    assert!(!file.exists());
    let notices = screen.update(cx, |view, cx| view.notices(cx));
    assert_eq!(notices[0].title, "The export did not start");
    assert_eq!(notices[0].text, "A history operation is running.");
    drop(guard);
    cx.update(|cx| cx.quit());
}

#[gpui::test]
fn export_of_a_store_that_does_not_open_says_so(cx: &mut gpui::TestAppContext) {
    let (screen, _) = Screen::open(cx);
    screen.update(cx, |view, cx| view.open_export(cx));
    screen.update(cx, |view, cx| view.start_export(cx));
    // Another version of the app changes the database while the file dialog is open.
    HistoryDb::open(&screen.dir.join("history.db"))
        .unwrap()
        .connection()
        .execute_batch("UPDATE meta SET value = '3' WHERE key = 'schema_version'")
        .unwrap();
    let file = screen.dir.join("out.csv");
    cx.simulate_new_path_selection(move |_| Some(file));
    screen.draw(cx);
    let notices = screen.update(cx, |view, cx| view.notices(cx));
    assert_eq!(notices[0].title, "The history database is not open.");
    assert!(notices[0].text.contains("version 3"), "{}", notices[0].text);
    assert!(!screen.handle.busy());
    cx.update(|cx| cx.quit());
}

#[gpui::test]
fn count_that_arrives_late_changes_no_newer_dialog(cx: &mut gpui::TestAppContext) {
    let (mut screen, _) = Screen::open(cx);
    // Open the dialog for two Series, close it, hide one and open it again: the same range.
    screen
        .window
        .update(cx, |view, _, cx| {
            view.open_delete_data(cx);
            let first = view.tools_ui().delete.clone().unwrap();
            view.tools_ui().delete = None;
            view.history_ui().toggle_series("b");
            view.open_delete_data(cx);
            let open = view.tools_ui().delete.as_mut().unwrap();
            assert_eq!(open.range, first.range);
            assert_ne!(open.count, first.count);
            // The count of the first dialog ends now, before the one of the second.
            open.counted(first.count, Ok(THREE_SERIES));
            assert!(matches!(
                open.rows,
                nicecooling::screens::settings::RowCount::Counting
            ));
            view.confirm_delete_data(cx);
            assert!(view.tools_ui().delete.is_some(), "\"Delete\" is off");
        })
        .unwrap();
    assert!(!screen.handle.busy());
    screen.draw(cx);
    // And after it: the text keeps the numbers of the shown Series.
    screen.update(cx, |view, _| {
        let open = view.tools_ui().delete.as_mut().unwrap();
        open.counted(open.count - 1, Ok(THREE_SERIES));
        let text = delete_data_dialog(EN, open, NOW).dialog.text;
        assert!(plain(&text).contains("600 samples"), "{text}");
    });
    screen.update(cx, |view, cx| view.confirm_delete_data(cx));
    screen.answer(cx);
    assert_eq!((screen.samples("a"), screen.samples("b")), (0, 600));
    cx.update(|cx| cx.quit());
}

#[gpui::test]
fn double_click_on_delete_removes_one_note(cx: &mut gpui::TestAppContext) {
    let (mut screen, end) = Screen::open(cx);
    for i in 0..3 {
        screen.update(cx, |view, cx| {
            let mut note = NoteUi::new(end - 100 + i);
            note.text = format!("Note {i}");
            view.open_note(note, cx);
            view.save_note(cx);
        });
        screen.answer(cx);
    }
    let left = |screen: &Screen, cx: &mut gpui::TestAppContext| -> Vec<i64> {
        screen.update(cx, |view, _| {
            view.tools_ui()
                .notes
                .iter()
                .map(|note| note.t - end)
                .collect()
        })
    };
    screen.update(cx, |view, _| view.tools_ui().notes_open = true);
    assert_eq!(left(&screen, cx), [-98, -99, -100]);
    let click = |screen: &Screen, count: usize, cx: &mut gpui::TestAppContext| {
        let mut visual = gpui::VisualTestContext::from_window(screen.window.into(), cx);
        // The Notes have the ids 1 to 3, the newest is at the top.
        let place = visual
            .debug_bounds("note-delete-3")
            .or_else(|| visual.debug_bounds("note-delete-2"));
        let position = place.expect("a button").center();
        let button = gpui::MouseButton::Left;
        visual.simulate_event(gpui::MouseDownEvent {
            position,
            button,
            click_count: count,
            ..Default::default()
        });
        visual.simulate_event(gpui::MouseUpEvent {
            position,
            button,
            click_count: count,
            ..Default::default()
        });
        screen.draw(cx);
    };
    // The reply comes between the two clicks: the next Note is under the pointer then.
    click(&screen, 1, cx);
    screen.answer(cx);
    assert_eq!(left(&screen, cx), [-99, -100]);
    click(&screen, 2, cx);
    screen.answer(cx);
    assert_eq!(left(&screen, cx), [-99, -100]);
    // Two slow clicks before the reply: the button is off for the second one.
    click(&screen, 1, cx);
    assert_eq!(
        screen.update(cx, |view, _| view.tools_ui().notes_wait),
        NotesWait::Reply
    );
    click(&screen, 1, cx);
    screen.update(cx, |view, cx| view.delete_note(1, cx));
    screen.answer(cx);
    assert_eq!(left(&screen, cx), [-100]);
    assert_eq!(
        screen.update(cx, |view, _| view.tools_ui().notes_wait),
        NotesWait::Nothing
    );
    cx.update(|cx| cx.quit());
}

#[test]
fn cursor_and_note_menu_have_the_same_time() {
    // One year: the fraction has the precision of 2 s.
    let window = (NOW - 365 * DAY, NOW);
    assert_eq!(time_at(window, 1.0), NOW);
    for i in 0..=1000 {
        let fraction = i as f32 / 1000.0;
        let exact = window.0 + 365 * DAY * i / 1000;
        assert!((time_at(window, fraction) - exact).abs() <= 2, "{fraction}");
        assert_eq!(
            NoteMenu::new(window, 0, fraction, 0.0).t,
            time_at(window, fraction)
        );
    }
}
