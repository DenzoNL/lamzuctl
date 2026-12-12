//! The main window: the §8 states and the main screen, rendered from the
//! view-model. All writes go through [`MainView::write`] → view-model →
//! agent thread; agent events come back through [`MainView::on_agent`].

use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::SelectEvent;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyBinding, KeyDownEvent, ParentElement, Render, Role,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, Task, Window, anchored,
    deferred, div, prelude::FluentBuilder as _, px,
};

use lamzu_app::agent::{AgentCmd, AgentEvent, AgentLink};
use lamzu_app::model::{
    Banner, Choice, Number, Phase, RowKey, RowStatus, Screen, StageRow, Stages, ViewModel, led,
};
use lamzu_core::{DpiStage, PerformanceMode, Setting};
use lamzu_ipc::{Change, Link};

use crate::assets::Glyph;
use crate::theme::{
    self, COLUMN_WIDTH, CONTROL_RADIUS, FONT_MONO, LINE_MD, ROW_HEIGHT, SPACE_1, SPACE_2, SPACE_3,
    SPACE_4, SPACE_5, SPACE_6, TEXT_SM,
};
use crate::ui::{self, Look, RowParts, Segment};

gpui_kit::actions!(lamzuctl, [Undo, Redo, Refresh]);

const CONTEXT: &str = "LamzuMain";

/// Key bindings of the main window (SPEC §13).
pub fn bind_keys(cx: &mut App) {
    #[cfg(target_os = "macos")]
    let (undo, redo, refresh) = ("cmd-z", "cmd-shift-z", "cmd-r");
    #[cfg(not(target_os = "macos"))]
    let (undo, redo, refresh) = ("ctrl-z", "ctrl-shift-z", "ctrl-r");
    cx.bind_keys([
        KeyBinding::new(undo, Undo, Some(CONTEXT)),
        KeyBinding::new(redo, Redo, Some(CONTEXT)),
        KeyBinding::new("ctrl-y", Redo, Some(CONTEXT)),
        KeyBinding::new(refresh, Refresh, Some(CONTEXT)),
    ]);
}

/// Stepper writes wait this long after the last step (SPEC §7.1.2).
const STEP_DEBOUNCE: Duration = Duration::from_millis(250);

/// A numeric setting backed by a kit input.
struct NumberField {
    state: Entity<InputState>,
    /// Bumped on each change; a debounced commit only runs if still current.
    generation: u64,
}

/// A choice rendered as a select (sleep, polling with >5 options).
struct ChoiceSelect {
    state: ui::SelectModel,
    labels: Vec<String>,
    _sub: Subscription,
}

/// The inline DPI editor of one stage.
struct DpiEdit {
    stage: u8,
    x: Entity<InputState>,
    y: Option<Entity<InputState>>,
    cancelled: bool,
    _subs: Vec<Subscription>,
}

/// Root view of the main window.
pub struct MainView {
    vm: ViewModel,
    link: Option<AgentLink>,
    focus: FocusHandle,
    stage_focus: FocusHandle,
    stage_cursor: u8,
    dpi_edit: Option<DpiEdit>,
    color_popover: Option<u8>,
    hex: Entity<InputState>,
    debounce: NumberField,
    angle_tune: NumberField,
    sleep: Option<ChoiceSelect>,
    polling_select: Option<ChoiceSelect>,
    timer: Option<Task<()>>,
    _tasks: Vec<Task<()>>,
    _subs: Vec<Subscription>,
}

