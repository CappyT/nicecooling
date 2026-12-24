//! The view of the Dashboards screen: the tab strip, the grid and its Tiles.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, CursorStyle, Div, Entity, FocusHandle,
    FontWeight, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, SharedString, Stateful, Window, canvas, div, point, px, quad, size,
};
use gpui_component::button::ButtonVariants as _;
use gpui_component::switch::Switch;
use gpui_component::{Disableable as _, h_flex, v_flex};

use crate::app::now_us;
use crate::dashboards::chart::{ChartEntry, ChartKey, domain, is_due, read};
use crate::dashboards::grid::{
    Arrow, Place, can_place, cell_bounds, drag_cells, edit_rows, free_cells, key_move, neighbor,
    resize, rows_height, scroll_offset, used_rows,
};
use crate::dashboards::store::{DashboardStore, FileFault, FileState};
use crate::dashboards::{Direction, Kind, MAX_DECIMALS, TextKind, Tile};
use crate::i18n::Locale;
use crate::icons::{NcIcon, icon, small_icon};
use crate::screen_view::{Drag, InputKey, ScreenView};
use crate::screens::controls::{Choice, Pick, act};
use crate::screens::dashboards::{
    DashboardsUi, LimitDraft, Menu, NumberStyle, SPANS, TileColor, TileDraft, TileIcon, TileView,
    add_reason, add_tile_reason, delete_question, fault_text, fit_factor, fit_number, free_width,
    kind_name, kind_reason, last_values_line, ring_diameter, ring_width, span_text,
};
use crate::screens::format::{optional_value, unit_text};
use crate::screens::leakshield::charts::{Reference, TimeChart, time_chart};
use crate::screens::ui::{
    MenuRow, MenuRun, TabStrip, Tip as _, caption, card, focus_ring, heading, menu_list, modal,
    over_scrim, page, pop_shadow, select_trigger, tab_strip, text_width, with_menu, with_popover,
};
use crate::shell::Page;
use crate::tokens::Palette;
use crate::widgets::ring_gauge::ring_gauge;
use std::collections::HashMap;
use std::rc::Rc;

/// The padding of the grid at both sides.
const GRID_PADDING: f32 = 48.;
const TILE_PADDING_X: f32 = 12.;
const TILE_PADDING_Y: f32 = 8.;
/// The gap between a number and its unit on one line.
const UNIT_GAP: f32 = 4.;
const CHART_HEADER: f32 = 22.;
/// What a button of the tab strip has around its label: its padding, its icon and its gaps.
const STRIP_BUTTON: f32 = 58.;

fn color(token: TileColor, p: &Palette) -> Hsla {
    match token {
        TileColor::Card => p.card,
        TileColor::Transparent => gpui::transparent_black(),
        TileColor::WarningTint => p.warning_tint,
        TileColor::AlarmTint => p.alarm_tint,
        TileColor::Fg => p.fg,
        TileColor::FgDim => p.fg_dim,
        TileColor::Warning => p.warning,
        TileColor::Alarm => p.alarm,
        TileColor::S1 => p.series[0],
        TileColor::Track => p.track,
    }
}

/// The size of the resize handle.
const HANDLE: f32 = 12.;
/// A press that moves less than this is a click.
const DRAG_START: f32 = 4.;
/// The width of the direction of a Tile limit. A language with long words makes it wider.
const DIRECTION_WIDTH: f32 = 112.;
/// What a select has around its text: its padding, its chevron and the gap.
const SELECT_ROOM: f32 = 44.;
/// The key of the sensor picker of the Tile settings.
const TILE_SENSOR: &str = "tile-sensor";

/// The command of a menu row.
fn run(
    view: &Entity<ScreenView>,
    f: impl Fn(&mut ScreenView, &mut Window, &mut Context<ScreenView>) + 'static,
) -> MenuRun {
    let view = view.clone();
    Rc::new(move |window, cx| {
        view.update(cx, |this, cx| {
            f(this, window, cx);
            cx.notify();
        });
    })
}

/// Where a drag puts its Tile.
struct Target {
    place: Place,
    size: (usize, usize),
    possible: bool,
}

impl ScreenView {
    /// The state of the screen: the menus, the selection and the dialogs.
    pub fn dashboards_ui(&mut self) -> &mut DashboardsUi {
        &mut self.dashboards
    }

    /// The lines of the chart Tiles that this view read.
    pub fn charts(&mut self) -> &mut HashMap<ChartKey, ChartEntry> {
        &mut self.charts
    }

