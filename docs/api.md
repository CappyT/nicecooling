# D-Bus API contract

`crates/nicecooling-api/dbus/io.github.cappyt.NiceCooling1.xml` is the interface contract. This file gives the semantics that the XML cannot hold. A test compares the introspection of the daemon with the XML (task 4.1).

## Bus and objects

- Bus: system bus, name `io.github.cappyt.NiceCooling1`.
- Root object `/io/github/cappyt/NiceCooling1`: interfaces `Manager`, `Profiles`, `Alarms` and `org.freedesktop.DBus.ObjectManager`. The app uses `InterfacesAdded` and `InterfacesRemoved` for hot-plug and new objects.
- Child objects: `board`, `sensor/<id>`, `channel/<id>`, `loop/<id>`, `leakshield/<id>`, `profile/<id>`, all under the root path.
- An object path `/` in an argument or a property means "none".

## Identifiers

Identifiers contain only `[a-z0-9_]`, so the object path element is the identifier itself. An identifier does not change between boots.

| Object | Identifier | Example |
|---|---|---|
| hwmon sensor | `<hwmon name>_<attribute prefix>`; a second chip with the same hwmon name gets `_<n>`, in device path order | `nct6798_temp1`, `asusec_fan1` |
| Channel | `<hwmon name>_pwm<N>` | `nct6798_pwm6` |
| Leakshield | `leakshield_<serial with - replaced by _>` | `leakshield_20417_31072` |
| Leakshield sensor | `<leakshield id>_<field id>` | `leakshield_20417_31072_pressure` |
| Derived sensor | `derived_<n>` | `derived_1` |
| Graph sensor | `graph_<n>`, no leading zero | `graph_1` |
| Calibrated flow | `<loop id>_flow` | `loop_1_flow` |
| Loop | `loop_<n>` | `loop_1` |
| Profile | `profile_<n>`; the Default Profile is `profile_default` | `profile_2` |
| Rule group | `group_<n>` | `group_3` |
| Calibration table | preset: the preset file id; user table: `table_<n>` | `alphacool_17558`, `table_1` |

In `<n>`, a number is decimal digits only, with no sign and no leading zero. A new id is one above the highest number in use. When that number is 4294967295, a create call of the family fails with `InvalidArgument` and "no ... id is left", and gives no id.

The daemon keeps the map from identifier to hardware identity in its state (`storage.md`). The hardware identity is the hwmon `name` plus the resolved path of the hwmon `device` link, never `hwmonN`.

## Values and units

- Duty is a percent from 0 to 100 as `d`. Raw is the `pwmN` value 0-255.
- Temperatures in degrees Celsius, flow in L/h, pressure in mbar, volumes in ml, times in microseconds since the Unix epoch (`t`) unless an argument name says `_s`.
- `SensorsUpdated` flags, `sensors` array: bit 0 no value (stale for more than 3 s, or missing), bit 1 out of range of its Calibration table.
- `SensorsUpdated` flags, `channels` array: bit 0 override active (Lost Input or pump stop), bit 1 on its Hardware curve (0 while the Channel is missing), bit 2 the Curve readout is valid (see Curve readout).
- A time that this file adds with design D18 (`LastFeed`, `DwellUntil`, `BiosSnapshot`, the history rows) is in microseconds since the Unix epoch. The daemon reads the wall clock at the transition. A later change of the wall clock does not move a stored time.

## Channel snapshot, fan sensor and Curve readout

- `Channel.BiosSnapshot` (`(ta(ss))`, const) holds the snapshot time and the attributes of the Channel in `bios-snapshot.json`, in restore order (name, value as sysfs text). `(0, [])` means that the daemon holds no snapshot. `(t, [])` means that the snapshot has no entry for the Channel. The daemon does not decode the attributes. The app reads `pwm<N>_auto_point<K>_temp` (millidegree Celsius) and `pwm<N>_auto_point<K>_pwm` (0 to 255) from them.
- `Channel.FanSensor` (`o`, const) is the sensor `<chip>_fan<N>` of the Channel `<chip>_pwm<N>`, or `/` when it does not exist. The daemon uses the pairing rule of the pump-stop Alarm (`tach_sensor` in `nicecooling-core/src/loops.rs`).
- `SensorsUpdated` `channels` is `a(sdddy)`: id, Duty, smoothed Input, Curve target, flags. The smoothed Input is the mean of the smoothing window. The target is the Curve value at that Input.
- Flag bit 2 is set when the Control is `curve`, no override runs and this tick added a sample to the window. Without bit 2, the smoothed Input and the target are 0.
- The Curve stage clears the window of a Channel on Lost Input and when `SetCurve` changes the Input sensor. The readout never shows a mean of old samples or of two sensors.

## Feed state

- `Leakshield.FeedState` (`s`) is `off`, `waiting`, `ok` or `failing`.
- `off`: no Loop links the Leakshield, the registry does not cover its firmware, the device is disconnected, or a firmware update runs. `waiting`: the Feed is on and no send result exists yet. `ok`: the last send succeeded. `failing`: the last send failed.
- `Leakshield.LastFeed` (`(tdd)`) holds the time of the last good send, the pump speed in rpm and the flow in L/h that the message carried. Before the first good send it is `(0, 0, 0)`. It changes with each good send, about once a second.
- A change of `FeedState` to `off` resets the failing time of the value table.

## Leakshield slot and pressure data

- `Leakshield.ActiveSlot` (`y`) is `active_profile` of report 1. It is 0 when the daemon does not know it.
- `Leakshield.FailedWriteBackup` (`s`) is the backup id of the last Profile write of this Leakshield that failed. It is empty after a good Profile write and after `RestoreBackup`. An activation takes one backup for each Leakshield, so the id is a property of the Leakshield and not an argument of `ProfileActivated`.
- The sensors `<leakshield id>_pressure_setpoint`, `<leakshield id>_pressure_low` and `<leakshield id>_pressure_high` come from report 1 (offsets 293, 291 and 295, 0.1 mbar). Their kind is `pressure` and their unit is mbar.
- Every new property of the Leakshield and Profiles interfaces emits `PropertiesChanged` when its value changes. The const properties do not.

