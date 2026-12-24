//! The menu "Chart" of the History screen and its dialogs (`docs/ui/screens/history.md`).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;

use crate::history::csv::Column;
use crate::history::delete::{HistoryRange, RangeCount};
use crate::history::export::{ExportError, Outcome, Plan, Request, plan_with};
use crate::history::notes::{MAX_NOTES, Note, note_text};
use crate::history::query::Resolution;
use crate::history::request::{HistoryHandle, HistoryReply, HistoryRequest};
use crate::history::views::{
    MAX_LIMIT, MAX_SERIES, MAX_WIDTH, NameError, Problem, SaveError, SeriesColor, ViewStore,
};
use crate::i18n::Locale;
use crate::model::AppState;
use crate::screens::Notice;
use crate::screens::format::{
    clock, date_time, date_time_seconds, rows_text, size_text, unit_text,
};
use crate::screens::history::{ChartModel, HistoryUi, SeriesModel, unit_of};
use crate::screens::settings::{DeleteDialog, RowCount, send};

/// The View button, the menu "Chart" and their open dialog.
#[derive(Default)]
pub struct ToolsUi {
    pub view_menu_open: bool,
    pub view_dialog: Option<ViewDialog>,
    /// The style popover of a legend row.
    pub style: Option<StyleUi>,
    pub axes: Option<AxesUi>,
    /// Every Note, the newest first, from the last read of the database.
    pub notes: Vec<Note>,
    /// The list of the Notes follows a change of the user later.
    pub notes_wait: NotesWait,
    /// The dialog "Notes" is open.
    pub notes_open: bool,
    pub note: Option<NoteUi>,
    /// The menu of a secondary click in the chart.
    pub note_menu: Option<NoteMenu>,
    pub menu_open: bool,
    pub export: Option<ExportUi>,
    pub delete: Option<DeleteUi>,
    /// The number of the last count for the dialog "Delete data".
    pub delete_counts: u64,
}

/// The open dialog of the View menu. The name is the text of its input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewDialog {
    SaveAs(String),
    Rename(String),
    Delete,
}

/// A command of the View menu. The last two act on the loaded View.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewCommand {
    Save,
    SaveAs,
    Rename,
    Delete,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewMenu {
    /// The text of the button: the name of the loaded View, or "View".
    pub button: String,
    /// "(changed)".
    pub changed: Option<String>,
    /// The name of each View, and whether it is the loaded one.
    pub views: Vec<(String, bool)>,
    /// Each command with its name, and the reason why it is off.
    pub commands: Vec<(ViewCommand, String, Option<String>)>,
    /// The row under the toolbar for a file that cannot be read: the text and the path.
    pub error: Option<(String, String)>,
}

pub fn view_menu(locale: Locale, ui: &HistoryUi, state: &AppState, store: &ViewStore) -> ViewMenu {
    let loaded = ui.view.as_ref().map(|view| view.name.as_str());
    let changed = ui.changed(state);
    let no_view = loaded.is_none().then_some("history.view.none_loaded");
    let limit = |error: Result<(), SaveError>| match error {
        Err(SaveError::Newer) => Some("history.view.newer"),
        Err(SaveError::TooManyViews) => Some("history.view.too_many"),
        Err(SaveError::TooManySeries) => Some("history.view.too_many_series"),
        _ => None,
    };
    let newer = store.problem() == Some(&Problem::Newer);
    let save = if newer {
        Some("history.view.newer")
    } else if ui.selected.len() > MAX_SERIES {
        Some("history.view.too_many_series")
    } else {
        no_view.or((!changed).then_some("history.view.no_change"))
    };
    let commands = [
        (ViewCommand::Save, "history.view.save", save),
        (
            ViewCommand::SaveAs,
            "history.view.save_as",
            limit(store.check_new(ui.selected.len())),
        ),
        (ViewCommand::Rename, "history.view.rename", no_view),
        (ViewCommand::Delete, "history.view.delete", no_view),
    ];
    ViewMenu {
        button: loaded.map_or_else(|| locale.tr("history.view.view"), str::to_owned),
        changed: changed.then(|| locale.tr("history.view.changed")),
        views: store
            .views()
            .iter()
            .map(|view| (view.name.clone(), Some(view.name.as_str()) == loaded))
            .collect(),
        commands: commands
            .into_iter()
            .map(|(command, key, reason)| {
                let reason = reason.map(|key| locale.tr(key));
                (command, locale.tr(key), reason)
            })
            .collect(),
        error: match store.problem() {
            Some(Problem::Damaged(_)) => Some((
                locale.tr("history.view.damaged"),
                store
                    .path()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default(),
            )),
            _ => None,
        },
    }
}

