//! lamzuctl desktop app — SPIKE E4.
//!
//! A static rendition of the SPEC §6 main screen with the §12 "Quiet
//! instrument" theme. All values are FAKE: this binary never talks to a device
//! or the agent. It exists to measure gpui + gpui-kit (build time, size, cold
//! start, RAM) and to find friction before M5.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod theme;
mod ui;

use std::borrow::Cow;
use std::time::Instant;

use gpui_kit::*;

use theme::{COLUMN_WIDTH, SPACE_1, SPACE_2, SPACE_4, SPACE_6, TEXT_LG, TEXT_SM};

/// Spike-only stand-in for `DeviceState`. Not real data.
mod fake {
    pub const MODEL: &str = "Maya X";
    pub const CONNECTION: &str = "8K Dongle";
    pub const BATTERY_PCT: u8 = 72;
    pub const FIRMWARE: &str = "0.0.0.18";
    pub const PROFILES: usize = 3;
    /// (dpi, LED rgb)
    pub const DPI_STAGES: [(u32, u32); 5] = [
        (400, 0xE5484D),
        (800, 0x30A46C),
        (1600, 0x0090FF),
        (3200, 0xFFC53D),
        (6400, 0x8E4EC6),
    ];
    pub const POLLING: [&str; 5] = ["1000 Hz", "2000 Hz", "4000 Hz", "8000 Hz", "500 Hz"];
    pub const LIFT_OFF: [&str; 3] = ["0.7 mm", "1.0 mm", "2.0 mm"];
    pub const SLEEP: [&str; 6] = ["1 min", "5 min", "10 min", "15 min", "20 min", "25 min"];
}

struct MainScreen {
    profile: usize,
    active_stage: usize,
    polling: usize,
    lift_off: usize,
    motion_sync: bool,
    debounce: Entity<component::input::InputState>,
    sleep: ui::SelectModel,
}

impl MainScreen {
    fn new(window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        Self {
            profile: 1,
            active_stage: 1,
            polling: 0,
            lift_off: 1,
            motion_sync: true,
            debounce: ui::stepper_state("2", window, cx),
            sleep: ui::select_state(&fake::SLEEP, 2, window, cx),
        }
    }

    fn header(&self, cx: &App) -> Div {
        let t = theme::tokens(cx);
        div()
            .flex()
            .items_center()
            .justify_between()
            .pb(SPACE_4)
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(SPACE_4)
                    .child(
                        div()
                            .text_size(TEXT_LG)
                            .font_weight(FontWeight::MEDIUM)
                            .child(fake::MODEL),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(SPACE_2)
                            .text_size(TEXT_SM)
                            .text_color(t.muted())
                            // link dot
                            .child(div().size(px(6.)).rounded_full().bg(t.text()))
                            .child(fake::CONNECTION)
                            .child("·")
                            .child(ui::icon(ui::Glyph::BatteryMedium, cx))
                            .child(ui::value(format!("{}%", fake::BATTERY_PCT)))
                            .child("·")
                            .child(ui::value(fake::FIRMWARE)),
                    ),
            )
            .child(ui::icon(ui::Glyph::Ellipsis, cx))
    }

    fn profile_bar(&self, cx: &mut Context<'_, Self>) -> Div {
        let labels: Vec<&'static str> = ["1", "2", "3"][..fake::PROFILES].to_vec();
        div()
            .flex()
            .items_center()
            .justify_between()
            .pb(SPACE_4)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(SPACE_4)
                    .child("Profile")
                    .child(ui::segmented(
                        "profile",
                        &labels,
                        self.profile,
                        cx.listener(|this, ix: &usize, _, cx| {
                            this.profile = *ix;
                            cx.notify();
                        }),
                    )),
            )
            .child(ui::muted("Stored on mouse", cx))
    }
}

impl Render for MainScreen {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let t = theme::tokens(cx);

        let stages = fake::DPI_STAGES
            .iter()
            .enumerate()
            .map(|(i, (dpi, color))| {
                ui::dpi_stage_row(
                    i,
                    *dpi,
                    *color,
                    i == self.active_stage,
                    cx.listener(move |this, _, _, cx| {
                        this.active_stage = i;
                        cx.notify();
                    }),
                    cx,
                )
            });
        let stages: Vec<AnyElement> = stages.collect();

        let sensitivity = ui::section("SENSITIVITY", cx)
            .child(div().flex().flex_col().gap(SPACE_1).children(stages));

        let performance = ui::section("PERFORMANCE", cx)
            .child(ui::row(
                "Polling rate",
                Some("Higher rates use more CPU and battery."),
                ui::segmented(
                    "polling",
                    &fake::POLLING[..4],
                    self.polling,
                    cx.listener(|this, ix: &usize, _, cx| {
                        this.polling = *ix;
                        cx.notify();
                    }),
                ),
                cx,
            ))
            .child(ui::row(
                "Lift-off",
                None,
                ui::segmented(
                    "lod",
                    &fake::LIFT_OFF,
                    self.lift_off,
                    cx.listener(|this, ix: &usize, _, cx| {
                        this.lift_off = *ix;
                        cx.notify();
                    }),
                ),
                cx,
            ))
            .child(ui::row(
                "Debounce",
                None,
                ui::stepper(&self.debounce, "ms"),
                cx,
            ));

        let sensor = ui::section("SENSOR", cx).child(ui::row(
            "Motion sync",
            Some("Aligns sensor reads with polling; adds ~0.5 ms delay."),
            ui::switch(
                "motion-sync",
                self.motion_sync,
                cx.listener(|this, on: &bool, _, cx| {
                    this.motion_sync = *on;
                    cx.notify();
                }),
            ),
            cx,
        ));

        let power = ui::section("POWER", cx).child(ui::row(
            "Sleep after",
            None,
            ui::select(&self.sleep),
            cx,
        ));

        div()
            .id("main")
            .size_full()
            .overflow_y_scroll()
            .bg(t.bg())
            .text_color(t.text())
            .font_family(theme::FONT_SANS)
            .text_size(theme::TEXT_MD)
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .w(COLUMN_WIDTH)
                    .max_w_full()
                    .px(SPACE_4)
                    .py(SPACE_6)
                    .flex()
                    .flex_col()
                    .child(self.header(cx))
                    .child(self.profile_bar(cx))
                    .child(sensitivity)
                    .child(performance)
                    .child(sensor)
                    .child(power),
            )
    }
}

fn load_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono-Medium.ttf")),
    ];
    cx.text_system()
        .add_fonts(fonts)
        .expect("bundled Geist fonts load");
}

fn main() {
    let started = Instant::now();
    let measure = std::env::args().any(|a| a == "--measure-startup");

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            load_fonts(cx);
            theme::install(cx);

            let bounds = Bounds::centered(None, size(px(720.), px(600.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(480.), px(520.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("lamzuctl".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                theme::follow_os_appearance(window, cx);
                if measure {
                    // First frame = the first time a frame has been drawn.
                    window.on_next_frame(move |_, _| {
                        eprintln!("first-frame-ms={}", started.elapsed().as_millis());
                    });
                }
                cx.new(|cx| MainScreen::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
