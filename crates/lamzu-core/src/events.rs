//! Push events sent by the mouse as input reports.
//!
//! Events arrive as input report ID 4 (8 data bytes) on a different HID
//! interface than the command channel: MI_01, usage page 0xFFA0, usage
//! 0x0001 (see [`crate::find_event_interface`]). With hidapi, `read()` on
//! that interface returns `[0x04, type, payload...]`. On Linux the MI_01
//! hidraw node also delivers the other report IDs of that interface (media
//! keys etc.), so anything not starting with 0x04 is ignored.
//!
//! Layouts follow the official web app's input-report handler. No event
//! needs to be enabled first; whether the firmware sends events while no
//! host listener is open is unknown.

use crate::protocol::polling_rate_to_hz;
use crate::rules::decode_lod;
use crate::types::{DpiStage, PerformanceMode};

/// Input report ID that carries events.
pub const EVENT_REPORT_ID: u8 = 0x04;

/// A decoded push event.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum DeviceEvent {
    /// The active DPI stage or its value changed on the mouse (type 0x01).
    DpiChanged {
        /// Active stage, 1-based.
        stage: u8,
        /// DPI of that stage.
        dpi: DpiStage,
    },
    /// The active profile changed (type 0x02). The payload is not parsed by
    /// the official app; re-read the profile.
    ProfileChanged,
    /// Battery update (type 0x03). Note the order: percent, then charging
    /// (the reverse of the battery feature-report reply).
    Battery {
        /// Battery percentage.
        percentage: u8,
        /// Whether the mouse is charging.
        charging: bool,
    },
    /// Wireless link state (type 0x06): `false` when the mouse went to
    /// sleep / out of range, `true` when it is back. The official app does
    /// not re-read anything on reconnect.
    Link {
        /// Whether the mouse is connected.
        connected: bool,
    },
    /// Lift-off distance changed (type 0x07), in millimeters.
    LodChanged {
        /// New LOD in millimeters.
        lod_mm: f32,
    },
    /// Polling rate changed (type 0x08), in Hz.
    PollingRateChanged {
        /// New polling rate in Hz.
        hz: u16,
    },
    /// Performance mode changed (type 0x0D).
    PerformanceChanged {
        /// Competition (1) or High-Speed (0).
        mode: PerformanceMode,
        /// 20K FPS state.
        extreme_20k_fps: bool,
    },
    /// An event type this library does not know yet.
    Unknown {
        /// Event type byte.
        kind: u8,
        /// The bytes after the type.
        payload: Vec<u8>,
    },
}

impl DeviceEvent {
    /// Parse an input report as returned by hidapi `read()` (report ID at
    /// `[0]`). Returns `None` for other report IDs and empty reports.
    pub fn parse(report: &[u8]) -> Option<Self> {
        let (&id, rest) = report.split_first()?;
        if id != EVENT_REPORT_ID {
            return None;
        }
        let (&kind, payload) = rest.split_first()?;
        let at = |i: usize| payload.get(i).copied().unwrap_or(0);
        let be = |i: usize| u16::from_be_bytes([at(i), at(i + 1)]);
        Some(match kind {
            0x01 => Self::DpiChanged {
                stage: at(0),
                dpi: DpiStage { x: be(1), y: be(3) },
            },
            0x02 => Self::ProfileChanged,
            0x03 => Self::Battery {
                percentage: at(0),
                charging: at(1) == 1,
            },
            0x06 => Self::Link {
                connected: at(0) != 0,
            },
            0x07 => Self::LodChanged {
                lod_mm: decode_lod(at(0)),
            },
            0x08 => Self::PollingRateChanged {
                hz: polling_rate_to_hz(at(0)),
            },
            0x0D => Self::PerformanceChanged {
                mode: if at(0) == 1 {
                    PerformanceMode::Competition
                } else {
                    PerformanceMode::HighSpeed
                },
                extreme_20k_fps: at(1) == 1,
            },
            kind => Self::Unknown {
                kind,
                payload: payload.to_vec(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(bytes: &[u8]) -> Vec<u8> {
        let mut r = vec![0u8; 9];
        r[..bytes.len()].copy_from_slice(bytes);
        r
    }

    #[test]
    fn dpi_changed() {
        let e = DeviceEvent::parse(&report(&[0x04, 0x01, 3, 0x06, 0x40, 0x0C, 0x80])).unwrap();
        assert_eq!(
            e,
            DeviceEvent::DpiChanged {
                stage: 3,
                dpi: DpiStage { x: 1600, y: 3200 }
            }
        );
    }

    #[test]
    fn simple_events() {
        assert_eq!(
            DeviceEvent::parse(&report(&[0x04, 0x02, 2])),
            Some(DeviceEvent::ProfileChanged)
        );
        assert_eq!(
            DeviceEvent::parse(&report(&[0x04, 0x03, 76, 1])),
            Some(DeviceEvent::Battery {
                percentage: 76,
                charging: true
            })
        );
        assert_eq!(
            DeviceEvent::parse(&report(&[0x04, 0x06, 0])),
            Some(DeviceEvent::Link { connected: false })
        );
        assert_eq!(
            DeviceEvent::parse(&report(&[0x04, 0x06, 1])),
            Some(DeviceEvent::Link { connected: true })
        );
        assert_eq!(
            DeviceEvent::parse(&report(&[0x04, 0x07, 0x87])),
            Some(DeviceEvent::LodChanged { lod_mm: 0.7 })
        );
        assert_eq!(
            DeviceEvent::parse(&report(&[0x04, 0x08, 0x80])),
            Some(DeviceEvent::PollingRateChanged { hz: 8000 })
        );
        assert_eq!(
            DeviceEvent::parse(&report(&[0x04, 0x0D, 1, 1])),
            Some(DeviceEvent::PerformanceChanged {
                mode: PerformanceMode::Competition,
                extreme_20k_fps: true
            })
        );
        assert_eq!(
            DeviceEvent::parse(&report(&[0x04, 0x0D, 0, 0])),
            Some(DeviceEvent::PerformanceChanged {
                mode: PerformanceMode::HighSpeed,
                extreme_20k_fps: false
            })
        );
    }

    #[test]
    fn unknown_and_foreign_reports() {
        assert!(matches!(
            DeviceEvent::parse(&report(&[0x04, 0xA5, 1, 1])),
            Some(DeviceEvent::Unknown { kind: 0xA5, .. })
        ));
        // Report ID 5 (same interface on Linux) and empty reads are ignored.
        assert_eq!(DeviceEvent::parse(&report(&[0x05, 0x01])), None);
        assert_eq!(DeviceEvent::parse(&[]), None);
        assert_eq!(DeviceEvent::parse(&[0x04]), None);
    }
}
