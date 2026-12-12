//! Stream Deck WebSocket protocol types.
//!
//! Only the events and commands this plugin actually uses are modelled.
//! Anything else Stream Deck sends (e.g. `titleParametersDidChange`,
//! `keyUp`, `deviceDidConnect`) deserializes to [`StreamDeckEvent::Other`]
//! and is ignored, so new SDK events can never break event parsing.
//!
//! Reference: <https://docs.elgato.com/streamdeck/sdk/references/websocket/plugin/>

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Events received from Stream Deck
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum StreamDeckEvent {
    /// An action instance became visible
    WillAppear {
        action: String,
        context: String,
        payload: SettingsPayload,
    },
    /// An action instance is no longer visible
    WillDisappear { context: String },
    /// User pressed a key
    KeyDown {
        action: String,
        context: String,
        payload: SettingsPayload,
    },
    /// Settings changed via the Property Inspector
    DidReceiveSettings {
        action: String,
        context: String,
        payload: SettingsPayload,
    },
    /// Plugin-wide settings (answer to `getGlobalSettings`, or changed by a
    /// Property Inspector)
    DidReceiveGlobalSettings { payload: SettingsPayload },
    /// A Property Inspector was opened for an action instance
    PropertyInspectorDidAppear { action: String, context: String },
    /// A Property Inspector was closed
    PropertyInspectorDidDisappear { context: String },
    /// Message from the Property Inspector
    SendToPlugin {
        action: String,
        context: String,
        payload: Value,
    },
    /// Computer woke from sleep
    SystemDidWakeUp,
    /// Any event this plugin doesn't handle
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SettingsPayload {
    #[serde(default)]
    pub settings: Value,
}

/// Commands sent to Stream Deck
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum StreamDeckCommand {
    SetTitle {
        context: String,
        payload: TitlePayload,
    },
    SetImage {
        context: String,
        payload: ImagePayload,
    },
    SetState {
        context: String,
        payload: StatePayload,
    },
    /// The transient warning triangle on a key
    ShowAlert { context: String },
    /// Open a URL in the default browser
    OpenUrl { payload: UrlPayload },
    /// Ask for the plugin-wide settings (`context` = the plugin UUID)
    GetGlobalSettings { context: String },
    SendToPropertyInspector {
        action: String,
        context: String,
        payload: Value,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TitlePayload {
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImagePayload {
    /// Data URI, or an empty string to restore the manifest default image
    pub image: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatePayload {
    pub state: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UrlPayload {
    pub url: String,
}

/// Registration message sent right after connecting
#[derive(Debug, Serialize)]
pub struct RegistrationMessage<'a> {
    pub event: &'a str,
    pub uuid: &'a str,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_events_are_ignored() {
        let raw = r#"{"action":"x","context":"c","device":"d","event":"titleParametersDidChange","payload":{}}"#;
        assert!(matches!(
            serde_json::from_str::<StreamDeckEvent>(raw).unwrap(),
            StreamDeckEvent::Other
        ));
    }

    #[test]
    fn will_appear_parses_with_extra_fields() {
        let raw = json!({
            "action": "io.github.denzonl.lamzuctl.action",
            "context": "abc",
            "device": "dev",
            "event": "willAppear",
            "payload": {
                "controller": "Keypad",
                "coordinates": {"column": 6, "row": 0},
                "isInMultiAction": false,
                "settings": {"mode": "profile", "selectedValues": [1, 2], "showBattery": true}
            }
        });
        let StreamDeckEvent::WillAppear {
            action,
            context,
            payload,
        } = serde_json::from_value(raw).unwrap()
        else {
            panic!("wrong variant");
        };
        assert_eq!(action, "io.github.denzonl.lamzuctl.action");
        assert_eq!(context, "abc");
        assert_eq!(payload.settings["mode"], "profile");
    }

    #[test]
    fn global_settings_parse() {
        let raw = json!({
            "event": "didReceiveGlobalSettings",
            "payload": {"settings": {"installPath": "C:\\x"}}
        });
        let StreamDeckEvent::DidReceiveGlobalSettings { payload } =
            serde_json::from_value(raw).unwrap()
        else {
            panic!("wrong variant");
        };
        assert_eq!(payload.settings["installPath"], "C:\\x");
    }

    #[test]
    fn commands_serialize_in_sdk_shape() {
        let cmd = StreamDeckCommand::SetTitle {
            context: "c".into(),
            payload: TitlePayload { title: "P1".into() },
        };
        assert_eq!(
            serde_json::to_value(cmd).unwrap(),
            json!({"event": "setTitle", "context": "c", "payload": {"title": "P1"}})
        );
        let cmd = StreamDeckCommand::OpenUrl {
            payload: UrlPayload { url: "u".into() },
        };
        assert_eq!(
            serde_json::to_value(cmd).unwrap(),
            json!({"event": "openUrl", "payload": {"url": "u"}})
        );
    }
}
