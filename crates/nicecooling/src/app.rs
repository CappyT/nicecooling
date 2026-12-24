//! The GPUI side: the app model, the window and the loops that feed them.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{App, AppContext as _, Entity, QuitMode};
use gpui_component::Root;
use tokio::sync::broadcast;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::app_settings::SettingsStore;
use crate::command::Command;
use crate::daemon_client::DaemonClient;
use crate::dashboards::store::DashboardStore;
use crate::graphs::channel::{GraphChannel, QUIT_WAIT};
use crate::graphs::view::{Countdown, GraphView, SharedView, lock_view};
use crate::history::request::HistoryHandle;
use crate::i18n::{Language, Locale};
use crate::model::{AppState, DaemonEvent, Link, Severity};
use crate::mqtt::client::{MqttHandle, MqttStatus};
use crate::screens::graph_editor::EditorUi;
use crate::screens::history_tools::ExportRunning;
use crate::screens::{Feedback, Notice, WriteOutcome};
use crate::shell::{Page, ShellModel};
use crate::shell_view::ShellView;

/// The app id of the window: the name of the desktop entry.
pub const APP_ID: &str = "io.github.cappyt.NiceCooling";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartMode {
    Normal,
    /// `nicecooling --background`: no window, the tray icon only.
    Background,
}

impl StartMode {
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Self {
        if args.into_iter().any(|arg| arg == "--background") {
            Self::Background
        } else {
            Self::Normal
        }
    }
}

/// What the GPUI side needs from the rest of the process.
pub struct Backend {
    pub events: broadcast::Receiver<DaemonEvent>,
    /// For the window: a button sends a command here.
    pub commands: UnboundedSender<Command>,
    /// Every command of the tray, the notifications and the window.
    pub inbox: UnboundedReceiver<Command>,
    pub client: Option<DaemonClient>,
    /// The Graph service. `None` in a test that runs without it.
    pub graphs: Option<GraphChannel>,
    /// The requests to the history service thread. `None` in a test that runs without it.
    pub history: Option<HistoryHandle>,
    pub runtime: tokio::runtime::Handle,
    pub language: Language,
    /// The app settings. A test passes `SettingsStore::default()`: it writes no file.
    pub settings: SettingsStore,
    /// The Dashboards of the user. A test passes `DashboardStore::default()`: it writes no file.
    pub dashboards: DashboardStore,
}

/// The state that the window draws.
pub struct AppModel {
    pub state: AppState,
    pub page: Page,
    pub locale: Locale,
    pub now_us: u64,
    /// The result of the last write of each control.
    pub feedback: Feedback,
    /// When the daemon left the bus, for the text "Since 21:52:07".
    pub down_since_us: Option<u64>,
    /// The history database that the History screen reads.
    pub history_path: Option<std::path::PathBuf>,
    /// The requests to the history service thread, the only writer of that database.
    pub history: Option<HistoryHandle>,
    /// The export that runs. It goes on while the window is closed.
    pub history_export: Option<ExportRunning>,
    /// Why the app records no history: the database does not open.
    pub history_error: Option<String>,
    /// It goes up when a history operation ends: the screens then read the store again.
    pub history_changes: u64,
    /// The messages that no window has shown yet.
    pub notices: Vec<Notice>,
    pub settings: SettingsStore,
    pub dashboards: DashboardStore,
    /// What the Graph service shows. `None` in a test that runs without the service.
    pub graph_view: Option<SharedView>,
    /// The MQTT client. The Settings screen shows its connection state, and gives it the new
    /// config when the user changes a broker setting. `None` while no client runs.
    pub mqtt: Option<MqttHandle>,
    /// The Graph editor holds a draft that is not applied: a change of the page asks first.
    pub graph_draft: bool,
    /// The Graph editor shows a text up to this time, in microseconds since the Unix epoch: the
    /// page draws again when the time ends. 0 without such a text.
    pub graph_timed_until_us: u64,
    /// Where the user wants to go while the editor holds a draft. The editor asks "Cancel",
    /// "Discard" or "Apply", and then goes there.
    pub leave_request: Option<LeaveRequest>,
    /// The Graph editor of a window that the user hid. The next window opens the editor on it,
    /// with its draft.
    pub parked_editor: Option<EditorUi>,
    /// The first-run flow opens once, when the first read shows a daemon without a Loop.
    first_run_offered: bool,
    connecting_since: Instant,
}

/// What the user asked for while the Graph editor holds a draft that is not applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeaveRequest {
    Page(Page),
    Quit,
}

