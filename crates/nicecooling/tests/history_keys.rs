//! The keys and the texts of the History screen and of the card "History", in the app window at
//! its minimum size.

mod support;

use std::path::PathBuf;

use gpui::TestAppContext;
use nicecooling::dashboards::store::DashboardStore;
use nicecooling::history::request::{HistoryHandle, HistoryRequests};
use nicecooling::history::{HistoryDb, SampleRow};
use nicecooling::i18n::Language;
use nicecooling::screens::history_tools::ExportRunning;
use nicecooling::shell::Page;
use support::dashboards::{Desk, open_store};
use support::fixtures::full;
use support::graphs::Dir;

const LANGUAGES: [Language; 4] = [
    Language::English,
    Language::Italian,
    Language::German,
    Language::French,
];
const SENSORS: [&str; 2] = ["nct6798_temp1", "nct6798_pwm6"];

struct Rig {
    desk: Desk,
    dir: Dir,
    _requests: HistoryRequests,
}

fn now_s() -> i64 {
    (nicecooling::app::now_us() / 1_000_000) as i64
}

impl Rig {
    /// The History screen at 1100x700, with a chart of two sensors.
    fn open(cx: &mut TestAppContext, name: &str, language: Language) -> Self {
        let dir = Dir::new(name);
        let path: PathBuf = dir.path().join("history.db");
        let now = now_s();
        let rows: Vec<_> = (0..600)
            .flat_map(|i| {
                SENSORS.map(|sensor| SampleRow {
                    sensor: sensor.into(),
                    unit: if sensor == SENSORS[0] { "degC" } else { "%" }.into(),
                    t: now - 600 + i,
                    value: Some(30.0 + (i % 5) as f64),
                })
            })
            .collect();
        HistoryDb::open(&path)
            .unwrap()
            .write_batch(&rows, &[])
            .unwrap();
        let mut desk = open_store(cx, &full(), DashboardStore::default(), language);
        let (handle, requests) = HistoryHandle::channel();
        desk.app(|app| {
            app.history_path = Some(path);
            app.history = Some(handle);
            app.page = Page::History;
        });
        desk.view(|view, _| {
            let history = view.history_ui();
            history.selected = SENSORS.map(str::to_owned).to_vec();
            history.zoom_to(now - 600, now);
        });
        desk.draw();
        Self {
            desk,
            dir,
            _requests: requests,
        }
    }

    /// The key N adds a Note at the cursor, so the chart has the focus.
    fn chart_has_the_keys(&mut self, after: &str) {
        let t = now_s() - 60;
        self.desk.view(|view, _| view.history_ui().cursor = Some(t));
        self.desk.keys("n");
        let note = self.desk.view(|view, _| view.tools_ui().note.take());
        assert_eq!(note.map(|note| note.t), Some(t), "after {after}");
        self.desk.draw();
    }
}

#[gpui::test]
fn chart_keys_work_after_a_menu_closes(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "keys-menus", Language::English);
    for name in ["history-chart-menu", "history-view", "history-sensors"] {
        rig.desk.click(name);
        rig.desk.click(name);
        rig.chart_has_the_keys(&format!("a second click on {name}"));
        rig.desk.click(name);
        rig.desk.keys("escape");
        rig.chart_has_the_keys(&format!("Escape in {name}"));
    }
}

#[gpui::test]
fn chart_keys_work_after_a_dialog_closes(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "keys-dialogs", Language::English);
    let dialogs = [
        ("history-chart-menu", "chart-notes", "history-notes-close"),
        (
            "history-chart-menu",
            "chart-axislimits",
            "history-axes-close",
        ),
        (
            "history-chart-menu",
            "chart-export",
            "history-export-cancel",
        ),
        (
            "history-chart-menu",
            "chart-delete",
            "history-delete-cancel",
        ),
        ("history-view", "view-saveas", "history-view-cancel"),
    ];
    for (menu, command, close) in dialogs {
        for by_key in [false, true] {
            rig.desk.click(menu);
            rig.desk.click(command);
            assert!(rig.desk.find("modal-dialog").is_some(), "{command}");
            if by_key {
                rig.desk.keys("escape");
            } else {
                rig.desk.click(close);
            }
            assert!(rig.desk.find("modal-dialog").is_none(), "{command}");
            rig.chart_has_the_keys(&format!("{command}, with the key: {by_key}"));
        }
    }
}

