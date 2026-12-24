# Fan control

## Purpose

Defines the failure model of the daemon, how it runs Curves in software, how it protects the pump and keeps its Channel writes correct, and how it gives the Channels back to the Board with the BIOS snapshot.

## ADDED Requirements

### Requirement: Source tasks and value table
The daemon SHALL read each source in its own task and publish timestamped values to a value table. The sources are each hwmon chip, the Leakshield HID interface and the Leakshield bulk interface. The safety tick SHALL read only the value table and SHALL NOT wait on device I/O.

#### Scenario: Stuck device
- **WHEN** a source task blocks on a device read
- **THEN** the tick still runs every second and does not wait for that task

### Requirement: Stale value counts as no value
A value in the value table that is older than 3 seconds SHALL count as no value.

#### Scenario: Stuck Input
- **WHEN** the task of the Input sensor of a Curve publishes no value for 4 seconds
- **THEN** the Input has no value and the Lost Input rule applies

### Requirement: First tick after a pause
A pause is a suspend of the PC (the suspended time grows by 1 second or more between two ticks), or a gap of more than 2 seconds between two ticks. A value stamped before the end of the last pause SHALL count as no value in every later tick, also a Graph sensor value until the app sends a new one. The first tick after a pause SHALL wait at most 2 seconds for each sensor to read again, with no Warning if it does. Timers SHALL count the tick clock, which does not count a suspend.

#### Scenario: Resume from suspend
- **WHEN** the PC resumes after 6 hours of suspend and the Input sensor of a Curve reads 31.5 degC within 2 seconds
- **THEN** the Curve uses 31.5 degC and the daemon raises no `lost-input` Warning

#### Scenario: Suspend with no gap in the tick clock
- **WHEN** the tick clock advances 1 second, the suspended time grows by 6 hours and the Input sensor does not read within 2 seconds
- **THEN** the Input has no value, though its last value is 1 second old, and the Lost Input rule applies

#### Scenario: Sensor gone after the pause
- **WHEN** the PC resumes and the Input sensor of a Curve does not read within 2 seconds
- **THEN** the Input has no value and the Lost Input rule applies

#### Scenario: Value from before the pause
- **WHEN** the app sent 46.2 for a Graph sensor 1 second before a suspend and the PC resumes, with a gap of 0.5 seconds in the tick clock
- **THEN** the Graph sensor has no value in the first, the second and the third tick after the resume, until the app sends a new value

#### Scenario: Noise in the suspended time
- **WHEN** the suspended time grows by 0.9 seconds between two ticks
- **THEN** the tick is no pause and keeps its values

### Requirement: Watchdog and restart
The systemd unit SHALL use `Type=notify`, `WatchdogSec=10s`, `TimeoutAbortSec=5s`, `Restart=on-failure` and `RestartSec=2s`. Its `[Unit]` section SHALL set `StartLimitIntervalSec=60s` and `StartLimitBurst=5`. The tick SHALL ping the watchdog after stages 1 to 10 of the tick order. `ExecStopPost=/usr/libexec/nicecoolingd --restore-bios` SHALL restore the BIOS snapshot.

#### Scenario: Tick hangs
- **WHEN** the tick does not reach the watchdog ping for 10 seconds
- **THEN** systemd sends SIGABRT, kills the daemon after 5 more seconds if it still runs, and the restore step runs

#### Scenario: Frozen daemon
- **WHEN** the daemon process is frozen with SIGSTOP
- **THEN** at most 15 seconds after the last ping systemd kills it, and the Channels have their BIOS snapshot attributes within 20 seconds

#### Scenario: Restart limit reached
- **WHEN** the daemon fails 6 times within 60 seconds
- **THEN** systemd stops restarting it and the Channels have their BIOS snapshot attributes

### Requirement: Tick order
Every second the daemon SHALL run these stages in order: read the value table; compute Derived sensors and calibrated flows; evaluate the Alarms; evaluate the Profile rules; compute each Curve from its smoothed Input; apply the Duty step limit; apply the Pump floor; apply the overrides; reconcile and write each Channel; send the Feed message; ping the watchdog.

#### Scenario: Override after the step limit
- **WHEN** the tick applies the pump stop override
- **THEN** the override sets 100% after the step limit and the Pump floor stage

### Requirement: Software Curves
The daemon SHALL compute each Curve in software every second and set the Duty of its Channel. A Curve SHALL interpolate linearly between its points.

