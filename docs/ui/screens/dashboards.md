# Dashboards

Comps: `../comps/dashboards.html` (view, 1280x800), `../comps/dashboards-edit.html` (Edit mode and minimum sizes, 1100x700; with `&dialog=tile` the Tile settings).

A Dashboard is a page that the user builds from Tiles. It answers the questions that the user chose, next to the fixed Overview. The Overview stays the start screen and the screen that opens on an Alarm.

Every function of this screen works in the app alone. It asks no password and works while the daemon is offline.

## Layout

From the top:

1. Global banners (see `app-shell.md`).
2. Tab strip, 38 px: one tab per Dashboard in the stored order. Tabs that do not fit go into the "More" menu. At the right end the buttons "New Dashboard" and "Edit", 28 px high.
3. Toolbar of Edit mode, 46 px, only in Edit mode.
4. The line of a failed write, only after a failed write.
5. The line of the last values, only while the daemon is offline or down.
6. The grid.

The tab strip and the toolbar do not scroll. The parts 4 to 6 scroll vertically, never horizontally.

- When the selected tab is in the "More" menu, the button "More" has the look of a selected tab, and the row of that tab has a check mark.
- "New Dashboard" opens a menu: "Empty Dashboard", then one row per Loop, for example "From Loop 'Main loop'".
- In Edit mode the tab strip has no button "Edit": "Done" of the toolbar ends the mode.

### Grid

The grid has 12 columns and at most 64 rows. It fills the content width less 24 px at each side. A row is 60 px high at every window size. The gap is 12 px between columns and between rows. The column width follows the window.

| Window width | Grid width | Column width | Tile 3x3 | Tile 6x3 |
|---|---|---|---|---|
| 1100 px | 832 px | 58.3 px | 199 x 204 px | 410 x 204 px |
| 1280 px | 1012 px | 73.3 px | 244 x 204 px | 500 x 204 px |
| 1920 px | 1652 px | 126.7 px | 404 x 204 px | 820 x 204 px |

At 1100x700 with no banner, 8 rows show without a scroll. In Edit mode 7 rows show.

### Tile kinds

Sizes are columns by rows. The pixel sizes are for a window of 1100 px.

| Kind | Minimum size | Default size |
|---|---|---|
| Value | 2x1: 129 x 60 px | 3x1: 199 x 60 px |
| Gauge | 2x2: 129 x 132 px | 3x3: 199 x 204 px |
| Bar | 2x1: 129 x 60 px | 4x1: 269 x 60 px |
| Chart | 3x2: 199 x 132 px | 6x3: 410 x 204 px |
| Text | 1x1: 58 x 60 px | 4x1: 269 x 60 px |

A Tile has the `card` ground, the shadow and the radius of a card, 12 px of padding at the sides and 8 px at the top and the bottom. A Tile of 1 row has 44 px inside, a Tile of 2 rows 116 px and a Tile of 3 rows 188 px.

Parts that every Tile with a sensor has:

- Title: one `caption` line of 16 px in `fg-dim`, at the top left. A long title truncates with an ellipsis.
- One icon of 12 px before the title, with a gap of 4 px: the Warning icon, the Alarm icon or the icon of a missing value.
- Unit: `caption` text in `fg-dim`, a separate text run after the number with a gap of 4 px.
- Limit caption, only in a limit state and only from 2 rows up: one `caption` line in the last 16 px of the Tile.

The y values below count from the top of the inside of the Tile.

| Kind and size | Geometry |
|---|---|
| Value, 1 row | Title at y 0. Number in `tile-value` at y 16, 22 px high. The unit is after the number |
| Value, 2 rows or more | Title at y 0. Number in `numeral`, 32 px high, in the middle between the title and the limit caption. A unit that has no room after the number is under it |
| Bar, 1 row | Title and number as a value Tile of 1 row. Track at y 40, 4 px high |
| Bar, 2 rows or more | Title at y 0. Number in `tile-value` at y 16. Track at y 44, 8 px high |
| Gauge | Title at y 0. The ring is centered in the space from y 20 to the bottom. The number is in the center of the ring and the unit is under it. The limit caption is centered in the opening of the ring |
| Chart | Header line of 22 px: the title at the left, the newest value in `tile-value` with its unit at the right. Under it the plot, over the full inside width. The limit caption is at the left under the plot |
| Text, heading | One line in `heading`, at the bottom left. No card ground and no shadow |
| Text, note | `body` text in `fg` that wraps. The last line that fits ends with an ellipsis when the text is longer |

