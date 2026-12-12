//! Typed IPC errors (SPEC §5).
//!
//! JSON-RPC requires a numeric `error.code`; the stable, string error code
//! clients should match on is in `error.data.code`:
//!
//! ```json
//! {"code": -32002, "message": "mouse is not responding ...", "data": {"code": "asleep"}}
//! ```

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Stable error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorCode {
    /// No such device (or no device at all).
    NotFound,
    /// The mouse does not answer (asleep, off, out of range).
    Asleep,
    /// The device went away.
    Disconnected,
    /// Not supported by this model or firmware.
    Unsupported,
    /// Supported, but another setting blocks it; `data.reason` says why.
    Blocked,
    /// A parameter is out of range.
    InvalidArgument,
    /// The device answered with something unusable.
    DeviceError,
    /// The device kept answering a different command.
    StaleResponse,
    /// Another process held the device for too long.
    Busy,
    /// The write was acknowledged but the read-back differs;
    /// `data.reverted_value` is what the device reports.
    NotApplied,
    /// Client and agent speak different protocol versions.
    ProtocolMismatch,
    /// JSON-RPC: invalid JSON.
    ParseError,
    /// JSON-RPC: not a valid request object.
    InvalidRequest,
    /// JSON-RPC: unknown method.
    MethodNotFound,
    /// JSON-RPC: parameters do not match the method.
    InvalidParams,
    /// Bug or unexpected state in the agent.
    Internal,
    /// A code this version does not know.
    Unknown,
}

const CODES: &[(ErrorCode, &str, i64)] = &[
    (ErrorCode::NotFound, "not_found", -32001),
    (ErrorCode::Asleep, "asleep", -32002),
    (ErrorCode::Disconnected, "disconnected", -32003),
    (ErrorCode::Unsupported, "unsupported", -32004),
    (ErrorCode::Blocked, "blocked", -32005),
    (ErrorCode::InvalidArgument, "invalid_argument", -32006),
    (ErrorCode::DeviceError, "device_error", -32007),
    (ErrorCode::StaleResponse, "stale_response", -32008),
    (ErrorCode::Busy, "busy", -32009),
    (ErrorCode::NotApplied, "not_applied", -32010),
    (ErrorCode::ProtocolMismatch, "protocol_mismatch", -32011),
    (ErrorCode::ParseError, "parse_error", -32700),
    (ErrorCode::InvalidRequest, "invalid_request", -32600),
    (ErrorCode::MethodNotFound, "method_not_found", -32601),
    (ErrorCode::InvalidParams, "invalid_params", -32602),
    (ErrorCode::Internal, "internal", -32603),
];

impl ErrorCode {
    /// The string form (`"asleep"`).
    pub fn as_str(self) -> &'static str {
        CODES
            .iter()
            .find(|c| c.0 == self)
            .map_or("unknown", |c| c.1)
    }

    /// The JSON-RPC numeric code.
    pub fn number(self) -> i64 {
        CODES.iter().find(|c| c.0 == self).map_or(-32000, |c| c.2)
    }

    /// Parse the string form; unknown strings map to [`Self::Unknown`].
    pub fn parse(s: &str) -> Self {
        CODES
            .iter()
            .find(|c| c.1 == s)
            .map_or(Self::Unknown, |c| c.0)
    }

    fn from_number(n: i64) -> Self {
        CODES
            .iter()
            .find(|c| c.2 == n)
            .map_or(Self::Unknown, |c| c.0)
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for ErrorCode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ErrorCode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self::parse(&String::deserialize(d)?))
    }
}

/// `error.data`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorData {
    /// Stable error code.
    pub code: ErrorCode,
    /// For `blocked`: the rule that blocks the change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// For `not_applied`: the value the device reports after the write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverted_value: Option<Value>,
}

/// A JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
pub struct RpcError {
    /// JSON-RPC numeric code.
    pub code: i64,
    /// Human-readable message (for display).
    pub message: String,
    /// Stable code and details.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Box<ErrorData>>,
}

impl RpcError {
    /// An error with the given code and message.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: code.number(),
            message: message.into(),
            data: Some(Box::new(ErrorData {
                code,
                reason: None,
                reverted_value: None,
            })),
        }
    }

    /// The stable error code (from `data.code`, else from the number).
    pub fn kind(&self) -> ErrorCode {
        match &self.data {
            Some(d) if d.code != ErrorCode::Unknown => d.code,
            _ => ErrorCode::from_number(self.code),
        }
    }

    /// Convert back to the `lamzu-core` error a direct device access would
    /// have produced, where one corresponds (so clients print the same
    /// message and pick the same exit code either way).
    pub fn to_core(&self) -> Option<lamzu_core::Error> {
        Some(match self.kind() {
            ErrorCode::NotFound => lamzu_core::Error::NotFound,
            ErrorCode::Asleep => lamzu_core::Error::MouseAsleep,
            ErrorCode::Disconnected => lamzu_core::Error::Disconnected,
            ErrorCode::Busy => lamzu_core::Error::LockTimeout,
            _ => return None,
        })
    }
}

