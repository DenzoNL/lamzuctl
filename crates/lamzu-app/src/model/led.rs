//! DPI LED colours: what the mouse stores vs. what the UI paints.
//!
//! The mouse stores saturated LED values (pure red is `#FF0000`). Painted
//! as-is they are the loudest thing in the window, so the UI shows muted
//! swatches (the mockup's LED tokens, SPEC §12) and writes the pure value.

use lamzu_core::RgbColor;

/// A preset: the value written to the mouse and the swatch shown for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedPreset {
    /// Accessible name.
    pub name: &'static str,
    /// Value written to the mouse.
    pub device: RgbColor,
    /// Muted swatch colour (0xRRGGBB).
    pub swatch: u32,
}

const fn rgb(r: u8, g: u8, b: u8) -> RgbColor {
    RgbColor { r, g, b }
}

/// Preset LED colours, in popover order.
pub const PRESETS: [LedPreset; 7] = [
    LedPreset {
        name: "Red",
        device: rgb(0xFF, 0x00, 0x00),
        swatch: 0xE5484D,
    },
    LedPreset {
        name: "Green",
        device: rgb(0x00, 0xFF, 0x00),
        swatch: 0x2FA36B,
    },
    LedPreset {
        name: "Blue",
        device: rgb(0x00, 0x00, 0xFF),
        swatch: 0x3E63DD,
    },
    LedPreset {
        name: "Yellow",
        device: rgb(0xFF, 0xFF, 0x00),
        swatch: 0xE3CF3E,
    },
    LedPreset {
        name: "Magenta",
        device: rgb(0xFF, 0x00, 0xFF),
        swatch: 0xD23A9E,
    },
    LedPreset {
        name: "Cyan",
        device: rgb(0x00, 0xFF, 0xFF),
        swatch: 0x2EA7B8,
    },
    LedPreset {
        name: "White",
        device: rgb(0xFF, 0xFF, 0xFF),
        swatch: 0xE7E5E4,
    },
];

fn distance(a: RgbColor, b: RgbColor) -> u32 {
    let d = |x: u8, y: u8| (i32::from(x) - i32::from(y)).unsigned_abs();
    d(a.r, b.r) + d(a.g, b.g) + d(a.b, b.b)
}

/// The swatch to paint for a stored LED colour: the preset's token when
/// the colour is (close to) a preset, otherwise the colour pulled 25 %
/// towards grey.
pub fn swatch(c: RgbColor) -> u32 {
    if let Some(p) = PRESETS.iter().find(|p| distance(p.device, c) <= 48) {
        return p.swatch;
    }
    let mute = |v: u8| ((u32::from(v) * 3 + 0x80) / 4).min(255);
    (mute(c.r) << 16) | (mute(c.g) << 8) | mute(c.b)
}

/// The preset a stored colour is, if any.
pub fn preset_of(c: RgbColor) -> Option<&'static LedPreset> {
    PRESETS.iter().find(|p| p.device == c)
}

/// Parse "#RRGGBB" / "RRGGBB" (case-insensitive).
pub fn parse_hex(s: &str) -> Option<RgbColor> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_muted_and_others_pulled_to_grey() {
        assert_eq!(swatch(rgb(0xFF, 0, 0)), 0xE5484D);
        assert_eq!(swatch(rgb(0xF0, 0x08, 0x08)), 0xE5484D);
        assert_eq!(swatch(rgb(0x80, 0x80, 0x80)), 0x808080);
        assert_eq!(swatch(rgb(0, 0x80, 0xFF)), 0x2080DF);
        assert_eq!(preset_of(rgb(0, 0, 0xFF)).map(|p| p.name), Some("Blue"));
    }

    #[test]
    fn hex() {
        assert_eq!(parse_hex("#ff8000"), Some(rgb(0xFF, 0x80, 0)));
        assert_eq!(parse_hex("00FF00"), Some(rgb(0, 0xFF, 0)));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("#GG0000"), None);
    }
}