A Tile of 1 row has its title and its number on the same lines as each neighbor of 1 row.

Ring of a gauge:

- An arc of 270 degrees with its opening of 90 degrees at the bottom.
- The outer diameter is the inside width or the inside height less 20 px, the smaller of the two, and 240 px at most.
- The ring is 8 px wide under a diameter of 140 px, and 12 px wide from 140 px.

| Gauge at 1100 px | Diameter | Ring width | Number |
|---|---|---|---|
| 2x2 | 96 px | 8 px | `tile-value` |
| 3x3 | 168 px | 12 px | `numeral` |
| 4x4 and larger | 240 px | 12 px | `numeral` |

A gauge under 3 columns or under 3 rows has the number in `tile-value`.

Plot of a chart:

| Chart | Left | Right | Top | Bottom | Labels |
|---|---|---|---|---|---|
| Under 4 columns or under 3 rows | 0 px | 0 px | 12 px | 16 px | No axis label |
| 4x3 or larger | 36 px | 4 px | 20 px | 30 px | The values of the axis at the left |

The line is 2 px in `s1`. A Tile of 3x2 has a plot 66 px high, and a Tile of 6x3 has a plot 116 px high. A limit line is a dashed line of 1 px with its value as a label above its left end. The label draws over the line of the chart, on the ground color of the Tile. The grid has no solid line at the height of a limit line. The value axis covers the limit values.

### Number that is too wide

A number keeps the decimals that the Tile sets when it fits. When it does not fit:

1. The Tile drops one decimal after the other, down to 0, and shows the rounded number at the first count that fits. A value Tile of 2 rows or more first puts the unit under the number.
2. When the number with 0 decimals does not fit, its text gets smaller, to the largest size at which it fits. A unit on the same line gets smaller by the same factor.

The Tile never cuts the number, never ends it with an ellipsis and never hides a digit before the decimal point. The tooltip and the accessible text have the number with all its decimals.

| Tile | Free width of the number |
|---|---|
| Value of 1 row, bar | The inside width, for the number, the gap and the unit |
| Value of 2 rows or more | The inside width, for the number alone |
| Chart | The inside width less 25 px, for the number, the gap and the unit. The title truncates first |
| Gauge | The inner diameter of the ring less 8 px, for the number alone: 72 px at 2x2 and 136 px at 3x3 |

| Value with 3 decimals, in a value Tile of 2x1 at 1100 px | The Tile shows |
|---|---|
| 2840 rpm | `2 840.00 rpm` |
| -12.345 mbar/min | `-12.3 mbar/min` |
| 12345678 rpm | `12 345 678 rpm`, at 0.89 of the text size |

### Toolbar of Edit mode

From the left: "Add Tile", then the icon buttons "Undo" and "Redo". At the right end: the menu button "Dashboard" and the suggested button "Done".

- "Add Tile" opens a menu of the kinds: "Value", "Gauge", "Bar", "Chart", "Text". A pick opens the Tile settings.
- The menu "Dashboard" has "Rename", "Move left", "Move right" and "Delete Dashboard", for the selected Dashboard. "Rename" opens a popover with one input.
- "Delete Dashboard" opens a dialog 440 px wide: "Delete the Dashboard 'Main loop'? Its 9 Tiles are removed." with the buttons "Cancel" and "Delete Dashboard" (destructive).

### Tile settings

A dialog 480 px wide with the title "Tile settings". One row of 42 px per field: the label at the left, the control at the right.

