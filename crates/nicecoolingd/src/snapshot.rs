//! The BIOS snapshot and its restore (design D8, `docs/storage.md`).

use std::io;
use std::path::{Path, PathBuf};

use nicecooling_hwmon::discovery::Channel;
use nicecooling_hwmon::identity::DeviceIdentity;
use nicecooling_hwmon::sysfs::{Sysfs, channel_attributes, is_readable, read_attr, write_attr};
use serde::{Deserialize, Serialize};

use crate::daemon::Paths;
use crate::lease::Lease;
use crate::state::{self, Source, StateStore};

pub const SNAPSHOT_FILE: &str = "bios-snapshot.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotBoard {
    pub vendor: String,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSnapshot {
    pub channel: u32,
    pub manual_at_snapshot: bool,
    /// `[name, value]` in restore order: all others, then `pwmN`, then `pwmN_enable`.
    pub attributes: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChipSnapshot {
    pub hwmon_name: String,
    pub device_path: String,
    pub channels: Vec<ChannelSnapshot>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiosSnapshot {
    pub schema_version: u32,
    pub taken_us: u64,
    pub board: SnapshotBoard,
    pub chips: Vec<ChipSnapshot>,
}

impl BiosSnapshot {
    fn new(board: SnapshotBoard, taken_us: u64) -> Self {
        Self {
            schema_version: 1,
            taken_us,
            board,
            chips: Vec::new(),
        }
    }

    fn insert(&mut self, device: &DeviceIdentity, entry: ChannelSnapshot) {
        let is_device = |c: &ChipSnapshot| {
            c.hwmon_name == device.hwmon_name && c.device_path == device.device_path
        };
        let at = self.chips.iter().position(is_device).unwrap_or_else(|| {
            self.chips.push(ChipSnapshot {
                hwmon_name: device.hwmon_name.clone(),
                device_path: device.device_path.clone(),
                channels: Vec::new(),
            });
            self.chips.len() - 1
        });
        let channels = &mut self.chips[at].channels;
        channels.push(entry);
        channels.sort_by_key(|c| c.channel);
    }

    /// The entry that a new start would add for a Channel. `present` holds every Channel of the
    /// hardware. A chip with the name of a chip that is gone can be the same one at another path,
    /// for example a USB chip that enumerated again. Its value can be a Duty of the daemon, so the
    /// error names the steps that bring its own state back.
    pub fn new_entry(
        &self,
        channel: &Channel,
        present: &[Channel],
        lease: &Lease,
    ) -> io::Result<ChannelSnapshot> {
        let name = &channel.device.hwmon_name;
        let is_present = |c: &ChipSnapshot| {
            present
                .iter()
                .any(|p| p.device.hwmon_name == *name && p.device.device_path == c.device_path)
        };
        if let Some(gone) = self
            .chips
            .iter()
            .find(|c| c.hwmon_name == *name && !is_present(c))
        {
            return Err(io::Error::other(format!(
                "{}: it can be the chip that was at {} and hold a Duty of the daemon. To control \
                 it, stop the daemon, remove power from the controller, delete {}, start the daemon",
                channel.id,
                gone.device_path,
                lease.path().display()
            )));
        }
        take_channel(channel)
    }

    /// Adds an entry for each Channel that has none and can get one. Returns the ids that it
    /// added.
    fn add_missing(&mut self, channels: &[Channel], lease: &Lease) -> Vec<String> {
        let mut added = Vec::new();
        for channel in channels {
            if self.channel(&channel.device, channel.number).is_some() {
                continue;
            }
            match self.new_entry(channel, channels, lease) {
                Ok(entry) => {
                    self.insert(&channel.device, entry);
                    added.push(channel.id.clone());
                }
                Err(e) => eprintln!("nicecoolingd: no BIOS snapshot of a Channel: {e}"),
            }
        }
        added
    }

    /// The entry of a Channel, or `None` when the snapshot was taken without it.
    pub fn channel(&self, device: &DeviceIdentity, number: u32) -> Option<&ChannelSnapshot> {
        self.chips
            .iter()
            .find(|c| c.hwmon_name == device.hwmon_name && c.device_path == device.device_path)
            .and_then(|c| c.channels.iter().find(|c| c.channel == number))
    }
}

/// A Warning to raise: event id and source id (`docs/api.md`).
pub type WarningToRaise = (String, String);

/// Manual mode is `pwmN_enable` 1. A Channel in manual mode at raw 255 reads enable 0.
fn is_manual(enable: &str, raw: &str) -> bool {
    enable == "1" || (enable == "0" && raw == "255")
}

/// Reads every writable `pwmN*` attribute of a Channel. An attribute that cannot be read fails:
/// a partial entry would restore a partial state.
fn take_channel(channel: &Channel) -> io::Result<ChannelSnapshot> {
    let names = channel_attributes(&channel.dir, channel.number)?;
    // Without these two the restore sets no mode and no Duty, and would still read back equal.
    for required in [
        format!("pwm{}", channel.number),
        format!("pwm{}_enable", channel.number),
    ] {
        if !names.contains(&required) {
            return Err(io::Error::other(format!(
                "{}: {required} is not writable",
                channel.id
            )));
        }
    }
    let mut attributes = Vec::new();
    for name in names {
        if !is_readable(&channel.dir, &name) {
            return Err(io::Error::other(format!(
                "{}: {name} is not readable",
                channel.id
            )));
        }
        let value = read_attr(&channel.dir, &name).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("{}: {name} is not readable: {e}", channel.id),
            )
        })?;
        attributes.push((name, value));
    }
    let value = |suffix: &str| {
        let name = format!("pwm{}{suffix}", channel.number);
        attributes
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
            .unwrap_or_default()
    };
    let manual_at_snapshot = is_manual(value("_enable"), value(""));
    Ok(ChannelSnapshot {
        channel: channel.number,
        manual_at_snapshot,
        attributes,
    })
}

/// The snapshot of `channels`. Fails when one of them cannot be read.
pub fn take(channels: &[Channel], board: SnapshotBoard, taken_us: u64) -> io::Result<BiosSnapshot> {
    let mut snapshot = BiosSnapshot::new(board, taken_us);
    for channel in channels {
        snapshot.insert(&channel.device, take_channel(channel)?);
    }
    Ok(snapshot)
}

/// The BIOS snapshot of the state directory, when a file or its copy loads.
pub fn read_snapshot(store: &StateStore) -> Option<BiosSnapshot> {
    load_snapshot(store).map(|loaded| loaded.value)
}

