//! Rediscovery. A hwmon chip can appear after the daemon starts (`asus_ec_sensors` loads late).
//! A new chip gets its source tasks and its sensors join the Inputs. A chip with Channels
//! (`nct6775` can load late too) can make the daemon restart, because the BIOS snapshot and the
//! takeover belong to the start. `LateChannels` holds the conditions. A chip that comes back in
//! another hwmon directory is no new chip: `ChipDirs` gets its new directory.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nicecooling_core::clock::Clock;
use nicecooling_hwmon::board::BoardFile;
use nicecooling_hwmon::discovery::{Channel, Discovery, discover_with};
use nicecooling_hwmon::identity::DeviceIdentity;
use nicecooling_hwmon::sysfs::Sysfs;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::dbus::{Hub, sensor_meta};
use crate::lease::Lease;
use crate::snapshot::BiosSnapshot;
use crate::sources::hwmon::{ChipDirs, chip_readers, spawn_source};
use crate::state::atomic::write_atomic;
use crate::state::{Identity, identities_of, known_prefixes};
use crate::value_table::ValueTable;

/// The default time between two scans of `class/hwmon`.
pub const RESCAN_PERIOD: Duration = Duration::from_secs(10);
/// The daemon restarts only for a late Channel that a scan first saw in this time after its start.
const RESTART_WINDOW: Duration = Duration::from_secs(120);
/// Holds the id of the boot in which the daemon last restarted for a late Channel.
const RESTART_FILE: &str = "late-restart.json";

/// A Channel that the start did not take over.
pub struct LateChannel {
    pub id: String,
    /// Why a new start would not control it.
    pub refused: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct RestartFile {
    schema_version: u32,
    boot_id: String,
}

/// Decides whether the daemon restarts to control the late Channels.
pub struct LateChannels {
    path: PathBuf,
    boot_id: String,
    clock: Arc<dyn Clock>,
    started: Duration,
    /// The Channels that a scan first saw in time. An id stays: a later scan can miss the Channel.
    in_time: BTreeSet<String>,
    /// The Channels that have the journal line of a wait.
    announced: BTreeSet<String>,
    /// The Channels that have the journal line of a refusal.
    reported: BTreeSet<String>,
}

impl LateChannels {
    /// `clock` is the clock of the tick, and the daemon starts now.
    pub fn new(state_dir: &Path, boot_id: String, clock: Arc<dyn Clock>) -> Self {
        Self {
            path: state_dir.join(RESTART_FILE),
            boot_id,
            started: clock.now(),
            clock,
            in_time: BTreeSet::new(),
            announced: BTreeSet::new(),
            reported: BTreeSet::new(),
        }
    }

    /// True when the daemon ends now for a restart. The boot id is on disk then, so a chip that
    /// comes and goes cannot restart the daemon again in this boot. `late` holds the late Channels
    /// of one scan. With a reason in `hold` the answer waits for the next scan.
    pub fn restart(&mut self, late: &[LateChannel], hold: Option<&str>) -> bool {
        const ASK: &str = "restart the daemon to control it";
        if late.is_empty() {
            return false;
        }
        if self.clock.now().saturating_sub(self.started) <= RESTART_WINDOW {
            self.in_time.extend(late.iter().map(|c| c.id.clone()));
        }
        let again = self.restarted_in_this_boot();
        let mut wanted = BTreeSet::new();
        for channel in late {
            let id = &channel.id;
            if let Some(reason) = &channel.refused {
                self.report(id, reason);
            } else if again {
                self.report(
                    id,
                    &format!("{ASK}: the daemon restarted for a late Channel in this boot"),
                );
            } else if !self.in_time.contains(id) {
                self.report(
                    id,
                    &format!("{ASK}: it appeared more than 2 minutes after the start"),
                );
            } else {
                wanted.insert(id.clone());
            }
        }
        if wanted.is_empty() {
            return false;
        }
        if let Some(reason) = hold {
            for id in &wanted {
                if self.announced.insert(id.clone()) {
                    eprintln!(
                        "nicecoolingd: the Channel {id} waits for a restart of the daemon: {reason}"
                    );
                }
            }
            return false;
        }
        if let Err(e) = self.note_restart() {
            for id in &wanted {
                self.report(id, &format!("{ASK}: {RESTART_FILE} is not written: {e}"));
            }
            return false;
        }
        true
    }

    fn restarted_in_this_boot(&self) -> bool {
        fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<RestartFile>(&bytes).ok())
            .is_some_and(|file| file.boot_id == self.boot_id)
    }

    fn note_restart(&self) -> io::Result<()> {
        let file = RestartFile {
            schema_version: 1,
            boot_id: self.boot_id.clone(),
        };
        write_atomic(
            &self.path,
            &serde_json::to_vec(&file).map_err(io::Error::other)?,
        )?;
        if self.restarted_in_this_boot() {
            Ok(())
        } else {
            Err(io::Error::other("it does not read back"))
        }
    }

    /// One journal line for each Channel.
    fn report(&mut self, id: &str, reason: &str) {
        if self.reported.insert(id.to_owned()) {
            eprintln!("nicecoolingd: the Channel {id} is not under control, {reason}");
        }
    }
}

