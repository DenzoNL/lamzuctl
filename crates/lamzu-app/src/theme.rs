//! Design tokens (SPEC §12, "Quiet instrument") and their mapping onto a
//! gpui-kit theme.
//!
//! Our tokens are the single source of truth. gpui-kit themes are
//! JSON-described `ThemeConfig`s keyed by dotted names ("primary.background",
//! "tab_bar.segmented.background", ...), so we render our tokens into one
//! `ThemeSet` JSON document, register it, and point the global theme's light and
//! dark slots at it. Following the OS appearance is then
//! `Theme::sync_system_appearance`.

use gpui_kit::component::theme::{Theme, ThemeMode, ThemeRegistry};
use gpui_kit::{App, Hsla, Pixels, SharedString, Window, px, rgb};

pub const FONT_SANS: &str = "Geist";
pub const FONT_MONO: &str = "Geist Mono";

/// 4 px spacing scale.
pub const SPACE_1: Pixels = px(4.);
pub const SPACE_2: Pixels = px(8.);
pub const SPACE_3: Pixels = px(12.);
pub const SPACE_4: Pixels = px(16.);
pub const SPACE_5: Pixels = px(20.);
pub const SPACE_6: Pixels = px(24.);

/// Type scale: four sizes (SPEC §12).
pub const TEXT_SM: Pixels = px(12.);
pub const TEXT_MD: Pixels = px(13.);
pub const TEXT_LG: Pixels = px(15.);
/// Line heights matching the sizes (4 px grid).
pub const LINE_SM: Pixels = px(16.);
pub const LINE_MD: Pixels = px(20.);

pub const ROW_HEIGHT: Pixels = px(28.);
pub const CONTROL_HEIGHT: Pixels = px(24.);
/// The 560 px content column (SPEC §12) plus a 16 px gutter on each side.
pub const COLUMN_WIDTH: Pixels = px(592.);
pub const CONTROL_RADIUS: Pixels = px(6.);
pub const ICON_SIZE: Pixels = px(16.);
pub const ICON_SIZE_SM: Pixels = px(12.);

/// One appearance's worth of tokens (the mockup's direction A).
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub bg: u32,
    pub surface: u32,
    pub border: u32,
    pub border_strong: u32,
    pub text: u32,
    pub muted: u32,
    /// Ink accent: text colour in light mode, inverts to near-white in dark.
    pub accent: u32,
    /// Text on top of the accent.
    pub on_accent: u32,
    /// Hover fill and segmented-control track.
    pub subtle: u32,
    /// Switch track when off.
    pub knob_off: u32,
    /// Failure text.
    pub danger: u32,
    /// Link dot, "confirmed" check.
    pub ok: u32,
    /// Brief background of a row changed from outside.
    pub highlight: u32,
}

pub const LIGHT: Tokens = Tokens {
    bg: 0xFAFAF9,
    surface: 0xFFFFFF,
    border: 0xE7E5E4,
    border_strong: 0xD6D3D1,
    text: 0x1C1917,
    muted: 0x78716C,
    accent: 0x1C1917,
    on_accent: 0xFAFAF9,
    subtle: 0xF5F5F4,
    knob_off: 0xD6D3D1,
    danger: 0xDC2626,
    ok: 0x16A34A,
    highlight: 0xEFEDEA,
};

pub const DARK: Tokens = Tokens {
    bg: 0x111110,
    surface: 0x1A1A19,
    border: 0x2A2A28,
    border_strong: 0x3A3A37,
    text: 0xEDEDEC,
    muted: 0x8F8D88,
    accent: 0xEDEDEC,
    on_accent: 0x111110,
    subtle: 0x1C1C1B,
    knob_off: 0x3A3A37,
    danger: 0xF05252,
    ok: 0x3FB866,
    highlight: 0x262624,
};

/// `0xRRGGBB` as a gpui colour.
pub fn hsla(c: u32) -> Hsla {
    rgb(c).into()
}

impl Tokens {
    pub fn bg(&self) -> Hsla {
        hsla(self.bg)
    }
    pub fn surface(&self) -> Hsla {
        hsla(self.surface)
    }
    pub fn border(&self) -> Hsla {
        hsla(self.border)
    }
    pub fn border_strong(&self) -> Hsla {
        hsla(self.border_strong)
    }
    pub fn text(&self) -> Hsla {
        hsla(self.text)
    }
    pub fn muted(&self) -> Hsla {
        hsla(self.muted)
    }
    pub fn accent(&self) -> Hsla {
        hsla(self.accent)
    }
    pub fn subtle(&self) -> Hsla {
        hsla(self.subtle)
    }
    pub fn danger(&self) -> Hsla {
        hsla(self.danger)
    }
    pub fn ok(&self) -> Hsla {
        hsla(self.ok)
    }
    pub fn highlight(&self) -> Hsla {
        hsla(self.highlight)
    }
}

