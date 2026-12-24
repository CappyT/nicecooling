//! The app window with Dashboards, for the tests of the Dashboards screen.

use gpui::prelude::*;
use gpui::{
    AnyWindowHandle, Bounds, Context, Edges, Entity, Pixels, TestAppContext, VisualTestContext,
    Window, div, point, px, size,
};
use nicecooling::app::{self, AppModel, Backend, StartMode};
use nicecooling::command::Command;
use nicecooling::dashboards::store::DashboardStore;
use nicecooling::dashboards::{Dashboard, Kind, TextKind, Tile};
use nicecooling::i18n::Language;
use nicecooling::model::{AppState, DaemonEvent, Link};
use nicecooling::screen_view::ScreenView;
use nicecooling::screens::dashboards::DashboardsUi;
use nicecooling::shell::Page;
use nicecooling::shell_view::ShellView;
use tokio::sync::{broadcast, mpsc};

use super::fixtures;

pub const WATER: &str = "nct6798_temp1";
pub const FAN: &str = "nct6798_fan6";

pub fn board(name: &str, tiles: Vec<Tile>) -> Dashboard {
    Dashboard {
        name: name.to_owned(),
        tiles,
    }
}

/// `count` Dashboards with no Tile, with the names "Dashboard 01" and so on.
pub fn empty_boards(count: usize) -> Vec<Dashboard> {
    (1..=count)
        .map(|n| board(&format!("Dashboard {n:02}"), vec![]))
        .collect()
}

/// A Tile on a sensor.
pub fn tile(kind: Kind, sensor: &str, place: (usize, usize), span: (usize, usize)) -> Tile {
    Tile {
        col: place.0,
        row: place.1,
        col_span: span.0,
        row_span: span.1,
        sensor: sensor.to_owned(),
        ..Tile::new(kind)
    }
}

pub fn text(style: TextKind, text: &str, place: (usize, usize), span: (usize, usize)) -> Tile {
    Tile {
        text: text.to_owned(),
        style,
        ..tile(Kind::Text, "", place, span)
    }
}

/// One value Tile of 3x1 for each place.
pub fn values(places: &[(usize, usize)]) -> Vec<Tile> {
    places
        .iter()
        .map(|place| tile(Kind::Value, WATER, *place, (3, 1)))
        .collect()
}

/// The frame around the app: the shadow of a window with client-side decorations, as
/// `window_border` of gpui-component draws it. The test platform has no such decorations.
pub struct Frame {
    /// The shadow of each side. A tiled side has none.
    pub shadow: Edges<f32>,
    shell: Entity<ShellView>,
}

impl Render for Frame {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let Edges {
            top,
            right,
            bottom,
            left,
        } = self.shadow;
        // A side with a shadow has a border of 1 px too.
        let border = |shadow: f32| px(if shadow > 0. { 1. } else { 0. });
        div()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .pt(px(top))
            .pr(px(right))
            .pb(px(bottom))
            .pl(px(left))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .border_t(border(top))
                    .border_r(border(right))
                    .border_b(border(bottom))
                    .border_l(border(left))
                    .child(
                        div()
                            .size_full()
                            .debug_selector(|| "window-frame".to_owned())
                            .child(self.shell.clone()),
                    ),
            )
    }
}

pub struct Desk {
    pub frame: Entity<Frame>,
    pub model: Entity<AppModel>,
    pub visual: VisualTestContext,
    pub screens: Entity<ScreenView>,
    commands: mpsc::UnboundedSender<Command>,
    /// The commands that the window sent to the daemon.
    pub sent: mpsc::UnboundedReceiver<Command>,
    pub events: broadcast::Sender<DaemonEvent>,
    _runtime: tokio::runtime::Runtime,
}

/// The app at 1100x700 on the Dashboards screen, with these Dashboards.
pub fn open(cx: &mut TestAppContext, state: &AppState, dashboards: Vec<Dashboard>) -> Desk {
    let mut store = DashboardStore::default();
    assert_eq!(store.set(dashboards), Ok(true));
    open_store(cx, state, store, Language::English)
}

fn new_window(
    cx: &mut TestAppContext,
    model: &Entity<AppModel>,
    commands: &mpsc::UnboundedSender<Command>,
) -> (AnyWindowHandle, Entity<ScreenView>, Entity<Frame>) {
    let (model, commands) = (model.clone(), commands.clone());
    cx.update(|cx| {
        let window = cx
            .open_window(gpui::WindowOptions::default(), |window, cx| {
                let shell = cx.new(|cx| ShellView::new(model, commands, window, cx));
                cx.new(|_| Frame {
                    shadow: Edges::default(),
                    shell,
                })
            })
            .expect("a window");
        let screens = window.read(cx).expect("the frame").shell.read(cx).screens();
        (
            window.into(),
            screens,
            window.entity(cx).expect("the frame"),
        )
    })
}

