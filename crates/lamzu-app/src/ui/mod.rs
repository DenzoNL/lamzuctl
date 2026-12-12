//! Our thin component layer over gpui-kit (SPEC §14).
//!
//! Screens build UI only from this module and plain gpui layout (`div()`),
//! never from `gpui_kit::component` directly, so a gpui-kit upgrade touches
//! this module only. Each function bakes in the §12 visual rules (mono value
//! font, 28 px rows, 4 px grid, muted helper text, one accent), so screens
//! can't drift from them.
//!
//! Interactive components take a [`Look`] so the `--gallery` window can show
//! hover and focus without a pointer; screens pass [`Look::Live`].

pub mod stage;

use std::time::Duration;

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputState, NumberInput};
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, ThemeStyled as _};
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, ClickEvent, Div, ElementId,
    Entity, FocusHandle, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    Role, SharedString, StatefulInteractiveElement as _, Styled, Svg, Transformation, Window, div,
    percentage, prelude::FluentBuilder as _, px, svg,
};

use crate::assets::Glyph;
use crate::theme::{
    self, CONTROL_HEIGHT, CONTROL_RADIUS, FONT_MONO, ICON_SIZE, ICON_SIZE_SM, LINE_MD, LINE_SM,
    ROW_HEIGHT, SPACE_1, SPACE_2, SPACE_3, TEXT_LG, TEXT_MD, TEXT_SM, Tokens,
};
use lamzu_app::model::{RowStatus, write::CONFIRMED_FOR};

/// Forced interaction look, for the gallery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    /// Follow the pointer and keyboard.
    #[default]
    Live,
    /// Draw as hovered.
    Hover,
    /// Draw as keyboard-focused.
    Focus,
}

fn t(cx: &App) -> &'static Tokens {
    theme::tokens(cx)
}

/// Draw the focus ring the kit's controls use when `handle` has keyboard
/// focus (or the look forces it).
pub fn focus_ring<E: Styled + ParentElement>(
    el: E,
    handle: Option<&FocusHandle>,
    look: Look,
    window: &Window,
    cx: &App,
) -> E {
    let visible = look == Look::Focus
        || handle.is_some_and(|h| h.is_focused(window) && window.last_input_was_keyboard());
    if visible {
        el.focus_ring_style(window, cx)
    } else {
        el
    }
}

/// Draw the focus ring when `on`.
pub fn ring<E: Styled + ParentElement>(el: E, on: bool, window: &Window, cx: &App) -> E {
    if on {
        el.focus_ring_style(window, cx)
    } else {
        el
    }
}

// ----------------------------------------------------------------------
// Text
// ----------------------------------------------------------------------

/// A value in Geist Mono, unit included ("1000 Hz", "2 ms").
pub fn value(text: impl Into<SharedString>) -> Div {
    div()
        .font_family(FONT_MONO)
        .whitespace_nowrap()
        .child(text.into())
}

/// One muted line (helper text, secondary info).
pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(TEXT_SM)
        .line_height(LINE_SM)
        .text_color(t(cx).muted())
        .child(text.into())
}

/// Window-level heading (model name, empty-state title).
pub fn title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(TEXT_LG)
        .line_height(LINE_MD)
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

// ----------------------------------------------------------------------
// Icons
// ----------------------------------------------------------------------

/// A Lucide icon (stroke 1.5) at 16 px in the muted colour.
pub fn icon(glyph: Glyph, cx: &App) -> Svg {
    icon_sized(glyph, ICON_SIZE, t(cx).muted())
}

/// A Lucide icon at a given size and colour.
pub fn icon_sized(glyph: Glyph, size: gpui_kit::Pixels, color: Hsla) -> Svg {
    svg()
        .path(glyph.path())
        .size(size)
        .flex_none()
        .text_color(color)
}

/// The 12 px "writing" spinner.
pub fn spinner(id: impl Into<ElementId>, cx: &App) -> AnyElement {
    icon_sized(Glyph::Loader, ICON_SIZE_SM, t(cx).muted())
        .with_animation(
            id,
            Animation::new(Duration::from_millis(900)).repeat(),
            |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
        )
        .into_any_element()
}

