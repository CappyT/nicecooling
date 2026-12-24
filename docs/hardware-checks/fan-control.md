# Fan control check

This procedure checks the daemon on the reference Board: Curves on a Channel, the BIOS snapshot, and the restore after a stop, a kill, a freeze and a restart limit. Each step has a pass line. The check runs the daemon as root and writes `pwmN` attributes of the Channels. Do it with no load on the loop.

Channel 6 (`nct6798` `pwm6`) drives the pump. Its Hardware curve on the reference Board gives 60% at 20 C, 80% at 30 C and 100% from 40 C. The snapshot must record that curve, so every Channel must be in the BIOS mode `pwmN_enable` = 5 before the first start.

## Preconditions

- Fedora 45 on the reference Board. The RPM of task 9.1 is built, or step 1 installs the files by hand.
- `jq` and `python3` are installed. The kernel driver `aquacomputer_d5next` may stay loaded: the daemon ignores its hwmon device.
- Every `pwmN_enable` of `nct6798` reads 5. A Channel that an earlier test left in manual mode goes back to its Hardware curve with `echo 5 | sudo tee /sys/class/hwmon/hwmonX/pwmN_enable`, where `hwmonX` is the directory whose `name` is `nct6798`.
- `/var/lib/nicecooling/` does not exist or is empty: `sudo systemctl stop nicecoolingd; sudo rm -rf /var/lib/nicecooling`.
- The pump safety limit: the check puts Channel 6 on a Curve with a Pump floor of 60%. Watch the water flow in `/sys/class/hwmon/hwmon*/fan2_input` of `asusec`. Stop the daemon with `sudo systemctl stop nicecoolingd` when the flow falls below 60% of its value in step 3.

## Check helper

Run this function in the shell of each step that says "compare with the snapshot". It prints one `DIFF` line for each attribute that differs from the snapshot, and nothing when all match. It skips `pwmN` of a Channel in an automatic mode, because the chip sets that value. Right after a stop it can print `pwm<N>_floor want 0 have 1`: the driver shows the 1 that it stored for about 1.5 s. Run it again then.

```bash
snapcheck() {
  sudo python3 - <<'PY'
import glob, json, os
snap = json.load(open("/var/lib/nicecooling/bios-snapshot.json"))
hw = next(os.path.dirname(p) for p in glob.glob("/sys/class/hwmon/hwmon*/name") if open(p).read().strip() == "nct6798")
for chip in snap["chips"]:
    for ch in chip["channels"]:
        n = ch["channel"]
        auto = int(dict(ch["attributes"])[f"pwm{n}_enable"]) >= 2
        for name, want in ch["attributes"]:
            if auto and name == f"pwm{n}":
                continue
            have = open(f"{hw}/{name}").read().strip()
            if have != want:
                print("DIFF", name, "want", want, "have", have)
PY
}
```

## Steps

