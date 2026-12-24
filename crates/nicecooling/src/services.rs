//! The threads that follow the daemon events outside the window: the tray icon, the desktop
//! notifications and the history writer. Each one owns a copy of the app state.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use nicecooling_core::clock::{SystemClock, SystemWallClock};
use nicecooling_core::rules::proc_scan::ProcFs;

use crate::app::now_us;
use crate::app_settings::{AppSettings, settings_path};
use crate::command::Command;
use crate::daemon_client::DaemonClient;
use crate::graphs::channel::{GraphChannel, Input, Inputs};
use crate::graphs::kinds::{KindRunner, SmtpSource};
use crate::graphs::power::LogindPower;
use crate::graphs::secrets::Secrets;
use crate::graphs::service::{Env, GraphService, NoLink, NoPower, PowerCall, SensorLink};
use crate::graphs::session::AlwaysActive;
use crate::graphs::store::{GraphPaths, GraphStore};
use crate::graphs::values::{ActiveSession, DaemonCalls, DaemonLink, LogindSession};
use crate::graphs::view::{SharedView, lock_view};
use crate::history::HistoryDb;
use crate::history::prefs::HistoryPrefs;
use crate::history::prune::Clock;
use crate::history::request::HistoryRequests;
use crate::history::service::{HistoryService, StepInput};
use crate::i18n::Locale;
use crate::model::{AppState, DaemonEvent};
use crate::mqtt::client::{MqttConfig, MqttHandle, ResponseEnd};
use crate::mqtt::publish::{Publisher, ResponseDone, ResponseSender};
use crate::notify::{Notifier, NotifyPrefs, Plan, plan};
use crate::smtp::send::SmtpAccount;
use crate::tray::{Tray, TrayView};

/// What `next_event` gives. The thread does its timed work after `Event`, `Wait` and `Lost`: the
/// countdown of the tray and the flush of the history.
#[derive(Clone, Debug)]
pub enum NextEvent {
    Event(DaemonEvent),
    /// One second passed without an event.
    Wait,
    /// The channel dropped its oldest events. Newer ones still wait behind this result.
    Lost,
    Closed,
}

/// Wait for the next event, one second at most.
pub fn next_event(
    runtime: &tokio::runtime::Runtime,
    events: &mut broadcast::Receiver<DaemonEvent>,
) -> NextEvent {
    // The timer is made inside the runtime: it needs the time driver.
    let wait = runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(1), events.recv()).await });
    match wait {
        Err(_) => NextEvent::Wait,
        Ok(Ok(event)) => NextEvent::Event(event),
        Ok(Err(RecvError::Lagged(_))) => NextEvent::Lost,
        Ok(Err(RecvError::Closed)) => NextEvent::Closed,
    }
}

fn small_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a current-thread runtime")
}

/// How long the app waits for a StatusNotifier host before it opens the window. At login the
/// host of the desktop starts some seconds after the app.
pub const TRAY_HOST_GRACE: Duration = Duration::from_secs(30);

/// True when the window must open because no tray host came: once, after the grace time.
pub fn opens_window_without_host(host_online: bool, waited: Duration, opened: bool) -> bool {
    !host_online && !opened && waited >= TRAY_HOST_GRACE
}

