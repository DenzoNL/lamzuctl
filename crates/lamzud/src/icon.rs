//! A monochrome tray glyph generated in code: a mouse outline with a wheel.
//!
//! White-on-transparent, which reads on the Windows 11 taskbar (dark by
//! default) and is recoloured automatically by macOS when marked as a template
//! image. A light-taskbar variant (or following `SystemUsesLightTheme`) is a
//! TODO for the real agent, as is the ≤15% battery variant (SPEC §9).

use tray_icon::{BadIcon, Icon};

const SIZE: u32 = 32;

pub fn mouse_glyph() -> Result<Icon, BadIcon> {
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
                rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
    Icon::from_rgba(rgba, SIZE, SIZE)
}