#### Scenario: Duty between two points
- **WHEN** a Curve has the points 40 C = 30% and 60 C = 70% and its Input reads 50 C
- **THEN** the daemon sets the Duty to 50%

#### Scenario: Input outside the Curve
- **WHEN** the Input is below the first point or above the last point
- **THEN** the Duty equals the Duty of the nearest point

### Requirement: Input smoothing
A Curve SHALL read its Input through a moving average. The default window is 5 seconds, and the user SHALL be able to change it per Curve.

#### Scenario: Short spike
- **WHEN** the Input jumps from 40 C to 70 C for one second and goes back to 40 C
- **THEN** the Curve sees at most 46 C

### Requirement: Duty step limit
The Duty of a Channel under a Curve SHALL change by at most a fixed step per second. The default step is 5%, and the user SHALL be able to change it per Curve. The overrides Lost Input and pump stop SHALL bypass the step limit. When an override ends, the step limit SHALL ramp the Duty down from 100%.

#### Scenario: Large change
- **WHEN** the Curve computes 80% and the current Duty is 40%
- **THEN** the Duty reaches 80% after 8 seconds, in steps of 5%

#### Scenario: Override ignores the step limit
- **WHEN** an override sets 100% while the Duty is 40%
- **THEN** the Duty is 100% in the same tick

#### Scenario: Override ends
- **WHEN** an override ends and the Curve computes 40%
- **THEN** the Duty falls from 100% in steps of 5% per second

### Requirement: Lost Input
When the Input of a Curve has no value, the daemon SHALL set the Channel to 100%. It SHALL raise a Warning until the Input has a value again.

#### Scenario: Probe disconnected
- **WHEN** the water temperature sensor of a Curve stops giving values
- **THEN** the Channel goes to 100% and a lost-Input Warning is raised

#### Scenario: Input returns
- **WHEN** the Input gives a value again
- **THEN** the Warning closes and the Curve controls the Channel again

#### Scenario: Graph sensor not fed
- **WHEN** the Input of a Curve is a Graph sensor and the app sends no value for 4 seconds
- **THEN** the Channel goes to 100% and a lost-Input Warning is raised

### Requirement: Pump floor
The daemon SHALL apply the Pump floor of each Loop after the Duty step limit. Neither a Curve nor a fixed Duty SHALL set the Duty of a Pump channel below it.

#### Scenario: Curve below the floor
- **WHEN** the Pump floor is 40% and a Curve computes 20%
- **THEN** the daemon sets the Duty to 40%

#### Scenario: Fixed Duty below the floor
- **WHEN** the Pump floor is 40% and the user sets a fixed Duty of 20% on the Pump channel
- **THEN** the daemon sets the Duty to 40%

### Requirement: Reconcile Channel writes
Each tick, the daemon SHALL read back `pwmN` and `pwmN_enable` of each Channel it controls. A mismatch is a `pwmN` that differs from the desired raw value, or a mode that is not manual. The daemon SHALL write a Channel on a mismatch. A Channel in manual mode at raw 255 reads `pwmN_enable` 0, and the daemon SHALL treat enable 0 with raw 255 as manual at 255. Three mismatches in 60 seconds SHALL raise an "another writer" Warning.

#### Scenario: Manual at 255
- **WHEN** a Channel is at raw 255 and `pwmN_enable` reads 0
- **THEN** the daemon counts no mismatch for a desired Duty of 100%

### Requirement: Duty to raw value
The daemon SHALL convert a Duty to the raw value `round(duty * 255 / 100)`, half away from zero, clamped to 0-255.

#### Scenario: Rounding
- **WHEN** the desired Duty is 50%
- **THEN** the daemon writes the raw value 128

#### Scenario: Constant Duty
- **WHEN** a Curve gives the same Duty for 10 ticks and the read-back matches
- **THEN** the daemon writes the Channel once

#### Scenario: Another writer
- **WHEN** another tool changes `pwmN` and the daemon corrects it three times in 60 seconds
- **THEN** the daemon raises an "another writer" Warning

#### Scenario: Resume
- **WHEN** the PC resumes from suspend and the Board reset a Channel
- **THEN** the daemon writes the desired Duty to that Channel within one tick

### Requirement: Take control of Channels
The daemon SHALL put each Channel that a Curve controls in manual mode and set its Duty. Manual mode SHALL mean `pwmN_enable` = 1. A Hardware curve cannot read the Leakshield, the GPU or a Derived sensor.