pub fn open_store(
    cx: &mut TestAppContext,
    state: &AppState,
    dashboards: DashboardStore,
    language: Language,
) -> Desk {
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let (events, events_rx) = broadcast::channel(64);
    let (commands, sent) = mpsc::unbounded_channel();
    let backend = Backend {
        events: events_rx,
        commands: commands.clone(),
        inbox: mpsc::unbounded_channel().1,
        client: None,
        graphs: None,
        runtime: runtime.handle().clone(),
        language,
        settings: Default::default(),
        dashboards,
        history: None,
    };
    let model = cx.update(|cx| app::init(cx, StartMode::Background, backend));
    cx.run_until_parked();
    let shown = state.clone();
    cx.update(|cx| {
        model.update(cx, |app, cx| {
            app.state = shown;
            app.page = Page::Dashboards;
            // Never the history of the user who runs the tests.
            app.history_path = None;
            cx.notify();
        });
    });
    let (window, screens, frame) = new_window(cx, &model, &commands);
    let mut desk = Desk {
        model,
        visual: VisualTestContext::from_window(window, cx),
        frame,
        screens,
        commands,
        sent,
        events,
        _runtime: runtime,
    };
    desk.resize(1100., 700.);
    desk
}

impl Desk {
    /// Draw a new frame.
    pub fn draw(&mut self) {
        self.visual.run_until_parked();
        for _ in 0..2 {
            self.visual.update(|window, cx| window.draw(cx).clear(cx));
            self.visual.run_until_parked();
        }
    }

    pub fn resize(&mut self, width: f32, height: f32) {
        self.visual.simulate_resize(size(px(width), px(height)));
        self.draw();
    }

    /// Give the window a size and a shadow, and draw one frame.
    pub fn reframe(&mut self, width: f32, height: f32, shadow: Edges<f32>) {
        self.visual.simulate_resize(size(px(width), px(height)));
        let frame = self.frame.clone();
        self.visual.update(|window, cx| {
            frame.update(cx, |frame, cx| {
                frame.shadow = shadow;
                cx.notify();
            });
            window.draw(cx).clear(cx);
        });
    }

    /// The bounds of an element, by its debug selector.
    pub fn find(&mut self, name: &str) -> Option<Bounds<Pixels>> {
        // The map of GPUI takes a static name. A test process is short.
        self.visual
            .debug_bounds(Box::leak(name.to_owned().into_boxed_str()))
    }

    pub fn at(&mut self, name: &str) -> Bounds<Pixels> {
        self.find(name)
            .unwrap_or_else(|| panic!("no element {name}"))
    }

    pub fn click(&mut self, name: &str) {
        let center = self.at(name).center();
        self.visual.simulate_click(center, gpui::Modifiers::none());
        self.draw();
    }

    pub fn keys(&mut self, keys: &str) {
        self.visual.simulate_keystrokes(keys);
        self.draw();
    }

