//! A hwmon chip that loads after the daemon started (`asus_ec_sensors` can) feeds its Inputs
//! without a restart. A chip with Channels restarts the daemon under the conditions of design D3.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nicecooling_core::clock::{Clock, SimClock};
use nicecooling_core::tick::percent_to_raw;
use nicecooling_hwmon::fake::FakeSysfs;
use nicecooling_protocol::sim::SimDevice;
use nicecoolingd::daemon::{self, Daemon, Options, Paths, RunEnd};
use nicecoolingd::leakshield::DeviceIo;
use nicecoolingd::leakshield::fields::FieldValue;
use nicecoolingd::snapshot::{RestoreOutcome, read_snapshot, restore_bios};
use nicecoolingd::state::StateStore;
use nicecoolingd::tick_runner::TokioClock;
use nicecoolingd::watchdog::Notifier;

struct NoWatchdog;

impl Notifier for NoWatchdog {
    fn ping(&mut self) {}
}

const PROFILE: &str = r#"{
  "schema_version": 1, "id": "profile_default", "name": "Default",
  "channels": {
    "nct6798_pwm3": {"control": "curve", "input": "asusec_late_temp1",
                     "points": [[20, 20], [80, 100]], "smoothing_s": 0,
                     "step_limit_pct_per_s": 100, "fixed_duty": null}
  },
  "pump_floors": {}, "slot": 1
}"#;

#[tokio::test]
async fn late_chip_feeds_a_curve_without_a_restart() {
    let fake = FakeSysfs::reference_board();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let state = std::env::temp_dir().join(format!("nicecooling-rescan-{}", std::process::id()));
    let _ = fs::remove_dir_all(&state);
    fs::create_dir_all(state.join("profiles/profile_default")).unwrap();
    fs::write(state.join("profiles/profile_default/profile.json"), PROFILE).unwrap();

    let mut options = Options::new(Paths {
        sysfs_root: fake.root().to_owned(),
        state_dir: state.clone(),
        boards_dir: root.join("data/boards"),
        calibration_dir: root.join("data/calibration"),
    });
    options.tick_period = Duration::from_millis(50);
    options.source_period = Duration::from_millis(50);
    options.rescan_period = Duration::from_millis(50);
    options.boot_id = "test-boot".into();
    let mut daemon = daemon::start(&options, Arc::new(TokioClock::new()), NoWatchdog)
        .await
        .unwrap();

    // The Input does not exist yet: the Channel runs at 100%.
    daemon.run(Some(8)).await;
    assert!(
        daemon
            .runner
            .context()
            .warnings
            .is_active("lost-input", "nct6798_pwm3")
    );
    assert!(
        !daemon
            .hub
            .sensor_ids()
            .contains(&"asusec_late_temp1".to_owned())
    );

    fake.add_hwmon(
        20,
        "asusec_late",
        "devices/platform/asus_ec_sensors_late",
        None,
        &[("name", "asusec_late"), ("temp1_input", "50000")],
    );
    daemon.run(Some(30)).await;

    let ctx = daemon.runner.context();
    assert_eq!(ctx.values["asusec_late_temp1"], 50.0);
    assert!(!ctx.warnings.is_active("lost-input", "nct6798_pwm3"));
    // 50 C on the Curve gives 60%.
    let raw = fs::read_to_string(fake.attr_path("nct6798", "pwm3")).unwrap();
    assert_eq!(raw.trim(), percent_to_raw(60.0).to_string());
    assert!(
        daemon
            .hub
            .sensor_ids()
            .contains(&"asusec_late_temp1".to_owned())
    );
    fs::remove_dir_all(state).unwrap();
}

/// A fixed Duty on a Channel of the reference Board and on a Channel of the late chip.
const LATE_CHANNEL_PROFILE: &str = r#"{
  "schema_version": 1, "id": "profile_default", "name": "Default",
  "channels": {
    "nct6798_pwm3": {"control": "fixed", "input": null, "points": [],
                     "smoothing_s": null, "step_limit_pct_per_s": null, "fixed_duty": 50},
    "nct6799_pwm1": {"control": "fixed", "input": null, "points": [],
                     "smoothing_s": null, "step_limit_pct_per_s": null, "fixed_duty": 60}
  },
  "pump_floors": {}, "slot": 1
}"#;

