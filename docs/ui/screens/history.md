# History

No comp. The chart follows the pressure chart of `../comps/leakshield-overview.html`.

The screen charts any set of sensors over time. The app records the data, so the history has gaps while no session ran the app. A View keeps a chart setup under a name. A Note keeps a text at a time. The screen also exports, saves as an image and deletes the shown range.

Every function of this screen works in the app alone. It asks no password and works while the daemon is offline.

## Layout

1. Toolbar, in this order:
   - The sensor picker in multi-select mode ("4 sensors"), 190 px.
   - The View button, 190 px. It shows the name of the loaded View, or "View" without one. A long name truncates, and the mark "(changed)" keeps its width.
   - The range button group: "1 h", "24 h", "48 h", "7 d", "30 d", "1 y".
   - The buttons "Back", "Forward", "Now" and "Reset zoom".
   - The menu button "Chart", at the right end.
2. The history chart: it fills the content. One y axis per unit, at most two axes shown (left and right). Sensors with a third unit get their own chart under the first.
3. Legend under the chart: one row per Series, 30 px. From the left: the color mark, the name, the tags, the value at the cursor, and the extremes: "Water temperature 31.4 °C, min 30.9, max 31.8". The caption "Values outside the axis limits" shows under the name.

A toolbar that does not fit wraps. At the minimum window it has two rows: the sensor picker, the View button and the ranges, then the navigation buttons and "Chart".

### Chart rules

- A window of 48 hours or less draws the 1 s samples, when the store holds them for every Series of the chart, hidden or not. Every other window draws the 1 minute rows. All Series of a window use the same kind.
- With 1 minute rows the line is the mean, and a band of the Series color at 20% opacity goes from the minimum to the maximum. The hint under the legend says so.
- A gap in the data is an empty region with a hatched ground and the label "No data: the app did not run". The label is in the middle of the widest gap. No label shows when this gap has no room for it. Lines do not cross a gap. When every shown Series is not recorded, the label is "No data: not recorded".
- Warnings and Alarms are vertical markers at their time, with the severity icon at the top.
- A Note is a vertical dashed line in `fg-dim` at its time, in every chart of the screen, with the icon `pencil` at the lower end of the plot.
- Series use the colors `s1` to `s6` in the order of the legend, with a line of 2 px and no fill. A Series at position 7 or later repeats the colors with a dashed line.
- With the fill on, the area from the line to the lower edge of the plot has the color of the line at 10% opacity.
- An axis is automatic, or it has a fixed minimum and a fixed maximum. Fixed limits cut a line at the edge of the plot. They apply to every chart of the screen with that unit.

### View menu

A click on the View button opens the menu. It has one row per View, with a check mark on the loaded one. Under a separator it has the commands "Save view", "Save view as", "Rename view" and "Delete view". The last two act on the loaded View. A command that is off shows its reason as a caption under its name.

A View holds the Series in their order, their styles, the hidden Series, the axis limits and the range length. It holds no time and no zoom.

### Menu "Chart"

"Notes", "Axis limits", "Export to CSV", "Save as image" and "Delete data", in this order. A command that is off shows its reason as a caption under its name.

### Style popover of a legend row

A popover of 280 px under the color mark:

| Row | Control |
|---|---|
| "Color" | Six swatches of 24 px, `s1` to `s6`. The selected one has a 2 px `accent-bg` outline |
| "Custom color" | Input with the placeholder "#RRGGBB". The reason or the caption shows under it |
| "Line width" | Button group "1", "2", "3", "4", with the unit px |
| "Fill" | Switch |

A series color follows the theme. A custom color is the same in both themes.

### Dialogs

Each dialog is 440 px wide. "Notes" and "Axis limits" are 480 px wide.

| Dialog | Content | Buttons |
|---|---|---|
| "Save view as", "Rename view" | "Name": input, 48 characters at most. The reason shows under it | "Cancel", "Save" |
| Delete a View | "Delete the View Loop temperatures?" and the caption "The chart and the history do not change." | "Cancel", "Delete view" (destructive) |
| "Axis limits" | One row per unit of the chart: the unit, the switch "Automatic", and the number inputs "Minimum" and "Maximum". The inputs are off while "Automatic" is on. When it goes off, they take the limits that the axis shows. The reason shows under the row | "Close" |
| "Add note", "Edit note" | The time as text, and "Text": input, 120 characters at most | "Delete note" at the left (edit only), "Cancel", "Save" |
| "Notes" | One row per Note, the newest first: the time, the text, "Show" and "Delete" | "Close" |
| "Export to CSV" | "Range": the start and the end. "Series": their number. "Data": button group "1 s samples" and "1 minute rows". "Minimum and maximum": switch, for 1 minute rows only, off by default. The estimate: "Up to 86 401 rows, about 5.4 MB" | "Cancel", "Export" (suggested) |
| "Delete data" | "Scope": button group "Shown series" and "All series". The sentence with the numbers. The caption "A minute row that is partly in the range is deleted too." | "Cancel", "Delete" (destructive) |

