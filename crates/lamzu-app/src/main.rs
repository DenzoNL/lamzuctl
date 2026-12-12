//! lamzuctl desktop app: a client of the `lamzud` agent (SPEC §4, §6–§8).
//!
//! ```text
//! lamzu-app [--gallery] [--measure-startup]
//!   --gallery          the component gallery instead of the main window
//!   --measure-startup  print the time to the first frame
//! ```
//!
//! `LAMZU_THEME=light|dark` pins the appearance; `LAMZU_IPC_ENDPOINT`
//! picks the agent; `LAMZU_NO_SPAWN=1` never starts `lamzud`.
//!
//! Threads: gpui's main thread renders [`views::MainView`]; the agent link
//! (`lamzu_app::agent`) runs the blocking IPC client on two background
//! threads and sends [`AgentEvent`]s over an async channel that a gpui task
//! drains into the view-model.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod theme;
mod ui;
mod views;

use std::borrow::Cow;
use std::time::Instant;

use gpui_kit::*;

use lamzu_app::agent::{AgentCmd, AgentEvent, AgentLink, AgentOptions};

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

fn window_options(title: &str, cx: &mut App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(720.), px(600.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(480.), px(520.))),
        titlebar: Some(TitlebarOptions {
            title: Some(title.to_string().into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn main() {
    let started = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let measure = args.iter().any(|a| a == "--measure-startup");
    let gallery = args.iter().any(|a| a == "--gallery");

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            load_fonts(cx);
            theme::install(cx);
            views::main_view::bind_keys(cx);

            let title = if gallery {
                "lamzuctl gallery"
            } else {
                "lamzuctl"
            };
            let options = window_options(title, cx);
            let first_frame = move |window: &mut Window| {
                if measure {
                    window.on_next_frame(move |_, _| {
                        eprintln!("first-frame-ms={}", started.elapsed().as_millis());
                    });
                }
            };
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            if gallery {
                gpui_kit::open_window(options, cx, move |window, cx| {
                    theme::follow_os_appearance(window, cx);
                    first_frame(window);
                    cx.new(|cx| views::gallery::Gallery::new(window, cx))
                })
                .detach_and_log_err(cx);
                return;
            }
            gpui_kit::open_window(options, cx, move |window, cx| {
                theme::follow_os_appearance(window, cx);
                first_frame(window);
                let (tx, rx) = async_channel::unbounded::<AgentEvent>();
                let link = AgentLink::start(AgentOptions::default(), move |e| {
                    let _ = tx.send_blocking(e);
                });
                let view =
                    cx.new(|cx| views::MainView::new(Some(link.clone()), Some(rx), window, cx));
                window.on_window_should_close(cx, move |_, _| {
                    link.send(AgentCmd::Shutdown);
                    true
                });
                view
            })
            .detach_and_log_err(cx);
        });
}