    /// Run a command on the Dashboards of the user. Each one works without the daemon.
    fn with_dashboards<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DashboardsUi, &mut DashboardStore) -> R,
    ) -> R {
        let ui = &mut self.dashboards;
        let result = self.model.update(cx, |app, _| f(ui, &mut app.dashboards));
        cx.notify();
        result
    }

    /// The width of the grid.
    fn grid_width(&self) -> f32 {
        f32::from(self.size.width) - GRID_PADDING
    }

    /// The Tiles of the shown Dashboard.
    fn stored_tiles(&self, cx: &App) -> Vec<Tile> {
        let app = self.model.read(cx);
        app.dashboards
            .shown()
            .map_or_else(Vec::new, |dashboard| dashboard.tiles.clone())
    }

    fn grid_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.dashboards_focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    pub(crate) fn focus_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.grid_focus(cx);
        window.focus(&focus, cx);
        self.grid_ring = window.last_input_was_keyboard();
    }

    /// Open or close a menu of the screen. The row with the focus goes with its menu, so the
    /// grid takes the focus.
    fn toggle_dashboards_menu(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        self.dashboards.toggle_menu(menu);
        if self.dashboards.menu.is_none() {
            self.focus_grid(window, cx);
        }
    }

    /// The Dashboards screen went away: Edit mode ends, and a dialog drops its input.
    pub(crate) fn leave_dashboards(&mut self) {
        self.dashboards.end_edit();
        self.grid_focused = false;
        if self.drags_tile() {
            self.drag = None;
        }
    }

    /// The text of the grid for a screen reader: the selected Tile, else the Dashboard.
    pub fn grid_text(&self, tiles: &[TileView], cx: &App) -> String {
        let selected = self.dashboards.selected.and_then(|index| tiles.get(index));
        selected.map_or_else(
            || {
                let shown = self.model.read(cx).dashboards.shown();
                shown.map_or_else(String::new, |dashboard| dashboard.name.clone())
            },
            |tile| tile.accessible.clone(),
        )
    }

    fn drags_tile(&self) -> bool {
        matches!(
            self.drag,
            Some(Drag::TileMove { .. } | Drag::TileResize { .. })
        )
    }

    /// Escape on the Dashboards screen: it puts a dragged Tile back, else closes a menu or a
    /// dialog, else ends Edit mode.
    pub(crate) fn escape_dashboards(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.read(cx).page != Page::Dashboards {
            return;
        }
        if self.dashboards.take_escape() {
            self.focus_grid(window, cx);
            return;
        }
        if self.drag.take().is_some() || self.open_picker.is_some() {
            return;
        }
        let ui = &mut self.dashboards;
        if ui.menu.is_some() || ui.rename.is_some() {
            ui.close_menus();
        } else if ui.has_dialog() {
            ui.close_dialog();
        } else if ui.edit {
            ui.end_edit();
        } else {
            return;
        }
        self.focus_grid(window, cx);
    }

    /// The Tiles that the grid draws, with their texts.
    pub fn dashboard_tiles(&self, cx: &App) -> Vec<TileView> {
        self.with_input(cx, |input| {
            let app = self.model.read(cx);
            app.dashboards.shown().map_or_else(Vec::new, |dashboard| {
                dashboard
                    .tiles
                    .iter()
                    .map(|tile| TileView::build(tile, input, self.charts.get(&ChartKey::of(tile))))
                    .collect()
            })
        })
    }

    /// The Dashboards screen: the tab strip and the content under it. The strip does not
    /// scroll. A screen with no Dashboard has no strip.
    pub(crate) fn render_dashboards(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, AnyElement) {
        let app = self.model.read(cx);
        let (locale, has_dashboard) = (app.locale, app.dashboards.shown().is_some());
        let state = app.dashboards.state().clone();
        match &state {
            FileState::NotValid { path, fault } => {
                let fault = match fault {
                    FileFault::Unreadable(text) => text.clone(),
                    FileFault::Rule(fault) => fault_text(locale, fault),
                };
                let view = cx.entity();
                let buttons = h_flex()
                    .gap(px(8.))
                    .child(
                        Self::button(
                            "dashboards-try-again",
                            locale.tr("dashboards.file.try_again"),
                        )
                        .debug_selector(|| "dashboards-try-again".to_owned())
                        .on_click(act(&view, |this, _, cx| this.dashboards_try_again(cx))),
                    )
                    .child(
                        Self::button(
                            "dashboards-start-empty",
                            locale.tr("dashboards.file.start_empty"),
                        )
                        .debug_selector(|| "dashboards-start-empty".to_owned())
                        .on_click(act(&view, |this, _, cx| {
                            this.model.update(cx, |app, _| app.dashboards.start_empty());
                        })),
                    );
                let content = file_card(locale.tr("dashboards.file.not_valid"), p)
                    .child(caption(path.display().to_string(), p))
                    .child(
                        div()
                            .debug_selector(|| "dashboards-fault".to_owned())
                            .child(fault),
                    )
                    .children(self.store_error(cx).map(|text| {
                        // The rename of "Start with no Dashboard" failed.
                        div().text_color(p.alarm).child(text)
                    }))
                    .child(buttons);
                return (None, page().child(content).into_any_element());
            }
            FileState::Newer { path } => {
                let content = file_card(locale.tr("dashboards.file.newer"), p)
                    .child(caption(path.display().to_string(), p));
                return (None, page().child(content).into_any_element());
            }
            FileState::NoFile | FileState::Loaded => {}
        }

        let mut content = page().children(self.failed_write_row(p, cx));
        if !has_dashboard {
            let empty = card(p)
                .p(px(18.))
                .gap(px(9.))
                .debug_selector(|| "dashboards-empty".to_owned())
                .child(heading(locale.tr("dashboards.empty.title")))
                .child(div().child(locale.tr("dashboards.empty.text")))
                .child(h_flex().child(self.new_dashboard_button(p, window, cx)));
            content = content.child(empty);
            return (None, content.into_any_element());
        }

        let strip = self.dashboards_strip(p, window, cx);
        let line = self.with_input(cx, last_values_line);
        content =
            content.children(line.map(|line| {
                caption(line, p).debug_selector(|| "dashboards-last-values".to_owned())
            }));
        self.read_charts(cx);
        content = content.child(self.dashboard_grid(p, window, cx));
        if self.dashboards.delete_open {
            content = content.child(self.delete_dialog(p, cx));
        }
        if let Some(draft) = self.dashboards.settings.clone() {
            content = content.child(self.tile_settings(&draft, p, window, cx));
        }
        let strip = v_flex().w_full().flex_none().child(strip).children(
            self.dashboards
                .edit
                .then(|| self.edit_toolbar(p, window, cx)),
        );
        (Some(strip.into_any_element()), content.into_any_element())
    }

    fn store_error(&self, cx: &App) -> Option<String> {
        self.model.read(cx).dashboards.error().map(str::to_owned)
    }

    fn dashboards_try_again(&mut self, cx: &mut Context<Self>) {
        self.model.update(cx, |app, _| app.dashboards.try_again());
    }

    /// The line of a failed write. The change stays in memory until a write is good.
    fn failed_write_row(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let error = self.store_error(cx)?;
        let locale = self.model.read(cx).locale;
        let view = cx.entity();
        Some(
            h_flex()
                .min_h(px(40.))
                .px(px(12.))
                .py(px(6.))
                .gap(px(9.))
                .rounded(px(12.))
                .bg(p.alarm_tint)
                .debug_selector(|| "dashboards-write-error".to_owned())
                .child(icon(NcIcon::Alarm, p.alarm).flex_none())
                .child(div().flex_1().min_w_0().child(format!(
                    "{} {error}",
                    locale.tr("dashboards.file.not_stored")
                )))
                .child(
                    Self::small_button(
                        "dashboards-write-again",
                        locale.tr("dashboards.file.try_again"),
                        None,
                    )
                    .on_click(act(&view, |this, _, cx| this.dashboards_try_again(cx))),
                )
                .into_any_element(),
        )
    }

    /// "New Dashboard" with its menu: an empty one, and one row per Loop.
    fn new_dashboard_button(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let app = self.model.read(cx);
        let locale = app.locale;
        let reason = add_reason(app.dashboards.can_add(), locale);
        let loops: Vec<(String, String)> = app
            .state
            .snapshot
            .loops
            .iter()
            .map(|info| (info.id.clone(), info.name.clone()))
            .collect();
        let button = Self::small_button(
            "dashboard-new",
            locale.tr("dashboards.new"),
            Some(NcIcon::Plus),
        )
        .disabled(reason.is_some())
        .tip(reason.clone().unwrap_or_default())
        .on_click(act(&view, |this, window, cx| {
            this.toggle_dashboards_menu(Menu::New, window, cx);
        }));
        let open = self.dashboards.menu == Some(Menu::New) && reason.is_none();
        let menu = open.then(|| {
            let mut rows = vec![MenuRow {
                id: "new-empty".to_owned(),
                label: locale.tr("dashboards.new_menu.empty"),
                icon: None,
                checked: None,
                off: None,
                run: run(&view, |this, window, cx| {
                    this.with_dashboards(cx, DashboardsUi::new_empty);
                    this.focus_grid(window, cx);
                }),
            }];
            for (index, (id, name)) in loops.into_iter().enumerate() {
                rows.push(MenuRow {
                    id: format!("new-loop-{index}"),
                    label: locale.fmt("dashboards.new_menu.from_loop", &[("name", &name)]),
                    icon: None,
                    checked: None,
                    off: None,
                    run: run(&view, move |this, window, cx| {
                        this.dashboard_from_loop(&id, cx);
                        this.focus_grid(window, cx);
                    }),
                });
            }
            menu_list("new-menu", rows, p, window, cx)
        });
        with_menu(button, menu, Self::dismiss(&view)).into_any_element()
    }

    /// Add the Dashboard of the generator for a Loop, and show it.
    pub(crate) fn dashboard_from_loop(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let snapshot = self.model.read(cx).state.snapshot.clone();
        let Some(loop_info) = snapshot.loops.iter().find(|info| info.id == id) else {
            return false;
        };
        self.with_dashboards(cx, |ui, store| {
            ui.new_from_loop(store, loop_info, &snapshot)
        })
    }

    /// The toolbar of Edit mode. It does not scroll.
    fn edit_toolbar(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let tiles = self.stored_tiles(cx);
        let app = self.model.read(cx);
        let locale = app.locale;
        let (selected, count) = (app.dashboards.selected(), app.dashboards.dashboards().len());
        let name = app
            .dashboards
            .shown()
            .map_or_else(String::new, |dashboard| dashboard.name.clone());

        let add_off = add_tile_reason(&tiles, locale);
        let add = Self::small_button(
            "tile-add",
            locale.tr("dashboards.add_tile"),
            Some(NcIcon::Plus),
        )
        .disabled(add_off.is_some())
        .tip(add_off.clone().unwrap_or_default())
        .on_click(act(&view, |this, window, cx| {
            this.toggle_dashboards_menu(Menu::AddTile, window, cx);
        }));
        let add_open = self.dashboards.menu == Some(Menu::AddTile) && add_off.is_none();
        let add_menu = add_open.then(|| {
            let rows = Kind::ALL
                .into_iter()
                .enumerate()
                .map(|(index, kind)| MenuRow {
                    id: format!("add-{index}"),
                    label: kind_name(kind, locale),
                    icon: None,
                    checked: None,
                    off: kind_reason(&tiles, None, kind, locale),
                    run: run(&view, move |this, window, cx| {
                        // The grid takes the focus back when the dialog closes.
                        this.focus_grid(window, cx);
                        this.dashboards.open_new(kind);
                    }),
                });
            menu_list("add-menu", rows.collect(), p, window, cx)
        });

        let command = |id: &str, icon: NcIcon, name: &str, on: bool| {
            let name = locale.tr(name);
            Self::icon_button(id.to_owned(), icon)
                .accessibility_label(name.clone())
                .disabled(!on)
                .tip(name)
        };
        let undo = command(
            "dashboard-undo",
            NcIcon::Undo,
            "dashboards.undo",
            self.dashboards.can_undo(),
        )
        .on_click(act(&view, |this, _, cx| {
            this.with_dashboards(cx, DashboardsUi::undo);
        }));
        let redo = command(
            "dashboard-redo",
            NcIcon::Redo,
            "dashboards.redo",
            self.dashboards.can_redo(),
        )
        .on_click(act(&view, |this, _, cx| {
            this.with_dashboards(cx, DashboardsUi::redo);
        }));

        let menu_button =
            Self::small_button("dashboard-menu", locale.tr("dashboards.menu.title"), None)
                .child(gpui_component::Sizable::with_size(
                    gpui_component::Icon::new(NcIcon::Down),
                    px(16.),
                ))
                .on_click(act(&view, |this, window, cx| {
                    this.dashboards.rename = None;
                    this.toggle_dashboards_menu(Menu::Dashboard, window, cx);
                }));
        let popup = if let Some(text) = self.dashboards.rename.clone() {
            let input = self.input(InputKey::DashboardRename, &text, &name, window, cx);
            if self.focus_input == Some(InputKey::DashboardRename) {
                self.focus_input = None;
                let focus = gpui::Focusable::focus_handle(input.read(cx), cx);
                window.focus(&focus, cx);
            }
            Some(self.rename_popover(
                InputKey::DashboardRename,
                &text,
                name.clone(),
                p,
                window,
                cx,
            ))
        } else if self.dashboards.menu == Some(Menu::Dashboard) {
            let row = |id: &str, key: &str, on: bool, run| MenuRow {
                id: id.to_owned(),
                label: locale.tr(key),
                icon: None,
                checked: None,
                // The first and the last tab have no reason to tell: the row is only off.
                off: (!on).then(String::new),
                run,
            };
            let rows = vec![
                row(
                    "menu-rename",
                    "dashboards.menu.rename",
                    true,
                    run(&view, move |this, _, _| {
                        this.dashboards.menu = None;
                        this.dashboards.rename = Some(name.clone());
                        this.focus_input = Some(InputKey::DashboardRename);
                    }),
                ),
                row(
                    "menu-left",
                    "dashboards.menu.move_left",
                    selected > 0,
                    run(&view, |this, window, cx| {
                        this.dashboards.menu = None;
                        this.with_dashboards(cx, |ui, store| ui.move_tab(store, false));
                        this.focus_grid(window, cx);
                    }),
                ),
                row(
                    "menu-right",
                    "dashboards.menu.move_right",
                    selected + 1 < count,
                    run(&view, |this, window, cx| {
                        this.dashboards.menu = None;
                        this.with_dashboards(cx, |ui, store| ui.move_tab(store, true));
                        this.focus_grid(window, cx);
                    }),
                ),
                row(
                    "menu-delete",
                    "dashboards.menu.delete",
                    true,
                    run(&view, |this, window, cx| {
                        this.focus_grid(window, cx);
                        this.dashboards.menu = None;
                        this.dashboards.delete_open = true;
                    }),
                ),
            ];
            Some(menu_list("dashboard-menu-list", rows, p, window, cx))
        } else {
            None
        };

        h_flex()
            .h(px(46.))
            .w_full()
            .flex_none()
            .px(px(12.))
            .gap(px(9.))
            .bg(p.headerbar)
            .border_b_1()
            .border_color(p.border)
            .debug_selector(|| "edit-toolbar".to_owned())
            .child(with_popover(add, add_menu, Self::dismiss(&view)).flex_none())
            .child(undo)
            .child(redo)
            .child(div().flex_1())
            .child(with_menu(menu_button, popup, Self::dismiss(&view)).flex_none())
            .child(
                Self::small_button("dashboard-done", locale.tr("dashboards.done"), None)
                    .primary()
                    .on_click(act(&view, |this, window, cx| {
                        this.dashboards.end_edit();
                        this.focus_grid(window, cx);
                    })),
            )
            .into_any_element()
    }

    fn dashboards_strip(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app = self.model.read(cx);
        let (locale, selected) = (app.locale, app.dashboards.selected());
        let labels: Vec<String> = app
            .dashboards
            .dashboards()
            .iter()
            .map(|dashboard| dashboard.name.clone())
            .collect();
        let mut end_labels = vec![locale.tr("dashboards.new")];
        let mut end = vec![self.new_dashboard_button(p, window, cx)];
        // "Done" of the toolbar ends the mode.
        if !self.dashboards.edit {
            let view = cx.entity();
            end_labels.push(locale.tr("dashboards.edit"));
            end.push(
                Self::small_button(
                    "dashboard-edit",
                    locale.tr("dashboards.edit"),
                    Some(NcIcon::Pencil),
                )
                .on_click(act(&view, |this, window, cx| {
                    this.with_dashboards(cx, |ui, store| ui.start_edit(store));
                    this.focus_grid(window, cx);
                }))
                .into_any_element(),
            );
        }
        let end_width: f32 = end_labels
            .iter()
            .map(|label| text_width(window, label, 13., FontWeight::BOLD) + STRIP_BUTTON)
            .sum();
        let strip = TabStrip {
            labels,
            selected,
            more: locale.tr("dashboards.more"),
            more_open: self.dashboards.menu == Some(Menu::More),
            end,
            free_width: f32::from(self.size.width) - 36. - end_width,
        };
        let (pick, toggle) = (cx.entity(), cx.entity());
        tab_strip(
            strip,
            move |index, window, cx| {
                pick.update(cx, |this, cx| {
                    // A tab keeps the focus. A row of "More" goes away.
                    if this.dashboards.menu.is_some() {
                        this.focus_grid(window, cx);
                    }
                    this.select_dashboard(index, cx);
                    cx.notify();
                });
            },
            move |window, cx| {
                toggle.update(cx, |this, cx| {
                    this.toggle_dashboards_menu(Menu::More, window, cx);
                    cx.notify();
                });
            },
            p,
            window,
            cx,
        )
        .into_any_element()
    }

    fn select_dashboard(&mut self, index: usize, cx: &mut Context<Self>) {
        self.with_dashboards(cx, |ui, store| ui.select_tab(store, index));
        self.dashboards_scroll.set_offset(Point::default());
    }

    /// Start the read of every chart of the shown Dashboard that is due, one task at a time.
    fn read_charts(&mut self, cx: &mut Context<Self>) {
        let app = self.model.read(cx);
        let (Some(path), Some(dashboard)) = (app.history_path.clone(), app.dashboards.shown())
        else {
            return;
        };
        if self.charts_pending {
            return;
        }
        let now = (now_us() / 1_000_000) as i64;
        let mut keys: Vec<ChartKey> = dashboard
            .tiles
            .iter()
            .filter(|tile| tile.kind == Kind::Chart)
            .map(ChartKey::of)
            .filter(|key| is_due(self.charts.get(key), key.span_min, now))
            .collect();
        keys.sort();
        keys.dedup();
        if keys.is_empty() {
            return;
        }
        self.charts_pending = true;
        self.chart_reads += keys.len();
        let asked = keys.clone();
        let task = cx
            .background_executor()
            .spawn(async move { read(&path, &asked, now) });
        cx.spawn(async move |this, cx| {
            let lines = task.await;
            let _ = this.update(cx, |this, cx| {
                this.charts_pending = false;
                let mut lines = lines.ok().map(Vec::into_iter);
                for key in keys {
                    let runs = lines.as_mut().and_then(Iterator::next);
                    this.charts.entry(key).or_default().take(runs, now);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The count of the lines that this view asked the history store for.
    pub fn chart_reads(&self) -> usize {
        self.chart_reads
    }

    /// Where the drag of a Tile puts it now. `None` while no Tile is dragged.
    fn drag_target(&self, tiles: &[Tile], grid_width: f32) -> Option<Target> {
        let (index, start, now, moves) = match self.drag? {
            Drag::TileMove { index, start, now } => (index, start, now, true),
            Drag::TileResize { index, start, now } => (index, start, now, false),
            _ => return None,
        };
        let tile = tiles.get(index)?;
        let delta = now - start;
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        if dx.abs() + dy.abs() < DRAG_START {
            return None;
        }
        let (columns, rows) = drag_cells(dx, dy, grid_width);
        if moves {
            let place = tile
                .col
                .checked_add_signed(columns)
                .zip(tile.row.checked_add_signed(rows));
            let size = (tile.col_span, tile.row_span);
            Some(Target {
                possible: place
                    .is_some_and(|place| can_place(tiles, Some(index), place, size.0, size.1)),
                // The outline of a place outside the grid stays at the edge.
                place: place.unwrap_or((
                    tile.col.saturating_add_signed(columns),
                    tile.row.saturating_add_signed(rows),
                )),
                size,
            })
        } else {
            Some(Target {
                place: (tile.col, tile.row),
                size: resize(
                    tiles,
                    index,
                    tile.col_span.saturating_add_signed(columns),
                    tile.row_span.saturating_add_signed(rows),
                ),
                possible: true,
            })
        }
    }

    fn drag_tile(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let position = event.position;
        match &mut self.drag {
            Some(Drag::TileMove { now, .. } | Drag::TileResize { now, .. }) => *now = position,
            _ => return,
        }
        // The release was outside the window: the Tile goes back.
        if !event.dragging() {
            self.drag = None;
        }
        cx.notify();
    }

    fn drop_tile(&mut self, event: &MouseUpEvent, grid_width: f32, cx: &mut Context<Self>) {
        let (index, moves) = match &mut self.drag {
            Some(Drag::TileMove { index, now, .. }) => {
                *now = event.position;
                (*index, true)
            }
            Some(Drag::TileResize { index, now, .. }) => {
                *now = event.position;
                (*index, false)
            }
            _ => return,
        };
        let target = self.drag_target(&self.stored_tiles(cx), grid_width);
        self.drag = None;
        cx.notify();
        let Some(target) = target.filter(|target| target.possible) else {
            return;
        };
        self.with_dashboards(cx, |ui, store| {
            if moves {
                ui.move_tile(store, index, target.place)
            } else {
                ui.resize_tile(store, index, target.size.0, target.size.1)
            }
        });
    }

    /// The keys of the grid (`docs/ui/screens/dashboards.md`, "Interactions").
    fn grid_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // A drag holds the index of its Tile, so no key changes the list. Escape goes to the
        // shell and puts the Tile back.
        if self.drags_tile() {
            return;
        }
        let keys = &event.keystroke;
        let (modifiers, edit) = (keys.modifiers, self.dashboards.edit);
        let arrow = match keys.key.as_str() {
            "left" => Some(Arrow::Left),
            "right" => Some(Arrow::Right),
            "up" => Some(Arrow::Up),
            "down" => Some(Arrow::Down),
            _ => None,
        };
        let tiles = self.stored_tiles(cx);
        let selected = self
            .dashboards
            .selected
            .filter(|index| *index < tiles.len());
        if let Some(arrow) = arrow {
            if !modifiers.modified() {
                self.dashboards.selected = neighbor(&tiles, selected, arrow);
            } else if let (true, Some(index)) = (edit, selected) {
                if modifiers == gpui::Modifiers::alt() {
                    if let Some(place) = key_move(&tiles, index, arrow) {
                        self.with_dashboards(cx, |ui, store| ui.move_tile(store, index, place));
                    }
                } else if modifiers == gpui::Modifiers::shift() {
                    let (columns, rows) = (tiles[index].col_span, tiles[index].row_span);
                    let (columns, rows) = match arrow {
                        Arrow::Left => (columns - 1, rows),
                        Arrow::Right => (columns + 1, rows),
                        Arrow::Up => (columns, rows - 1),
                        Arrow::Down => (columns, rows + 1),
                    };
                    self.with_dashboards(cx, |ui, store| {
                        ui.resize_tile(store, index, columns, rows)
                    });
                } else {
                    return;
                }
            } else {
                return;
            }
        } else {
            match keys.key.as_str() {
                "enter" if !modifiers.modified() => {
                    let Some(index) = selected else {
                        return;
                    };
                    if edit {
                        self.with_dashboards(cx, |ui, store| ui.open_settings(store, index));
                    } else if tiles[index].kind.has_sensor() {
                        self.open_history_for(&tiles[index].sensor, cx);
                    }
                }
                "delete" if edit && !modifiers.modified() => {
                    if let Some(index) = selected {
                        self.with_dashboards(cx, |ui, store| ui.remove_tile(store, index));
                    }
                }
                "insert" if edit && !modifiers.modified() => {
                    let locale = self.model.read(cx).locale;
                    if add_tile_reason(&tiles, locale).is_none() {
                        self.dashboards.menu = Some(Menu::AddTile);
                    }
                }
                "z" if edit && modifiers.control && !modifiers.alt && !modifiers.platform => {
                    if modifiers.shift {
                        self.with_dashboards(cx, DashboardsUi::redo);
                    } else {
                        self.with_dashboards(cx, DashboardsUi::undo);
                    }
                }
                _ => return,
            }
        }
        self.grid_ring = true;
        self.show_selected(cx);
        cx.stop_propagation();
        cx.notify();
    }

    /// Scroll the grid so that the selected Tile shows.
    fn show_selected(&mut self, cx: &App) {
        let tiles = self.stored_tiles(cx);
        let Some(tile) = self.dashboards.selected.and_then(|index| tiles.get(index)) else {
            return;
        };
        let (_, y, _, height) = cell_bounds(
            (tile.col, tile.row),
            tile.col_span,
            tile.row_span,
            self.grid_width(),
        );
        let (view, offset) = (
            self.dashboards_scroll.bounds(),
            self.dashboards_scroll.offset(),
        );
        let top = f32::from(self.grid_bounds.get().top() - view.top() - offset.y) + y;
        let next = scroll_offset(
            top,
            top + height,
            -f32::from(offset.y),
            f32::from(view.size.height),
        );
        self.dashboards_scroll
            .set_offset(point(offset.x, px(-next)));
    }

    fn dashboard_grid(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = self.model.read(cx).locale;
        let view = cx.entity();
        let edit = self.dashboards.edit;
        let tiles = self.dashboard_tiles(cx);
        if tiles.is_empty() && !edit {
            return v_flex()
                .items_center()
                .gap(px(9.))
                .pt(px(48.))
                .debug_selector(|| "dashboard-no-tile".to_owned())
                .child(heading(locale.tr("dashboards.empty.no_tile")))
                .child(
                    Self::small_button(
                        "tile-add-empty",
                        locale.tr("dashboards.add_tile"),
                        Some(NcIcon::Plus),
                    )
                    .on_click(act(&view, |this, window, cx| {
                        this.with_dashboards(cx, |ui, store| ui.start_edit(store));
                        this.dashboards.menu = Some(Menu::AddTile);
                        this.focus_grid(window, cx);
                    })),
                )
                .into_any_element();
        }
        let width = self.grid_width();
        let stored = self.stored_tiles(cx);
        let rows = if edit {
            edit_rows(&stored)
        } else {
            used_rows(&stored)
        };
        let focus = self.grid_focus(cx);
        // Tab and a press of the mouse give the focus without `focus_grid`.
        let focused = focus.is_focused(window);
        if focused && !self.grid_focused {
            self.grid_ring = window.last_input_was_keyboard();
        }
        self.grid_focused = focused;
        let shows_ring = focused && self.grid_ring;
        let bounds = self.grid_bounds.clone();
        let mut grid = div()
            .id("dashboard-grid")
            .debug_selector(|| "dashboard-grid".to_owned())
            .role(gpui::Role::ListBox)
            .aria_label(self.grid_text(&tiles, cx))
            .relative()
            .w_full()
            .h(px(rows_height(rows)))
            .track_focus(&focus)
            .on_key_down(cx.listener(Self::grid_key))
            .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.grid_ring = false;
                cx.notify();
            }))
            .child(
                canvas(
                    move |area, _, _| bounds.set(area),
                    move |_, _, window, _| {
                        if !edit {
                            return;
                        }
                        // The window gets the moves: the pointer can leave the grid.
                        let moved = view.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase.bubble() {
                                moved.update(cx, |this, cx| this.drag_tile(event, cx));
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase.bubble() && event.button == MouseButton::Left {
                                view.update(cx, |this, cx| this.drop_tile(event, width, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            );
        if edit {
            grid = grid.child(cell_outlines(free_cells(&stored, rows), width, p));
        }
        // With no selected Tile the ring shows that the grid has the focus.
        if self.dashboards.selected.is_none() && shows_ring {
            grid = grid.child(focus_ring(12., p.accent_bg));
        }
        let target = self.drag_target(&stored, width);
        // The Tile that moves draws over the others.
        let mut order: Vec<usize> = (0..tiles.len()).collect();
        if let Some(Drag::TileMove { index, .. }) = self.drag {
            order.retain(|other| *other != index);
            order.push(index);
        }
        for index in order.into_iter().filter(|index| *index < tiles.len()) {
            // In Edit mode the ring marks the Tile that the commands change.
            let ring = self.dashboards.selected == Some(index) && (edit || shows_ring);
            grid = grid.child(self.tile_element(index, &tiles[index], width, ring, p, window, cx));
        }
        if let Some(target) = target {
            grid = grid.child(target_outline(&target, width, p));
        }
        if let Some(index) = self.dashboards.selected.filter(|_| edit)
            && let Some(tile) = tiles.get(index)
        {
            grid = grid.child(self.resize_handle(index, tile, width, p, cx));
        }
        grid.into_any_element()
    }

    /// How far the drag moved a Tile from its place.
    fn drag_offset(&self, index: usize) -> Point<Pixels> {
        match self.drag {
            Some(Drag::TileMove {
                index: moved,
                start,
                now,
            }) if moved == index => {
                let delta = now - start;
                if f32::from(delta.x).abs() + f32::from(delta.y).abs() < DRAG_START {
                    Point::default()
                } else {
                    delta
                }
            }
            _ => Point::default(),
        }
    }

    fn resize_handle(
        &self,
        index: usize,
        tile: &TileView,
        grid_width: f32,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (left, top, width, height) = cell_bounds(
            (tile.col, tile.row),
            tile.col_span,
            tile.row_span,
            grid_width,
        );
        let offset = self.drag_offset(index);
        div()
            .id("tile-handle")
            .debug_selector(|| "tile-handle".to_owned())
            .absolute()
            .left(px(left + width - 4.) + offset.x)
            .top(px(top + height - 4.) + offset.y)
            .size(px(HANDLE))
            .rounded(px(3.))
            .bg(p.accent_bg)
            .occlude()
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.focus_grid(window, cx);
                    this.drag = Some(Drag::TileResize {
                        index,
                        start: event.position,
                        now: event.position,
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// A press on a Tile in Edit mode: it selects the Tile and starts a drag. A double click
    /// opens the Tile settings.
    fn press_tile(
        &mut self,
        index: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_grid(window, cx);
        self.dashboards.selected = Some(index);
        if event.click_count >= 2 {
            self.drag = None;
            self.with_dashboards(cx, |ui, store| ui.open_settings(store, index));
        } else {
            self.drag = Some(Drag::TileMove {
                index,
                start: event.position,
                now: event.position,
            });
        }
        cx.stop_propagation();
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn tile_element(
        &self,
        index: usize,
        tile: &TileView,
        grid_width: f32,
        ring: bool,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (left, top, width, height) = cell_bounds(
            (tile.col, tile.row),
            tile.col_span,
            tile.row_span,
            grid_width,
        );
        let edit = self.dashboards.edit;
        let offset = self.drag_offset(index);
        let name = tile_name(tile);
        let selector = name.clone();
        let ground = if tile.colors.ground == TileColor::Transparent {
            v_flex()
        } else {
            card(p).bg(color(tile.colors.ground, p))
        };
        ground
            .id(SharedString::from(name))
            .debug_selector(move || selector)
            .role(gpui::Role::ListBoxOption)
            .aria_label(tile.accessible.clone())
            .aria_selected(self.dashboards.selected == Some(index))
            // The grid keeps the focus: a screen reader reads the selected Tile.
            .when(self.dashboards.selected == Some(index), |element| {
                element.aria_active_descendant()
            })
            .absolute()
            .left(px(left) + offset.x)
            .top(px(top) + offset.y)
            .w(px(width))
            .h(px(height))
            .px(px(TILE_PADDING_X))
            .py(px(TILE_PADDING_Y))
            .whitespace_nowrap()
            .when(self.drag.is_none(), |element| {
                element.tip(tile.tooltip.join("\n"))
            })
            .when(edit, |element| {
                element.cursor(CursorStyle::OpenHand).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.press_tile(index, event, window, cx);
                    }),
                )
            })
            .when(!edit && tile.kind.has_sensor(), |element| {
                let sensor = tile.sensor.clone();
                element
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_history_for(&sensor, cx);
                    }))
            })
            .child(tile_body(
                tile,
                (width - 2. * TILE_PADDING_X, height - 2. * TILE_PADDING_Y),
                p,
                window,
            ))
            .when(ring, |element| element.child(focus_ring(12., p.accent_bg)))
    }

    /// The question of "Delete Dashboard".
    fn delete_dialog(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let app = self.model.read(cx);
        let locale = app.locale;
        let (name, count) = app.dashboards.shown().map_or_else(
            || (String::new(), 0),
            |dashboard| (dashboard.name.clone(), dashboard.tiles.len()),
        );
        let text = delete_question(locale, &name, count);
        let cancel = Self::button("dashboard-delete-cancel", locale.tr("dashboards.cancel"))
            .debug_selector(|| "dashboard-delete-cancel".to_owned())
            .on_click(act(&view, |this, window, cx| {
                this.dashboards.delete_open = false;
                this.focus_grid(window, cx);
            }));
        let delete = Self::button("dashboard-delete", locale.tr("dashboards.menu.delete"))
            .debug_selector(|| "dashboard-delete".to_owned())
            .danger()
            .on_click(act(&view, |this, window, cx| {
                this.with_dashboards(cx, DashboardsUi::delete_dashboard);
                this.focus_grid(window, cx);
            }));
        modal(
            locale.tr("dashboards.menu.delete"),
            text,
            Vec::new(),
            vec![cancel.into_any_element(), delete.into_any_element()],
            p,
        )
        .into_any_element()
    }

    /// Give the shown Dashboard the typed name, and close the popover. Enter gives the focus
    /// back to the grid.
    pub(crate) fn rename_dashboard(
        &mut self,
        enter: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(name) = self.dashboards.rename.take() {
            self.with_dashboards(cx, |ui, store| ui.rename_dashboard(store, &name));
            if enter {
                self.focus_grid(window, cx);
            }
        }
    }

    /// Change the draft of the Tile settings.
    fn change_draft(&mut self, f: impl FnOnce(&mut TileDraft)) {
        if let Some(draft) = self.dashboards.settings.as_mut() {
            f(draft);
        }
    }

    /// The text of an input of the Tile settings changed.
    pub(crate) fn on_tile_input(
        &mut self,
        key: &InputKey,
        value: String,
        state: &Entity<gpui_component::input::InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let limit = match key {
            InputKey::TileTitle => crate::dashboards::MAX_NAME_CHARS,
            InputKey::TileText => crate::dashboards::MAX_TEXT_CHARS,
            _ => usize::MAX,
        };
        let text = crate::screens::dashboards::cut(&value, limit);
        if text != value {
            let text = text.clone();
            state.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        // The draft holds a number with a point. The input shows the separator of the language.
        let number = text.replace(',', ".");
        self.change_draft(|draft| match key {
            InputKey::TileTitle => draft.tile.title = text,
            // The input is one line: it shows a line break of a stored text as a space.
            InputKey::TileText if draft.tile.text.replace('\n', " ") != text => {
                draft.tile.text = text;
            }
            InputKey::TileMinimum if draft.min != number => draft.set_min(number),
            InputKey::TileMaximum if draft.max != number => draft.set_max(number),
            InputKey::TileWarning => draft.warning.value = number,
            InputKey::TileAlarm => draft.alarm.value = number,
            _ => {}
        });
        cx.notify();
    }

    /// The Tile settings: a dialog of 480 px over the scrim.
    fn tile_settings(
        &mut self,
        draft: &TileDraft,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = self.model.read(cx).locale;
        let view = cx.entity();
        let tiles = self.stored_tiles(cx);
        let kind = draft.tile.kind;
        let label = |key: &str| locale.tr(&format!("dashboards.settings.{key}"));
        let (sensor_name, unit) = self.with_input(cx, |input| {
            let info = input.state.snapshot.sensors.get(&draft.tile.sensor);
            (
                info.map(|info| info.name.clone()),
                info.map_or_else(String::new, |info| unit_text(&info.unit).to_owned()),
            )
        });

        let kinds: Vec<Choice> = Kind::ALL
            .into_iter()
            .enumerate()
            .map(|(index, other)| (index.to_string(), kind_name(other, locale), other == kind))
            .collect();
        let off = Kind::ALL
            .into_iter()
            .enumerate()
            .find_map(|(index, other)| {
                Some((
                    index.to_string(),
                    kind_reason(&tiles, draft.stored_kind, other, locale)?,
                ))
            });
        let pick: Pick = Rc::new(|this, id, _, _| {
            let picked = id
                .parse()
                .ok()
                .and_then(|index: usize| Kind::ALL.get(index));
            if let Some(kind) = picked {
                this.change_draft(|draft| draft.tile.kind = *kind);
            }
        });
        let kind_field = self.select_field_off(
            "tile-kind",
            &kind_name(kind, locale),
            kinds,
            true,
            false,
            p.track,
            pick,
            off,
            p,
            cx,
        );
        let mut fields = vec![field_row("kind", label("kind"), kind_field)];

        if kind.has_sensor() {
            let picker = self.tile_sensor_field(draft, sensor_name.clone(), p, window, cx);
            fields.push(field_row("sensor", label("sensor"), picker));

            // The dim text of the title is the name of the sensor, also after a new pick.
            let hint = sensor_name.unwrap_or_else(|| draft.tile.sensor.clone());
            let title = self.input(InputKey::TileTitle, &draft.tile.title, &hint, window, cx);
            if self.tile_hint.as_deref() != Some(hint.as_str()) {
                self.tile_hint = Some(hint.clone());
                title.update(cx, |input, cx| input.set_placeholder(hint, window, cx));
            }
            let title = Self::field_input(&title, None, false, p).into_any_element();
            fields.push(field_row("title", label("own_title"), title));

            let decimals = (0..=MAX_DECIMALS)
                .map(|count| {
                    (
                        count.to_string(),
                        count.to_string(),
                        count == draft.tile.decimals,
                    )
                })
                .collect();
            let pick: Pick = Rc::new(|this, id, _, _| {
                if let Ok(decimals) = id.parse() {
                    this.change_draft(|draft| draft.set_decimals(decimals));
                }
            });
            let decimals = self.select_field(
                "tile-decimals",
                &draft.tile.decimals.to_string(),
                decimals,
                true,
                false,
                p.track,
                pick,
                p,
                cx,
            );
            fields.push(field_row("decimals", label("decimals"), decimals));
        }
        let unit_suffix = (!unit.is_empty()).then(|| SharedString::from(unit.clone()));
        if kind.has_range() {
            for (key, name, text) in [
                (InputKey::TileMinimum, "minimum", &draft.min),
                (InputKey::TileMaximum, "maximum", &draft.max),
            ] {
                let text = with_separator(locale, text);
                let input = self.input(key, &text, "", window, cx);
                let input = Self::field_input(&input, unit_suffix.clone(), false, p);
                fields.push(field_row(name, label(name), input.into_any_element()));
            }
        }
        if kind == Kind::Chart {
            let now = draft.tile.span_min;
            let spans = SPANS
                .iter()
                .map(|span| (span.to_string(), span_text(locale, *span), *span == now))
                .collect();
            let pick: Pick = Rc::new(|this, id, _, _| {
                if let Ok(span) = id.parse() {
                    this.change_draft(|draft| draft.tile.span_min = span);
                }
            });
            let shown = span_text(locale, now);
            let span = self.select_field(
                "tile-span",
                &shown,
                spans,
                true,
                false,
                p.track,
                pick,
                p,
                cx,
            );
            fields.push(field_row("span", label("span"), span));
        }
        if kind.has_sensor() {
            let warning = self.limit_field(false, &draft.warning, &unit, p, window, cx);
            fields.push(field_row("warning", label("warning"), warning));
            let alarm = self.limit_field(true, &draft.alarm, &unit, p, window, cx);
            fields.push(field_row("alarm", label("alarm"), alarm));
        } else {
            let text = draft.tile.text.replace('\n', " ");
            let input = self.input(InputKey::TileText, &text, "", window, cx);
            let input = Self::field_input(&input, None, false, p).into_any_element();
            fields.push(field_row("text", label("text"), input));

            let name = |style| match style {
                TextKind::Heading => label("heading"),
                TextKind::Note => label("note"),
            };
            let styles = [("heading", TextKind::Heading), ("note", TextKind::Note)]
                .map(|(id, style)| (id.to_owned(), name(style), style == draft.tile.style))
                .to_vec();
            let pick: Pick = Rc::new(|this, id, _, _| {
                let style = if id == "heading" {
                    TextKind::Heading
                } else {
                    TextKind::Note
                };
                this.change_draft(|draft| draft.tile.style = style);
            });
            let shown = name(draft.tile.style);
            let style = self.select_field(
                "tile-style",
                &shown,
                styles,
                true,
                false,
                p.track,
                pick,
                p,
                cx,
            );
            fields.push(field_row("style", label("style"), style));
        }

        let off = draft.result(&tiles).err();
        let cancel = Self::button("tile-cancel", locale.tr("dashboards.cancel"))
            .debug_selector(|| "tile-cancel".to_owned())
            .on_click(act(&view, |this, window, cx| {
                this.dashboards.close_dialog();
                this.open_picker = None;
                this.focus_grid(window, cx);
            }));
        let save = Self::button("tile-save", label("save"))
            .debug_selector(|| "tile-save".to_owned())
            .primary()
            .disabled(off.is_some())
            .on_click(act(&view, |this, window, cx| {
                this.with_dashboards(cx, DashboardsUi::save_settings);
                this.focus_grid(window, cx);
                this.show_selected(cx);
            }));
        let remove = draft.index.is_some().then(|| {
            Self::button("tile-remove", label("remove"))
                .debug_selector(|| "tile-remove".to_owned())
                .on_click(act(&view, |this, window, cx| {
                    this.with_dashboards(cx, DashboardsUi::remove_in_settings);
                    this.focus_grid(window, cx);
                }))
        });
        let dialog = v_flex()
            .w(px(480.))
            .p(px(18.))
            .gap(px(8.))
            .rounded(px(15.))
            .bg(p.card)
            .shadow(pop_shadow(p))
            .debug_selector(|| "tile-settings".to_owned())
            .child(
                div()
                    .text_size(px(18.))
                    .line_height(px(24.))
                    .pb(px(4.))
                    .font_weight(FontWeight::BOLD)
                    .child(label("title")),
            )
            .children(fields)
            .when(kind.has_sensor(), |dialog| {
                dialog.child(
                    caption(label("limit_note"), p).debug_selector(|| "tile-limit-note".to_owned()),
                )
            })
            .children(off.map(|off| {
                caption(off.text(locale), p)
                    .text_color(p.fg)
                    .debug_selector(|| "tile-save-reason".to_owned())
            }))
            .child(
                h_flex()
                    .pt(px(6.))
                    .gap(px(6.))
                    .children(remove)
                    .child(div().flex_1())
                    .child(cancel)
                    .child(save),
            );
        over_scrim(dialog, p).into_any_element()
    }

    /// The sensor picker of the Tile settings.
    fn tile_sensor_field(
        &mut self,
        draft: &TileDraft,
        name: Option<String>,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = self.model.read(cx).locale;
        let view = cx.entity();
        let sensor = draft.tile.sensor.clone();
        let open = self.open_picker.as_deref() == Some(TILE_SENSOR);
        let value = self.with_input(cx, |input| {
            let info = input.state.snapshot.sensors.get(&sensor)?;
            let sample = input.state.sensors.as_ref()?;
            let value = sample.sensor_value(&sensor);
            Some(optional_value(input.locale, value, &info.unit))
        });
        let text = match name {
            Some(name) => name,
            None if sensor.is_empty() => locale.tr("sensors.editor.choose"),
            // A sensor that no longer exists: its id names it.
            None => sensor.clone(),
        };
        let picker = open.then(|| {
            let rows = self.picker_rows(Some(Some(sensor.clone())), None, cx);
            let pick: Pick = Rc::new(|this, id, _, cx| {
                let unit = {
                    let sensors = &this.model.read(cx).state.snapshot.sensors;
                    sensors
                        .get(&id)
                        .map_or_else(String::new, |info| info.unit.clone())
                };
                this.change_draft(|draft| draft.pick_sensor(&id, &unit));
                this.open_picker = None;
                cx.notify();
            });
            self.picker_list(TILE_SENSOR, rows, pick, p, window, cx)
        });
        let trigger = select_trigger(
            TILE_SENSOR,
            text,
            value.map(SharedString::from),
            false,
            true,
            p.track,
            window,
            cx,
        )
        .debug_selector(|| TILE_SENSOR.to_owned());
        let trigger = Self::opens_picker(trigger, &view, TILE_SENSOR, open, |this| {
            this.open_picker = match this.open_picker.as_deref() {
                Some(TILE_SENSOR) => None,
                _ => Some(TILE_SENSOR.to_owned()),
            };
        });
        with_popover(trigger, picker, Self::dismiss(&view))
            .w_full()
            .into_any_element()
    }

    /// One Tile limit: its switch, its direction and its value.
    fn limit_field(
        &mut self,
        is_alarm: bool,
        limit: &LimitDraft,
        unit: &str,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = self.model.read(cx).locale;
        let view = cx.entity();
        fn of(draft: &mut TileDraft, is_alarm: bool) -> &mut LimitDraft {
            if is_alarm {
                &mut draft.alarm
            } else {
                &mut draft.warning
            }
        }
        let (name, key) = if is_alarm {
            ("alarm", InputKey::TileAlarm)
        } else {
            ("warning", InputKey::TileWarning)
        };
        let text = |direction| match direction {
            Direction::Above => locale.tr("dashboards.settings.above"),
            Direction::Below => locale.tr("dashboards.settings.below"),
        };
        let choices = [("above", Direction::Above), ("below", Direction::Below)]
            .map(|(id, direction)| (id.to_owned(), text(direction), direction == limit.direction))
            .to_vec();
        let pick: Pick = Rc::new(move |this, id, _, _| {
            let direction = if id == "above" {
                Direction::Above
            } else {
                Direction::Below
            };
            this.change_draft(|draft| of(draft, is_alarm).direction = direction);
        });
        let direction = self.select_field(
            &format!("tile-{name}-direction"),
            &text(limit.direction),
            choices,
            limit.on,
            false,
            p.track,
            pick,
            p,
            cx,
        );
        let value = with_separator(locale, &limit.value);
        let input = self.input(key, &value, "", window, cx);
        let input = Self::mode_input(
            &input,
            unit,
            if limit.on {
                crate::screens::controls::FieldMode::Editable
            } else {
                crate::screens::controls::FieldMode::Off
            },
            false,
            false,
            p,
        );
        let direction_width = [Direction::Above, Direction::Below]
            .map(|direction| text_width(window, &text(direction), 14., FontWeight::NORMAL))
            .into_iter()
            .fold(DIRECTION_WIDTH, |widest, width| {
                widest.max(width.ceil() + SELECT_ROOM)
            });
        let selector = format!("tile-{name}-switch");
        let value_selector = format!("tile-{name}-value");
        h_flex()
            .w_full()
            .gap(px(9.))
            .child(
                div().flex_none().debug_selector(move || selector).child(
                    Switch::new(SharedString::from(format!("tile-{name}-on")))
                        .checked(limit.on)
                        .on_click(move |on, _, cx| {
                            let on = *on;
                            view.update(cx, |this, cx| {
                                this.change_draft(|draft| of(draft, is_alarm).on = on);
                                cx.notify();
                            });
                        }),
                ),
            )
            .child(div().w(px(direction_width)).flex_none().child(direction))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .debug_selector(move || value_selector)
                    .child(input),
            )
            .into_any_element()
    }
}

/// A number text with a decimal point, in the form of the language.
fn with_separator(locale: Locale, text: &str) -> String {
    if locale.decimal(0.5, 1).contains(',') {
        text.replace('.', ",")
    } else {
        text.to_owned()
    }
}

/// A row of the Tile settings: the label and its control.
fn field_row(name: &'static str, label: String, control: AnyElement) -> Div {
    h_flex()
        .w_full()
        .min_h(px(34.))
        .debug_selector(move || format!("tile-field-{name}"))
        .child(div().w(px(137.)).flex_none().child(label))
        .child(div().flex_1().min_w_0().child(control))
}

/// The outlines of the free cells, as one element. It paints only the cells in the view.
fn cell_outlines(cells: Vec<Place>, grid_width: f32, p: &Palette) -> impl IntoElement {
    let border = p.border;
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            let view = window.content_mask().bounds;
            for cell in cells {
                let (left, top, width, height) = cell_bounds(cell, 1, 1, grid_width);
                let bounds = Bounds::new(
                    area.origin + point(px(left), px(top)),
                    size(px(width), px(height)),
                );
                if view.intersects(&bounds) {
                    window.paint_quad(quad(
                        bounds,
                        px(6.),
                        gpui::transparent_black(),
                        px(1.),
                        border,
                        BorderStyle::Solid,
                    ));
                }
            }
        },
    )
    .absolute()
    .size_full()
}

/// The outline of the cells where a drag puts the Tile: solid in the accent color, or dashed
/// when the place is not possible.
fn target_outline(target: &Target, grid_width: f32, p: &Palette) -> Div {
    let (left, top, width, height) =
        cell_bounds(target.place, target.size.0, target.size.1, grid_width);
    let outline = div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(width))
        .h(px(height))
        .rounded(px(12.))
        .border_2();
    if target.possible {
        outline
            .border_color(p.accent)
            .debug_selector(|| "drag-target".to_owned())
    } else {
        outline
            .border_dashed()
            .border_color(p.border_strong)
            .debug_selector(|| "drag-target-dashed".to_owned())
    }
}

/// The debug name of a Tile: its place identifies it.
fn tile_name(tile: &TileView) -> String {
    format!("tile-{}-{}", tile.col, tile.row)
}

/// The card of a file that the app does not show.
fn file_card(title: String, p: &Palette) -> Div {
    card(p)
        .p(px(18.))
        .gap(px(9.))
        .debug_selector(|| "dashboards-file".to_owned())
        .child(
            h_flex()
                .gap(px(9.))
                .child(icon(NcIcon::Warn, p.warning).flex_none())
                .child(heading(title)),
        )
}

/// The number of a Tile, in the size at which it fits.
struct Number {
    text: String,
    unit: String,
    size: f32,
    line: f32,
    weight: FontWeight,
    /// The size of the unit.
    unit_size: f32,
    /// The unit has no room after the number.
    below: bool,
    color: Hsla,
    unit_color: Hsla,
    name: String,
}

impl Number {
    fn fit(tile: &TileView, inside: f32, diameter: f32, p: &Palette, window: &Window) -> Self {
        let (size, line, weight) = match tile.style {
            NumberStyle::Value => (16., 22., FontWeight::BOLD),
            NumberStyle::Numeral => (28., 32., FontWeight::EXTRA_BOLD),
        };
        let unit_width = if tile.unit.is_empty() {
            0.
        } else {
            UNIT_GAP + text_width(window, &tile.unit, 12., FontWeight::NORMAL)
        };
        let alone = match tile.kind {
            Kind::Gauge => true,
            Kind::Value => tile.style == NumberStyle::Numeral,
            _ => false,
        };
        let width = |text: &str| text_width(window, text, size, weight);
        let (text, factor) = match tile.value {
            Some(value) => fit_number(
                tile.locale,
                value,
                tile.decimals,
                free_width(tile.kind, inside, diameter),
                |text| width(text) + if alone { 0. } else { unit_width },
            ),
            None => (tile.number.clone(), 1.),
        };
        let below = tile.kind == Kind::Gauge || (alone && width(&text) + unit_width > inside);
        Self {
            below: below && !tile.unit.is_empty(),
            text,
            unit: tile.unit.clone(),
            size: size * factor,
            line,
            weight,
            unit_size: if alone { 12. } else { 12. * factor },
            color: color(tile.colors.number, p),
            unit_color: color(tile.colors.text, p),
            name: format!("{}-value", tile_name(tile)),
        }
    }

    fn element(self) -> Div {
        let name = self.name;
        let number = div()
            .flex_none()
            .debug_selector(move || name)
            .text_size(px(self.size))
            .line_height(px(self.line))
            .font_weight(self.weight)
            .text_color(self.color)
            .child(self.text);
        let unit = (!self.unit.is_empty()).then(|| {
            div()
                .flex_none()
                .text_size(px(self.unit_size))
                .line_height(px(16.))
                // This puts the unit on the baseline of the number.
                .when(!self.below, |unit| unit.pb(px(2.)))
                .text_color(self.unit_color)
                .child(self.unit)
        });
        let row = if self.below {
            v_flex()
        } else {
            h_flex().items_end().gap(px(UNIT_GAP))
        };
        row.flex_none()
            .whitespace_nowrap()
            .child(number)
            .children(unit)
    }
}

/// The title line of a Tile, with its icon.
fn title_line(tile: &TileView, p: &Palette) -> Div {
    let ink = color(tile.colors.text, p);
    let mark = tile.icon.map(|mark| {
        let (name, color, selector) = match mark {
            TileIcon::Warning => (NcIcon::Warn, p.warning, "warning"),
            TileIcon::Alarm => (NcIcon::Alarm, p.alarm, "alarm"),
            TileIcon::Missing => (NcIcon::Off, p.fg_dim, "missing"),
        };
        let selector = format!("{}-{selector}", tile_name(tile));
        div()
            .flex_none()
            .debug_selector(move || selector)
            .child(small_icon(name, color))
    });
    let selector = format!("{}-title", tile_name(tile));
    h_flex()
        .h(px(16.))
        .min_w_0()
        .flex_none()
        .gap(px(4.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(ink)
        .children(mark)
        .children(tile.title.clone().map(|title| {
            div()
                .min_w_0()
                .truncate()
                .debug_selector(move || selector)
                .child(title)
        }))
}

/// A text of 12 px on one line. It gets smaller when it has no room, so it is never cut.
fn fitting_text(text: &str, line: f32, width: f32, window: &Window) -> Div {
    let factor = fit_factor(text_width(window, text, 12., FontWeight::NORMAL), width);
    div()
        .flex_none()
        .whitespace_nowrap()
        .text_size(px(12. * factor))
        .line_height(px(line))
        .child(text.to_owned())
}

/// The caption of a limit state: the last 16 px of the Tile. It never cuts the limit.
fn limit_caption(tile: &TileView, width: f32, p: &Palette, window: &Window) -> Option<Div> {
    let selector = format!("{}-caption", tile_name(tile));
    let words = tile.caption.as_deref()?;
    let fits = fit_factor(text_width(window, words, 12., FontWeight::NORMAL), width) == 1.;
    let text = tile.caption_sign.as_deref().filter(|_| !fits);
    let caption = fitting_text(text.unwrap_or(words), 16., width, window)
        .debug_selector(move || selector)
        .text_color(color(tile.colors.text, p));
    Some(
        h_flex()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .whitespace_nowrap()
            .when(tile.kind == Kind::Gauge, |line| line.justify_center())
            .child(caption),
    )
}

/// The content of a Tile in its inside of `width` x `height` px.
fn tile_body(
    tile: &TileView,
    (width, height): (f32, f32),
    p: &Palette,
    window: &mut Window,
) -> AnyElement {
    let body = v_flex().relative().size_full().min_w_0();
    if let Some((style, text)) = &tile.text {
        return match style {
            TextKind::Heading => body
                .justify_end()
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .debug_selector({
                            let name = format!("{}-text", tile_name(tile));
                            move || name
                        })
                        .font_weight(FontWeight::BOLD)
                        // A heading is one line.
                        .child(text.replace('\n', " ")),
                )
                .into_any_element(),
            TextKind::Note => body
                .child(
                    div()
                        .w_full()
                        .debug_selector({
                            let name = format!("{}-text", tile_name(tile));
                            move || name
                        })
                        .whitespace_normal()
                        .line_clamp((height / 20.) as usize)
                        .text_ellipsis()
                        .child(text.clone()),
                )
                .into_any_element(),
        };
    }
    if let Some((text, id)) = &tile.not_found {
        let selector = format!("{}-not-found", tile_name(tile));
        return body
            .children(tile.title.is_some().then(|| title_line(tile, p)))
            .child(
                h_flex()
                    .child(fitting_text(text, 14., width, window).debug_selector(move || selector)),
            )
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_size(px(12.))
                    .line_height(px(14.))
                    .font_family(MONO)
                    .text_color(p.fg_dim)
                    .child(id.clone()),
            )
            .into_any_element();
    }
    let diameter = ring_diameter(width, height);
    let number = Number::fit(tile, width, diameter, p, window).element();
    let title = title_line(tile, p);
    let caption = limit_caption(tile, width, p, window);
    match tile.kind {
        Kind::Gauge => {
            let ring = ring_width(diameter);
            body.child(title)
                .child(
                    div()
                        .absolute()
                        .left(px((width - diameter) / 2.))
                        .top(px(20. + (height - 20. - diameter) / 2.))
                        .size(px(diameter))
                        .child(ring_gauge(
                            tile.fraction,
                            diameter,
                            ring,
                            color(tile.colors.filled, p),
                            color(tile.colors.track, p),
                        ))
                        .child(
                            v_flex()
                                .absolute()
                                .inset_0()
                                .items_center()
                                .justify_center()
                                .child(number.items_center()),
                        ),
                )
                .children(caption)
        }
        Kind::Chart => {
            let header = h_flex()
                .h(px(CHART_HEADER))
                .flex_none()
                .gap(px(9.))
                .child(title.flex_1())
                .child(number);
            body.child(header)
                .children(
                    tile.plot
                        .is_some()
                        .then(|| plot(tile, height - CHART_HEADER, p)),
                )
                .children(caption)
        }
        Kind::Bar => {
            let (gap, thick) = if tile.row_span >= 2 {
                (6., 8.)
            } else {
                (2., 4.)
            };
            body.child(title)
                .child(number)
                .child(bar(tile, thick, p).mt(px(gap)))
                .children(caption)
        }
        Kind::Value | Kind::Text => {
            let body = body.child(title);
            if tile.style == NumberStyle::Numeral {
                let below = if tile.caption.is_some() { 16. } else { 0. };
                body.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .pb(px(below))
                        .justify_center()
                        .child(number),
                )
                .children(caption)
            } else {
                body.child(number)
            }
        }
    }
    .into_any_element()
}

/// The font of an identifier.
const MONO: &str = "Adwaita Mono";

/// The track of a bar Tile with its filled part.
fn bar(tile: &TileView, thick: f32, p: &Palette) -> Div {
    let (filled, track) = (color(tile.colors.filled, p), color(tile.colors.track, p));
    let fraction = tile.fraction.unwrap_or(0.) as f32;
    div()
        .w_full()
        .h(px(thick))
        .flex_none()
        .rounded(px(thick / 2.))
        .bg(track)
        .when(fraction > 0., |bar| {
            bar.child(
                div()
                    .h_full()
                    .w(gpui::relative(fraction))
                    .rounded(px(thick / 2.))
                    .bg(filled),
            )
        })
}

/// The plot of a chart Tile.
fn plot(tile: &TileView, height: f32, p: &Palette) -> AnyElement {
    let Some(plot) = &tile.plot else {
        return div().into_any_element();
    };
    let (from, to) = domain(tile.span_min, (now_us() / 1_000_000) as i64);
    let chart = TimeChart {
        runs: plot
            .runs
            .iter()
            .map(|run| run.iter().map(|(t, value)| (*t as f64, *value)).collect())
            .collect(),
        domain: Some((from as f64, to as f64)),
        references: tile
            .limit_lines
            .iter()
            .map(|line| Reference {
                value: line.value,
                color: color(line.color, p),
                dash: (5., 4.),
                label: Some(line.label.clone()),
            })
            .collect(),
        y_labels: plot.y_labels,
        empty: plot.empty.clone(),
        height,
        ..TimeChart::default()
    };
    // The labels have the text color of the Tile: `fg-dim` has not enough contrast on a tint.
    let mut colors = Palette::new(p.dark);
    colors.fg_dim = color(tile.colors.text, p);
    // The ground of the labels of the limit lines.
    colors.card = color(tile.colors.ground, p);
    time_chart(chart, color(tile.colors.line, p), &colors)
}