- "Export" closes the dialog and opens the file dialog of the system in the home directory. The proposed name is `nicecooling-history-<start>-<end>.csv`.
- "Save as image" has no dialog of its own. It opens the file dialog of the system with the name `nicecooling-history-<start>-<end>.png`.
- When the store does not hold the samples of the range, "Data" shows "1 minute rows" as text, with no other choice.

## States

| State | What the user sees |
|---|---|
| Empty | No sensor selected: "Select sensors to chart." with the picker open |
| No data | The range has no sample: "No data in this range. The app records the history while it runs." |
| Loading | The axes show at once. The lines appear when the query ends. A thin progress bar runs under the toolbar after 300 ms |
| Daemon offline | The chart still works: the history is in the app. The live edge stops, and the offline banner shows. No row has the tag "Sensor not found". Views, Notes, the export, the image and the delete still work |
| Not recorded | The picker row and the legend row have the neutral tag "Not recorded". The chart draws the stored rows |
| Sensor not found | The daemon is connected and does not report the sensor of a Series. The legend row has the name that the View stored and the neutral tag "Sensor not found". The chart draws the stored rows. The Series stays in the View |
| View changed | The View button reads "Loop temperatures (changed)", and "Save view" is on |
| Values outside fixed limits | The line ends at the edge of the plot. The legend row has the caption "Values outside the axis limits", and its minimum and maximum come from all values |
| Red or amber custom color | The color applies. The popover has the caption "Red and amber mark Alarms and Warnings." |
| Views file error | A row on `warning-tint` with the Warning icon under the toolbar: "The saved Views cannot be read." and the path. The menu holds no View. The chart works. The next save of a View keeps the old file with the suffix `.bad` |
| Newer Views file | The menu holds no View. "Save view" and "Save view as" are off: "The Views file is from a newer version of nicecooling." |
| Database error | "The history database cannot be read." with the path and the button "Try again" |
| Newer database | The database error state with the text "The history database is from a newer version of nicecooling." and the path. The app records nothing |
| Counting | The dialog "Delete data" shows a spinner and "Counting the rows." "Delete" is off. A change of the scope counts again |
| Nothing to delete | The dialog reads "No rows in this range." and "Delete" is off |
| Large export | An estimate above 100 MB has the Warning icon. "Export" stays on |
| Export running | A row under the toolbar: "Exporting to CSV", a progress bar, the percent and the button "Cancel". The dialog is closed, and the rest of the screen works |
| Operation running | An export, a delete, a prune after a change of a period or a compaction runs. "Export to CSV" and "Delete data" are off, and so is every command that adds, changes or deletes a Note: "A history operation is running." The chart, the Notes in it, the Views and "Save as image" work |
| Result | A `notification` in the window: "Exported 86 400 rows" or "Image saved", with the path |
| Write failed | A `notification` that stays until the user closes it: "The file cannot be written", with the path and the error text |
| Compaction did not run | A `notification` that stays until the user closes it: "The file was not compacted", with the reason. The rows stay deleted |
| Alarm | Markers in the chart. The poweroff banner shows above when a countdown runs |

## Interactions

- Drag in the chart selects a time range and zooms to it. The mouse wheel zooms around the cursor. Shift and drag pans. Double click resets the zoom.
- Left and Right move the cursor by one sample. Plus and Minus zoom. Home goes to the start of the range, End to now.
- Hover shows a vertical cursor line and the values in the legend.
- A click on the color mark of a legend row opens the style popover. A click on the rest of the row hides or shows that Series.
- With "Now" active the chart follows the live values.
- A click on an Alarm marker opens the Alarms screen at that entry.
- A secondary click in the chart opens a menu with "Add note here", for the time under the pointer. The key N opens the dialog "Add note" for the time of the cursor. Without a cursor, N does nothing.
- A pointer over a Note icon shows the text and the time of the Note. A click on the icon opens the dialog "Edit note". The time of a Note does not change. "Delete note" and "Delete" remove a Note at once.
- "Show" in the dialog "Notes" closes the dialog and puts the Note in the middle of the window, with the range length of the toolbar and no zoom. A window that would end after the present time follows the present time.
- A click on a View loads it. The window then follows the present time with no zoom. The app asks no question about a change that was not saved.
- The first open of the screen after the start of the app loads the last loaded View. An open from a sensor of another screen, for example Enter on the Sensors screen, shows that sensor only and loads no View.
- A change of a style or of an axis limit shows in the chart at once. An input applies when it loses the focus or on Enter.
- Escape closes a menu, the popover or a dialog. It does not stop an export.

## Image