/// Tokens for the currently active appearance.
pub fn tokens(cx: &App) -> &'static Tokens {
    if Theme::global(cx).is_dark() {
        &DARK
    } else {
        &LIGHT
    }
}

fn hex(c: u32) -> String {
    format!("#{c:06X}")
}

fn theme_config_json(name: &str, mode: &str, t: &Tokens) -> String {
    let (bg, surface, border, strong, text, muted, accent, on_accent, subtle, knob_off) = (
        hex(t.bg),
        hex(t.surface),
        hex(t.border),
        hex(t.border_strong),
        hex(t.text),
        hex(t.muted),
        hex(t.accent),
        hex(t.on_accent),
        hex(t.subtle),
        hex(t.knob_off),
    );
    let danger = hex(t.danger);
    format!(
        r##"{{
  "name": "{name}", "mode": "{mode}",
  "font.family": "{FONT_SANS}", "font.size": 13,
  "mono_font.family": "{FONT_MONO}", "mono_font.size": 13,
  "radius": 6, "radius.lg": 8, "shadow": false,
  "colors": {{
    "background": "{bg}", "foreground": "{text}", "border": "{border}",
    "accent.background": "{subtle}", "accent.foreground": "{text}",
    "muted.background": "{subtle}", "muted.foreground": "{muted}",
    "primary.background": "{accent}", "primary.foreground": "{on_accent}",
    "primary.hover.background": "{accent}", "primary.active.background": "{accent}",
    "secondary.background": "{surface}", "secondary.foreground": "{text}",
    "secondary.hover.background": "{subtle}", "secondary.active.background": "{border}",
    "danger.background": "{danger}", "danger.foreground": "{on_accent}",
    "input.border": "{border}", "ring": "{accent}", "caret": "{text}",
    "selection.background": "{strong}",
    "popover.background": "{surface}", "popover.foreground": "{text}",
    "list.background": "{surface}", "list.hover.background": "{subtle}",
    "list.active.background": "{subtle}", "list.active.border": "{border}",
    "switch.background": "{knob_off}", "switch.thumb.background": "{surface}",
    "tab.background": "{bg}", "tab.foreground": "{muted}",
    "tab.active.background": "{surface}", "tab.active.foreground": "{text}",
    "tab_bar.background": "{bg}", "tab_bar.segmented.background": "{subtle}",
    "title_bar.background": "{bg}", "title_bar.border": "{border}",
    "window.border": "{border}",
    "scrollbar.background": "{bg}00", "scrollbar.thumb.background": "{muted}80"
  }}
}}"##
    )
}

/// Register our light + dark theme and make them the active pair.
pub fn install(cx: &mut App) {
    const LIGHT_NAME: &str = "lamzuctl Quiet Light";
    const DARK_NAME: &str = "lamzuctl Quiet Dark";
    let json = format!(
        r#"{{ "name": "lamzuctl", "themes": [{}, {}] }}"#,
        theme_config_json(LIGHT_NAME, "light", &LIGHT),
        theme_config_json(DARK_NAME, "dark", &DARK),
    );
    ThemeRegistry::global_mut(cx)
        .load_themes_from_str(&json)
        .expect("built-in theme JSON is valid");

    let themes = ThemeRegistry::global(cx).themes().clone();
    let light = themes[&SharedString::from(LIGHT_NAME)].clone();
    let dark = themes[&SharedString::from(DARK_NAME)].clone();
    {
        let theme = Theme::global_mut(cx);
        theme.light_theme = light;
        theme.dark_theme = dark;
    }
    Theme::change(cx.window_appearance(), None, cx);
}

/// Follow the OS light/dark preference for the lifetime of `window`.
///
/// `LAMZU_THEME=light|dark` pins one appearance (screenshots, the gallery).
pub fn follow_os_appearance(window: &mut Window, cx: &mut App) {
    match std::env::var("LAMZU_THEME").as_deref() {
        Ok("light") => return Theme::change(ThemeMode::Light, Some(window), cx),
        Ok("dark") => return Theme::change(ThemeMode::Dark, Some(window), cx),
        _ => {}
    }
    Theme::sync_system_appearance(Some(window), cx);
    window
        .observe_window_appearance(|window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        })
        .detach();
}