const LATE_DEVICE: &str = "devices/platform/nct6775.672";
const LATE_ATTRS: [(&str, &str); 3] = [("pwm1", "96"), ("pwm1_enable", "5"), ("fan1_input", "900")];

/// The reference Board and a state directory. `nct6799` is the chip that loads late.
struct Late {
    fake: FakeSysfs,
    options: Options,
}

impl Late {
    fn new(name: &str) -> Self {
        let fake = FakeSysfs::reference_board();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let state =
            std::env::temp_dir().join(format!("nicecooling-late-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        fs::create_dir_all(state.join("profiles/profile_default")).unwrap();
        fs::write(
            state.join("profiles/profile_default/profile.json"),
            LATE_CHANNEL_PROFILE,
        )
        .unwrap();
        let mut options = Options::new(Paths {
            sysfs_root: fake.root().to_owned(),
            state_dir: state,
            boards_dir: root.join("data/boards"),
            calibration_dir: root.join("data/calibration"),
        });
        options.tick_period = Duration::from_millis(50);
        options.source_period = Duration::from_millis(50);
        options.rescan_period = Duration::from_millis(50);
        options.boot_id = "test-boot".into();
        Self { fake, options }
    }

    async fn start(&self) -> Daemon {
        self.start_at(Arc::new(TokioClock::new())).await
    }

    async fn start_at(&self, clock: Arc<dyn Clock>) -> Daemon {
        daemon::start(&self.options, clock, NoWatchdog)
            .await
            .unwrap()
    }

    fn load_chip(&self, index: u32) {
        self.fake
            .add_hwmon(index, "nct6799", LATE_DEVICE, Some("nct6775"), &LATE_ATTRS);
    }

    fn write(&self, attribute: &str, value: &str) {
        fs::write(self.fake.attr_path("nct6799", attribute), value).unwrap();
    }

    fn unload_chip(&self, index: u32) {
        let root = self.fake.root();
        fs::remove_file(root.join(format!("class/hwmon/hwmon{index}"))).unwrap();
        fs::remove_dir_all(root.join(LATE_DEVICE)).unwrap();
    }

    fn state(&self) -> &Path {
        &self.options.paths.state_dir
    }

    fn marker(&self) -> PathBuf {
        self.state().join("late-restart.json")
    }

    fn write_marker(&self, boot_id: &str) {
        let text = format!(r#"{{"schema_version":1,"boot_id":"{boot_id}"}}"#);
        fs::write(self.marker(), text).unwrap();
    }

    /// `pwmN` and `pwmN_enable`.
    fn pwm(&self, chip: &str, n: u32) -> (String, String) {
        let read = |name: String| {
            let text = fs::read_to_string(self.fake.attr_path(chip, &name)).unwrap();
            text.trim().to_owned()
        };
        (read(format!("pwm{n}")), read(format!("pwm{n}_enable")))
    }
}

impl Drop for Late {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.state());
    }
}

fn pwm(raw: u8, enable: u32) -> (String, String) {
    (raw.to_string(), enable.to_string())
}

fn is_missing(daemon: &mut Daemon) -> bool {
    let warnings = &daemon.runner.context().warnings;
    warnings.is_active("missing-channel", "nct6799_pwm1")
}

/// `lm_sensors` loads `nct6775` in the second in which the daemon starts. The unit runs
/// `--restore-bios` between the two starts, and another chip is under control all the time.
#[tokio::test]
async fn late_chip_with_channels_restarts_the_daemon_once_and_gets_controlled() {
    let late = Late::new("cycle");
    let mut daemon = late.start().await;
    assert_eq!(daemon.run(Some(5)).await, RunEnd::Limit);
    assert!(is_missing(&mut daemon));
    assert_eq!(late.pwm("nct6798", 3), pwm(percent_to_raw(50.0), 1));

    late.load_chip(21);
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
    // This start has no BIOS snapshot of the Channel, so it writes nothing.
    assert_eq!(late.pwm("nct6799", 1), pwm(96, 5));
    let marker = fs::read_to_string(late.marker()).unwrap();
    assert!(marker.contains("\"test-boot\""), "{marker}");
    daemon.hub.flush_now();
    drop(daemon);

    let outcome = restore_bios(&late.options.paths).unwrap();
    assert!(matches!(outcome, RestoreOutcome::Restored(r) if r.matched));
    assert_eq!(late.pwm("nct6798", 3), pwm(96, 5));

    let mut daemon = late.start().await;
    assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
    assert!(!is_missing(&mut daemon));
    assert_eq!(late.pwm("nct6798", 3), pwm(percent_to_raw(50.0), 1));
    assert_eq!(late.pwm("nct6799", 1), pwm(percent_to_raw(60.0), 1));
    // Both entries hold the state of the BIOS, not the one of the first run.
    let snapshot = read_snapshot(&StateStore::new(late.state())).unwrap();
    for (chip, n) in [("nct6798", 3), ("nct6799", 1)] {
        let chip = snapshot.chips.iter().find(|c| c.hwmon_name == chip);
        let channel = chip.unwrap().channels.iter().find(|c| c.channel == n);
        let attributes = &channel.unwrap().attributes;
        assert!(attributes.contains(&(format!("pwm{n}"), "96".into())));
        assert!(attributes.contains(&(format!("pwm{n}_enable"), "5".into())));
    }
}

/// A reload of the driver. The chip keeps its registers, so the Channel comes back in manual mode
/// at the last Duty of the daemon, at the same hwmon index or at another one.
#[tokio::test]
async fn a_controlled_channel_stays_under_control_after_a_driver_reload() {
    for index in [21, 22] {
        let late = Late::new(&format!("reload-{index}"));
        late.load_chip(21);
        let mut daemon = late.start().await;
        let controlled = pwm(percent_to_raw(60.0), 1);
        assert_eq!(daemon.run(Some(5)).await, RunEnd::Limit);
        assert_eq!(late.pwm("nct6799", 1), controlled);

        late.unload_chip(21);
        assert_eq!(daemon.run(Some(10)).await, RunEnd::Limit);
        assert!(is_missing(&mut daemon));
        late.load_chip(index);
        late.write("pwm1", &controlled.0);
        late.write("pwm1_enable", &controlled.1);
        fs::remove_file(late.fake.attr_path("nct6799", "fan1_input")).unwrap();
        let chip = late.fake.attr_path("nct6799", "pwm1");
        fs::write(chip.with_file_name("fan1_input"), "1234").unwrap();
        assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit, "no restart");
        assert!(!late.marker().exists());
        assert!(!is_missing(&mut daemon));
        assert_eq!(late.pwm("nct6799", 1), controlled);
        let values = &daemon.runner.context().values;
        assert_eq!(values.get("nct6799_fan1"), Some(&1234.0), "the tachometer");

        // The daemon still drives the Channel: it corrects a mode that something else sets. The
        // reconcile stage waits 2 s after its last write.
        late.write("pwm1", "10");
        late.write("pwm1_enable", "5");
        assert_eq!(daemon.run(Some(60)).await, RunEnd::Limit);
        assert_eq!(late.pwm("nct6799", 1), controlled);

        drop(daemon);
        let outcome = restore_bios(&late.options.paths).unwrap();
        assert!(matches!(outcome, RestoreOutcome::Restored(r) if r.matched));
        assert_eq!(late.pwm("nct6799", 1), pwm(96, 5));
    }
}