## Leakshield sensors and counters

A Leakshield sensor has the id `<leakshield id>_<field id>`, the origin `leakshield` and a value from report 1 (`docs/protocol/leakshield.md`). A report value of 32767 is "no value": the sensor then has no value. The app reads each value by its field id, so the names in this table are the contract.

| Field id | Report 1 | Kind | Unit | Scale |
|---|---|---|---|---|
| `pressure` | 285 | `pressure` | mbar | 0.1 |
| `pressure_setpoint`, `pressure_low`, `pressure_high` | 293, 291, 295 | `pressure` | mbar | 0.1 |
| `fill_level` | 315 | `level` | % | 0.01 |
| `volume_change` | 307 | `other` | ml/h | 1 |
| `pressure_change` | 305 | `other` | mbar/min | 0.1 |
| `leak_indicator` | 303 | `other` | ml/h | 1 |
| `daily_pump_time` | 265 | `other` | s | 1 |
| `pump_head_pressure` | 289 | `pressure` | mbar | 0.1 |
| `air_volume`, `water_volume` | 309, 311 | `level` | ml | 1 |
| `supply_voltage` | 259 | `voltage` | V | 0.01 |
| `feed_rpm` | device sensor 4, value at 101 | `fan` | rpm | 1 |
| `flow` | device sensor 5, value at 111 | `flow` | l/h | 0.1 |
| `maintenance` | counters at 321 and 325 | `other` | % | computed |

`feed_rpm` and `flow` are the values that the device holds for the Feed. A slot with another unit code than rpm or l/h gives no value.

`maintenance` is a value of the daemon. It has no 32767 case: the counters always have a value. With the pump runtime `p` and the pump runtime in short cycles `c`, both in hours, it is `100 - (p^2 / 16 + c^2 / 64)`, limited to 0 to 100. The fw1022 dump (11431 s and 21 s) gives 99.4.

`Leakshield.GetCounters() -> a{st}` (class `read`) reads report 1 and returns the counters of the System page: `pump_runtime_s`, `pump_short_cycle_runtime_s`, `pump_revolution_count`, `fill_valve_cycles`, `release_valve_cycles`, `total_runtime_s` and `power_up_count`. The times are in seconds. The call fails like any other read of the device (`Disconnected`).

## Event identifiers

Alarms and Warnings use one identifier each. The app maps an identifier to its text in each language of the app. The daemon sends no text.

| Event | Severity | Source |
|---|---|---|
| `pump-stop` | alarm | Loop id |
| `leakshield-unreachable` | alarm | Leakshield id |
| `lost-input` | warning | Channel id |
| `another-writer` | warning | Channel id |
| `manual-at-snapshot` | warning | Channel id |
| `no-bios-snapshot` | warning | Channel id: the BIOS snapshot has no entry for the Channel, for example because its `pwm<N>_enable` is read-only. The daemon does not control it, and the Channel keeps its mode and its Duty. A USB controller that enumerated again under control can hold a Duty of the daemon. To control it, stop the daemon, remove power from the controller, delete `/var/lib/nicecooling/lease.json`, start the daemon |
| `missing-channel` | warning | Channel id: a Curve or a fixed Duty names a Channel that the hardware does not have now, for example because the driver of the chip is not loaded. It clears within 10 s after the chip is back |
| `state-fallback` | warning | empty: the state loaded from the last-known-good copy, or no copy loaded |
| `leakshield-unknown-firmware` | warning | Leakshield id: the field registry does not cover the firmware of the device, so the daemon sends no Feed message to it. The Warning clears when the registry covers the firmware |
| `leakshield.fill-level-low-warning` | warning | Leakshield id: bit 0 of `alarm_bits` |
| `leakshield.fill-level-low-alarm` | alarm | Leakshield id: bit 1 |
| `leakshield.leak-warning` | warning | Leakshield id: bit 2 |
| `leakshield.pump-idle-time-warning` | warning | Leakshield id: bit 3 |
| `leakshield.leak-alarm-small` | alarm | Leakshield id: the small leak Alarm, bit 4 |
| `leakshield.leak-alarm` | alarm | Leakshield id: the large leak Alarm, bit 5 or bit 6 |
| `leakshield.system-alarm` | alarm | Leakshield id: the system Alarm, any of the bits 7 to 10 |

The Leakshield events follow the groups of `docs/protocol/leakshield.md`. A group Alarm is active while any of its bits is set in `alarm_bits` or in `alarm_bits_latched`, as in aquasuite. It closes when both words are clear for the group. A bit that goes in `alarm_bits` while its latched bit stays does not close the instance and does not restart its countdown. `Leakshield.ResetAlarms` sends `reset_alarm` (command 11, parameter 0) to clear the latched bits. The device decides which bits it clears: the hardware check of task 5.11 measures it. The Alarm closes in the tick after the next report 1 that shows both words clear for its group. A group is one event and one alarm response: bits 5 and 6 together are one large leak instance. The alarm response table (`GetResponses`) has one row for each event of this table, not one row for each bit. A `leakshield.*` event has in addition one row for each known Leakshield. The event list of the device (`GetEvents`, codes 100 to 110) keeps the name of each bit.

An instance is one raise of an event for one source. Its identifier is `alarm_<start>_<n>`: `<start>` is the start time of the daemon in microseconds since the Unix epoch and `<n>` counts the instances of that start from 1. An identifier is unique across daemon restarts, so a cancel from a notification of an earlier start never reaches another instance. The alarm response of an instance is the resolved response when the instance rises (see Alarm response per Leakshield). A change with `SetResponse` or `ResetResponse` applies to the instances that rise after it. `CancelPoweroff` ends a pending countdown or retry, and the Alarm stays active. It returns `NoPoweroff` for an instance that has no pending poweroff and for an unknown instance, and `PoweroffStarted` for an instance whose call to logind is under way or was accepted: the PC powers off and no `PoweroffCancelled` follows. The daemon counts a logind call that does not answer in 10 s as failed: it emits `PoweroffFailed` and calls again after 5 s. A response `poweroff` with `delay_s` 0 calls logind in the tick where the instance rises.