#[gpui::test]
fn shell_keys_work_after_a_dialog_of_the_card_history(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "keys-settings", Language::English);
    for (button, close) in [
        ("settings-recorded", "settings-recorded-close"),
        ("settings-delete-history", "history-delete-cancel"),
    ] {
        rig.desk.app(|app| app.page = Page::Settings);
        // The card is below the lower edge of the window.
        rig.desk.resize(1100., 3000.);
        rig.desk.click(button);
        assert!(rig.desk.find("modal-dialog").is_some(), "{button}");
        rig.desk.click(close);
        assert!(rig.desk.find("modal-dialog").is_none(), "{button}");
        rig.desk.keys("alt-2");
        assert_eq!(rig.desk.page(), Page::Dashboards, "after {button}");
    }
}

/// Each control is inside `outer`, and no two of them share a place.
fn fits(desk: &mut Desk, outer: &str, names: &[&str], language: Language) {
    let room = desk.at(outer);
    let places: Vec<_> = names.iter().map(|name| (*name, desk.at(name))).collect();
    for (index, (name, place)) in places.iter().enumerate() {
        assert!(
            place.left() >= room.left() && place.right() <= room.right(),
            "{language:?} {name}: {place:?} in {room:?}"
        );
        for (other, taken) in &places[..index] {
            assert!(
                !place.intersects(taken),
                "{language:?} {name} is over {other}"
            );
        }
    }
}

/// The widths of the controls. A control with cut text is narrower than in a wide window.
fn widths(desk: &mut Desk, names: &[&str]) -> Vec<gpui::Pixels> {
    names.iter().map(|name| desk.at(name).size.width).collect()
}

const TOOLBAR: [&str; 7] = [
    "history-sensors",
    "history-view",
    "history-back",
    "history-forward",
    "history-now",
    "history-reset",
    "history-chart-menu",
];

#[gpui::test]
fn history_controls_fit_in_each_language_at_1100_px(cx: &mut TestAppContext) {
    for language in LANGUAGES {
        let mut rig = Rig::open(cx, "fit-history", language);
        let desk = &mut rig.desk;
        desk.app(|app| app.history_export = Some(ExportRunning::default()));
        fits(desk, "screen-scroll", &TOOLBAR, language);
        fits(desk, "screen-scroll", &["history-export-stop"], language);
        let narrow = widths(desk, &TOOLBAR);
        desk.resize(1920., 700.);
        assert_eq!(widths(desk, &TOOLBAR), narrow, "{language:?}: cut text");
        desk.resize(1100., 700.);

        desk.view(|view, cx| view.open_export(cx));
        desk.draw();
        let buttons = ["history-export-cancel", "history-export-start"];
        fits(desk, "modal-dialog", &buttons, language);
        let kinds = ["export-Samples", "export-Minutes"];
        fits(desk, "modal-dialog", &kinds, language);
        desk.view(|view, cx| {
            view.tools_ui().export = None;
            view.open_delete_data(cx);
        });
        desk.draw();
        let buttons = ["history-delete-cancel", "history-delete-confirm"];
        fits(desk, "modal-dialog", &buttons, language);
        let scopes = ["delete-scope-false", "delete-scope-true"];
        fits(desk, "modal-dialog", &scopes, language);
        desk.view(|view, cx| {
            view.tools_ui().delete = None;
            let note = nicecooling::history::notes::Note {
                id: 1,
                t: now_s(),
                text: "x".repeat(120),
            };
            let note = nicecooling::screens::history_tools::NoteUi::edit(&note);
            view.open_note(note, cx);
        });
        desk.draw();
        let buttons = [
            "history-note-delete",
            "history-note-cancel",
            "history-note-save",
        ];
        fits(desk, "modal-dialog", &buttons, language);
    }
}