/// The tray icon. No StatusNotifier host after the grace time: the window opens, so the user
/// has a way in.
pub fn spawn_tray(
    mut events: broadcast::Receiver<DaemonEvent>,
    commands: UnboundedSender<Command>,
    locale: Locale,
    visible: Arc<AtomicBool>,
    graphs: SharedView,
) {
    thread::spawn(move || {
        let runtime = small_runtime();
        let mut state = AppState::default();
        let build = |state: &AppState| {
            let countdown = lock_view(&graphs).countdown.clone();
            TrayView::build(state, now_us(), locale)
                .with_graph_countdown(countdown.as_ref(), locale)
        };
        let view = build(&state);
        let tray = match Tray::spawn(commands.clone(), view.clone()) {
            Ok(tray) => tray,
            Err(error) => {
                eprintln!("nicecooling: no tray icon: {error}");
                visible.store(false, Ordering::Relaxed);
                let _ = commands.send(Command::OpenWindow(None));
                return;
            }
        };
        let mut shown = view;
        let started = Instant::now();
        let mut opened = false;
        loop {
            match next_event(&runtime, &mut events) {
                NextEvent::Event(event) => state.apply(&event),
                NextEvent::Wait | NextEvent::Lost => {}
                NextEvent::Closed => break,
            }
            let host_online = tray.host_online();
            visible.store(host_online, Ordering::Relaxed);
            if opens_window_without_host(host_online, started.elapsed(), opened) {
                opened = true;
                let _ = commands.send(Command::OpenWindow(None));
            }
            let view = build(&state);
            if view != shown {
                tray.update(view.clone());
                shown = view;
            }
        }
        tray.shutdown();
    });
}

/// The desktop notifications.
///
/// `requests` carries the notifications of the other services, the Graph service among them:
/// this thread owns the connection to the notification server.
pub fn spawn_notifications(
    mut events: broadcast::Receiver<DaemonEvent>,
    mut requests: UnboundedReceiver<Plan>,
    commands: UnboundedSender<Command>,
    locale: Locale,
    prefs: Arc<Mutex<NotifyPrefs>>,
) {
    enum Wake {
        Event(Result<DaemonEvent, RecvError>),
        Request(Option<Plan>),
    }
    thread::spawn(move || {
        let runtime = small_runtime();
        let mut state = AppState::default();
        let mut notifier = Notifier::new(commands);
        let mut requests_open = true;
        loop {
            let wake = runtime.block_on(async {
                tokio::select! {
                    event = events.recv() => Wake::Event(event),
                    request = requests.recv(), if requests_open => Wake::Request(request),
                }
            });
            let steps = match wake {
                Wake::Request(Some(step)) => vec![step],
                // Every sender is gone. The events go on.
                Wake::Request(None) => {
                    requests_open = false;
                    continue;
                }
                Wake::Event(Ok(event)) => {
                    state.apply(&event);
                    // The first read after a start holds the Alarms that were active before.
                    // They arrive as a snapshot, not as an event, so they stay quiet.
                    let current = prefs
                        .lock()
                        .map_or_else(|poisoned| *poisoned.into_inner(), |p| *p);
                    plan(&event, &state, now_us(), locale, current)
                }
                Wake::Event(Err(RecvError::Lagged(_))) => continue,
                Wake::Event(Err(RecvError::Closed)) => break,
            };
            for step in steps {
                if let Err(error) = notifier.apply(step) {
                    eprintln!("nicecooling: notification: {error:?}");
                }
            }
        }
    });
}

/// The history store. A database that does not open records nothing, and the thread answers each
/// request with the error.
pub fn spawn_history(
    mut events: broadcast::Receiver<DaemonEvent>,
    path: PathBuf,
    prefs: Arc<Mutex<HistoryPrefs>>,
    requests: HistoryRequests,
) {
    thread::spawn(move || {
        let open = HistoryDb::open(&path);
        if let Err(error) = &open {
            eprintln!("nicecooling: history database {}: {error}", path.display());
        }
        let runtime = small_runtime();
        let mut service = HistoryService::new(open, prefs, requests);
        let started = Instant::now();
        loop {
            let next = next_event(&runtime, &mut events);
            let input = match &next {
                NextEvent::Event(event) => StepInput::Event(event),
                NextEvent::Wait => StepInput::NoEvent,
                NextEvent::Lost => StepInput::Lost,
                NextEvent::Closed => break,
            };
            let clock = Clock {
                unix_s: unix_s(),
                monotonic_s: started.elapsed().as_secs() as i64,
            };
            service.step(input, clock);
            if events.is_empty() {
                service.channel_empty();
            }
        }
    });
}

