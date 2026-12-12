//! Push events sent by the mouse as input reports.
//!
//! Events arrive as input report ID 4 (8 data bytes) on a different HID
//! interface than the command channel: MI_01, usage page 0xFFA0, usage
//! 0x0001 (see [`crate::find_event_interface`]). With hidapi, `read()` on
//! that interface returns `[0x04, type, payload...]`. On Linux the MI_01
//! hidraw node also delivers the other report IDs of that interface (media
//! keys etc.), so anything not starting with 0x04 is ignored.
//!
//! Layouts follow the official web app's input-report handler and are
//! confirmed on a Maya X with its 8K dongle: no enable command is needed.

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
    /// sleep / out of range or its cable was plugged in, `true` when it is
    /// back. Link-up can arrive twice in a row; treat it as a state, not as
    /// a toggle. The official app does not re-read anything on reconnect.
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
    /// Sent after every link-up (type 0xA5) with the mouse's USB vendor ID
    /// (0x373E on a Maya X). Informational; the official app treats
    /// `A5 01 01` as a disconnect only on the Orcus V2.
    LinkIdentity {
        /// Vendor ID reported by the mouse.
        vid: u16,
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
            0xA5 => Self::LinkIdentity { vid: be(0) },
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

    /// Reports captured from a Maya X with its 8K dongle (FFA0:0001).
    const CAPTURED: &[[u8; 9]] = &[
        [0x04, 0x01, 0x01, 0x06, 0x40, 0x06, 0x40, 0x00, 0x00],
        [0x04, 0x01, 0x02, 0x0c, 0x80, 0x0c, 0x80, 0x00, 0x00],
        [0x04, 0x06, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        [0x04, 0xa5, 0x37, 0x3e, 0x00, 0x00, 0x00, 0x00, 0x00],
        [0x04, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        [0x04, 0x03, 0x64, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    ];

    #[test]
    fn golden_events() {
        let parsed: Vec<_> = CAPTURED
            .iter()
            .map(|r| DeviceEvent::parse(r).unwrap())
            .collect();
        assert_eq!(
            parsed,
            [
                DeviceEvent::DpiChanged {
                    stage: 1,
                    dpi: DpiStage { x: 1600, y: 1600 }
                },
                DeviceEvent::DpiChanged {
                    stage: 2,
                    dpi: DpiStage { x: 3200, y: 3200 }
                },
                DeviceEvent::Link { connected: true },
                DeviceEvent::LinkIdentity { vid: 0x373E },
                DeviceEvent::Link { connected: false },
                DeviceEvent::Battery {
                    percentage: 100,
                    charging: false
                },
            ]
        );
    }

    fn report(bytes: &[u8]) -> Vec<u8> {
        let mut r = vec![0u8; 9];
        r[..bytes.len()].copy_from_slice(bytes);
        r
    }

    #[test]
    fn events_from_the_app_source() {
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
            DeviceEvent::parse(&report(&[0x04, 0x42, 1, 2])),
            Some(DeviceEvent::Unknown { kind: 0x42, .. })
        ));
        // Report ID 5 (same interface on Linux) and empty reads are ignored.
        assert_eq!(DeviceEvent::parse(&report(&[0x05, 0x01])), None);
        assert_eq!(DeviceEvent::parse(&[]), None);
        assert_eq!(DeviceEvent::parse(&[0x04]), None);
    }
}