impl From<&lamzu_core::Error> for RpcError {
    fn from(e: &lamzu_core::Error) -> Self {
        use lamzu_core::Error as E;
        let code = match e {
            E::NotFound => ErrorCode::NotFound,
            E::Disconnected => ErrorCode::Disconnected,
            E::MouseAsleep => ErrorCode::Asleep,
            E::LockTimeout => ErrorCode::Busy,
            E::BadResponse { .. } | E::Hid(_) => ErrorCode::DeviceError,
            E::StaleResponse { .. } => ErrorCode::StaleResponse,
            E::Unsupported(_) => ErrorCode::Unsupported,
            E::InvalidArgument(_) => ErrorCode::InvalidArgument,
            E::Blocked(_) => ErrorCode::Blocked,
            E::WriteNotApplied { .. } => ErrorCode::NotApplied,
            _ => ErrorCode::DeviceError,
        };
        let mut err = Self::new(code, e.to_string());
        if let Some(data) = &mut err.data {
            match e {
                E::Blocked(reason) => data.reason = Some((*reason).to_string()),
                E::WriteNotApplied { actual, .. } => {
                    data.reverted_value = Some(Value::String(actual.clone()));
                }
                _ => {}
            }
        }
        err
    }
}

impl From<lamzu_core::Error> for RpcError {
    fn from(e: lamzu_core::Error) -> Self {
        Self::from(&e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_round_trip() {
        for (i, a) in CODES.iter().enumerate() {
            for b in &CODES[i + 1..] {
                assert!(a.1 != b.1 && a.2 != b.2, "{a:?} / {b:?}");
            }
            assert_eq!(ErrorCode::parse(a.1), a.0);
            assert_eq!(ErrorCode::from_number(a.2), a.0);
        }
        assert_eq!(ErrorCode::parse("future_code"), ErrorCode::Unknown);
    }

    #[test]
    fn core_errors_map() {
        let cases = [
            (lamzu_core::Error::MouseAsleep, ErrorCode::Asleep),
            (lamzu_core::Error::NotFound, ErrorCode::NotFound),
            (lamzu_core::Error::Disconnected, ErrorCode::Disconnected),
            (lamzu_core::Error::LockTimeout, ErrorCode::Busy),
            (lamzu_core::Error::Unsupported("x"), ErrorCode::Unsupported),
            (
                lamzu_core::Error::InvalidArgument("x".into()),
                ErrorCode::InvalidArgument,
            ),
            (
                lamzu_core::Error::StaleResponse {
                    expected_category: 1,
                    expected_opcode: 2,
                },
                ErrorCode::StaleResponse,
            ),
            (
                lamzu_core::Error::BadResponse {
                    opcode: 1,
                    reason: "x".into(),
                },
                ErrorCode::DeviceError,
            ),
        ];
        for (core, code) in cases {
            let rpc = RpcError::from(&core);
            assert_eq!(rpc.kind(), code);
            assert_eq!(rpc.message, core.to_string());
            let json = serde_json::to_string(&rpc).unwrap();
            let back: RpcError = serde_json::from_str(&json).unwrap();
            assert_eq!(back, rpc);
        }
        let blocked = RpcError::from(lamzu_core::Error::Blocked("needs competition"));
        assert_eq!(blocked.kind(), ErrorCode::Blocked);
        assert_eq!(
            blocked.data.unwrap().reason.as_deref(),
            Some("needs competition")
        );
        let na = RpcError::from(lamzu_core::Error::WriteNotApplied {
            setting: "polling rate",
            expected: "8000".into(),
            actual: "4000".into(),
        });
        assert_eq!(na.kind(), ErrorCode::NotApplied);
        assert_eq!(na.data.unwrap().reverted_value, Some(Value::from("4000")));
    }

    #[test]
    fn asleep_maps_back_to_core() {
        let rpc = RpcError::from(lamzu_core::Error::MouseAsleep);
        let core = rpc.to_core().unwrap();
        assert!(matches!(core, lamzu_core::Error::MouseAsleep));
        assert_eq!(core.to_string(), rpc.message);
        // Without data, the number still identifies the code.
        let bare = RpcError {
            code: -32002,
            message: "x".into(),
            data: None,
        };
        assert_eq!(bare.kind(), ErrorCode::Asleep);
    }
}
