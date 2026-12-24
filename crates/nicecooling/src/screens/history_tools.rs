//! The menu "Chart" of the History screen and its dialogs (`docs/ui/screens/history.md`).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;

use crate::history::csv::Column;
use crate::history::delete::{HistoryRange, RangeCount};
use crate::history::export::{ExportError, Outcome, Plan, Request, plan_with};
use crate::history::query::Resolution;
use crate::history::request::{HistoryHandle, HistoryReply, HistoryRequest};
use crate::history::views::{MAX_SERIES, NameError, Problem, SaveError, ViewStore};
use crate::i18n::Locale;
use crate::model::AppState;
use crate::screens::Notice;
use crate::screens::format::{
    clock, date_time, date_time_seconds, rows_text, size_text, unit_text,
};
use crate::screens::history::{HistoryUi, SeriesModel, unit_of};
use crate::screens::settings::{DeleteDialog, RowCount, send};

/// The View button, the menu "Chart" and their open dialog.
#[derive(Default)]
pub struct ToolsUi {
    pub view_menu_open: bool,
    pub view_dialog: Option<ViewDialog>,
    pub menu_open: bool,
    pub export: Option<ExportUi>,
    pub delete: Option<DeleteUi>,
    pub running: Option<ExportRunning>,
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

/// A command of the menu "Chart".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartCommand {
    Export,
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

/// The entries of the menu "Chart". `open` is false when the app cannot read the database, and
/// `busy` is true while a history operation runs.
pub fn chart_menu(locale: Locale, ui: &HistoryUi, open: bool, busy: bool) -> Vec<MenuEntry> {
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
        (ChartCommand::Export, "history.export.title", export),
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

    /// The count for the scope `all` is there. A count of the other scope changes nothing.
    pub fn counted(&mut self, all: bool, rows: Result<RangeCount, String>) {
        if self.all == all {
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
        Err(ExportError::Store(error)) => (locale.tr("history.error"), error.to_string()),
    };
    Some(Notice {
        title,
        text,
        failure: result.is_err(),
    })
}
