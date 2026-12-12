//! Lamzu HID protocol constants, command building and response validation.
//!
//! This covers the 64-byte feature-report protocol used by every VID 0x373E /
//! 0x37B0 model. The original Atlantis (VID 0x3554) speaks a different 16-byte
//! output/input-report protocol and is not supported.
//!
//! # Packet layout
//!
//! Commands and responses are 64-byte feature reports with report ID 0.
//! hidapi prepends the report ID to both buffers, so everything below is
//! given as indices into the 65-byte hidapi buffer. (The command builders
//! work on the 64 bytes after the report ID, i.e. one less.)
//!
//! Command:
//!
//! ```text
//! [0] report ID (0x00)
//! [1] 0x00            (becomes the status byte in the reply)
//! [2] 0x00
//! [3] device ID       (0x02 mouse, 0x00 dongle, 0x01 dongle USB identity)
//! [4] length          (bytes from [7] on; for reads, the expected reply size)
//! [5] category        (0x00 general, 0x01 config, 0x02 lighting, 0x03 buttons,
//!                      0x04 macros, 0xB0 bootloader)
//! [6] opcode          (bit 7 set = read)
//! [7..] parameters    (usually the 1-based profile ID first)
//! ```
//!
//! Response: the request header echoed back, with a status byte at [1]:
//!
//! ```text
//! [0] report ID (0x00)
//! [1] status          (see below)
//! [2] (unused)
//! [3] device ID echo
//! [4] length echo
//! [5] category echo
//! [6] opcode echo
//! [7..] data          (per-profile reads: [7] = profile echo, [8..] = value)
//! ```
//!
//! Status byte, following the official web app's retry logic
//! (`retrySetGet`):
//! - `0xA1`: the reply is complete.
//! - below `0xA1` (incl. `0xA0` and `0x00`): not ready yet; read the feature
//!   report again *without* resending, up to [`NOT_READY_REREADS`] times.
//! - above `0xA1`: rejected/busy; resend the command.
//!
//! Compatibility fallback: an older hardware note says the Maya X 8K
//! "returns markers like 0xA0, 0xA1, 0xA2, 0xA3 depending on the command",
//! and earlier versions of this crate accepted 0xA0..=0xAF. Until that is
//! checked on hardware, a reply whose status is in 0xA0..=0xAF and whose
//! category and opcode echo match is still accepted once all retries are
//! exhausted (see [`compat_response`]).
//! TODO: confirm which status bytes really occur (PROTOCOL.md §15 hardware
//! checklist; run read-only CLI commands with `LAMZU_TRACE=1`) and drop the
//! fallback if only 0xA1 is ever final.
//!
//! The web app's "hidIndex = 1" case (everything one byte to the left) is a
//! WebHID artifact on platforms that strip the report ID. hidapi always keeps
//! the report ID, so that layout never applies here.
//!
//! All response offsets live in [`ResponseLayout`] / [`LAYOUT`] and the
//! `DATA_*` constants below, so a protocol correction is a change in this
//! file.
//!
//! Only the "new protocol" (`IsNewProtocol = 1` in the web app's model table,
//! true for every current model) is implemented: per-profile queries carry
//! the profile ID as the first parameter and the device echoes it as the
//! first data byte.

use std::time::Duration;

use crate::error::{Error, Result};

// Device IDs
pub(crate) const DEVICE_ID_DONGLE: u8 = 0x00;
pub(crate) const DEVICE_ID_MOUSE: u8 = 0x02;

// Categories
pub(crate) const CATEGORY_GENERAL: u8 = 0x00;
pub(crate) const CATEGORY_CONFIG: u8 = 0x01;
pub(crate) const CATEGORY_LIGHTING: u8 = 0x02;
/// Bootloader / flash programming. Never sent by this library.
const CATEGORY_BOOTLOADER: u8 = 0xB0;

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
pub(crate) const OP_GET_SLEEP_TIME: u8 = 0x87; // Category 0x00, length 3
pub(crate) const OP_GET_HYPER_MODE: u8 = 0x8B; // Category 0x01: 1 = Competition, 0 = High-Speed
pub(crate) const OP_GET_TRACKING_MODE: u8 = 0x93; // Category 0x01: 20K FPS on/off
pub(crate) const OP_GET_ANGLE_TUNE: u8 = 0x94; // Category 0x01
pub(crate) const OP_GET_DPI_COLORS: u8 = 0x81; // Same opcode, different category (lighting)
pub(crate) const OP_GET_FIRMWARE_VERSION: u8 = 0x81; // Category 0x00 (no category)

