//! A hwmon chip that loads after the daemon started (`asus_ec_sensors` can) feeds its Inputs
//! without a restart. A chip with Channels restarts the daemon under the conditions of design D8.

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use nicecooling_core::clock::{Clock, SimClock};
use nicecooling_core::tick::percent_to_raw;
use nicecooling_hwmon::fake::FakeSysfs;
use nicecooling_protocol::sim::SimDevice;
use nicecoolingd::alarms::logind::ZbusLogin1;
use nicecoolingd::daemon::{self, Daemon, Options, Paths, RunEnd};
use nicecoolingd::dbus::alarms::run_effects;
use nicecoolingd::dbus::hub::TickReport;
use nicecoolingd::leakshield::DeviceIo;
use nicecoolingd::leakshield::fields::FieldValue;
use nicecoolingd::snapshot::{RestoreOutcome, read_snapshot, restore_bios};
use nicecoolingd::state::StateStore;
use nicecoolingd::tick_runner::TokioClock;
use nicecoolingd::watchdog::Notifier;
use support::PrivateBus;
use support::logind_mock::Login1Handles;
use tokio::sync::mpsc;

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

/// Channel 6 of the reference Board is the pump.
const PUMP_LOOP: &str = r#"{
  "schema_version": 1,
  "loops": [{"id": "loop_1", "name": "Main loop", "pump_channels": ["nct6798_pwm6"],
             "flow_sensor": null, "calibration_table": null,
             "water_temperature": null, "leakshield": null, "pump_floor": 40}]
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
        self.load_chip_at(index, LATE_DEVICE);
    }

    fn load_chip_at(&self, index: u32, device: &str) {
        self.fake
            .add_hwmon(index, "nct6799", device, Some("nct6775"), &LATE_ATTRS);
    }

    /// A reload of the driver: the chip keeps manual mode and the Duty `raw`.
    fn move_chip(&self, from: u32, to: u32, raw: u8) {
        self.unload_chip(from);
        self.load_chip(to);
        self.write("pwm1", &raw.to_string());
        self.write("pwm1_enable", "1");
    }

    fn write(&self, attribute: &str, value: &str) {
        fs::write(self.fake.attr_path("nct6799", attribute), value).unwrap();
    }

    fn set_mode(&self, attribute: &str, mode: u32) {
        let path = self.fake.attr_path("nct6799", attribute);
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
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

/// A USB fan controller enumerates again: the same name at another device path. Its value can be a
/// Duty of the daemon, so no start takes it as the BIOS state until the user follows the journal
/// line.
#[tokio::test]
async fn a_chip_that_replaces_a_controlled_one_needs_the_steps_of_the_journal_line() {
    const NEW_DEVICE: &str = "devices/platform/nct6775.688";
    let late = Late::new("replaced");
    late.load_chip(21);
    let mut daemon = late.start().await;
    daemon.run(Some(5)).await;
    late.unload_chip(21);
    late.load_chip_at(22, NEW_DEVICE);
    late.write("pwm1", "77");
    late.write("pwm1_enable", "1");
    assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
    assert!(!late.marker().exists());
    assert!(is_missing(&mut daemon));
    assert_eq!(late.pwm("nct6799", 1), pwm(77, 1));
    drop(daemon);

    // The restore does not find the old chip, so the lease stays and the next start refuses too.
    restore_bios(&late.options.paths).unwrap();
    let lease = late.state().join("lease.json");
    assert!(lease.exists());
    let child = spawn_process(&late);
    let (_, journal) = journal_of(child, Duration::ZERO);
    let line = journal
        .lines()
        .find(|l| l.contains("it can be the chip that was at"))
        .unwrap_or_else(|| panic!("{journal}"));
    assert!(line.contains("_pwm1: "), "{line}");
    assert!(line.contains("remove power from the controller"), "{line}");
    assert!(
        line.contains(&format!("delete {}", lease.display())),
        "{line}"
    );
    assert_eq!(late.pwm("nct6799", 1), pwm(77, 1));

    // The steps of the line. Without power the controller goes back to its own state.
    restore_bios(&late.options.paths).unwrap();
    late.write("pwm1", "96");
    late.write("pwm1_enable", "5");
    fs::remove_file(&lease).unwrap();
    let mut daemon = late.start().await;
    daemon.run(Some(5)).await;
    let snapshot = read_snapshot(&StateStore::new(late.state())).unwrap();
    let chip = snapshot
        .chips
        .iter()
        .find(|c| c.hwmon_name == "nct6799")
        .unwrap();
    assert_eq!(chip.device_path, format!("/{NEW_DEVICE}"));
    assert_eq!(chip.channels.len(), 1);
    let warnings = &daemon.runner.context().warnings;
    assert!(
        !warnings
            .iter()
            .any(|(event, _)| event == "no-bios-snapshot")
    );
}

/// The report of the last tick for `nct6799_pwm1`: the Duty and the flags.
fn last_report(reports: &mut mpsc::Receiver<TickReport>) -> (f64, u8) {
    let mut last = None;
    while let Ok(report) = reports.try_recv() {
        last = Some(report);
    }
    let channels = last.unwrap().channels;
    let row = channels.iter().find(|c| c.0 == "nct6799_pwm1").unwrap();
    (row.1, row.4)
}

#[tokio::test]
async fn the_api_reads_a_moved_chip_and_does_not_call_a_missing_one_on_its_hardware_curve() {
    const ON_HARDWARE_CURVE: u8 = 2;
    let late = Late::new("api");
    late.load_chip(21);
    let mut daemon = late.start().await;
    let mut reports = daemon.hub.take_report_receiver().unwrap();
    daemon.run(Some(5)).await;
    let raw = percent_to_raw(60.0);
    let duty = f64::from(raw) * 100.0 / 255.0;
    assert_eq!(last_report(&mut reports), (duty, 0));

    late.unload_chip(21);
    daemon.run(Some(5)).await;
    let (missing_duty, flags) = last_report(&mut reports);
    assert_eq!(missing_duty, 0.0);
    assert_eq!(flags & ON_HARDWARE_CURVE, 0);

    late.load_chip(22);
    late.write("pwm1", &raw.to_string());
    late.write("pwm1_enable", "1");
    daemon.run(Some(20)).await;
    assert_eq!(last_report(&mut reports), (duty, 0));
}

/// Two chips under control exchange their hwmon indices. The directory of a virtual chip holds no
/// device path, so each one gets the directory of the other.
#[tokio::test]
async fn two_chips_that_exchange_their_indices_keep_their_own_duty() {
    const PROFILE: &str = r#"{
  "schema_version": 1, "id": "profile_default", "name": "Default",
  "channels": {
    "fana_pwm1": {"control": "fixed", "input": null, "points": [],
                  "smoothing_s": null, "step_limit_pct_per_s": null, "fixed_duty": 30},
    "fanb_pwm1": {"control": "fixed", "input": null, "points": [],
                  "smoothing_s": null, "step_limit_pct_per_s": null, "fixed_duty": 70}
  },
  "pump_floors": {}, "slot": 1
}"#;
    for (kind, devices) in [
        ("real", ["devices/platform/fan.1", "devices/platform/fan.2"]),
        ("virtual", ["devices/virtual/fan", "devices/virtual/fan"]),
    ] {
        let late = Late::new(&format!("exchange-{kind}"));
        let profile = late.state().join("profiles/profile_default/profile.json");
        fs::write(profile, PROFILE).unwrap();
        let root = late.fake.root().to_owned();
        let load = |chip: usize, index: u32, value: &(String, String)| {
            let name = ["fana", "fanb"][chip];
            let driver = (kind == "real").then_some("fan");
            let attrs = [
                ("pwm1", value.0.as_str()),
                ("pwm1_enable", value.1.as_str()),
            ];
            late.fake
                .add_hwmon(index, name, devices[chip], driver, &attrs);
            if kind == "virtual" {
                fs::remove_file(root.join(format!("class/hwmon/hwmon{index}/device"))).unwrap();
            }
        };
        load(0, 21, &pwm(96, 5));
        load(1, 22, &pwm(96, 5));
        let mut daemon = late.start().await;
        daemon.run(Some(5)).await;
        let duties = [pwm(percent_to_raw(30.0), 1), pwm(percent_to_raw(70.0), 1)];
        let read = || [late.pwm("fana", 1), late.pwm("fanb", 1)];
        assert_eq!(read(), duties, "{kind}");

        for index in [21, 22] {
            fs::remove_file(root.join(format!("class/hwmon/hwmon{index}"))).unwrap();
        }
        for device in devices {
            let _ = fs::remove_dir_all(root.join(device));
        }
        load(0, 22, &duties[0]);
        load(1, 21, &duties[1]);
        assert_eq!(daemon.run(Some(100)).await, RunEnd::Limit);
        assert_eq!(read(), duties, "{kind}");
        // Each Duty goes to its own chip, not only the one that it had before.
        for name in ["fana", "fanb"] {
            fs::write(late.fake.attr_path(name, "pwm1"), "10").unwrap();
        }
        assert_eq!(daemon.run(Some(100)).await, RunEnd::Limit);
        assert_eq!(read(), duties, "{kind}");
    }
}