    /// A key that presses a control: down and up.
    pub fn press(&mut self, key: &'static str) {
        self.visual.simulate_keystrokes(key);
        self.visual.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).expect("a key"),
        });
        self.draw();
    }

    /// Press the left button in the center of an element, and move by this distance.
    pub fn drag(&mut self, name: &str, dx: f32, dy: f32) {
        let from = self.at(name).center();
        self.visual
            .simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
        self.draw();
        for part in [0.5, 1.0] {
            self.visual.simulate_mouse_move(
                from + point(px(dx * part), px(dy * part)),
                gpui::MouseButton::Left,
                gpui::Modifiers::none(),
            );
            self.draw();
        }
    }

    /// Let the left button go at this distance from the center of the element at `from`.
    pub fn release(&mut self, from: Bounds<Pixels>, dx: f32, dy: f32) {
        self.visual.simulate_mouse_up(
            from.center() + point(px(dx), px(dy)),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        self.draw();
    }

    pub fn app<T>(&mut self, f: impl FnOnce(&mut AppModel) -> T) -> T {
        let model = self.model.clone();
        let result = self.visual.update(|_, cx| {
            model.update(cx, |app, cx| {
                cx.notify();
                f(app)
            })
        });
        self.draw();
        result
    }

    pub fn page(&mut self) -> Page {
        let model = self.model.clone();
        self.visual.update(|_, cx| model.read(cx).page.clone())
    }

    pub fn boards(&mut self) -> Vec<Dashboard> {
        let model = self.model.clone();
        self.visual
            .update(|_, cx| model.read(cx).dashboards.dashboards().to_vec())
    }

    /// The places of the Tiles of the first Dashboard.
    pub fn places(&mut self) -> Vec<(usize, usize)> {
        self.boards()[0]
            .tiles
            .iter()
            .map(|tile| (tile.col, tile.row))
            .collect()
    }

    /// Make the daemon go away: the last values stay.
    pub fn go_offline(&mut self) {
        self.app(|app| {
            app.state.link = Link::Offline;
            app.state.sensors = None;
        });
    }

    /// Close the window and open a new one, as the tray does.
    pub fn reopen(&mut self, cx: &mut TestAppContext) {
        self.visual.update(|window, _| window.remove_window());
        cx.run_until_parked();
        self.open_again(cx);
    }

    /// Open a new window after the old one closed, and draw it.
    pub fn open_again(&mut self, cx: &mut TestAppContext) {
        self.window_again(cx);
        self.resize(1100., 700.);
    }

    /// Open a new window and run no task.
    pub fn window_again(&mut self, cx: &mut TestAppContext) {
        let (window, screens, frame) = new_window(cx, &self.model, &self.commands);
        self.screens = screens;
        self.frame = frame;
        self.visual = VisualTestContext::from_window(window, cx);
    }

    /// Run `f` on the view of the screens.
    pub fn view<T>(
        &mut self,
        f: impl FnOnce(&mut ScreenView, &mut gpui::Context<ScreenView>) -> T,
    ) -> T {
        let screens = self.screens.clone();
        self.visual.update(|_, cx| screens.update(cx, f))
    }

    pub fn ui(&mut self) -> DashboardsUi {
        self.view(|view, _| view.dashboards_ui().clone())
    }
}

/// The live state of the fixtures.
pub fn live() -> AppState {
    fixtures::full()
}

/// Set the live value of a sensor. A sensor that is not in the list is added with this unit.
pub fn set_value(state: &mut AppState, id: &str, unit: &str, value: f64) {
    state
        .snapshot
        .sensors
        .entry(id.to_owned())
        .or_insert_with(|| fixtures::sensor(id, id, "other", unit, "hwmon", "test"));
    for sample in [&mut state.sensors, &mut state.last_sensors] {
        let sample = sample.as_mut().expect("values");
        sample.sensors.retain(|row| row.0 != id);
        sample.sensors.push((id.to_owned(), value, 0));
    }
}

impl Desk {
    pub fn selected(&mut self) -> Option<usize> {
        self.ui().selected
    }

    /// Press Tab until the grid has the focus. The grid shows its ring while no Tile is
    /// selected.
    pub fn focus_grid(&mut self) {
        for _ in 0..60 {
            let grid = self.at("dashboard-grid");
            if self
                .find("nc-focus-ring")
                .is_some_and(|ring| ring.size.width > grid.size.width)
            {
                return;
            }
            self.keys("tab");
        }
        panic!("Tab does not reach the grid");
    }

    /// True when an element is inside another one, with this slack in px.
    pub fn is_inside(&mut self, inner: &str, outer: &str, slack: f32) -> bool {
        let (inner, outer) = (self.at(inner), self.at(outer));
        let slack = px(slack);
        inner.left() >= outer.left() - slack
            && inner.right() <= outer.right() + slack
            && inner.top() >= outer.top() - slack
            && inner.bottom() <= outer.bottom() + slack
    }

    /// The Tiles as the grid draws them.
    pub fn tiles(&mut self) -> Vec<nicecooling::screens::dashboards::TileView> {
        self.view(|view, cx| view.dashboard_tiles(cx))
    }

    /// Click a choice of a select of the Tile settings. A row of the list is 30 px high.
    pub fn choose(&mut self, select: &str, index: usize) {
        self.click(&format!("select-{select}"));
        let list = self.at(&format!("select-list-{select}"));
        let place = point(list.center().x, list.top() + px(19. + 30. * index as f32));
        assert!(place.y < list.bottom(), "no choice {index}");
        self.visual.simulate_click(place, gpui::Modifiers::none());
        self.draw();
    }

    /// Click a row of the sensor picker of the Tile settings. A row is 34 px high.
    pub fn pick_row(&mut self, index: usize) {
        let picker = self.at("picker-tile-sensor");
        let first = picker.top() + px(46.);
        let place = point(picker.center().x, first + px(17. + 34. * index as f32));
        assert!(place.y < picker.bottom(), "row {index} is not in the view");
        self.visual.simulate_click(place, gpui::Modifiers::none());
        self.draw();
    }

    /// No command went to the daemon.
    pub fn sent_nothing(&mut self) -> bool {
        self.sent.try_recv().is_err()
    }
}