pub struct Rescan {
    pub sysfs: Sysfs,
    pub board: Option<BoardFile>,
    pub names: BTreeMap<String, String>,
    /// The identities that the daemon knows.
    pub identities: BTreeMap<String, Identity>,
    /// The sensor ids that have a source.
    pub sensors: BTreeSet<String>,
    /// The Channels of the start that the daemon can control.
    pub controlled: BTreeSet<String>,
    /// The other Channels of the start. The start wrote their journal line.
    pub skipped: BTreeSet<String>,
    /// The BIOS snapshot of the start.
    pub snapshot: BiosSnapshot,
    /// The snapshot loaded from its last-known-good copy.
    pub snapshot_is_copy: bool,
    pub lease: Lease,
    /// Each chip of a source or a Channel, by the directory where it was found first.
    pub chips: BTreeMap<PathBuf, DeviceIdentity>,
    pub dirs: ChipDirs,
    /// Gets the late Channels of each scan.
    pub late: mpsc::Sender<Vec<LateChannel>>,
    pub hub: Arc<Hub>,
    pub values: ValueTable,
    pub clock: Arc<dyn Clock>,
    pub source_period: Duration,
    pub period: Duration,
}

/// Aborts the source tasks that the rescan started when the rescan task ends.
#[derive(Default)]
struct Sources(Vec<JoinHandle<()>>);

impl Drop for Sources {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

/// The hwmon directories of a discovery and their chips.
pub fn chips_of(found: &Discovery) -> BTreeMap<PathBuf, DeviceIdentity> {
    let channels = found.channels.iter().map(|c| (&c.dir, &c.device));
    let sensors = found.sensors.iter().map(|s| (&s.dir, &s.device));
    channels
        .chain(sensors)
        .map(|(dir, device)| (dir.clone(), device.clone()))
        .collect()
}

impl Rescan {
    /// Gives each chip that the scan does not show in its current directory the one where it is.
    fn follow_chips(&self, found: &Discovery) {
        let found = chips_of(found);
        for (first, device) in &self.chips {
            if found.get(&self.dirs.current(first)) != Some(device)
                && let Some((dir, _)) = found.iter().find(|(_, d)| *d == device)
            {
                self.dirs.set(first, dir);
            }
        }
    }

    /// Why a new start would not control a Channel.
    fn refusal(&self, channel: &Channel, found: &Discovery) -> Option<String> {
        if self
            .snapshot
            .channel(&channel.device, channel.number)
            .is_some()
        {
            return None;
        }
        if self.snapshot_is_copy {
            // A restart can end the lease, and the new start would take this Channel as it is now.
            return Some(
                "the BIOS snapshot loaded from its copy, and the copy does not hold it".to_owned(),
            );
        }
        self.snapshot
            .new_entry(channel, &found.channels, &self.lease)
            .err()
            .map(|e| format!("the BIOS snapshot cannot hold it: {e}"))
    }

    /// The Channels of a scan that the start did not take over.
    fn late_channels(&self, found: &Discovery) -> Vec<LateChannel> {
        found
            .channels
            .iter()
            .filter(|c| !self.controlled.contains(&c.id))
            .map(|c| LateChannel {
                id: c.id.clone(),
                refused: self.refusal(c, found),
            })
            .filter(|late| late.refused.is_none() || !self.skipped.contains(&late.id))
            .collect()
    }

    fn scan(&self) -> io::Result<(Discovery, Vec<LateChannel>)> {
        let known = known_prefixes(&self.identities);
        let found = discover_with(&self.sysfs, self.board.as_ref(), &self.names, &known)?;
        self.follow_chips(&found);
        let late = self.late_channels(&found);
        Ok((found, late))
    }

    pub fn spawn(self) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut rescan = self;
            let mut sources = Sources::default();
            let mut interval = tokio::time::interval_at(
                tokio::time::Instant::now() + rescan.period,
                rescan.period,
            );
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                // Reading `class/hwmon` can block on a device, so it stays off the runtime.
                let Ok((back, result)) = tokio::task::spawn_blocking(move || {
                    let result = rescan.scan();
                    (rescan, result)
                })
                .await
                else {
                    return;
                };
                rescan = back;
                let Ok((found, late)) = result else { continue };
                // A full queue holds the Channels of the scan before.
                let _ = rescan.late.try_send(late);
                sources.0.extend(rescan.add(found));
            }
        })
    }

    /// Starts the sources of the sensors that are new. Returns their tasks.
    fn add(&mut self, found: Discovery) -> Vec<JoinHandle<()>> {
        let fresh = Discovery {
            channels: Vec::new(),
            sensors: found
                .sensors
                .iter()
                .filter(|s| !self.sensors.contains(&s.id))
                .cloned()
                .collect(),
        };
        let identities: BTreeMap<_, _> = identities_of(&found)
            .into_iter()
            .filter(|(id, _)| !self.identities.contains_key(id))
            .collect();
        if fresh.sensors.is_empty() && identities.is_empty() {
            return Vec::new();
        }
        self.chips.extend(chips_of(&fresh));
        let tasks = chip_readers(&fresh, &self.dirs)
            .into_iter()
            .map(|reader| {
                spawn_source(
                    reader,
                    self.values.clone(),
                    self.clock.clone(),
                    self.source_period,
                )
                .task
            })
            .collect();
        self.sensors
            .extend(fresh.sensors.iter().map(|s| s.id.clone()));
        self.identities.extend(identities.clone());
        self.hub
            .add_sensors(fresh.sensors.iter().map(sensor_meta).collect(), identities);
        tasks
    }
}