impl AppModel {
    pub fn new(locale: Locale) -> Self {
        Self {
            state: AppState::default(),
            page: Page::Overview,
            locale,
            now_us: now_us(),
            feedback: Feedback::default(),
            down_since_us: None,
            history_path: Some(crate::services::history_path()),
            history: None,
            history_export: None,
            history_error: None,
            history_changes: 0,
            notices: Vec::new(),
            settings: SettingsStore::default(),
            dashboards: DashboardStore::default(),
            graph_view: None,
            mqtt: None,
            graph_draft: false,
            graph_timed_until_us: 0,
            leave_request: None,
            parked_editor: None,
            first_run_offered: false,
            connecting_since: Instant::now(),
        }
    }

    /// Apply a daemon event, and note when the link went away.
    pub fn apply(&mut self, event: &DaemonEvent) {
        self.state.apply(event);
        self.now_us = now_us();
        if let DaemonEvent::Snapshot(snapshot) = event
            && !self.first_run_offered
        {
            self.first_run_offered = true;
            if snapshot.loops.is_empty() && self.page == Page::Overview {
                self.page = Page::FirstRun;
            }
        }
        match event {
            DaemonEvent::Link(Link::Offline | Link::Down) => {
                self.down_since_us.get_or_insert(self.now_us);
            }
            DaemonEvent::Link(_) | DaemonEvent::Snapshot(_) => self.down_since_us = None,
            _ => {}
        }
    }

    /// Open a page for the user. While the Graph editor shows a draft that is not applied, the
    /// page stays and the editor asks first.
    pub fn request_page(&mut self, page: Page) {
        if self.graph_draft && self.page == Page::Graphs && page != Page::Graphs {
            self.leave_request = Some(LeaveRequest::Page(page));
        } else {
            self.page = page;
        }
    }

    /// "Quit" of the window menu and of the tray. Returns false when the app can quit at once.
    /// While the Graph editor holds a draft that is not applied, the editor shows and asks first.
    pub fn request_quit(&mut self) -> bool {
        if !self.graph_draft {
            return false;
        }
        self.page = Page::Graphs;
        self.leave_request = Some(LeaveRequest::Quit);
        true
    }

    /// "Try again": show "Connecting" again. The offline state returns after 2 s.
    pub fn retry(&mut self) {
        self.state.apply(&DaemonEvent::Link(Link::Connecting));
        self.connecting_since = Instant::now();
    }

    /// "Connecting" lasts 2 s at most.
    fn connecting_expired(&self) -> bool {
        self.state.link == Link::Connecting && self.connecting_since.elapsed() >= CONNECTING_LIMIT
    }

    /// The countdown of the Graph power response that runs now.
    pub fn graph_countdown(&self) -> Option<Countdown> {
        lock_view(self.graph_view.as_ref()?).countdown.clone()
    }

    /// A copy of what the Graph service shows now. `None` without the service.
    pub fn graphs(&self) -> Option<GraphView> {
        Some(lock_view(self.graph_view.as_ref()?).clone())
    }

    /// The state of the connection to the MQTT broker. Without a client it is off.
    pub fn mqtt_status(&self) -> MqttStatus {
        self.mqtt
            .as_ref()
            .map_or(MqttStatus::Off, MqttHandle::status)
    }

    /// The count of power responses in a row while the Response pause is on.
    pub fn response_pause(&self) -> Option<u32> {
        let view = lock_view(self.graph_view.as_ref()?);
        view.pause.paused.then_some(view.pause.count)
    }

    pub fn shell(&self) -> ShellModel {
        ShellModel::build_with(&self.state, self.now_us, self.locale, self.response_pause())
    }
}

const CONNECTING_LIMIT: Duration = Duration::from_secs(2);

/// What the Graphs page and the Settings page showed at the last tick. No daemon event tells
/// about their data: the Graph service writes its view once per second, and the MQTT client
/// changes its state by itself. The tick draws these pages again only when that data changed.
#[derive(Default)]
struct PageClock {
    graphs: Option<GraphView>,
    graphs_poisoned: bool,
    /// The Graph view changed at the last tick.
    graphs_changed: bool,
    mqtt: Option<MqttStatus>,
}

