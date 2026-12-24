//! The window of the menu "Chart" and its dialogs.

use std::path::Path;
use std::sync::atomic::Ordering;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, Focusable as _, FontWeight, SharedString, Window,
    deferred, div, px, relative,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::InputState;
use gpui_component::progress::Progress;
use gpui_component::switch::Switch;
use gpui_component::{Disableable as _, h_flex, v_flex};

use crate::app::now_us;
use crate::history::delete::count_range;
use crate::history::export::holds_samples;
use crate::history::request::{HistoryHandle, HistoryRequest};
use crate::history::views::{SaveError, ViewStore, views_path};
use crate::icons::{NcIcon, icon};
use crate::screen_view::{InputKey, ScreenView};
use crate::screens::Notice;
use crate::screens::controls::act;
use crate::screens::history::{HistoryModel, HistoryState, SeriesModel, series_color};
use crate::screens::history_image::{self, PLOT_WIDTH};
use crate::screens::history_tools::{
    AxesDialog, AxesUi, ChartCommand, DeleteDataDialog, DeleteUi, ExportDialog, ExportUi, Limit,
    NoteDialog, NoteUi, NotesDialog, NotesWait, StylePopover, StyleUi, ViewCommand, ViewDialog,
    ViewDialogModel, ViewMenu, add_note_entry, axes_dialog, chart_menu, confirm_view_dialog,
    delete_data_dialog, export_dialog, export_row, note_dialog, notes_dialog, save_view,
    shown_columns, style_popover, view_dialog,
};
use crate::screens::settings::StoreState;
use crate::screens::settings_view::{delete_dialog, read_count};
use crate::screens::ui::{
    caption, drawn_button, in_shell, label, modal, modal_of, popover, seg, seg_item,
    select_trigger, with_menu, with_popover,
};
use crate::tokens::Palette;

/// A command of a menu. A command that is off shows its reason under its name.
pub(crate) fn menu_item(
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
    reason: Option<String>,
    p: &Palette,
) -> Button {
    let name: SharedString = name.into();
    let off = reason.is_some();
    let id = id.into();
    let selector = id.to_string();
    Button::new(id)
        .debug_selector(move || selector)
        .accessibility_label(name.clone())
        .ghost()
        .w_full()
        .h_auto()
        .min_h(px(30.))
        .px(px(10.))
        .py(px(4.))
        .disabled(off)
        .child(
            v_flex()
                .w_full()
                .items_start()
                .child(name)
                .children(reason.map(|text| caption(text, p))),
        )
}

/// A line of a dialog: the name at the left, the control at the right.
pub(crate) fn dialog_row(name: impl Into<SharedString>, control: impl IntoElement) -> Div {
    h_flex()
        .w_full()
        .min_h(px(34.))
        .gap(px(12.))
        .child(label(name).flex_1())
        .child(div().flex_none().child(control))
}

fn now_s() -> i64 {
    (now_us() / 1_000_000) as i64
}

impl ScreenView {
    /// The Views, read from their file once.
    pub(crate) fn view_store(&mut self, cx: &App) -> &mut ViewStore {
        self.views.get_or_insert_with(|| {
            let settings = self.model.read(cx).settings.path.as_deref();
            settings.map_or_else(ViewStore::default, |path| {
                ViewStore::load(&views_path(path))
            })
        })
    }

    /// The View button after the sensor picker, with the View menu.
    pub(crate) fn view_button(
        &mut self,
        model: &ViewMenu,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let menu = self.tools.view_menu_open.then(|| {
            let mut views = v_flex()
                .id("history-views")
                .max_h(px(300.))
                .overflow_y_scroll();
            for (index, (name, loaded)) in model.views.iter().enumerate() {
                let load = name.clone();
                views = views.child(
                    Self::small_button(format!("history-view-{index}"), name.clone(), None)
                        .ghost()
                        .w_full()
                        .justify_start()
                        .when(*loaded, |item| {
                            item.child(div().flex_1())
                                .child(icon(NcIcon::Check, p.accent))
                        })
                        .on_click(act(&view, move |this, _, cx| {
                            this.tools.view_menu_open = false;
                            this.load_view(&load, cx);
                        })),
                );
            }
            let mut commands = v_flex();
            if !model.views.is_empty() {
                commands = commands
                    .mt(px(4.))
                    .pt(px(4.))
                    .border_t_1()
                    .border_color(p.border);
            }
            for (command, name, reason) in &model.commands {
                let command = *command;
                let id = format!("view-{command:?}").to_lowercase();
                commands = commands.child(menu_item(id, name.clone(), reason.clone(), p).on_click(
                    act(&view, move |this, _, cx| {
                        this.tools.view_menu_open = false;
                        this.view_command(command, cx);
                    }),
                ));
            }
            popover(p)
                .w(px(280.))
                .p(px(4.))
                .child(views)
                .child(commands)
                .into_any_element()
        });
        let trigger = select_trigger(
            "history-view",
            model.button.clone(),
            model.changed.clone().map(SharedString::from),
            false,
            true,
            p.track,
            window,
            cx,
        )
        .debug_selector(|| "history-view".to_owned())
        .on_click(act(&view, |this, _, _| {
            this.tools.view_menu_open = !this.tools.view_menu_open;
        }));
        with_popover(trigger, menu, Self::dismiss(&view))
            .w(px(190.))
            .flex_none()
            .into_any_element()
    }