/// A power loss leaves the lease and the snapshot. The chip has its BIOS state again and loads
/// late.
#[tokio::test]
async fn late_chip_after_a_power_loss_restarts_the_daemon_and_keeps_its_entry() {
    let mut late = Late::new("power-loss");
    late.load_chip(21);
    let mut daemon = late.start().await;
    daemon.run(Some(5)).await;
    daemon.hub.flush_now();
    drop(daemon);
    let store = StateStore::new(late.state());
    let snapshot = read_snapshot(&store).unwrap();
    late.unload_chip(21);
    for (attribute, value) in [("pwm3", "96"), ("pwm3_enable", "5")] {
        fs::write(late.fake.attr_path("nct6798", attribute), value).unwrap();
    }

    late.options.boot_id = "next-boot".into();
    let mut daemon = late.start().await;
    daemon.run(Some(5)).await;
    assert!(is_missing(&mut daemon));
    late.load_chip(21);
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
    drop(daemon);
    let outcome = restore_bios(&late.options.paths).unwrap();
    assert!(matches!(outcome, RestoreOutcome::Restored(r) if r.matched));

    let mut daemon = late.start().await;
    daemon.run(Some(5)).await;
    assert_eq!(late.pwm("nct6799", 1), pwm(percent_to_raw(60.0), 1));
    assert_eq!(read_snapshot(&store).unwrap().chips, snapshot.chips);
}

