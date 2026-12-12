//! A monochrome tray glyph generated in code: a mouse outline with a wheel.
//!
//! White on a dark taskbar and near-black (#1C1917) on a light one, following
//! the Windows `SystemUsesLightTheme` value (SPEC §14.1); the agent rebuilds it
//! on theme change. macOS recolours it automatically as a template image. The
//! ≤15% battery variant (SPEC §9) is a TODO for the real agent.

use tray_icon::{BadIcon, Icon};

use crate::win_dark_menu::system_uses_light_theme;

const SIZE: u32 = 32;

pub fn mouse_glyph() -> Result<Icon, BadIcon> {
    let ink: [u8; 4] = if system_uses_light_theme() {
        [0x1C, 0x19, 0x17, 255]
    } else {
        [255, 255, 255, 255]
    };
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    // Body: a rounded rectangle (a stadium) centred, 18 x 28 px, 2 px stroke.
    let (cx, w, top, bottom) = (15.5f32, 9.0f32, 2.0f32, 29.0f32);
    let r = w; // corner radius = half width -> pill
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (px, py) = (x as f32, y as f32);
            let dx = (px - cx).abs();
            // Signed distance to a vertical capsule.
            let cy = py.clamp(top + r, bottom - r);
            let d = ((dx * dx) + (py - cy) * (py - cy)).sqrt() - r;
            let stroke = d.abs() <= 1.0;
            // Wheel: short vertical bar in the top half.
            let wheel = dx <= 1.0 && (7.0..=12.0).contains(&py);
            if stroke || wheel {
                let i = ((y * SIZE + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&ink);
            }
        }
    }
    Icon::from_rgba(rgba, SIZE, SIZE)
}