"Save as image" writes a PNG of 1920 x 1080 px in the colors of the theme that the app shows. The ground is `card`. The text has the font of the window: the first of Adwaita Sans and Inter that has a bold face of its own, else the default sans-serif font of the system. The image has no cursor and no control.

| Part | Place and size |
|---|---|
| Margin | 48 px on each side. The content is 1824 x 984 px |
| Title row | 64 px high, at the top. At the left the title in 32 px text, weight 700, in `fg`: the name of the loaded View, or "History". At the right the range in 20 px text in `fg-dim`: "2026-11-24 17:13:05 to 2026-11-25 17:13:05". A long title truncates and the range keeps its width |
| Charts | Between the title row and the legend, over the full width. Each chart has the same height. The gap between two charts is 24 px, and so is the gap between the last chart and the legend |
| Axis labels | 16 px text in `fg-dim`. The values are at the left and the right of the plot in columns of 72 px. The unit is above the values. The times are under the plot in a row of 24 px |
| Legend | At the bottom. Up to 4 columns of 440 px, 21 px apart. Rows of 28 px in 18 px text. The rows fill the first line from the left, then the next line |

- A legend entry is a color mark of 24 px with the width and the dash of the line, the name, the unit, the minimum and the maximum: "Water temperature (°C), min 30.9, max 31.8". A long name truncates and the numbers keep their width. A hidden Series has no line and no entry.
- Lines, fills, bands, gaps, markers and Notes look as on the screen, with the same widths in px.
- The text of a Note is 16 px text next to the lower end of its line: its first 40 characters, then "..." when it is longer. It is at the left of the line when the right side has no room.

The height of a chart follows from these numbers:

| Shown Series | Legend | 1 chart | 2 charts | 3 charts |
|---|---|---|---|---|
| 1 to 4 | 28 px | 868 px | 422 px | 273 px |
| 5 to 8 | 56 px | 840 px | 408 px | 264 px |
| 29 to 32 | 224 px | 672 px | 324 px | 208 px |

## Copy

| Place | Text |
|---|---|
| Toolbar | "Sensors", "View", "1 h", "24 h", "48 h", "7 d", "30 d", "1 y", "Back", "Forward", "Now", "Reset zoom", "Chart" |
| Hint for 1 minute rows | "1 minute rows: the line is the mean, the band goes from the minimum to the maximum." |
| Gap label | "No data: the app did not run", "No data: not recorded" |
| Empty, no data | "Select sensors to chart.", "No data in this range. The app records the history while it runs." |
| Tags and caption of a legend row | "Not recorded", "Sensor not found", "Values outside the axis limits" |
| View button | "Loop temperatures", "Loop temperatures (changed)" |
| View menu | "Save view", "Save view as", "Rename view", "Delete view" |
| View menu, reasons | "32 Views exist. Delete a View to save a new one.", "A View holds 32 series at most.", "The Views file is from a newer version of nicecooling.", "No View is loaded.", "The View has no change." |
| View name | "Name", "A View with this name exists.", "Cancel", "Save" |
| Delete a View | "Delete the View Loop temperatures?", "The chart and the history do not change.", "Delete view" |
| Views file | "The saved Views cannot be read." |
| Menu "Chart" | "Notes", "Axis limits", "Export to CSV", "Save as image", "Delete data" |
| Menu "Chart", reasons | "A history operation is running.", "Select sensors to export.", "No chart to save.", "The history database is not open." |
| Style popover | "Color", "Custom color", "Line width", "Fill", "Enter a color as #RRGGBB.", "Red and amber mark Alarms and Warnings." |
| Axis limits | "Automatic", "Minimum", "Maximum", "The minimum must be below the maximum.", "Enter a number from -1 000 000 to 1 000 000.", "Close" |
| Notes | "Add note here", "Add note", "Edit note", "Text", "Save", "Delete note", "Show", "Delete", "500 Notes exist. Delete a Note to add a new one.", "No Notes. Make a secondary click in the chart to add one." |
| Export dialog | "Range", "Series", "Data", "1 s samples", "1 minute rows", "Minimum and maximum", "Up to 86 401 rows, about 5.4 MB", "Export" |
| Export running and result | "Exporting to CSV", "Cancel", "Exported 86 400 rows" |
| Image result | "Image saved" |
| Failure | "The file cannot be written" |
| Delete data | "Scope", "Shown series", "All series", "No series is shown.", "Counting the rows.", "Delete about 1 800 samples and 30 minute rows of 3 series from 14:00:00 to 14:09:59? You cannot undo this.", "No rows in this range.", "A minute row that is partly in the range is deleted too.", "Delete" |
| Compaction | "The file was not compacted" |
| Database error | "The history database cannot be read.", "The history database is from a newer version of nicecooling.", "Try again" |
| Image | "History" as the title without a View |
