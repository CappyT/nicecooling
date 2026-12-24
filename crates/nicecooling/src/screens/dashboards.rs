//! The Dashboards screen (`docs/ui/screens/dashboards.md`): the view of each Tile.

use gpui::FontWeight;

use crate::dashboards::chart::{ChartEntry, Runs};
use crate::dashboards::generate::{empty_name, generate};
use crate::dashboards::grid::{
    Fault, FaultKind, Place, can_place, change_kind, chart_count, first_free, is_range, resize,
};
use crate::dashboards::store::{CanAdd, DashboardStore};
use crate::dashboards::{
    Dashboard, Direction, Kind, MAX_CHART_TILES, MAX_NAME_CHARS, MAX_TILES, TextKind, Tile,
    TileLimit,
};
use crate::i18n::Locale;
use crate::model::{LoopInfo, Snapshot};
use crate::screens::ScreenInput;
use crate::screens::format::{digits, unit_text};
use crate::screens::handlers::parse;
use crate::screens::leakshield::charts::GAUGE_MAX;
use crate::widgets::loop_diagram::last_value_time;

/// The menus of the screen. One is open at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    /// The Dashboards whose tab does not fit in the strip.
    More,
    /// "New Dashboard".
    New,
    /// The kinds of "Add Tile".
    AddTile,
    /// The commands on the shown Dashboard.
    Dashboard,
}

/// What the user changed on the Dashboards screen.
#[derive(Clone, Debug, Default)]
pub struct DashboardsUi {
    pub menu: Option<Menu>,
    /// The index of the selected Tile of the shown Dashboard.
    pub selected: Option<usize>,
    /// Edit mode is on.
    pub edit: bool,
    /// The typed text of the rename popover, while it is open.
    pub rename: Option<String>,
    /// The question of "Delete Dashboard" is open.
    pub delete_open: bool,
    /// The Tile settings, while they are open.
    pub settings: Option<TileDraft>,
    escape_taken: bool,
    undo: Vec<Change>,
    redo: Vec<Change>,
}

/// The changes that "Undo" takes back.
const MAX_UNDO: usize = 50;

/// One change of Edit mode.
#[derive(Clone, Debug, PartialEq)]
struct Change {
    /// The other side of the change: the list before it in the undo list, and the list after
    /// it in the redo list.
    dashboards: Vec<Dashboard>,
    /// The selected Dashboard before the change and after it.
    before: usize,
    after: usize,
}

impl Change {
    /// Give the store the other side of the change, and keep the side that it had.
    fn swap(&mut self, store: &mut DashboardStore) {
        let now = store.dashboards().to_vec();
        store_list(store, std::mem::replace(&mut self.dashboards, now));
    }
}

/// Give the store a list of a command. The commands follow the rules of the store, so a
/// refusal is a defect of a command: a debug build and the tests stop there.
fn store_list(store: &mut DashboardStore, dashboards: Vec<Dashboard>) -> bool {
    match store.set(dashboards) {
        Ok(stored) => stored,
        Err(fault) => {
            debug_assert!(false, "a command broke a rule of the grid: {fault:?}");
            false
        }
    }
}

/// The commands of Edit mode. Each one gives the store a new list and returns false when
/// nothing changed.
impl DashboardsUi {
    pub fn toggle_menu(&mut self, menu: Menu) {
        self.menu = (self.menu != Some(menu)).then_some(menu);
    }

    /// Close the menus and the rename popover.
    pub fn close_menus(&mut self) {
        self.menu = None;
        self.rename = None;
    }

    pub fn has_dialog(&self) -> bool {
        self.settings.is_some() || self.delete_open
    }

    /// Close the dialog. Its input goes.
    pub fn close_dialog(&mut self) {
        self.settings = None;
        self.delete_open = false;
    }

    /// Escape in the rename popover: it closes, and the name stays.
    pub fn drop_rename(&mut self) {
        self.rename = None;
        self.escape_taken = true;
    }

    /// True when the rename popover took the Escape key of this event.
    pub fn take_escape(&mut self) -> bool {
        std::mem::take(&mut self.escape_taken)
    }

    pub fn start_edit(&mut self, store: &DashboardStore) {
        self.edit = true;
        self.select_first(store);
    }

    fn select_first(&mut self, store: &DashboardStore) {
        self.selected = tiles(store).first().map(|_| 0);
    }