// Write opcodes (bit 7 clear = write)
pub(crate) const OP_SET_PROFILE: u8 = 0x05;
pub(crate) const OP_SET_ACTIVE_DPI: u8 = 0x02;

// Dangerous category-0x00 writes (see `check_command_allowed`).
/// System sub-command: param 0xB0 enters the bootloader, 0xC0 factory-resets.
const OP_SYSTEM: u8 = 0x00;
/// Resets a profile to defaults.
const OP_RESET_PROFILE: u8 = 0x0D;
/// Rewrites the dongle's USB VID/PID.
const OP_SET_USB_ID: u8 = 0x10;

/// Command byte offsets (into the 64-byte command, without report ID).
const CMD_DEVICE: usize = 2;
const CMD_CATEGORY: usize = 4;
const CMD_OPCODE: usize = 5;

/// Status byte value of a complete reply.
pub(crate) const STATUS_READY: u8 = 0xA1;

/// How often to re-read a not-ready reply before resending.
pub(crate) const NOT_READY_REREADS: u32 = 30;

/// Wait between re-reads of a not-ready reply (the web app's `commonDelay`).
pub(crate) const REREAD_INTERVAL: Duration = Duration::from_millis(15);

/// Status bytes accepted by the compatibility fallback.
const STATUS_COMPAT: std::ops::RangeInclusive<u8> = 0xA0..=0xAF;

/// How many times to send a command before giving up.
pub(crate) const MAX_SENDS: u32 = 5;

/// Offsets of the header fields in a response buffer (hidapi indices).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResponseLayout {
    /// Status byte.
    pub status: usize,
    /// Category echo.
    pub category: usize,
    /// Opcode echo.
    pub opcode: usize,
    /// First data byte.
    pub data: usize,
}