    /// A click on a View loads it.
    pub fn load_view(&mut self, name: &str, cx: &mut Context<Self>) {
        let store = self.view_store(cx);
        let Some(view) = store.get(name).cloned() else {
            return;
        };
        let written = store.set_last(name);
        self.history.load(&view);
        self.chart_waits_for_focus = true;
        self.show_save_error(written, cx);
        cx.notify();
    }

    fn view_command(&mut self, command: ViewCommand, cx: &mut Context<Self>) {
        let name = self.history.view.as_ref().map(|view| view.name.clone());
        match command {
            ViewCommand::Save => {
                let state = self.state(cx);
                self.view_store(cx);
                if let Some(store) = &mut self.views {
                    let saved = save_view(&mut self.history, store, &state);
                    self.show_save_error(saved, cx);
                }
            }
            ViewCommand::SaveAs => self.tools.view_dialog = Some(ViewDialog::SaveAs(String::new())),
            ViewCommand::Rename => self.tools.view_dialog = name.map(ViewDialog::Rename),
            ViewCommand::Delete => self.tools.view_dialog = name.map(|_| ViewDialog::Delete),
        }
        if matches!(command, ViewCommand::SaveAs | ViewCommand::Rename) {
            self.focus_input = Some(InputKey::ViewName);
        }
    }

    /// The button "Save" or "Delete view" of the open dialog of the View menu.
    pub(crate) fn confirm_view_dialog(&mut self, cx: &mut Context<Self>) {
        let state = self.state(cx);
        self.view_store(cx);
        if let Some(store) = &mut self.views {
            let done = confirm_view_dialog(&mut self.tools, &mut self.history, store, &state);
            self.show_save_error(done, cx);
        }
        cx.notify();
    }

    /// The write of the Views file failed. The menu and the dialog show every other reason.
    fn show_save_error(&mut self, result: Result<(), SaveError>, cx: &mut Context<Self>) {
        if let Err(SaveError::Io(error)) = result {
            let path = self.view_store(cx).path().unwrap_or(Path::new(""));
            let text = format!("{}: {error}", path.display());
            let title = self.model.read(cx).locale.tr("history.file_error");
            let notice = Notice {
                title,
                text,
                failure: true,
            };
            self.model.update(cx, |app, cx| app.notice(notice, cx));
        }
    }