#[tokio::test]
async fn late_channel_restarts_the_daemon_only_in_the_first_2_minutes() {
    for (seconds, end) in [(120, RunEnd::LateChannels), (121, RunEnd::Limit)] {
        let late = Late::new(&format!("window-{seconds}"));
        let clock = SimClock::default();
        clock.advance(Duration::from_secs(1000));
        let mut daemon = late.start_at(Arc::new(clock.clone())).await;
        clock.advance(Duration::from_secs(seconds));
        late.load_chip(21);
        assert_eq!(daemon.run(Some(20)).await, end, "{seconds} s");
        assert_eq!(late.marker().exists(), end == RunEnd::LateChannels);
    }
}

#[tokio::test]
async fn late_channel_restarts_the_daemon_once_in_a_boot() {
    let late = Late::new("marker");
    late.write_marker("test-boot");
    let mut daemon = late.start().await;
    late.load_chip(21);
    assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
    assert!(is_missing(&mut daemon));

    // The marker of another boot does not count.
    late.write_marker("other-boot");
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
}

#[tokio::test]
async fn late_channel_does_not_restart_a_daemon_that_cannot_write_the_marker() {
    let late = Late::new("no-marker");
    let mut daemon = late.start().await;
    // The atomic write cannot create its temporary file.
    let blocked = late.state().join("late-restart.json.tmp");
    fs::create_dir(&blocked).unwrap();
    late.load_chip(21);
    assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
    fs::remove_dir(blocked).unwrap();
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
}