#[gpui::test]
fn card_history_fits_in_each_language_at_1100_px(cx: &mut TestAppContext) {
    for language in LANGUAGES {
        let mut rig = Rig::open(cx, "fit-settings", language);
        let desk = &mut rig.desk;
        desk.app(|app| app.page = Page::Settings);
        desk.resize(1100., 3000.);
        let controls = [
            "select-settings-sample-period",
            "select-settings-minute-period",
            "settings-recorded",
            "settings-delete-history",
        ];
        fits(desk, "screen-scroll", &controls, language);
        let narrow = widths(desk, &controls);
        desk.resize(1920., 3000.);
        assert_eq!(widths(desk, &controls), narrow, "{language:?}: cut text");
        desk.resize(1100., 3000.);
        desk.click("settings-delete-history");
        let buttons = ["history-delete-cancel", "history-delete-confirm"];
        fits(desk, "modal-dialog", &buttons, language);
    }
}

#[gpui::test]
fn popovers_of_the_chart_stay_in_the_window(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "popover-place", Language::English);
    let desk = &mut rig.desk;
    // The shadow of a window with client-side decorations is a part of the viewport.
    desk.frame.update(&mut desk.visual, |frame, cx| {
        frame.shadow = gpui::Edges::all(20.);
        cx.notify();
    });
    desk.draw();
    let inside = |desk: &mut Desk, name: &str| {
        let (place, shell) = (desk.at(name), desk.at("window-frame"));
        assert!(
            place.left() >= shell.left()
                && place.right() <= shell.right()
                && place.top() >= shell.top()
                && place.bottom() <= shell.bottom(),
            "{name}: {place:?} in {shell:?}"
        );
    };
    // The last legend row is at the lower edge.
    desk.click("color-mark-nct6798_pwm6");
    inside(desk, "style-popover");
    // A press in the popover keeps it open, and a second click on the mark closes it.
    let corner = desk.at("style-popover").origin + gpui::point(gpui::px(6.), gpui::px(6.));
    desk.visual.simulate_click(corner, gpui::Modifiers::none());
    desk.draw();
    assert!(desk.find("style-popover").is_some());
    desk.keys("escape");
    assert!(desk.find("style-popover").is_none());
    // A secondary click at the right edge of the plot.
    let plot = desk.at("history-plot-0");
    let corner = gpui::point(plot.right() - gpui::px(4.), plot.center().y);
    desk.visual
        .simulate_mouse_down(corner, gpui::MouseButton::Right, gpui::Modifiers::none());
    desk.draw();
    inside(desk, "history-add-note");
    desk.click("history-add-note");
    assert!(desk.find("modal-dialog").is_some());
}

