//! The menu "Chart" of the History screen and its dialogs (`docs/ui/screens/history.md`).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::history::csv::Column;
use crate::history::export::{ExportError, Outcome, Plan, Request, plan_with};
use crate::history::query::Resolution;
use crate::i18n::Locale;
use crate::model::AppState;
use crate::screens::Notice;
use crate::screens::format::{date_time_seconds, rows_text, size_text, unit_text};
use crate::screens::history::{HistoryUi, SeriesModel, name_of, unit_of};

/// The menu "Chart" and its open dialog.
#[derive(Default)]
pub struct ToolsUi {
    pub menu_open: bool,
    pub export: Option<ExportUi>,
    pub running: Option<ExportRunning>,
}

/// A command of the menu "Chart".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartCommand {
    Export,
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
                || (name_of(state, id), unit_of(state, id).unwrap_or_default()),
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

/// The entries of the menu "Chart". `open` is false when the app cannot read the database.
pub fn chart_menu(locale: Locale, ui: &HistoryUi, open: bool) -> Vec<MenuEntry> {
    let shown = ui.selected.iter().any(|id| !ui.hidden.contains(id));
    let export = if !open {
        Some("history.not_open")
    } else if !shown {
        Some("history.select_to_export")
    } else {
        None
    };
    vec![MenuEntry {
        command: ChartCommand::Export,
        label: locale.tr("history.export.title"),
        reason: export.map(|key| locale.tr(key)),
    }]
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