/// Write feedback beside a value (SPEC §7.1): spinner while writing,
/// a check that fades out once confirmed. `animate: false` freezes the
/// check (gallery).
pub fn row_status(status: &RowStatus, animate: bool, cx: &App) -> Option<AnyElement> {
    let tk = t(cx);
    match status {
        RowStatus::Writing { spinner: true } => Some(
            div()
                .id("row-writing")
                .role(Role::Status)
                .aria_label("Writing")
                .flex()
                .child(spinner("writing", cx))
                .into_any_element(),
        ),
        RowStatus::Confirmed { id, .. } => {
            let el = div()
                .id(ElementId::from(("row-saved", *id as usize)))
                .role(Role::Status)
                .aria_label("Saved")
                .flex()
                .child(icon_sized(Glyph::Check, ICON_SIZE_SM, tk.ok()));
            Some(if animate {
                el.with_animation(
                    ElementId::from(("confirmed", *id as usize)),
                    Animation::new(CONFIRMED_FOR),
                    |el, delta| {
                        // Hold, then fade over the last third.
                        let fade = ((delta - 0.66) / 0.34).clamp(0.0, 1.0);
                        el.opacity(1.0 - fade)
                    },
                )
                .into_any_element()
            } else {
                el.into_any_element()
            })
        }
        _ => None,
    }
}

// ----------------------------------------------------------------------
// Layout
// ----------------------------------------------------------------------

/// A section: hairline above, title, then rows.
pub fn section(title: &'static str, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .py(SPACE_3)
        .border_t_1()
        .border_color(t(cx).border())
        .child(
            div()
                .text_size(TEXT_MD)
                .line_height(ROW_HEIGHT)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
}

/// Everything a settings row shows around its control.
pub struct RowParts {
    /// Label.
    pub label: SharedString,
    /// One muted helper line.
    pub helper: Option<SharedString>,
    /// Why the control is disabled (with a lock glyph).
    pub reason: Option<SharedString>,
    /// Write feedback.
    pub status: RowStatus,
    /// Changed from outside just now.
    pub highlight: bool,
    /// Animate the confirmed check.
    pub animate: bool,
}

impl RowParts {
    /// A row with just a label.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            helper: None,
            reason: None,
            status: RowStatus::Idle,
            highlight: false,
            animate: true,
        }
    }

    /// Add a helper line.
    pub fn helper(mut self, helper: impl Into<SharedString>) -> Self {
        self.helper = Some(helper.into());
        self
    }

    /// Add the disabled reason.
    pub fn reason(mut self, reason: Option<&'static str>) -> Self {
        self.reason = reason.map(SharedString::from);
        self
    }

    /// Status and highlight from the view-model.
    pub fn meta(mut self, meta: &lamzu_app::model::RowMeta) -> Self {
        self.status = meta.status.clone();
        self.highlight = meta.highlight;
        self
    }
}

/// The failure line under a row: the value reverted, here is why.
pub fn failure_line(reason: &str, cx: &App) -> Div {
    let tk = t(cx);
    div()
        .flex()
        .items_center()
        .gap(SPACE_1)
        .text_size(TEXT_SM)
        .line_height(LINE_SM)
        .text_color(tk.danger())
        .child(icon_sized(Glyph::CircleAlert, ICON_SIZE_SM, tk.danger()))
        .child(SharedString::from(reason.to_string()))
}

/// A settings row: label (+ helper, reason, failure) on the left, status
/// and control on the right, 28 px minimum, highlighted after an external
/// change.
pub fn row(parts: RowParts, control: impl IntoElement, cx: &App) -> Div {
    let tk = t(cx);
    let failure = match &parts.status {
        RowStatus::Failed { reason } => Some(reason.clone()),
        _ => None,
    };
    let note = match &parts.status {
        RowStatus::Confirmed { note: Some(n), .. } => Some(n.clone()),
        _ => None,
    };
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(theme::SPACE_4)
        .min_h(ROW_HEIGHT)
        .py(SPACE_1)
        .mx(-SPACE_2)
        .px(SPACE_2)
        .rounded(CONTROL_RADIUS)
        .when(parts.highlight, |d| d.bg(tk.highlight()))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(div().line_height(LINE_MD).child(parts.label))
                .when_some(parts.helper, |d, h| d.child(muted(h, cx)))
                .when_some(parts.reason, |d, r| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(SPACE_1)
                            .text_size(TEXT_SM)
                            .line_height(LINE_SM)
                            .text_color(tk.muted())
                            .child(icon_sized(Glyph::Lock, ICON_SIZE_SM, tk.muted()))
                            .child(r),
                    )
                })
                .when_some(note, |d, n| d.child(muted(n, cx)))
                .when_some(failure, |d, f| d.child(failure_line(&f, cx))),
        )
        .child(
            // The status sits just left of the control without taking
            // layout space, so helper text doesn't reflow while writing.
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .children(row_status(&parts.status, parts.animate, cx).map(|s| {
                    div()
                        .absolute()
                        .left(-px(20.))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(s)
                }))
                .child(control),
        )
}