    /// End Edit mode: the undo list goes, and an open dialog drops its input.
    pub fn end_edit(&mut self) {
        *self = Self::default();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Give the store a new list, as one change. The move of a tab past an equal Dashboard
    /// changes only the selected one.
    fn change(
        &mut self,
        store: &mut DashboardStore,
        dashboards: Vec<Dashboard>,
        select: Option<usize>,
    ) -> bool {
        let (before, selected) = (store.dashboards().to_vec(), store.selected());
        let moves_tab = select.is_some_and(|index| index != selected);
        if (before == dashboards && !moves_tab) || !store_list(store, dashboards) {
            return false;
        }
        if let Some(index) = select {
            store.select(index);
        }
        self.undo.push(Change {
            dashboards: before,
            before: selected,
            after: store.selected(),
        });
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        true
    }

    /// Change the Tiles of the shown Dashboard. The Tile at `place` is then the selected one.
    fn change_tiles(
        &mut self,
        store: &mut DashboardStore,
        place: Option<Place>,
        f: impl FnOnce(&mut Vec<Tile>),
    ) -> bool {
        let mut dashboards = store.dashboards().to_vec();
        let Some(dashboard) = dashboards.get_mut(store.selected()) else {
            return false;
        };
        f(&mut dashboard.tiles);
        let changed = self.change(store, dashboards, None);
        // The store keeps the Tiles in reading order, so a move can change the index.
        if let (true, Some(place)) = (changed, place) {
            self.selected = tiles(store)
                .iter()
                .position(|tile| (tile.col, tile.row) == place);
        }
        changed
    }

    /// Take the newest change back, and show the Dashboard that it changed.
    pub fn undo(&mut self, store: &mut DashboardStore) {
        if let Some(mut change) = self.undo.pop() {
            change.swap(store);
            store.select(change.before);
            self.redo.push(change);
            self.keep_selection(store);
        }
    }

    /// Make a change again, and show the Dashboard that it changes.
    pub fn redo(&mut self, store: &mut DashboardStore) {
        if let Some(mut change) = self.redo.pop() {
            change.swap(store);
            store.select(change.after);
            self.undo.push(change);
            self.keep_selection(store);
        }
    }

    /// The selected Tile stays inside the list. With no selection the first Tile is selected.
    fn keep_selection(&mut self, store: &DashboardStore) {
        let count = tiles(store).len();
        self.selected = (count > 0).then(|| self.selected.unwrap_or(0).min(count - 1));
    }

    /// Show another Dashboard. Edit mode stays as it is.
    pub fn select_tab(&mut self, store: &mut DashboardStore, index: usize) {
        self.close_menus();
        store.select(index);
        self.selected = None;
        if self.edit {
            self.select_first(store);
        }
    }

    pub fn add_tile(&mut self, store: &mut DashboardStore, tile: Tile) -> bool {
        let place = (tile.col, tile.row);
        self.change_tiles(store, Some(place), |tiles| tiles.push(tile))
    }

    /// Change the settings of a Tile.
    pub fn set_tile(&mut self, store: &mut DashboardStore, index: usize, tile: Tile) -> bool {
        let place = (tile.col, tile.row);
        self.change_tiles(store, Some(place), |tiles| {
            if let Some(old) = tiles.get_mut(index) {
                *old = tile;
            }
        })
    }

    /// Remove a Tile. The next Tile in reading order becomes the selected one.
    pub fn remove_tile(&mut self, store: &mut DashboardStore, index: usize) -> bool {
        if index >= tiles(store).len() {
            return false;
        }
        let removed = self.change_tiles(store, None, |tiles| {
            tiles.remove(index);
        });
        if removed {
            self.selected = Some(index);
            self.keep_selection(store);
        }
        removed
    }

    pub fn move_tile(&mut self, store: &mut DashboardStore, index: usize, place: Place) -> bool {
        let list = tiles(store);
        let Some(tile) = list.get(index) else {
            return false;
        };
        if !can_place(list, Some(index), place, tile.col_span, tile.row_span) {
            return false;
        }
        self.change_tiles(store, Some(place), |tiles| {
            (tiles[index].col, tiles[index].row) = place;
        })
    }

    /// Resize a Tile to the nearest size that the grid allows.
    pub fn resize_tile(
        &mut self,
        store: &mut DashboardStore,
        index: usize,
        col_span: usize,
        row_span: usize,
    ) -> bool {
        let list = tiles(store);
        let Some(tile) = list.get(index) else {
            return false;
        };
        let place = (tile.col, tile.row);
        let size = resize(list, index, col_span, row_span);
        self.change_tiles(store, Some(place), |tiles| {
            (tiles[index].col_span, tiles[index].row_span) = size;
        })
    }

    /// Rename the shown Dashboard. An empty name keeps the old one.
    pub fn rename_dashboard(&mut self, store: &mut DashboardStore, name: &str) -> bool {
        let name = cut(name.trim(), MAX_NAME_CHARS);
        let mut dashboards = store.dashboards().to_vec();
        match dashboards.get_mut(store.selected()) {
            Some(dashboard) if !name.is_empty() => dashboard.name = name,
            _ => return false,
        }
        self.change(store, dashboards, None)
    }

    /// Move the tab of the shown Dashboard by one place.
    pub fn move_tab(&mut self, store: &mut DashboardStore, right: bool) -> bool {
        let from = store.selected();
        let to = if right {
            Some(from + 1).filter(|to| *to < store.dashboards().len())
        } else {
            from.checked_sub(1)
        };
        let Some(to) = to else {
            return false;
        };
        let mut dashboards = store.dashboards().to_vec();
        dashboards.swap(from, to);
        self.change(store, dashboards, Some(to))
    }

    /// Delete the shown Dashboard. The tab at its position, or the last one, is then selected.
    pub fn delete_dashboard(&mut self, store: &mut DashboardStore) -> bool {
        let index = store.selected();
        if index >= store.dashboards().len() {
            return false;
        }
        let mut dashboards = store.dashboards().to_vec();
        dashboards.remove(index);
        self.delete_open = false;
        let deleted = self.change(store, dashboards, Some(index));
        self.select_first(store);
        deleted
    }

    /// Add a Dashboard after the last tab and show it. This clears the undo list.
    pub fn new_dashboard(&mut self, store: &mut DashboardStore, dashboard: Dashboard) -> bool {
        self.close_menus();
        if store.can_add() != CanAdd::Yes {
            return false;
        }
        let mut dashboards = store.dashboards().to_vec();
        dashboards.push(dashboard);
        let index = dashboards.len() - 1;
        if !self.change(store, dashboards, Some(index)) {
            return false;
        }
        self.undo.clear();
        self.selected = None;
        if self.edit {
            self.select_first(store);
        }
        true
    }

    /// "Empty Dashboard": it opens in Edit mode.
    pub fn new_empty(&mut self, store: &mut DashboardStore) -> bool {
        let added = self.new_dashboard(
            store,
            Dashboard {
                name: empty_name(&names(store)),
                tiles: Vec::new(),
            },
        );
        self.edit |= added;
        added
    }

    /// "From Loop": the Dashboard of the generator.
    pub fn new_from_loop(
        &mut self,
        store: &mut DashboardStore,
        loop_info: &LoopInfo,
        snapshot: &Snapshot,
    ) -> bool {
        let dashboard = generate(loop_info, snapshot, &names(store));
        self.new_dashboard(store, dashboard)
    }

    /// Open the Tile settings of a new Tile.
    pub fn open_new(&mut self, kind: Kind) {
        self.menu = None;
        self.settings = Some(TileDraft::new(kind));
    }

    /// Open the Tile settings of a stored Tile.
    pub fn open_settings(&mut self, store: &DashboardStore, index: usize) {
        self.menu = None;
        self.settings = tiles(store)
            .get(index)
            .map(|tile| TileDraft::of(tile, index));
    }

    /// "Save" of the Tile settings: one change. A draft with a fault stays open.
    pub fn save_settings(&mut self, store: &mut DashboardStore) -> bool {
        let Some(draft) = &self.settings else {
            return false;
        };
        let (index, Ok(tile)) = (draft.index, draft.result(tiles(store))) else {
            return false;
        };
        if !has_room(tiles(store), draft.stored_kind, tile.kind) {
            return false;
        }
        self.settings = None;
        match index {
            Some(index) => self.set_tile(store, index, tile),
            None => self.add_tile(store, tile),
        }
    }

    /// "Remove" of the Tile settings.
    pub fn remove_in_settings(&mut self, store: &mut DashboardStore) -> bool {
        let index = self.settings.take().and_then(|draft| draft.index);
        index.is_some_and(|index| self.remove_tile(store, index))
    }
}

/// The question of "Delete Dashboard".
pub fn delete_question(locale: Locale, name: &str, count: usize) -> String {
    locale
        .plural("dashboards.delete.question", count)
        .replace("%{name}", name)
}

/// The Tiles of the shown Dashboard.
fn tiles(store: &DashboardStore) -> &[Tile] {
    store.shown().map_or(&[], |dashboard| &dashboard.tiles)
}

fn names(store: &DashboardStore) -> Vec<&str> {
    let dashboards = store.dashboards().iter();
    dashboards
        .map(|dashboard| dashboard.name.as_str())
        .collect()
}

pub(crate) fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// The reason why a command that adds a Dashboard is off. `None`: it is on.
pub fn add_reason(can_add: CanAdd, locale: Locale) -> Option<String> {
    let key = match can_add {
        CanAdd::Yes => return None,
        CanAdd::AtLimit => "dashboards.count.dashboards",
        CanAdd::NotValid => "dashboards.file.not_valid",
        CanAdd::Newer => "dashboards.file.newer",
    };
    Some(locale.tr(key))
}

/// The count limits allow a Tile of this kind. `now` is the kind of the stored Tile, `None`
/// for a new one.
fn has_room(tiles: &[Tile], now: Option<Kind>, kind: Kind) -> bool {
    let is_new_chart = kind == Kind::Chart && now != Some(Kind::Chart);
    (now.is_some() || tiles.len() < MAX_TILES)
        && (!is_new_chart || chart_count(tiles) < MAX_CHART_TILES)
}

/// The reason why "Add Tile" is off.
pub fn add_tile_reason(tiles: &[Tile], locale: Locale) -> Option<String> {
    (tiles.len() >= MAX_TILES).then(|| locale.tr("dashboards.count.tiles"))
}

/// The reason why the kind of a Tile cannot become `kind`. `now` is the kind of the stored
/// Tile, `None` for a new one.
pub fn kind_reason(
    tiles: &[Tile],
    now: Option<Kind>,
    kind: Kind,
    locale: Locale,
) -> Option<String> {
    (kind == Kind::Chart && now != Some(Kind::Chart) && chart_count(tiles) >= MAX_CHART_TILES)
        .then(|| locale.tr("dashboards.count.charts"))
}

pub fn kind_name(kind: Kind, locale: Locale) -> String {
    locale.tr(match kind {
        Kind::Value => "dashboards.kind.value",
        Kind::Gauge => "dashboards.kind.gauge",
        Kind::Bar => "dashboards.kind.bar",
        Kind::Chart => "dashboards.kind.chart",
        Kind::Text => "dashboards.kind.text",
    })
}

/// A Tile limit in the Tile settings.
#[derive(Clone, Debug, PartialEq)]
pub struct LimitDraft {
    pub on: bool,
    pub direction: Direction,
    /// The text of the number input.
    pub value: String,
}

impl LimitDraft {
    fn of(limit: Option<TileLimit>) -> Self {
        Self {
            on: limit.is_some(),
            direction: limit.map_or(Direction::Above, |limit| limit.direction),
            value: limit.map_or_else(String::new, |limit| limit.value.to_string()),
        }
    }

