//! Lamzu HID protocol constants, command building and response validation.
//!
//! # Packet layout
//!
//! Commands and responses are 64-byte feature reports with report ID 0.
//! hidapi prepends the report ID to both buffers, so everything below is
//! given as indices into the 65-byte hidapi buffer.
//!
//! Command (what we send, `send_buf[1..]` is the 64-byte command):
//!
//! ```text
//! [0] report ID (0x00)
//! [1] 0x00
//! [2] 0x00
//! [3] device ID   (0x02 mouse, 0x00 dongle)
//! [4] payload length
//! [5] category    (0x00 general, 0x01 config, 0x02 lighting, ...)
//! [6] opcode      (bit 7 set = read)
//! [7..] parameters (usually the profile ID first)
//! ```
//!
//! Response, [`STANDARD`] layout (what hidapi returns on every platform; the
//! device mirrors the request header and stamps a status marker):
//!
//! ```text
//! [0] report ID (0x00)
//! [1] status marker, 0xA0..=0xAF on success
//! [2] (unused)
//! [3] device ID
//! [4] payload length
//! [5] category echo
//! [6] opcode echo
//! [7..] data, see `Response::data`
//! ```
//!
//! The official web app also knows a "hidIndex = 1" layout in which the same
//! response arrives one byte to the left ([`SHIFTED`]). That is how a WebHID
//! buffer looks on platforms that strip the report ID; hidapi always keeps
//! the report ID, so it is not expected here. It is recognized only so the
//! firmware query keeps its historical fallback; every other command reports
//! [`Error::Unsupported`] for it.
//!
//! Evidence for the category echo at [5]: the web app's firmware programming
//! loop waits for `response[5 - hidIndex] == request[4]` (the category byte,
//! 0xB0) in its verify step. The opcode echo at [6] and the marker at [1] are
//! checked by the web app for every read and are verified on a Maya X 8K.
//!
//! All response offsets live in [`ResponseLayout`] and the `DATA_*`
//! constants below, so a protocol correction is a change in this file.
//!
//! This library only implements the "new protocol" (`IsNewProtocol = 1` in
//! the web app's model table, true for every current model): per-profile
//! queries carry the profile ID as the first parameter and the device echoes
//! it as the first data byte.

use crate::error::{Error, Result};

// Device IDs
pub(crate) const DEVICE_ID_DONGLE: u8 = 0x00;
pub(crate) const DEVICE_ID_MOUSE: u8 = 0x02;

// Categories
pub(crate) const CATEGORY_GENERAL: u8 = 0x00;
pub(crate) const CATEGORY_CONFIG: u8 = 0x01;
pub(crate) const CATEGORY_LIGHTING: u8 = 0x02;

// Read opcodes (bit 7 set = read). The opcode alone is not unique: the
// category byte disambiguates (e.g. 0x88 is debounce in category 0x00 and LOD
// in category 0x01; 0x81 is firmware / DPI stages / DPI colors).
pub(crate) const OP_GET_POLLING_RATE: u8 = 0x80;
pub(crate) const OP_GET_DPI_STAGES: u8 = 0x81;
pub(crate) const OP_GET_ACTIVE_DPI: u8 = 0x82;
pub(crate) const OP_GET_BATTERY: u8 = 0x83;
pub(crate) const OP_GET_ANGLE_SNAP: u8 = 0x84; // Category 0x01
pub(crate) const OP_GET_PROFILE: u8 = 0x85;
pub(crate) const OP_GET_DEBOUNCE: u8 = 0x88; // Category 0x00 (no category)
pub(crate) const OP_GET_LOD: u8 = 0x88; // Category 0x01 - same opcode as debounce, different category
pub(crate) const OP_GET_MOTION_SYNC: u8 = 0x89; // Category 0x01
pub(crate) const OP_GET_RIPPLE_CONTROL: u8 = 0x8A; // Category 0x01
pub(crate) const OP_GET_HYPER_MODE: u8 = 0x8B; // Category 0x01 (high speed mode)
pub(crate) const OP_GET_TRACKING_MODE: u8 = 0x93; // Category 0x01 (competition mode)
pub(crate) const OP_GET_ANGLE_TUNE: u8 = 0x94; // Category 0x01
pub(crate) const OP_GET_DPI_COLORS: u8 = 0x81; // Same opcode, different category (lighting)
pub(crate) const OP_GET_FIRMWARE_VERSION: u8 = 0x81; // Category 0x00 (no category)

// Write opcodes (bit 7 clear = write)
pub(crate) const OP_SET_PROFILE: u8 = 0x05;
pub(crate) const OP_SET_ACTIVE_DPI: u8 = 0x02;

/// Command byte offsets (into the 64-byte command, without report ID).
const CMD_DEVICE: usize = 2;
const CMD_CATEGORY: usize = 4;
const CMD_OPCODE: usize = 5;

/// Valid status markers.
const MARKER_OK: std::ops::RangeInclusive<u8> = 0xA0..=0xAF;

/// Offsets of the header fields in a response buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResponseLayout {
    /// Status marker (0xA0..=0xAF on success).
    pub marker: usize,
    /// Category echo.
    pub category: usize,
    /// Opcode echo.
    pub opcode: usize,
    /// First data byte.
    pub data: usize,
}

