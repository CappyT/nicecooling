# History export, delete and period check

This procedure checks the export, the deletes and the periods of the history on the reference desktop. Each step has a pass line.

## Safety

- Steps 6 and 7 delete recorded rows. The preparation makes a copy of the database.
- No step writes to a Channel or to the Leakshield. Step 8 stops the daemon. The stop restores the BIOS snapshot, so the BIOS drives the fans and the pump until the daemon starts again.

## Preconditions

- Fedora 45 with GNOME on the reference desktop. The package files are installed (`docs/app.md`, Install). The unit `nicecoolingd` runs.
- The app ran for the last 24 hours or more, with 4 sensors that have values.
- `sqlite3`, `python3` and a spreadsheet program are installed.
- A second user outside the group `wheel` with a session, and with an app that ran for 20 minutes or more.

## Preparation

Quit the app. Make a copy of the database, then start the app again:

```bash
mkdir -p ~/history-check
cp ~/.local/share/nicecooling/history.db* ~/history-check/
```

## Helper

Run this block once in the terminal. Every command opens the database read-only.

```bash
DB="file:$HOME/.local/share/nicecooling/history.db?mode=ro"

# rows <start> <end> [<sensor id>...]: the Samples and the Minute rows of a range.
# The times are local, for example "2026-11-25 14:00:00". With no sensor id it counts all.
rows() {
  local from to where="1"
  from=$(date -d "$1" +%s); to=$(date -d "$2" +%s); shift 2
  if [ $# -gt 0 ]; then
    where="series IN (SELECT id FROM series WHERE sensor IN ($(printf "'%s'," "$@" | sed 's/,$//')))"
  fi
  sqlite3 "$DB" \
    "SELECT 'samples', count(*) FROM samples WHERE $where AND t BETWEEN $from AND $to;
     SELECT 'minute rows', count(*) FROM minutes WHERE $where AND t BETWEEN $from - 59 AND $to;"
}

# pages <file>: the pages of the file, its free pages and the bytes of a page.
pages() {
  sqlite3 "$1" "PRAGMA page_count; PRAGMA freelist_count; PRAGMA page_size;"
}

# csv <file>: the number of columns and of rows, the header, and the first and the last row.
csv() {
  python3 -I -c '
import csv, sys
rows = list(csv.reader(open(sys.argv[1], encoding="utf-8", newline="")))
print("columns", {len(row) for row in rows}, "rows", len(rows) - 1)
print(rows[0]); print(rows[1]); print(rows[-1])' "$1"
}
```

`rows` counts a minute row that is partly in the range, as the delete does. The command `sqlite3 "$DB" "SELECT sensor FROM series"` lists the sensor ids.

## Steps

1. Export 24 hours. On the History screen select 4 sensors and the range "24 h". Open the menu "Chart" and press "Export to CSV". Expected: the dialog shows the range, "Series" 4, "1 s samples" as the selected data, and "Up to 86 401 rows, about 5.4 MB". Press "Export" and pick a file in `~/history-check`. Expected: a row under the toolbar shows the progress. At the end the message "Exported <n> rows" shows the path, with n of 86 401 or less.
2. Read the file. Open it in the spreadsheet program with the comma as the separator. Run `csv <file>`. Expected: both show 5 columns: the time and one column per sensor. The number of rows is the number of the message. Each time ends with `+01:00` or `+02:00`.
3. Export with the system language German. Quit the app. Start it with `LC_ALL=de_DE.UTF-8 nicecooling`, with the setting "Language" on "System". Repeat step 1. Expected: the app is in German. `csv <file>` shows 5 columns, and the numbers have a point. Quit the app and start it in the usual way.
4. Export 7 days. Select the range "7 d" and open "Export to CSV". Expected: with the Sample period of 48 hours, "Data" shows "1 minute rows" with no other choice. Turn "Minimum and maximum" on and export. Expected: `csv <file>` shows 13 columns, three per sensor, with ` min` and ` max` in the header.
5. Compare the numbers of a delete. Zoom the chart to about 10 minutes of the last hours. Open "Delete data". Expected: "Shown series" is selected, and the text names the samples, the minute rows, 4 series and the two times. Run `rows` with the two times and the 4 sensor ids. Expected: the two counts are the numbers of the dialog, with 40 samples of difference at most when the range ends at the present time.
6. Delete the range. Press "Delete". Expected: the chart shows a gap in the range within 2 s. Run `rows` again with the same arguments: both counts are 0. Run `rows` with the two times and no sensor id: the counts are above 0.
7. Change the Sample period. Write down "Size on disk" of the Settings screen. Set "Sample period" from "48 hours" to "24 hours". Expected: a dialog names the number of samples that are older than 24 hours. Press "Delete samples". Wait until the two period rows are on again. Copy the three database files to a new directory and run `pages` on the copy. Expected: when the free pages before the compaction were 25% of the file or more and 64 MB or more, "Size on disk" is smaller and the second number of `pages` is near 0. Otherwise the size stays, and the app shows no message.
8. Work with the daemon stopped. Run `sudo systemctl stop nicecoolingd` in a terminal. Expected: the offline banner shows. Export the last hour, then delete a range of one minute. Expected: both work and no password dialog shows. Run `sudo systemctl start nicecoolingd`.
9. Delete as a user outside the group `wheel`. In the session of the second user, open the History screen, zoom to one minute and press "Delete data", then "Delete". Expected: the delete runs with no password dialog.

## End

Set the Sample period to its old value. To get the old rows back, quit the app and copy the three files of `~/history-check` to `~/.local/share/nicecooling/`. This also removes the rows of the time after the copy.

## Record

| Step | Pass | Date and notes |
|---|---|---|
| 1. Export 24 hours | | |
| 2. Read the file | | |
| 3. System language German | | |
| 4. Export 7 days with minimum and maximum | | |
| 5. The dialog equals the count | | |
| 6. Delete the range | | |
| 7. Sample period 24 hours | | |
| 8. Daemon stopped | | |
| 9. User outside `wheel` | | |