impl MainView {
    /// A main view fed by `events` from the agent thread behind `link`.
    pub fn new(
        link: Option<AgentLink>,
        events: Option<async_channel::Receiver<AgentEvent>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let debounce = ui::number_state(0, 1., 0., 15., window, cx);
        let angle = ui::number_state(0, 1., -30., 30., window, cx);
        let hex = ui::text_state("", window, cx);
        let mut subs = Vec::new();
        subs.push(Self::watch_number(&debounce, RowKey::Debounce, window, cx));
        subs.push(Self::watch_number(&angle, RowKey::AngleTune, window, cx));
        subs.push(
            cx.subscribe_in(&hex, window, |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.commit_hex(window, cx);
                }
            }),
        );
        // Window focus drives the agent's poll budget (SPEC §4.3).
        subs.push(cx.observe_window_activation(window, |this, window, _| {
            if let Some(link) = &this.link {
                link.send(AgentCmd::Visible(window.is_window_active()));
            }
        }));

        let mut tasks = Vec::new();
        if let Some(rx) = events {
            tasks.push(cx.spawn(async move |this, cx| {
                while let Ok(event) = rx.recv().await {
                    if this.update(cx, |v, cx| v.on_agent(event, cx)).is_err() {
                        break;
                    }
                }
            }));
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            vm: ViewModel::new(),
            link,
            focus,
            stage_focus: cx.focus_handle(),
            stage_cursor: 1,
            dpi_edit: None,
            color_popover: None,
            hex,
            debounce: NumberField {
                state: debounce,
                generation: 0,
            },
            angle_tune: NumberField {
                state: angle,
                generation: 0,
            },
            sleep: None,
            polling_select: None,
            timer: None,
            _tasks: tasks,
            _subs: subs,
        }
    }

    fn watch_number(
        state: &Entity<InputState>,
        key: RowKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Subscription {
        cx.subscribe_in(
            state,
            window,
            move |this, state, ev: &InputEvent, window, cx| {
                let focused = state.read(cx).focus_handle(cx).is_focused(window);
                match ev {
                    InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit_number(key, cx),
                    // Steps from the buttons or arrow keys: debounce.
                    InputEvent::Change if !focused => this.debounce_number(key, window, cx),
                    InputEvent::Change => {}
                    InputEvent::Focus => {
                        this.vm.touch();
                        cx.notify();
                    }
                }
            },
        )
    }

    fn field(&mut self, key: RowKey) -> &mut NumberField {
        match key {
            RowKey::AngleTune => &mut self.angle_tune,
            _ => &mut self.debounce,
        }
    }

    fn debounce_number(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        let field = self.field(key);
        field.generation += 1;
        let generation = field.generation;
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(STEP_DEBOUNCE).await;
            let _ = this.update(cx, |this, cx| {
                if this.field(key).generation == generation {
                    this.commit_number(key, cx);
                }
            });
        });
        self._tasks.push(task);
        self._tasks.retain(|t| !t.is_ready());
    }

    fn commit_number(&mut self, key: RowKey, cx: &mut Context<'_, Self>) {
        let text = self.field(key).state.read(cx).value();
        let Ok(v) = text.trim().parse::<i32>() else {
            cx.notify();
            return;
        };
        let change = match key {
            RowKey::AngleTune => Setting::AngleTune(v.clamp(-30, 30) as i8),
            _ => Setting::Debounce(v.clamp(0, 15) as u8),
        };
        self.write(Change::Setting(change), cx);
    }

    // ------------------------------------------------------------------
    // Agent and timers
    // ------------------------------------------------------------------

    fn on_agent(&mut self, event: AgentEvent, cx: &mut Context<'_, Self>) {
        self.vm.on_event(event, Instant::now());
        self.schedule(cx);
        cx.notify();
    }

    /// Re-render when a spinner should appear, a check fade out or a
    /// highlight end.
    fn schedule(&mut self, cx: &mut Context<'_, Self>) {
        let now = Instant::now();
        let Some(at) = self.vm.next_deadline(now) else {
            self.timer = None;
            return;
        };
        let wait = at.saturating_duration_since(now) + Duration::from_millis(5);
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.schedule(cx);
                cx.notify();
            });
        }));
    }

    /// Send a user change.
    fn write(&mut self, change: Change, cx: &mut Context<'_, Self>) {
        if let Some(out) = self.vm.request(change, Instant::now())
            && let Some(link) = &self.link
        {
            link.send(AgentCmd::Set {
                id: out.id,
                profile: out.profile,
                change: out.change,
            });
        }
        self.schedule(cx);
        cx.notify();
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(out) = self.vm.undo(Instant::now())
            && let Some(link) = &self.link
        {
            link.send(AgentCmd::Set {
                id: out.id,
                profile: out.profile,
                change: out.change,
            });
        }
        self.schedule(cx);
        cx.notify();
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(out) = self.vm.redo(Instant::now())
            && let Some(link) = &self.link
        {
            link.send(AgentCmd::Set {
                id: out.id,
                profile: out.profile,
                change: out.change,
            });
        }
        self.schedule(cx);
        cx.notify();
    }

    fn refresh(&mut self, _: &Refresh, _: &mut Window, cx: &mut Context<'_, Self>) {
        self.retry(cx);
    }

    fn retry(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(link) = &self.link {
            match self.vm.phase() {
                Phase::Unreachable { .. } | Phase::Mismatch => link.send(AgentCmd::Retry),
                _ => link.send(AgentCmd::Refresh),
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Keyboard
    // ------------------------------------------------------------------

    fn text_field_focused(&self, window: &Window, cx: &App) -> bool {
        let mut inputs = vec![&self.debounce.state, &self.angle_tune.state, &self.hex];
        if let Some(e) = &self.dpi_edit {
            inputs.push(&e.x);
            if let Some(y) = &e.y {
                inputs.push(y);
            }
        }
        inputs
            .iter()
            .any(|s| s.read(cx).focus_handle(cx).is_focused(window))
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        // 1..N select a profile, unless a text field is focused (SPEC §13).
        if let Ok(n) = ks.key.parse::<u8>()
            && (1..=9).contains(&n)
            && !self.text_field_focused(window, cx)
            && let Some(screen) = self.vm.screen(Instant::now())
            && n <= screen.profiles.count
        {
            self.write(Change::ActiveProfile(n), cx);
            cx.stop_propagation();
            return;
        }
        if ks.key == "escape" && self.color_popover.is_some() {
            self.color_popover = None;
            cx.notify();
        }
    }

    fn on_stage_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(screen) = self.vm.screen(Instant::now()) else {
            return;
        };
        let n = screen.stages.rows.len() as u8;
        if n == 0 || self.dpi_edit.is_some() {
            return;
        }
        self.stage_cursor = self.stage_cursor.clamp(1, n);
        match ev.keystroke.key.as_str() {
            "up" => self.stage_cursor = self.stage_cursor.saturating_sub(1).max(1),
            "down" => self.stage_cursor = (self.stage_cursor + 1).min(n),
            "home" => self.stage_cursor = 1,
            "end" => self.stage_cursor = n,
            "space" => {
                self.write(
                    Change::Setting(Setting::ActiveDpiStage(self.stage_cursor)),
                    cx,
                );
            }
            "enter" if screen.stages.enabled => {
                let stage = self.stage_cursor;
                self.start_dpi_edit(stage, window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // DPI editing
    // ------------------------------------------------------------------

    fn start_dpi_edit(&mut self, stage: u8, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(screen) = self.vm.screen(Instant::now()) else {
            return;
        };
        let Some(row) = screen.stages.rows.get(usize::from(stage) - 1) else {
            return;
        };
        let s = &screen.stages;
        let (min, max, step) = (
            f64::from(s.min_dpi),
            f64::from(s.max_dpi),
            f64::from(s.step),
        );
        let x = ui::number_state(i32::from(row.dpi.x), step, min, max, window, cx);
        let y = s
            .split
            .then(|| ui::number_state(i32::from(row.dpi.y), step, min, max, window, cx));
        let mut subs = vec![self.watch_dpi(&x, window, cx)];
        if let Some(y) = &y {
            subs.push(self.watch_dpi(y, window, cx));
        }
        x.update(cx, |s, cx| s.focus(window, cx));
        self.vm.touch();
        self.stage_cursor = stage;
        self.dpi_edit = Some(DpiEdit {
            stage,
            x,
            y,
            cancelled: false,
            _subs: subs,
        });
        cx.notify();
    }

    fn watch_dpi(
        &self,
        state: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Subscription {
        cx.subscribe_in(
            state,
            window,
            |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.finish_dpi_edit(true, window, cx),
                InputEvent::Blur => {
                    // Moving between X and Y keeps editing.
                    let still_inside = this.dpi_edit.as_ref().is_some_and(|e| {
                        e.x.read(cx).focus_handle(cx).is_focused(window)
                            || e.y
                                .as_ref()
                                .is_some_and(|y| y.read(cx).focus_handle(cx).is_focused(window))
                    });
                    if !still_inside {
                        this.finish_dpi_edit(true, window, cx);
                    }
                }
                _ => {}
            },
        )
    }

    fn finish_dpi_edit(&mut self, commit: bool, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(edit) = self.dpi_edit.take() else {
            return;
        };
        if commit
            && !edit.cancelled
            && let Some(screen) = self.vm.screen(Instant::now())
        {
            let s = &screen.stages;
            let parse = |e: &Entity<InputState>| -> Option<u16> {
                let v: i64 = e.read(cx).value().trim().parse().ok()?;
                let v = v.clamp(i64::from(s.min_dpi), i64::from(s.max_dpi)) as u16;
                Some(lamzu_core::rules::normalize_dpi(v, s.max_dpi, s.step))
            };
            if let Some(x) = parse(&edit.x) {
                let y = edit.y.as_ref().and_then(parse).unwrap_or(x);
                self.write(
                    Change::Setting(Setting::DpiStageValue {
                        stage: edit.stage,
                        dpi: DpiStage { x, y },
                    }),
                    cx,
                );
            }
        }
        self.stage_focus.focus(window, cx);
        cx.notify();
    }

    fn commit_hex(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(stage) = self.color_popover else {
            return;
        };
        let text = self.hex.read(cx).value();
        if let Some(rgb) = led::parse_hex(&text) {
            self.color_popover = None;
            self.write(Change::Setting(Setting::DpiColor { stage, rgb }), cx);
            self.stage_focus.focus(window, cx);
        }
    }

    fn open_color(
        &mut self,
        stage: u8,
        row: &StageRow,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.vm.touch();
        self.color_popover = Some(stage);
        let hex = row.color.to_hex();
        self.hex.update(cx, |s, cx| s.set_value(hex, window, cx));
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Sync kit-owned input state with the view-model
    // ------------------------------------------------------------------

    fn sync_inputs(&mut self, screen: &Screen, window: &mut Window, cx: &mut Context<'_, Self>) {
        let sync =
            |field: &NumberField, n: &Number, window: &mut Window, cx: &mut Context<'_, Self>| {
                let state = &field.state;
                let focused = state.read(cx).focus_handle(cx).is_focused(window);
                let shown = state.read(cx).value();
                if !focused && shown.trim().parse::<i32>().ok() != Some(n.value) {
                    let v = n.value.to_string();
                    state.update(cx, |s, cx| s.set_value(v, window, cx));
                }
            };
        sync(&self.debounce, &screen.debounce, window, cx);
        if let Some(a) = &screen.angle_tune {
            sync(&self.angle_tune, a, window, cx);
        }
        self.sleep = Self::sync_select(
            self.sleep.take(),
            screen.sleep.as_ref(),
            RowKey::Sleep,
            window,
            cx,
        );
        let polling = (screen.polling.options.len() > 5).then_some(&screen.polling);
        self.polling_select = Self::sync_select(
            self.polling_select.take(),
            polling,
            RowKey::Polling,
            window,
            cx,
        );
    }

    fn sync_select(
        current: Option<ChoiceSelect>,
        choice: Option<&Choice<u16>>,
        key: RowKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<ChoiceSelect> {
        let choice = choice?;
        let labels: Vec<String> = choice.options.iter().map(|o| o.label.clone()).collect();
        if let Some(c) = current.filter(|c| c.labels == labels) {
            ui::select_set(&c.state, choice.selected, window, cx);
            return Some(c);
        }
        let state = ui::select_state(&labels, choice.selected, window, cx);
        let values: Vec<u16> = choice.options.iter().map(|o| o.value).collect();
        let sub = cx.subscribe_in(
            &state,
            window,
            move |this, state, ev: &SelectEvent<Vec<SharedString>>, _, cx| {
                let SelectEvent::Confirm(Some(_)) = ev else {
                    return;
                };
                let Some(ix) = state.read(cx).selected_index(cx).map(|i| i.row) else {
                    return;
                };
                let Some(&v) = values.get(ix) else { return };
                let setting = match key {
                    RowKey::Polling => Setting::PollingRate(v),
                    _ => Setting::SleepTime(v),
                };
                this.write(Change::Setting(setting), cx);
            },
        );
        Some(ChoiceSelect {
            state,
            labels,
            _sub: sub,
        })
    }
}

// ----------------------------------------------------------------------
// Rendering
// ----------------------------------------------------------------------

const ISSUES_URL: &str = "https://github.com/DenzoNL/lamzuctl/issues/new";

/// SPEC §6.1 helper copy.
mod copy {
    pub const POLLING: &str = "Higher rates use more CPU and battery.";
    pub const XY: &str = "Set horizontal and vertical DPI separately.";
    pub const MOTION_SYNC: &str = "Aligns sensor frames with polling. Adds a small fixed delay.";
    pub const ANGLE_SNAP: &str = "Straightens diagonal movement.";
    pub const RIPPLE: &str = "Reduces cursor jitter at low speeds.";
    pub const PERF: &str = "Competition raises sensor performance. Uses more battery.";
    pub const FPS: &str = "Runs the sensor at 20,000 frames per second.";
    pub const DEBOUNCE: &str = "Ignores switch bounce. Higher is safer, lower is faster.";
    pub const ANGLE_TUNE: &str = "Rotates the sensor axis to match your grip.";
    pub const STAGE_EDIT: &str = "Enter saves, Esc cancels.";
}

impl MainView {
    fn header(&self, screen: &Screen, cx: &App) -> Div {
        let tk = theme::tokens(cx);
        let h = &screen.header;
        let up = h.link == Link::Connected;
        let link_label: SharedString = match h.link {
            Link::Connected => h.connection.unwrap_or("Connected").into(),
            Link::Asleep => "Asleep".into(),
            Link::Disconnected => "Disconnected".into(),
        };
        let meta = div()
            .flex()
            .items_center()
            .gap(SPACE_4)
            .text_color(tk.muted())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(SPACE_2)
                    .child(ui::link_dot(up, cx))
                    .child(link_label),
            )
            .when_some(h.battery, |d, b| {
                d.child(
                    div()
                        .id("battery")
                        .flex()
                        .items_center()
                        .gap(SPACE_1)
                        .text_color(tk.text())
                        .when(!up, |d| d.opacity(0.5))
                        .role(Role::Label)
                        .aria_label(format!(
                            "Battery {}%{}",
                            b.percent,
                            if b.charging { ", charging" } else { "" }
                        ))
                        .child(ui::icon_sized(
                            ui::battery_glyph(b.percent, b.charging),
                            theme::ICON_SIZE,
                            tk.text(),
                        ))
                        .child(ui::value(format!("{}%", b.percent))),
                )
            })
            .when_some(h.firmware.clone(), |d, fw| d.child(ui::value(fw)));
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(SPACE_4)
            .min_h(ROW_HEIGHT)
            .child(ui::title(h.model.clone()))
            .child(meta)
    }

    fn profile_bar(&self, screen: &Screen, cx: &mut Context<'_, Self>) -> Div {
        let p = &screen.profiles;
        let segs: Vec<Segment> = (1..=p.count)
            .map(|n| Segment {
                label: n.to_string().into(),
                enabled: true,
            })
            .collect();
        let this = cx.entity().downgrade();
        let control = ui::segmented(
            "profile",
            "Onboard profile",
            &segs,
            Some(usize::from(p.active.saturating_sub(1))),
            p.enabled,
            true,
            Look::Live,
            move |ix, _, cx| {
                let _ = this.update(cx, |v, cx| v.write(Change::ActiveProfile(ix as u8 + 1), cx));
            },
            cx,
        );
        div().py(SPACE_4).child(ui::row(
            RowParts::new("Profile")
                .helper("Stored on mouse")
                .meta(&p.meta),
            control,
            cx,
        ))
    }

    fn stage_row(
        &self,
        row: &StageRow,
        stages: &Stages,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tk = theme::tokens(cx);
        let stage = row.stage;
        let editing = self.dpi_edit.as_ref().filter(|e| e.stage == stage);
        let cursor = self.stage_cursor == stage
            && self.stage_focus.is_focused(window)
            && window.last_input_was_keyboard();
        let group: SharedString = format!("stage-{stage}").into();
        let this = cx.entity().downgrade();

        let swatch_this = this.clone();
        let row_for_popover = row.clone();
        let swatch = div()
            .id(("swatch", usize::from(stage)))
            .role(Role::Button)
            .aria_label(format!("Stage {stage} LED colour"))
            .relative()
            .p(px(3.))
            .rounded(px(4.))
            .when(stages.enabled, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(tk.border()))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        let r = row_for_popover.clone();
                        let _ = swatch_this.update(cx, |v, cx| v.open_color(stage, &r, window, cx));
                    })
            })
            .child(ui::led_swatch(row.swatch, cx))
            .when(self.color_popover == Some(stage), |d| {
                d.child(self.color_popover_el(stage, row, cx))
            });

        let label = div()
            .flex()
            .items_center()
            .gap(SPACE_3)
            .child(ui::radio_dot(row.active, cx))
            .child(swatch)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(SPACE_2)
                            .line_height(LINE_MD)
                            .child(format!("Stage {stage}"))
                            .when(row.active, |d| {
                                d.child(
                                    div()
                                        .text_size(TEXT_SM)
                                        .text_color(tk.muted())
                                        .child("Active"),
                                )
                            }),
                    )
                    .when(editing.is_some(), |d| {
                        d.child(ui::muted(copy::STAGE_EDIT, cx))
                    })
                    .when_some(
                        match &row.meta.status {
                            RowStatus::Failed { reason } => Some(reason.clone()),
                            _ => None,
                        },
                        |d, r| d.child(ui::failure_line(&r, cx)),
                    ),
            );

        let value: AnyElement = match editing {
            Some(e) => div()
                .flex()
                .items_center()
                .gap(SPACE_2)
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        if let Some(e) = &mut this.dpi_edit {
                            e.cancelled = true;
                        }
                        this.finish_dpi_edit(false, window, cx);
                        cx.stop_propagation();
                    }
                }))
                .when(e.y.is_some(), |d| d.child(ui::muted("X", cx)))
                .child(ui::number_field(
                    &e.x,
                    None,
                    format!("Stage {stage} DPI"),
                    px(88.),
                ))
                .when_some(e.y.as_ref(), |d, y| {
                    d.child(ui::muted("Y", cx)).child(ui::number_field(
                        y,
                        None,
                        format!("Stage {stage} vertical DPI"),
                        px(88.),
                    ))
                })
                .child(
                    div()
                        .w(px(24.))
                        .text_size(TEXT_SM)
                        .text_color(tk.muted())
                        .font_family(FONT_MONO)
                        .child("DPI"),
                )
                .into_any_element(),
            None => {
                let edit_this = this.clone();
                let remove_this = this.clone();
                let remaining: Vec<DpiStage> = stages
                    .rows
                    .iter()
                    .filter(|r| r.stage != stage)
                    .map(|r| r.dpi)
                    .collect();
                div()
                    .flex()
                    .items_center()
                    .gap(SPACE_1)
                    .children(ui::row_status(&row.meta.status, true, cx))
                    .when(stages.enabled, |d| {
                        d.child(
                            ui::icon_button(
                                ("edit", usize::from(stage)),
                                Glyph::Pencil,
                                format!("Edit stage {stage}"),
                                move |_, window, cx| {
                                    let _ = edit_this
                                        .update(cx, |v, cx| v.start_dpi_edit(stage, window, cx));
                                },
                                cx,
                            )
                            .invisible()
                            .group_hover(group.clone(), |s| s.visible()),
                        )
                    })
                    .when(stages.can_remove, |d| {
                        d.child(
                            ui::icon_button(
                                ("remove", usize::from(stage)),
                                Glyph::X,
                                format!("Remove stage {stage}"),
                                move |_, _, cx| {
                                    let stages = remaining.clone();
                                    let _ = remove_this.update(cx, |v, cx| {
                                        v.write(Change::Setting(Setting::DpiStages(stages)), cx)
                                    });
                                },
                                cx,
                            )
                            .invisible()
                            .group_hover(group.clone(), |s| s.visible()),
                        )
                    })
                    .child(
                        div()
                            .w(px(96.))
                            .text_right()
                            .font_family(FONT_MONO)
                            .when(row.active, |d| d.font_weight(FontWeight::MEDIUM))
                            .child(lamzu_app::model::format::dpi_value(row.dpi)),
                    )
                    .child(
                        div()
                            .w(px(24.))
                            .text_size(TEXT_SM)
                            .text_color(tk.muted())
                            .font_family(FONT_MONO)
                            .child("DPI"),
                    )
                    .into_any_element()
            }
        };

        let click_this = this.clone();
        let el = div()
            .id(("stage", usize::from(stage)))
            .group(group)
            .role(Role::RadioButton)
            .aria_label(format!(
                "Stage {stage}, {} DPI",
                lamzu_app::model::format::dpi_value(row.dpi)
            ))
            .aria_selected(row.active)
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap(SPACE_4)
            .min_h(ROW_HEIGHT)
            .py(px(2.))
            .mx(-SPACE_2)
            .px(SPACE_2)
            .rounded(CONTROL_RADIUS)
            .when(row.active, |d| d.bg(tk.subtle()))
            .when(row.meta.highlight, |d| d.bg(tk.highlight()))
            .when(stages.enabled, |d| {
                d.cursor_pointer().hover(|s| s.bg(tk.subtle())).on_click(
                    move |ev: &ClickEvent, window, cx| {
                        let _ = click_this.update(cx, |v, cx| {
                            v.stage_cursor = stage;
                            v.stage_focus.focus(window, cx);
                            if ev.click_count() >= 2 {
                                v.start_dpi_edit(stage, window, cx);
                            } else {
                                v.write(Change::Setting(Setting::ActiveDpiStage(stage)), cx);
                            }
                        });
                    },
                )
            })
            .child(label)
            .child(value);
        let el = ui::ring(el, cursor, window, cx);
        el.into_any_element()
    }

    fn color_popover_el(
        &self,
        stage: u8,
        row: &StageRow,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tk = theme::tokens(cx);
        let presets = led::PRESETS.iter().map(|p| {
            let this = cx.entity().downgrade();
            let selected = p.device == row.color;
            let rgb = p.device;
            div()
                .id(SharedString::from(format!("preset-{}", p.name)))
                .role(Role::RadioButton)
                .aria_label(p.name)
                .aria_selected(selected)
                .p(px(3.))
                .rounded(px(5.))
                .border_1()
                .border_color(if selected {
                    tk.accent()
                } else {
                    gpui_kit::transparent_black()
                })
                .cursor_pointer()
                .hover(|s| s.bg(tk.subtle()))
                .child(
                    div()
                        .size(px(16.))
                        .rounded(px(3.))
                        .bg(theme::hsla(p.swatch)),
                )
                .on_click(move |_, _, cx| {
                    let _ = this.update(cx, |v, cx| {
                        v.color_popover = None;
                        v.write(Change::Setting(Setting::DpiColor { stage, rgb }), cx);
                    });
                })
        });
        let close = cx.entity().downgrade();
        deferred(
            anchored().child(
                div()
                    .id("color-popover")
                    .occlude()
                    .mt(px(20.))
                    .p(SPACE_3)
                    .flex()
                    .flex_col()
                    .gap(SPACE_2)
                    .bg(tk.surface())
                    .border_1()
                    .border_color(tk.border_strong())
                    .rounded(px(8.))
                    .shadow_md()
                    .on_mouse_down_out(move |_, _, cx| {
                        let _ = close.update(cx, |v, cx| {
                            v.color_popover = None;
                            cx.notify();
                        });
                    })
                    .child(ui::muted(format!("Stage {stage} LED"), cx))
                    .child(div().flex().gap(SPACE_1).children(presets))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(SPACE_2)
                            .child(ui::muted("Hex", cx))
                            .child(ui::text_field(&self.hex, px(96.))),
                    ),
            ),
        )
        .with_priority(1)
        .into_any_element()
    }

    fn sensitivity(&self, screen: &Screen, window: &mut Window, cx: &mut Context<'_, Self>) -> Div {
        let s = &screen.stages;
        let rows: Vec<AnyElement> = s
            .rows
            .iter()
            .map(|r| self.stage_row(r, s, window, cx))
            .collect();
        let this = cx.entity().downgrade();
        let next = s.rows.len() as u8 + 1;
        let list = div()
            .id("stages")
            .track_focus(&self.stage_focus)
            .role(Role::RadioGroup)
            .aria_label("DPI stages")
            .key_context("StageList")
            .on_key_down(cx.listener(Self::on_stage_key))
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(rows);
        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .min_h(ROW_HEIGHT)
            .when(s.can_add, |d| {
                d.child(ui::text_button(
                    "add-stage",
                    "Add stage",
                    Some(Glyph::Plus),
                    Look::Live,
                    move |_, _, cx| {
                        let _ = this.update(cx, |v, cx| {
                            v.write(Change::Setting(Setting::DpiStageCount(next)), cx)
                        });
                    },
                    window,
                    cx,
                ))
            })
            .when(!s.can_add, |d| d.child(div()))
            .children(ui::row_status(&s.meta.status, true, cx))
            .child(
                ui::value(format!("{}–{} DPI, step {}", s.min_dpi, s.max_dpi, s.step))
                    .text_size(TEXT_SM)
                    .text_color(theme::tokens(cx).muted()),
            );
        let mut sec = ui::section("Sensitivity", cx).child(list).child(footer);
        if let RowStatus::Failed { reason } = &s.meta.status {
            sec = sec.child(ui::failure_line(reason, cx));
        }
        if let Some(xy) = &screen.xy_split {
            let this = cx.entity().downgrade();
            sec = sec.child(ui::row(
                RowParts::new("X/Y split").helper(copy::XY).meta(&xy.meta),
                ui::switch(
                    "xy-split",
                    "X/Y split",
                    xy.on,
                    xy.enabled,
                    move |on, _, cx| {
                        let _ = this.update(cx, |v, cx| {
                            v.write(Change::Setting(Setting::XySplit(on)), cx)
                        });
                    },
                ),
                cx,
            ));
        }
        sec
    }

    fn segmented_choice<T: Copy + 'static>(
        &self,
        id: &'static str,
        name: &'static str,
        choice: &Choice<T>,
        to_setting: fn(T) -> Setting,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let segs: Vec<Segment> = choice
            .options
            .iter()
            .map(|o| Segment {
                label: o.label.clone().into(),
                enabled: true,
            })
            .collect();
        let values: Vec<T> = choice.options.iter().map(|o| o.value).collect();
        let this = cx.entity().downgrade();
        ui::segmented(
            id,
            name,
            &segs,
            choice.selected,
            choice.enabled,
            true,
            Look::Live,
            move |ix, _, cx| {
                let v = values[ix];
                let _ = this.update(cx, |view, cx| {
                    view.write(Change::Setting(to_setting(v)), cx)
                });
            },
            cx,
        )
    }

    fn toggle_row(
        &self,
        id: &'static str,
        label: &'static str,
        helper: &'static str,
        toggle: &lamzu_app::model::Toggle,
        to_setting: fn(bool) -> Setting,
        cx: &mut Context<'_, Self>,
    ) -> Div {
        let this = cx.entity().downgrade();
        ui::row(
            RowParts::new(label)
                .helper(helper)
                .reason(toggle.reason)
                .meta(&toggle.meta),
            ui::switch(id, label, toggle.on, toggle.enabled, move |on, _, cx| {
                let _ = this.update(cx, |v, cx| v.write(Change::Setting(to_setting(on)), cx));
            }),
            cx,
        )
    }

    fn performance(&self, screen: &Screen, cx: &mut Context<'_, Self>) -> Div {
        let polling: AnyElement = match &self.polling_select {
            Some(sel) => ui::select(&sel.state, "Polling rate", screen.polling.enabled),
            None => self.segmented_choice(
                "polling",
                "Polling rate",
                &screen.polling,
                Setting::PollingRate,
                cx,
            ),
        };
        ui::section("Performance", cx)
            .child(ui::row(
                RowParts::new("Polling rate")
                    .helper(copy::POLLING)
                    .meta(&screen.polling.meta),
                polling,
                cx,
            ))
            .child(ui::row(
                RowParts::new("Lift-off distance").meta(&screen.lift_off.meta),
                self.segmented_choice(
                    "lod",
                    "Lift-off distance",
                    &screen.lift_off,
                    Setting::LiftOff,
                    cx,
                ),
                cx,
            ))
            .child(ui::row(
                RowParts::new("Debounce")
                    .helper(copy::DEBOUNCE)
                    .meta(&screen.debounce.meta),
                ui::stepper(
                    &self.debounce.state,
                    "ms",
                    "Debounce",
                    screen.debounce.enabled,
                ),
                cx,
            ))
    }

    fn sensor(&self, screen: &Screen, cx: &mut Context<'_, Self>) -> Div {
        let mut sec = ui::section("Sensor", cx)
            .child(self.toggle_row(
                "motion-sync",
                "Motion sync",
                copy::MOTION_SYNC,
                &screen.motion_sync,
                Setting::MotionSync,
                cx,
            ))
            .child(self.toggle_row(
                "angle-snap",
                "Angle snapping",
                copy::ANGLE_SNAP,
                &screen.angle_snap,
                Setting::AngleSnap,
                cx,
            ))
            .child(self.toggle_row(
                "ripple",
                "Ripple control",
                copy::RIPPLE,
                &screen.ripple,
                Setting::Ripple,
                cx,
            ));
        if let Some(a) = &screen.angle_tune {
            sec = sec.child(ui::row(
                RowParts::new("Angle tune")
                    .helper(copy::ANGLE_TUNE)
                    .meta(&a.meta),
                ui::stepper(&self.angle_tune.state, "°", "Angle tune", a.enabled),
                cx,
            ));
        }
        sec = sec.child(ui::row(
            RowParts::new("Sensor mode")
                .helper(copy::PERF)
                .meta(&screen.perf_mode.meta),
            self.segmented_choice::<PerformanceMode>(
                "perf",
                "Sensor mode",
                &screen.perf_mode,
                Setting::PerformanceMode,
                cx,
            ),
            cx,
        ));
        if let Some(fps) = &screen.fps20k {
            sec = sec.child(self.toggle_row(
                "fps20k",
                "20K FPS",
                copy::FPS,
                fps,
                Setting::Fps20k,
                cx,
            ));
        }
        sec
    }

    fn power(&self, screen: &Screen, cx: &mut Context<'_, Self>) -> Option<Div> {
        let sleep = screen.sleep.as_ref()?;
        let sel = self.sleep.as_ref()?;
        Some(ui::section("Power", cx).child(ui::row(
            RowParts::new("Sleep after").meta(&sleep.meta),
            ui::select(&sel.state, "Sleep after", sleep.enabled),
            cx,
        )))
    }

    fn footer(&self, screen: Option<&Screen>, cx: &App) -> Div {
        let tk = theme::tokens(cx);
        let left = match screen {
            Some(s) if s.read_only => "Read-only until the mouse answers again",
            Some(_) => "Changes are written to the mouse as you make them",
            None => "",
        };
        div()
            .flex_none()
            .h(ROW_HEIGHT)
            .flex()
            .justify_center()
            .border_t_1()
            .border_color(tk.border())
            .text_size(TEXT_SM)
            .text_color(tk.muted())
            .child(
                div()
                    .w(COLUMN_WIDTH)
                    .max_w_full()
                    .px(SPACE_4)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(left)
                    .when_some(screen, |d, s| d.child(ui::value(s.header.usb_ids.clone()))),
            )
    }

    fn main_screen(
        &mut self,
        screen: &Screen,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Div {
        let tk = theme::tokens(cx);
        let mut col = div().flex().flex_col().child(self.header(screen, cx));
        if screen.header.unknown_model {
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(SPACE_2)
                    .child(ui::muted(
                        "Unknown model: showing only the common settings.",
                        cx,
                    ))
                    .child(ui::text_button(
                        "report",
                        "Report this model",
                        None,
                        Look::Live,
                        |_, _, cx| cx.open_url(ISSUES_URL),
                        window,
                        cx,
                    )),
            );
        }
        if let Some(b) = screen.banner {
            let glyph = match b {
                Banner::Asleep => Glyph::Moon,
                Banner::Disconnected => Glyph::Unplug,
            };
            col = col.child(ui::banner(glyph, b.text(), cx));
        }
        let mut pane = div()
            .flex()
            .flex_col()
            .child(self.profile_bar(screen, cx))
            .child(self.sensitivity(screen, window, cx))
            .child(self.performance(screen, cx))
            .child(self.sensor(screen, cx));
        if let Some(p) = self.power(screen, cx) {
            pane = pane.child(p);
        }
        let _ = tk;
        col.child(pane.when(screen.read_only, |d| d.opacity(0.5)))
    }

    fn state_screen(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> Div {
        let retry = |label: &'static str, cx: &mut Context<'_, Self>| {
            let this = cx.entity().downgrade();
            ui::button("retry", label, Some(Glyph::RotateCw), move |_, _, cx| {
                let _ = this.update(cx, |v, cx| v.retry(cx));
            })
        };
        let tk = theme::tokens(cx);
        match self.vm.phase().clone() {
            Phase::Connecting => div().child(
                div()
                    .flex()
                    .items_center()
                    .gap(SPACE_2)
                    .pt(SPACE_6)
                    .text_color(tk.muted())
                    .child(ui::spinner("connecting", cx))
                    .child("Starting lamzuctl agent…"),
            ),
            Phase::Unreachable { reason } => ui::empty_state(
                Some(Glyph::CircleAlert),
                "Can't reach the lamzuctl agent",
                vec![
                    reason.into(),
                    "The agent owns the mouse; this window talks to it.".into(),
                ],
                Some(retry("Retry", cx)),
                cx,
            ),
            Phase::Mismatch => ui::empty_state(
                Some(Glyph::CircleAlert),
                "Restart lamzuctl",
                vec![
                    "This version of lamzuctl doesn't match the running agent. Restart lamzuctl."
                        .into(),
                ],
                Some(retry("Try again", cx)),
                cx,
            ),
            Phase::NoDevice => {
                let mut body: Vec<SharedString> = vec![
                    "Plug in the receiver, or connect the mouse with its USB-C cable. lamzuctl keeps looking."
                        .into(),
                ];
                if cfg!(target_os = "linux") {
                    body.push(
                        "On Linux the mouse needs the udev rule: sudo cp 70-lamzu.rules /etc/udev/rules.d/ && sudo udevadm trigger"
                            .into(),
                    );
                }
                ui::empty_state(
                    Some(Glyph::Mouse),
                    "No Lamzu mouse or receiver found",
                    body,
                    Some(retry("Retry", cx)),
                    cx,
                )
            }
            Phase::Device => {
                // A device, but its settings were never read (asleep since
                // the agent started).
                let _ = window;
                ui::empty_state(
                    Some(Glyph::Moon),
                    "Mouse is asleep",
                    vec!["Move it to wake it. Its settings appear once it answers.".into()],
                    None,
                    cx,
                )
            }
        }
    }
}

impl Focusable for MainView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let tk = theme::tokens(cx);
        let screen = match self.vm.phase() {
            Phase::Device => self.vm.screen(Instant::now()),
            _ => None,
        };
        if let Some(s) = &screen {
            self.sync_inputs(s, window, cx);
            if !s.stages.enabled && self.dpi_edit.is_some() {
                self.dpi_edit = None;
            }
        } else {
            self.dpi_edit = None;
            self.color_popover = None;
        }
        let body = match &screen {
            Some(s) => self.main_screen(s, window, cx),
            None => self.state_screen(window, cx),
        };
        div()
            .id("main")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::refresh))
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .bg(tk.bg())
            .text_color(tk.text())
            .font_family(theme::FONT_SANS)
            .text_size(theme::TEXT_MD)
            .line_height(LINE_MD)
            .child(
                div()
                    .id("scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .w(COLUMN_WIDTH)
                            .max_w_full()
                            .px(SPACE_4)
                            .pt(SPACE_5)
                            .pb(SPACE_6)
                            .child(body),
                    ),
            )
            .when(screen.is_some(), |d| {
                d.child(self.footer(screen.as_ref(), cx))
            })
    }
}