    fn result(&self) -> Result<Option<TileLimit>, SaveOff> {
        if !self.on {
            return Ok(None);
        }
        Ok(Some(TileLimit {
            direction: self.direction,
            value: number(&self.value)?,
        }))
    }
}

/// Why "Save" of the Tile settings is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveOff {
    NoSensor,
    NoText,
    NoNumber,
    Range,
    NoPlace,
}

impl SaveOff {
    pub fn text(self, locale: Locale) -> String {
        locale.tr(match self {
            Self::NoSensor => "dashboards.settings.choose_sensor",
            Self::NoText => "dashboards.settings.enter_text",
            Self::NoNumber => "dashboards.settings.enter_number",
            Self::Range => "dashboards.settings.range",
            Self::NoPlace => "dashboards.settings.no_place",
        })
    }
}

fn number(text: &str) -> Result<f64, SaveOff> {
    parse(text)
        .filter(|value| value.is_finite())
        .ok_or(SaveOff::NoNumber)
}

/// What the Tile settings hold until "Save".
#[derive(Clone, Debug, PartialEq)]
pub struct TileDraft {
    /// The index of the stored Tile. `None`: a new Tile.
    pub index: Option<usize>,
    /// The fields without a number input.
    pub tile: Tile,
    /// The kind of the stored Tile.
    pub stored_kind: Option<Kind>,
    /// The texts of the number inputs.
    pub min: String,
    pub max: String,
    pub warning: LimitDraft,
    pub alarm: LimitDraft,
    /// The user edited the field: a pick of a sensor does not change it.
    decimals_edited: bool,
    min_edited: bool,
    max_edited: bool,
}

