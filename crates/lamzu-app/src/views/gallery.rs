//! `--gallery`: every component in every state (SPEC §12), for review.
//! Hover and focus are drawn with a forced [`Look`] where the component is
//! ours; gpui-kit's own controls (switch, stepper, select) show hover and
//! focus live.

use gpui_kit::component::input::InputState;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, InteractiveElement as _, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement as _, Styled, Window, div, px,
};
use lamzu_app::model::{RowStatus, led};

use crate::assets::Glyph;
use crate::theme::{self, COLUMN_WIDTH, LINE_MD, SPACE_2, SPACE_4, SPACE_5, SPACE_6};
use crate::ui::stage::{StageRowProps, stage_row};
use crate::ui::{self, Look, RowParts, Segment};

pub struct Gallery {
    stepper: Entity<InputState>,
    stepper_off: Entity<InputState>,
    edit: Entity<InputState>,
    select: ui::SelectModel,
    select_off: ui::SelectModel,
}

impl Gallery {
    pub fn new(window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let sleep = ["10 s", "30 s", "1 min", "5 min", "10 min", "30 min"].map(String::from);
        Self {
            stepper: ui::number_state(2, 1., 0., 15., window, cx),
            stepper_off: ui::number_state(2, 1., 0., 15., window, cx),
            edit: ui::edit_state(3200, 50., 50., 30000., false, window, cx),
            select: ui::select_state(&sleep, Some(2), window, cx),
            select_off: ui::select_state(&sleep, Some(2), window, cx),
        }
    }
}

fn group(title: &'static str, cx: &App) -> Div {
    ui::section(title, cx)
}

/// A labelled specimen line: state name on the left, component on the
/// right.
fn specimen(state: &'static str, el: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(SPACE_4)
        .min_h(px(32.))
        .child(ui::muted(state, cx).w(px(96.)).flex_none())
        .child(div().flex_1().flex().justify_end().child(el))
}

fn segs(labels: &[&str], disabled: Option<usize>) -> Vec<Segment> {
    labels
        .iter()
        .enumerate()
        .map(|(i, l)| Segment {
            label: SharedString::from(l.to_string()),
            enabled: Some(i) != disabled,
        })
        .collect()
}

fn confirmed() -> RowStatus {
    RowStatus::Confirmed { id: 1, note: None }
}