Each active Alarm or Warning (`Alarms.Active`) and each `AlarmRaised` signal carries `details` (`a{sv}`) for the notification text: `value` (`d`) and `limit` (`d`) in `unit` (`s`) when the event compares a value with a limit, and `sensor` (`o`) when a sensor caused it, and `bits` (`u`) for a Leakshield event: the bits of `alarm_bits` that are set now in the group of the event (bits 5 and 6 for the large leak), `latched_bits` (`u`) holds the bits of `alarm_bits_latched` in the same group. The `bits` and `latched_bits` of an active instance follow the two words; the signal carries them at the raise. A key is absent when it does not apply.

## Alarm response per Leakshield

- `SetResponse(event, source, response, delay_s)` and `ResetResponse(event, source)` are class `write`. `GetResponses` returns `a(sssub)`: event, source, response, delay, override.
- Source `""` is the default of the event. An override exists only for an event `leakshield.*` and the id of a Leakshield. A Leakshield id comes from the serial, so a new device never takes the id of an old one.
- Resolution when an instance rises, first match wins: the forced `notify` of a firmware update, the override of (event, Leakshield), the default of the event, the built-in default.
- `SetResponse` with source `""` sets the default of the event. With a source, an event that is not `leakshield.*` fails with `InvalidArgument`, and a source that is not a known Leakshield id fails with `NotFound`. The known ids are the identity map of the state, connected or not.
- `ResetResponse(event, "")` sets the default of the event back to its built-in default. `ResetResponse(event, source)` removes the override. It accepts any stored key, also the key of a Leakshield that no longer exists.
- `GetResponses` returns, in the event order of the table above: one row for each event with source `""`. Its override is true when the default of the event differs from the built-in default, in the response or in the delay. Then, for each `leakshield.*` event, one resolved row for each known Leakshield. Its override is true when an override exists. So the app needs no copy of the built-in defaults: it shows "Reset" on every row with override true.
- `GetDeviceResponseProposals` uses the resolved response of each Leakshield for the `double-poweroff` overlap.
- `state.json` stores an override under the key `<event>@<source>` (`storage.md`).

## Alarm history

- `Alarms.GetHistory(since_us, limit)` is class `read`. It returns `a(sssssttsa{sv})`: instance, event, severity, source, response, raised_us, cleared_us, outcome, details. `cleared_us` is 0 while the instance is active. `details` has the keys of `Active`. A row that a daemon restart closed also has the key `closed_by_restart` (`b`, true). Other rows do not have it.
- It returns the rows that were active at or after `since_us`: `cleared_us` is 0 or at least `since_us`. The newest raise comes first. It returns at most `limit` rows, and `limit` 0 means no limit.
- The history keeps the last 1000 Alarm rows and the last 1000 Warning rows. Each group drops its oldest row. A Warning that flaps does not push Alarms out.
- The outcome of a row:

  | Outcome | Meaning |
  |---|---|
  | `none` | The response was `none`. Final. |
  | `notified` | The response was `notify`. Final. |
  | `poweroff-pending` | The countdown runs. |
  | `poweroff-cancelled` | `CancelPoweroff` ended the countdown or the retry wait. Final. |
  | `poweroff-stopped` | The instance cleared before the call to logind, or in the retry wait. Final. |
  | `poweroff-requested` | The call to logind went out. The app shows "PC powered off". |
  | `poweroff-failed` | The call to logind failed. A retry gives `poweroff-requested`. |

- Changes: `poweroff-pending` goes to `poweroff-cancelled`, `poweroff-stopped` or `poweroff-requested`. `poweroff-requested` goes to `poweroff-failed` on `PoweroffFailed`, and also when the call fails after its instance cleared (no retry follows, and `cleared_us` stays). `poweroff-failed` goes to `poweroff-requested` on the retry, to `poweroff-cancelled` on a cancel in the retry wait, and to `poweroff-stopped` on a clear.
- At start, the daemon closes every row of an earlier start that has `cleared_us` 0. `cleared_us` becomes the start time of this daemon and the row is marked closed by restart (`closed_by_restart` in the file, and the detail `closed_by_restart` in `GetHistory`). An instance that is still active rises again as a new instance.
- A change to `poweroff-requested` is on disk before the call to logind.
- The file is `alarm-history.json` (`storage.md`).

## Profile dwell

`Profiles.DwellUntil` (`t`) is the time of the last switch to the active Profile plus the Profile dwell. It holds that time only while the cause is `rule`, Immediate switching is off and the time is in the future. Otherwise it is 0. A daemon restart restarts the dwell, so the time then counts from the daemon start. The daemon computes it again on an activation, a change of the cause, `SetRuleTiming`, `SetImmediateSwitching` and `ReturnToAutomatic`, and sets it to 0 when the dwell ends.

## Read-only reasons

`ReadOnlyReason` and the reason of `GetFields` use these identifiers: `unknown-firmware`, `unknown-structure`, `not-verified`, `disconnected`. An Action that runs does not make the Leakshield read-only: `SetFields`, `RestoreBackup` and a Profile activation write while it runs.

## Leakshield fields

- A field id is our own snake_case name from the field registry, for example `reservoir_total_volume`. `docs/protocol/leakshield.md` lists them.
- The variant type comes from the registry. A field with several elements (a display page, an LED controller, a device sensor) uses the array of its type.

  | Kind | Registry | Variant | Several elements |
  |---|---|---|---|
  | enum | the field has `names` | `s`, our own lowercase kebab-case name | `as` |
  | scaled | the field has `scale` | `d`, the raw value times the scale | `ad` |
  | integer | every other field: limits, type only, bit masks | `x`, the raw value | `ax` |