/// The dialog of a name, or the question of "Delete view".
#[derive(Clone, Debug, PartialEq)]
pub struct ViewDialogModel {
    pub title: String,
    /// The label and the text of the input. `None` for "Delete view".
    pub name: Option<(String, String)>,
    /// Why the name is refused.
    pub reason: Option<String>,
    /// "The chart and the history do not change."
    pub note: Option<String>,
    pub cancel: String,
    pub confirm: String,
    pub enabled: bool,
}

pub fn view_dialog(
    locale: Locale,
    dialog: &ViewDialog,
    ui: &HistoryUi,
    store: &ViewStore,
) -> ViewDialogModel {
    let loaded = ui.view.as_ref().map(|view| view.name.as_str());
    let (title, name, own) = match dialog {
        ViewDialog::SaveAs(name) => ("history.view.save_as", name, None),
        ViewDialog::Rename(name) => ("history.view.rename", name, loaded),
        ViewDialog::Delete => {
            let name = loaded.unwrap_or_default();
            return ViewDialogModel {
                title: locale.fmt("history.view.delete_question", &[("name", name)]),
                name: None,
                reason: None,
                note: Some(locale.tr("history.view.delete_note")),
                cancel: locale.tr("history.cancel"),
                confirm: locale.tr("history.view.delete"),
                enabled: loaded.is_some(),
            };
        }
    };
    let checked = store.check_name(name, own);
    ViewDialogModel {
        title: locale.tr(title),
        name: Some((locale.tr("history.view.name"), name.clone())),
        reason: (checked == Err(NameError::InUse)).then(|| locale.tr("history.view.in_use")),
        note: None,
        cancel: locale.tr("history.cancel"),
        confirm: locale.tr("history.save"),
        enabled: checked.is_ok(),
    }
}

/// "Save view": store the setup of the chart in the loaded View.
pub fn save_view(
    ui: &mut HistoryUi,
    store: &mut ViewStore,
    state: &AppState,
) -> Result<(), SaveError> {
    if let Some(name) = ui.view.as_ref().map(|view| view.name.clone()) {
        let view = ui.as_view(&name, state);
        store.replace(view.clone())?;
        ui.view = Some(view);
    }
    Ok(())
}

/// The button "Save" or "Delete view" of the open dialog. The dialog stays open when the store
/// refuses the change.
pub fn confirm_view_dialog(
    tools: &mut ToolsUi,
    ui: &mut HistoryUi,
    store: &mut ViewStore,
    state: &AppState,
) -> Result<(), SaveError> {
    let loaded = ui.view.as_ref().map(|view| view.name.clone());
    match (&tools.view_dialog, loaded) {
        (Some(ViewDialog::SaveAs(name)), _) => {
            store.add(ui.as_view(name, state))?;
            ui.view = store.last().cloned();
        }
        (Some(ViewDialog::Rename(new)), Some(name)) => {
            store.rename(&name, new)?;
            if let Some(view) = &mut ui.view {
                new.trim().clone_into(&mut view.name);
            }
        }
        (Some(ViewDialog::Delete), Some(name)) => {
            store.delete(&name)?;
            // The chart stays as it is.
            ui.view = None;
        }
        _ => {}
    }
    tools.view_dialog = None;
    Ok(())
}

/// What the list of the Notes waits for after a change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NotesWait {
    #[default]
    Nothing,
    /// The reply of the service thread.
    Reply,
    /// The read of the database after the reply.
    Read,
}

