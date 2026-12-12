//! Effective capabilities for the device on screen.

use lamzu_core::{DeviceState, lookup_device};
use lamzu_ipc::{Capabilities, DeviceInfo};

/// Capabilities to render with, and whether they are only the
/// conservative common set (unknown model, SPEC §8).
#[derive(Debug, Clone, PartialEq)]
pub struct EffectiveCaps {
    /// What to show.
    pub caps: Capabilities,
    /// True when the model is unknown and `caps` is [`conservative`].
    pub unknown_model: bool,
}

/// The conservative common capability set for an unknown model: options
/// every supported model shares, no model-specific extras.
pub fn conservative() -> Capabilities {
    Capabilities {
        max_dpi: 26000,
        max_dpi_stages: lamzu_core::rules::MAX_DPI_STAGES,
        profiles: lamzu_core::DEFAULT_PROFILE_COUNT,
        polling_rates: vec![500, 1000],
        lod_mm: vec![1.0, 2.0],
        // The intersection of the short (10 s–30 min) and long (1–25 min)
        // option sets.
        sleep_times_s: vec![60, 300, 600],
        extreme_20k_fps: false,
        angle_tune: false,
        xy_split: false,
    }
}

/// Pick the capabilities for `state`: the agent's device entry when it has
/// them, else our own table by USB IDs, else the conservative set.
pub fn effective(state: &DeviceState, device: Option<&DeviceInfo>) -> EffectiveCaps {
    if let Some(caps) = device.and_then(|d| d.capabilities.clone()) {
        return EffectiveCaps {
            caps,
            unknown_model: false,
        };
    }
    let known = lookup_device(state.vendor_id, state.product_id);
    match known.and_then(|d| d.model().map(|m| (d, m))) {
        Some((d, m)) => EffectiveCaps {
            caps: Capabilities::from_core(&m.capabilities, d.connection),
            unknown_model: false,
        },
        None => EffectiveCaps {
            caps: conservative(),
            unknown_model: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lamzu_core::fake::FakeMouse;

    #[test]
    fn known_model_from_the_table_unknown_is_conservative() {
        let mut state = FakeMouse::new().controller().read_state().unwrap();
        let caps = effective(&state, None);
        assert!(!caps.unknown_model);
        assert_eq!(caps.caps.polling_rates, vec![500, 1000, 2000, 4000, 8000]);
        state.vendor_id = 0x373E;
        state.product_id = 0x7777;
        let caps = effective(&state, None);
        assert!(caps.unknown_model);
        assert_eq!(caps.caps, conservative());
    }
}