- No field is a flag or a text: a bit mask is an `x`. An enum code that the registry does not list reads as `unknown-<code>`, and `SetFields` refuses that name.
- `SetFields` takes an enum as a name that the registry lists. A scaled field takes `d` or any integer type. An integer field takes any integer type, or a `d` with a whole value, because the app sends `d`. `b`, a name for a number, a number for an enum and a fraction for an integer field fail with `InvalidArgument`.
- The Leakshield fields of `GetContent` of a Profile use the same variant types.
- `SetFields` runs the write path of design D11 once for all fields. It returns after the read-back. The daemon stores the read-back in the stored settings of the slot that the `device_profile` byte of the read-back names: the slot that the device runs. After a failed switch this is not the slot of the active Profile, and that slot stays as it is. A byte outside 1 to 4 stores nothing. The save-settings command (report 2) goes out 4 s after the last write; a failure then emits `WriteFailed`.

## Leakshield backups

- `GetBackup` returns the firmware version of the backup, then reports 3, 5 and 8. `ImportBackup` takes the firmware as its first argument, then the three reports. The daemon stores the backup with that firmware.
- `ImportBackup` fails with `NotSupported` when the field registry does not cover the firmware. It fails with `InvalidArgument` for a wrong size, a bad CRC, a field out of its range or another structure id than the device has.
- `RestoreBackup` refuses a backup whose firmware differs from the firmware of the device. It writes report 3 and reads it back, then writes report 8 of the backup when it differs from the report 8 of the device now (the write path of an asset: the whole report with its CRC, 250 ms, a read-back that equals the written bytes). Report 5 stays as it is. A backup without a report 8 restores report 3 only. A read-back that differs fails with `VerifyFailed`; the message holds the id of the backup that the restore took before it started. When the read-back of report 8 fails, report 3 is already restored. The save-settings command follows the restore.

## Stored slot settings

- `Leakshield.GetStoredFields(slot) -> a{sv}` is class `read`. `Leakshield.SetStoredFields(slot, fields)` is class `write`. They read and change the stored report 3 of a slot (`storage.md`). They use the field ids and the variant types of Leakshield fields.
- Both methods run as a job of the write worker of the Leakshield. They are serialized with Profile writes and `SetFields`. The check of the active slot runs inside the job.
- They use the firmware and the structure in the `meta.json` of the slot, not report 1. They work while the device is disconnected. They send nothing to the device.
- Errors, in this order:
  1. A slot outside 1 to 4: `InvalidArgument`.
  2. A slot with no stored report 3: `NotFound`.
  3. A stored firmware that the field registry does not cover: `NotSupported`.
  4. For `SetStoredFields` only: the slot of report 1 `active_profile`: `InvalidArgument` (use `SetFields`).
  5. For `SetStoredFields` only: the field `device_profile`: `InvalidArgument`.
  6. For `SetStoredFields` only: per field the rules of `SetFields`: an unknown field gives `NotFound`, a value that does not fit gives `InvalidArgument`, and a field that is not Verified gives `NotVerified`. The daemon decodes the fields after steps 1 to 5.
- `SetStoredFields` decodes the stored report 3, changes the fields, encodes it and computes the CRC again. It writes `report3.bin` atomically and sets `edited` to true in `meta.json`.
- The next activation of an edited slot uses the verified write path of design D11: backup, write, read-back. A good read-back clears `edited`. A failed read-back keeps it and reports `leakshield-failed`. The rule of design D14 that the device produced the stored bytes does not hold for an edited slot.

## Leakshield clock and sleep

- The daemon sets the device clock to the PC time (`set_clock`) when it attaches a Leakshield, also after a replug, and every 30 minutes. A device that differs from the PC by more than 60 s gets it at once, at most once a minute. `SyncClock` sets it at any time and any offset.
- On the logind signal `PrepareForSleep(true)` the daemon sends `suppress_alarm` (command 16, parameter 3600) to each Leakshield that it can write, and releases its delay inhibitor of logind about 100 ms later. A Leakshield that is away, read-only or without the command gets nothing, and the sleep still goes on. The daemon takes a new inhibitor on `PrepareForSleep(false)`.
- `Leakshield.ResetEventLog()` sends `reset_event_log` (command 14, parameter 0) and `Leakshield.ToggleRefillPause()` sends `set_fill_mode` (command 15, parameter 0): the device pauses a running Refill and resumes a paused one. Both are class `write`.

## Leakshield refill history

`Leakshield.GetRefillHistory() -> a(tuud)` (class `read`) returns the refills that the daemon keeps, oldest first: the device time in microseconds since the Unix epoch (as in `GetEvents`, the clock offset is not applied), the duration in seconds, the pump revolutions and the volume in ml. The call does not read the device, so it works while the device is away.

The device holds 7 refill entries in report 1. The daemon reads them with each report 1. It keeps each entry that has a time and pump revolutions above 0, keyed by its time: an entry with a known time replaces the stored one. It drops entries older than 90 days by the PC clock. The history stays when the device forgets its entries, also after `ResetRefillHistory`, and it survives a restart (`storage.md`, `refill-history.json`). The daemon has no call that clears it.

## Leakshield events and Software sensors

- `GetEvents` returns the event list of report 1, oldest first. The identifier is `leakshield.<name>`, with the names of `docs/protocol/leakshield.md` (section Event list). A code that the document does not name gives `leakshield.event-<code>`. The time is the device time in microseconds since the Unix epoch: the clock offset is not applied. `details` holds `entry_id`, `mode`, `procedure_state`, `pressure` (mbar), `pressure_leak_rate`, `volume_leak_rate`, `value_1` and `value_2`, all as `d`. An entry holds both leak rates in 0.1 steps: the daemon sends the stored number times 0.1. A value that the device marks as "no value" is absent.
- A Software sensor slot is a number from 1 to 12 and maps to Feed message slot 3 + n. `GetSoftwareSensors` returns all 12 slots, with `/` for an empty one. `SetSoftwareSensor` fills a slot with a sensor, or clears it with `/`. A slot outside 1 to 12 and a sensor whose unit has no device unit code fail with `InvalidArgument`. An unknown sensor fails with `NotFound`. The daemon keeps the assignment in `state.json` (`storage.md`), so a restart restores it. A stored sensor that no longer exists leaves its slot empty and stays in `state.json` until the slot is set again. The Feed message of a Loop carries the slots of its Leakshield.
- A slot has a scale and an offset, as in aquasuite. The Feed carries the value of the sensor times the scale plus the offset, in the unit of the sensor, and then applies the device scale of the unit (`protocol/leakshield.md`, Unit codes). The default is scale 1 and offset 0. A sensor with no value, or a result that does not fit the slot, leaves the slot at "no value". `GetSoftwareSensorScales() -> a(qdd)` (class `read`) returns (slot, scale, offset) for all 12 slots. `SetSoftwareSensorScale(slot q, scale d, offset d)` (class `write`) sets both for one slot. A slot outside 1 to 12 and a scale or an offset that is not finite fail with `InvalidArgument`. `SetSoftwareSensor` keeps the scale and the offset of the slot, also when it clears the sensor. The daemon keeps them in `state.json` and restores them at the start.
- `GetSoftwareSensorSources() -> ao` (class `read`) returns the sensors that `SetSoftwareSensor` takes: those whose unit has a device unit code (rpm, %, A, V, degC, l/h, W, mbar). A sensor with another unit, such as ml, is not in the list. The app offers only these sensors as the source of a slot.

