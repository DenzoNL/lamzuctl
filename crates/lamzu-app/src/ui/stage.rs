//! One DPI stage row: radio dot, LED swatch, label, value with unit,
//! hover actions, write feedback.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    Role, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use lamzu_app::model::RowStatus;

use super::{Look, failure_line, icon_button, led_swatch, muted, radio_dot, ring, row_status};
use crate::assets::Glyph;
use crate::theme::{
    self, CONTROL_RADIUS, FONT_MONO, LINE_MD, ROW_HEIGHT, SPACE_1, SPACE_2, SPACE_3, SPACE_4,
    TEXT_SM,
};

type Handler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Everything a stage row shows.
pub struct StageRowProps {
    /// 1-based.
    pub stage: u8,
    /// "800" or "800 × 1600".
    pub value: SharedString,
    /// Muted swatch colour.
    pub swatch: u32,
    /// The active stage.
    pub active: bool,
    /// Write feedback.
    pub status: RowStatus,
    /// Changed from outside just now.
    pub highlight: bool,
    /// Clickable / editable.
    pub enabled: bool,
    /// Can be removed.
    pub removable: bool,
    /// Forced look (gallery).
    pub look: Look,
    /// Keyboard cursor is on this row.
    pub ring: bool,
    /// Animate the confirmed check.
    pub animate: bool,
    /// The inline editor, replacing the value.
    pub editor: Option<AnyElement>,
    /// The colour popover, anchored at the swatch.
    pub popover: Option<AnyElement>,
    /// Row click (with click count).
    pub on_click: Option<Handler>,
    /// Swatch click.
    pub on_swatch: Option<Handler>,
    /// Pencil click.
    pub on_edit: Option<Handler>,
    /// Remove click.
    pub on_remove: Option<Handler>,
}

impl StageRowProps {
    /// A plain row (no handlers).
    pub fn new(stage: u8, value: impl Into<SharedString>, swatch: u32) -> Self {
        Self {
            stage,
            value: value.into(),
            swatch,
            active: false,
            status: RowStatus::Idle,
            highlight: false,
            enabled: true,
            removable: true,
            look: Look::Live,
            ring: false,
            animate: true,
            editor: None,
            popover: None,
            on_click: None,
            on_swatch: None,
            on_edit: None,
            on_remove: None,
        }
    }
}

fn unit(cx: &App) -> gpui_kit::Div {
    div()
        .w(px(24.))
        .text_size(TEXT_SM)
        .text_color(theme::tokens(cx).muted())
        .font_family(FONT_MONO)
        .child("DPI")
}

/// Render a stage row.
pub fn stage_row(p: StageRowProps, window: &Window, cx: &App) -> AnyElement {
    let tk = theme::tokens(cx);
    let stage = p.stage;
    let ix = usize::from(stage);
    let group: SharedString = format!("stage-{stage}").into();
    let hover = p.look == Look::Hover;

    let swatch = div()
        .id(("swatch", ix))
        .role(Role::Button)
        .aria_label(format!("Stage {stage} LED colour"))
        .relative()
        .p(px(3.))
        .rounded(px(4.))
        .when_some(p.on_swatch.filter(|_| p.enabled), |d, f| {
            d.cursor_pointer()
                .hover(|s| s.bg(tk.border()))
                .on_click(move |ev, window, cx| {
                    cx.stop_propagation();
                    f(ev, window, cx);
                })
        })
        .child(led_swatch(p.swatch, cx))
        .children(p.popover);

    let failure = match &p.status {
        RowStatus::Failed { reason } => Some(reason.clone()),
        _ => None,
    };
    let editing = p.editor.is_some();
    let label = div()
        .flex()
        .items_center()
        .gap(SPACE_3)
        .child(radio_dot(p.active, cx))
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
                        .when(p.active, |d| {
                            d.child(
                                div()
                                    .text_size(TEXT_SM)
                                    .text_color(tk.muted())
                                    .child("Active"),
                            )
                        }),
                )
                .when(editing, |d| d.child(muted("Enter saves, Esc cancels.", cx)))
                .when_some(failure, |d, r| d.child(failure_line(&r, cx))),
        );

    let action = |id: &'static str, glyph: Glyph, name: String, f: Handler| {
        icon_button(
            (id, ix),
            glyph,
            name,
            move |ev, window, cx| f(ev, window, cx),
            cx,
        )
        .when(!hover, |d| {
            d.invisible().group_hover(group.clone(), |s| s.visible())
        })
    };
    let value: AnyElement = match p.editor {
        Some(editor) => div()
            .flex()
            .items_center()
            .gap(SPACE_2)
            .child(editor)
            .child(unit(cx))
            .into_any_element(),
        None => div()
            .flex()
            .items_center()
            .gap(SPACE_1)
            .children(row_status(&p.status, p.animate, cx))
            .when_some(p.on_edit.filter(|_| p.enabled), |d, f| {
                d.child(action(
                    "edit",
                    Glyph::Pencil,
                    format!("Edit stage {stage}"),
                    f,
                ))
            })
            .when_some(p.on_remove.filter(|_| p.enabled && p.removable), |d, f| {
                d.child(action(
                    "remove",
                    Glyph::X,
                    format!("Remove stage {stage}"),
                    f,
                ))
            })
            .child(
                div()
                    .w(px(96.))
                    .text_right()
                    .font_family(FONT_MONO)
                    .when(p.active, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(p.value.clone()),
            )
            .child(unit(cx))
            .into_any_element(),
    };

    let el = div()
        .id(("stage", ix))
        .group(group.clone())
        .role(Role::RadioButton)
        .aria_label(format!("Stage {stage}, {} DPI", p.value))
        .aria_selected(p.active)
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
        .when(p.active || hover, |d| d.bg(tk.subtle()))
        .when(p.highlight, |d| d.bg(tk.highlight()))
        .when_some(p.on_click.filter(|_| p.enabled), |d, f| {
            d.cursor_pointer()
                .hover(|s| s.bg(tk.subtle()))
                .on_click(move |ev, window, cx| f(ev, window, cx))
        })
        .child(label)
        .child(value);
    ring(el, p.ring || p.look == Look::Focus, window, cx).into_any_element()
}