fn with_leakshield(late: &mut Late) -> SimDevice {
    let sim = SimDevice::fw1022();
    let io = DeviceIo::new(Arc::new(sim.clone()), Arc::new(sim.clone()));
    late.options.leakshields = vec![io];
    sim
}

#[tokio::test]
async fn late_channel_waits_for_the_end_of_an_alarm() {
    let mut late = Late::new("alarm");
    let sim = with_leakshield(&mut late);
    // Bit 8: the device pump stalls. The daemon has one event for the faults of the device.
    sim.edit_report1(|r| r.alarm_bits = 1 << 8);
    let mut daemon = late.start().await;
    late.load_chip(21);
    assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
    let rows = daemon.hub.alarm_rows();
    let row = rows.iter().find(|r| r.event == "leakshield.system-alarm");
    assert_eq!(row.unwrap().severity, "alarm");
    assert!(!late.marker().exists());

    sim.edit_report1(|r| r.alarm_bits = 0);
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
}

#[tokio::test]
async fn late_channel_waits_for_the_end_of_a_poweroff_countdown_of_a_warning() {
    const EVENT: &str = "leakshield.fill-level-low-warning";
    let mut late = Late::new("countdown");
    let sim = with_leakshield(&mut late);
    sim.edit_report1(|r| r.alarm_bits = 1);
    let mut daemon = late.start().await;
    daemon
        .hub
        .set_alarm_response(EVENT, "", "poweroff", 60)
        .unwrap();
    late.load_chip(21);
    assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
    let rows = daemon.hub.alarm_rows();
    let row = rows.iter().find(|r| r.event == EVENT).unwrap();
    assert_eq!(row.severity, "warning");
    assert!(row.poweroff_at_us > 0);

    // The user cancels it. The Warning stays, and it does not hold the restart.
    daemon.hub.cancel_poweroff(&row.instance).unwrap();
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
}

async fn write_field(daemon: &Daemon) {
    let device = daemon.fleet.all()[0].clone();
    let values = vec![("display_page_time".to_owned(), FieldValue::Number(11.0))];
    device.set_fields(values).await.unwrap();
}

#[tokio::test]
async fn late_channel_waits_for_the_save_settings_command() {
    let mut late = Late::new("save");
    let sim = with_leakshield(&mut late);
    late.options.save_settings_delay = Duration::from_secs(2);
    let mut daemon = late.start().await;
    write_field(&daemon).await;
    late.load_chip(21);
    assert_eq!(daemon.run(Some(10)).await, RunEnd::Limit);
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
    assert!(sim.commands().iter().any(|c| c.command == 2));
}

/// A stop: the device gets the command 4 s after the write, and the control goes on until then.
#[tokio::test(start_paused = true)]
async fn a_stop_waits_for_the_save_settings_command() {
    let mut late = Late::new("stop");
    let sim = with_leakshield(&mut late);
    late.options.save_settings_delay = Duration::from_secs(4);
    let mut daemon = late.start().await;
    daemon.run(Some(5)).await;
    let saved = || sim.commands().iter().any(|c| c.command == 2);

    let started = tokio::time::Instant::now();
    daemon.finish_writes().await;
    assert_eq!(started.elapsed(), Duration::ZERO, "no write waits");

    write_field(&daemon).await;
    assert!(!saved());
    let before = daemon.runner.context().now;
    // `main` calls `serve` with the signals as the stop.
    assert_eq!(daemon.serve(async {}).await, RunEnd::Stopped);
    assert!(saved());
    assert!(daemon.runner.context().now - before >= Duration::from_secs(3));
}

#[tokio::test(start_paused = true)]
async fn a_stop_does_not_wait_for_a_leakshield_without_end() {
    let mut late = Late::new("stop-limit");
    with_leakshield(&mut late);
    late.options.save_settings_delay = Duration::from_secs(3600);
    let mut daemon = late.start().await;
    write_field(&daemon).await;
    let started = tokio::time::Instant::now();
    daemon.finish_writes().await;
    assert_eq!(started.elapsed().as_secs(), 8);
}