impl PageClock {
    /// Whether the page that shows has something new to draw at this tick.
    fn tick(&mut self, app: &AppModel) -> bool {
        match app.page {
            Page::Graphs => {
                let shown = app.graphs();
                // The editor counts a read of a poisoned view as failed.
                let poisoned = app
                    .graph_view
                    .as_ref()
                    .is_some_and(|view| view.is_poisoned());
                let changed = shown != self.graphs || poisoned != self.graphs_poisoned;
                // One more draw after the last change: the editor reads the node values once
                // per second, so its read of that change can be due at the next tick only.
                let draws = changed
                    || self.graphs_changed
                    || now_us() <= app.graph_timed_until_us.saturating_add(1_000_000);
                self.graphs = shown;
                self.graphs_poisoned = poisoned;
                self.graphs_changed = changed;
                draws
            }
            Page::Settings => {
                let status = app.mqtt_status();
                let changed = self.mqtt.as_ref() != Some(&status);
                self.mqtt = Some(status);
                changed
            }
            _ => {
                *self = Self::default();
                false
            }
        }
    }
}

pub fn now_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_micros() as u64)
}

/// A new Alarm or a down daemon opens the window by itself.
fn needs_attention(event: &DaemonEvent) -> bool {
    match event {
        DaemonEvent::AlarmRaised(alarm) => alarm.severity == Severity::Alarm,
        DaemonEvent::Link(link) => *link == Link::Down,
        _ => false,
    }
}