fn failed() -> RowStatus {
    RowStatus::Failed {
        reason: "The mouse is asleep. Move it, then try again.".into(),
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let tk = theme::tokens(cx);
        let hz = ["500 Hz", "1000 Hz", "2000 Hz", "4000 Hz", "8000 Hz"];
        let seg = |id: &'static str, sel, enabled, look, disabled: Option<usize>, cx: &App| {
            ui::segmented(
                id,
                "Polling rate",
                &segs(&hz, disabled),
                Some(sel),
                enabled,
                true,
                look,
                |_, _, _| {},
                cx,
            )
        };
        let segmented = group("Segmented control", cx)
            .child(specimen(
                "idle",
                seg("s-idle", 1, true, Look::Live, None, cx),
                cx,
            ))
            .child(specimen(
                "hover",
                seg("s-hover", 1, true, Look::Hover, None, cx),
                cx,
            ))
            .child(specimen(
                "focus",
                seg("s-focus", 1, true, Look::Focus, None, cx),
                cx,
            ))
            .child(specimen(
                "option disabled",
                seg("s-opt", 1, true, Look::Live, Some(4), cx),
                cx,
            ))
            .child(specimen(
                "disabled",
                seg("s-off", 1, false, Look::Live, None, cx),
                cx,
            ));

        let sw =
            |id: &'static str, on, enabled| ui::switch(id, "Switch", on, enabled, |_, _, _| {});
        let switches = group("Switch", cx)
            .child(specimen("off", sw("w1", false, true), cx))
            .child(specimen("on", sw("w2", true, true), cx))
            .child(specimen("disabled off", sw("w3", false, false), cx))
            .child(specimen("disabled on", sw("w4", true, false), cx));

        let inputs = group("Stepper and select", cx)
            .child(specimen(
                "stepper",
                ui::stepper(&self.stepper, "ms", "Debounce", true),
                cx,
            ))
            .child(specimen(
                "stepper disabled",
                ui::stepper(&self.stepper_off, "ms", "Debounce", false),
                cx,
            ))
            .child(specimen(
                "select",
                ui::select(&self.select, "Sleep after", true),
                cx,
            ))
            .child(specimen(
                "select disabled",
                ui::select(&self.select_off, "Sleep after", false),
                cx,
            ));

        let control = || ui::switch("r", "Motion sync", true, true, |_, _, _| {});
        let mk = |status: RowStatus, highlight: bool| {
            let mut p = RowParts::new("Motion sync").helper("Aligns sensor frames with polling.");
            p.status = status;
            p.highlight = highlight;
            p.animate = false;
            p
        };
        let rows = group("Settings row", cx)
            .child(ui::row(mk(RowStatus::Idle, false), control(), cx))
            .child(ui::row(
                mk(RowStatus::Writing { spinner: true }, false),
                control(),
                cx,
            ))
            .child(ui::row(mk(confirmed(), false), control(), cx))
            .child(ui::row(mk(failed(), false), control(), cx))
            .child(ui::row(mk(RowStatus::Idle, true), control(), cx))
            .child(ui::row(
                RowParts::new("20K FPS")
                    .helper("Runs the sensor at 20,000 frames per second.")
                    .reason(Some("Needs Competition mode")),
                ui::switch("r2", "20K FPS", false, false, |_, _, _| {}),
                cx,
            ));

        let swatches = [0xE5484D, 0x2FA36B, 0x3E63DD, 0xE3CF3E, 0xD23A9E];
        let stage = |n: u8, f: &dyn Fn(&mut StageRowProps)| {
            let mut p = StageRowProps::new(
                n,
                ["400", "800", "1600", "3200", "6400"][usize::from(n - 1) % 5],
                swatches[usize::from(n - 1) % 5],
            );
            p.animate = false;
            p.on_click = Some(std::rc::Rc::new(|_, _, _| {}));
            p.on_edit = Some(std::rc::Rc::new(|_, _, _| {}));
            p.on_remove = Some(std::rc::Rc::new(|_, _, _| {}));
            f(&mut p);
            stage_row(p, window, cx)
        };
        let labelled = |state: &'static str, el: AnyElement| {
            div()
                .flex()
                .flex_col()
                .child(ui::muted(state, cx))
                .child(el)
        };
        let stages = group("DPI stage row", cx)
            .child(labelled("idle", stage(1, &|_| {})))
            .child(labelled("active", stage(2, &|p| p.active = true)))
            .child(labelled("hover", stage(3, &|p| p.look = Look::Hover)))
            .child(labelled("focus", stage(4, &|p| p.look = Look::Focus)))
            .child(labelled(
                "writing",
                stage(5, &|p| p.status = RowStatus::Writing { spinner: true }),
            ))
            .child(labelled("confirmed", stage(1, &|p| p.status = confirmed())))
            .child(labelled("failed", stage(2, &|p| p.status = failed())))
            .child(labelled(
                "external change",
                stage(3, &|p| p.highlight = true),
            ))
            .child(labelled("disabled", stage(4, &|p| p.enabled = false)))
            .child(labelled("editing", {
                let mut p = StageRowProps::new(4, "3200", swatches[3]);
                p.editor = Some(ui::number_field(&self.edit, None, "Stage 4 DPI", px(88.)));
                stage_row(p, window, cx)
            }));

        let leds = group("LED swatches", cx).child(
            div()
                .flex()
                .items_center()
                .gap(SPACE_2)
                .children(led::PRESETS.iter().map(|p| ui::led_swatch(p.swatch, cx)))
                .child(ui::muted("custom #0080FF →", cx))
                .child(ui::led_swatch(
                    led::swatch(lamzu_core::RgbColor::new(0, 0x80, 0xFF)),
                    cx,
                )),
        );

        let header = group("Header pieces", cx)
            .child(specimen(
                "link",
                div()
                    .flex()
                    .items_center()
                    .gap(SPACE_2)
                    .child(ui::link_dot(true, cx))
                    .child("8K Dongle")
                    .child(ui::link_dot(false, cx))
                    .child("Asleep"),
                cx,
            ))
            .child(specimen(
                "battery",
                div().flex().items_center().gap(SPACE_4).children(
                    [
                        (10, false),
                        (30, false),
                        (60, false),
                        (90, false),
                        (50, true),
                    ]
                    .map(|(p, c)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(ui::icon_sized(
                                ui::battery_glyph(p, c),
                                theme::ICON_SIZE,
                                tk.text(),
                            ))
                            .child(ui::value(format!("{p}%")))
                    }),
                ),
                cx,
            ));

        let buttons = group("Buttons", cx)
            .child(specimen(
                "button",
                ui::button("b1", "Retry", Some(Glyph::RotateCw), |_, _, _| {}),
                cx,
            ))
            .child(specimen(
                "text idle",
                ui::text_button(
                    "t1",
                    "Add stage",
                    Some(Glyph::Plus),
                    Look::Live,
                    |_, _, _| {},
                    window,
                    cx,
                ),
                cx,
            ))
            .child(specimen(
                "text hover",
                ui::text_button(
                    "t2",
                    "Add stage",
                    Some(Glyph::Plus),
                    Look::Hover,
                    |_, _, _| {},
                    window,
                    cx,
                ),
                cx,
            ))
            .child(specimen(
                "text focus",
                ui::text_button(
                    "t3",
                    "Add stage",
                    Some(Glyph::Plus),
                    Look::Focus,
                    |_, _, _| {},
                    window,
                    cx,
                ),
                cx,
            ));

        let states = group("Banners and empty state", cx)
            .child(ui::banner(
                Glyph::Moon,
                "Mouse is asleep. Move it to wake it.",
                cx,
            ))
            .child(ui::banner(
                Glyph::Unplug,
                "Disconnected. Reconnect the mouse or its receiver.",
                cx,
            ))
            .child(ui::empty_state(
                Some(Glyph::Mouse),
                "No Lamzu mouse or receiver found",
                vec!["Plug in the receiver, or connect the mouse with its USB-C cable.".into()],
                Some(ui::button(
                    "b2",
                    "Retry",
                    Some(Glyph::RotateCw),
                    |_, _, _| {},
                )),
                cx,
            ));

        div()
            .id("gallery")
            .size_full()
            .overflow_y_scroll()
            .bg(tk.bg())
            .text_color(tk.text())
            .font_family(theme::FONT_SANS)
            .text_size(theme::TEXT_MD)
            .line_height(LINE_MD)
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
                    .child(ui::title("Component gallery").pb(SPACE_4))
                    .child(segmented)
                    .child(switches)
                    .child(inputs)
                    .child(rows)
                    .child(stages)
                    .child(leds)
                    .child(header)
                    .child(buttons)
                    .child(states),
            )
    }
}