// ----------------------------------------------------------------------
// Controls
// ----------------------------------------------------------------------

/// One option of a [`segmented`] control.
#[derive(Debug, Clone)]
pub struct Segment {
    /// Label (a value with unit, set in mono when `mono`).
    pub label: SharedString,
    /// Selectable.
    pub enabled: bool,
}

/// Segmented control (≤5 options): a subtle track, the selected option a
/// raised surface. Arrow keys move the selection when focused.
#[allow(clippy::too_many_arguments)]
pub fn segmented(
    id: impl Into<SharedString>,
    accessible_name: impl Into<SharedString>,
    options: &[Segment],
    selected: Option<usize>,
    enabled: bool,
    mono: bool,
    look: Look,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let tk = t(cx);
    let id: SharedString = id.into();
    let on_select = std::rc::Rc::new(on_select);
    let count = options.len();
    let mut track = div()
        .id(ElementId::Name(id.clone()))
        .role(Role::RadioGroup)
        .aria_label(accessible_name.into())
        .flex()
        .flex_none()
        .h(CONTROL_HEIGHT)
        .p(px(1.))
        .gap(px(1.))
        .bg(tk.subtle())
        .border_1()
        .border_color(tk.border())
        .rounded(CONTROL_RADIUS)
        .when(mono, |d| d.font_family(FONT_MONO))
        .text_size(TEXT_SM)
        .when(!enabled, |d| d.opacity(0.5));
    for (i, opt) in options.iter().enumerate() {
        let is_sel = selected == Some(i);
        let can = enabled && opt.enabled;
        let on_select = on_select.clone();
        let forced_hover = look == Look::Hover && i == (selected.unwrap_or(0) + 1) % count.max(1);
        let forced_focus = look == Look::Focus && is_sel;
        let seg = div()
            .id(ElementId::NamedInteger(id.clone(), i as u64))
            .role(Role::RadioButton)
            .aria_label(opt.label.clone())
            .aria_selected(is_sel)
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .min_w(px(28.))
            .px(SPACE_2)
            .rounded(px(5.))
            .line_height(px(20.))
            .text_color(if is_sel { tk.text() } else { tk.muted() })
            .when(is_sel, |d| {
                d.bg(tk.surface())
                    .font_weight(FontWeight::MEDIUM)
                    .border_1()
                    .border_color(tk.border())
            })
            .when(!is_sel, |d| {
                d.border_1().border_color(gpui_kit::transparent_black())
            })
            .when(forced_hover && can && !is_sel, |d| d.text_color(tk.text()))
            .when(can, |d| {
                d.cursor_pointer()
                    .hover(|s| s.text_color(tk.text()))
                    .on_click(move |_: &ClickEvent, window, cx| on_select(i, window, cx))
            })
            .when(!opt.enabled, |d| d.opacity(0.45).cursor_not_allowed())
            .when(forced_focus, |d| d.border_color(tk.accent()))
            .child(opt.label.clone());
        track = track.child(seg);
    }
    track.into_any_element()
}

/// On/off switch.
pub fn switch(
    id: impl Into<ElementId>,
    accessible_name: impl Into<SharedString>,
    on: bool,
    enabled: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    Switch::new(id)
        .small()
        .checked(on)
        .disabled(!enabled)
        .accessibility_label(accessible_name)
        .on_change(move |v: &bool, window, cx| on_change(*v, window, cx))
        .into_any_element()
}