| Field | Control | Kinds |
|---|---|---|
| "Kind" | Select of the five kinds | All |
| "Sensor" | Sensor picker | All but Text |
| "Title" | Input, 40 characters at most. The placeholder is the name of the sensor | All but Text |
| "Decimals" | Select, 0 to 3 | All but Text |
| "Minimum", "Maximum" | Number inputs with the unit | Gauge, Bar |
| "Time span" | Select: "5 min", "15 min", "1 h", "6 h", "24 h" | Chart |
| "Warning limit", "Alarm limit" | Switch, a select with "above" and "below", and a number input with the unit | All but Text |
| "Text" | Input, 200 characters at most | Text |
| "Style" | Select: "Heading", "Note" | Text |

- Under the limits a caption says: "A limit colors this Tile only. It raises no Alarm and runs no alarm response."
- Buttons: "Remove" at the left, only for a stored Tile. At the right "Cancel" and "Save" (suggested).
- While "Save" is off, the reason shows as a caption above the buttons.

## States

### Values

| State | What the user sees |
|---|---|
| Live | The number in `fg`. The filled part of a ring, a bar and the line of a chart have `s1`. A value outside the range of a ring or a bar fills it fully or not at all, and the number is the real value |
| Sensor without a value | "--" without a unit, and the dashed-circle icon in `fg-dim` before the title. A ring and a bar show their track only. The line of a chart ends where the value stopped. No limit state. The other Tiles stay live |
| Sensor not in the sensor list | "Sensor not found" in `fg` and the stored sensor id in Adwaita Mono, two lines of 14 px under the title. No value, ring, bar or line. Without an own title the Tile has no title line. The Tile keeps the id and shows the value when the sensor returns |
| Daemon offline or down, after values in this run | The shell banner. The last value in `fg-dim` with its unit. No limit state. One caption line above the grid: "Last values 21:40:12". A ring and a bar keep their filled part. A chart still draws the stored history |
| Daemon offline or down, no answer in this run | "--" in each Tile with a sensor. No Tile shows "Sensor not found", because the app has no sensor list |
| Connecting | The shell shows "Connecting to the daemon" in place of the screen for at most 2 s. Then one of the two rows above applies |
| Alarm of the daemon | The window shows the Overview. Edit mode ends, and an open dialog closes without a save. Each stored change stays |
| Chart before its first read | The header with its value, and an empty plot with no text |
| Chart with no stored sample | "No data in this time span." in the center of the plot |
| Chart whose first read fails | "The history cannot be read." in the center of the plot. A later read that fails keeps the line |
| Text of a chart that does not fit in the plot | A smaller text, so that all of it shows |

### Tile limits

| Part | Warning state | Alarm state |
|---|---|---|
| Ground | `warning-tint` | `alarm-tint` |
| Icon before the title | Filled triangle in `warning` | Filled octagon in `alarm` |
| Number | `warning` | `alarm` |
| Filled part of a ring, bar | `warning` | `alarm` |
| Title, unit, limit caption, labels of a plot | `fg` | `fg` |
| Line of a chart | `s1` | `s1` |
| Limit lines of a chart, in every state | Dashed, `warning` | Dashed, `alarm` |
| Limit caption, from 2 rows up | "above 35.0 °C" | "above 40.0 °C" |
| Limit caption that does not fit | "> 35.0 °C", in a smaller text when this does not fit either | "> 40.0 °C" |
| Tooltip and accessible text, always | "Warning limit: above 35.0 °C" | "Alarm limit: above 40.0 °C" |

The alarm limit wins when both hold. A Tile limit changes its Tile only: the status bar, the sidebar, the tray icon and the list of active Alarms do not change. A Tile never has the solid Alarm field.

### Empty states and the file