/// Start the app. In background mode no window opens.
pub fn init(cx: &mut App, mode: StartMode, backend: Backend) -> Entity<AppModel> {
    let Backend {
        mut events,
        commands,
        mut inbox,
        client,
        graphs,
        history,
        runtime,
        language,
        settings,
        dashboards,
    } = backend;
    let locale = language.resolve();
    gpui_component::init(cx);
    crate::shell_view::bind_keys(cx);
    gpui_component::set_locale(locale.code());
    // Closing the window hides it: only "Quit" ends the app.
    cx.set_quit_mode(QuitMode::Explicit);
    crate::tokens::apply_theme(cx);
    let graph_view = graphs.as_ref().and_then(GraphChannel::view);
    let model = cx.new(|_| {
        let mut app = AppModel::new(locale);
        app.settings = settings;
        app.dashboards = dashboards;
        app.graph_view = graph_view;
        app.history = history;
        app
    });

    cx.spawn({
        let model = model.clone();
        let commands = commands.clone();
        async move |cx| {
            loop {
                match events.recv().await {
                    Ok(event) => cx.update(|cx| {
                        model.update(cx, |app, cx| {
                            app.apply(&event);
                            cx.notify();
                        });
                        if needs_attention(&event) {
                            model.update(cx, |app, _| app.page = Page::Overview);
                            show_window(cx, &model, &commands);
                        }
                    }),
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    })
    .detach();

    cx.spawn({
        let model = model.clone();
        let commands = commands.clone();
        async move |cx| {
            while let Some(command) = inbox.recv().await {
                // A Graph command goes to the Graph service and never to the daemon client.
                let command = match &graphs {
                    Some(graphs) => match graphs.route(command) {
                        None => continue,
                        Some(command) => command,
                    },
                    None => command,
                };
                match command {
                    Command::OpenWindow(page) => cx.update(|cx| {
                        if let Some(page) = page {
                            model.update(cx, |app, cx| {
                                app.request_page(page);
                                cx.notify();
                            });
                        }
                        show_window(cx, &model, &commands);
                    }),
                    Command::Quit | Command::Terminate => {
                        // "Quit" with a draft that is not applied shows the window with the
                        // question of the editor. SIGTERM never asks.
                        let asks = command == Command::Quit
                            && cx.update(|cx| {
                                let asks = model.update(cx, |app, cx| {
                                    cx.notify();
                                    app.request_quit()
                                });
                                if asks {
                                    show_window(cx, &model, &commands);
                                }
                                asks
                            });
                        if asks {
                            continue;
                        }
                        // The service writes its state and cancels a countdown first. A service
                        // that does not answer holds the quit for QUIT_WAIT at most.
                        if let Some(graphs) = graphs.clone() {
                            let written = cx
                                .background_executor()
                                .spawn(async move { graphs.stop(QUIT_WAIT) })
                                .await;
                            if !written {
                                eprintln!("nicecooling: the Graph service did not write its state");
                            }
                        }
                        cx.update(|cx| {
                            model.update(cx, |app, _| {
                                if let Some(error) = app.dashboards.write_at_quit() {
                                    eprintln!(
                                        "nicecooling: the Dashboards are not stored: {error}"
                                    );
                                }
                            });
                            cx.quit();
                        });
                    }
                    daemon_command => {
                        let Some(client) = client.clone() else {
                            continue;
                        };
                        let key = daemon_command.feedback_key();
                        if let Some(key) = &key {
                            cx.update(|cx| {
                                model.update(cx, |app, cx| {
                                    app.feedback.set(key.clone(), WriteOutcome::Pending);
                                    cx.notify();
                                });
                            });
                        }
                        // Each write has its own task: a polkit prompt can last, and the
                        // next command (a poweroff cancel) must not wait for it.
                        let task = runtime.spawn(async move {
                            let result = daemon_command.run_on_daemon(&client).await;
                            if let Err(error) = &result {
                                eprintln!("nicecooling: {daemon_command:?}: {error}");
                            }
                            // A Leakshield write changes what the screens show: read it again.
                            let device = match daemon_command.leakshield() {
                                Some(id) => Some((id.to_owned(), client.leakshield_data(id).await)),
                                None => None,
                            };
                            let refresh = daemon_command.refresh(&client).await;
                            (result, device, refresh)
                        });
                        let model = model.clone();
                        cx.spawn(async move |cx| {
                            let (result, device, refresh) = match task.await {
                                Ok((result, device, refresh)) => (Ok(result), device, refresh),
                                Err(error) => (Err(error), None, None),
                            };
                            if let Some(event) = refresh {
                                cx.update(|cx| {
                                    model.update(cx, |app, cx| {
                                        app.state.apply(&event);
                                        cx.notify();
                                    });
                                });
                            }
                            if let Some((id, data)) = device
                                && !data.fields.is_empty()
                            {
                                cx.update(|cx| {
                                    model.update(cx, |app, cx| {
                                        app.state.snapshot.leakshield_data.insert(id, data);
                                        cx.notify();
                                    });
                                });
                            }
                            let Some(key) = key else { return };
                            let outcome = match result {
                                Ok(Ok(_)) => WriteOutcome::Applied { at_us: now_us() },
                                Ok(Err(error)) => WriteOutcome::from_error(&error),
                                Err(error) => WriteOutcome::Refused {
                                    error: error.to_string(),
                                },
                            };
                            cx.update(|cx| {
                                model.update(cx, |app, cx| {
                                    app.feedback.set(key, outcome);
                                    cx.notify();
                                });
                            });
                        })
                        .detach();
                    }
                }
            }
        }
    })
    .detach();

    // One tick per second: the countdown shows live, and "Connecting" ends after 2 s. The
    // Graphs page and the Settings page draw again when the tick finds new data for them.
    cx.spawn({
        let model = model.clone();
        async move |cx| {
            let mut clock = PageClock::default();
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                cx.update(|cx| {
                    model.update(cx, |app, cx| {
                        let page_changed = clock.tick(app);
                        let error = app.history.as_ref().and_then(HistoryHandle::store_error);
                        if error != app.history_error {
                            app.history_error = error;
                            app.history_changes += 1;
                            cx.notify();
                        }
                        if app.dashboards.write_if_marked() {
                            cx.notify();
                        }
                        if app.connecting_expired() {
                            app.state.apply(&DaemonEvent::Link(Link::Offline));
                            cx.notify();
                        } else if app.state.next_poweroff().is_some()
                            || app.state.snapshot.dwell_until_us != 0
                            || app.graph_countdown().is_some()
                            || page_changed
                        {
                            app.now_us = now_us();
                            cx.notify();
                        }
                    });
                });
            }
        }
    })
    .detach();

    if mode == StartMode::Normal {
        show_window(cx, &model, &commands);
    }
    model
}

/// Open the window, or bring the open one to the front.
pub fn show_window(cx: &mut App, model: &Entity<AppModel>, commands: &UnboundedSender<Command>) {
    if let Some(handle) = cx.windows().first().copied() {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
        return;
    }
    // The header bar of the shell is the title bar of the window. These options leave the
    // decorations to the platform: a compositor that draws its own title bar adds it above.
    let mut options = gpui_component::TitleBar::window_options();
    // The desktop finds the entry and the icon of a window through its app id.
    options.app_id = Some(APP_ID.to_owned());
    if let Some(titlebar) = options.titlebar.as_mut() {
        titlebar.title = Some("NiceCooling".into());
    }
    let model = model.clone();
    let commands = commands.clone();
    let opened = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| ShellView::new(model, commands, window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    if let Err(error) = opened {
        eprintln!("nicecooling: cannot open the window: {error}");
    }
    cx.activate(true);
}