    /// Give the focus to the input of a dialog that opens. The scrim takes the focus in this frame,
    /// so the input gets it after the frame.
    fn focus_after_open(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
        let focus = input.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| window.focus(&focus, cx));
    }

    fn view_modal(
        &mut self,
        dialog: &ViewDialogModel,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let mut body: Vec<AnyElement> = Vec::new();
        if let Some((name, value)) = &dialog.name {
            let input = self.input(InputKey::ViewName, value, "", window, cx);
            if self.focus_input == Some(InputKey::ViewName) {
                self.focus_input = None;
                Self::focus_after_open(&input, window, cx);
            }
            body.push(
                v_flex()
                    .gap(px(6.))
                    .child(label(name.clone()))
                    .child(Self::field_input(&input, None, false, p))
                    .children(
                        dialog
                            .reason
                            .clone()
                            .map(|text| caption(text, p).text_color(p.alarm)),
                    )
                    .into_any_element(),
            );
        }
        body.extend(
            dialog
                .note
                .clone()
                .map(|text| caption(text, p).into_any_element()),
        );
        let confirm = Self::button("history-view-confirm", dialog.confirm.clone());
        let confirm = if dialog.name.is_some() {
            confirm.primary()
        } else {
            confirm.danger()
        };
        modal(
            dialog.title.clone(),
            "",
            body,
            vec![
                Self::button("history-view-cancel", dialog.cancel.clone())
                    .on_click(act(&view, |this, _, _| this.tools.view_dialog = None))
                    .into_any_element(),
                confirm
                    .disabled(!dialog.enabled)
                    .on_click(act(&view, |this, _, cx| this.confirm_view_dialog(cx)))
                    .into_any_element(),
            ],
            p,
        )
        .into_any_element()
    }

    /// "Add note here" with the reason why it is off.
    fn add_note_entry(&self, cx: &App) -> (String, Option<String>) {
        add_note_entry(
            self.model.read(cx).locale,
            self.tools.notes.len(),
            self.store_open(),
            self.history_busy(cx),
        )
    }

    /// The menu of a secondary click in the chart `index`, at the place of the pointer.
    pub(crate) fn note_menu(
        &mut self,
        index: usize,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.tools.note_menu.filter(|menu| menu.chart == index)?;
        let (name, reason) = self.add_note_entry(cx);
        let view = cx.entity();
        let item = menu_item("history-add-note", name, reason, p).on_click(act(
            &view,
            move |this, _, cx| {
                this.tools.note_menu = None;
                this.open_note(NoteUi::new(menu.t), cx);
            },
        ));
        Some(
            deferred(in_shell(
                div()
                    .absolute()
                    .left(relative(menu.x))
                    .top(px(menu.y))
                    .on_mouse_down_out(Self::dismiss(&view))
                    .child(popover(p).w(px(220.)).p(px(4.)).child(item)),
            ))
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// The key N: a Note at the time of the cursor. Without a cursor it does nothing.
    pub fn add_note_at_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.history.cursor else {
            return;
        };
        match self.add_note_entry(cx).1 {
            None => self.open_note(NoteUi::new(t), cx),
            Some(reason) => {
                let notice = Notice {
                    title: reason,
                    text: String::new(),
                    failure: false,
                };
                self.model.update(cx, |app, cx| app.notice(notice, cx));
            }
        }
    }

    pub fn open_note(&mut self, note: NoteUi, cx: &mut Context<Self>) {
        self.tools.note = Some(note);
        self.focus_input = Some(InputKey::NoteText);
        cx.notify();
    }

    /// "Save" of the Note dialog.
    pub fn save_note(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.tools.note.as_ref().and_then(NoteUi::save)
            && self.send_note(request, cx)
        {
            self.tools.note = None;
        }
    }

    pub fn delete_note(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.tools.notes_wait != NotesWait::Nothing {
            return;
        }
        if self.send_note(HistoryRequest::DeleteNote { id }, cx) {
            self.tools.note = None;
        }
    }

    /// Send a request for a Note, unless a history operation runs.
    fn send_note(&mut self, request: HistoryRequest, cx: &mut Context<Self>) -> bool {
        let Some(history) = self.model.read(cx).history.clone() else {
            return false;
        };
        if history.busy() {
            return false;
        }
        let answer = history.send(request, None);
        self.tools.notes_wait = NotesWait::Reply;
        self.model
            .update(cx, |app, cx| app.await_history(answer, cx));
        cx.notify();
        true
    }

    /// "Show" of the dialog "Notes".
    pub fn show_note(&mut self, t: i64, cx: &mut Context<Self>) {
        self.tools.notes_open = false;
        self.history.show_note(t, now_s());
        self.chart_waits_for_focus = true;
        cx.notify();
    }

    fn note_modal(
        &mut self,
        dialog: &NoteDialog,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let input = self.input(InputKey::NoteText, &dialog.text, "", window, cx);
        if self.focus_input == Some(InputKey::NoteText) {
            self.focus_input = None;
            Self::focus_after_open(&input, window, cx);
        }
        let body = vec![
            div().child(dialog.time.clone()).into_any_element(),
            v_flex()
                .gap(px(6.))
                .child(label(dialog.label.clone()))
                .child(Self::field_input(&input, None, false, p))
                .children(dialog.reason.clone().map(|text| caption(text, p)))
                .into_any_element(),
        ];
        let mut buttons = Vec::new();
        if let Some(text) = &dialog.delete {
            buttons.push(
                Self::button("history-note-delete", text.clone())
                    .danger()
                    .disabled(!dialog.delete_enabled)
                    .on_click(act(&view, |this, _, cx| {
                        if let Some(id) = this.tools.note.as_ref().and_then(|note| note.id) {
                            this.delete_note(id, cx);
                        }
                    }))
                    .into_any_element(),
            );
            buttons.push(div().flex_1().into_any_element());
        }
        buttons.push(
            Self::button("history-note-cancel", dialog.cancel.clone())
                .on_click(act(&view, |this, _, _| this.tools.note = None))
                .into_any_element(),
        );
        buttons.push(
            Self::button("history-note-save", dialog.save.clone())
                .primary()
                .disabled(!dialog.save_enabled)
                .on_click(act(&view, |this, _, cx| this.save_note(cx)))
                .into_any_element(),
        );
        modal(dialog.title.clone(), "", body, buttons, p).into_any_element()
    }

    fn notes_modal(
        &mut self,
        dialog: &NotesDialog,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let mut list = v_flex()
            .id("history-notes-list")
            .max_h(px(360.))
            .overflow_y_scroll();
        for (note, time) in &dialog.rows {
            let (id, t) = (note.id, note.t);
            list = list.child(
                h_flex()
                    .w_full()
                    .flex_none()
                    .min_h(px(44.))
                    .py(px(4.))
                    .pr(px(12.))
                    .gap(px(6.))
                    .border_t_1()
                    .border_color(p.border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(caption(time.clone(), p))
                            .child(div().min_w_0().child(note.text.clone())),
                    )
                    .child(
                        Self::small_button(format!("note-show-{id}"), dialog.show.clone(), None)
                            .on_click(act(&view, move |this, _, cx| this.show_note(t, cx))),
                    )
                    .child(
                        Self::small_button(
                            format!("note-delete-{id}"),
                            dialog.delete.clone(),
                            None,
                        )
                        .disabled(!dialog.delete_enabled)
                        .on_click({
                            let view = view.clone();
                            move |event, _, cx| {
                                // The second click of a double click is on the next Note.
                                if event.click_count() == 1 {
                                    view.update(cx, |this, cx| this.delete_note(id, cx));
                                }
                            }
                        }),
                    ),
            );
        }
        let mut body = vec![list.into_any_element()];
        let texts = [&dialog.empty, &dialog.reason];
        body.extend(
            texts
                .into_iter()
                .flatten()
                .map(|text| caption(text.clone(), p).into_any_element()),
        );
        modal_of(
            480.,
            dialog.title.clone(),
            "",
            body,
            vec![
                Self::button("history-notes-close", dialog.close.clone())
                    .on_click(act(&view, |this, _, _| this.tools.notes_open = false))
                    .into_any_element(),
            ],
            p,
        )
        .into_any_element()
    }

    /// "Axis limits": open the dialog for the units of the shown charts.
    pub fn open_axes(&mut self, cx: &mut Context<Self>) {
        let model = self.history_model(cx);
        self.tools.axes = Some(AxesUi::new(&model.charts));
        cx.notify();
    }

    /// "Close" of the dialog "Axis limits". A button takes no focus, so the last typed limit still
    /// waits in its input. The dialog stays open when it refuses this limit.
    fn close_axes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = matches!(self.edited, Some(InputKey::AxisLimit(..)));
        self.leave_input(window, cx);
        let refused = |axes: &AxesUi| axes.refused.is_some();
        if !(typed && self.tools.axes.as_ref().is_some_and(refused)) {
            self.tools.axes = None;
        }
    }

    fn axes_modal(
        &mut self,
        dialog: &AxesDialog,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let mut body: Vec<AnyElement> = Vec::new();
        for row in &dialog.rows {
            let mut limits = h_flex().gap(px(12.));
            for (limit, name, value) in [
                (Limit::Minimum, &dialog.minimum, &row.min),
                (Limit::Maximum, &dialog.maximum, &row.max),
            ] {
                let name_of_input = format!("axis-{}-{limit:?}", row.unit);
                let key = InputKey::AxisLimit(row.unit.clone(), limit);
                let input = self.input(key, value, "", window, cx);
                limits = limits.child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(caption(name.clone(), p))
                        .child(
                            div().debug_selector(move || name_of_input).child(
                                Self::field_input(&input, None, true, p)
                                    .disabled(row.automatic)
                                    .when(row.automatic, |input| input.opacity(0.5)),
                            ),
                        ),
                );
            }
            let (view, unit) = (view.clone(), row.unit.clone());
            body.push(
                v_flex()
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .gap(px(12.))
                            .child(
                                label(row.unit_text.clone())
                                    .flex_1()
                                    .font_weight(FontWeight::BOLD),
                            )
                            .child(div().flex_none().child(dialog.automatic.clone()))
                            .child(
                                Switch::new(SharedString::from(format!("axis-auto-{unit}")))
                                    .accessibility_label(format!(
                                        "{}: {}",
                                        dialog.automatic, row.unit_text
                                    ))
                                    .checked(row.automatic)
                                    .on_click(move |on, _, cx| {
                                        let on = *on;
                                        view.update(cx, |this, cx| {
                                            if let Some(axes) = &mut this.tools.axes {
                                                axes.set_automatic(&mut this.history, &unit, on);
                                            }
                                            cx.notify();
                                        })
                                    }),
                            ),
                    )
                    .child(limits)
                    .children(
                        row.reason
                            .clone()
                            .map(|text| caption(text, p).text_color(p.alarm)),
                    )
                    .into_any_element(),
            );
        }
        modal_of(
            480.,
            dialog.title.clone(),
            "",
            body,
            vec![
                Self::button("history-axes-close", dialog.close.clone())
                    .on_click(act(&view, |this, window, cx| this.close_axes(window, cx)))
                    .into_any_element(),
            ],
            p,
        )
        .into_any_element()
    }

    /// The color mark of a legend row, with the style popover under it.
    pub(crate) fn color_mark(
        &mut self,
        series: &SeriesModel,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let sensor = series.sensor.clone();
        let open = self
            .tools
            .style
            .clone()
            .filter(|style| style.sensor == sensor);
        let popover = open.map(|style| {
            let locale = self.model.read(cx).locale;
            let model = style_popover(locale, &style, &self.history);
            self.style_popover(&model, p, window, cx)
        });
        let is_open = popover.is_some();
        let name = format!(
            "{}: {}",
            self.model.read(cx).locale.tr("history.style.color"),
            series.name
        );
        let id = SharedString::from(format!("color-mark-{sensor}"));
        let mark = drawn_button(id, name, 6., p, window, cx)
            .debug_selector({
                let name = format!("color-mark-{sensor}");
                move || name
            })
            .w(px(24.))
            .h(px(22.))
            .flex()
            .items_center()
            .child(
                div()
                    .w_full()
                    .h(px(f32::from(series.width).max(3.)))
                    .rounded_full()
                    .bg(series_color(series.color, p)),
            )
            // The row under the mark hides the Series: this click does not reach it.
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                view.update(cx, |this, cx| {
                    this.leave_input(window, cx);
                    this.tools.style = (!is_open).then(|| StyleUi::new(&this.history, &sensor));
                    cx.notify();
                });
            });
        with_popover(mark, popover, Self::dismiss(&cx.entity()))
            .flex_none()
            .into_any_element()
    }

    fn style_popover(
        &mut self,
        model: &StylePopover,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let mut swatches = h_flex().gap(px(6.));
        for (index, (color, selected)) in model.swatches.iter().enumerate() {
            let color = *color;
            let id = SharedString::from(format!("swatch-{}", String::from(color)));
            let name = format!("{} {}", model.color_label, index + 1);
            swatches = swatches.child(
                drawn_button(id, name, 6., p, window, cx)
                    .aria_selected(*selected)
                    .size(px(24.))
                    .bg(series_color(color, p))
                    .border_2()
                    .border_color(if *selected {
                        p.accent_bg
                    } else {
                        gpui::transparent_black()
                    })
                    .on_click(act(&view, move |this, _, _| {
                        // The swatch is the newer choice: a typed color that still waits in the
                        // input does not come after it.
                        this.edited.take_if(|key| *key == InputKey::SeriesColor);
                        if let Some(style) = &mut this.tools.style {
                            style.set_series_color(&mut this.history, color);
                        }
                    }))
                    .debug_selector(move || format!("swatch-{}", String::from(color))),
            );
        }
        let input = self.input(InputKey::SeriesColor, &model.custom, "#RRGGBB", window, cx);
        let mut widths = seg("style-width", p, window, cx);
        for (width, selected) in &model.widths {
            let width = *width;
            widths = widths.child(
                seg_item(
                    SharedString::from(format!("style-width-{width}")),
                    width.to_string(),
                    *selected,
                    true,
                    p,
                    window,
                    cx,
                )
                .px(px(10.))
                .on_click(act(&view, move |this, _, _| {
                    if let Some(style) = &this.tools.style {
                        this.history.setup_mut(&style.sensor).width = width;
                    }
                })),
            );
        }
        let fill = Switch::new("style-fill")
            .accessibility_label(model.fill_label.clone())
            .checked(model.fill)
            .on_click({
                let view = view.clone();
                move |on, _, cx| {
                    let on = *on;
                    view.update(cx, |this, cx| {
                        if let Some(style) = &this.tools.style {
                            this.history.setup_mut(&style.sensor).fill = on;
                        }
                        cx.notify();
                    })
                }
            });
        popover(p)
            .id("style-popover")
            .w(px(280.))
            .p(px(12.))
            .gap(px(9.))
            .debug_selector(|| "style-popover".to_owned())
            // A press in the popover is no click on the legend row.
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(caption(model.color_label.clone(), p))
            .child(swatches)
            .child(caption(model.custom_label.clone(), p))
            .child(
                div()
                    .debug_selector(|| "style-custom".to_owned())
                    .child(Self::field_input(&input, None, true, p)),
            )
            .children(
                model
                    .reason
                    .clone()
                    .map(|text| caption(text, p).text_color(p.alarm)),
            )
            .children(model.caption.clone().map(|text| caption(text, p)))
            .child(dialog_row(
                model.width_label.clone(),
                h_flex().gap(px(6.)).child(widths).child(caption("px", p)),
            ))
            .child(dialog_row(model.fill_label.clone(), fill))
            .into_any_element()
    }

    /// The menu button "Chart" at the end of the toolbar.
    pub(crate) fn chart_menu_button(
        &mut self,
        chart: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locale = self.model.read(cx).locale;
        let view = cx.entity();
        let menu = self.tools.menu_open.then(|| {
            let mut menu = popover(p).min_w(px(220.)).p(px(4.));
            for entry in chart_menu(
                locale,
                &self.history,
                self.store_open(),
                self.history_busy(cx),
                chart,
            ) {
                let command = entry.command;
                let id = format!("chart-{command:?}").to_lowercase();
                menu = menu.child(menu_item(id, entry.label, entry.reason, p).on_click(act(
                    &view,
                    move |this, _, cx| {
                        this.tools.menu_open = false;
                        match command {
                            ChartCommand::Notes => this.tools.notes_open = true,
                            ChartCommand::AxisLimits => this.open_axes(cx),
                            ChartCommand::Export => this.open_export(cx),
                            ChartCommand::SaveImage => this.save_image(cx),
                            ChartCommand::Delete => this.open_delete_data(cx),
                        }
                    },
                )));
            }
            menu.into_any_element()
        });
        with_menu(
            Self::small_button(
                "history-chart-menu",
                locale.tr("history.chart"),
                Some(NcIcon::Menu),
            )
            .on_click(act(&view, |this, _, _| {
                this.tools.menu_open = !this.tools.menu_open;
            })),
            menu,
            Self::dismiss(&view),
        )
        .flex_none()
        .into_any_element()
    }

    /// False when the last read did not open the history database.
    pub(crate) fn store_open(&self) -> bool {
        self.settings_ui.store != Some(StoreState::NotOpen)
    }

    /// True while a history operation runs.
    pub(crate) fn history_busy(&self, cx: &App) -> bool {
        let history = &self.model.read(cx).history;
        history.as_ref().is_some_and(HistoryHandle::busy)
    }

    /// The open dialog of the menu "Chart".
    pub(crate) fn history_dialogs(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let locale = self.model.read(cx).locale;
        let export = self
            .tools
            .export
            .as_ref()
            .map(|ui| export_dialog(locale, ui));
        let delete = self
            .tools
            .delete
            .as_ref()
            .map(|ui| delete_data_dialog(locale, ui, now_s()));
        let mut dialogs = Vec::new();
        if let Some(open) = self.tools.view_dialog.clone() {
            self.view_store(cx);
            if let Some(store) = &self.views {
                let dialog = view_dialog(locale, &open, &self.history, store);
                dialogs.push(self.view_modal(&dialog, p, window, cx));
            }
        }
        let busy = self.history_busy(cx);
        if self.tools.notes_open {
            let dialog = notes_dialog(locale, &self.tools.notes, busy, self.tools.notes_wait);
            dialogs.push(self.notes_modal(&dialog, p, cx));
        }
        if let Some(note) = &self.tools.note {
            let dialog = note_dialog(locale, note, busy);
            dialogs.push(self.note_modal(&dialog, p, window, cx));
        }
        if let Some(axes) = &self.tools.axes {
            let dialog = axes_dialog(locale, axes, &self.history);
            dialogs.push(self.axes_modal(&dialog, p, window, cx));
        }
        if let Some(dialog) = export {
            dialogs.push(self.export_modal(&dialog, p, window, cx));
        }
        if let Some(dialog) = delete {
            dialogs.push(self.delete_data_modal(&dialog, p, window, cx));
        }
        dialogs
    }

    fn export_modal(
        &mut self,
        dialog: &ExportDialog,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let kinds = match dialog.kinds.as_slice() {
            [(_, text, _)] => div().child(text.clone()).into_any_element(),
            kinds => {
                let mut group = seg("history-export-kind", p, window, cx);
                for (kind, text, selected) in kinds {
                    let kind = *kind;
                    group = group.child(
                        seg_item(
                            SharedString::from(format!("export-{kind:?}")),
                            text.clone(),
                            *selected,
                            true,
                            p,
                            window,
                            cx,
                        )
                        .debug_selector(move || format!("export-{kind:?}"))
                        .on_click(act(&view, move |this, _, _| {
                            if let Some(export) = &mut this.tools.export {
                                export.kind = Some(kind);
                            }
                        })),
                    );
                }
                group.into_any_element()
            }
        };
        let mut body = vec![
            v_flex()
                .child(caption(dialog.range_label.clone(), p))
                .child(dialog.range.clone())
                .into_any_element(),
            dialog_row(dialog.series_label.clone(), dialog.series.clone()).into_any_element(),
            dialog_row(dialog.data_label.clone(), kinds).into_any_element(),
        ];
        if let Some((name, on)) = &dialog.min_max {
            let view = view.clone();
            body.push(
                dialog_row(
                    name.clone(),
                    Switch::new("history-export-min-max")
                        .accessibility_label(name.clone())
                        .checked(*on)
                        .on_click(move |on, _, cx| {
                            let on = *on;
                            view.update(cx, |this, cx| {
                                if let Some(export) = &mut this.tools.export {
                                    export.min_max = on;
                                }
                                cx.notify();
                            })
                        }),
                )
                .into_any_element(),
            );
        }
        body.push(
            h_flex()
                .min_h(px(20.))
                .gap(px(6.))
                .children(dialog.large.then(|| icon(NcIcon::Warn, p.warning)))
                .child(div().min_w_0().child(dialog.estimate.clone()))
                .into_any_element(),
        );
        modal(
            dialog.title.clone(),
            "",
            body,
            vec![
                Self::button("history-export-cancel", dialog.cancel.clone())
                    .on_click(act(&view, |this, _, _| this.tools.export = None))
                    .into_any_element(),
                Self::button("history-export-start", dialog.export.clone())
                    .primary()
                    .disabled(!dialog.enabled)
                    .on_click(act(&view, |this, _, cx| this.start_export(cx)))
                    .into_any_element(),
            ],
            p,
        )
        .into_any_element()
    }

    fn delete_data_modal(
        &mut self,
        model: &DeleteDataDialog,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let mut scopes = seg("history-delete-scope", p, window, cx);
        for scope in &model.scopes {
            let all = scope.all;
            let item = seg_item(
                SharedString::from(format!("delete-scope-{all}")),
                scope.text.clone(),
                scope.selected,
                scope.enabled,
                p,
                window,
                cx,
            )
            .debug_selector(move || format!("delete-scope-{all}"));
            scopes = scopes.child(if scope.enabled {
                item.on_click(act(&view, move |this, _, cx| {
                    this.set_delete_scope(all, cx);
                }))
            } else {
                item
            });
        }
        let extra = vec![
            dialog_row(model.scope_label.clone(), scopes).into_any_element(),
            v_flex()
                .children(model.scope_reason.clone().map(|text| caption(text, p)))
                .child(caption(model.note.clone(), p))
                .into_any_element(),
        ];
        delete_dialog(
            &model.dialog,
            extra,
            act(&view, |this, _, _| this.tools.delete = None),
            act(&view, |this, _, cx| this.confirm_delete_data(cx)),
            p,
        )
        .into_any_element()
    }

    /// "Export": ask for the file, then write it in the background.
    pub fn start_export(&mut self, cx: &mut Context<Self>) {
        let Some((export, plan)) = self
            .tools
            .export
            .as_ref()
            .and_then(|export| Some((export.clone(), export.plan()?)))
        else {
            return;
        };
        self.tools.export = None;
        self.model.update(cx, |app, cx| {
            app.export_history(export, plan, cx);
        });
        cx.notify();
    }

    /// "Save as image": ask for the file, then draw the chart in the background.
    pub fn save_image(&mut self, cx: &mut Context<Self>) {
        let data = self.history_data(cx);
        let chart = self.with_input(cx, |input| {
            HistoryModel::build(input, &self.history, &data, now_s(), PLOT_WIDTH)
        });
        if chart.state != HistoryState::Ready {
            return;
        }
        let title = history_image::title(self.model.read(cx).locale, &self.history);
        let palette = Self::palette(cx);
        self.model.update(cx, |app, cx| {
            app.save_history_image(chart, title, palette, cx);
        });
    }

    /// "Delete data": open the dialog for the shown range and count its rows.
    pub fn open_delete_data(&mut self, cx: &mut Context<Self>) {
        let now = now_s();
        let shown = self
            .history
            .selected
            .iter()
            .filter(|id| !self.history.hidden.contains(*id))
            .cloned()
            .collect();
        self.tools.delete = Some(DeleteUi::new(shown, self.history.window(now), now));
        self.count_delete_data(cx);
    }

    /// The scope of the dialog "Delete data".
    pub fn set_delete_scope(&mut self, all: bool, cx: &mut Context<Self>) {
        if let Some(delete) = &mut self.tools.delete {
            delete.set_scope(all);
            self.count_delete_data(cx);
        }
    }

    fn count_delete_data(&mut self, cx: &mut Context<Self>) {
        let (Some(path), Some(open)) = (
            self.model.read(cx).history_path.clone(),
            &mut self.tools.delete,
        ) else {
            return;
        };
        self.tools.delete_counts += 1;
        let number = self.tools.delete_counts;
        open.count = number;
        let delete = open.clone();
        let count = cx.background_executor().spawn(async move {
            read_count(&path, |db| {
                count_range(db, delete.range, delete.scope().as_deref())
            })
        });
        cx.spawn(async move |this, cx| {
            let rows = count.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(open) = &mut this.tools.delete {
                    open.counted(number, rows);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn confirm_delete_data(&mut self, cx: &mut Context<Self>) {
        let Some(history) = self.model.read(cx).history.clone() else {
            return;
        };
        if let Some(answer) = self.tools.confirm_delete(&history) {
            self.model
                .update(cx, |app, cx| app.await_history(answer, cx));
        }
        cx.notify();
    }

    /// The row under the toolbar while an export runs.
    pub(crate) fn export_progress(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let row = {
            let app = self.model.read(cx);
            export_row(app.locale, app.history_export.as_ref()?)
        };
        let view = cx.entity();
        Some(
            h_flex()
                .w_full()
                .gap(px(12.))
                .child(div().flex_none().child(row.text))
                .child(
                    div().flex_1().min_w_0().child(
                        Progress::new("history-export-progress")
                            .value(f32::from(row.percent))
                            .color(p.accent),
                    ),
                )
                .child(
                    div()
                        .w(px(48.))
                        .flex_none()
                        .text_right()
                        .font_weight(FontWeight::BOLD)
                        .child(row.percent_text),
                )
                .child(
                    Self::small_button("history-export-stop", row.cancel, None).on_click(act(
                        &view,
                        |this, _, cx| {
                            if let Some(running) = &this.model.read(cx).history_export {
                                running.cancel.store(true, Ordering::Relaxed);
                            }
                        },
                    )),
                ),
        )
    }

    /// "Export to CSV": open the dialog for the shown range and the shown Series.
    pub fn open_export(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.model.read(cx).history_path.clone() else {
            return;
        };
        let now = now_s();
        let model = self.history_model(cx);
        let columns = shown_columns(&self.model.read(cx).state, &self.history, &model.series);
        if columns.is_empty() {
            return;
        }
        let export = ExportUi::new(columns, self.history.window(now), now);
        self.tools.export = Some(export.clone());
        let check = cx.background_executor().spawn({
            let export = export.clone();
            async move { read_count(&path, |db| holds_samples(db, &export.request())) }
        });
        cx.spawn(async move |this, cx| {
            let holds = check.await;
            let _ = this.update(cx, |this, cx| {
                // The user can have closed this dialog and opened another one.
                if let Some(open) = &mut this.tools.export
                    && open.range == export.range
                    && open.columns == export.columns
                {
                    open.holds_samples = Some(holds);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// A menu or a dialog of the History screen is open.
    fn history_overlay(&self) -> bool {
        let tools = &self.tools;
        self.history.picker_open
            || tools.menu_open
            || tools.view_menu_open
            || tools.view_dialog.is_some()
            || tools.style.is_some()
            || tools.axes.is_some()
            || tools.notes_open
            || tools.note.is_some()
            || tools.note_menu.is_some()
            || tools.export.is_some()
            || tools.delete.is_some()
    }

    /// The chart takes the focus when it first draws, and again when the last menu or dialog
    /// closed: its keys then work with no click. A chart that still loads takes it later. Every
    /// input of the screen is in a menu or a dialog, so no input loses the focus.
    pub(crate) fn give_focus_to_chart(&mut self, chart: bool, window: &mut Window, cx: &mut App) {
        if self.history_overlay() {
            self.chart_waits_for_focus = true;
        } else if chart && std::mem::take(&mut self.chart_waits_for_focus) {
            self.focus_chart(window, cx);
        }
    }

    /// Close the dialogs of the history: Escape. It does not stop an export.
    pub(crate) fn close_history_dialogs(&mut self) {
        self.tools.view_dialog = None;
        self.tools.axes = None;
        self.tools.note = None;
        self.tools.notes_open = false;
        self.tools.export = None;
        self.tools.delete = None;
        self.settings_ui.confirm = None;
        self.settings_ui.recorded = None;
        self.settings_ui.delete = None;
    }
}