| State | What the user sees |
|---|---|
| No Dashboard | No tab strip. One card "No Dashboard yet" with the text "A Dashboard is a page that you build from Tiles: values, gauges, bars, charts and texts." and the button "New Dashboard" |
| Dashboard with no Tile | The text "No Tile yet" and the button "Add Tile", which turns Edit mode on and opens the menu of the kinds |
| No file | The state "No Dashboard yet". The app writes the file at the first change |
| File loaded | The Dashboards |
| File not valid | No tab strip. One card with the Warning icon and "The Dashboards file cannot be read.", the path, and the first fault, for example "Dashboard 1, Tile 2: it covers a cell of Tile 1". For a file that does not parse, the text of the error is in place of the fault. Buttons: "Try again" and "Start with no Dashboard" |
| File of a newer version | No tab strip. One card with "The Dashboards file comes from a newer nicecooling. This version does not change it." and the path. No button |
| Failed write | A row of 40 px on `alarm-tint` above the grid: the octagon, "The Dashboards cannot be stored:" with the text of the error, and the button "Try again". The change stays on the screen. The row goes away after the next good write |

"Start with no Dashboard" renames the file to `dashboards.toml.bad` and replaces an older file of that name.

### Edit mode

| State | What the user sees |
|---|---|
| Edit mode on | The toolbar. The free cells as outlines of 1 px in `border` with a radius of 6 px, from row 0 to 8 rows below the last Tile. A Dashboard with no Tile shows 8 rows of cells |
| Selected Tile | The focus ring, also after a mouse action, and the resize handle: a square of 12 px in `accent-bg` at the lower right corner |
| Drag, target possible | A solid outline of 2 px in `accent` with a radius of 12 px around the target cells |
| Drag, target not possible | A dashed outline of 2 px in `border-strong`. The Tile goes back at the release |
| Daemon offline | The handle and every command stay on. The sensor picker lists the sensors of the last sensor list |
| No change to undo or redo | "Undo" or "Redo" is off |
| First or last tab | "Move left" or "Move right" is off |

### Count limits

A command at its limit is off, and its tooltip gives the reason.

| Limit | Off | Tooltip |
|---|---|---|
| 16 Dashboards | "New Dashboard", and "Create a Dashboard from this Loop" in Loops | "A user can have 16 Dashboards." |
| 48 Tiles | "Add Tile" | "A Dashboard can have 48 Tiles." |
| 12 chart Tiles | "Chart" in the menu of the kinds, and in "Kind" for a Tile of another kind | "A Dashboard can have 12 chart Tiles." |

### Tile settings that cannot be saved

"Save" is off and the caption gives the reason: "Choose a sensor.", "Enter a text.", "Enter a number.", "The maximum must be above the minimum." or "This Dashboard has no free place for this Tile."

## Interactions

The grid is one focus stop. The tabs, "More", "New Dashboard", "Edit" and the buttons of the toolbar are focus stops before it. "Edit" selects the first Tile and gives the focus to the grid.

| Key | Outside Edit mode | In Edit mode |
|---|---|---|
| Left, Right | Select the previous or the next Tile in reading order | The same |
| Up, Down | Select the nearest Tile above or below that shares a column | The same |
| Enter | Open History with the sensor of the Tile | Open the Tile settings |
| Alt with an arrow | | Move the Tile to the next free place in that direction, over the Tiles in its way |
| Shift+Right, Shift+Down | | Make the Tile one cell larger |
| Shift+Left, Shift+Up | | Make the Tile one cell smaller |
| Delete | | Remove the Tile |
| Insert | | Open "Add Tile" |
| Ctrl+Z, Ctrl+Shift+Z | | Undo, redo |
| Escape | Close a menu | Close a dialog or a menu, else end Edit mode. During a drag: put the Tile back |
| Tab | Leave the grid | Leave the grid |

- Left and Right stop at the first and the last Tile. Two Tiles at the same distance above or below: the one with the lowest column. With no selected Tile, an arrow key selects the first Tile.
- Outside Edit mode the focus ring shows only after a key: around the selected Tile, or around the grid with no selected Tile. A mouse action shows no ring, also when it gives the focus to the grid.
- After each key the grid scrolls so that the selected Tile shows. A drag does not scroll the grid.
- Alt+2 opens this screen.

Mouse:

