//! The window of the History screen: the toolbar, the chart and the legend.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, Context, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, ScrollEvent, SharedString, Window, canvas, div, px, size,
};
use gpui_component::{Disableable as _, h_flex, v_flex};

use crate::icons::{NcIcon, icon};
use crate::screen_view::{Drag, ScreenView};
use crate::screens::controls::{HISTORY_PICKER, act};
use crate::screens::format::clock;
use crate::screens::history::{
    ChartModel, HistoryModel, HistoryState, SeriesModel, Side, missing_rows, picker_rows_with,
    series_color,
};
use crate::screens::history_layout::{Ink, Shape, gap_label_place, labels, layout, tick_texts};
use crate::screens::history_tools::{NoteMenu, NoteUi, note_tooltip, time_at, view_menu};
use crate::screens::leakshield::charts::{paint_text, row_center, shape_with};
use crate::screens::sensors_view::PickRow;
use crate::screens::ui::{
    TagKind, Tip as _, caption, card, heading, notice_of, page, seg, seg_item, select_trigger,
    severity_icon, tag, text_width, with_popover,
};
use crate::tokens::Palette;
use crate::widgets::paint::{at, hatch, polygon, polyline, rect, trace};

const CHART_HEIGHT: f32 = 340.0;
/// The least width of the column of the values at each side of a plot, and its gap to the plot.
const VALUES: f32 = 44.0;
const VALUES_GAP: f32 = 8.0;
/// The row over the plot: the units and the icons of the markers.
const TOP: f32 = 22.0;
const BOTTOM: f32 = 26.0;

type Pick = Rc<dyn Fn(&mut ScreenView, String, &mut Window, &mut Context<ScreenView>)>;

impl ScreenView {
    pub(crate) fn render_history(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let model = self.history_model(cx);
        self.give_focus_to_chart(model.state == HistoryState::Ready, window, cx);
        let view_menu = {
            let state = self.state(cx);
            let locale = self.model.read(cx).locale;
            self.view_store(cx);
            let store = self.views.clone().unwrap_or_default();
            view_menu(locale, &self.history, &state, &store)
        };
        let locale = self.model.read(cx).locale;
        let view = cx.entity();

        // The toolbar: the sensor picker, the range and the navigation.
        let picker = (self.history.picker_open || model.state == HistoryState::Empty).then(|| {
            let rows: Vec<PickRow> = self.with_input(cx, |input| {
                picker_rows_with(input, &self.history.excluded)
                    .into_iter()
                    .chain(missing_rows(input, &self.history))
                    .map(|row| PickRow {
                        selected: self.history.selected.contains(&row.id),
                        id: row.id,
                        name: row.name,
                        caption: row.device,
                        tag: row.tag,
                        value: row.value,
                    })
                    .collect()
            });
            let pick: Pick = Rc::new(|this, sensor, _, cx| {
                this.history.toggle_sensor(&sensor);
                // The popover stays open in multi-select mode.
                this.history.picker_open = true;
                cx.notify();
            });
            self.picker_list(HISTORY_PICKER, rows, pick, p, window, cx)
        });
        let sensors = select_trigger(
            "history-sensors",
            model.sensors_label.clone(),
            None,
            false,
            true,
            p.track,
            window,
            cx,
        )
        .debug_selector(|| "history-sensors".to_owned());
        let sensors = Self::opens_picker(
            sensors,
            &view,
            HISTORY_PICKER,
            self.history.picker_open,
            |this| this.history.picker_open = !this.history.picker_open,
        );
        let mut ranges = seg("history-range", p, window, cx);
        for button in &model.ranges {
            let range = button.range;
            ranges = ranges.child(
                seg_item(
                    SharedString::from(format!("range-{}", button.label)),
                    button.label.clone(),
                    button.active,
                    true,
                    p,
                    window,
                    cx,
                )
                .px(px(10.))
                .on_click(act(&view, move |this, _, _| this.history.set_range(range))),
            );
        }
        let nav = |id: &'static str,
                   label: String,
                   icon: Option<NcIcon>,
                   enabled: bool,
                   action: fn(&mut ScreenView, i64)| {
            Self::small_button(id, label, icon)
                .disabled(!enabled)
                .on_click(act(&view, move |this, _, _| {
                    action(this, (crate::app::now_us() / 1_000_000) as i64);
                }))
        };
        let toolbar = h_flex()
            .w_full()
            .gap_x(px(12.))
            .gap_y(px(6.))
            .items_center()
            .flex_wrap()
            .child(
                with_popover(sensors, picker, Self::dismiss(&view))
                    .w(px(190.))
                    .flex_none(),
            )
            .child(self.view_button(&view_menu, p, window, cx))
            .child(ranges)
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(nav(
                        "history-back",
                        locale.tr("history.back"),
                        Some(NcIcon::Left),
                        true,
                        |this, now| this.history.back(now),
                    ))
                    .child(nav(
                        "history-forward",
                        locale.tr("history.forward"),
                        Some(NcIcon::Right),
                        model.can_forward,
                        |this, now| this.history.forward(now),
                    ))
                    .child(nav(
                        "history-now",
                        locale.tr("history.now"),
                        None,
                        !model.now_active,
                        |this, _| this.history.go_now(),
                    ))
                    .child(nav(
                        "history-reset",
                        locale.tr("history.reset_zoom"),
                        None,
                        model.can_reset_zoom,
                        |this, _| this.history.reset_zoom(),
                    )),
            )
            .child(div().flex_1())
            .child(self.chart_menu_button(model.state == HistoryState::Ready, p, cx));