/// The menu of a secondary click in a chart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoteMenu {
    /// The time under the pointer, in Unix seconds.
    pub t: i64,
    /// The place of the pointer: the number of the chart, the fraction of the width of its plot
    /// and the px from its upper edge.
    pub chart: usize,
    pub x: f32,
    pub y: f32,
}

/// The time at a fraction of the width of a plot.
pub fn time_at(window: (i64, i64), fraction: f32) -> i64 {
    let span = (window.1 - window.0) as f64;
    window.0 + (span * f64::from(fraction)).round() as i64
}

impl NoteMenu {
    pub fn new(window: (i64, i64), chart: usize, x: f32, y: f32) -> Self {
        Self {
            t: time_at(window, x),
            chart,
            x,
            y,
        }
    }
}

/// Why no Note can be added, changed or deleted now.
fn notes_blocked(open: bool, busy: bool) -> Option<&'static str> {
    if !open {
        Some("history.not_open")
    } else {
        busy.then_some("history.busy")
    }
}

/// "Add note here", with the reason why it is off. `count` is the number of all Notes.
pub fn add_note_entry(
    locale: Locale,
    count: usize,
    open: bool,
    busy: bool,
) -> (String, Option<String>) {
    let full = (count >= MAX_NOTES).then_some("history.notes.too_many");
    let reason = notes_blocked(open, busy).or(full);
    (
        locale.tr("history.notes.add_here"),
        reason.map(|key| locale.tr(key)),
    )
}

/// The open dialog "Add note" or "Edit note".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteUi {
    /// `None` for a new Note.
    pub id: Option<i64>,
    pub t: i64,
    pub text: String,
}

impl NoteUi {
    pub fn new(t: i64) -> Self {
        Self {
            id: None,
            t,
            text: String::new(),
        }
    }

    pub fn edit(note: &Note) -> Self {
        Self {
            id: Some(note.id),
            t: note.t,
            text: note.text.clone(),
        }
    }