impl TileDraft {
    pub fn new(kind: Kind) -> Self {
        Self::build(&Tile::new(kind), None)
    }

    pub fn of(tile: &Tile, index: usize) -> Self {
        Self::build(tile, Some(index))
    }

    fn build(tile: &Tile, index: Option<usize>) -> Self {
        let is_stored = index.is_some();
        Self {
            index,
            tile: tile.clone(),
            stored_kind: is_stored.then_some(tile.kind),
            min: tile.min.to_string(),
            max: tile.max.to_string(),
            warning: LimitDraft::of(tile.warning),
            alarm: LimitDraft::of(tile.alarm),
            decimals_edited: is_stored,
            min_edited: is_stored,
            max_edited: is_stored,
        }
    }

    /// Pick a sensor. In a new Tile its unit sets the decimals and the range that the user did
    /// not edit.
    pub fn pick_sensor(&mut self, id: &str, unit: &str) {
        self.tile.sensor = id.to_owned();
        let (min, max) = default_range(unit);
        if !self.decimals_edited {
            self.tile.decimals = default_decimals(unit);
        }
        if !self.min_edited {
            self.min = min.to_string();
        }
        if !self.max_edited {
            self.max = max.to_string();
        }
    }

    pub fn set_decimals(&mut self, decimals: usize) {
        self.tile.decimals = decimals;
        self.decimals_edited = true;
    }