#### Scenario: Channel under a Curve
- **WHEN** the daemon activates a Curve on a Channel
- **THEN** the Channel is in manual mode and follows the Duty of the Curve

### Requirement: GPU fans are never written
The daemon SHALL NOT write any `pwmN` attribute of a hwmon device whose driver is `amdgpu`, `radeon`, `nouveau`, `i915`, `xe` or `aquacomputer_d5next`, or of a hwmon device that has no driver and is not below `devices/virtual/`. The BIOS snapshot, the takeover, the restore and the pump stop SHALL exclude those devices.

#### Scenario: GPU node with pwm1
- **WHEN** the fake tree has an `amdgpu` hwmon device with `pwm1` and the pump stop override runs
- **THEN** the daemon writes no attribute of that device and the BIOS snapshot holds none of its attributes

#### Scenario: GPU driver unloads during a scan
- **WHEN** the kernel removed the `driver` link of a GPU and its hwmon device with `pwm1` still exists
- **THEN** the scan finds its sensors and no Channel

### Requirement: Channels without a Curve stay on the Board
The daemon SHALL NOT take control of a Channel that has no Curve and no fixed Duty. That Channel SHALL stay on its Hardware curve, except while the pump stop override runs.

#### Scenario: Unused Channel
- **WHEN** the CPU Fan Channel has no Curve and no fixed Duty
- **THEN** the daemon does not write it and the chip runs its Hardware curve

### Requirement: Channels that an earlier run left in manual mode
When the daemon starts and a takeover lease exists, it SHALL restore the BIOS snapshot entry of each Channel that has an entry and that has no Curve and no fixed Duty. It SHALL do this in the first tick, unless the pump stop override runs. Without a lease it SHALL NOT write those Channels.

#### Scenario: Start after a restore that did not match
- **WHEN** `--restore-bios` left `nct6798_pwm1` in manual mode at raw 255, the lease exists, and the active Profile has no Curve and no fixed Duty for that Channel
- **THEN** the first tick restores the snapshot entry of `nct6798_pwm1`, and `pwm1_enable` reads 5 again

#### Scenario: Start after a crash without a restore
- **WHEN** the daemon died while a Curve controlled `nct6798_pwm1`, no restore ran, and the next start has a Profile without control of that Channel
- **THEN** the first tick restores the snapshot entry of `nct6798_pwm1`

### Requirement: BIOS snapshot
Before the daemon takes control, it SHALL save the BIOS snapshot of every writable attribute of every Channel that the snapshot can hold. It SHALL write a takeover lease file before the first manual write. It SHALL refresh the snapshot only when no lease exists.

#### Scenario: First start
- **WHEN** the daemon starts and no snapshot exists
- **THEN** it saves the snapshot before it changes any Channel

#### Scenario: Restart while in control
- **WHEN** the daemon restarts after a crash and a lease exists
- **THEN** the daemon keeps the existing entries of the snapshot unchanged

#### Scenario: First start with a manual Channel
- **WHEN** the daemon starts with no snapshot and a Channel already in manual mode
- **THEN** it takes the snapshot, marks that Channel "manual at snapshot" and raises a Warning

### Requirement: Channel that the BIOS snapshot lacks
With a lease, the daemon SHALL keep each entry of the snapshot unchanged and SHALL add an entry for each Channel that it lacks, except when the snapshot loaded from its last-known-good copy, or when the snapshot has a chip with the same hwmon name that is not present. A Channel whose `pwmN` or `pwmN_enable` is not writable, or with a writable attribute that cannot be read, SHALL get no entry. The daemon SHALL start without it, raise the Warning `no-bios-snapshot` for it and not control it.

#### Scenario: New Channel while a lease exists
- **WHEN** a restore did not find a device, the lease stayed, and the next start finds a Channel that the snapshot lacks
- **THEN** the daemon adds the entry of that Channel to the snapshot and can control it

#### Scenario: USB chip that enumerated again under control
- **WHEN** the daemon died while it controlled a USB chip, and the next start finds a lease, no chip at the old device path and a chip with the same hwmon name at another one
- **THEN** the daemon adds no entry for the new chip, because its value can be a Duty of the daemon, and raises `no-bios-snapshot` for its Channels
- **AND** the journal line of each Channel says to stop the daemon, remove power from the controller, delete the lease file by its full path and start the daemon