/// The clock, in Unix seconds.
fn unix_s() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// SIGTERM, the end of the session, ends the app as "Quit" does, and asks nothing: it sends
/// `Command::Terminate`. The handler is in place when the function returns.
pub fn spawn_sigterm(
    runtime: &tokio::runtime::Handle,
    commands: UnboundedSender<Command>,
) -> std::io::Result<()> {
    let _guard = runtime.enter();
    let mut signal = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    runtime.spawn(async move {
        while signal.recv().await.is_some() {
            let _ = commands.send(Command::Terminate);
        }
    });
    Ok(())
}

/// The Graph service on its own thread. It follows the daemon events, takes the commands of the
/// channel, and ends at the stop message of the channel or when the events end.
pub fn spawn_service(
    mut service: GraphService,
    mut events: broadcast::Receiver<DaemonEvent>,
    mut inputs: Inputs,
) {
    enum Wake {
        Event(Result<DaemonEvent, RecvError>),
        Input(Option<Input>),
        Timer,
    }
    thread::spawn(move || {
        // A panic outside the evaluation of a Graph (the store, the link, the channel) ends the
        // service. The view and a notification say so. The thread ends, so the channel closes and
        // a stop of the app learns that nobody wrote the state.
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let runtime = small_runtime();
            let signal = inputs.stop_signal();
            service.follow_stop(signal.clone());
            let mut stop = None;
            loop {
                // The app stops: the stop message is the one input that the service still reads.
                // An event, a command or an answer of the daemon that came first does not delay it.
                if signal.is_set() {
                    stop = runtime.block_on(inputs.stop_message());
                    break;
                }
                let wait = service.until_next_wake();
                let wake = runtime.block_on(async {
                    // The stop message wins when it is due together with an event or the end of a
                    // countdown: after the stop, the service makes no power call.
                    tokio::select! {
                        biased;
                        input = inputs.recv() => Wake::Input(input),
                        event = events.recv() => Wake::Event(event),
                        () = tokio::time::sleep(wait) => Wake::Timer,
                    }
                });
                match wake {
                    Wake::Event(Ok(event)) => service.apply_event(&event),
                    Wake::Event(Err(RecvError::Closed)) | Wake::Input(None) => break,
                    Wake::Event(Err(RecvError::Lagged(_))) | Wake::Timer => {}
                    Wake::Input(Some(Input::Command(command))) => service.handle(command),
                    Wake::Input(Some(Input::Answer(answer))) => service.answer(answer),
                    Wake::Input(Some(Input::Stop(done))) => {
                        stop = Some(done);
                        break;
                    }
                }
                service.poll();
            }
            service.stop();
            if let Some(done) = stop {
                let _ = done.send(());
            }
        }));
        if let Err(payload) = run {
            service.fail(&panic_text(&*payload));
        }
    });
}

/// The message of a panic.
fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".to_owned())
}

/// What the Graph service takes from the system bus: the link to the daemon, and the session of the
/// app and the power calls of logind.
pub struct GraphSystem {
    pub link: Box<dyn SensorLink>,
    pub session: Box<dyn ActiveSession>,
    pub power: Box<dyn PowerCall>,
}

/// The link of the Graph service to the daemon and to logind, on the system bus. Without a system
/// bus the link sends nothing, the session counts as active and a power call fails.
pub fn graph_system(
    system: Option<(DaemonClient, zbus::Connection)>,
    runtime: &tokio::runtime::Handle,
    view: SharedView,
) -> GraphSystem {
    let Some((client, conn)) = system else {
        return GraphSystem {
            link: Box::new(NoLink),
            session: Box::new(AlwaysActive),
            power: Box::new(NoPower),
        };
    };
    let session = LogindSession::spawn(conn.clone(), runtime);
    GraphSystem {
        link: Box::new(DaemonLink::new(
            DaemonCalls::new(client, runtime.clone()),
            Box::new(session.clone()),
            Box::new(SystemClock::new()),
            view,
        )),
        session: Box::new(session),
        power: Box::new(LogindPower::new(conn, runtime.clone())),
    }
}