    pub fn set_min(&mut self, text: String) {
        self.min = text;
        self.min_edited = true;
    }

    pub fn set_max(&mut self, text: String) {
        self.max = text;
        self.max_edited = true;
    }

    /// The Tile that "Save" stores, with its place on the Dashboard.
    pub fn result(&self, tiles: &[Tile]) -> Result<Tile, SaveOff> {
        let mut tile = self.tile.clone();
        let kind = tile.kind;
        if kind.has_sensor() {
            if tile.sensor.is_empty() {
                return Err(SaveOff::NoSensor);
            }
            if kind.has_range() {
                (tile.min, tile.max) = (number(&self.min)?, number(&self.max)?);
            }
            tile.warning = self.warning.result()?;
            tile.alarm = self.alarm.result()?;
            if kind.has_range() && !is_range(tile.min, tile.max) {
                return Err(SaveOff::Range);
            }
        } else if tile.text.trim().is_empty() {
            return Err(SaveOff::NoText);
        }
        match self.index {
            Some(index) => {
                let placed = change_kind(tiles, index, kind).ok_or(SaveOff::NoPlace)?;
                (tile.col, tile.row) = (placed.col, placed.row);
                (tile.col_span, tile.row_span) = (placed.col_span, placed.row_span);
            }
            None => {
                (tile.col_span, tile.row_span) = kind.default_size();
                (tile.col, tile.row) =
                    first_free(tiles, tile.col_span, tile.row_span).ok_or(SaveOff::NoPlace)?;
            }
        }
        tile.normalize();
        Ok(tile)
    }
}

/// The text of a fault of the file, for example "Dashboard 1, Tile 2: it has no sensor".
pub fn fault_text(locale: Locale, fault: &Fault) -> String {
    let text = match fault.kind {
        FaultKind::TooManyDashboards => {
            return locale.tr("dashboards.fault.too_many_dashboards");
        }
        FaultKind::TooManyTiles => locale.tr("dashboards.fault.too_many_tiles"),
        FaultKind::TooManyCharts => locale.tr("dashboards.fault.too_many_charts"),
        FaultKind::OutsideGrid => locale.tr("dashboards.fault.outside"),
        FaultKind::UnderMinimumSize => locale.tr("dashboards.fault.too_small"),
        FaultKind::NoSensor => locale.tr("dashboards.fault.no_sensor"),
        FaultKind::Field(name) => locale.fmt("dashboards.fault.field", &[("name", name)]),
        FaultKind::Covers(tile) => {
            locale.fmt("dashboards.fault.covers", &[("tile", &tile.to_string())])
        }
    };
    let dashboard = fault.dashboard.to_string();
    match fault.tile {
        Some(tile) => locale.fmt(
            "dashboards.fault.tile",
            &[
                ("dashboard", &dashboard),
                ("tile", &tile.to_string()),
                ("fault", &text),
            ],
        ),
        None => locale.fmt(
            "dashboards.fault.dashboard",
            &[("dashboard", &dashboard), ("fault", &text)],
        ),
    }
}

/// The decimals of a new Tile on a sensor with this unit.
pub fn default_decimals(unit: &str) -> usize {
    digits(unit)
}

/// The minimum and the maximum of a new gauge or bar on a sensor with this unit.
pub fn default_range(unit: &str) -> (f64, f64) {
    match unit {
        "rpm" => (0.0, 3000.0),
        "l/h" => (0.0, 300.0),
        "mbar" => (0.0, GAUGE_MAX),
        _ => (0.0, 100.0),
    }
}

/// The text style of the number of a Tile (`docs/ui/DESIGN.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberStyle {
    Value,
    Numeral,
}

impl NumberStyle {
    /// The size and the line height in px, and the weight. The view measures a number with
    /// these and draws it with these.
    pub fn text(self) -> (f32, f32, FontWeight) {
        match self {
            Self::Value => (16., 22., FontWeight::EXTRA_BOLD),
            Self::Numeral => (28., 32., FontWeight::EXTRA_BOLD),
        }
    }
}

/// Whether the value of a Tile is over a limit of the user. It is not an Alarm of the daemon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LimitState {
    #[default]
    None,
    Warning,
    Alarm,
}

/// The icon before the title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileIcon {
    Warning,
    Alarm,
    /// The sensor has no value.
    Missing,
}

/// A token of `docs/ui/DESIGN.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileColor {
    Card,
    /// The ground of a heading.
    Transparent,
    WarningTint,
    AlarmTint,
    Fg,
    FgDim,
    Warning,
    Alarm,
    S1,
    Track,
}