#### Scenario: Chip with a read-only Channel
- **WHEN** the `corsair-psu` driver exposes `pwm1` and `pwm1_enable` with mode 0444 next to the `nct6798` chip
- **THEN** the daemon starts, controls the Channels of `nct6798`, and raises `no-bios-snapshot` for the Channel of the power supply

### Requirement: Chip that loads after the start
The daemon SHALL look for new hwmon chips every 10 seconds. A late Channel is one that a scan finds and that the start did not take over. For a late Channel, the daemon SHALL end with exit status 75 under the conditions below, and the unit SHALL restart it, so that the new start takes the Channel into the BIOS snapshot. A chip with sensors only SHALL join with no restart. The unit SHALL start after `lm_sensors.service` and `lm-sensors.service`.

#### Scenario: Driver of the Super I/O chip loads late
- **WHEN** the daemon starts at second 0, the `nct6775` driver loads at second 1 and the active Profile has a Curve for `nct6798_pwm6`
- **THEN** the daemon ends with exit status 75 by second 12, systemd starts it again 2 seconds later, and the Curve controls `nct6798_pwm6`

#### Scenario: Sensor chip loads late
- **WHEN** the `asusec` chip appears 30 seconds after the start and has no Channel
- **THEN** its sensors join the Inputs and the daemon does not restart

### Requirement: Conditions of the restart for a late Channel
The daemon SHALL restart for a late Channel only when a scan first saw it at most 2 minutes after the start, no such restart happened in this boot, and the BIOS snapshot holds it or can add it. A snapshot that loaded from its last-known-good copy SHALL add none. It SHALL write the boot id to `late-restart.json` before it ends, and SHALL NOT end without that file.

#### Scenario: Read that fails at the start
- **WHEN** one read of `nct6798_pwm1_enable` fails at the start and the first scan can read it
- **THEN** the daemon restarts, and the new start controls the Channel

#### Scenario: Channel with an entry
- **WHEN** a lease exists, the snapshot holds `nct6799_pwm1`, another chip with the hwmon name `nct6799` of the snapshot is not present, and `nct6799_pwm1` appears 10 seconds after the start
- **THEN** the daemon restarts, and the new start controls the Channel

#### Scenario: Snapshot from its copy
- **WHEN** the snapshot loaded from its last-known-good copy and a Channel without an entry appears 10 seconds after the start
- **THEN** the daemon keeps running, does not write that Channel, and writes one journal line for it

### Requirement: Late Channel without a restart
When a condition of the restart fails, the daemon SHALL keep running without control of the late Channel. It SHALL write one journal line for it that names the reason. The line SHALL ask for a restart, except when the snapshot cannot hold the Channel. A Channel whose snapshot already failed at the start SHALL get no second line for it.

#### Scenario: Chip appears long after the start
- **WHEN** a chip with the Channel `nct6799_pwm1` appears 121 seconds after the start
- **THEN** the daemon keeps running, does not control `nct6799_pwm1`, and writes one journal line for it

#### Scenario: Chip that comes and goes
- **WHEN** the daemon restarted for a late Channel, and another late Channel appears in the same boot
- **THEN** the daemon keeps running, does not control that Channel, and writes one journal line for it

#### Scenario: Marker file not writable
- **WHEN** a Channel appears 10 seconds after the start and `late-restart.json` cannot be written
- **THEN** the daemon keeps running and writes one journal line for the Channel

#### Scenario: Late Channel that the snapshot cannot hold
- **WHEN** a chip with `pwm1_enable` at mode 0200 appears 10 seconds after the start
- **THEN** the daemon keeps running and writes one journal line for the Channel

### Requirement: Restart for a late Channel waits
While a poweroff is pending or called, the Alarm `pump-stop` is active, or a Leakshield write or save-settings command is pending, the daemon SHALL NOT restart for a late Channel, and SHALL check again at the next scan. It SHALL write one journal line for the Channel that names what it waits for. A Channel that a scan saw in the first 2 minutes SHALL stay eligible, also when a later scan misses it. Any other Alarm SHALL NOT hold the restart.

#### Scenario: Late Channel during a poweroff countdown
- **WHEN** a Channel appears 10 seconds after the start while a countdown of 300 seconds runs, and the user cancels the poweroff 200 seconds after the start
- **THEN** the countdown runs without a restart, and the daemon ends with exit status 75 at the first scan after the cancel, also when the Alarm stays active