## Leakshield display

Pages are numbered 0 to 9, as in report 3. A bitmap is `width` (q), `height` (q) and `rows` (ay): rows from the top, each row padded to a whole byte, bit 7 the leftmost pixel, 1 lit. A bitmap has `ceil(width / 8) x height` bytes.

`Leakshield.GetDisplayPreview(page y) -> (width q, height q, rows ay)` (class `read`) returns the image that the device shows for a page: 128 x 64, 1024 bytes. The call sends `show_page` for 30 s (25 ms delay before it), waits 200 ms and reads report 5. It returns the image when byte 1 of report 5 names the page. `show_page` stores no setting, so the call needs no authorization. It does need a device that the registry covers, as every command does. The device shows the page for 30 s, so the display shows it too.

- `InvalidArgument`: `page` above 9. Nothing is sent.
- `ReadOnly`: the device is read-only (unknown firmware or structure). Nothing is sent.
- `NotSupported`: the registry of the firmware lacks `show_page`.
- `Disconnected`: the device is not connected.
- `PageNotShown`: report 5 names another page, or none. A page with no template (255) gives this error. The message holds the page that the device shows. Whether the device shows a page with bit 1 of `page_options` set is not measured.

`Leakshield.GetDisplayAssets() -> (names as, icons a(qqay), logo (qqay))` (class `read`) reads report 8 from the device: the 40 names (0-19 device sensors, 20-34 page texts, 35-38 LED controllers, 39 LED strip), the 16 icons of 23 x 23 pixels and the logo of 128 x 64 pixels. A page selects its texts and icons by index with the fields `page_names` and `page_icons`. A name is the text without trailing spaces.

`SetDisplayName(index y, text s)`, `SetDisplayIcon(index y, width q, height q, rows ay)` and `SetDisplayLogo(width q, height q, rows ay)` (class `write`) change one asset of report 8. Each call runs the write path of report 8:

1. It reads report 1 and refuses a device that is read-only (`ReadOnly`). The assets have no verification state: a device that the registry covers takes them.
2. It checks the value and sends nothing when the value does not fit: `InvalidArgument` for an index above 39 (name) or 15 (icon), a text with more than 23 bytes of Windows-1252, a character that Windows-1252 lacks, a control character, a bitmap with another size than 23 x 23 (icon) or 128 x 64 (logo), or a `rows` array with a wrong byte count.
3. It takes a backup of reports 3, 5 and 8 (`ListBackups`), reads report 8, changes the one asset, writes the whole report with a new CRC, waits 250 ms and reads report 8 again. A read-back that differs from the written bytes fails with `VerifyFailed`. The message holds the backup id, and `RestoreBackup` of a backup restores report 8 again.
4. It sends save-settings 4 s after the last write, as for report 3. A second write while one runs fails with `Busy`.

The call returns after the read-back. A write that changes no byte writes nothing.

## Device response proposals

`GetDeviceResponseProposals` returns one row for each Leakshield event that has a Device response: `leakshield.fill-level-low-warning`, `leakshield.fill-level-low-alarm`, `leakshield.leak-warning`, `leakshield.leak-alarm-small`, `leakshield.leak-alarm` and `leakshield.system-alarm`. A row is (event, current, proposed, overlap). `current` and `proposed` are `none`, `signal-short`, `signal-long` or `key-sequence`. `overlap` is empty or a warning id:

- `key-sequence-on`: the current Device response is the key sequence. The Leakshield types it into the focused window. The proposal is `none`, and `signal-long` for the system Alarm.
- `double-poweroff`: the current Device response is a signal and the alarm response of the event is poweroff. The proposal is `none`.

Without an overlap, the proposal for the system Alarm is `signal-long`, and the proposal for every other event is its current Device response. A row is absent when the daemon cannot read its field (unknown firmware or structure, or a disconnected device). The method is class `read`. The daemon never writes a proposal: the user accepts one with `SetFields`, and the write path applies its normal rules.

## Leakshield slots

A Leakshield slot is a number from 1 to 4, as in aquasuite (`docs/protocol/leakshield.md`, section Device profile numbers). The number is the device profile number: report 3 `device_profile` and report 1 `active_profile`. Each Profile references one slot with the property `Slot` of the interface `Profile`. `SetSlot` changes it (class `write`). The Default Profile has slot 1, and `SetSlot` on it fails with `InvalidArgument`. A slot outside 1 to 4 fails with `InvalidArgument`.

- The Leakshield settings of a slot are stored per Leakshield and per slot, not per Profile (`storage.md`). Profiles that share a slot share these settings.
- `CreateProfile` gives the new Profile the slot of the Profile that it copies. With `copy_from` `/`, it gives the slot of the active Profile.
- `SetSlot` on the active Profile applies the new slot as an activation does (design D14).

## Rule groups

A Rule group has an identifier, a target Profile, an `enabled` flag and an ordered list of rules. `GetRuleGroups` and `SetRuleGroups` use the type `a(soba(sa{sv}))`: group id, target Profile, enabled, and the rules as (kind, parameters). The list order is the priority.

