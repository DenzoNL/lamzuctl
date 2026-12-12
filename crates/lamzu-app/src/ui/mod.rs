//! Our thin component layer over gpui-kit (SPEC §14).
//!
//! Screens build UI only from this module and plain gpui layout (`div()`),
//! never from `gpui_kit::component` directly, so a gpui-kit upgrade touches
//! this module only. Each function bakes in the §12 visual rules (mono value
//! font, 28 px rows, muted helper text), so screens can't drift from them.

use gpui_kit::component::input::{InputState, NumberInput};
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px, rgb,
};

use crate::theme::{self, FONT_MONO, ROW_HEIGHT, SPACE_1, SPACE_2, SPACE_3, TEXT_SM, TEXT_XS};

pub use gpui_kit::component::IconName as Glyph;

/// A value rendered in Geist Mono, unit included ("1000 Hz", "2 ms").
pub fn value(text: impl Into<SharedString>) -> gpui_kit::Div {
    div().font_family(FONT_MONO).child(text.into())
}

/// One muted line of text (helper text, secondary info).
pub fn muted(text: impl Into<SharedString>, cx: &App) -> gpui_kit::Div {
    div()
        .text_size(TEXT_SM)
        .text_color(theme::tokens(cx).muted())
        .child(text.into())
}

/// Lucide icon at 16 px (SPEC §12).
pub fn icon(name: IconName, cx: &App) -> Icon {
    Icon::new(name)
        .size(px(16.))
        .text_color(theme::tokens(cx).muted())
}

/// Upper-case section label ("SENSITIVITY") above a hairline-separated block.
pub fn section(title: &'static str, cx: &App) -> gpui_kit::Div {
    let t = theme::tokens(cx);
    div()
        .flex()
        .flex_col()
        .py(SPACE_3)
        .border_t_1()
        .border_color(t.border())
        .child(
            div()
                .text_size(TEXT_XS)
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.muted())
                .pb(SPACE_2)
                .child(title),
        )
}

/// A settings row: label (+ optional helper line) on the left, control on the right.
pub fn row(
    label: impl Into<SharedString>,
    helper: Option<&'static str>,
    control: impl IntoElement,
    cx: &App,
) -> gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .py(SPACE_1)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .min_h(ROW_HEIGHT)
                .child(div().child(label.into()))
                .child(control),
        )
        .when_some(helper, |d, h| d.child(muted(h, cx)))
}

/// Segmented control (≤5 options). Labels are values with units, set in mono.
pub fn segmented(
    id: &'static str,
    options: &[&'static str],
    selected: usize,
    on_select: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    // gpui-kit's TabBar::segmented() is the segmented control. Tab labels take
    // the inherited text style, so wrapping in a mono div is enough for units.
    div()
        .font_family(FONT_MONO)
        .child(
            TabBar::new(id)
                .segmented()
                .small()
                .selected_index(selected)
                .children(options.iter().map(|o| Tab::new().label(*o)))
                .on_click(on_select),
        )
        .into_any_element()
}

/// On/off switch.
pub fn switch(
    id: &'static str,
    checked: bool,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Switch {
    Switch::new(id).checked(checked).on_change(on_change)
}

/// Numeric stepper with a unit suffix inside the field ("2 ms").
pub fn stepper(state: &Entity<InputState>, unit: &'static str) -> AnyElement {
    div()
        .w(px(112.))
        .font_family(FONT_MONO)
        .child(NumberInput::new(state).small().suffix(div().child(unit)))
        .into_any_element()
}

/// Make the backing state for a [`stepper`].
pub fn stepper_state(initial: &str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    let initial = SharedString::from(initial.to_owned());
    cx.new(|cx| InputState::new(window, cx).default_value(initial))
}

/// Select of string options.
pub type SelectModel = Entity<SelectState<Vec<SharedString>>>;

pub fn select_state(
    options: &[&str],
    selected: usize,
    window: &mut Window,
    cx: &mut App,
) -> SelectModel {
    let items: Vec<SharedString> = options
        .iter()
        .map(|s| SharedString::from(s.to_string()))
        .collect();
    cx.new(|cx| {
        SelectState::new(
            items,
            Some(gpui_kit::component::IndexPath::new(selected)),
            window,
            cx,
        )
    })
}

pub fn select(state: &SelectModel) -> AnyElement {
    div()
        .w(px(140.))
        .font_family(FONT_MONO)
        .child(Select::new(state).small())
        .into_any_element()
}

/// The DPI LED colour swatch: the only colour in the UI (SPEC §12).
pub fn led_swatch(color: u32, cx: &App) -> gpui_kit::Div {
    div()
        .size(px(12.))
        .rounded(px(3.))
        .bg(rgb(color))
        .border_1()
        .border_color(theme::tokens(cx).border())
}

/// One DPI stage row: swatch, mono value, active marker. Clickable.
pub fn dpi_stage_row(
    index: usize,
    dpi: u32,
    color: u32,
    active: bool,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let t = theme::tokens(cx);
    div()
        .id(("dpi-stage", index))
        .flex()
        .items_center()
        .gap(SPACE_3)
        .h(ROW_HEIGHT)
        .px(SPACE_2)
        .rounded(theme::CONTROL_RADIUS)
        .cursor_pointer()
        .hover(|s| s.bg(t.subtle()))
        .when(active, |d| d.bg(t.subtle()))
        .child(
            div()
                .w(px(16.))
                .text_color(t.muted())
                .text_size(TEXT_XS)
                .child(format!("{}", index + 1)),
        )
        .child(led_swatch(color, cx))
        .child(value(format!("{dpi} DPI")).flex_1())
        .when(active, |d| {
            d.child(
                div()
                    .text_size(TEXT_XS)
                    .text_color(t.muted())
                    .child("Active"),
            )
        })
        .on_click(on_click)
        .into_any_element()
}