    /// The button "Save". `None` for an empty text.
    pub fn save(&self) -> Option<HistoryRequest> {
        let text = note_text(&self.text)?;
        Some(match self.id {
            Some(id) => HistoryRequest::EditNote { id, text },
            None => HistoryRequest::AddNote { t: self.t, text },
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NoteDialog {
    pub title: String,
    pub time: String,
    pub label: String,
    pub text: String,
    /// "A history operation is running."
    pub reason: Option<String>,
    /// "Delete note", for a Note that exists.
    pub delete: Option<String>,
    pub delete_enabled: bool,
    pub cancel: String,
    pub save: String,
    pub save_enabled: bool,
}

fn note_time(t: i64) -> String {
    date_time_seconds(t.max(0) as u64 * 1_000_000)
}

pub fn note_dialog(locale: Locale, note: &NoteUi, busy: bool) -> NoteDialog {
    NoteDialog {
        title: locale.tr(if note.id.is_some() {
            "history.notes.edit"
        } else {
            "history.notes.add"
        }),
        time: note_time(note.t),
        label: locale.tr("history.notes.text"),
        text: note.text.clone(),
        reason: busy.then(|| locale.tr("history.busy")),
        delete: note.id.map(|_| locale.tr("history.notes.delete_note")),
        delete_enabled: !busy,
        cancel: locale.tr("history.cancel"),
        save: locale.tr("history.save"),
        save_enabled: !busy && note.save().is_some(),
    }
}

/// The tooltip of the icon of a Note.
pub fn note_tooltip(note: &Note) -> String {
    format!("{}\n{}", note.text, note_time(note.t))
}

#[derive(Clone, Debug, PartialEq)]
pub struct NotesDialog {
    pub title: String,
    /// The Note and its time, the newest first.
    pub rows: Vec<(Note, String)>,
    pub empty: Option<String>,
    /// "A history operation is running."
    pub reason: Option<String>,
    pub show: String,
    pub delete: String,
    pub delete_enabled: bool,
    pub close: String,
}

/// `wait` is not `Nothing` after a change, until the list shows it: a second "Delete" would hit the
/// Note that moves to this place.
pub fn notes_dialog(locale: Locale, notes: &[Note], busy: bool, wait: NotesWait) -> NotesDialog {
    NotesDialog {
        title: locale.tr("history.notes.title"),
        rows: notes
            .iter()
            .map(|note| (note.clone(), note_time(note.t)))
            .collect(),
        empty: notes.is_empty().then(|| locale.tr("history.notes.empty")),
        reason: busy.then(|| locale.tr("history.busy")),
        show: locale.tr("history.notes.show"),
        delete: locale.tr("history.delete.delete"),
        delete_enabled: !busy && wait == NotesWait::Nothing,
        close: locale.tr("history.close"),
    }
}

/// The open style popover: its Series and the text of the custom color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleUi {
    pub sensor: String,
    pub text: String,
    /// The text is no color.
    pub refused: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StylePopover {
    pub color_label: String,
    /// The six series colors, and whether the Series has it.
    pub swatches: Vec<(SeriesColor, bool)>,
    pub custom_label: String,
    pub custom: String,
    /// "Enter a color as #RRGGBB."
    pub reason: Option<String>,
    /// "Red and amber mark Alarms and Warnings."
    pub caption: Option<String>,
    pub width_label: String,
    /// 1 to 4 px, and whether the Series has it.
    pub widths: Vec<(u8, bool)>,
    pub fill_label: String,
    pub fill: bool,
}

impl StyleUi {
    pub fn new(ui: &HistoryUi, sensor: &str) -> Self {
        let text = match ui.color_of(sensor) {
            color @ SeriesColor::Custom(_) => color.into(),
            SeriesColor::Series(_) => String::new(),
        };
        Self {
            sensor: sensor.to_owned(),
            text,
            refused: false,
        }
    }

    pub fn set_series_color(&mut self, ui: &mut HistoryUi, color: SeriesColor) {
        ui.setup_mut(&self.sensor).color = Some(color);
        self.text.clear();
        self.refused = false;
    }

    /// The input of the custom color: a text that is no color changes nothing.
    pub fn set_custom_color(&mut self, ui: &mut HistoryUi, text: &str) {
        text.trim().clone_into(&mut self.text);
        let color = SeriesColor::parse_custom(&self.text);
        self.refused = color.is_none() && !self.text.is_empty();
        if color.is_some() {
            ui.setup_mut(&self.sensor).color = color;
        }
    }
}

pub fn style_popover(locale: Locale, style: &StyleUi, ui: &HistoryUi) -> StylePopover {
    let color = ui.color_of(&style.sensor);
    let setup = ui.setup(&style.sensor);
    StylePopover {
        color_label: locale.tr("history.style.color"),
        swatches: (0..6)
            .map(|index| {
                let swatch = SeriesColor::Series(index);
                (swatch, swatch == color)
            })
            .collect(),
        custom_label: locale.tr("history.style.custom"),
        custom: style.text.clone(),
        reason: style
            .refused
            .then(|| locale.tr("history.style.not_a_color")),
        caption: (!style.refused && color.is_red_or_amber())
            .then(|| locale.tr("history.style.red_or_amber")),
        width_label: locale.tr("history.style.width"),
        widths: (1..=MAX_WIDTH)
            .map(|width| (width, width == setup.width))
            .collect(),
        fill_label: locale.tr("history.style.fill"),
        fill: setup.fill,
    }
}

/// One of the two limits of an axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Limit {
    Minimum,
    Maximum,
}

/// Why the dialog refuses a limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitError {
    NotBelow,
    NotANumber,
}

/// The open dialog "Axis limits".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AxesUi {
    /// Each unit of the charts, with the limits that its axis showed when the dialog opened.
    pub units: Vec<(String, (f64, f64))>,
    /// The unit, the limit and the text that the dialog refused.
    pub refused: Option<(String, Limit, String, LimitError)>,
}

impl AxesUi {
    pub fn new(charts: &[ChartModel]) -> Self {
        let axes = charts.iter().flat_map(|chart| &chart.axes);
        Self {
            units: axes
                .map(|axis| (axis.unit.clone(), (axis.min, axis.max)))
                .collect(),
            refused: None,
        }
    }