/// Response layout returned by hidapi (report ID kept at [0]).
pub(crate) const STANDARD: ResponseLayout = ResponseLayout {
    marker: 1,
    category: 5,
    opcode: 6,
    data: 7,
};

/// The web app's "hidIndex = 1" layout: everything one byte to the left.
pub(crate) const SHIFTED: ResponseLayout = ResponseLayout {
    marker: 0,
    category: 4,
    opcode: 5,
    data: 6,
};

// Data offsets, relative to `ResponseLayout::data`, per command.

/// Get profile: active profile ID (1-based; 0 from a sleeping mouse).
pub(crate) const DATA_PROFILE: usize = 0;
/// Get battery: charging flag.
pub(crate) const DATA_BATTERY_CHARGING: usize = 0;
/// Get battery: percentage.
pub(crate) const DATA_BATTERY_PERCENT: usize = 1;
/// Per-profile single-byte value (polling rate, active stage, LOD, flags...).
/// Per-profile queries echo the profile ID as data byte 0; the value follows.
pub(crate) const DATA_PROFILE_VALUE: usize = 1;
/// Get DPI stages: number of stages.
pub(crate) const DATA_DPI_STAGE_COUNT: usize = 1;
/// Get DPI stages: first stage (X_hi, X_lo, Y_hi, Y_lo per stage).
pub(crate) const DATA_DPI_STAGES: usize = 2;
/// Get DPI colors: first color (R, G, B per stage).
pub(crate) const DATA_DPI_COLORS: usize = 1;
/// Get firmware: major, minor, patch, build.
pub(crate) const DATA_FIRMWARE: usize = 0;

/// Build a 64-byte command packet for the Lamzu protocol
///
/// # Panics
/// Panics if `params` is longer than 58 bytes (the space left after the header).
pub(crate) fn build_command(
    device_id: u8,
    payload_len: u8,
    category: u8,
    opcode: u8,
    params: &[u8],
) -> [u8; 64] {
    let mut cmd = [0u8; 64];
    cmd[CMD_DEVICE] = device_id;
    cmd[3] = payload_len;
    cmd[CMD_CATEGORY] = category;
    cmd[CMD_OPCODE] = opcode;
    cmd[6..6 + params.len()].copy_from_slice(params);
    cmd
}

/// Device ID byte of a command.
pub(crate) fn command_device(command: &[u8; 64]) -> u8 {
    command[CMD_DEVICE]
}

/// Category byte of a command.
pub(crate) fn command_category(command: &[u8; 64]) -> u8 {
    command[CMD_CATEGORY]
}

/// Opcode byte of a command.
pub(crate) fn command_opcode(command: &[u8; 64]) -> u8 {
    command[CMD_OPCODE]
}

/// Check whether `response` answers `command` and in which layout.
///
/// A response matches when its marker is a success marker and both the
/// category and opcode echo match the command. Returns `None` for an error
/// marker or a stale / not-yet-ready response.
pub(crate) fn match_response(command: &[u8; 64], response: &[u8]) -> Option<ResponseLayout> {
    let category = command_category(command);
    let opcode = command_opcode(command);
    [STANDARD, SHIFTED].into_iter().find(|layout| {
        let at = |i: usize| response.get(i).copied();
        at(layout.marker).is_some_and(|m| MARKER_OK.contains(&m))
            && at(layout.category) == Some(category)
            && at(layout.opcode) == Some(opcode)
    })
}

/// A validated response.
#[derive(Debug, Clone)]
pub(crate) struct Response {
    bytes: Vec<u8>,
    layout: ResponseLayout,
    opcode: u8,
}

impl Response {
    /// Validate `bytes` as the answer to `command`.
    pub(crate) fn parse(command: &[u8; 64], bytes: Vec<u8>) -> Option<Self> {
        let layout = match_response(command, &bytes)?;
        Some(Self {
            bytes,
            layout,
            opcode: command_opcode(command),
        })
    }

    /// The response's layout.
    #[cfg(test)]
    pub(crate) fn layout(&self) -> ResponseLayout {
        self.layout
    }

    fn require_standard(&self) -> Result<()> {
        if self.layout == STANDARD {
            Ok(())
        } else {
            Err(Error::Unsupported(
                "byte-shifted (hidIndex=1) response layout; only the firmware query supports it",
            ))
        }
    }

    /// Data byte `index` (relative to the data start) in the standard layout.
    pub(crate) fn data(&self, index: usize) -> Result<u8> {
        self.require_standard()?;
        self.byte(self.layout.data + index)
    }

    /// Data from `index` (relative to the data start) to the end, in the
    /// standard layout.
    pub(crate) fn data_from(&self, index: usize) -> Result<&[u8]> {
        self.require_standard()?;
        Ok(self
            .bytes
            .get(self.layout.data + index..)
            .unwrap_or_default())
    }