/// Open the next window of the app, as the tray does, and count the messages that it shows.
fn messages_of_the_next_window(rig: &Rig, cx: &mut TestAppContext) -> usize {
    use gpui::AppContext as _;
    use gpui_component::{Root, WindowExt as _};
    let model = rig.desk.model.clone();
    let (commands, _inbox) = tokio::sync::mpsc::unbounded_channel();
    let window = cx.update(|cx| {
        cx.open_window(gpui::WindowOptions::default(), |window, cx| {
            let shell =
                cx.new(|cx| nicecooling::shell_view::ShellView::new(model, commands, window, cx));
            cx.new(|cx| Root::new(shell, window, cx))
        })
        .expect("a window")
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    for _ in 0..2 {
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.run_until_parked();
    }
    let count = visual.update(|window, cx| window.notifications(cx).len());
    visual.update(|window, _| window.remove_window());
    visual.run_until_parked();
    count
}

#[gpui::test]
fn export_goes_on_while_the_window_is_closed(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "export-window", Language::English);
    let file = rig.dir.path().join("out.csv");
    let start = |rig: &mut Rig, cx: &mut TestAppContext, file: PathBuf| {
        rig.desk.view(|view, cx| view.open_export(cx));
        rig.desk.draw();
        rig.desk.view(|view, cx| view.start_export(cx));
        cx.simulate_new_path_selection(move |_| Some(file));
    };

    // The export of a closed window ends, and the next window shows its message.
    start(&mut rig, cx, file.clone());
    rig.desk.visual.update(|window, _| window.remove_window());
    cx.run_until_parked();
    assert!(file.exists());
    assert_eq!(rig.desk.model.read_with(cx, |app, _| app.notices.len()), 1);
    assert_eq!(messages_of_the_next_window(&rig, cx), 1);
    assert_eq!(rig.desk.model.read_with(cx, |app, _| app.notices.len()), 0);

    // So does the message of a failure.
    rig.desk.open_again(cx);
    rig.desk
        .view(|view, _| view.history_ui().selected = SENSORS.map(str::to_owned).to_vec());
    rig.desk.draw();
    let bad = rig.dir.path().join("none/out.csv");
    start(&mut rig, cx, bad);
    rig.desk.visual.update(|window, _| window.remove_window());
    cx.run_until_parked();
    let notice = rig
        .desk
        .model
        .read_with(cx, |app, _| app.notices[0].clone());
    assert_eq!(notice.title, "The file cannot be written");
    assert!(notice.failure);
    assert_eq!(messages_of_the_next_window(&rig, cx), 1);
}

#[gpui::test]
fn new_window_shows_the_export_and_cancels_it(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "export-cancel", Language::English);
    let file = rig.dir.path().join("out.csv");
    let picked = file.clone();
    rig.desk.view(|view, cx| view.open_export(cx));
    rig.desk.draw();
    rig.desk.view(|view, cx| view.start_export(cx));
    cx.simulate_new_path_selection(move |_| Some(picked));
    let model = rig.desk.model.clone();
    // Stop at the point where the export runs and its file is not written yet.
    while model.read_with(cx, |app, _| app.history_export.is_none()) {
        assert!(cx.executor().tick(), "the export starts");
    }
    let running = model.read_with(cx, |app, _| app.history_export.clone());
    let cancel = running.unwrap().cancel;
    rig.desk.visual.update(|window, _| window.remove_window());
    rig.desk.window_again(cx);
    rig.desk
        .visual
        .update(|window, cx| window.draw(cx).clear(cx));
    let position = rig.desk.at("history-export-stop").center();
    // `simulate_click` runs the waiting tasks after the press, and the export with them.
    rig.desk.visual.update(|window, cx| {
        use gpui::InputEvent as _;
        let button = gpui::MouseButton::Left;
        let press = gpui::MouseDownEvent {
            position,
            button,
            click_count: 1,
            ..Default::default()
        };
        let release = gpui::MouseUpEvent {
            position,
            button,
            click_count: 1,
            ..Default::default()
        };
        window.dispatch_event(press.to_platform_input(), cx);
        window.dispatch_event(release.to_platform_input(), cx);
    });
    cx.run_until_parked();
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(!file.exists());
    let left = model.read_with(cx, |app, _| {
        (app.history_export.is_some(), app.notices.len())
    });
    assert_eq!(left, (false, 0), "a cancel shows no message");
    let busy = model.read_with(cx, |app, _| app.history.as_ref().unwrap().busy());
    assert!(!busy);
}

/// Replace the text of an input, as a user does. The input keeps the focus.
fn type_into(desk: &mut Desk, input: &str, text: &str) {
    desk.click(input);
    desk.keys("ctrl-a");
    desk.visual.simulate_input(text);
    desk.draw();
}

