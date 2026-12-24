# History chart check

This procedure checks the Views, the styles, the axis limits, the Notes and the image of the History screen on the reference desktop. Run steps 1 to 6 in the light theme and again in the dark theme. Each step has a pass line.

## Safety

- The check deletes no recorded row and writes to no Channel.
- Step 5 stops the daemon. The stop restores the BIOS snapshot, so the BIOS drives the fans and the pump until the daemon starts again.

## Preconditions

- Fedora 45 with GNOME on the reference desktop. The package files are installed (`docs/app.md`, Install). The unit `nicecoolingd` runs.
- The app ran for the last 2 hours or more. The Sample period is 48 hours.
- The font Adwaita Sans or Inter is installed: `fc-list | grep -cE 'Adwaita Sans|Inter'` prints 1 or more.
- `file` and an image viewer are installed.

## Steps

1. Save a View. On the History screen select 4 sensors: 3 temperatures and one Channel. Set the range "1 h". Click the color mark of the first legend row: set the custom color `#3A944A`, the line width 4 and the fill on. Open the menu "Chart", "Axis limits": turn "Automatic" off for °C and set the minimum 20 and the maximum 45. Press the View button, "Save view as", and save with the name `Check`. Expected: the first line is green, 4 px wide and has a fill down to the lower edge. The °C axis goes from 20 to 45. The View button reads "Check".
2. Restart the app. Quit the app, start it and open the History screen from the sidebar. Expected: the View button reads "Check" with no "(changed)". The chart has the 4 sensors, the green line, the fill and the axis limits of step 1.
3. Add two Notes. Make a secondary click in the chart, press "Add note here" and save the text `Note from the mouse`. Move the pointer to another place in the chart, click it once and press N. Save the text `Note from the key`. Expected: each Note is a vertical dashed line with a pencil icon, in every chart of the screen. A pointer over an icon shows the text and the time.
4. Show a Note and save the image. Open the menu "Chart", "Notes". Press "Show" of a Note that is older than 30 minutes. Expected: the dialog closes and the Note is in the middle of the window. A younger Note moves the window to the present time. Open the menu "Chart", "Save as image", and pick a file. Expected: the message "Image saved" shows the path. `file <path>` prints `PNG image data, 1920 x 1080`. The image has the title "Check" and the colors of the theme. It shows the same lines, fills, limits, gaps, Notes and legend values as the screen. Its text has the font of the window, and its title is bold. It has no cursor line and no button.
5. Work with the daemon stopped. Run `sudo systemctl stop nicecoolingd`. Take one sensor out of the chart, then load the View "Check" again. Add a Note. Expected: the offline banner shows. The View loads with its 4 sensors and no tag "Sensor not found". The new Note shows. Run `sudo systemctl start nicecoolingd`.
6. Delete a sensor of the View. On the Sensors screen create a Derived sensor `Check sensor` and wait 1 minute. Add it to the chart and press "Save view". Delete the Derived sensor. Expected: its legend row has the name `Check sensor`, the tag "Sensor not found" and its stored line. Take the sensor out of the chart in the sensor picker.
7. Stop the recording of a sensor. In Settings, "Recorded sensors", turn the switch of one sensor of the View off. Expected: its legend row has the tag "Not recorded". Wait 5 minutes and turn the switch on again. Expected: the tag is gone, and the line has a gap of about 5 minutes.

## End

Delete the View "Check" in the View menu. Delete the Notes of the check in the dialog "Notes".

## Record

Date, app version, kernel version:

| Step | Light theme | Dark theme |
|---|---|---|
| 1. Save a View | | |
| 2. Restart the app | | |
| 3. Two Notes | | |
| 4. Show a Note and save the image | | |
| 5. Daemon stopped | | |
| 6. Sensor not found | | |
| 7. Recording off and on | | |
