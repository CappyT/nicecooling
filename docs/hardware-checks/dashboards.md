# Dashboards check

This procedure checks the Dashboards on the reference desktop with live sensors: the generated Dashboard, each Tile kind, the Tile limits, the states without the daemon, the keyboard, the CPU use of the chart Tiles, and a user outside the group `wheel`. Each step has a pass line.

## Safety

- Step 5 unplugs the USB cable of the Leakshield. The daemon then raises the Alarm "Leakshield unreachable". Set its response to "None" before step 5: Alarms, "Alarm responses", row "Leakshield unreachable". Otherwise the PC can power off. Step 14 puts the response back.
- Step 6 stops the daemon. The daemon restores the BIOS snapshot at its stop, so the BIOS controls the fans and the pump until step 7. Keep the PC at a low load.
- The Dashboards are a file of the user. No step writes to the daemon or to the Leakshield through a Dashboard.

## Preconditions

- Fedora 45 with GNOME on Wayland. The package files are installed (`docs/app.md`, Install). The unit `nicecoolingd` runs.
- The app runs since 24 hours or more, also with `--background`, so the history store holds 24 hours for step 11. `pgrep -a nicecooling` prints one process.
- The Loop exists, with the Leakshield, the flow sensor, the water temperature sensor and a Pump channel with a speed sensor.
- No Alarm is active.
- A user account outside the group `wheel` for step 12: `sudo useradd -m nctest`, then `sudo passwd nctest`.

## Steps

1. Open Loops. Open the menu of the Loop and click "Create a Dashboard from this Loop". Expected: the Dashboards screen opens on a new tab with the name of the Loop. It shows the pressure, the fill level, the flow, the water temperature, the pump speed and the fans with live values. The chart has its line within 1 s. Compare each value with the Sensors screen. They agree.
2. Click "New Dashboard", "Empty Dashboard". Add one Tile of each kind with "Add Tile": a value on a CPU temperature, a gauge on the pressure, a bar on the fill level, a chart on the water temperature, and a text with the style "Heading". Drag one Tile to another place, and drag its handle to make it larger. Click "Done". Expected: each Tile shows its value, its title and its unit, and each change stays.
3. Open the Tile settings of the value Tile. Turn on "Warning limit", "above", 2 degrees over the value that shows now. Turn on "Alarm limit", "above", 6 degrees over it. Click "Save" and "Done". Give the CPU a load, for example `openssl speed -multi "$(nproc)" -seconds 20 aes-256-cbc`. Expected: over the warning limit the Tile has the amber tint and the triangle. Over the alarm limit it has the red tint and the octagon. The status bar still says "No active Alarms", the tray icon is normal, and no notification shows.
4. Set the same kind of limits on the gauge Tile: first a warning limit under which the pressure is now, then an alarm limit. Look at the ring in the light theme and in the dark theme (GNOME Settings, Appearance). Expected: on the amber tint and on the red tint, in both themes, the filled part of the ring is easy to tell from its track. Both themes draw every Tile. Turn the limits off again.
5. Read "Safety". Open the generated Dashboard. Unplug the USB cable of the Leakshield. Expected: the pressure Tile shows `--`. After 10 s the Overview opens by itself with the Alarm "Leakshield unreachable". Plug the cable. The Alarm closes.
6. Open Dashboards. Run `sudo systemctl stop nicecoolingd`. Expected: each Tile keeps its last value in the dim text color, no Tile has a tint, and the line "Last values" with a time shows above the grid. The chart keeps its line. Click "Edit". Move one Tile and resize one Tile with the mouse. Expected: both work. Click "Done".
7. Run `sudo systemctl start nicecoolingd`. Expected: the values are live again, and the line "Last values" goes away.
8. Set the window to its minimum size of 1100x700, then to the full screen. Expected: at 1100x700 no Tile is cut and the Dashboard has no horizontal scroll. At the full screen the Tiles are wider and keep their height.
9. Quit the app with the tray menu and start it again. Expected: both Dashboards have the same Tiles, places and settings. The first tab is selected.
10. Put the mouse away. Go to Dashboards with Alt+2. With Tab, go to "Edit" and press Enter. Add a Tile with Insert. Move it past another Tile with Alt and an arrow. Resize it with Shift and an arrow. Press Enter and change its sensor. Press Ctrl+Z, then Ctrl+Shift+Z. Press Delete. Press Escape. Expected: each step works with no mouse, and the focus ring shows on the selected Tile. Then turn Edit mode on again and hold Alt+Down for 3 s. Expected: the Tile moves at each repeat of the key, and the grid follows it.
11. Build a Dashboard with 12 chart Tiles of "24 h" on 12 sensors. Leave it open. Run `top -b -d 60 -n 2 -p "$(pgrep -x nicecooling)" | tail -1`. The column `%CPU` of the second sample is the use over 60 s. Expected: below 10% of one core. Write the number in the record. While the charts read, click another tab. Expected: that Dashboard shows within 1 s.
12. Log in as `nctest`. Start the app and open Dashboards. Expected: "No Dashboard yet" shows. Click "New Dashboard", "From Loop", then move a Tile in Edit mode. Expected: it works, and no polkit dialog shows. Log out.
13. As the first user, run `ls -l ~/.config/nicecooling/`. Expected: `dashboards.toml` is there and there is no `dashboards.toml.bad`.
14. Clean up. Click "Reset" on the row "Leakshield unreachable" of "Alarm responses". Delete the Dashboards of this check, if wanted. Remove the account: `sudo userdel -r nctest`.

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
| 10 | |
| 11 (CPU use) | |
| 12 | |
| 13 | |
| 14 | |