    /// The switch "Automatic". When it goes off, the axis keeps the limits that it shows.
    pub fn set_automatic(&mut self, ui: &mut HistoryUi, unit: &str, on: bool) {
        self.refused = None;
        if on {
            ui.limits.remove(unit);
        } else if let Some((_, shown)) = self.units.iter().find(|(other, _)| other == unit) {
            ui.limits.insert(unit.to_owned(), *shown);
        }
    }

    /// The input of a limit. A refused text changes nothing.
    pub fn set_limit(&mut self, ui: &mut HistoryUi, unit: &str, limit: Limit, text: &str) {
        self.refused = None;
        let Some((min, max)) = ui.limits.get(unit).copied() else {
            return;
        };
        let value = text.trim().replace(',', ".").parse::<f64>().ok();
        let checked = match value.filter(|v| (-MAX_LIMIT..=MAX_LIMIT).contains(v)) {
            None => Err(LimitError::NotANumber),
            Some(value) => {
                let (min, max) = match limit {
                    Limit::Minimum => (value, max),
                    Limit::Maximum => (min, value),
                };
                if min < max {
                    Ok((min, max))
                } else {
                    Err(LimitError::NotBelow)
                }
            }
        };
        match checked {
            Ok(limits) => {
                ui.limits.insert(unit.to_owned(), limits);
            }
            Err(error) => {
                self.refused = Some((unit.to_owned(), limit, text.to_owned(), error));
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AxisRow {
    pub unit: String,
    pub unit_text: String,
    pub automatic: bool,
    /// The texts of the two inputs.
    pub min: String,
    pub max: String,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AxesDialog {
    pub title: String,
    pub automatic: String,
    pub minimum: String,
    pub maximum: String,
    pub rows: Vec<AxisRow>,
    pub close: String,
}

pub fn axes_dialog(locale: Locale, axes: &AxesUi, ui: &HistoryUi) -> AxesDialog {
    // Every decimal shows: a confirm of the same text then keeps the limit.
    let comma = locale.decimal(0.5, 1).contains(',');
    let number = |value: f64| {
        let text = value.to_string();
        if comma { text.replace('.', ",") } else { text }
    };
    let rows = axes.units.iter().map(|(unit, shown)| {
        let limits = ui.limits.get(unit);
        let (min, max) = limits.unwrap_or(shown);
        let mut row = AxisRow {
            unit: unit.clone(),
            unit_text: unit_text(unit).to_owned(),
            automatic: limits.is_none(),
            min: number(*min),
            max: number(*max),
            reason: None,
        };
        if let Some((refused, limit, text, error)) = &axes.refused
            && refused == unit
        {
            match limit {
                Limit::Minimum => row.min.clone_from(text),
                Limit::Maximum => row.max.clone_from(text),
            }
            row.reason = Some(locale.tr(match error {
                LimitError::NotBelow => "history.axes.not_below",
                LimitError::NotANumber => "history.axes.not_a_number",
            }));
        }
        row
    });
    AxesDialog {
        title: locale.tr("history.axes.title"),
        automatic: locale.tr("history.axes.automatic"),
        minimum: locale.tr("history.axes.minimum"),
        maximum: locale.tr("history.axes.maximum"),
        rows: rows.collect(),
        close: locale.tr("history.close"),
    }
}

/// A command of the menu "Chart".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartCommand {
    Notes,
    AxisLimits,
    Export,
    SaveImage,
    Delete,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuEntry {
    pub command: ChartCommand,
    pub label: String,
    /// Why the command is off.
    pub reason: Option<String>,
}

/// The shown Series: the selected ones that the legend does not hide, in its order. `series` is
/// the loaded chart, which knows the names and the units while the daemon is offline.
pub fn shown_columns(state: &AppState, ui: &HistoryUi, series: &[SeriesModel]) -> Vec<Column> {
    ui.selected
        .iter()
        .filter(|id| !ui.hidden.contains(*id))
        .map(|id| {
            let loaded = series.iter().find(|series| series.sensor == *id);
            let (name, unit) = loaded.map_or_else(
                || {
                    (
                        ui.series_name(state, id),
                        unit_of(state, id).unwrap_or_default(),
                    )
                },
                |series| (series.name.clone(), series.unit.clone()),
            );
            Column {
                sensor: id.clone(),
                name,
                unit: unit_text(&unit).to_owned(),
            }
        })
        .collect()
}

/// The entries of the menu "Chart". `open` is false when the app cannot read the database, `busy`
/// is true while a history operation runs, and `chart` is true when the screen shows a chart.
pub fn chart_menu(
    locale: Locale,
    ui: &HistoryUi,
    open: bool,
    busy: bool,
    chart: bool,
) -> Vec<MenuEntry> {
    let shown = ui.selected.iter().any(|id| !ui.hidden.contains(id));
    let blocked = if !open {
        Some("history.not_open")
    } else if busy {
        Some("history.busy")
    } else {
        None
    };
    let export = blocked.or((!shown).then_some("history.select_to_export"));
    [
        (
            ChartCommand::Notes,
            "history.notes.title",
            (!open).then_some("history.not_open"),
        ),
        (ChartCommand::AxisLimits, "history.axes.title", None),
        (ChartCommand::Export, "history.export.title", export),
        (
            ChartCommand::SaveImage,
            "history.image.title",
            (!chart).then_some("history.image.no_chart"),
        ),
        (ChartCommand::Delete, "history.delete.title", blocked),
    ]
    .into_iter()
    .map(|(command, label, reason)| MenuEntry {
        command,
        label: locale.tr(label),
        reason: reason.map(|key| locale.tr(key)),
    })
    .collect()
}

/// The open dialog "Export to CSV". Its range does not move with the time.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportUi {
    pub columns: Vec<Column>,
    pub range: (i64, i64),
    pub now: i64,
    /// The store holds the Samples of the range. `None` until the check ends.
    pub holds_samples: Option<Result<bool, String>>,
    /// The kind that the user picked.
    pub kind: Option<Resolution>,
    pub min_max: bool,
}

impl ExportUi {
    pub fn new(columns: Vec<Column>, range: (i64, i64), now: i64) -> Self {
        Self {
            columns,
            range,
            now,
            holds_samples: None,
            kind: None,
            min_max: false,
        }
    }

    pub fn request(&self) -> Request<'_> {
        Request {
            columns: &self.columns,
            range: self.range,
            now: self.now,
            kind: self.kind,
            min_max: self.min_max,
        }
    }

    /// What the export writes. `None` until the check of the store ends.
    pub fn plan(&self) -> Option<Plan> {
        match self.holds_samples {
            Some(Ok(holds)) => Some(plan_with(holds, &self.request())),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportDialog {
    pub title: String,
    pub range_label: String,
    pub range: String,
    pub series_label: String,
    pub series: String,
    pub data_label: String,
    /// The kinds that the user can pick, with the selected one. One entry is no choice.
    pub kinds: Vec<(Resolution, String, bool)>,
    /// The switch "Minimum and maximum". Only Minute rows have it.
    pub min_max: Option<(String, bool)>,
    /// "Up to 86 401 rows, about 5.4 MB", or the error of the check.
    pub estimate: String,
    pub large: bool,
    pub enabled: bool,
    pub cancel: String,
    pub export: String,
}

/// "2026-11-24 17:13:05 to 2026-11-25 17:13:05".
pub fn range_text(locale: Locale, range: (i64, i64)) -> String {
    let text = |t: i64| date_time_seconds(t.max(0) as u64 * 1_000_000);
    locale.fmt(
        "history.from_to",
        &[("from", &text(range.0)), ("to", &text(range.1))],
    )
}

pub fn export_dialog(locale: Locale, ui: &ExportUi) -> ExportDialog {
    let plan = ui.plan();
    let kinds = plan.as_ref().map_or_else(Vec::new, |plan| {
        [
            (Resolution::Samples, "history.export.samples"),
            (Resolution::Minutes, "history.export.minutes"),
        ]
        .into_iter()
        .filter(|(kind, _)| plan.can_choose || *kind == plan.kind)
        .map(|(kind, key)| (kind, locale.tr(key), kind == plan.kind))
        .collect()
    });
    let estimate = match (&plan, &ui.holds_samples) {
        (Some(plan), _) => rows_text(
            locale,
            "history.export.estimate",
            plan.rows,
            &[("size", &size_text(locale, plan.bytes))],
        ),
        (None, Some(Err(error))) => error.clone(),
        (None, _) => String::new(),
    };
    ExportDialog {
        title: locale.tr("history.export.title"),
        range_label: locale.tr("history.export.range"),
        range: range_text(locale, plan.as_ref().map_or(ui.range, |plan| plan.range)),
        series_label: locale.tr("history.export.series"),
        series: ui.columns.len().to_string(),
        data_label: locale.tr("history.export.data"),
        kinds,
        min_max: plan
            .as_ref()
            .filter(|plan| plan.kind == Resolution::Minutes)
            .map(|_| (locale.tr("history.export.min_max"), ui.min_max)),
        estimate,
        large: plan.as_ref().is_some_and(|plan| plan.large),
        enabled: plan.is_some(),
        cancel: locale.tr("history.cancel"),
        export: locale.tr("history.export.export"),
    }
}

/// The open dialog "Delete data". Its range does not move with the time: the delete removes the
/// rows that the dialog names, and no newer ones.
#[derive(Clone, Debug, PartialEq)]
pub struct DeleteUi {
    pub range: HistoryRange,
    /// The sensors of the shown Series.
    pub shown: Vec<String>,
    /// The scope "All series".
    pub all: bool,
    /// The number of the count that `rows` waits for. An older count can end later.
    pub count: u64,
    pub rows: RowCount<RangeCount>,
}

impl DeleteUi {
    pub fn new(shown: Vec<String>, range: (i64, i64), now: i64) -> Self {
        Self {
            range: HistoryRange {
                from: range.0,
                to: range.1.min(now),
            },
            all: shown.is_empty(),
            shown,
            count: 0,
            rows: RowCount::Counting,
        }
    }

    /// The user picks a scope. The caller then counts again.
    pub fn set_scope(&mut self, all: bool) {
        self.all = all;
        self.rows = RowCount::Counting;
    }

    /// The sensors of the scope, or `None` for all.
    pub fn scope(&self) -> Option<Vec<String>> {
        (!self.all).then(|| self.shown.clone())
    }

    /// The count with this number is there. An older count changes nothing: it can be the one of
    /// other Series.
    pub fn counted(&mut self, count: u64, rows: Result<RangeCount, String>) {
        if self.count == count {
            self.rows = match rows {
                Ok(rows) => RowCount::Rows(rows),
                Err(error) => RowCount::Failed(error),
            };
        }
    }

    /// The scope holds a row to delete.
    fn has_rows(&self) -> bool {
        matches!(&self.rows, RowCount::Rows(rows) if rows.samples + rows.minutes > 0)
    }
}

impl ToolsUi {
    /// The button "Delete" of the dialog "Delete data".
    pub fn confirm_delete(&mut self, history: &HistoryHandle) -> Option<Receiver<HistoryReply>> {
        let delete = self
            .delete
            .take_if(|delete| delete.has_rows() && !history.busy())?;
        let request = HistoryRequest::DeleteRange {
            range: delete.range,
            scope: delete.scope(),
        };
        send(request, history)
    }
}

/// One scope of the dialog "Delete data".
#[derive(Clone, Debug, PartialEq)]
pub struct ScopeOption {
    pub all: bool,
    pub text: String,
    pub selected: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeleteDataDialog {
    pub dialog: DeleteDialog,
    pub scope_label: String,
    pub scopes: Vec<ScopeOption>,
    /// "No series is shown."
    pub scope_reason: Option<String>,
    pub note: String,
}

/// `now` gives the present day: a range of today has no date in its text.
pub fn delete_data_dialog(locale: Locale, ui: &DeleteUi, now: i64) -> DeleteDataDialog {
    let us = |t: i64| t.max(0) as u64 * 1_000_000;
    let day = |t: i64| date_time(us(t))[..10].to_owned();
    let today = day(ui.range.from) == day(now) && day(ui.range.to) == day(now);
    let time = |t: i64| {
        if today {
            clock(us(t))
        } else {
            date_time_seconds(us(t))
        }
    };
    let text = match &ui.rows {
        RowCount::Counting => locale.tr("settings.history.counting"),
        RowCount::Failed(error) => error.clone(),
        RowCount::Rows(_) if !ui.has_rows() => locale.tr("history.delete.none"),
        RowCount::Rows(rows) => locale.fmt(
            "history.delete.question",
            &[
                (
                    "samples",
                    &rows_text(locale, "history.rows.samples", rows.samples, &[]),
                ),
                (
                    "minutes",
                    &rows_text(locale, "history.rows.minutes", rows.minutes, &[]),
                ),
                (
                    "series",
                    &rows_text(locale, "history.rows.series", rows.series as u64, &[]),
                ),
                ("from", &time(ui.range.from)),
                ("to", &time(ui.range.to)),
            ],
        ),
    };
    let scope = |all: bool, key: &str| ScopeOption {
        all,
        text: locale.tr(key),
        selected: ui.all == all,
        enabled: all || !ui.shown.is_empty(),
    };
    DeleteDataDialog {
        dialog: DeleteDialog {
            title: locale.tr("history.delete.title"),
            text,
            counting: ui.rows == RowCount::Counting,
            confirm: locale.tr("history.delete.delete"),
            enabled: ui.has_rows(),
            cancel: locale.tr("history.cancel"),
        },
        scope_label: locale.tr("history.delete.scope"),
        scopes: vec![
            scope(false, "history.delete.shown"),
            scope(true, "history.delete.all"),
        ],
        scope_reason: ui
            .shown
            .is_empty()
            .then(|| locale.tr("history.delete.no_series")),
        note: locale.tr("history.delete.note"),
    }
}

/// An export that runs.
#[derive(Clone, Debug, Default)]
pub struct ExportRunning {
    pub percent: u8,
    /// The button "Cancel" sets it.
    pub cancel: Arc<AtomicBool>,
}

/// The row under the toolbar while an export runs.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportRow {
    pub text: String,
    pub percent: u8,
    pub percent_text: String,
    pub cancel: String,
}

pub fn export_row(locale: Locale, running: &ExportRunning) -> ExportRow {
    ExportRow {
        text: locale.tr("history.export.running"),
        percent: running.percent,
        percent_text: format!("{} %", running.percent),
        cancel: locale.tr("history.cancel"),
    }
}

/// The message at the end of "Save as image".
pub fn image_notice(locale: Locale, path: &Path, result: &std::io::Result<()>) -> Notice {
    let path = path.display();
    match result {
        Ok(()) => Notice {
            title: locale.tr("history.image.saved"),
            text: path.to_string(),
            failure: false,
        },
        Err(error) => Notice {
            title: locale.tr("history.file_error"),
            text: format!("{path}: {error}"),
            failure: true,
        },
    }
}

/// The message after a reply: a request that failed, or a file that kept its size.
pub fn reply_notice(locale: Locale, reply: &HistoryReply) -> Option<Notice> {
    let (title, text) = match reply {
        Ok(done) => (
            locale.tr("history.not_compacted"),
            done.not_compacted.clone()?,
        ),
        Err(error) => (locale.tr("settings.history.title"), error.clone()),
    };
    Some(Notice {
        title,
        text,
        failure: true,
    })
}

/// The message at the end of an export. A cancel shows none.
pub fn export_notice(
    locale: Locale,
    path: &Path,
    result: &Result<Outcome, ExportError>,
) -> Option<Notice> {
    let (title, text) = match result {
        Ok(Outcome::Cancelled) => return None,
        Ok(Outcome::Complete { rows }) => (
            rows_text(locale, "history.export.done", *rows, &[]),
            path.display().to_string(),
        ),
        Err(ExportError::File(error)) => (
            locale.tr("history.file_error"),
            format!("{}: {error}", path.display()),
        ),
        Err(ExportError::NotOpen(error)) => (locale.tr("history.not_open"), error.clone()),
        Err(ExportError::Store(error)) => (locale.tr("history.error"), error.to_string()),
    };
    Some(Notice {
        title,
        text,
        failure: result.is_err(),
    })
}