/// The color of each part of a Tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileColors {
    pub ground: TileColor,
    pub number: TileColor,
    /// The filled part of a ring or a bar.
    pub filled: TileColor,
    /// The rest of a ring or a bar.
    pub track: TileColor,
    /// The line of a chart.
    pub line: TileColor,
    /// The title, the unit and the caption.
    pub text: TileColor,
}

/// The dashed line of a Tile limit in a chart.
#[derive(Clone, Debug, PartialEq)]
pub struct LimitLine {
    pub value: f64,
    pub color: TileColor,
    pub label: String,
}

/// The plot of a chart Tile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plot {
    pub runs: Runs,
    /// The text in the plot while it has no line.
    pub empty: Option<String>,
    /// The value labels of the axis.
    pub y_labels: bool,
}

/// What a Tile shows.
#[derive(Clone, Debug, PartialEq)]
pub struct TileView {
    pub kind: Kind,
    pub col: usize,
    pub row: usize,
    pub col_span: usize,
    pub row_span: usize,
    pub decimals: usize,
    /// The time span of a chart, in minutes.
    pub span_min: usize,
    pub locale: Locale,
    /// The title line. `None` for a text Tile, and for a sensor that does not exist.
    pub title: Option<String>,
    /// The value that shows. The view rounds it to the width of the Tile with `fit_number`.
    pub value: Option<f64>,
    /// The number with all the decimals that the Tile sets.
    pub number: String,
    pub unit: String,
    pub style: NumberStyle,
    /// The filled part of a ring or a bar, 0 to 1. `None` shows the track only.
    pub fraction: Option<f64>,
    /// The text of a text Tile.
    pub text: Option<(TextKind, String)>,
    pub limit: LimitState,
    pub icon: Option<TileIcon>,
    pub colors: TileColors,
    /// "above 35.0 °C", in a limit state and from 2 rows up.
    pub caption: Option<String>,
    /// "> 35.0 °C": the caption where the words have no room.
    pub caption_sign: Option<String>,
    pub limit_lines: Vec<LimitLine>,
    /// The lines of the tooltip. A text Tile has none.
    pub tooltip: Vec<String>,
    pub accessible: String,
    /// The id of the sensor. Empty for a text Tile.
    pub sensor: String,
    /// The sensor is not in the sensor list: "Sensor not found" and the stored id.
    pub not_found: Option<(String, String)>,
    /// `None` for a Tile that is no chart, and for a sensor that does not exist.
    pub plot: Option<Plot>,
}