/// Numeric stepper with the unit inside the field ("2 ms").
pub fn stepper(
    state: &Entity<InputState>,
    unit: &'static str,
    accessible_name: impl Into<SharedString>,
    enabled: bool,
) -> AnyElement {
    div()
        .w(px(112.))
        .font_family(FONT_MONO)
        .child(
            NumberInput::new(state)
                .small()
                .disabled(!enabled)
                .accessibility_label(accessible_name)
                .suffix(div().child(unit)),
        )
        .into_any_element()
}

/// A numeric text field without step buttons (DPI inline edit). Arrow
/// keys step it.
pub fn number_field(
    state: &Entity<InputState>,
    unit: Option<&'static str>,
    accessible_name: impl Into<SharedString>,
    width: gpui_kit::Pixels,
) -> AnyElement {
    div()
        .w(width)
        .font_family(FONT_MONO)
        .child(
            NumberInput::new(state)
                .small()
                .stepper(false)
                .accessibility_label(accessible_name)
                .when_some(unit, |n, u| n.suffix(div().child(u))),
        )
        .into_any_element()
}

/// A one-line text field (hex colour).
pub fn text_field(state: &Entity<InputState>, width: gpui_kit::Pixels) -> AnyElement {
    div()
        .w(width)
        .font_family(FONT_MONO)
        .child(Input::new(state).small())
        .into_any_element()
}

/// Backing state for a [`stepper`] / [`number_field`].
pub fn number_state(
    initial: i32,
    step: f64,
    min: f64,
    max: f64,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let initial = SharedString::from(initial.to_string());
    cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(initial)
            .step(step)
            .min(min)
            .max(max)
    })
}

/// Backing state for a [`number_field`] that edits a value in place:
/// right-aligned like the value it replaces, everything selected and
/// focused so typing replaces it.
pub fn edit_state(
    initial: i32,
    step: f64,
    min: f64,
    max: f64,
    focus: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let state = number_state(initial, step, min, max, window, cx);
    state.update(cx, |s, cx| {
        s.set_text_align(gpui_kit::TextAlign::Right, cx);
        if focus {
            s.focus(window, cx);
            s.select_all(window, cx);
        }
    });
    state
}

/// Backing state for a [`text_field`].
pub fn text_state(initial: &str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    let initial = SharedString::from(initial.to_string());
    cx.new(|cx| InputState::new(window, cx).default_value(initial))
}

/// Select of string options.
pub type SelectModel = Entity<SelectState<Vec<SharedString>>>;

/// Backing state for a [`select`].
pub fn select_state(
    options: &[String],
    selected: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) -> SelectModel {
    let items: Vec<SharedString> = options
        .iter()
        .map(|s| SharedString::from(s.clone()))
        .collect();
    cx.new(|cx| SelectState::new(items, selected.map(IndexPath::new), window, cx))
}

/// Move a select's selection without emitting an event.
pub fn select_set(state: &SelectModel, selected: Option<usize>, window: &mut Window, cx: &mut App) {
    state.update(cx, |s, cx| {
        if s.selected_index(cx).map(|ix| ix.row) != selected {
            s.set_selected_index(selected.map(IndexPath::new), window, cx);
        }
    });
}

/// A select (option lists over five, sleep times).
pub fn select(
    state: &SelectModel,
    accessible_name: impl Into<SharedString>,
    enabled: bool,
) -> AnyElement {
    div()
        .w(px(120.))
        .font_family(FONT_MONO)
        .child(
            Select::new(state)
                .small()
                .disabled(!enabled)
                .accessibility_label(accessible_name),
        )
        .into_any_element()
}

/// A secondary button with an optional leading icon.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    glyph: Option<Glyph>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    Button::new(id)
        .outline()
        .small()
        .label(label)
        .when_some(glyph, |b, g| {
            b.icon(gpui_kit::component::Icon::empty().path(g.path()))
        })
        .on_click(on_click)
        .into_any_element()
}