#[gpui::test]
fn close_of_axis_limits_keeps_the_typed_limit(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "axes-close", Language::English);
    let desk = &mut rig.desk;
    desk.view(|view, cx| {
        view.history_ui().limits.insert("degC".into(), (20.0, 45.0));
        view.open_axes(cx);
    });
    desk.draw();
    type_into(desk, "axis-degC-Maximum", "50");
    desk.click("history-axes-close");
    assert!(desk.find("modal-dialog").is_none());
    let limits = desk.view(|view, _| view.history_ui().limits["degC"]);
    assert_eq!(limits, (20.0, 50.0));

    // A limit that the dialog refuses keeps it open with the reason. A second "Close" closes it.
    desk.view(|view, cx| view.open_axes(cx));
    desk.draw();
    type_into(desk, "axis-degC-Maximum", "5");
    desk.click("history-axes-close");
    assert!(desk.find("modal-dialog").is_some());
    let refused = desk.view(|view, _| view.tools_ui().axes.as_ref().unwrap().refused.is_some());
    assert!(refused);
    desk.click("history-axes-close");
    assert!(desk.find("modal-dialog").is_none());
    let limits = desk.view(|view, _| view.history_ui().limits["degC"]);
    assert_eq!(limits, (20.0, 50.0));
}

#[gpui::test]
fn swatch_wins_over_a_typed_color_and_a_close_keeps_it(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "style-typed", Language::English);
    let desk = &mut rig.desk;
    let mark = "color-mark-nct6798_temp1";
    // The popover has room under its mark.
    desk.resize(1100., 1100.);
    let color = |desk: &mut Desk| {
        desk.view(|view, _| String::from(view.history_ui().color_of("nct6798_temp1")))
    };
    desk.click(mark);
    type_into(desk, "style-custom", "#3A944A");
    desk.click("swatch-s3");
    assert_eq!(color(desk), "s3");
    // The next click takes the focus from the input: the typed color does not come back.
    desk.click("swatch-s4");
    desk.keys("escape");
    assert_eq!(color(desk), "s4");

    // A click on the mark closes the popover, and the typed color applies.
    desk.click(mark);
    type_into(desk, "style-custom", "#3A944A");
    desk.click(mark);
    assert!(desk.find("style-popover").is_none());
    assert_eq!(color(desk), "#3A944A");
}

#[gpui::test]
fn chart_keys_work_after_a_view_load_and_after_show(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "keys-loads", Language::English);
    let now = now_s();
    let end = rig.desk.view(|view, _| view.history_ui().end);
    assert_eq!(end, None);
    // A hover, then N: the chart took the focus at its first draw.
    let plot = rig.desk.at("history-plot-0");
    rig.desk
        .visual
        .simulate_mouse_move(plot.center(), None, gpui::Modifiers::none());
    rig.desk.keys("n");
    let hovered = rig.desk.view(|view, _| view.tools_ui().note.take());
    assert!(hovered.is_some_and(|note| (note.t - (now - 300)).abs() < 5));
    rig.desk.draw();

    // A View with other sensors: the chart is away until its read ends.
    rig.desk.click("history-view");
    rig.desk.click("view-saveas");
    rig.desk.visual.simulate_input("Two");
    rig.desk.draw();
    rig.desk.click("history-view-confirm");
    rig.desk.view(|view, _| {
        view.history_ui().toggle_sensor(SENSORS[1]);
    });
    rig.desk.draw();
    rig.desk.click("history-view");
    rig.desk.click("history-view-0");
    let selected = rig.desk.view(|view, _| view.history_ui().selected.len());
    assert_eq!(selected, 2);
    rig.chart_has_the_keys("a View load");

    let t = now - 30 * 24 * 3600;
    let mut db = HistoryDb::open(&rig.dir.path().join("history.db")).unwrap();
    let old = [t - 60, t].map(|t| SampleRow {
        sensor: SENSORS[0].into(),
        unit: "degC".into(),
        t,
        value: Some(30.0),
    });
    db.write_batch(&old, &[]).unwrap();
    db.connection()
        .execute("INSERT INTO notes (t, text) VALUES (?1, 'old')", [t])
        .unwrap();
    drop(db);
    rig.desk.view(|view, _| view.history_ui().reset_zoom());
    rig.desk.draw();
    rig.desk.click("history-chart-menu");
    rig.desk.click("chart-notes");
    rig.desk.view(|view, cx| view.show_note(t, cx));
    rig.desk.draw();
    rig.chart_has_the_keys("\"Show\" of a Note");
}