impl TileView {
    /// `chart` holds the reads of a chart Tile, `None` before the first one.
    pub fn build(tile: &Tile, input: &ScreenInput<'_>, chart: Option<&ChartEntry>) -> Self {
        let (state, locale) = (input.state, input.locale);
        let info = state.snapshot.sensors.get(&tile.sensor);
        let unit = info.map_or("", |info| unit_text(&info.unit));
        let online = state.is_online();
        // Without a sensor list of this run the app cannot tell that a sensor does not exist.
        let is_missing =
            tile.kind.has_sensor() && info.is_none() && !state.snapshot.sensors.is_empty();
        // While the daemon is away, the last value shows.
        let value = if is_missing {
            None
        } else if online {
            state.sensor_value(&tile.sensor)
        } else {
            let last = state.last_sensors.as_ref();
            last.and_then(|sample| sample.sensor_value(&tile.sensor))
        };
        let numeral = match tile.kind {
            Kind::Value => tile.row_span >= 2,
            Kind::Gauge => tile.col_span >= 3 && tile.row_span >= 3,
            _ => false,
        };
        let title = if tile.title.is_empty() {
            info.map_or_else(|| tile.sensor.clone(), |info| info.name.clone())
        } else {
            tile.title.clone()
        };
        let number = value.map_or_else(
            || "--".to_owned(),
            |value| locale.decimal(value, tile.decimals),
        );
        let with_unit = |value: f64| {
            let number = locale.decimal(value, tile.decimals);
            if unit.is_empty() {
                number
            } else {
                format!("{number} {unit}")
            }
        };
        let limit_text = |limit: TileLimit| {
            let key = match limit.direction {
                Direction::Above => "dashboards.limit.above",
                Direction::Below => "dashboards.limit.below",
            };
            locale.fmt(key, &[("value", &with_unit(limit.value))])
        };
        let sign_text = |limit: TileLimit| {
            let sign = match limit.direction {
                Direction::Above => '>',
                Direction::Below => '<',
            };
            format!("{sign} {}", with_unit(limit.value))
        };
        let warning = tile.warning.map(|limit| {
            let text = limit_text(limit);
            (
                locale.fmt("dashboards.limit.warning", &[("limit", &text)]),
                text,
            )
        });
        let alarm = tile.alarm.map(|limit| {
            let text = limit_text(limit);
            (
                locale.fmt("dashboards.limit.alarm", &[("limit", &text)]),
                text,
            )
        });

        let limit = limit_state(tile, value.filter(|_| online));
        let state_text = match limit {
            LimitState::None => None,
            LimitState::Warning => warning.as_ref(),
            LimitState::Alarm => alarm.as_ref(),
        };
        let state_limit = match limit {
            LimitState::None => None,
            LimitState::Warning => tile.warning,
            LimitState::Alarm => tile.alarm,
        };
        let not_found = is_missing.then(|| locale.tr("dashboards.sensor_not_found"));
        let shown = not_found
            .clone()
            .unwrap_or_else(|| value.map_or_else(|| "--".to_owned(), with_unit));

        let mut tooltip = Vec::new();
        if tile.kind.has_sensor() {
            tooltip.push(info.map_or_else(|| tile.sensor.clone(), |info| info.name.clone()));
            tooltip.push(shown.clone());
            tooltip.extend(
                [&warning, &alarm]
                    .into_iter()
                    .flatten()
                    .map(|l| l.0.clone()),
            );
            if let Some(sample) = state.sensors.as_ref().filter(|_| value.is_some()) {
                let seconds = input.now_us.saturating_sub(sample.time_us) / 1_000_000;
                tooltip.push(locale.fmt("dashboards.age", &[("seconds", &seconds.to_string())]));
            }
        }
        if tile.kind.has_range() {
            let min = locale.decimal(tile.min, tile.decimals);
            let max = with_unit(tile.max);
            tooltip.push(locale.fmt("dashboards.range", &[("min", &min), ("max", &max)]));
        }
        if tile.kind == Kind::Chart {
            let span = span_text(locale, tile.span_min);
            tooltip.push(locale.fmt("dashboards.span", &[("span", &span)]));
        }

        let icon = match limit {
            LimitState::Warning => Some(TileIcon::Warning),
            LimitState::Alarm => Some(TileIcon::Alarm),
            LimitState::None => (tile.kind.has_sensor() && value.is_none() && !is_missing)
                .then_some(TileIcon::Missing),
        };
        let accessible = if tile.kind == Kind::Text {
            tile.text.clone()
        } else {
            let mut text = format!("{title} {shown}.");
            if let Some((limit, _)) = state_text {
                text.push_str(&format!(" {limit}."));
            }
            text
        };
        let limit_lines = [
            (tile.warning, TileColor::Warning),
            (tile.alarm, TileColor::Alarm),
        ]
        .into_iter()
        .filter(|_| tile.kind == Kind::Chart && !is_missing)
        .filter_map(|(limit, color)| {
            let value = limit?.value;
            Some(LimitLine {
                value,
                color,
                label: locale.decimal(value, tile.decimals),
            })
        })
        .collect();

        Self {
            limit,
            icon,
            colors: colors(tile, limit, online),
            caption: state_text
                .filter(|_| tile.row_span >= 2)
                .map(|(_, caption)| caption.clone()),
            caption_sign: state_limit.filter(|_| tile.row_span >= 2).map(sign_text),
            limit_lines,
            plot: (tile.kind == Kind::Chart && !is_missing).then(|| Plot {
                runs: chart.map_or_else(Vec::new, |entry| entry.runs.clone()),
                empty: chart.and_then(|entry| empty_text(entry, locale)),
                y_labels: tile.col_span >= 4 && tile.row_span >= 3,
            }),
            tooltip,
            accessible,
            kind: tile.kind,
            col: tile.col,
            row: tile.row,
            col_span: tile.col_span,
            row_span: tile.row_span,
            decimals: tile.decimals,
            span_min: tile.span_min,
            locale,
            // Without an own title, the id under "Sensor not found" names the sensor.
            title: (tile.kind.has_sensor() && !(is_missing && tile.title.is_empty()))
                .then_some(title),
            value,
            number,
            unit: value.map_or_else(String::new, |_| unit.to_owned()),
            style: if numeral {
                NumberStyle::Numeral
            } else {
                NumberStyle::Value
            },
            fraction: value
                .filter(|_| tile.kind.has_range())
                .map(|value| ((value - tile.min) / (tile.max - tile.min)).clamp(0.0, 1.0)),
            text: (tile.kind == Kind::Text).then(|| (tile.style, tile.text.clone())),
            sensor: tile.sensor.clone(),
            not_found: not_found.map(|text| (text, tile.sensor.clone())),
        }
    }
}

/// "Last values 21:40:12", while the daemon is offline or down and gave values in this run.
pub fn last_values_line(input: &ScreenInput<'_>) -> Option<String> {
    let time = last_value_time(input).filter(|_| !input.state.is_online())?;
    Some(
        input
            .locale
            .fmt("dashboards.last_values", &[("time", &time)]),
    )
}