- A group holds when it is enabled and all its rules hold. A group without rules never holds.
- The first group in list order that holds activates its Profile. Rule delay, Profile dwell and Immediate switching apply to the group (design D14). When no group holds, the Default Profile is active.
- `SetRuleGroups` replaces the whole list. An empty group id creates a group. It returns the group ids in list order. A target Profile that does not exist fails with `NotFound`. An unknown kind, a missing key or a value out of range fails with `InvalidArgument`.
- An edit of the winning group through `SetRuleGroups` keeps it active without a new Rule delay while it holds. The timer of an edited group restarts when the group stops holding. Every rule that equals a rule of the same group before the edit keeps its state: the hold time of a sensor rule and the period of an interval rule. A new or changed rule starts again.
- Hotkeys are not a rule kind. Wayland has no standard global shortcut.
- The property `RuleGroupState` gives, for each group, whether it holds and since when (`a(sbt)`: group id, holds, since in microseconds, 0 when it does not hold). It changes only when a group starts or stops holding.

| Kind | Key | Type | Meaning |
|---|---|---|---|
| sensor | `sensor` | `o` | The sensor to compare. A sensor with no value (`SensorsUpdated` flag bit 0) makes the rule false. |
| sensor | `comparison` | `s` | `lt`, `le`, `eq`, `ge`, `gt`, `ne` or `in_range`. |
| sensor | `value` | `d` | The compared value in the unit of the sensor. For `in_range`, the lower bound. |
| sensor | `value_max` | `d` | The upper bound. Only for `in_range`, and not less than `value`. |
| sensor | `hold_s` | `u` | The comparison must hold for this time before the rule holds. 0 means no hold time. |
| process | `names` | `as` | The process names. At least one. |
| process | `match` | `s` | `any`: one name matches. `all`: every name matches. `none`: no name matches. |
| process | `match_on` | `s` | `name` (the default) or `cmdline`. Owner decision: `cmdline` finds games that run under Proton, where the executable is the Wine loader. |
| time | `days` | `ay` | ISO weekdays, 1 Monday to 7 Sunday. |
| time | `start`, `end` | `q` | Minutes after midnight, system local time. When `end` is before `start`, the range ends on the next day and belongs to the day of `start`. |
| interval | `interval_s` | `u` | The period of the timer, at least 1. |
| interval | `delay_s` | `u` | The start delay inside each period. |
| interval | `duration_s` | `u` | The time that the rule holds, at least 1. |

- With `match_on` `name`, a process name matches when it equals, without case, the `comm` or the basename of `/proc/<pid>/exe` of a running process. With `match_on` `cmdline`, it matches when it is a substring, without case, of `/proc/<pid>/cmdline`. The daemon reads the process list once per second while an enabled group has a process rule. Before the first read a process rule does not hold, also with the match `none`.
- The interval rule holds from `delay_s` to `delay_s + duration_s` after the start of each period of `interval_s`. A window that ends after the period is cut at the period end. The first period starts when the daemon starts or when `SetRuleGroups` saves a new or changed rule.
- A window that is shorter than the Rule delay never activates its Profile, unless Immediate switching is on.

## Graph sensors

A Graph sensor is a sensor whose value the app computes from a Graph (`graphs.md`) and sends to the daemon. The daemon runs no Graph. It keeps the definition of the sensor and holds its value like the value of a measured sensor. A Curve, a Profile rule and a Software sensor slot read a Graph sensor as they read any other sensor.

The sensor has the object path `/io/github/cappyt/NiceCooling1/sensor/graph_<n>`, the interface `Sensor` with `Origin` `graph`, and the interface `GraphSensor`. The daemon stores the definition in `state.json` (`storage.md`, `graph_sensors` and `graph_sensor_next`). That file also gives the rules at load.

### Members

| Member | Class | Meaning |
|---|---|---|
| `Manager.CreateGraphSensor(name s, unit s) -> sensor o` | `write` | Creates the sensor `graph_<n>` and returns its object. An empty name gives the id as the default name. |
| `Manager.SetGraphSensorValues(values a(sbd))` | `write`, never interactive | Sets the values. An entry is (id, has value, value). |
| `GraphSensor.SetDefinition(name s, unit s)` | `write` | Changes the default name and the unit. |
| `GraphSensor.Delete()` | `write` | Deletes the sensor. |

### Units, kinds and ids

- The unit is one of `degC`, `rpm`, `%`, `V`, `A`, `W`, `l/h` and `mbar`. The unit gives the `Kind`:

  | Unit | Kind |
  |---|---|
  | `degC` | `temperature` |
  | `rpm` | `fan` |
  | `l/h` | `flow` |
  | `V` | `voltage` |
  | `mbar` | `pressure` |
  | `%`, `A`, `W` | `other` |

- The id is `graph_<n>`. The counter `graph_sensor_next` starts at 1 and the daemon adds 1 at each create. A deleted id never returns.
- A new id is larger than every Graph id that the state still names: a Graph sensor, a Curve Input of a Profile, the sensor of a rule, a Software sensor slot and a user name. A downgrade drops the Graph sensors and the counter but keeps these names, so an old id must not come back for a new sensor.
- The counter never wraps. At 4294967295 the daemon gives that id once, and the next create fails with `InvalidArgument`.
- The `Sensor` properties are const. `SetDefinition` removes the `Sensor` interface of the object and adds it again, with `InterfacesRemoved` and `InterfacesAdded`, before it returns. A client then reads the new name, unit and `Kind`. The `GraphSensor` interface stays, so its methods take calls at any time.
- A name that the user set with `SetName` stays after `SetDefinition`. `SetDefinition` with an empty name sets the default name to the id.

### Values