- Outside Edit mode a click on a Tile with a sensor opens History with that sensor. A text Tile takes no click. A drag moves nothing.
- A hover shows the tooltip, in both modes: the full name of the sensor, the value with all the decimals that the Tile sets, the Tile limits and, for a live value, its age. A gauge and a bar also show their range, and a chart shows its time span. No Tile shows its range or its time span on its face.
- In Edit mode a click selects a Tile, a double click opens the Tile settings, a drag moves the Tile, and a drag of the handle changes its size. The place and the size change by the distance of the drag, to the nearest cell.
- A move onto a Tile does not happen. A resize stops at a neighbor, at the minimum size, at the right edge, at 8 rows and at the last row. No other Tile moves.

Edit mode:

- Each change is stored within 2 s. There is no step that stores and no step that discards.
- "Undo" takes back the last 50 changes of the session, also a rename, a tab move and a delete of a Dashboard. "Undo" and "Redo" show the Dashboard that they change. "New Dashboard" and the end of Edit mode clear the list.
- "Done", Escape and a change to another screen end Edit mode. Another tab keeps it on.
- A new Tile gets the default size of its kind at the first free place in reading order, and is the selected Tile.
- "Remove" and Delete ask no question. The next Tile becomes the selected one.
- In the Tile settings of a new Tile, a pick of a sensor sets the decimals and the range from the unit, until the user edits that field. In a stored Tile a pick changes neither.
- "Empty Dashboard" adds a Dashboard, selects it and turns Edit mode on. A row of a Loop adds a Dashboard with Tiles for the parts of the Loop and keeps the mode as it is.

## Copy

The Italian text is a length check.

