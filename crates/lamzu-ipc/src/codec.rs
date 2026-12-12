//! Newline-delimited JSON-RPC 2.0 framing.
//!
//! One JSON object per line, UTF-8, `\n`-terminated. Runtime-agnostic: the
//! only I/O is [`read_line`] over any `BufRead`; an async client can reuse
//! [`Message::decode`] / [`Message::encode`] with its own line reader.

use std::io::{self, BufRead, Read};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::error::{ErrorCode, RpcError};

/// Upper bound for one message line. A full `DeviceState` is ~2 KB.
pub const MAX_LINE: usize = 1 << 20;

/// A decoded JSON-RPC message.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// A call expecting a response.
    Request {
        /// Request ID, echoed in the response.
        id: Value,
        /// Method name.
        method: String,
        /// Parameters (`null` when absent).
        params: Value,
    },
    /// A one-way message (no ID).
    Notification {
        /// Method name.
        method: String,
        /// Parameters (`null` when absent).
        params: Value,
    },
    /// The answer to a request.
    Response {
        /// ID of the request.
        id: Value,
        /// `result` or `error`.
        result: Result<Value, RpcError>,
    },
}

/// Distinguish a missing field from an explicit `null`.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

/// Every field any message may carry. Unknown fields are ignored.
#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    jsonrpc: Option<String>,
    #[serde(default, deserialize_with = "present")]
    id: Option<Value>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    result: Option<Value>,
    #[serde(default)]
    error: Option<RpcError>,
}

#[derive(Serialize)]
struct Out<'a> {
    jsonrpc: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    method: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a RpcError>,
}

impl Message {
    /// A request with typed parameters.
    pub fn request(id: u64, method: &str, params: impl Serialize) -> Self {
        Self::Request {
            id: Value::from(id),
            method: method.to_string(),
            params: to_value(params),
        }
    }

    /// A notification with typed parameters.
    pub fn notification(method: &str, params: impl Serialize) -> Self {
        Self::Notification {
            method: method.to_string(),
            params: to_value(params),
        }
    }

    /// A successful response.
    pub fn ok(id: Value, result: impl Serialize) -> Self {
        Self::Response {
            id,
            result: Ok(to_value(result)),
        }
    }

    /// An error response.
    pub fn err(id: Value, error: RpcError) -> Self {
        Self::Response {
            id,
            result: Err(error),
        }
    }

    /// Encode as one line, including the trailing `\n`.
    pub fn encode(&self) -> String {
        let out = match self {
            Self::Request { id, method, params } => Out {
                jsonrpc: "2.0",
                id: Some(id),
                method: Some(method),
                params: (!params.is_null()).then_some(params),
                result: None,
                error: None,
            },
            Self::Notification { method, params } => Out {
                jsonrpc: "2.0",
                id: None,
                method: Some(method),
                params: (!params.is_null()).then_some(params),
                result: None,
                error: None,
            },
            Self::Response { id, result } => Out {
                jsonrpc: "2.0",
                id: Some(id),
                method: None,
                params: None,
                result: result.as_ref().ok(),
                error: result.as_ref().err(),
            },
        };
        // Serializing these types cannot fail (string keys, no maps with
        // non-string keys).
        let mut line = serde_json::to_string(&out).unwrap_or_default();
        line.push('\n');
        line
    }

    /// Decode one line. A malformed message yields the JSON-RPC error to
    /// send back (`parse_error` / `invalid_request`).
    pub fn decode(line: &str) -> Result<Self, RpcError> {
        let raw: Raw = serde_json::from_str(line.trim_end())
            .map_err(|e| RpcError::new(ErrorCode::ParseError, format!("parse error: {e}")))?;
        if raw.jsonrpc.as_deref().is_some_and(|v| v != "2.0") {
            return Err(RpcError::new(
                ErrorCode::InvalidRequest,
                "unsupported jsonrpc version",
            ));
        }
        let params = raw.params.unwrap_or(Value::Null);
        match (raw.method, raw.id) {
            (Some(method), Some(id)) => Ok(Self::Request { id, method, params }),
            (Some(method), None) => Ok(Self::Notification { method, params }),
            (None, Some(id)) => match (raw.error, raw.result) {
                (Some(error), _) => Ok(Self::Response {
                    id,
                    result: Err(error),
                }),
                (None, Some(result)) => Ok(Self::Response {
                    id,
                    result: Ok(result),
                }),
                (None, None) => Err(RpcError::new(
                    ErrorCode::InvalidRequest,
                    "response without result or error",
                )),
            },
            (None, None) => Err(RpcError::new(
                ErrorCode::InvalidRequest,
                "neither a request nor a response",
            )),
        }
    }
}

