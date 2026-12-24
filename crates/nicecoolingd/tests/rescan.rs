//! A hwmon chip that loads after the daemon started (`asus_ec_sensors` can) feeds its Inputs
//! without a restart.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nicecooling_core::tick::percent_to_raw;
use nicecooling_hwmon::fake::FakeSysfs;
use nicecoolingd::daemon::{self, Daemon, Options, Paths, RunEnd};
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

const LATE_CHANNEL_PROFILE: &str = r#"{
  "schema_version": 1, "id": "profile_default", "name": "Default",
  "channels": {
    "nct6799_pwm1": {"control": "fixed", "input": null, "points": [],
                     "smoothing_s": null, "step_limit_pct_per_s": null, "fixed_duty": 60}
  },
  "pump_floors": {}, "slot": 1
}"#;

async fn start(fake: &FakeSysfs, state: &Path) -> Daemon {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut options = Options::new(Paths {
        sysfs_root: fake.root().to_owned(),
        state_dir: state.to_owned(),
        boards_dir: root.join("data/boards"),
        calibration_dir: root.join("data/calibration"),
    });
    options.tick_period = Duration::from_millis(50);
    options.source_period = Duration::from_millis(50);
    options.rescan_period = Duration::from_millis(50);
    options.boot_id = "test-boot".into();
    daemon::start(&options, Arc::new(TokioClock::new()), NoWatchdog)
        .await
        .unwrap()
}

/// `lm_sensors` loads `nct6775` in the second in which the daemon starts.
#[tokio::test]
async fn late_chip_with_channels_ends_the_run_and_the_next_start_controls_it() {
    let fake = FakeSysfs::reference_board();
    let state = std::env::temp_dir().join(format!("nicecooling-late-pwm-{}", std::process::id()));
    let _ = fs::remove_dir_all(&state);
    fs::create_dir_all(state.join("profiles/profile_default")).unwrap();
    fs::write(
        state.join("profiles/profile_default/profile.json"),
        LATE_CHANNEL_PROFILE,
    )
    .unwrap();

    let mut daemon = start(&fake, &state).await;
    assert_eq!(daemon.run(Some(5)).await, RunEnd::Limit);
    let warnings = &daemon.runner.context().warnings;
    assert!(warnings.is_active("missing-channel", "nct6799_pwm1"));

    let add_chip = |index: u32, driver: Option<&str>| {
        fake.add_hwmon(
            index,
            "nct6799",
            "devices/platform/nct6775.672",
            driver,
            &[("name", "nct6799"), ("pwm1", "96"), ("pwm1_enable", "5")],
        );
    };
    add_chip(21, Some("nct6775"));
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
    // This start has no BIOS snapshot of the Channel, so it writes nothing.
    let enable = fs::read_to_string(fake.attr_path("nct6799", "pwm1_enable")).unwrap();
    assert_eq!(enable.trim(), "5");
    drop(daemon);

    let mut daemon = start(&fake, &state).await;
    assert_eq!(daemon.run(Some(20)).await, RunEnd::Limit);
    let warnings = &daemon.runner.context().warnings;
    assert!(!warnings.is_active("missing-channel", "nct6799_pwm1"));
    let raw = fs::read_to_string(fake.attr_path("nct6799", "pwm1")).unwrap();
    assert_eq!(raw.trim(), percent_to_raw(60.0).to_string());
    let snapshot = fs::read_to_string(state.join("bios-snapshot.json")).unwrap();
    assert!(snapshot.contains("nct6799"));

    // A reload of the driver moves the chip to another hwmon directory. The link to the driver
    // is there from the first time.
    fs::remove_file(fake.root().join("class/hwmon/hwmon21")).unwrap();
    add_chip(22, None);
    assert_eq!(daemon.run(Some(200)).await, RunEnd::LateChannels);
    fs::remove_dir_all(state).unwrap();
}