/// What the Graph service takes for the e-mail and the MQTT message responses: the runtime for
/// the send tasks, and the channels of `MqttService`.
pub struct GraphNetwork {
    pub runtime: tokio::runtime::Handle,
    pub responses: ResponseSender,
    pub done: UnboundedReceiver<ResponseDone>,
}

/// The SMTP account of the e-mail responses: the table `[smtp]` of `settings.toml` and the password
/// of `secrets.toml`. Each call reads both files again, so a change in the settings holds at the
/// next send.
pub fn smtp_source(settings: PathBuf, secrets: PathBuf) -> SmtpSource {
    Arc::new(move || {
        SmtpAccount::new(
            AppSettings::load(&settings).smtp,
            Secrets::open(&secrets).smtp,
        )
    })
}

/// The Graph service with the real clock and the real `/proc`. It returns the channel of its
/// commands.
pub fn spawn_graphs(
    events: broadcast::Receiver<DaemonEvent>,
    paths: GraphPaths,
    notify: UnboundedSender<Plan>,
    locale: Locale,
    view: SharedView,
    system: GraphSystem,
    network: GraphNetwork,
) -> GraphChannel {
    let (channel, inputs) = GraphChannel::new();
    let channel = channel.with_view(view.clone());
    let smtp = smtp_source(settings_path(), paths.secrets.clone());
    let runner = KindRunner::new(notify.clone())
        .with_email(network.runtime, smtp)
        .with_mqtt(network.responses, network.done);
    let service = GraphService::new(
        GraphStore::open(paths),
        Env {
            clock: Box::new(SystemClock::new()),
            link: system.link,
            scan: Box::new(ProcFs::new("/proc")),
            power: system.power,
            notify,
            locale,
            view,
        },
    )
    .with_session(system.session)
    .with_runner(Box::new(runner))
    .with_answers(channel.answers());
    spawn_service(service, events, inputs);
    channel
}

/// The MQTT client: one task on the multi-thread runtime of the app. `None` leaves MQTT off, as an
/// empty host does. The caller sends messages through the handle and reads the end of each
/// response message from the receiver, so a broker that is down or slow never blocks the caller.
pub fn spawn_mqtt_client(
    runtime: &tokio::runtime::Handle,
    config: Option<MqttConfig>,
) -> (MqttHandle, UnboundedReceiver<ResponseEnd>) {
    let (client, ends) = MqttHandle::spawn(runtime);
    client.configure(config);
    (client, ends)
}

/// The MQTT client and the publisher of the sensor values, the Alarm events and the MQTT message
/// response. The Graph service takes `responses` and `done` for its MQTT message response.
pub struct MqttService {
    pub client: MqttHandle,
    /// Send a `ResponseRequest` here.
    pub responses: ResponseSender,
    /// The outcome of each `ResponseRequest`.
    pub done: UnboundedReceiver<ResponseDone>,
}

/// Start the MQTT client and the publisher on `runtime`. `hidden` holds the sensors that the
/// user hid on the Sensors screen: the publisher sends none of them.
pub fn spawn_mqtt(
    runtime: &tokio::runtime::Handle,
    events: broadcast::Receiver<DaemonEvent>,
    config: Option<MqttConfig>,
    hidden: Arc<Mutex<BTreeSet<String>>>,
) -> MqttService {
    let (client, ends) = spawn_mqtt_client(runtime, config);
    let publisher = Publisher::new(client.clone(), hidden, Arc::new(SystemWallClock));
    let (responses, done) = publisher.spawn(runtime, ends, events);
    MqttService {
        client,
        responses,
        done,
    }
}

/// `$XDG_DATA_HOME/nicecooling/history.db`.
pub fn history_path() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("nicecooling/history.db")
}