/// The text of a plot with no line.
fn empty_text(entry: &ChartEntry, locale: Locale) -> Option<String> {
    if entry.has_read {
        entry
            .runs
            .is_empty()
            .then(|| locale.tr("dashboards.chart.no_data"))
    } else {
        entry
            .failed
            .then(|| locale.tr("dashboards.chart.unreadable"))
    }
}

/// The limit that the value is over. The alarm limit wins.
fn limit_state(tile: &Tile, value: Option<f64>) -> LimitState {
    let over = |limit: Option<TileLimit>| {
        limit
            .zip(value)
            .is_some_and(|(limit, value)| match limit.direction {
                Direction::Above => value > limit.value,
                Direction::Below => value < limit.value,
            })
    };
    if over(tile.alarm) {
        LimitState::Alarm
    } else if over(tile.warning) {
        LimitState::Warning
    } else {
        LimitState::None
    }
}

fn colors(tile: &Tile, limit: LimitState, online: bool) -> TileColors {
    let heading = tile.kind == Kind::Text && tile.style == TextKind::Heading;
    let (ground, number, filled, text) = match limit {
        LimitState::None => (
            if heading {
                TileColor::Transparent
            } else {
                TileColor::Card
            },
            if online {
                TileColor::Fg
            } else {
                TileColor::FgDim
            },
            TileColor::S1,
            TileColor::FgDim,
        ),
        // `fg-dim` has not enough contrast on a tint.
        LimitState::Warning => (
            TileColor::WarningTint,
            TileColor::Warning,
            TileColor::Warning,
            TileColor::Fg,
        ),
        LimitState::Alarm => (
            TileColor::AlarmTint,
            TileColor::Alarm,
            TileColor::Alarm,
            TileColor::Fg,
        ),
    };
    TileColors {
        ground,
        number,
        filled,
        track: TileColor::Track,
        line: TileColor::S1,
        text,
    }
}

/// The time spans that the Tile settings offer, in minutes.
pub const SPANS: [usize; 5] = [5, 15, 60, 360, 1440];

/// "1 h" for a time span of the list, "90 min" for another one.
pub fn span_text(locale: Locale, minutes: usize) -> String {
    match minutes {
        5 => locale.tr("dashboards.spans.m5"),
        15 => locale.tr("dashboards.spans.m15"),
        60 => locale.tr("dashboards.spans.m60"),
        360 => locale.tr("dashboards.spans.m360"),
        1440 => locale.tr("dashboards.spans.m1440"),
        _ => locale.fmt("dashboards.spans.other", &[("count", &minutes.to_string())]),
    }
}

/// The number of a Tile in the free width: rounded to the most decimals that fit, and with the
/// size factor of its text. `width` gives the width of a number text, with its unit when both
/// are on one line.
pub fn fit_number(
    locale: Locale,
    value: f64,
    decimals: usize,
    free_width: f32,
    width: impl Fn(&str) -> f32,
) -> (String, f32) {
    let texts = (0..=decimals)
        .rev()
        .map(|decimals| locale.decimal(value, decimals));
    let mut last = (String::new(), 0.0);
    for text in texts {
        let wide = width(&text);
        if wide <= free_width {
            return (text, 1.0);
        }
        last = (text, wide);
    }
    (last.0, free_width.max(0.0) / last.1)
}

/// The size factor of a text of this width in the free width: smaller when it has no room.
pub fn fit_factor(width: f32, free_width: f32) -> f32 {
    if width <= free_width {
        1.0
    } else {
        free_width.max(0.0) / width
    }
}

/// The room in the header of a chart for the state icon and the gaps.
const CHART_HEADER_ROOM: f32 = 25.0;
/// The room between the number of a gauge and its ring.
const RING_ROOM: f32 = 8.0;
/// The title line of a gauge with its gap.
const RING_TOP: f32 = 20.0;
const RING_MAX: f32 = 240.0;

/// The outer diameter of the ring in a Tile with this inside.
pub fn ring_diameter(inside_width: f32, inside_height: f32) -> f32 {
    inside_width.min(inside_height - RING_TOP).min(RING_MAX)
}

pub fn ring_width(diameter: f32) -> f32 {
    if diameter < 140.0 { 8.0 } else { 12.0 }
}

/// The free width of the number: with its unit for a bar, a chart and a value of 1 row, alone
/// for a gauge and a higher value. `ring_diameter` counts for a gauge only.
pub fn free_width(kind: Kind, inside_width: f32, ring_diameter: f32) -> f32 {
    match kind {
        Kind::Gauge => ring_diameter - 2.0 * ring_width(ring_diameter) - RING_ROOM,
        Kind::Chart => inside_width - CHART_HEADER_ROOM,
        Kind::Value | Kind::Bar | Kind::Text => inside_width,
    }
}