        let mut content = page().child(toolbar);
        if let Some((text, path)) = &view_menu.error {
            content = content.child(
                notice_of(
                    v_flex().child(text.clone()).child(caption(path.clone(), p)),
                    true,
                    p,
                )
                .rounded(px(12.)),
            );
        }
        content = content.children(self.export_progress(p, cx));
        if self.history_progress() {
            content = content.child(
                gpui_component::progress::Progress::new("history-progress")
                    .loading(true)
                    .color(p.accent),
            );
        }
        // A state without a chart keeps the place of the chart: the text is in its middle.
        let placeholder = |text: String, more: Vec<AnyElement>| {
            card(p).child(
                v_flex()
                    .w_full()
                    .h(px(CHART_HEIGHT + 36.))
                    .p(px(18.))
                    .gap(px(9.))
                    .items_center()
                    .justify_center()
                    .text_color(p.fg_dim)
                    .child(div().text_center().child(text))
                    .children(more),
            )
        };

        match model.state {
            HistoryState::Empty => {
                content = content.child(placeholder(model.empty_text.clone(), Vec::new()));
            }
            HistoryState::DatabaseError => {
                let mut more: Vec<AnyElement> = model
                    .error_path
                    .clone()
                    .map(|text| caption(text, p).into_any_element())
                    .into_iter()
                    .collect();
                more.push(
                    Self::button("history-retry", locale.tr("history.retry"))
                        .on_click(act(&view, |this, _, cx| this.retry_history(cx)))
                        .into_any_element(),
                );
                content = content.child(placeholder(model.error_text.clone(), more));
            }
            HistoryState::NoData => {
                content = content.child(placeholder(model.no_data_text.clone(), Vec::new()));
            }
            HistoryState::Ready => {
                // Each chart is a card: the plot, then the legend rows of its series.
                // Every chart has the same columns: one place of the pointer is one time.
                let columns = [Side::Left, Side::Right].map(|side| {
                    let texts = model
                        .charts
                        .iter()
                        .flat_map(|chart| labels(&model, chart, (1.0, 1.0)).axes)
                        .filter(|axis| axis.side == side)
                        .flat_map(|axis| tick_texts(&axis, locale));
                    texts
                        .map(|text| text_width(window, &text, 12., FontWeight::NORMAL))
                        .fold(VALUES - VALUES_GAP, f32::max)
                        .ceil()
                        + VALUES_GAP
                });
                for (index, chart) in model.charts.iter().enumerate() {
                    let mut chart_card = card(p).child(
                        div()
                            .px(px(18.))
                            .pt(px(12.))
                            .pb(px(12.))
                            .child(self.history_chart(index, chart, &model, columns, p, cx)),
                    );
                    for series_index in &chart.series {
                        if let Some(series) = model.series.get(*series_index) {
                            chart_card = chart_card.child(self.legend_row(
                                *series_index,
                                series,
                                p,
                                window,
                                cx,
                            ));
                        }
                    }
                    content = content.child(chart_card);
                }
                if let Some(hint) = &model.aggregate_hint {
                    content = content.child(caption(hint.clone(), p));
                }
            }
        }
        content
            .children(self.history_dialogs(p, window, cx))
            .into_any_element()
    }

    /// The model of the screen for this frame.
    pub fn history_model(&mut self, cx: &mut Context<Self>) -> HistoryModel {
        let data = self.history_data(cx);
        let now = (crate::app::now_us() / 1_000_000) as i64;
        self.with_input(cx, |input| {
            HistoryModel::build(input, &self.history, &data, now, 1200)
        })
    }

    fn legend_row(
        &mut self,
        index: usize,
        series: &SeriesModel,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let sensor = series.sensor.clone();
        let mark = self.color_mark(series, p, window, cx);
        h_flex()
            .id(("legend", index))
            .w_full()
            .min_h(px(30.))
            .px(px(18.))
            .py(px(3.))
            .gap(px(9.))
            .items_center()
            .border_t_1()
            .border_color(p.border)
            .cursor_pointer()
            .hover(|row| row.bg(p.hover))
            .opacity(if series.hidden { 0.4 } else { 1.0 })
            .on_click(move |_, _, cx| {
                let sensor = sensor.clone();
                view.update(cx, |this, cx| {
                    this.history.toggle_series(&sensor);
                    cx.notify();
                })
            })
            .child(mark)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap(px(9.))
                            .child(heading(series.legend.name.clone()).truncate())
                            .children(
                                series
                                    .legend
                                    .tags
                                    .iter()
                                    .map(|text| tag(text.clone(), TagKind::Neutral, p)),
                            ),
                    )
                    .children(series.legend.caption.clone().map(|text| caption(text, p))),
            )
            .child(div().flex_none().child(series.legend.value.clone()))
            .child(caption(series.legend.extremes.clone(), p).flex_none())
            .into_any_element()
    }

    /// One chart: the axes, the series, the gaps, the markers and the cursor.
    fn history_chart(
        &mut self,
        index: usize,
        chart: &ChartModel,
        model: &HistoryModel,
        [left, right]: [f32; 2],
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let (from, to) = model.window;
        let colors = p.clone();
        let (drawn, drawn_chart) = (model.clone(), chart.clone());
        let hover = self.hover;
        // The line is at the stored time: a Note of the key N goes to the same place.
        let cursor = self
            .history
            .cursor
            .filter(|t| (from..=to).contains(t))
            .map(|t| ((t - from) as f64 / (to - from).max(1) as f64) as f32);
        let drag_start = match self.drag {
            Some(Drag::HistoryZoom { start }) => Some(start),
            _ => None,
        };
        let cell = self.plot_bounds.clone();
        let first_chart = index == 0;
        let area_top = std::rc::Rc::new(std::cell::Cell::new(px(0.)));

        let paint = canvas(
            {
                let cell = cell.clone();
                let area_top = area_top.clone();
                move |bounds: Bounds<Pixels>, _, _| {
                    area_top.set(bounds.origin.y);
                    if first_chart {
                        cell.set(bounds);
                    }
                }
            },
            move |bounds: Bounds<Pixels>, _, window, cx| {
                let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let shapes = layout(&drawn, &drawn_chart, (w, h)).shapes;
                for shape in &shapes {
                    paint_shape(window, bounds, shape, &colors);
                }
                let font = window.text_style().font();
                let label = shape_with(window, &drawn.gap_label, colors.fg_dim, font, 12.);
                let width = f32::from(label.width);
                if let Some(x) = gap_label_place(&shapes, width) {
                    let ground = Bounds::new(
                        at(bounds.origin, (x - width / 2.0).round() - 4.0, 21.0),
                        size(px(width + 8.0), px(18.0)),
                    );
                    rect(window, ground, 4.0, colors.card, None);
                    paint_text(window, cx, &label, bounds.origin, x, 22.0, 0.5);
                }
                if let Some(fraction) = cursor {
                    let x = fraction * w;
                    polyline(
                        window,
                        &[at(bounds.origin, x, 0.0), at(bounds.origin, x, h)],
                        1.0,
                        colors.fg,
                        Some((3.0, 3.0)),
                    );
                }
                if let (Some(start), Some(now)) = (drag_start, hover) {
                    let (a, b) = (start.min(now) * w, start.max(now) * w);
                    let selection = Bounds::new(at(bounds.origin, a, 0.0), size(px(b - a), px(h)));
                    rect(window, selection, 0.0, colors.fg_dim.opacity(0.15), None);
                }
            },
        )
        .absolute()
        .size_full();

        let mut area = div()
            .id(("history-area", index))
            .debug_selector(move || format!("history-plot-{index}"))
            .absolute()
            .left(px(left))
            .right(px(right))
            .top(px(TOP))
            .bottom(px(BOTTOM))
            .child(paint);

        let mut frame = div()
            .relative()
            .w_full()
            .h(px(CHART_HEIGHT))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(p.fg_dim);
        let locale = self.model.read(cx).locale;
        // The x of a label is a fraction: the frame gives the plot its width.
        let labels = labels(model, chart, (1.0, CHART_HEIGHT - TOP - BOTTOM));
        // The y axes: one for each unit, at most two.
        for axis in &labels.axes {
            let column = match axis.side {
                Side::Left => left,
                Side::Right => right,
            };
            for ((y, _), text) in axis.ticks.iter().zip(tick_texts(axis, locale)) {
                let label = div()
                    .absolute()
                    .top(px(TOP - 8.0 + y))
                    .w(px(column - VALUES_GAP))
                    .whitespace_nowrap()
                    .child(text);
                frame = frame.child(match axis.side {
                    Side::Left => label.left(px(0.)).text_right(),
                    Side::Right => label.right(px(0.)),
                });
            }
            let selector = format!("history-unit-{index}-{:?}", axis.side);
            let title = div()
                .absolute()
                .top(px(0.))
                .debug_selector(move || selector)
                .child(axis.unit.clone());
            frame = frame.child(match axis.side {
                Side::Left => title.left(px(left + 6.0)),
                Side::Right => title.right(px(right + 6.0)),
            });
        }
        // The x axis: 5 times.
        for (x, t) in &labels.times {
            let us = *t as u64 * 1_000_000;
            let label = if to - from > 2 * 24 * 3600 {
                crate::screens::format::date_time(us)
            } else {
                clock(us)
            };
            frame = frame.child(
                div()
                    .absolute()
                    .left(px(left))
                    .right(px(right))
                    .bottom(px(4.))
                    .child(
                        div()
                            .absolute()
                            .left(gpui::relative(*x))
                            .ml(px(if *x == 1.0 { -60.0 } else { 0.0 }))
                            .child(label),
                    ),
            );
        }
        // The icons of the markers.
        for (marker_index, marker) in model.markers.iter().enumerate() {
            let fraction = labels.markers[marker_index];
            let instance = marker.instance.clone();
            let view = view.clone();
            frame = frame.child(
                div()
                    .id(("marker", marker_index))
                    .absolute()
                    .left(px(left))
                    .right(px(right))
                    .top(px(0.))
                    .child(
                        div()
                            .absolute()
                            .left(gpui::relative(fraction))
                            .ml(px(-6.))
                            .cursor_pointer()
                            .child(severity_icon(marker.severity, p))
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                let _ = &instance;
                                view.update(cx, |this, cx| this.go(crate::shell::Page::Alarms, cx));
                            }),
                    ),
            );
        }

        let (window_from, window_to) = (from, to);
        area = area
            .on_mouse_move({
                let view = view.clone();
                move |event: &MouseMoveEvent, _, cx| {
                    view.update(cx, |this, cx| {
                        this.history_pointer(event.position, window_from, window_to, cx)
                    });
                }
            })
            .on_mouse_down(MouseButton::Left, {
                let view = view.clone();
                move |event: &MouseDownEvent, window, cx| {
                    let position = event.position;
                    let shift = event.modifiers.shift;
                    let double = event.click_count == 2;
                    view.update(cx, |this, cx| {
                        let bounds = this.plot_bounds.get();
                        let fraction = (f32::from(position.x - bounds.origin.x)
                            / f32::from(bounds.size.width).max(1.0))
                        .clamp(0.0, 1.0);
                        if double {
                            this.history.reset_zoom();
                        } else if shift {
                            this.drag = Some(Drag::HistoryPan {
                                start: fraction,
                                from: window_from,
                                to: window_to,
                            });
                        } else {
                            this.drag = Some(Drag::HistoryZoom { start: fraction });
                        }
                        if let Some(focus) = &this.chart_focus {
                            window.focus(focus, cx);
                        }
                        cx.notify();
                    });
                }
            })
            .on_mouse_down(MouseButton::Right, {
                let view = view.clone();
                move |event: &MouseDownEvent, _, cx| {
                    let position = event.position;
                    view.update(cx, |this, cx| {
                        let bounds = this.plot_bounds.get();
                        let x = (f32::from(position.x - bounds.origin.x)
                            / f32::from(bounds.size.width).max(1.0))
                        .clamp(0.0, 1.0);
                        let y = f32::from(position.y - area_top.get());
                        this.close_popovers();
                        this.tools.note_menu =
                            Some(NoteMenu::new((window_from, window_to), index, x, y));
                        cx.notify();
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, {
                let view = view.clone();
                move |event: &MouseUpEvent, _, cx| {
                    let position = event.position;
                    view.update(cx, |this, cx| {
                        this.end_history_drag(position, window_from, window_to, cx)
                    });
                }
            })
            .on_scroll({
                let view = view.clone();
                move |event: &ScrollEvent, _, cx| {
                    let delta = event.delta.pixel_delta(px(16.)).y;
                    let position = event.position;
                    view.update(cx, |this, cx| {
                        let bounds = this.plot_bounds.get();
                        let fraction = f32::from(position.x - bounds.origin.x)
                            / f32::from(bounds.size.width).max(1.0);
                        let around = window_from
                            + ((window_to - window_from) as f32 * fraction.clamp(0.0, 1.0)) as i64;
                        let factor = if f32::from(delta) < 0.0 { 0.8 } else { 1.25 };
                        this.history.zoom_around(
                            (crate::app::now_us() / 1_000_000) as i64,
                            around,
                            factor,
                        );
                        cx.notify();
                    });
                }
            });
        if first_chart && let Some(focus) = self.chart_focus.clone() {
            area = area.track_focus(&focus).on_key_down({
                let view = view.clone();
                move |event: &KeyDownEvent, _, cx| {
                    view.update(cx, |this, cx| this.history_key(event, cx))
                }
            });
        }
        // The icon of a Note is over the plot: a click on it opens the Note.
        let mut icons = div()
            .absolute()
            .left(px(left))
            .right(px(right))
            .bottom(px(BOTTOM))
            .h(px(20.));
        for (note, x) in model.notes.iter().zip(&labels.notes) {
            let (view, edit) = (view.clone(), NoteUi::edit(note));
            let name = format!("note-{index}-{}", note.id);
            icons = icons.child(
                div()
                    .id(SharedString::from(name.clone()))
                    .debug_selector(move || name)
                    .absolute()
                    .left(gpui::relative(*x))
                    .ml(px(-10.))
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(p.card)
                    .cursor_pointer()
                    .occlude()
                    .tip(note_tooltip(note))
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.open_note(edit.clone(), cx));
                    })
                    .child(icon(NcIcon::Pencil, p.fg_dim)),
            );
        }
        let menu = self.note_menu(index, p, cx);
        frame
            .child(area)
            .child(icons)
            .child(
                div()
                    .absolute()
                    .left(px(left))
                    .right(px(right))
                    .top(px(TOP))
                    .h(px(0.))
                    .children(menu),
            )
            .into_any_element()
    }

    fn history_pointer(
        &mut self,
        position: gpui::Point<Pixels>,
        from: i64,
        to: i64,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.plot_bounds.get();
        let fraction = (f32::from(position.x - bounds.origin.x)
            / f32::from(bounds.size.width).max(1.0))
        .clamp(0.0, 1.0);
        self.hover = Some(fraction);
        self.history.cursor = Some(time_at((from, to), fraction));
        if let Some(Drag::HistoryPan {
            start,
            from: pan_from,
            to: pan_to,
        }) = self.drag
        {
            let shift = ((fraction - start) * (pan_to - pan_from) as f32) as i64;
            self.history.zoom = Some((pan_from - shift, pan_to - shift));
        }
        cx.notify();
    }

    fn end_history_drag(
        &mut self,
        position: gpui::Point<Pixels>,
        from: i64,
        to: i64,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.plot_bounds.get();
        let fraction = (f32::from(position.x - bounds.origin.x)
            / f32::from(bounds.size.width).max(1.0))
        .clamp(0.0, 1.0);
        if let Some(Drag::HistoryZoom { start }) = self.drag.take()
            && (fraction - start).abs() > 0.01
        {
            let span = (to - from) as f32;
            let (a, b) = (start.min(fraction), start.max(fraction));
            self.history
                .zoom_to(from + (span * a) as i64, from + (span * b) as i64);
        }
        self.drag = None;
        cx.notify();
    }

    /// Left and Right move the cursor by one sample. Plus and Minus zoom. Home goes to the
    /// start of the range, End to now.
    fn history_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let now = (crate::app::now_us() / 1_000_000) as i64;
        let (from, to) = self.history.window(now);
        let step = 1;
        match event.keystroke.key.as_str() {
            "left" => self.history.cursor = Some(self.history.cursor.unwrap_or(to) - step),
            "right" => self.history.cursor = Some(self.history.cursor.unwrap_or(from) + step),
            "+" | "=" => self.history.zoom_around(now, (from + to) / 2, 0.8),
            "-" => self.history.zoom_around(now, (from + to) / 2, 1.25),
            "home" => self.history.cursor = Some(from),
            "end" => self.history.go_now(),
            "n" if !event.keystroke.modifiers.modified() => self.add_note_at_cursor(cx),
            _ => return,
        }
        cx.notify();
    }
}

