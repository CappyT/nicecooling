//! What the text inputs and the sliders of the screens do.

use gpui::{Context, Entity, Window};
use gpui_component::input::{InputEvent, InputState};

use crate::command::Command;
use crate::history::notes::MAX_TEXT;
use crate::history::views::MAX_NAME;
use crate::screen_view::{InputKey, ScreenView, with_screen_input};
use crate::screens::history_tools::ViewDialog;

/// A number as the user types it: a comma or a point.
pub(crate) fn parse(text: &str) -> Option<f64> {
    text.trim().replace(',', ".").parse().ok()
}

/// The text of an input of `max` characters at most: the input loses the characters after them.
fn cut_input(
    state: &Entity<InputState>,
    value: String,
    max: usize,
    window: &mut Window,
    cx: &mut Context<ScreenView>,
) -> String {
    let Some((end, _)) = value.char_indices().nth(max) else {
        return value;
    };
    let text = value[..end].to_owned();
    let kept = text.clone();
    state.update(cx, |input, cx| input.set_value(kept, window, cx));
    text
}

impl ScreenView {
    fn number_of(&self, key: &InputKey, cx: &Context<Self>) -> Option<f64> {
        parse(self.inputs.get(key)?.read(cx).value().as_ref())
    }

    /// Commit the text of the edited input, as its `Blur` does.
    pub(crate) fn leave_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.edited.clone()
            && let Some(state) = self.inputs.get(&key).cloned()
        {
            self.on_input(&key, &state, &InputEvent::Blur, window, cx);
        }
    }

    /// Send a rename, unless it leaves the name as it is. An empty name of a Channel or a
    /// sensor asks for the Board file name.
    fn send_rename(&self, command: Option<Command>, cx: &Context<Self>) {
        let Some(command) = command else { return };
        let snapshot = self.state(cx).snapshot;
        let same = |name: &str, current: &str, default: &str| {
            name == current || (name.is_empty() && current == default)
        };
        let unchanged = match &command {
            Command::SetChannelName { channel, name } => snapshot
                .channels
                .get(channel)
                .is_some_and(|c| same(name, &c.name, &c.default_name)),
            Command::SetSensorName { sensor, name } => snapshot
                .sensors
                .get(sensor)
                .is_some_and(|s| same(name, &s.name, &s.default_name)),
            Command::SetLoopName { loop_id, name } => snapshot
                .loops
                .iter()
                .any(|l| l.id == *loop_id && l.name == *name),
            Command::SetProfileName { profile, name } => snapshot
                .profiles
                .iter()
                .any(|p| p.id == *profile && p.name == *name),
            _ => false,
        };
        if !unchanged {
            self.send(command);
        }
    }

    /// Escape in a rename input: close its popover and drop the typed text.
    pub(crate) fn drop_rename(&mut self, key: &InputKey) {
        match key {
            InputKey::SensorRename => self.sensors.rename = None,
            InputKey::ChannelRename => self.channels.rename = None,
            InputKey::LoopRename => self.loops.rename = None,
            InputKey::DashboardRename => self.dashboards.drop_rename(),
            InputKey::ProfileRename => self.profiles.rename = None,
            InputKey::Network(_) => self.network.refused = None,
            InputKey::Graph(_) => {
                if let Some(host) = self.graph_editor.as_mut() {
                    host.ui.cancel_field();
                }
            }
            _ => {}
        }
    }

    pub(crate) fn on_input(
        &mut self,
        key: &InputKey,
        state: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = state.read(cx).value().to_string();
        let enter = matches!(event, InputEvent::PressEnter { .. });
        let changes = matches!(event, InputEvent::Change);
        // `Blur` commits typed text only, and once: `leave_input` and gpui both send it.
        let edited = self.edited.as_ref() == Some(key);
        let commits = enter || (edited && matches!(event, InputEvent::Blur));
        if changes && !edited {
            // A fast user types here before a frame committed the input that they left.
            self.leave_input(window, cx);
            self.edited = Some(key.clone());
        } else if commits && edited {
            self.edited = None;
        }
        match key {
            InputKey::SensorSearch if changes => self.sensors.search = value,
            InputKey::SeriesColor if commits => {
                if let Some(style) = &mut self.tools.style {
                    style.set_custom_color(&mut self.history, &value);
                }
            }
            InputKey::AxisLimit(unit, limit) if commits && edited => {
                if let Some(axes) = &mut self.tools.axes {
                    axes.set_limit(&mut self.history, unit, *limit, &value);
                }
            }
            InputKey::NoteText if changes => {
                let text = cut_input(state, value, MAX_TEXT, window, cx);
                if let Some(note) = &mut self.tools.note {
                    note.text = text;
                }
            }
            InputKey::NoteText if enter => self.save_note(cx),
            InputKey::ViewName if changes => {
                let name = cut_input(state, value, MAX_NAME, window, cx);
                if let Some(ViewDialog::SaveAs(text) | ViewDialog::Rename(text)) =
                    &mut self.tools.view_dialog
                {
                    *text = name;
                }
            }
            InputKey::ViewName if enter => {
                let named = matches!(
                    self.tools.view_dialog,
                    Some(ViewDialog::SaveAs(_) | ViewDialog::Rename(_))
                );
                if named {
                    self.confirm_view_dialog(cx);
                }
            }
            InputKey::RecordedSearch if changes => {
                if let Some(search) = self.settings_ui.recorded.as_mut() {
                    *search = value;
                }
            }
            InputKey::SensorRename => {
                if changes && let Some(rename) = self.sensors.rename.as_mut() {
                    rename.1 = value;
                } else if commits {
                    let command = self.sensors.rename_command();
                    self.send_rename(command, cx);
                }
            }
            InputKey::DerivedName if changes => {
                if let Some(editor) = self.sensors.editor.as_mut() {
                    editor.name = value;
                }
            }
            InputKey::ChannelRename => {
                if changes && let Some(rename) = self.channels.rename.as_mut() {
                    rename.1 = value;
                } else if commits {
                    let command = self.channels.rename_command();
                    self.send_rename(command, cx);
                }
            }
            InputKey::LoopRename => {
                if changes && let Some(rename) = self.loops.rename.as_mut() {
                    rename.1 = value;
                } else if commits {
                    let command = self.loops.rename_command();
                    self.send_rename(command, cx);
                }
            }
            InputKey::ProfileRename => {
                if changes && let Some(rename) = self.profiles.rename.as_mut() {
                    rename.1 = value;
                } else if commits {
                    let command = self.profiles.rename_command();
                    self.send_rename(command, cx);
                }
            }
            InputKey::DashboardRename => {
                if changes && self.dashboards.rename.is_some() {
                    let text =
                        crate::screens::dashboards::cut(&value, crate::dashboards::MAX_NAME_CHARS);
                    if text != value {
                        let text = text.clone();
                        state.update(cx, |input, cx| input.set_value(text, window, cx));
                    }
                    self.dashboards.rename = Some(text);
                } else if commits {
                    self.rename_dashboard(enter, window, cx);
                }
            }
            InputKey::TileTitle
            | InputKey::TileText
            | InputKey::TileMinimum
            | InputKey::TileMaximum
            | InputKey::TileWarning
            | InputKey::TileAlarm
                if changes =>
            {
                self.on_tile_input(key, value, state, window, cx);
            }
            InputKey::RuleDelay | InputKey::ProfileDwell if commits => {
                if let Some(number) = parse(&value).filter(|n| *n >= 0.0) {
                    let state = self.state(cx);
                    let number = number.round() as u32;
                    let command = if *key == InputKey::RuleDelay {
                        self.profiles.set_timing(&state, Some(number), None)
                    } else {
                        self.profiles.set_timing(&state, None, Some(number))
                    };
                    let unchanged = matches!(
                        &command,
                        Command::SetRuleTiming { rule_delay_s, dwell_s }
                            if *rule_delay_s == state.snapshot.rule_delay_s
                                && *dwell_s == state.snapshot.dwell_s
                    );
                    if !unchanged {
                        self.send(command);
                    }
                }
            }
            InputKey::RuleField(field) if changes => {
                if let Some(rule) = self.profiles.rule_draft() {
                    crate::screens::profiles::set_rule_field(rule, field, &value);
                }
            }
            InputKey::ResponseDelay(event) if commits => {
                if let Some(seconds) = parse(&value).filter(|n| *n >= 0.0) {
                    let state = self.state(cx);
                    let (event, source) = event.split_once('@').unwrap_or((event, ""));
                    let current = state
                        .snapshot
                        .responses
                        .iter()
                        .find(|r| r.event == event && r.source == source);
                    if let Some(rule) = current
                        && rule.delay_s != seconds.round() as u32
                    {
                        self.send(Command::SetAlarmResponse {
                            event: event.to_owned(),
                            source: source.to_owned(),
                            response: rule.response,
                            delay_s: seconds.round() as u32,
                        });
                    }
                }
            }
            InputKey::CurvePoint(channel, index, which) if commits => {
                let state = self.state(cx);
                let command = if *index == usize::MAX {
                    let Some(number) = parse(&value) else { return };
                    let current = self.channels.current(&state).map(|c| c.curve.clone());
                    let draft = self.channels.draft.as_ref();
                    let (smoothing, step) = draft.map_or_else(
                        || current.map_or((0.0, 0.0), |c| (c.smoothing_s, c.step_limit)),
                        |d| (d.smoothing_s, d.step_limit),
                    );
                    if *which == 0 && number != smoothing {
                        self.channels.set_smoothing(&state, number)
                    } else if *which == 1 && number != step {
                        self.channels.set_step_limit(&state, number)
                    } else {
                        None
                    }
                } else {
                    let x = self.number_of(&InputKey::CurvePoint(channel.clone(), *index, 0), cx);
                    let y = self.number_of(&InputKey::CurvePoint(channel.clone(), *index, 1), cx);
                    match (x, y) {
                        (Some(x), Some(y)) => self.channels.set_point(&state, *index, x, y),
                        _ => None,
                    }
                };
                if let Some(command) = command {
                    self.send(command);
                }
            }
            InputKey::FixedDuty(channel) if commits => {
                let state = self.state(cx);
                let current = state.snapshot.channels.get(channel).map(|c| c.fixed_duty);
                if let Some(duty) = parse(&value).filter(|duty| Some(duty.round()) != current) {
                    let model = self.model.clone();
                    let command = with_screen_input(&model, cx, |input| {
                        self.channels.set_fixed_duty(input, duty)
                    });
                    if let Some(command) = command {
                        self.send(command);
                    }
                }
            }
            InputKey::CalibrationCell(loop_id, row, _) if commits => {
                let rpm = self.number_of(&InputKey::CalibrationCell(loop_id.clone(), *row, 0), cx);
                let flow = self.number_of(&InputKey::CalibrationCell(loop_id.clone(), *row, 1), cx);
                if let (Some(rpm), Some(flow)) = (rpm, flow) {
                    let model = self.model.clone();
                    let command = with_screen_input(&model, cx, |input| {
                        self.loops
                            .calibration
                            .set_row(input, loop_id, *row, rpm, flow)
                    });
                    if let Some(command) = command {
                        self.send(command);
                    }
                }
            }
            InputKey::Ls(name) => self.on_ls_input(name, &value, changes, commits, cx),
            InputKey::Graph(field) => {
                self.on_graph_input(field, &value, changes, commits, state, window, cx);
            }
            // Enter commits a password input that the user did not type in: empty clears.
            InputKey::Network(field) if commits && (edited || field.is_password()) => {
                self.commit_network(*field, &value, state, window, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    /// A slider reports the value when the user releases it.
    pub(crate) fn on_slider(&mut self, key: &str, value: f32, cx: &mut Context<Self>) {
        let duty = f64::from(value).round();
        if let Some(name) = key.strip_prefix("ls:") {
            self.on_ls_slider(name, f64::from(value), cx);
        } else if let Some(loop_id) = key.strip_prefix("floor:") {
            self.send(Command::SetPumpFloor {
                loop_id: loop_id.to_owned(),
                duty,
            });
        } else if key == "first-run-floor" {
            self.first_run.floor = Some(duty);
        } else if key.starts_with("fixed:") {
            let model = self.model.clone();
            let command = with_screen_input(&model, cx, |input| {
                self.channels.set_fixed_duty(input, duty)
            });
            if let Some(command) = command {
                self.send(command);
            }
        }
        cx.notify();
    }
}