1. Install the RPM: `sudo dnf install -y --setopt=install_weak_deps=False $RPM`, with `RPM` set to the path of the package (`docs/hardware-checks/package.md`, Shell variables). Or build and install by hand: `cargo build --release -p nicecoolingd`, then `sudo install -m 755 target/release/nicecoolingd /usr/libexec/nicecoolingd`, `sudo install -m 644 packaging/nicecoolingd.service /usr/lib/systemd/system/`, `sudo install -d /usr/share/nicecooling/boards /usr/share/nicecooling/calibration`, `sudo install -m 644 data/boards/*.toml /usr/share/nicecooling/boards/`, `sudo install -m 644 data/calibration/*.toml /usr/share/nicecooling/calibration/`, `sudo restorecon -R /usr/libexec/nicecoolingd /usr/share/nicecooling`. The check keeps the daemon away from the Leakshield, so that it sends no Feed and no clock write: `sudo install -d /etc/systemd/system/nicecoolingd.service.d` and, in `/etc/systemd/system/nicecoolingd.service.d/no-leakshield.conf`, write `[Service]`, `ExecStart=` and `ExecStart=/usr/libexec/nicecoolingd --no-leakshield` on three lines. Then `sudo systemctl daemon-reload`. Expected: `systemctl cat nicecoolingd` shows the drop-in.
2. Write the state files. `sudo install -d -m 700 /var/lib/nicecooling/profiles/profile_default`. In `/var/lib/nicecooling/state.json` write `{"schema_version":1,"loops":[{"id":"loop_1","name":"Loop","pump_channels":["nct6798_pwm6"],"flow_sensor":"asusec_fan2","calibration_table":"alphacool_17558","water_temperature":"asusec_temp4","leakshield":null,"pump_floor":60}]}`. In `/var/lib/nicecooling/profiles/profile_default/profile.json` write `{"schema_version":1,"id":"profile_default","name":"Default","channels":{"nct6798_pwm6":{"control":"curve","input":"asusec_temp4","points":[[20,60],[50,100]],"smoothing_s":null,"step_limit_pct_per_s":null,"fixed_duty":null}},"pump_floors":{},"slot":1}`. Expected: the Curve gives 60% at 20 C and 100% at 50 C.
3. Record the state before the start: `sudo cat /sys/class/hwmon/hwmon*/fan2_input` of `asusec` (flow), and `pwm6`, `pwm6_enable` of `nct6798`. Start the daemon: `sudo systemctl start nicecoolingd`. Expected: `systemctl is-active nicecoolingd` prints `active`, `/var/lib/nicecooling/bios-snapshot.json` exists, `jq '.chips[0].channels | length'` prints 7, and `/var/lib/nicecooling/lease.json` exists. The journal shows no `manual-at-snapshot` warning.
4. Wait 30 s. Then `cat $NCT/pwm6 $NCT/pwm6_enable; for p in Duty Raw; do busctl get-property io.github.cappyt.NiceCooling1 /io/github/cappyt/NiceCooling1/channel/nct6798_pwm6 io.github.cappyt.NiceCooling1.Channel $p; done`. Expected: Channel 6 follows the Curve. `pwm6` equals `Raw`, and `Raw` equals `round(Duty * 255 / 100)`. `Duty` is the duty that the Curve gives at the mean of the `asusec` `temp4_input` values of the last 5 s (60% at 20 C or below, 100% at 50 C or above). The sensor counts whole degrees, so one sample 1 C lower moves the mean by 0.2 C and `pwm6` by up to 1 raw step. `pwm6_enable` is 1 or 0 (0 only at raw 255). The other Channels do not change: `snapcheck` prints no `DIFF` for Channels 1 to 5 and 7.
5. `sudo systemctl stop nicecoolingd`. Expected: `snapcheck` prints nothing, and `/var/lib/nicecooling/lease.json` is gone. `pwm6_enable` reads 5, as before step 3.
6. Start the daemon, wait 10 s, and save the snapshot: `sudo jq -S 'del(.taken_us)' /var/lib/nicecooling/bios-snapshot.json > ~/snap-a.json`. Run `sudo kill -9 $(systemctl show -p MainPID --value nicecoolingd)`. When `systemctl show -p SubState --value nicecoolingd` prints `auto-restart`, run `snapcheck`. Expected: it prints nothing, because `ExecStopPost` ran before the restart (`RestartSec=2s`). Wait 5 s. Expected: the unit is `active` with a new `MainPID`, and `lease.json` exists again. The restore of `ExecStopPost` matched and removed the lease, so the new start takes the snapshot again (design D8): `sudo jq -S 'del(.taken_us)' /var/lib/nicecooling/bios-snapshot.json | diff ~/snap-a.json -` prints nothing, or only `pwmN` lines of Channels in an automatic mode, because the chip sets those.
7. Run `sudo kill -STOP $(systemctl show -p MainPID --value nicecoolingd)` and note the time. When `systemctl show -p SubState --value nicecoolingd` prints `auto-restart` (after about 10 s), run `snapcheck`. Expected: it prints nothing, the journal shows `Watchdog timeout` and the stop of the unit, and systemd starts the daemon again (`MainPID` changed, the unit is `active`).
8. The restarts of steps 6 and 7 count toward the start limit, so reset the counter first: `sudo systemctl reset-failed nicecoolingd`. Run `kill -9` of the `MainPID` six times, waiting until the unit is `active` between kills, all within 60 s: `for i in 1 2 3 4 5 6; do until [ "$(systemctl is-active nicecoolingd)" = active ]; do sleep 0.2; done; sudo kill -9 $(systemctl show -p MainPID --value nicecoolingd); sleep 0.5; done`. Expected: `systemctl show -p Result --value nicecoolingd` prints `start-limit-hit`, the unit stays `failed`, and `snapcheck` prints nothing.
9. Clean up: `sudo systemctl reset-failed nicecoolingd`, then `sudo rm /etc/systemd/system/nicecoolingd.service.d/no-leakshield.conf` and `sudo systemctl daemon-reload`. Expected: `pwm6_enable` reads 5. Remove the state if wanted: `sudo rm -rf /var/lib/nicecooling`.

## Record

| Step | Result |
|---|---|
| 1 | |
| 2 | |
| 3 | |
| 4 | |
| 5 | |
| 6 | |
| 7 | |
| 8 | |
| 9 | |