| Place | English | Italian (length check) |
|---|---|---|
| Sidebar, title | "Dashboards" | "Dashboard" |
| Tab strip | "More" | "Altro" |
| Tab strip | "New Dashboard" | "Nuova Dashboard" |
| Tab strip | "Edit" | "Modifica" |
| New Dashboard menu | "Empty Dashboard" | "Dashboard vuota" |
| New Dashboard menu | "From Loop 'Main loop'" | "Dal Loop 'Main loop'" |
| Name of an empty Dashboard | "Dashboard 1" | "Dashboard 1" |
| Toolbar | "Add Tile" | "Aggiungi riquadro" |
| Toolbar | "Undo", "Redo", "Done" | "Annulla", "Ripeti", "Fine" |
| Dashboard menu | "Dashboard" | "Dashboard" |
| Dashboard menu | "Rename" | "Rinomina" |
| Dashboard menu | "Move left", "Move right" | "Sposta a sinistra", "Sposta a destra" |
| Dashboard menu | "Delete Dashboard" | "Elimina la Dashboard" |
| Delete dialog | "Delete the Dashboard 'Main loop'? Its 9 Tiles are removed." | "Eliminare la Dashboard 'Main loop'? I suoi 9 riquadri vengono rimossi." |
| Delete dialog, one Tile | "Delete the Dashboard 'Main loop'? Its 1 Tile is removed." | "Eliminare la Dashboard 'Main loop'? Il suo riquadro viene rimosso." |
| Dialogs | "Cancel", "Save", "Remove" | "Annulla", "Salva", "Rimuovi" |
| Tile settings | "Tile settings" | "Impostazioni del riquadro" |
| Tile settings | "Kind", "Sensor", "Title", "Decimals" | "Tipo", "Sensore", "Titolo", "Decimali" |
| Tile settings | "Minimum", "Maximum" | "Minimo", "Massimo" |
| Tile settings | "Time span" | "Periodo" |
| Time span | "5 min", "15 min", "1 h", "6 h", "24 h" | "5 min", "15 min", "1 h", "6 h", "24 h" |
| Tile settings | "Warning limit", "Alarm limit" | "Limite di avviso", "Limite di allarme" |
| Direction | "above", "below" | "sopra", "sotto" |
| Tile settings | "Text", "Style", "Heading", "Note" | "Testo", "Stile", "Titolo", "Nota" |
| Kinds | "Value", "Gauge", "Bar", "Chart", "Text" | "Valore", "Indicatore", "Barra", "Grafico", "Testo" |
| Note on limits | "A limit colors this Tile only. It raises no Alarm and runs no alarm response." | "Un limite colora solo questo riquadro. Non genera Allarmi e non esegue la risposta agli allarmi." |
| Save is off | "Choose a sensor." | "Scegli un sensore." |
| Save is off | "Enter a text." | "Inserisci un testo." |
| Save is off | "Enter a number." | "Inserisci un numero." |
| Save is off | "The maximum must be above the minimum." | "Il massimo deve essere sopra il minimo." |
| Save is off | "This Dashboard has no free place for this Tile." | "Questa Dashboard non ha un posto libero per questo riquadro." |
| Limit caption | "above 35.0 °C" | "sopra 35,0 °C" |
| Limit caption that does not fit | "> 35.0 °C" | "> 35,0 °C" |
| Tooltip | "Warning limit: above 35.0 °C" | "Limite di avviso: sopra 35,0 °C" |
| Tooltip | "Alarm limit: above 40.0 °C" | "Limite di allarme: sopra 40,0 °C" |
| Tooltip | "1 s ago" | "1 s fa" |
| Tooltip of a gauge and a bar | "Range: 0 to 450 mbar" | "Intervallo: da 0 a 450 mbar" |
| Tooltip of a chart | "Time span: 1 h" | "Periodo: 1 h" |
| Tooltip of a chart, a number that is not a choice | "Time span: 90 min" | "Periodo: 90 min" |
| Accessible text | "Water temperature 36.2 °C. Warning limit: above 35.0 °C." | "Temperatura acqua 36,2 °C. Limite di avviso: sopra 35,0 °C." |
| Missing sensor | "Sensor not found" | "Sensore assente" |
| Offline line | "Last values 21:40:12" | "Ultimi valori 21:40:12" |
| Chart | "No data in this time span." | "Nessun dato in questo periodo." |
| Chart | "The history cannot be read." | "La cronologia non può essere letta." |
| Count limit | "A user can have 16 Dashboards." | "Un utente può avere 16 Dashboard." |
| Count limit | "A Dashboard can have 48 Tiles." | "Una Dashboard può avere 48 riquadri." |
| Count limit | "A Dashboard can have 12 chart Tiles." | "Una Dashboard può avere 12 riquadri grafico." |
| No Dashboard | "No Dashboard yet" | "Ancora nessuna Dashboard" |
| No Dashboard | "A Dashboard is a page that you build from Tiles: values, gauges, bars, charts and texts." | "Una Dashboard è una pagina che costruisci con i riquadri: valori, indicatori, barre, grafici e testi." |
| No Tile | "No Tile yet" | "Ancora nessun riquadro" |
| File not valid | "The Dashboards file cannot be read." | "Il file delle Dashboard non può essere letto." |
| File not valid | "Try again" | "Riprova" |
| File not valid | "Start with no Dashboard" | "Inizia senza Dashboard" |
| Newer version | "The Dashboards file comes from a newer nicecooling. This version does not change it." | "Il file delle Dashboard viene da un nicecooling più recente. Questa versione non lo modifica." |
| Failed write | "The Dashboards cannot be stored:" | "Le Dashboard non possono essere salvate:" |
| Loops | "Create a Dashboard from this Loop" | "Crea una Dashboard da questo Loop" |

Faults of a file. The first one has no prefix. The others come after "Dashboard 1:" or "Dashboard 1, Tile 2:", with the numbers of the Dashboard and the Tile.

| Prefix | English | Italian (length check) |
|---|---|---|
| None | "The file has more than 16 Dashboards." | "Il file ha più di 16 Dashboard." |
| Dashboard | "it has more than 48 Tiles" | "ha più di 48 riquadri" |
| Dashboard | "it has more than 12 chart Tiles" | "ha più di 12 riquadri grafico" |
| Dashboard or Tile | "the field `<name>` is not valid" | "il campo `<name>` non è valido" |
| Tile | "it is outside the grid" | "è fuori dalla griglia" |
| Tile | "it is under the minimum size of its kind" | "è sotto la dimensione minima del suo tipo" |
| Tile | "it has no sensor" | "non ha un sensore" |
| Tile | "it covers a cell of Tile <k>" | "copre una cella del riquadro <k>" |