/// logind stops the daemon for the poweroff that an Alarm called. A leak must not wait for the
/// save-settings command.
#[tokio::test(start_paused = true)]
async fn a_stop_does_not_delay_a_poweroff_that_an_alarm_called() {
    const EVENT: &str = "leakshield.fill-level-low-warning";
    // The countdown ends before the stop, then during it.
    for (delay_s, waits) in [(1, 0), (4, 2)] {
        let mut late = Late::new(&format!("stop-poweroff-{delay_s}"));
        let sim = with_leakshield(&mut late);
        late.options.save_settings_delay = Duration::from_secs(6);
        sim.edit_report1(|r| r.alarm_bits = 1);
        let mut daemon = late.start().await;
        daemon
            .hub
            .set_alarm_response(EVENT, "", "poweroff", delay_s)
            .unwrap();
        daemon.run(Some(40)).await;
        write_field(&daemon).await;
        let started = tokio::time::Instant::now();
        daemon.finish_writes().await;
        assert_eq!(
            started.elapsed().as_secs(),
            waits,
            "a countdown of {delay_s} s"
        );
    }
}

#[tokio::test]
async fn a_late_channel_that_the_snapshot_cannot_hold_does_not_restart_the_daemon() {
    let late = Late::new("no-snapshot");
    let mut daemon = late.start().await;
    late.load_chip(21);
    let enable = late.fake.attr_path("nct6799", "pwm1_enable");
    fs::set_permissions(&enable, fs::Permissions::from_mode(0o444)).unwrap();
    assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
    assert!(is_missing(&mut daemon));
    assert!(!late.marker().exists());

    fs::set_permissions(&enable, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
}

const UNIT: &str = include_str!("../../../packaging/nicecoolingd.service");

fn unit_value(key: &str) -> &'static str {
    let line = UNIT.lines().find_map(|l| l.strip_prefix(key));
    line.and_then(|l| l.strip_prefix('=')).unwrap()
}

#[test]
fn the_unit_restarts_the_daemon_on_its_exit_status() {
    let status = daemon::EXIT_RESTART.to_string();
    assert_eq!(unit_value("RestartForceExitStatus"), status);
    assert_eq!(unit_value("SuccessExitStatus"), status);
}

/// Fedora names the unit `lm_sensors.service`, Debian and Ubuntu `lm-sensors.service`.
#[test]
fn the_unit_starts_after_lm_sensors_of_each_distribution() {
    let after: Vec<_> = unit_value("After").split_whitespace().collect();
    assert_eq!(after, ["lm_sensors.service", "lm-sensors.service"]);
}

/// The daemon as a process: a device error that stays gives one journal line, and a late chip
/// ends the process with the exit status of the unit. The rescan runs 10 s after the start.
#[test]
fn the_process_reports_an_error_once_and_exits_with_the_restart_status() {
    let late = Late::new("process");
    let paths = &late.options.paths;
    let mut child = Command::new(env!("CARGO_BIN_EXE_nicecoolingd"))
        .arg("--no-leakshield")
        .arg("--sysfs-root")
        .arg(&paths.sysfs_root)
        .arg("--proc-root")
        .arg(late.state())
        .arg("--state-dir")
        .arg(&paths.state_dir)
        .arg("--boards-dir")
        .arg(&paths.boards_dir)
        .arg("--calibration-dir")
        .arg(&paths.calibration_dir)
        .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !late.state().join("lease.json").exists() {
        assert!(Instant::now() < deadline, "no control write");
        std::thread::sleep(Duration::from_millis(50));
    }
    // From now on each tick finds the Channel in the wrong mode and cannot correct it.
    let enable = late.fake.attr_path("nct6798", "pwm3_enable");
    fs::write(&enable, "5\n").unwrap();
    fs::set_permissions(&enable, fs::Permissions::from_mode(0o444)).unwrap();
    late.load_chip(21);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            child.kill().unwrap();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().unwrap();
    let journal = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        output.status.code(),
        Some(daemon::EXIT_RESTART.into()),
        "{journal}"
    );
    assert_eq!(
        journal.matches("nct6798_pwm3: write failed").count(),
        1,
        "{journal}"
    );
    assert_eq!(
        journal
            .matches("warning missing-channel nct6799_pwm1")
            .count(),
        1,
        "{journal}"
    );
}