#### Scenario: Late Channel that a scan misses during the wait
- **WHEN** a scan sees a Channel 100 seconds after the start during a countdown, the next scans miss it, it comes back 700 seconds after the start, and the user then cancels the poweroff
- **THEN** the daemon ends with exit status 75 at the next scan

#### Scenario: Leakshield Alarm that stays
- **WHEN** the Alarm `leakshield.system-alarm` with the response `notify` is active for the whole boot and a Channel appears 10 seconds after the start
- **THEN** the daemon ends with exit status 75 at the next scan

#### Scenario: Pump stop that never clears
- **WHEN** `pump-stop` with the response `notify` stays active and a Channel appears 10 seconds after the start
- **THEN** the daemon does not restart, each Channel of the start stays at 100%, and the late Channel stays on its Hardware curve

#### Scenario: Late Channel during a Leakshield write
- **WHEN** a Channel appears 1 second after a report 3 write
- **THEN** the daemon sends the save-settings command 4 seconds after the write and restarts at a scan after it

### Requirement: Configured Channel that the hardware does not have
When the active Profile controls a Channel that the hardware does not have, at the start or later, the daemon SHALL raise the Warning `missing-channel` with the Channel as its source, and SHALL NOT write that Channel. A device error that stays the same from tick to tick SHALL give one journal line.

#### Scenario: Driver not loaded
- **WHEN** the active Profile has a Curve for `nct6798_pwm6` and no `nct6798` chip exists for 3 days
- **THEN** the Warning `missing-channel` for `nct6798_pwm6` is active and the journal has one line for it

### Requirement: Chip that comes back after a driver reload
A chip with the same hwmon name and device path SHALL be the same chip, also in another hwmon directory. By the next scan after it is back, the Warning `missing-channel` SHALL clear, its sensors SHALL give values again, and the daemon SHALL control its Channels again without a restart.

#### Scenario: Driver reload
- **WHEN** the `nct6775` driver unloads 1 hour after the start while a Curve holds `nct6798_pwm6` at 20%, and loads again as `hwmon12` in place of `hwmon9`
- **THEN** `missing-channel` is active while the chip is away, and within 10 seconds after it is back the Curve controls `nct6798_pwm6` and its tachometer reads again

### Requirement: Unreadable state
When the daemon state file and its last-known-good copy both fail to load, the daemon SHALL start without Curves, leave every Channel on its Hardware curve, keep the unreadable files, and raise a Warning.

#### Scenario: Both copies corrupt
- **WHEN** the state file and the last-known-good copy both fail to parse at start
- **THEN** no Channel is in manual mode, the broken files stay on disk, and the `state-fallback` Warning is raised

### Requirement: Restore the BIOS snapshot
When the daemon stops, and after a crash, the system SHALL write the BIOS snapshot back to every Channel. The daemon SHALL remove the takeover lease only after a restore whose read-back matches the snapshot.

#### Scenario: Normal stop
- **WHEN** the service stops
- **THEN** every Channel has its snapshot attributes again and the lease is gone

#### Scenario: Crash
- **WHEN** the daemon process dies
- **THEN** the restore step still runs and writes the snapshot back

#### Scenario: Values that the driver does not store
- **WHEN** the snapshot has `pwm1_floor` 0, the chip reads 1, and the `nct6775` driver stores the written 0 as 1 and reports 0 after a refresh of its cache
- **THEN** the read-back matches at 1 and at 0, the Channel keeps its Hardware curve and the lease is gone

#### Scenario: Restore does not match
- **WHEN** the read-back after a restore differs from the snapshot
- **THEN** the lease stays and the next start does not refresh the snapshot

#### Scenario: A Channel stays off its snapshot at the stop
- **WHEN** `nicecoolingd --restore-bios` restores a Channel and its read-back differs from the snapshot
- **THEN** that Channel is in manual mode at raw 255 and the command exits with an error

#### Scenario: Restore from an automatic mode
- **WHEN** a Channel reads `pwmN_enable` 2 or more at restore time
- **THEN** the restore writes no `pwmN` while the Channel is in an automatic mode

#### Scenario: Restore command without a lease
- **WHEN** `nicecoolingd --restore-bios` runs and no lease exists
- **THEN** it changes nothing and exits 0

#### Scenario: Restore command without a snapshot
- **WHEN** `nicecoolingd --restore-bios` runs, a lease exists, and neither the snapshot nor its copy can be read
- **THEN** every controlled Channel goes to manual mode at raw 255 and the `state-fallback` Warning is raised