pub(crate) fn load_snapshot(store: &StateStore) -> Option<state::Loaded<BiosSnapshot>> {
    let loaded = store.load::<BiosSnapshot>(SNAPSHOT_FILE);
    (loaded.source != Source::Defaults).then_some(loaded)
}

/// The takeover steps before the first write. With no lease it takes a new snapshot,
/// before any Channel changes. With a lease it keeps the entries of the existing snapshot and adds
/// the Channels that it lacks: the daemon writes no Channel without an entry, so such a Channel
/// still has its BIOS state. A Channel that cannot be read gets no entry, and the daemon does not
/// control it.
pub fn prepare(
    store: &StateStore,
    lease: &Lease,
    channels: &[Channel],
    board: SnapshotBoard,
    now_us: u64,
) -> io::Result<Vec<WarningToRaise>> {
    let mut warnings = Vec::new();
    let mut added = Vec::new();
    if lease.exists() {
        match load_snapshot(store) {
            Some(loaded) if !loaded.fallback => {
                let mut snapshot = loaded.value;
                added = snapshot.add_missing(channels, lease);
                if !added.is_empty()
                    && let Err(e) = store.save(SNAPSHOT_FILE, &snapshot)
                {
                    eprintln!("nicecoolingd: the BIOS snapshot gets no new Channel: {e}");
                }
            }
            // Without a snapshot the daemon controls every Channel, and the copy can lack a Channel
            // that the snapshot had. A Channel without an entry can be one that the daemon wrote.
            _ => warnings.push(("state-fallback".to_owned(), String::new())),
        }
    } else {
        let mut snapshot = BiosSnapshot::new(board, now_us);
        added = snapshot.add_missing(channels, lease);
        store.save(SNAPSHOT_FILE, &snapshot)?;
        // The load also writes the last-known-good copy.
        if load_snapshot(store).is_none_or(|s| s.value != snapshot) {
            return Err(io::Error::other("the BIOS snapshot does not read back"));
        }
    }
    let Some(snapshot) = read_snapshot(store) else {
        return Ok(warnings);
    };
    for channel in channels {
        match snapshot.channel(&channel.device, channel.number) {
            None => warnings.push(("no-bios-snapshot".to_owned(), channel.id.clone())),
            Some(entry) if entry.manual_at_snapshot && added.contains(&channel.id) => {
                warnings.push(("manual-at-snapshot".to_owned(), channel.id.clone()));
            }
            Some(_) => {}
        }
    }
    Ok(warnings)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RestoreReport {
    /// Every attribute reads back as the snapshot has it.
    pub matched: bool,
    pub problems: Vec<String>,
    /// The directory and the number of each Channel that does not read back as the snapshot.
    pub unmatched: Vec<(PathBuf, u32)>,
}

type WriteFn<'a> = dyn FnMut(&Path, &str, &str) -> io::Result<()> + 'a;

pub fn restore(sysfs: &Sysfs, snapshot: &BiosSnapshot) -> RestoreReport {
    restore_with(sysfs, snapshot, &mut |dir, name, value| {
        write_attr(dir, name, value)
    })
}

/// `nct6775` keeps `pwmN_stop_time`, `pwmN_step_up_time` and `pwmN_step_down_time` as 1 to 255
/// steps of 400 ms (`pwmN_mode` 1) or 100 ms (mode 0). A written 0 reads back as one step.
/// Without the mode in the snapshot, both step sizes count.
fn time_matches(expected: &str, actual: &str, mode: Option<&str>) -> bool {
    let Ok(msec) = expected.parse::<u64>() else {
        return false;
    };
    let steps = |pwm_mode: bool| {
        let (step, round) = if pwm_mode { (400, 200) } else { (100, 50) };
        ((msec + round) / step).clamp(1, 255) * step
    };
    let modes: &[bool] = match mode {
        Some("0") => &[false],
        Some(_) => &[true],
        None => &[true, false],
    };
    modes.iter().any(|m| actual == steps(*m).to_string())
}

/// `nct6775` stores `pwmN_start` and `pwmN_floor` as 1 to 255, so a written 0 reads back as 1. Each
/// write of `pwmN_floor` also sets the bit "the fan can stop", and the driver reports such a floor as
/// 0 from the next refresh of its cache, which comes at most 1.5 s later.
fn clamp_matches(name: &str, expected: &str, actual: &str) -> bool {
    let clamped = expected == "0" && actual == "1";
    (name.ends_with("_start") && clamped)
        || (name.ends_with("_floor") && (clamped || actual == "0"))
}

fn readback_matches(name: &str, expected: &str, actual: &str, mode: Option<&str>) -> bool {
    actual == expected
        || (name.ends_with("_time") && time_matches(expected, actual, mode))
        || clamp_matches(name, expected, actual)
}

/// Writes the attributes of one Channel that differ from the snapshot, in the order of the
/// snapshot, then reads all of them back. Returns the problems. `nct6775` refuses a write of
/// `pwmN` in an automatic mode (`pwmN_enable` 2 or more, EBUSY). When the Channel reads an
/// automatic mode, a restore to an automatic mode skips `pwmN`, and a restore to manual mode
/// writes `pwmN_enable` before `pwmN`. In an automatic mode the chip sets `pwmN`, so the
/// read-back skips `pwmN` of a Channel automatic in the snapshot.
pub fn restore_channel(
    dir: &Path,
    channel: &ChannelSnapshot,
    write: &mut WriteFn<'_>,
) -> Vec<String> {
    let value_of = |name: &str| {
        channel
            .attributes
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    };
    let n = channel.channel;
    let pwm = format!("pwm{n}");
    let enable = format!("pwm{n}_enable");
    let is_automatic = |v: &str| v.parse::<u32>().is_ok_and(|mode| mode >= 2);
    let automatic = value_of(&enable).is_some_and(is_automatic);
    let mode = value_of(&format!("pwm{n}_mode"));
    let mut order: Vec<&(String, String)> = channel.attributes.iter().collect();
    if read_attr(dir, &enable).is_ok_and(|v| is_automatic(&v)) {
        if automatic {
            order.retain(|(name, _)| *name != pwm);
        } else if let Some(at) = order.iter().position(|(name, _)| *name == enable) {
            let item = order.remove(at);
            let before = order
                .iter()
                .position(|(name, _)| *name == pwm)
                .unwrap_or(order.len());
            order.insert(before, item);
        }
    }
    let mut problems = Vec::new();
    for (name, value) in order {
        // A value that reads as the snapshot has it stays: nct6775 cannot write back every value
        // it reads, for example a step time of 0, which it stores as one step.
        if read_attr(dir, name).is_ok_and(|actual| actual == *value) {
            continue;
        }
        if let Err(e) = write(dir, name, value) {
            problems.push(format!("{name}: write failed: {e}"));
        }
    }
    for (name, value) in &channel.attributes {
        if automatic && *name == pwm {
            continue;
        }
        let matches =
            read_attr(dir, name).is_ok_and(|actual| readback_matches(name, value, &actual, mode));
        if !matches {
            problems.push(format!("{name}: read-back differs from the snapshot"));
        }
    }
    problems
}

/// Restores every Channel of the snapshot and reports what does not read back.
pub fn restore_with(
    sysfs: &Sysfs,
    snapshot: &BiosSnapshot,
    write: &mut WriteFn<'_>,
) -> RestoreReport {
    let mut report = RestoreReport {
        matched: true,
        ..RestoreReport::default()
    };
    let devices = sysfs.hwmon_devices().unwrap_or_default();
    for chip in &snapshot.chips {
        let identity = DeviceIdentity {
            hwmon_name: chip.hwmon_name.clone(),
            device_path: chip.device_path.clone(),
        };
        let Some(device) = devices.iter().find(|d| d.identity == identity) else {
            report.matched = false;
            report.problems.push(format!(
                "{} {}: device not found",
                chip.hwmon_name, chip.device_path
            ));
            continue;
        };
        for channel in &chip.channels {
            let problems = restore_channel(&device.dir, channel, write);
            if !problems.is_empty() {
                report.matched = false;
                report.unmatched.push((device.dir.clone(), channel.channel));
            }
            report.problems.extend(problems);
        }
    }
    report
}

/// Manual mode at raw 255. Returns the writes that failed.
fn set_full_speed(dir: &Path, n: u32) -> Vec<String> {
    [(format!("pwm{n}_enable"), "1"), (format!("pwm{n}"), "255")]
        .into_iter()
        .filter_map(|(name, value)| {
            let e = write_attr(dir, &name, value).err()?;
            Some(format!("{name}: full-speed write failed: {e}"))
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// No lease: the daemon never took control. Nothing changes.
    NoLease,
    Restored(RestoreReport),
    /// No readable snapshot: the controlled Channels went to manual mode at raw 255.
    Fallback {
        channels: usize,
        /// Writes that failed. A Channel can still be in the state the daemon left it.
        failed: usize,
    },
}

/// `nicecoolingd --restore-bios`.
pub fn restore_bios(paths: &Paths) -> io::Result<RestoreOutcome> {
    restore_bios_with(paths, &mut write_attr)
}

fn restore_bios_with(paths: &Paths, write: &mut WriteFn<'_>) -> io::Result<RestoreOutcome> {
    let store = StateStore::new(&paths.state_dir);
    let lease = Lease::new(&paths.state_dir);
    if !lease.exists() {
        return Ok(RestoreOutcome::NoLease);
    }
    let sysfs = Sysfs::new(&paths.sysfs_root);
    if let Some(snapshot) = load_snapshot(&store) {
        let mut report = restore_with(&sysfs, &snapshot.value, write);
        if report.matched {
            lease.remove()?;
        }
        // After the stop nothing controls a Channel that did not go back to the snapshot.
        for (dir, n) in &report.unmatched {
            report.problems.extend(set_full_speed(dir, *n));
        }
        return Ok(RestoreOutcome::Restored(report));
    }

    let loaded = state::load_state(&store);
    let discovery = nicecooling_hwmon::discovery::discover_with(
        &sysfs,
        None,
        &loaded.state.names,
        &state::known_prefixes(&loaded.state.identities),
    )?;
    let controlled: Vec<_> = if loaded.fallback {
        Vec::new()
    } else {
        loaded
            .profile()
            .channels
            .iter()
            .filter(|(_, c)| c.control != state::ControlKind::Hardware)
            .map(|(id, _)| id.as_str())
            .collect()
    };
    let channels: Vec<_> = discovery
        .channels
        .iter()
        .filter(|c| controlled.is_empty() || controlled.contains(&c.id.as_str()))
        .collect();
    let mut failed = 0;
    for channel in &channels {
        for problem in set_full_speed(&channel.dir, channel.number) {
            eprintln!("nicecoolingd: {}: {problem}", channel.id);
            failed += 1;
        }
    }
    Ok(RestoreOutcome::Fallback {
        channels: channels.len(),
        failed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nicecooling_hwmon::board::select_board_for;
    use nicecooling_hwmon::discovery::{Discovery, discover};
    use nicecooling_hwmon::fake::FakeSysfs;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;

    struct Env {
        fake: FakeSysfs,
        state: PathBuf,
        discovery: Discovery,
        board: SnapshotBoard,
    }

    impl Env {
        fn new(name: &str) -> Self {
            let fake = FakeSysfs::reference_board();
            let state = std::env::temp_dir().join(format!(
                "nicecooling-snapshot-{}-{name}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&state);
            fs::create_dir_all(&state).unwrap();
            let boards = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/boards");
            let sysfs = fake.sysfs();
            let file = select_board_for(&sysfs, &boards).unwrap();
            let discovery = discover(&sysfs, file.as_ref(), &Default::default()).unwrap();
            let board = SnapshotBoard {
                vendor: sysfs.dmi("board_vendor"),
                model: sysfs.dmi("board_name"),
            };
            Self {
                fake,
                state,
                discovery,
                board,
            }
        }

        fn store(&self) -> StateStore {
            StateStore::new(&self.state)
        }

        fn lease(&self) -> Lease {
            Lease::new(&self.state)
        }

        fn prepare(&self) -> Vec<WarningToRaise> {
            prepare(
                &self.store(),
                &self.lease(),
                &self.discovery.channels,
                self.board.clone(),
                1,
            )
            .unwrap()
        }

        fn paths(&self) -> Paths {
            Paths {
                sysfs_root: self.fake.root().to_owned(),
                state_dir: self.state.clone(),
                boards_dir: PathBuf::from("/nonexistent"),
                calibration_dir: PathBuf::from("/nonexistent"),
            }
        }

        /// Every `pwm*` file of the Super I/O chip and of the GPU, by path.
        fn pwm_files(&self) -> BTreeMap<PathBuf, String> {
            let mut files = BTreeMap::new();
            for device in self.fake.sysfs().hwmon_devices().unwrap() {
                for a in device
                    .attributes()
                    .unwrap()
                    .into_iter()
                    .filter(|a| a.name.starts_with("pwm"))
                {
                    files.insert(device.dir.join(&a.name), device.read(&a.name).unwrap());
                }
            }
            files
        }

        /// The files that differ between two maps, as text.
        fn diff(a: &BTreeMap<PathBuf, String>, b: &BTreeMap<PathBuf, String>) -> Vec<String> {
            a.iter()
                .filter(|(path, value)| b.get(*path) != Some(*value))
                .map(|(path, value)| format!("{} {value} vs {:?}", path.display(), b.get(path)))
                .collect()
        }

        /// The directory of the Super I/O chip.
        fn chip_dir(&self) -> PathBuf {
            self.fake
                .attr_path("nct6798", "pwm1")
                .parent()
                .unwrap()
                .to_owned()
        }

        fn chip(&self, snapshot: &BiosSnapshot) -> ChipSnapshot {
            snapshot
                .chips
                .iter()
                .find(|c| c.hwmon_name == "nct6798")
                .unwrap()
                .clone()
        }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.state);
        }
    }

    #[test]
    fn first_start_snapshot_before_any_write() {
        let env = Env::new("first");
        let before = env.pwm_files();
        let warnings = env.prepare();
        assert!(env.state.join(SNAPSHOT_FILE).exists());
        assert!(!env.lease().exists());
        assert_eq!(
            Env::diff(&env.pwm_files(), &before),
            Vec::<String>::new(),
            "preparing the snapshot changes no Channel"
        );
        // The reference Board has the pump Channel in manual mode at 255.
        assert_eq!(
            warnings,
            [("manual-at-snapshot".to_owned(), "nct6798_pwm6".to_owned())]
        );
    }

    #[test]
    fn snapshot_holds_every_writable_attribute_of_each_channel() {
        let env = Env::new("attrs");
        env.prepare();
        let snapshot = env.store().load::<BiosSnapshot>(SNAPSHOT_FILE).value;
        let chip = env.chip(&snapshot);
        assert_eq!(chip.channels.len(), 7);
        for channel in &chip.channels {
            let n = channel.channel;
            // `pwm2` of the CPU Fan has 6 more attributes: `pwm2_weight_*`.
            let expected = if n == 2 { 28 } else { 22 };
            assert_eq!(channel.attributes.len(), expected, "pwm{n}");
            let names: Vec<_> = channel
                .attributes
                .iter()
                .map(|(name, _)| name.as_str())
                .collect();
            assert!(
                names
                    .iter()
                    .all(|name| name.starts_with(&format!("pwm{n}")))
            );
            assert_eq!(
                names[names.len() - 2..],
                [format!("pwm{n}"), format!("pwm{n}_enable")]
            );
        }
        let pump = &chip.channels[5];
        assert!(
            pump.attributes
                .contains(&("pwm6_enable".to_owned(), "0".to_owned()))
        );
        assert!(
            pump.attributes
                .contains(&("pwm6".to_owned(), "255".to_owned()))
        );
        assert_eq!(snapshot.board.model, "ROG CROSSHAIR VIII DARK HERO");
    }

    #[test]
    fn snapshot_excludes_gpu_pwm() {
        let env = Env::new("gpu");
        env.prepare();
        let snapshot = env.store().load::<BiosSnapshot>(SNAPSHOT_FILE).value;
        assert!(snapshot.chips.iter().all(|c| c.hwmon_name == "nct6798"));
        let text = fs::read_to_string(env.state.join(SNAPSHOT_FILE)).unwrap();
        assert!(!text.contains("amdgpu"));
    }

    #[test]
    fn first_start_with_manual_channel() {
        let env = Env::new("manual");
        env.fake.set(
            &env.fake
                .attr_path("nct6798", "pwm1_enable")
                .strip_prefix(env.fake.root())
                .unwrap()
                .display()
                .to_string(),
            "1",
        );
        let warnings = env.prepare();
        let snapshot = env.store().load::<BiosSnapshot>(SNAPSHOT_FILE).value;
        let manual: Vec<_> = env
            .chip(&snapshot)
            .channels
            .iter()
            .filter(|c| c.manual_at_snapshot)
            .map(|c| c.channel)
            .collect();
        assert_eq!(manual, [1, 6]);
        assert_eq!(warnings.len(), 2);
        assert!(warnings.contains(&("manual-at-snapshot".to_owned(), "nct6798_pwm1".to_owned())));
    }

    #[test]
    fn restart_with_lease_keeps_snapshot() {
        let env = Env::new("restart");
        env.prepare();
        env.lease().create("boot", 1).unwrap();
        let first = fs::read(env.state.join(SNAPSHOT_FILE)).unwrap();
        // The daemon controls the Channels now.
        for (path, _) in env.pwm_files().iter().filter(|(p, _)| p.ends_with("pwm3")) {
            fs::write(path, "77\n").unwrap();
        }
        let warnings = env.prepare();
        assert!(warnings.is_empty());
        assert_eq!(fs::read(env.state.join(SNAPSHOT_FILE)).unwrap(), first);
    }

    /// The snapshot of `env` without the entry of Channel 3, with a lease, as after a stop that did
    /// not find another device.
    fn kept_without_channel_3(env: &Env) -> BiosSnapshot {
        env.prepare();
        env.lease().create("boot", 1).unwrap();
        let mut snapshot = read_snapshot(&env.store()).unwrap();
        for chip in &mut snapshot.chips {
            chip.channels.retain(|c| c.channel != 3);
        }
        env.store().save(SNAPSHOT_FILE, &snapshot).unwrap();
        snapshot
    }

    #[test]
    fn restart_with_lease_adds_a_channel_without_an_entry() {
        let env = Env::new("no-entry");
        let kept = kept_without_channel_3(&env);
        // The daemon controls Channel 1, so its entry must stay as it is.
        write_attr(&env.chip_dir(), "pwm1_enable", "1").unwrap();
        write_attr(&env.chip_dir(), "pwm1", "77").unwrap();

        assert_eq!(env.prepare(), []);
        let mut snapshot = read_snapshot(&env.store()).unwrap();
        let chip = &mut snapshot.chips[0];
        assert_eq!(
            chip.channels.iter().map(|c| c.channel).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 6, 7]
        );
        let added = chip.channels.remove(2);
        assert!(
            added
                .attributes
                .contains(&("pwm3_enable".to_owned(), "5".to_owned()))
        );
        assert_eq!(snapshot, kept);
    }

    #[test]
    fn restart_with_lease_marks_an_added_manual_channel() {
        let env = Env::new("no-entry-manual");
        kept_without_channel_3(&env);
        write_attr(&env.chip_dir(), "pwm3_enable", "1").unwrap();
        assert_eq!(
            env.prepare(),
            [("manual-at-snapshot".to_owned(), "nct6798_pwm3".to_owned())]
        );
    }

    #[test]
    fn restart_with_lease_warns_about_a_channel_that_it_cannot_add() {
        let env = Env::new("no-entry-read-only");
        let kept = kept_without_channel_3(&env);
        set_mode(&env.fake.attr_path("nct6798", "pwm3_enable"), 0o444);
        assert_eq!(env.prepare(), [no_snapshot("nct6798_pwm3")]);
        assert_eq!(read_snapshot(&env.store()).unwrap(), kept);
    }

    /// A USB chip that enumerated again under control has the same name at another device path. Its
    /// value can be a Duty of the daemon.
    #[test]
    fn restart_with_lease_adds_no_channel_of_a_chip_that_replaces_another() {
        let env = Env::new("replaced");
        env.prepare();
        env.lease().create("boot", 1).unwrap();
        let mut kept = read_snapshot(&env.store()).unwrap();
        kept.chips[0].device_path = "/devices/gone".into();
        env.store().save(SNAPSHOT_FILE, &kept).unwrap();
        let expected: Vec<_> = (1..=7)
            .map(|n| no_snapshot(&format!("nct6798_pwm{n}")))
            .collect();
        assert_eq!(env.prepare(), expected);
        assert_eq!(read_snapshot(&env.store()).unwrap(), kept);
    }

    /// The copy can be older than the last snapshot. A Channel that it lacks can have had an entry,
    /// so the daemon can have written it.
    #[test]
    fn restart_with_lease_adds_nothing_to_the_last_known_good_copy() {
        let env = Env::new("no-entry-copy");
        let kept = kept_without_channel_3(&env);
        // The load writes the copy.
        assert_eq!(read_snapshot(&env.store()).unwrap(), kept);
        fs::write(env.state.join(SNAPSHOT_FILE), "broken").unwrap();
        assert_eq!(
            env.prepare(),
            [
                ("state-fallback".to_owned(), String::new()),
                no_snapshot("nct6798_pwm3")
            ]
        );
        assert_eq!(read_snapshot(&env.store()).unwrap(), kept);
    }

    fn disturb(env: &Env) {
        let dir = env.chip_dir();
        for (path, _) in env.pwm_files() {
            if path.parent() == Some(dir.as_path()) {
                fs::write(&path, "1\n").unwrap();
            }
        }
    }

    #[test]
    fn restore_matches_removes_lease() {
        let env = Env::new("restore");
        let before = env.pwm_files();
        env.prepare();
        env.lease().create("boot", 1).unwrap();
        disturb(&env);
        assert!(!Env::diff(&env.pwm_files(), &before).is_empty());

        let outcome = restore_bios(&env.paths()).unwrap();
        assert_eq!(
            outcome,
            RestoreOutcome::Restored(RestoreReport {
                matched: true,
                ..RestoreReport::default()
            })
        );
        assert_eq!(Env::diff(&env.pwm_files(), &before), Vec::<String>::new());
        assert!(!env.lease().exists());
        assert!(env.state.join(SNAPSHOT_FILE).exists());
    }

    #[test]
    fn restore_mismatch_keeps_lease_and_snapshot() {
        let env = Env::new("mismatch");
        env.prepare();
        env.lease().create("boot", 1).unwrap();
        let snapshot = fs::read(env.state.join(SNAPSHOT_FILE)).unwrap();
        let stuck = env.fake.attr_path("nct6798", "pwm3_start");
        fs::write(&stuck, "9\n").unwrap();
        let mut mode = fs::metadata(&stuck).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o444);
        fs::set_permissions(&stuck, mode).unwrap();

        let RestoreOutcome::Restored(report) = restore_bios(&env.paths()).unwrap() else {
            panic!("not restored")
        };
        assert!(!report.matched);
        assert!(report.problems.iter().any(|p| p.starts_with("pwm3_start")));
        assert!(env.lease().exists());
        assert_eq!(fs::read(env.state.join(SNAPSHOT_FILE)).unwrap(), snapshot);
    }

    #[test]
    fn restore_order_others_then_pwm_then_enable() {
        let env = Env::new("order");
        env.prepare();
        let snapshot = env.store().load::<BiosSnapshot>(SNAPSHOT_FILE).value;
        disturb(&env);
        let mut order = Vec::new();
        restore_with(&env.fake.sysfs(), &snapshot, &mut |_, name, _| {
            order.push(name.to_owned());
            Ok(())
        });
        // `disturb` puts every Channel in manual mode, so every Channel writes `pwmN`.
        for n in 1..=7u32 {
            let group: Vec<&String> = order
                .iter()
                .filter(|name| {
                    name.starts_with(&format!("pwm{n}")) && !name.starts_with(&format!("pwm{n}0"))
                })
                .collect();
            let len = group.len();
            assert_eq!(
                group[len - 2..],
                [&format!("pwm{n}"), &format!("pwm{n}_enable")]
            );
            assert!(
                group[..len - 2]
                    .iter()
                    .all(|name| **name != format!("pwm{n}") && **name != format!("pwm{n}_enable"))
            );
        }
    }

    #[test]
    fn restore_leaves_an_untouched_channel_alone() {
        let env = Env::new("untouched");
        env.prepare();
        env.lease().create("boot", 1).unwrap();
        let snapshot = env.store().load::<BiosSnapshot>(SNAPSHOT_FILE).value;
        let mut written = Vec::new();
        let report = restore_with(&env.fake.sysfs(), &snapshot, &mut |_, name, _| {
            written.push(name.to_owned());
            Ok(())
        });
        assert_eq!(written, Vec::<String>::new());
        assert!(report.matched, "{:?}", report.problems);
    }

    /// The write of `nct6775` for `pwmN`: refused while `pwmN_enable` is 2 or more.
    fn busy_write(dir: &Path, name: &str, value: &str) -> io::Result<()> {
        if let Some(n) = name
            .strip_prefix("pwm")
            .filter(|n| n.chars().all(|c| c.is_ascii_digit()))
        {
            let mode: u32 = read_attr(dir, &format!("pwm{n}_enable"))
                .unwrap()
                .parse()
                .unwrap();
            if mode >= 2 {
                return Err(io::Error::from_raw_os_error(libc::EBUSY));
            }
        }
        write_attr(dir, name, value)
    }

    #[test]
    fn restore_of_a_taken_automatic_channel_writes_its_duty_then_the_mode() {
        let env = Env::new("taken");
        env.prepare();
        env.lease().create("boot", 1).unwrap();
        let snapshot = env.store().load::<BiosSnapshot>(SNAPSHOT_FILE).value;
        let channel = env.chip(&snapshot).channels[1].clone();
        assert!(
            !channel.manual_at_snapshot,
            "the fixture has Channel 2 automatic"
        );
        // The daemon controls Channel 2: manual mode at raw 77. The others stay on their curves.
        let dir = env.chip_dir();
        write_attr(&dir, "pwm2_enable", "1").unwrap();
        write_attr(&dir, "pwm2", "77").unwrap();
        let mut written = Vec::new();
        let report = restore_with(&env.fake.sysfs(), &snapshot, &mut |dir, name, value| {
            written.push(name.to_owned());
            busy_write(dir, name, value)
        });
        assert!(report.matched, "{:?}", report.problems);
        assert_eq!(written, ["pwm2", "pwm2_enable"]);
        assert!(
            env.lease().exists(),
            "restore_with does not touch the lease"
        );
    }

    #[test]
    fn restore_of_a_channel_on_a_chip_curve_writes_no_pwm() {
        let env = Env::new("chip-curve");
        env.prepare();
        let snapshot = env.store().load::<BiosSnapshot>(SNAPSHOT_FILE).value;
        // Channel 2 stays on its automatic curve, and a curve point differs from the snapshot.
        let dir = env.chip_dir();
        let point = read_attr(&dir, "pwm2_auto_point1_pwm").unwrap();
        let other = if point == "10" { "11" } else { "10" };
        write_attr(&dir, "pwm2_auto_point1_pwm", other).unwrap();
        let mut written = Vec::new();
        let report = restore_with(&env.fake.sysfs(), &snapshot, &mut |dir, name, value| {
            written.push(name.to_owned());
            busy_write(dir, name, value)
        });
        assert!(report.matched, "{:?}", report.problems);
        assert_eq!(written, ["pwm2_auto_point1_pwm"]);
        assert_eq!(read_attr(&dir, "pwm2_auto_point1_pwm").unwrap(), point);
    }

    #[test]
    fn restore_bios_sets_full_speed_on_a_channel_that_does_not_match() {
        let env = Env::new("unmatched");
        env.prepare();
        env.lease().create("boot", 1).unwrap();
        let dir = env.chip_dir();
        // The daemon stopped the fan of Channel 3, and a curve point of it cannot be written.
        write_attr(&dir, "pwm3_enable", "1").unwrap();
        write_attr(&dir, "pwm3", "0").unwrap();
        write_attr(&dir, "pwm1_enable", "1").unwrap();
        write_attr(&dir, "pwm1", "0").unwrap();
        let point = env.fake.attr_path("nct6798", "pwm3_auto_point1_pwm");
        let other = if read_attr(&dir, "pwm3_auto_point1_pwm").unwrap() == "10" {
            "11"
        } else {
            "10"
        };
        fs::write(&point, format!("{other}\n")).unwrap();
        let mut mode = fs::metadata(&point).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o444);
        fs::set_permissions(&point, mode).unwrap();

        let RestoreOutcome::Restored(report) = restore_bios(&env.paths()).unwrap() else {
            panic!("the snapshot is readable");
        };
        assert!(!report.matched);
        assert_eq!(report.unmatched, [(dir.clone(), 3)]);
        assert_eq!(read_attr(&dir, "pwm3_enable").unwrap(), "1");
        assert_eq!(read_attr(&dir, "pwm3").unwrap(), "255");
        assert_eq!(read_attr(&dir, "pwm1_enable").unwrap(), "5");
        assert!(env.lease().exists());
    }

    /// The write of `nct6775`: a `*_time` value becomes 1 to 255 steps of 400 ms (PWM mode), and
    /// `pwmN_start` and `pwmN_floor` become 1 to 255. A read shows the stored value until
    /// `driver_refresh`.
    fn driver_write(dir: &Path, name: &str, value: &str) -> io::Result<()> {
        let value = if name.ends_with("_time") {
            let msec: u64 = value.parse().unwrap();
            (((msec + 200) / 400).clamp(1, 255) * 400).to_string()
        } else if name.ends_with("_start") || name.ends_with("_floor") {
            value.parse::<u64>().unwrap().clamp(1, 255).to_string()
        } else {
            value.to_owned()
        };
        write_attr(dir, name, &value)
    }

    #[test]
    fn restore_accepts_the_step_time_the_driver_clamps() {
        let env = Env::new("step-time");
        env.prepare();
        let snapshot = env.store().load::<BiosSnapshot>(SNAPSHOT_FILE).value;
        assert!(
            env.chip(&snapshot).channels[0]
                .attributes
                .contains(&("pwm1_step_up_time".to_owned(), "0".to_owned()))
        );
        disturb(&env);
        let report = restore_with(&env.fake.sysfs(), &snapshot, &mut driver_write);
        assert_eq!(report.problems, Vec::<String>::new());
        assert!(report.matched);
        assert_eq!(
            read_attr(&env.chip_dir(), "pwm1_step_up_time").unwrap(),
            "400"
        );
    }

    /// The refresh of the `nct6775` cache after a write of each `pwmN_floor`: the write set the bit
    /// "the fan can stop", and the driver reports such a floor as 0.
    fn driver_refresh(env: &Env) {
        set_floors(env, "0");
    }

    fn set_floors(env: &Env, value: &str) {
        for n in 1..=7 {
            write_attr(&env.chip_dir(), &format!("pwm{n}_floor"), value).unwrap();
        }
    }

    #[test]
    fn floor_and_start_readback_follow_the_driver_clamp() {
        for name in ["pwm1_floor", "pwm1_start"] {
            assert!(readback_matches(name, "0", "1", None), "{name}");
            assert!(!readback_matches(name, "0", "2", None), "{name}");
            assert!(!readback_matches(name, "2", "1", None), "{name}");
        }
        // The cache can expire between the write of the floor and the read-back.
        assert!(readback_matches("pwm1_floor", "20", "0", None));
        assert!(!readback_matches("pwm1_start", "20", "0", None));
        assert!(!readback_matches("pwm1_auto_point1_pwm", "0", "1", None));
    }

    /// Channel 3 has a fixed Duty of 50%. The Profile does not name the other Channels.
    async fn run_daemon(env: &Env) {
        const PROFILE: &str = r#"{
  "schema_version": 1, "id": "profile_default", "name": "Default",
  "channels": {
    "nct6798_pwm3": {"control": "fixed", "input": null, "points": [], "smoothing_s": null,
                     "step_limit_pct_per_s": null, "fixed_duty": 50}
  },
  "pump_floors": {}, "slot": 1
}"#;
        struct NoWatchdog;
        impl crate::watchdog::Notifier for NoWatchdog {
            fn ping(&mut self) {}
        }
        let dir = env.state.join("profiles/profile_default");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("profile.json"), PROFILE).unwrap();
        let mut options = crate::daemon::Options::new(env.paths());
        options.tick_period = std::time::Duration::from_millis(20);
        options.source_period = std::time::Duration::from_millis(20);
        let clock = std::sync::Arc::new(crate::tick_runner::TokioClock::new());
        let mut daemon = crate::daemon::start(&options, clock, NoWatchdog)
            .await
            .unwrap();
        daemon.run(Some(5)).await;
        daemon.hub.flush_now();
        assert_eq!(read_attr(&env.chip_dir(), "pwm3").unwrap(), "128");
        assert_eq!(read_attr(&env.chip_dir(), "pwm3_enable").unwrap(), "1");
    }

    /// The attributes that differ from `before`, without Channel 3 of the Super I/O chip.
    fn changed_beside_channel_3(env: &Env, before: &BTreeMap<PathBuf, String>) -> Vec<String> {
        let mut changed = Env::diff(&env.pwm_files(), before);
        changed.retain(|line| !line.contains("/pwm3"));
        changed
    }

    /// The BIOS sets the floor 1 at each boot. The snapshot is from an earlier boot and has 0.
    #[tokio::test]
    async fn a_stop_after_a_reboot_matches_the_snapshot_and_removes_the_lease() {
        let env = Env::new("floor-cycle");
        set_floors(&env, "0");
        run_daemon(&env).await;
        set_floors(&env, "1");
        for _ in 0..2 {
            assert!(env.lease().exists());
            let outcome = restore_bios_with(&env.paths(), &mut driver_write).unwrap();
            let RestoreOutcome::Restored(report) = outcome else {
                panic!("the snapshot is readable");
            };
            assert_eq!(report.problems, Vec::<String>::new());
            assert!(!env.lease().exists());
            assert_eq!(read_attr(&env.chip_dir(), "pwm3_enable").unwrap(), "5");
            assert_eq!(read_attr(&env.chip_dir(), "pwm1_enable").unwrap(), "5");
            driver_refresh(&env);

            // The next start takes a new snapshot of the same state.
            run_daemon(&env).await;
            let snapshot = read_snapshot(&env.store()).unwrap();
            let floor = ("pwm1_floor".to_owned(), "0".to_owned());
            assert!(env.chip(&snapshot).channels[0].attributes.contains(&floor));
        }
    }

    /// A restore that failed leaves the lease and each Channel in manual mode at raw 255.
    #[tokio::test]
    async fn a_start_with_a_lease_gives_the_other_channels_their_bios_state_back() {
        let env = Env::new("lease-hardware");
        let before = env.pwm_files();
        env.prepare();
        env.lease().create("boot", 1).unwrap();
        for n in 1..=7 {
            assert_eq!(set_full_speed(&env.chip_dir(), n), Vec::<String>::new());
        }
        assert!(!changed_beside_channel_3(&env, &before).is_empty());
        run_daemon(&env).await;
        assert_eq!(
            changed_beside_channel_3(&env, &before),
            Vec::<String>::new()
        );
        assert!(env.lease().exists());
    }

    /// Without a lease the daemon never wrote a Channel, so it leaves a manual one as it is.
    #[tokio::test]
    async fn a_start_without_a_lease_changes_no_other_channel() {
        let env = Env::new("no-lease-manual");
        env.prepare();
        assert_eq!(set_full_speed(&env.chip_dir(), 1), Vec::<String>::new());
        let before = env.pwm_files();
        run_daemon(&env).await;
        assert_eq!(
            changed_beside_channel_3(&env, &before),
            Vec::<String>::new()
        );
    }

    #[test]
    fn time_readback_follows_the_driver_rounding() {
        // `pwmN_mode` 1 is 400 ms per step, 0 is 100 ms per step, and the step count is 1 to 255.
        assert!(time_matches("0", "400", Some("1")));
        assert!(time_matches("0", "100", Some("0")));
        assert!(!time_matches("0", "100", Some("1")));
        assert!(time_matches("0", "100", None) && time_matches("0", "400", None));
        assert!(time_matches("500", "400", Some("1")));
        assert!(time_matches("500", "500", Some("0")));
        assert!(time_matches("1000000", "102000", Some("1")));
        assert!(!time_matches("24000", "400", Some("1")));
        assert!(!time_matches("x", "400", Some("1")));
    }

    fn set_mode(path: &Path, mode: u32) {
        let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
        fs::set_permissions(path, mode).unwrap();
    }

    fn no_snapshot(id: &str) -> WarningToRaise {
        ("no-bios-snapshot".to_owned(), id.to_owned())
    }

    /// The start goes on with the other Channels, and `take` names the attribute.
    #[test]
    fn a_channel_with_an_attribute_that_cannot_be_read_is_skipped() {
        for attribute in ["pwm3_enable", "pwm3_start"] {
            let env = Env::new(&format!("unreadable-{attribute}"));
            fs::write(env.fake.attr_path("nct6798", attribute), [0xff, 0xfe]).unwrap();
            let error = take(&env.discovery.channels, env.board.clone(), 1)
                .unwrap_err()
                .to_string();
            assert!(error.contains(attribute), "{error}");

            assert!(env.prepare().contains(&no_snapshot("nct6798_pwm3")));
            let snapshot = read_snapshot(&env.store()).unwrap();
            let numbers: Vec<_> = env
                .chip(&snapshot)
                .channels
                .iter()
                .map(|c| c.channel)
                .collect();
            assert_eq!(numbers, [1, 2, 4, 5, 6, 7]);
            assert!(!env.lease().exists());
        }
    }

    /// `corsair-psu` has `pwm1` and `pwm1_enable` at 0444, `dell-smm-hwmon` has `pwm1_enable` at
    /// 0200.
    #[test]
    fn a_chip_whose_channel_cannot_be_controlled_does_not_stop_the_start() {
        let mut env = Env::new("read-only-chips");
        let attrs = [("pwm1", "96"), ("pwm1_enable", "2")];
        for (index, name, driver) in [
            (20, "corsairpsu", "corsair-psu"),
            (21, "dell_smm", "dell-smm-hwmon"),
        ] {
            let device = format!("devices/platform/{driver}");
            env.fake
                .add_hwmon(index, name, &device, Some(driver), &attrs);
        }
        set_mode(&env.fake.attr_path("corsairpsu", "pwm1"), 0o444);
        set_mode(&env.fake.attr_path("corsairpsu", "pwm1_enable"), 0o444);
        set_mode(&env.fake.attr_path("dell_smm", "pwm1_enable"), 0o200);
        env.discovery = discover(&env.fake.sysfs(), None, &Default::default()).unwrap();
        assert_eq!(env.discovery.channels.len(), 9);

        let warnings = env.prepare();
        assert!(warnings.contains(&no_snapshot("corsairpsu_pwm1")));
        assert!(warnings.contains(&no_snapshot("dell_smm_pwm1")));
        let snapshot = read_snapshot(&env.store()).unwrap();
        assert_eq!(snapshot.chips.len(), 1);
        assert_eq!(env.chip(&snapshot).channels.len(), 7);
    }

    #[test]
    fn fallback_counts_failed_writes() {
        let env = Env::new("fallback-fail");
        env.lease().create("boot", 1).unwrap();
        let path = env.fake.attr_path("nct6798", "pwm3");
        let mut mode = fs::metadata(&path).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o444);
        fs::set_permissions(&path, mode).unwrap();
        assert_eq!(
            restore_bios(&env.paths()).unwrap(),
            RestoreOutcome::Fallback {
                channels: 7,
                failed: 1
            }
        );
    }

    #[test]
    fn restore_bios_without_lease_changes_nothing() {
        let env = Env::new("nolease");
        let before = env.pwm_files();
        assert_eq!(restore_bios(&env.paths()).unwrap(), RestoreOutcome::NoLease);
        assert_eq!(Env::diff(&env.pwm_files(), &before), Vec::<String>::new());
        assert!(fs::read_dir(&env.state).unwrap().next().is_none());
    }

    #[test]
    fn restore_bios_without_snapshot_sets_raw_255() {
        let env = Env::new("nosnapshot");
        env.lease().create("boot", 1).unwrap();
        let before = env.pwm_files();
        assert_eq!(
            restore_bios(&env.paths()).unwrap(),
            RestoreOutcome::Fallback {
                channels: 7,
                failed: 0
            }
        );
        let after = env.pwm_files();
        let chip = env.chip_dir();
        for (path, value) in &after {
            let name = path.file_name().unwrap().to_string_lossy();
            if path.parent() == Some(chip.as_path()) {
                if name.len() == 4 {
                    assert_eq!(value, "255", "{name}");
                } else if name.ends_with("_enable") {
                    assert_eq!(value, "1", "{name}");
                } else {
                    assert_eq!(value, &before[path], "{name}");
                }
            } else {
                assert_eq!(value, &before[path], "GPU {name}");
            }
        }
        assert!(env.lease().exists());
        // The next start raises `state-fallback`.
        assert_eq!(
            env.prepare(),
            [("state-fallback".to_owned(), String::new())]
        );
    }

    #[test]
    fn restore_to_manual_leaves_the_automatic_mode_before_the_pwm_write() {
        let env = Env::new("manual-from-auto");
        env.prepare();
        let mut snapshot = env.store().load::<BiosSnapshot>(SNAPSHOT_FILE).value;
        // Channel 1 manual at raw 96 in the snapshot (BIOS "full manual" with a fixed Duty).
        let chip = snapshot
            .chips
            .iter_mut()
            .find(|c| c.hwmon_name == "nct6798")
            .unwrap();
        for (name, value) in &mut chip.channels[0].attributes {
            match name.as_str() {
                "pwm1_enable" => *value = "1".to_owned(),
                "pwm1" => *value = "96".to_owned(),
                _ => {}
            }
        }
        chip.channels.truncate(1);
        // Someone put the Channel on a chip curve: `echo 5 > pwm1_enable`, the chip runs it at 200.
        let dir = env.chip_dir();
        write_attr(&dir, "pwm1_enable", "5").unwrap();
        write_attr(&dir, "pwm1", "200").unwrap();
        let report = restore_with(&env.fake.sysfs(), &snapshot, &mut |dir, name, value| {
            busy_write(dir, name, value)
        });
        assert_eq!(read_attr(&dir, "pwm1_enable").unwrap(), "1");
        assert_eq!(
            read_attr(&dir, "pwm1").unwrap(),
            "96",
            "manual mode at the last curve Duty, problems {:?}",
            report.problems
        );
        assert!(report.matched, "{:?}", report.problems);
    }

    #[test]
    fn restore_to_automatic_writes_the_snapshot_duty_before_the_mode() {
        let env = Env::new("enable-fails");
        env.prepare();
        let snapshot = env.store().load::<BiosSnapshot>(SNAPSHOT_FILE).value;
        let channel = &env.chip(&snapshot).channels[0];
        assert!(!channel.manual_at_snapshot);
        let bios_raw = channel
            .attributes
            .iter()
            .find(|(n, _)| n == "pwm1")
            .unwrap()
            .1
            .clone();
        // The daemon stopped the fan (zero-RPM curve): manual mode at raw 0.
        let dir = env.chip_dir();
        write_attr(&dir, "pwm1_enable", "1").unwrap();
        write_attr(&dir, "pwm1", "0").unwrap();
        let report = restore_with(&env.fake.sysfs(), &snapshot, &mut |dir, name, value| {
            if name == "pwm1_enable" {
                return Err(io::Error::from_raw_os_error(libc::EIO));
            }
            busy_write(dir, name, value)
        });
        assert!(!report.matched);
        // In manual mode the chip takes `pwm1`, so a failed mode write leaves the snapshot Duty.
        assert_eq!(
            read_attr(&dir, "pwm1").unwrap(),
            bios_raw,
            "the fan stays stopped after the daemon exits"
        );
    }
}