/// After a power loss the snapshot holds the Channel. Another chip with the same name is still
/// away, and that refuses only a Channel without an entry.
#[tokio::test]
async fn a_late_channel_with_an_entry_restarts_while_a_chip_of_the_same_name_is_away() {
    let mut late = Late::new("entry");
    late.load_chip(21);
    let mut daemon = late.start().await;
    daemon.run(Some(5)).await;
    drop(daemon);
    let store = StateStore::new(late.state());
    let mut snapshot = read_snapshot(&store).unwrap();
    let mut away = snapshot.chips.last().unwrap().clone();
    assert_eq!(away.hwmon_name, "nct6799");
    away.device_path = "/devices/away".into();
    snapshot.chips.push(away);
    store.save("bios-snapshot.json", &snapshot).unwrap();
    late.unload_chip(21);

    late.options.boot_id = "next-boot".into();
    let mut daemon = late.start().await;
    daemon.run(Some(5)).await;
    late.load_chip(21);
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
}

/// The snapshot loaded from its copy, and the copy lacks the Channel. A restart could end the
/// lease, and the new start would take the Duty of the daemon as the BIOS state.
#[tokio::test]
async fn a_late_channel_without_an_entry_in_the_copy_does_not_restart_the_daemon() {
    let late = Late::new("copy");
    let mut daemon = late.start().await;
    daemon.run(Some(5)).await;
    drop(daemon);
    fs::write(late.state().join("bios-snapshot.json"), "broken").unwrap();

    let mut daemon = late.start().await;
    daemon.run(Some(5)).await;
    let warnings = &daemon.runner.context().warnings;
    assert!(warnings.is_active("state-fallback", ""));
    late.load_chip(21);
    late.write("pwm1", "77");
    late.write("pwm1_enable", "1");
    assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
    assert!(!late.marker().exists());
    assert_eq!(late.pwm("nct6799", 1), pwm(77, 1));
}