- `SetGraphSensorValues` fails with `InvalidArgument`, and changes nothing, when any number in `values` is not finite. The check covers an entry that the daemon skips and an entry without a value.
- The daemon skips an entry for an unknown id and an entry for a sensor that is not a Graph sensor: a measured sensor, a Leakshield sensor, a Derived sensor or a calibrated flow. The app cannot write the value of these.
- When an id appears more than once, the last entry wins.
- An entry with `has value` false removes the value. The next tick reads no value, and the sensor shows flag bit 0 of `SensorsUpdated`.
- The daemon stamps a value with the time of the call. A value older than 3 s is no value, as for a measured sensor, so the app sends its values again before the 3 s end. A value from before a suspend of the PC is no value at any age, until the app sends a new one. A Curve that reads a Graph sensor with no value goes to Lost Input.
- A new unit through `SetDefinition` clears the value. The value was in the old unit.
- The daemon asks polkit without the interactive flag for `SetGraphSensorValues`, whatever flag the message has. The call never opens a polkit dialog, so a caller that polkit does not allow gets `AccessDenied` at once.

### Refusals

- `CreateGraphSensor` fails with `InvalidArgument` for a unit that is not in the table, a name above 64 characters, a 65th sensor and a counter with no id left.
- A Derived sensor cannot read a Graph sensor (`CreateDerivedSensor`, `DerivedSensor.SetDefinition`), and a Loop cannot take a Graph sensor as its flow sensor or its water temperature (`Loop.SetFlowSensor`, `Loop.SetWaterTemperature`). Both fail with `InvalidArgument`. The Feed message and the Derived sensor stay on measured values.
- `Delete` fails with `InUse` while a Curve, a Profile rule or a Software sensor slot reads the sensor. `SetDefinition` fails with `InUse` when the unit changes and a Software sensor slot holds the sensor: the slot holds the unit code of the device. A Software sensor slot also blocks the delete of a Derived sensor and of a Loop with a calibrated flow that the slot holds.

## Limits

A write above a limit fails with `InvalidArgument`. Every limit is checked in the daemon.

| Item | Limit |
|---|---|
| Points of a Curve | 2 to 8 (the limit of the Curve editor, `docs/ui/widgets.md`) |
| Points of a Calibration table | 2 to 64 |
| Name of a sensor, Channel, Loop, Derived sensor, Graph sensor or Calibration table | up to 64 characters |
| Derived sensors | up to 64 |
| Graph sensors | up to 64 |
| Loops | up to 16 |
| Calibration tables of the user | up to 32 (presets do not count) |
| Rule groups | up to 32 |
| Rules of a Rule group | up to 16 |
| Names of a process rule | up to 32 |
| Process name | up to 255 characters |

All numbers in a Curve or a Calibration table are finite. A Duty is a percent from 0 to 100.

## Errors

Error names have the prefix `io.github.cappyt.NiceCooling1.Error.`, except two standard names: polkit denials use `org.freedesktop.DBus.Error.AccessDenied`, and `NotSupported` is `org.freedesktop.DBus.Error.NotSupported`.

| Error | When |
|---|---|
| `InvalidArgument` | A value out of range or above a limit, a unit that a Graph sensor does not take, a Derived sensor or a Loop that reads a Graph sensor, a value in `SetGraphSensorValues` that is not finite, a slot outside 1 to 4, `SetStoredFields` for the active slot or for the field `device_profile`, `SetResponse` with a source for an event that is not `leakshield.*`, an unknown identifier type, a Curve with fewer than 2 points, points not sorted by Input, or a number that is not finite. |
| `NotFound` | An object or an identifier does not exist, a slot with no stored report 3, or a source of `SetResponse` that is not a known Leakshield. |
| `InUse` | A delete of a sensor, Calibration table or Profile that something else uses. A Rule group that targets a Profile uses it. A Software sensor slot uses its sensor, also a Derived sensor, a calibrated flow and a Graph sensor, and a change of the unit of that Graph sensor fails too. |
| `DefaultProfile` | A delete of the Default Profile. |
| `ReadOnly` | A write to a preset, to a Leakshield that is read-only (`ResetAlarms` included), or a `SetCurve` or `SetFixedDuty` on a Channel without a BIOS snapshot entry (`no-bios-snapshot`). The message holds the reason identifier. |
| `NotVerified` | A Leakshield field that is not Verified for this firmware. The message holds the field id. |
| `Busy` | The Leakshield write worker already holds a queued write. |
| `DeviceChanged` | Report 3 changed outside the volatile mask between the first read and the write. |
| `VerifyFailed` | The read-back differs outside the volatile mask. The message holds the backup id. |
| `Disconnected` | The device is not connected. |
| `PageNotShown` | `GetDisplayPreview`: the device shows another page than the one that was asked for. The message names the page that report 5 holds. |
| `NoPoweroff` | `CancelPoweroff` for an instance with no pending poweroff. |
| `PoweroffStarted` | `CancelPoweroff` for an instance whose call to logind is under way or was accepted. |
| `NotSupported` | `ImportBackup`, `GetStoredFields` or `SetStoredFields` with a firmware that the field registry does not cover. `CancelAction`, `ResetAlarms`, `ResetRefillHistory`, `ResetEventLog`, `ToggleRefillPause`, `ResetServiceCounter` or `FactoryReset` when the field registry of the device firmware lacks the command (`cancel_action`, `reset_alarm`, `reset_refill_history`, `reset_event_log`, `set_fill_mode`, `reset_service_counter`, `factory_defaults`). |

## Authorization

| Annotation value | polkit action | Default (any, inactive, active) | Rule |
|---|---|---|---|
| `read` | none | - | - |
| `write` | `io.github.cappyt.NiceCooling1.write` | `auth_admin_keep` x3 | YES for a `wheel` member, `subject.local` and `subject.active` |
| `cancel-poweroff` | `io.github.cappyt.NiceCooling1.cancel-poweroff` | `auth_admin_keep` x3 | YES for a `wheel` member, `subject.local`, active or not |
| `critical` | `io.github.cappyt.NiceCooling1.critical` | `auth_admin_keep` x3 | YES for a `wheel` member, `subject.local` and `subject.active` (the rule of `write`) |