    /// True when the response is in the standard layout and every data byte
    /// is zero: what the dongle answers for a sleeping mouse.
    pub(crate) fn has_zero_data(&self) -> bool {
        self.layout == STANDARD
            && self
                .bytes
                .get(self.layout.data..)
                .unwrap_or_default()
                .iter()
                .all(|&b| b == 0)
    }

    /// Data byte `index` in whichever layout the response arrived in.
    ///
    /// Only for commands whose payload is known to be layout-independent
    /// (the firmware query, per the web app).
    pub(crate) fn data_any_layout(&self, index: usize) -> Result<u8> {
        self.byte(self.layout.data + index)
    }

    fn byte(&self, index: usize) -> Result<u8> {
        self.bytes
            .get(index)
            .copied()
            .ok_or_else(|| Error::BadResponse {
                opcode: self.opcode,
                reason: format!(
                    "response too short: expected at least {} bytes, got {}",
                    index + 1,
                    self.bytes.len()
                ),
            })
    }
}

/// Convert raw polling rate value to Hz
pub(crate) fn polling_rate_to_hz(raw: u8) -> u16 {
    match raw {
        0x01 | 0x10 => 1000,
        0x02 => 500,
        0x04 => 250,
        0x08 => 125,
        // Extended polling rates for 2K/4K/8K devices. 0x40 -> 4000 is
        // verified on a Maya X 8K; 0x20 -> 2000 follows the same pattern.
        0x20 => 2000,
        0x40 => 4000,
        0x80 => 8000,
        _ => raw as u16,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_command_layout() {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x02,
            CATEGORY_CONFIG,
            OP_SET_ACTIVE_DPI,
            &[3, 4],
        );
        assert_eq!(
            &cmd[..8],
            &[
                0,
                0,
                DEVICE_ID_MOUSE,
                0x02,
                CATEGORY_CONFIG,
                OP_SET_ACTIVE_DPI,
                3,
                4
            ]
        );
        assert!(cmd[8..].iter().all(|&b| b == 0));
    }

    fn lod_cmd() -> [u8; 64] {
        build_command(DEVICE_ID_MOUSE, 0x02, CATEGORY_CONFIG, OP_GET_LOD, &[1])
    }

    #[test]
    fn standard_response_matches() {
        let resp = [0x00, 0xA1, 0x00, 0x02, 0x02, 0x01, 0x88, 0x01, 0x02];
        assert_eq!(match_response(&lod_cmd(), &resp), Some(STANDARD));
        let r = Response::parse(&lod_cmd(), resp.to_vec()).unwrap();
        assert_eq!(r.data(DATA_PROFILE_VALUE).unwrap(), 0x02);
    }

    #[test]
    fn marker_range() {
        for marker in [0xA0, 0xAF] {
            let resp = [0x00, marker, 0x00, 0x02, 0x02, 0x01, 0x88];
            assert!(match_response(&lod_cmd(), &resp).is_some());
        }
        for marker in [0x00, 0x9F, 0xB0] {
            let resp = [0x00, marker, 0x00, 0x02, 0x02, 0x01, 0x88];
            assert!(match_response(&lod_cmd(), &resp).is_none());
        }
        assert!(match_response(&lod_cmd(), &[]).is_none());
    }

    #[test]
    fn category_mismatch_is_stale() {
        // Same opcode 0x88, but category 0x00 (debounce) instead of 0x01 (LOD).
        let resp = [0x00, 0xA1, 0x00, 0x02, 0x02, 0x00, 0x88, 0x01, 0x02];
        assert!(match_response(&lod_cmd(), &resp).is_none());
    }

    #[test]
    fn opcode_mismatch_is_stale() {
        // Echo of a previous polling-rate query.
        let resp = [0x00, 0xA1, 0x00, 0x02, 0x02, 0x01, 0x80, 0x01, 0x40];
        assert!(match_response(&lod_cmd(), &resp).is_none());
    }

    #[test]
    fn echo_only_at_layout_offset() {
        // Opcode at [5] with marker at [1] was accepted by the old
        // either-offset check; it matches neither layout.
        let resp = [0x00, 0xA1, 0x00, 0x02, 0x01, 0x88, 0x00, 0x02];
        assert!(match_response(&lod_cmd(), &resp).is_none());
    }

    #[test]
    fn shifted_layout_is_recognized_but_unsupported_for_data() {
        let resp = [0xA1, 0x00, 0x02, 0x02, 0x01, 0x88, 0x01, 0x02];
        let r = Response::parse(&lod_cmd(), resp.to_vec()).unwrap();
        assert_eq!(r.layout(), SHIFTED);
        assert!(matches!(
            r.data(DATA_PROFILE_VALUE),
            Err(Error::Unsupported(_))
        ));
        assert_eq!(r.data_any_layout(DATA_PROFILE_VALUE).unwrap(), 0x02);
    }

    #[test]
    fn short_response_is_bad_response() {
        let resp = [0x00, 0xA1, 0x00, 0x02, 0x02, 0x01, 0x88];
        let r = Response::parse(&lod_cmd(), resp.to_vec()).unwrap();
        assert!(matches!(
            r.data(DATA_PROFILE_VALUE),
            Err(Error::BadResponse { opcode: 0x88, .. })
        ));
    }
}
