//! Bundled assets: our 1.5-stroke Lucide icons (SPEC §12, §14.1), with
//! gpui-kit's own bundle as a fallback.
//!
//! The SVGs in `assets/icons/` are Lucide icons (ISC, see
//! `assets/icons/LICENSE`) redrawn at stroke 1.5. gpui-kit's components ask
//! for icons by the same `icons/<name>.svg` paths, so ours replace theirs;
//! any other kit icon is served with its stroke rewritten to 1.5, so the
//! whole window uses one stroke width.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

/// Icons the app draws itself. Some are only requested by gpui-kit's
/// components by path (chevrons, minus), which our files replace.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    BatteryLow,
    BatteryMedium,
    BatteryFull,
    BatteryCharging,
    BatteryWarning,
    Check,
    X,
    Plus,
    Minus,
    Pencil,
    Mouse,
    RotateCw,
    ChevronDown,
    ChevronUp,
    Loader,
    CircleAlert,
    Moon,
    Unplug,
    Lock,
}

macro_rules! icons {
    ($($glyph:ident => $file:literal),* $(,)?) => {
        impl Glyph {
            /// Asset path.
            pub fn path(self) -> &'static str {
                match self { $(Glyph::$glyph => concat!("icons/", $file),)* }
            }
        }
        const ICONS: &[(&str, &[u8])] = &[
            $((concat!("icons/", $file), include_bytes!(concat!("../assets/icons/", $file))),)*
        ];
    };
}

icons! {
    BatteryLow => "battery-low.svg",
    BatteryMedium => "battery-medium.svg",
    BatteryFull => "battery-full.svg",
    BatteryCharging => "battery-charging.svg",
    BatteryWarning => "battery-warning.svg",
    Check => "check.svg",
    X => "x.svg",
    Plus => "plus.svg",
    Minus => "minus.svg",
    Pencil => "pencil.svg",
    Mouse => "mouse.svg",
    RotateCw => "rotate-cw.svg",
    ChevronDown => "chevron-down.svg",
    ChevronUp => "chevron-up.svg",
    Loader => "loader-circle.svg",
    CircleAlert => "circle-alert.svg",
    Moon => "moon.svg",
    Unplug => "unplug.svg",
    Lock => "lock.svg",
}

/// Our icons first, then gpui-kit's (restroked).
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = ICONS.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        let loaded = gpui_kit::assets::Assets.load(path)?;
        Ok(loaded.map(|bytes| {
            if path.ends_with(".svg") {
                let svg = String::from_utf8_lossy(&bytes)
                    .replace("stroke-width=\"2\"", "stroke-width=\"1.5\"");
                Cow::Owned(svg.into_bytes())
            } else {
                bytes
            }
        }))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = gpui_kit::assets::Assets.list(path)?;
        for (p, _) in ICONS {
            if p.starts_with(path) && !all.iter().any(|a| a.as_ref() == *p) {
                all.push(SharedString::from(*p));
            }
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_restroked() {
        let ours = AppAssets.load(Glyph::Check.path()).unwrap().unwrap();
        assert!(String::from_utf8_lossy(&ours).contains("stroke-width=\"1.5\""));
        // A kit-only icon is rewritten on the fly.
        let kit = AppAssets.load("icons/search.svg").unwrap().unwrap();
        let kit = String::from_utf8_lossy(&kit);
        assert!(kit.contains("stroke-width=\"1.5\"") && !kit.contains("stroke-width=\"2\""));
    }
}