/// Draw a shape of the chart layout.
fn paint_shape(window: &mut Window, bounds: Bounds<Pixels>, shape: &Shape, p: &Palette) {
    let color = |ink: Ink| match ink {
        Ink::Grid => p.border,
        Ink::Axis => p.border_strong,
        Ink::Alarm => p.alarm,
        Ink::Warning => p.warning,
        Ink::Note => p.fg_dim,
        Ink::Series(color) => series_color(color, p),
    };
    let place = |points: &[(f32, f32)]| -> Vec<_> {
        points
            .iter()
            .map(|(x, y)| at(bounds.origin, *x, *y))
            .collect()
    };
    match shape {
        // Between two columns of device pixels the renderer drops dashes.
        Shape::Line {
            points,
            width,
            ink: ink @ Ink::Note,
            dash,
        } => {
            let origin = f32::from(bounds.origin.x);
            let snap = |x: f32| row_center(origin + x, window.scale_factor()) - origin;
            let line: Vec<_> = points.iter().map(|(x, y)| (snap(*x), *y)).collect();
            polyline(window, &place(&line), *width, color(*ink), *dash);
        }
        Shape::Line {
            points,
            width,
            ink,
            dash,
        } => {
            let line = match ink {
                Ink::Series(_) => trace,
                _ => polyline,
            };
            line(window, &place(points), *width, color(*ink), *dash);
        }
        Shape::Area {
            points,
            ink,
            opacity,
        } => polygon(window, &place(points), color(*ink).opacity(*opacity)),
        Shape::Gap { x, width } => {
            let region = Bounds::new(
                at(bounds.origin, *x, 0.0),
                size(px(*width), bounds.size.height),
            );
            hatch(window, region, 8.0, p.border_strong.opacity(0.5));
        }
    }
}