fn to_value(v: impl Serialize) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Parse request parameters; `null` is treated as `{}` so all-optional
/// parameter structs can be omitted.
pub fn parse_params<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    let params = if params.is_null() {
        Value::Object(Default::default())
    } else {
        params
    };
    serde_json::from_value(params)
        .map_err(|e| RpcError::new(ErrorCode::InvalidParams, format!("invalid params: {e}")))
}

/// Read one line (without the `\n`). Returns `Ok(None)` at end of stream.
/// Lines longer than [`MAX_LINE`] fail with `InvalidData`.
pub fn read_line<R: BufRead>(reader: &mut R) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let n = reader
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
    } else if buf.len() > MAX_LINE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::*;
    use lamzu_core::{PerformanceMode, Setting};

    fn round_trip(m: &Message) {
        let line = m.encode();
        assert!(line.ends_with('\n') && !line[..line.len() - 1].contains('\n'));
        assert_eq!(&Message::decode(&line).unwrap(), m);
    }

    #[test]
    fn messages_round_trip() {
        round_trip(&Message::request(
            1,
            method::HELLO,
            HelloParams {
                proto: 1,
                client: "cli".into(),
                version: "0.2.0".into(),
            },
        ));
        round_trip(&Message::request(2, method::DEVICES_LIST, ()));
        round_trip(&Message::notification(
            method::VISIBILITY,
            VisibilityParams { visible: true },
        ));
        round_trip(&Message::ok(Value::from(3), Value::Null));
        round_trip(&Message::err(
            Value::from("abc"),
            RpcError::new(ErrorCode::Asleep, "zzz"),
        ));
    }

    #[test]
    fn null_result_is_a_response() {
        let m = Message::decode(r#"{"jsonrpc":"2.0","id":7,"result":null}"#).unwrap();
        assert_eq!(m, Message::ok(Value::from(7), ()));
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let m = Message::decode(
            r#"{"jsonrpc":"2.0","id":1,"method":"hello","params":{"proto":1,"client":"x","version":"9","future":true},"extra":1}"#,
        )
        .unwrap();
        let Message::Request { params, .. } = m else {
            panic!("not a request")
        };
        let p: HelloParams = parse_params(params).unwrap();
        assert_eq!(p.proto, 1);
    }

    #[test]
    fn malformed_lines() {
        assert_eq!(
            Message::decode("{nope").unwrap_err().kind(),
            ErrorCode::ParseError
        );
        assert_eq!(
            Message::decode(r#"{"jsonrpc":"2.0"}"#).unwrap_err().kind(),
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            Message::decode(r#"{"jsonrpc":"1.0","id":1,"method":"x"}"#)
                .unwrap_err()
                .kind(),
            ErrorCode::InvalidRequest
        );
        let bad: Result<SetParams, _> = parse_params(serde_json::json!({"change": 5}));
        assert_eq!(bad.unwrap_err().kind(), ErrorCode::InvalidParams);
    }

    #[test]
    fn set_params_encoding() {
        let p = SetParams {
            device: None,
            profile: Some(2),
            change: Change::Setting(Setting::PerformanceMode(PerformanceMode::Competition)),
        };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"profile": 2, "change": {"PerformanceMode": "Competition"}})
        );
        assert_eq!(serde_json::from_value::<SetParams>(v).unwrap(), p);
        let p: SetParams =
            parse_params(serde_json::json!({"change": {"ActiveProfile": 3}})).unwrap();
        assert_eq!(p.change, Change::ActiveProfile(3));
        let p: SetParams =
            parse_params(serde_json::json!({"change": {"PollingRate": 4000}})).unwrap();
        assert_eq!(p.change, Change::Setting(Setting::PollingRate(4000)));
    }

    #[test]
    fn line_reader() {
        let mut input: &[u8] = b"one\r\ntwo\nthree";
        assert_eq!(read_line(&mut input).unwrap().as_deref(), Some("one"));
        assert_eq!(read_line(&mut input).unwrap().as_deref(), Some("two"));
        assert_eq!(read_line(&mut input).unwrap().as_deref(), Some("three"));
        assert_eq!(read_line(&mut input).unwrap(), None);
        let long = vec![b'x'; MAX_LINE + 10];
        assert!(read_line(&mut long.as_slice()).is_err());
    }
}