- `write-or-critical` (`SetMode`): `critical` for `release`, `write` for the other Modes. The Mode arguments are lowercase: `shield`, `monitor`, `release`. The check asks `critical` for `release` in any case and with surrounding whitespace.
- A caller with uid 0 needs no polkit check.
- The daemon passes `AllowUserInteraction` to polkit only when the method call carries the D-Bus flag `ALLOW_INTERACTIVE_AUTHORIZATION`. The app sets this flag, so polkit can show its prompt.
- `Manager.SetGraphSensorValues` is class `write`, but the daemon never passes `AllowUserInteraction` for it. The app calls it every second, and a dialog each second is not usable. The rule of `write` decides: a `wheel` member on a local active session gets YES, and any other caller gets `AccessDenied` with no prompt.
- Files: policy `/usr/share/polkit-1/actions/io.github.cappyt.NiceCooling1.policy`, rule `/usr/share/polkit-1/rules.d/50-nicecooling.rules`, bus policy `/usr/share/dbus-1/system.d/io.github.cappyt.NiceCooling1.conf`. The bus policy lets root own the name and lets every user call every method; polkit decides.

## Daemon state seen from the app

When the daemon is not on the bus, the app reads the systemd unit `nicecoolingd.service` through `org.freedesktop.systemd1`. `ActiveState` `failed` with `Result` `start-limit-hit` means the restart limit is reached: the app shows "daemon down, Board on BIOS curves".

## Examples with busctl

The examples use the Channel `nct6798_pwm1` and the sensors `k10temp_temp1` and `nct6798_temp1` of the test installation. `busctl tree io.github.cappyt.NiceCooling1` lists the ids of your installation. A write on the system bus asks polkit. Add `--allow-interactive-authorization=true` to let polkit show its prompt. The test `crates/nicecoolingd/tests/busctl_examples.rs` runs each block that is fenced as `busctl` against a test daemon on a private bus.

List the objects of the daemon:

```busctl
busctl tree io.github.cappyt.NiceCooling1
```

Read the version and the state health:

```busctl
busctl get-property io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1 io.github.cappyt.NiceCooling1.Manager Version
busctl get-property io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1 io.github.cappyt.NiceCooling1.Manager StateHealth
```

Read the Duty of a Channel and the value of a sensor:

```busctl
busctl get-property io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1/channel/nct6798_pwm1 io.github.cappyt.NiceCooling1.Channel Duty
busctl get-property io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1/sensor/k10temp_temp1 io.github.cappyt.NiceCooling1.Sensor Value
```

Show every property and method of a Channel:

```busctl
busctl introspect io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1/channel/nct6798_pwm1 io.github.cappyt.NiceCooling1.Channel
```

Set a fixed Duty of 50%. The argument is a `d`:

```busctl
busctl --allow-interactive-authorization=true call io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1/channel/nct6798_pwm1 io.github.cappyt.NiceCooling1.Channel SetFixedDuty d 50
```

Write a Curve. The signature `oa(dd)dd` holds the Input sensor, the number of points followed by the (input, duty) pairs, the smoothing in seconds and the step limit in percent per second. This Curve gives 20% at 40 degrees and 100% at 80 degrees:

```busctl
busctl --allow-interactive-authorization=true call io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1/channel/nct6798_pwm1 io.github.cappyt.NiceCooling1.Channel SetCurve 'oa(dd)dd' /io/github/cappyt/NiceCooling1/sensor/k10temp_temp1 2 40 20 80 100 5 5
```

Create a Derived sensor, the maximum of two sensors. The reply holds its object path:

```busctl
busctl call io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1 io.github.cappyt.NiceCooling1.Manager CreateDerivedSensor 'ssao' "Hottest" maximum 2 /io/github/cappyt/NiceCooling1/sensor/k10temp_temp1 /io/github/cappyt/NiceCooling1/sensor/nct6798_temp1
```

Create a Calibration table with two points (raw rpm, flow in L/h). The reply holds its id:

```busctl
busctl call io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1 io.github.cappyt.NiceCooling1.Manager SetCalibrationTable 'ssa(dd)' "" "Test table" 2 100 10 200 20
```

Give a Channel back to its Hardware curve. The daemon restores the BIOS snapshot attributes of the Channel, then sets `Control` to `hardware`. When the restore fails, the call returns `org.freedesktop.DBus.Error.Failed` and `Control` stays as it was. A Channel that is on its Hardware curve already returns at once:

```busctl
busctl --allow-interactive-authorization=true call io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1/channel/nct6798_pwm1 io.github.cappyt.NiceCooling1.Channel ReleaseToHardware
```

Create a Graph sensor. The reply holds its object path, and `Origin` is `graph`:

```busctl
busctl call io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1 io.github.cappyt.NiceCooling1.Manager CreateGraphSensor 'ss' "Hot water" degC
busctl get-property io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1/sensor/graph_1 io.github.cappyt.NiceCooling1.Sensor Origin
```

Send the value of the Graph sensor. The signature `a(sbd)` holds the number of entries, then (id, has value, value) for each. Repeat the call within 3 s, or the value is lost. An entry with `false` removes the value:

```busctl
busctl call io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1 io.github.cappyt.NiceCooling1.Manager SetGraphSensorValues 'a(sbd)' 1 graph_1 true 54.5
busctl call io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1 io.github.cappyt.NiceCooling1.Manager SetGraphSensorValues 'a(sbd)' 1 graph_1 false 0
```

Change the name and the unit of the Graph sensor. The daemon removes the `Sensor` interface and adds it again:

```busctl
busctl call io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1/sensor/graph_1 io.github.cappyt.NiceCooling1.GraphSensor SetDefinition 'ss' "Loop water" degC
```

Create a second Graph sensor and delete it. A sensor that a Curve, a Profile rule or a Software sensor slot reads fails with `InUse`:

```busctl
busctl call io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1 io.github.cappyt.NiceCooling1.Manager CreateGraphSensor 'ss' "Spare" '%'
busctl call io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1/sensor/graph_2 io.github.cappyt.NiceCooling1.GraphSensor Delete
```

Watch the `SensorsUpdated` signal. This command runs until you stop it, so the test does not run it:

```text
busctl monitor --match "type='signal',interface='io.github.cappyt.NiceCooling1.Manager',member='SensorsUpdated'"
```