/// `main` ends the process with the restart status after `serve`.
#[tokio::test]
async fn serve_ends_for_a_late_channel() {
    let late = Late::new("serve");
    let mut daemon = late.start().await;
    late.load_chip(21);
    let end = tokio::time::timeout(
        Duration::from_secs(30),
        daemon.serve(std::future::pending()),
    );
    assert_eq!(end.await.unwrap(), RunEnd::LateChannels);
    assert!(late.marker().exists());
}

/// One read of the start fails (ETIMEDOUT). The Channel has no snapshot entry until a new start.
#[tokio::test]
async fn a_failed_read_at_the_start_gives_the_channel_a_second_chance() {
    let late = Late::new("failed-read");
    late.load_chip(21);
    let enable = late.fake.attr_path("nct6799", "pwm1_enable");
    fs::write(&enable, [0xff, 0xfe]).unwrap();
    let mut daemon = late.start().await;
    assert_eq!(daemon.run(Some(10)).await, RunEnd::Limit);
    fs::write(&enable, "5").unwrap();
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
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

/// Bit 0 of the alarm bits. The tests give it the response `poweroff`.
const EVENT: &str = "leakshield.fill-level-low-warning";

fn with_leakshield(late: &mut Late) -> SimDevice {
    let sim = SimDevice::fw1022();
    let io = DeviceIo::new(Arc::new(sim.clone()), Arc::new(sim.clone()));
    late.options.leakshields = vec![io];
    sim
}

/// A latched Alarm of the Leakshield can stay for the whole boot.
#[tokio::test]
async fn an_alarm_that_stays_does_not_hold_the_restart() {
    let mut late = Late::new("alarm");
    let sim = with_leakshield(&mut late);
    // Bit 8: the device pump stalls. The daemon has one event for the faults of the device.
    sim.edit_report1(|r| r.alarm_bits = 1 << 8);
    let mut daemon = late.start().await;
    daemon.run(Some(5)).await;
    let rows = daemon.hub.alarm_rows();
    let row = rows.iter().find(|r| r.event == "leakshield.system-alarm");
    assert_eq!(row.unwrap().severity, "alarm");
    late.load_chip(21);
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
}

/// While `pump-stop` is active every Channel of the start runs at 100%.
#[tokio::test]
async fn late_channel_waits_for_the_end_of_a_pump_stop() {
    let late = Late::new("pump-stop");
    fs::write(late.state().join("state.json"), PUMP_LOOP).unwrap();
    let tachometer = late.fake.attr_path("nct6798", "fan6_input");
    fs::set_permissions(&tachometer, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&tachometer, "0").unwrap();
    let clock = SimClock::default();
    let mut daemon = late.start_at(Arc::new(clock.clone())).await;
    // No countdown, so only the Alarm holds the restart.
    daemon
        .hub
        .set_alarm_response("pump-stop", "", "notify", 0)
        .unwrap();
    for _ in 0..8 {
        clock.advance(Duration::from_secs(1));
        assert_eq!(daemon.run(Some(3)).await, RunEnd::Limit);
    }
    assert!(
        daemon
            .hub
            .alarm_rows()
            .iter()
            .any(|r| r.event == "pump-stop")
    );
    late.load_chip(21);
    assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
    assert!(!late.marker().exists());
    for n in 1..=7 {
        assert_eq!(late.pwm("nct6798", n), pwm(255, 1), "Channel {n}");
    }

    fs::write(&tachometer, "3000").unwrap();
    let mut end = RunEnd::Limit;
    for _ in 0..20 {
        clock.advance(Duration::from_secs(1));
        end = daemon.run(Some(3)).await;
        if end == RunEnd::LateChannels {
            break;
        }
    }
    assert_eq!(end, RunEnd::LateChannels);
}

/// The pump is on the chip that moved: its tachometer raises the Alarm and its Channel gets 100%.
#[tokio::test]
async fn a_pump_stop_after_a_move_drives_the_moved_pump() {
    let late = Late::new("moved-pump");
    let pump = PUMP_LOOP.replace("nct6798_pwm6", "nct6799_pwm1");
    fs::write(late.state().join("state.json"), pump).unwrap();
    late.load_chip(21);
    let clock = SimClock::default();
    let mut daemon = late.start_at(Arc::new(clock.clone())).await;
    daemon
        .hub
        .set_alarm_response("pump-stop", "", "notify", 0)
        .unwrap();
    let is_stopped = |daemon: &Daemon| {
        let rows = daemon.hub.alarm_rows();
        rows.iter().any(|r| r.event == "pump-stop")
    };
    for _ in 0..3 {
        clock.advance(Duration::from_secs(1));
        daemon.run(Some(3)).await;
    }
    late.move_chip(21, 22, percent_to_raw(60.0));
    for _ in 0..8 {
        clock.advance(Duration::from_secs(1));
        daemon.run(Some(3)).await;
    }
    assert!(!is_stopped(&daemon), "the pump turns");

    late.set_mode("fan1_input", 0o644);
    late.write("fan1_input", "0");
    for _ in 0..8 {
        clock.advance(Duration::from_secs(1));
        assert_eq!(daemon.run(Some(3)).await, RunEnd::Limit);
    }
    assert!(is_stopped(&daemon));
    assert_eq!(late.pwm("nct6799", 1), pwm(255, 1));
    for n in 1..=7 {
        assert_eq!(late.pwm("nct6798", n), pwm(255, 1), "Channel {n}");
    }
}

/// A Channel that a scan saw in time keeps its place when a later scan misses it or cannot read
/// it, or when the marker file is not written once.
#[tokio::test]
async fn a_channel_that_was_seen_in_time_stays_eligible() {
    for case in ["gone", "unreadable", "marker"] {
        let mut late = Late::new(&format!("eligible-{case}"));
        let sim = with_leakshield(&mut late);
        let clock = SimClock::default();
        let blocked = late.state().join("late-restart.json.tmp");
        if case == "marker" {
            fs::create_dir(&blocked).unwrap();
        } else {
            sim.edit_report1(|r| r.alarm_bits = 1);
        }
        let mut daemon = late.start_at(Arc::new(clock.clone())).await;
        daemon
            .hub
            .set_alarm_response(EVENT, "", "poweroff", 3600)
            .unwrap();
        daemon.run(Some(3)).await;
        clock.advance(Duration::from_secs(100));
        late.load_chip(21);
        assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit, "{case}");

        clock.advance(Duration::from_secs(600));
        match case {
            "gone" => late.unload_chip(21),
            "unreadable" => {
                fs::write(late.fake.attr_path("nct6799", "pwm1_enable"), [0xff, 0xfe]).unwrap();
            }
            _ => {}
        }
        assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit, "{case}");
        match case {
            "gone" => late.load_chip(21),
            "unreadable" => late.write("pwm1_enable", "5"),
            _ => fs::remove_dir(&blocked).unwrap(),
        }
        if case != "marker" {
            assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit, "{case}");
            let rows = daemon.hub.alarm_rows();
            let row = rows.iter().find(|r| r.event == EVENT).unwrap();
            daemon.hub.cancel_poweroff(&row.instance).unwrap();
        }
        assert_eq!(daemon.run(Some(100)).await, RunEnd::LateChannels, "{case}");
    }
}