/// A quiet text button ("+ Add stage", "Report this model").
pub fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    glyph: Option<Glyph>,
    look: Look,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let tk = t(cx);
    let label: SharedString = label.into();
    let el = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .relative()
        .flex()
        .items_center()
        .gap(SPACE_1)
        .h(CONTROL_HEIGHT)
        .px(SPACE_2)
        .mx(-SPACE_2)
        .rounded(CONTROL_RADIUS)
        .text_size(TEXT_SM)
        .text_color(tk.muted())
        .cursor_pointer()
        .hover(|s| s.text_color(tk.text()).bg(tk.subtle()))
        .when(look == Look::Hover, |d| {
            d.text_color(tk.text()).bg(tk.subtle())
        })
        .when_some(glyph, |d, g| {
            d.child(icon_sized(g, ICON_SIZE_SM, tk.muted()))
        })
        .child(label)
        .on_click(on_click);
    focus_ring(el, None, look, window, cx).into_any_element()
}

/// A small square icon button (remove stage, edit).
pub fn icon_button(
    id: impl Into<ElementId>,
    glyph: Glyph,
    accessible_name: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui_kit::Stateful<Div> {
    let tk = t(cx);
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(accessible_name.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(CONTROL_HEIGHT)
        .rounded(CONTROL_RADIUS)
        .cursor_pointer()
        .text_color(tk.muted())
        .hover(|s| s.bg(tk.border()))
        .child(icon_sized(glyph, ICON_SIZE_SM, tk.muted()))
        .on_click(move |ev, window, cx| {
            cx.stop_propagation();
            on_click(ev, window, cx);
        })
}

// ----------------------------------------------------------------------
// DPI stages
// ----------------------------------------------------------------------

/// The muted DPI LED swatch: the only colour in the UI (SPEC §12).
pub fn led_swatch(swatch: u32, cx: &App) -> Div {
    let _ = cx;
    div()
        .size(px(10.))
        .flex_none()
        .rounded(px(2.))
        .bg(theme::hsla(swatch))
        .border_1()
        .border_color(gpui_kit::hsla(0., 0., 0.5, 0.25))
}

/// A radio dot: ring, filled centre when on.
pub fn radio_dot(on: bool, cx: &App) -> Div {
    let tk = t(cx);
    div()
        .size(px(14.))
        .flex_none()
        .rounded_full()
        .border(px(1.5))
        .border_color(if on { tk.accent() } else { tk.border_strong() })
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| {
            d.child(div().size(px(6.)).rounded_full().bg(tk.accent()))
        })
}

// ----------------------------------------------------------------------
// Header pieces
// ----------------------------------------------------------------------

/// The link dot: green when the mouse answers.
pub fn link_dot(up: bool, cx: &App) -> Div {
    let tk = t(cx);
    div()
        .size(px(6.))
        .flex_none()
        .rounded_full()
        .bg(if up { tk.ok() } else { tk.border_strong() })
}

/// Battery glyph for a level.
pub fn battery_glyph(percent: u8, charging: bool) -> Glyph {
    match (charging, percent) {
        (true, _) => Glyph::BatteryCharging,
        (_, 0..=15) => Glyph::BatteryWarning,
        (_, 16..=40) => Glyph::BatteryLow,
        (_, 41..=75) => Glyph::BatteryMedium,
        _ => Glyph::BatteryFull,
    }
}

// ----------------------------------------------------------------------
// States
// ----------------------------------------------------------------------

/// One-line banner with a glyph (asleep, disconnected).
pub fn banner(glyph: Glyph, text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(SPACE_2)
        .min_h(ROW_HEIGHT)
        .my(SPACE_2)
        .child(icon(glyph, cx))
        .child(text.into())
}

/// Full-window empty/error state: glyph, title, body, action.
pub fn empty_state(
    glyph: Option<Glyph>,
    heading: impl Into<SharedString>,
    body: Vec<SharedString>,
    action: Option<AnyElement>,
    cx: &App,
) -> Div {
    let tk = t(cx);
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(SPACE_2)
        .pt(theme::SPACE_6)
        .max_w(px(360.))
        .when_some(glyph, |d, g| d.child(icon_sized(g, px(24.), tk.muted())))
        .child(title(heading))
        .children(body.into_iter().map(|b| muted(b, cx)))
        .when_some(action, |d, a| d.child(div().pt(SPACE_2).child(a)))
}