#[gpui::test]
fn chart_takes_no_focus_from_an_input(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "keys-input", Language::English);
    rig.desk.click("history-view");
    rig.desk.click("view-saveas");
    rig.desk.visual.simulate_input("My ");
    // New rows arrive and the chart draws again.
    rig.desk.draw();
    rig.desk.visual.simulate_input("nnn");
    rig.desk.draw();
    let dialog = rig.desk.view(|view, _| view.tools_ui().view_dialog.clone());
    let typed = nicecooling::screens::history_tools::ViewDialog::SaveAs("My nnn".into());
    assert_eq!(dialog, Some(typed));
    assert!(rig.desk.view(|view, _| view.tools_ui().note.is_none()));
}

#[gpui::test]
fn unit_labels_are_over_the_plot(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "unit-place", Language::English);
    let plot = rig.desk.at("history-plot-0");
    for unit in ["history-unit-0-Left", "history-unit-0-Right"] {
        let place = rig.desk.at(unit);
        assert!(place.bottom() <= plot.top(), "{unit}: {place:?}, {plot:?}");
    }
}

#[gpui::test]
fn plot_makes_room_for_long_tick_labels(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "long-ticks", Language::English);
    let desk = &mut rig.desk;
    let before = desk.at("history-plot-0");
    desk.view(|view, _| {
        let limits = &mut view.history_ui().limits;
        limits.insert("degC".into(), (-999_999.5, 1_000_000.0));
    });
    desk.draw();
    let after = desk.at("history-plot-0");
    assert!(after.left() > before.left() + gpui::px(10.));
    assert_eq!(after.right(), before.right(), "the other axis is the same");
}

#[gpui::test]
fn drawn_controls_work_with_the_keyboard(cx: &mut TestAppContext) {
    let mut rig = Rig::open(cx, "drawn-keys", Language::English);
    let t = now_s() - 300;
    HistoryDb::open(&rig.dir.path().join("history.db"))
        .unwrap()
        .connection()
        .execute("INSERT INTO notes (t, text) VALUES (?1, 'pump')", [t])
        .unwrap();
    rig.desk.resize(1100., 1100.);
    // A small change of the window starts a new read.
    rig.desk
        .view(|view, _| view.history_ui().zoom_to(t - 299, t + 300));
    rig.desk.draw();
    let desk = &mut rig.desk;
    // No ring after a mouse action.
    let mark = "color-mark-nct6798_temp1";
    desk.click(mark);
    assert!(desk.find("nc-focus-ring").is_none());
    desk.click(mark);

    /// Press Tab until the ring is around this element.
    fn tab_to(desk: &mut Desk, name: &str) {
        for _ in 0..60 {
            desk.keys("tab");
            if desk.find("nc-focus-ring").is_some()
                && desk.at("nc-focus-ring").contains(&desk.at(name).center())
                && desk.at("nc-focus-ring").size.width < gpui::px(40.)
            {
                return;
            }
        }
        panic!("Tab does not reach {name}");
    }
    tab_to(desk, "note-0-1");
    desk.press("enter");
    let open = desk.view(|view, _| view.tools_ui().note.take());
    assert_eq!(open.map(|note| note.text), Some("pump".to_owned()));
    desk.draw();
    tab_to(desk, mark);
    desk.press("space");
    assert!(desk.find("style-popover").is_some());
    tab_to(desk, "swatch-s4");
    desk.press("enter");
    let color = desk.view(|view, _| view.history_ui().color_of("nct6798_temp1"));
    assert_eq!(String::from(color), "s4");
}