/// The 2 minutes count from the first scan that saw the Channel, not from the end of the hold.
#[tokio::test]
async fn a_hold_does_not_use_up_the_2_minutes() {
    for (seen_at, end) in [(100, RunEnd::LateChannels), (121, RunEnd::Limit)] {
        let mut late = Late::new(&format!("hold-{seen_at}"));
        let sim = with_leakshield(&mut late);
        sim.edit_report1(|r| r.alarm_bits = 1);
        let clock = SimClock::default();
        let mut daemon = late.start_at(Arc::new(clock.clone())).await;
        daemon
            .hub
            .set_alarm_response(EVENT, "", "poweroff", 3600)
            .unwrap();
        daemon.run(Some(3)).await;
        clock.advance(Duration::from_secs(seen_at));
        late.load_chip(21);
        assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
        clock.advance(Duration::from_secs(600));
        assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
        assert!(!late.marker().exists());

        let rows = daemon.hub.alarm_rows();
        let row = rows.iter().find(|r| r.event == EVENT).unwrap();
        daemon.hub.cancel_poweroff(&row.instance).unwrap();
        assert_eq!(daemon.run(Some(40)).await, end, "seen at {seen_at} s");
    }
}

#[tokio::test]
async fn late_channel_waits_for_the_end_of_a_poweroff_countdown_of_a_warning() {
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

/// Runs the daemon until the countdown of an Alarm ends. The call to logind waits in the queue of
/// the effect task, which does not run yet.
async fn start_with_a_poweroff_call(late: &mut Late) -> Daemon {
    let sim = with_leakshield(late);
    late.options.save_settings_delay = Duration::from_secs(7);
    sim.edit_report1(|r| r.alarm_bits = 1);
    let mut daemon = late.start().await;
    daemon
        .hub
        .set_alarm_response(EVENT, "", "poweroff", 1)
        .unwrap();
    for _ in 0..400 {
        // The first tick of a run is immediate, so one tick would not advance a paused clock.
        daemon.run(Some(2)).await;
        let rows = daemon.hub.alarm_history(0, 0);
        if rows.iter().any(|r| r.outcome == "poweroff-requested") {
            return daemon;
        }
    }
    panic!("the countdown does not end");
}

/// Starts the effect task of the API with a mock of logind on a private bus.
async fn start_logind(daemon: &Daemon) -> (PrivateBus, Login1Handles) {
    let bus = PrivateBus::start();
    let logind = Login1Handles::start(bus.connect().await).await;
    let hub = daemon.hub.clone();
    hub.set_login1(Arc::new(ZbusLogin1::new(bus.connect().await)));
    let effects = hub.take_alarm_receiver().unwrap();
    tokio::spawn(run_effects(bus.connect().await, hub, effects));
    (bus, logind)
}

/// SIGTERM while the call is on its way. A leak must not lose its poweroff, and it must not wait
/// for the save-settings command.
#[tokio::test]
async fn a_stop_waits_for_the_poweroff_call_and_not_for_the_leakshield() {
    for write in [false, true] {
        let mut late = Late::new(&format!("stop-call-{write}"));
        let mut daemon = start_with_a_poweroff_call(&mut late).await;
        if write {
            write_field(&daemon).await;
        }
        let (_bus, logind) = start_logind(&daemon).await;
        assert_eq!(logind.call_count(), 0);
        let started = Instant::now();
        assert_eq!(daemon.serve(async {}).await, RunEnd::Stopped);
        assert_eq!(logind.call_count(), 1, "write: {write}");
        assert!(started.elapsed() < Duration::from_secs(5), "write: {write}");
    }
}

#[tokio::test]
async fn a_stop_waits_for_the_retry_of_a_failed_poweroff_call() {
    let mut late = Late::new("stop-retry");
    let mut daemon = start_with_a_poweroff_call(&mut late).await;
    let (_bus, logind) = start_logind(&daemon).await;
    logind.fail.store(true, Ordering::SeqCst);
    let (calls, fail) = (logind.calls.clone(), logind.fail.clone());
    tokio::spawn(async move {
        while calls.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // The answer of the first call is on its way, and the retry comes 5 s later.
        tokio::time::sleep(Duration::from_secs(1)).await;
        fail.store(false, Ordering::SeqCst);
    });
    assert_eq!(daemon.serve(async {}).await, RunEnd::Stopped);
    assert_eq!(logind.call_count(), 2);
}

/// logind accepted the call and stops the daemon for the poweroff.
#[tokio::test]
async fn a_stop_does_not_delay_a_poweroff_that_logind_accepted() {
    let mut late = Late::new("stop-accepted");
    let mut daemon = start_with_a_poweroff_call(&mut late).await;
    let (_bus, logind) = start_logind(&daemon).await;
    while logind.call_count() == 0 {
        daemon.run(Some(1)).await;
    }
    daemon.run(Some(10)).await;
    write_field(&daemon).await;
    let started = Instant::now();
    assert_eq!(daemon.serve(async {}).await, RunEnd::Stopped);
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(logind.call_count(), 1);
}

/// The D-Bus API did not start, so no call can go out.
#[tokio::test(start_paused = true)]
async fn a_stop_without_a_logind_client_does_not_wait_for_a_call() {
    let mut late = Late::new("stop-no-logind");
    let mut daemon = start_with_a_poweroff_call(&mut late).await;
    let started = tokio::time::Instant::now();
    assert_eq!(daemon.serve(async {}).await, RunEnd::Stopped);
    assert_eq!(started.elapsed(), Duration::ZERO);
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

/// Starts the daemon as a process on the fake tree and waits for its first control write.
fn spawn_process(late: &Late) -> Child {
    let paths = &late.options.paths;
    let child = Command::new(env!("CARGO_BIN_EXE_nicecoolingd"))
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
    // The lease is on disk before the first write, so it does not show the write.
    let controlled = pwm(percent_to_raw(50.0), 1);
    let deadline = Instant::now() + Duration::from_secs(30);
    while late.pwm("nct6798", 3) != controlled {
        assert!(Instant::now() < deadline, "no control write");
        std::thread::sleep(Duration::from_millis(50));
    }
    child
}

/// Waits for the end of the process and returns its exit status and its journal.
fn journal_of(mut child: Child, limit: Duration) -> (Option<i32>, String) {
    let deadline = Instant::now() + limit;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            child.kill().unwrap();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().unwrap();
    (
        output.status.code(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

/// The daemon as a process: a device error that stays gives one journal line, and a late chip
/// ends the process with the exit status of the unit. The rescan runs 10 s after the start.
#[test]
fn the_process_reports_an_error_once_and_exits_with_the_restart_status() {
    let late = Late::new("process");
    let child = spawn_process(&late);
    // From now on each tick finds the Channel in the wrong mode and cannot correct it.
    let enable = late.fake.attr_path("nct6798", "pwm3_enable");
    fs::write(&enable, "5\n").unwrap();
    fs::set_permissions(&enable, fs::Permissions::from_mode(0o444)).unwrap();
    late.load_chip(21);
    let (status, journal) = journal_of(child, Duration::from_secs(30));
    assert_eq!(status, Some(daemon::EXIT_RESTART.into()), "{journal}");
    for line in [
        "nct6798_pwm3: write failed",
        "warning missing-channel nct6799_pwm1",
    ] {
        assert_eq!(journal.matches(line).count(), 1, "{line}: {journal}");
    }
}

/// Each refused case gives one line in two scans, and the line names the reason.
#[test]
fn the_process_reports_a_refused_late_channel_once() {
    let boot_id = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
    let marked = Late::new("refused-marker");
    marked.write_marker(boot_id.trim());
    let blocked = Late::new("refused-file");
    fs::create_dir(blocked.state().join("late-restart.json.tmp")).unwrap();
    let read_only = Late::new("refused-snapshot");
    // This chip is there at the start: the start has its line, and the scans add none.
    let device = "devices/platform/corsair";
    let psu = [("pwm1", "96"), ("pwm1_enable", "2")];
    read_only
        .fake
        .add_hwmon(30, "corsairpsu", device, Some("corsair-psu"), &psu);
    let enable = read_only.fake.attr_path("corsairpsu", "pwm1_enable");
    fs::set_permissions(enable, fs::Permissions::from_mode(0o444)).unwrap();

    let children = [&marked, &blocked, &read_only].map(|late| {
        let child = spawn_process(late);
        late.load_chip(21);
        child
    });
    read_only.set_mode("pwm1_enable", 0o444);
    let reasons = [
        "restarted for a late Channel in this boot",
        "late-restart.json is not written",
        "pwm1_enable is not writable",
    ];
    std::thread::sleep(Duration::from_secs(22));
    for (child, reason) in children.into_iter().zip(reasons) {
        let (status, journal) = journal_of(child, Duration::ZERO);
        assert_eq!(status, None, "the daemon runs until the kill: {journal}");
        let lines: Vec<_> = journal
            .lines()
            .filter(|l| l.contains("nct6799_pwm1") && l.contains("not under control"))
            .collect();
        assert_eq!(lines.len(), 1, "{journal}");
        assert!(lines[0].contains(reason), "{journal}");
        let psu = journal.lines().filter(|l| l.contains("corsairpsu_pwm1: "));
        assert!(psu.count() <= 1, "{journal}");
        assert!(!journal.contains("corsairpsu_pwm1 is not under control"));
    }
}