/// The response layout returned by hidapi (report ID kept at [0]).
pub(crate) const LAYOUT: ResponseLayout = ResponseLayout {
    status: 1,
    category: 5,
    opcode: 6,
    data: 7,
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
/// Get sleep time: big-endian u16 seconds (after the profile echo).
pub(crate) const DATA_SLEEP_TIME: usize = 1;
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

/// Refuse commands that can brick, reset or re-identify the device.
///
/// Blocked: the category-0x00 system command (0xB0 = enter bootloader,
/// 0xC0 = factory reset), profile reset (category 0x00, opcode 0x0D; only to
/// be exposed through a dedicated API), dongle VID/PID rewrite (category
/// 0x00, opcode 0x10) and everything in the bootloader category 0xB0.
pub(crate) fn check_command_allowed(command: &[u8; 64]) -> Result<()> {
    let category = command_category(command);
    let opcode = command_opcode(command);
    let blocked = match (category, opcode) {
        (CATEGORY_BOOTLOADER, _) => Some("bootloader / flash commands are blocked"),
        (CATEGORY_GENERAL, OP_SYSTEM) => {
            Some("system command (bootloader entry / factory reset) is blocked")
        }
        (CATEGORY_GENERAL, OP_RESET_PROFILE) => Some("profile reset is blocked"),
        (CATEGORY_GENERAL, OP_SET_USB_ID) => Some("dongle VID/PID rewrite is blocked"),
        _ => None,
    };
    match blocked {
        Some(reason) => Err(Error::Unsupported(reason)),
        None => Ok(()),
    }
}

/// How long to wait between sending a command and the first read.
///
/// The web app waits its `commonDelay` (15 ms) for most commands and 100 ms
/// for firmware version, battery and DPI stage reads.
pub(crate) fn response_delay(command: &[u8; 64]) -> Duration {
    match (command_category(command), command_opcode(command)) {
        (CATEGORY_GENERAL, OP_GET_FIRMWARE_VERSION)
        | (CATEGORY_GENERAL, OP_GET_BATTERY)
        | (CATEGORY_CONFIG, OP_GET_DPI_STAGES) => Duration::from_millis(100),
        _ => Duration::from_millis(15),
    }
}

/// What to do with a reply read back for a command.
#[derive(Debug)]
pub(crate) enum Reply {
    /// Complete reply to this command.
    Ready(Response),
    /// Status below 0xA1: read the feature report again without resending.
    NotReady,
    /// Status above 0xA1, or a complete reply to a different command:
    /// resend.
    Resend,
}

/// Status byte of a raw reply (0 if missing).
pub(crate) fn reply_status(bytes: &[u8]) -> u8 {
    bytes.get(LAYOUT.status).copied().unwrap_or(0)
}

fn echo_matches(command: &[u8; 64], bytes: &[u8]) -> bool {
    bytes.get(LAYOUT.category) == Some(&command_category(command))
        && bytes.get(LAYOUT.opcode) == Some(&command_opcode(command))
}

/// Compatibility fallback for the last reply after all retries: accept a
/// status in 0xA0..=0xAF if the category and opcode echo match.
pub(crate) fn compat_response(command: &[u8; 64], bytes: &[u8]) -> Option<Response> {
    (STATUS_COMPAT.contains(&reply_status(bytes)) && echo_matches(command, bytes)).then(|| {
        Response {
            bytes: bytes.to_vec(),
            opcode: command_opcode(command),
        }
    })
}

/// Classify a reply read back after sending `command`.
pub(crate) fn classify_reply(command: &[u8; 64], bytes: Vec<u8>) -> Reply {
    let status = reply_status(&bytes);
    if status < STATUS_READY {
        return Reply::NotReady;
    }
    if status > STATUS_READY {
        return Reply::Resend;
    }
    if !echo_matches(command, &bytes) {
        // A finished reply, but to some other command (e.g. from another
        // process, or left over from before): ask again.
        return Reply::Resend;
    }
    Reply::Ready(Response {
        bytes,
        opcode: command_opcode(command),
    })
}

/// A complete reply whose category and opcode echo match the command.
#[derive(Debug, Clone)]
pub(crate) struct Response {
    bytes: Vec<u8>,
    opcode: u8,
}

impl Response {
    /// Data byte `index` (relative to the data start).
    pub(crate) fn data(&self, index: usize) -> Result<u8> {
        let i = LAYOUT.data + index;
        self.bytes
            .get(i)
            .copied()
            .ok_or_else(|| Error::BadResponse {
                opcode: self.opcode,
                reason: format!(
                    "response too short: expected at least {} bytes, got {}",
                    i + 1,
                    self.bytes.len()
                ),
            })
    }

    /// Data from `index` (relative to the data start) to the end.
    pub(crate) fn data_from(&self, index: usize) -> &[u8] {
        self.bytes.get(LAYOUT.data + index..).unwrap_or_default()
    }

    /// True when every data byte is zero: what the dongle answers for a
    /// sleeping mouse.
    pub(crate) fn has_zero_data(&self) -> bool {
        self.data_from(0).iter().all(|&b| b == 0)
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

    fn reply(status: u8, category: u8, opcode: u8) -> Vec<u8> {
        vec![0x00, status, 0x00, 0x02, 0x02, category, opcode, 0x01, 0x02]
    }

    #[test]
    fn ready_reply() {
        match classify_reply(&lod_cmd(), reply(0xA1, 0x01, 0x88)) {
            Reply::Ready(r) => assert_eq!(r.data(DATA_PROFILE_VALUE).unwrap(), 0x02),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn status_state_machine() {
        // Below 0xA1 (incl. 0xA0, formerly accepted): not ready, re-read.
        for status in [0x00, 0x9F, 0xA0] {
            assert!(matches!(
                classify_reply(&lod_cmd(), reply(status, 0x01, 0x88)),
                Reply::NotReady
            ));
        }
        // Above 0xA1: resend.
        for status in [0xA2, 0xA3, 0xFF] {
            assert!(matches!(
                classify_reply(&lod_cmd(), reply(status, 0x01, 0x88)),
                Reply::Resend
            ));
        }
        assert!(matches!(
            classify_reply(&lod_cmd(), vec![]),
            Reply::NotReady
        ));
    }

    #[test]
    fn compat_fallback() {
        // 0xA0 / 0xA2 / 0xAF with a matching echo: accepted as a last resort.
        for status in [0xA0, 0xA2, 0xAF] {
            assert!(compat_response(&lod_cmd(), &reply(status, 0x01, 0x88)).is_some());
        }
        // Echo mismatch or a status outside 0xA0..=0xAF: never.
        assert!(compat_response(&lod_cmd(), &reply(0xA2, 0x00, 0x88)).is_none());
        assert!(compat_response(&lod_cmd(), &reply(0xA2, 0x01, 0x80)).is_none());
        assert!(compat_response(&lod_cmd(), &reply(0xB0, 0x01, 0x88)).is_none());
        assert!(compat_response(&lod_cmd(), &reply(0x00, 0x01, 0x88)).is_none());
    }

    #[test]
    fn category_mismatch_is_resent() {
        // Same opcode 0x88, but category 0x00 (debounce) instead of 0x01 (LOD).
        assert!(matches!(
            classify_reply(&lod_cmd(), reply(0xA1, 0x00, 0x88)),
            Reply::Resend
        ));
    }

    #[test]
    fn opcode_mismatch_is_resent() {
        // A finished reply to a previous polling-rate query.
        assert!(matches!(
            classify_reply(&lod_cmd(), reply(0xA1, 0x01, 0x80)),
            Reply::Resend
        ));
    }

    #[test]
    fn opcode_at_category_offset_is_not_an_echo() {
        // The old code also accepted the opcode at [5]; hidapi never shifts.
        let shifted = vec![0x00, 0xA1, 0x00, 0x02, 0x01, 0x88, 0x00, 0x02];
        assert!(matches!(classify_reply(&lod_cmd(), shifted), Reply::Resend));
    }

    #[test]
    fn short_response_is_bad_response() {
        let Reply::Ready(r) = classify_reply(&lod_cmd(), reply(0xA1, 0x01, 0x88)[..7].to_vec())
        else {
            panic!("expected a ready reply");
        };
        assert!(matches!(
            r.data(DATA_PROFILE_VALUE),
            Err(Error::BadResponse { opcode: 0x88, .. })
        ));
    }

    #[test]
    fn dangerous_commands_are_blocked() {
        let blocked = [
            build_command(DEVICE_ID_MOUSE, 1, CATEGORY_GENERAL, OP_SYSTEM, &[0xB0]),
            build_command(DEVICE_ID_MOUSE, 2, CATEGORY_GENERAL, OP_SYSTEM, &[0xC0, 1]),
            build_command(DEVICE_ID_MOUSE, 1, CATEGORY_GENERAL, OP_RESET_PROFILE, &[1]),
            build_command(DEVICE_ID_DONGLE, 8, CATEGORY_GENERAL, OP_SET_USB_ID, &[]),
            build_command(DEVICE_ID_MOUSE, 8, CATEGORY_BOOTLOADER, 0x01, &[]),
            build_command(DEVICE_ID_MOUSE, 6, CATEGORY_BOOTLOADER, 0x80, &[]),
        ];
        for cmd in &blocked {
            assert!(
                matches!(check_command_allowed(cmd), Err(Error::Unsupported(_))),
                "{:02X?}",
                &cmd[..8]
            );
        }
        // Polling rate set (category 0x01, opcode 0x00) is not the system command.
        let polling = build_command(DEVICE_ID_MOUSE, 2, CATEGORY_CONFIG, 0x00, &[1, 1]);
        assert!(check_command_allowed(&polling).is_ok());
        assert!(check_command_allowed(&lod_cmd()).is_ok());
    }
}
