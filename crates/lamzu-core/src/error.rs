//! Error type for lamzu-core.

/// Everything that can go wrong talking to a Lamzu device.
///
/// Callers that need to react to a specific state (e.g. show "asleep"
/// instead of an error) match on the variant; everything else is meant to be
/// displayed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// No Lamzu device is connected (or none matched the selector).
    #[error("no Lamzu device found; is your mouse connected?")]
    NotFound,

    /// The controller has no open device, or the device went away.
    #[error("device is not connected")]
    Disconnected,

    /// The wireless receiver answers, but the mouse itself does not.
    ///
    /// While the mouse is asleep, powered off, or out of range, the dongle
    /// answers every mouse command with a "not ready" status (0xA0) and no
    /// data. Once that persists for about 450 ms, getters and setters fail
    /// with this error, so callers can tell "mouse asleep" apart from real
    /// failures.
    #[error("mouse is not responding (asleep, powered off, or out of range); move it to wake it")]
    MouseAsleep,

    /// Another process held the cross-process device lock for too long.
    #[error("timed out waiting for another process to release the device")]
    LockTimeout,

    /// The device answered, but the answer could not be parsed.
    #[error("bad response to opcode 0x{opcode:02X}: {reason}")]
    BadResponse {
        /// Opcode of the command that was sent.
        opcode: u8,
        /// What was wrong with the response.
        reason: String,
    },

    /// The device kept returning a response for a different command (or a
    /// not-yet-ready buffer) after all retries.
    #[error(
        "device kept returning stale responses (expected category 0x{expected_category:02X}, \
         opcode 0x{expected_opcode:02X})"
    )]
    StaleResponse {
        /// Category byte of the command that was sent.
        expected_category: u8,
        /// Opcode of the command that was sent.
        expected_opcode: u8,
    },

    /// The device or response format does not support this operation.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),

    /// A caller-supplied argument is out of range.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    /// The setting is supported, but another setting currently blocks the
    /// requested value (e.g. 20K FPS needs Competition mode). Nothing was
    /// written.
    #[error("blocked: {0}")]
    Blocked(&'static str),

    /// A write was acknowledged, but reading the setting back returned a
    /// different value: the device ignored, clamped or rejected it.
    #[error("{setting} write not applied: wrote {expected}, device reports {actual}")]
    WriteNotApplied {
        /// Which setting was written.
        setting: &'static str,
        /// The value that was written.
        expected: String,
        /// The value the device reports after the write.
        actual: String,
    },

    /// Error from the underlying HID library.
    #[error("HID error: {0}")]
    Hid(#[from] HidError),
}

/// Result type used throughout lamzu-core.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// The HID library's error type (`hidapi::HidError` with the `hid`
/// feature; without it nothing produces [`Error::Hid`]).
#[cfg(feature = "hid")]
pub use hidapi::HidError;

/// Stand-in for `hidapi::HidError` when built without the `hid` feature.
#[cfg(not(feature = "hid"))]
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct HidError(String);
