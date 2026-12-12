//! The plugin's state machine.
//!
//! [`Plugin::handle`] takes one [`Input`] (a Stream Deck event, an agent
//! event, or the result of a request it started) and emits Stream Deck
//! commands on a channel. It never blocks: agent requests run on tokio's
//! blocking pool and come back as inputs. That keeps it testable without a
//! WebSocket: tests feed inputs and read the commands.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lamzu_ipc::{Change, Client, ClientError, ErrorCode, Link, SetResult, Snapshot};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::agent::{AgentEvent, Bridge};
use crate::launch;
use crate::log::log;
use crate::model::{self, AgentStatus, MouseView, Press, Render, World};
use crate::protocol::{
    ImagePayload, StatePayload, StreamDeckCommand, StreamDeckEvent, TitlePayload, UrlPayload,
};
use crate::settings::ActionConfig;

/// Don't start the agent again within this time (key mashing).
const LAUNCH_COOLDOWN: Duration = Duration::from_secs(5);

/// Everything the plugin reacts to.
#[derive(Debug)]
pub enum Input {
    StreamDeck(StreamDeckEvent),
    Agent(AgentEvent),
    /// A `set` started by a key press finished.
    SetDone {
        context: String,
        change: Change,
        result: Result<SetResult, ClientError>,
    },
    /// A `refresh` started by a key press finished.
    RefreshDone {
        context: String,
        result: Result<Snapshot, ClientError>,
    },
}

/// A visible key.
#[derive(Debug, Clone)]
struct Key {
    action: String,
    config: ActionConfig,
    /// What we last sent to Stream Deck, so unchanged keys aren't redrawn
    last: Option<Render>,
}

pub struct Plugin {
    out: UnboundedSender<StreamDeckCommand>,
    inputs: UnboundedSender<Input>,
    bridge: Bridge,
    world: World,
    client: Option<Arc<Client>>,
    /// Visible keys by context (ordered for stable output)
    keys: BTreeMap<String, Key>,
    /// Open Property Inspectors: context -> action UUID
    inspectors: BTreeMap<String, String>,
    /// Visibility the agent was last told
    agent_visible: bool,
    /// Global setting: where lamzuctl is installed
    install_path: Option<PathBuf>,
    last_launch: Option<Instant>,
}

impl Plugin {
    /// A plugin talking to the agent at `endpoint`. Commands for Stream Deck
    /// go to `out`; feed everything from the returned receiver's channel
    /// (`inputs`) back into [`Self::handle`].
    pub fn new(
        endpoint: String,
        out: UnboundedSender<StreamDeckCommand>,
        inputs: UnboundedSender<Input>,
    ) -> Self {
        let tx = inputs.clone();
        let bridge = Bridge::spawn(endpoint, move |e| tx.send(Input::Agent(e)).is_ok());
        Self {
            out,
            inputs,
            bridge,
            world: World::default(),
            client: None,
            keys: BTreeMap::new(),
            inspectors: BTreeMap::new(),
            agent_visible: false,
            install_path: None,
            last_launch: None,
        }
    }

    /// What the plugin currently knows.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// Whether the agent is (or will be, on subscribe) told we're visible.
    pub fn visible(&self) -> bool {
        self.bridge.visible()
    }

    pub fn handle(&mut self, input: Input) {
        match input {
            Input::StreamDeck(e) => self.stream_deck(e),
            Input::Agent(e) => self.agent(e),
            Input::SetDone {
                context,
                change,
                result,
            } => self.set_done(&context, &change, result),
            Input::RefreshDone { context, result } => match result {
                Ok(snapshot) => {
                    self.apply_snapshot(snapshot);
                    self.changed();
                }
                Err(e) => self.request_failed(&context, "refresh", &e),
            },
        }
    }

    fn send(&self, command: StreamDeckCommand) {
        let _ = self.out.send(command);
    }

    fn alert(&self, context: &str) {
        self.send(StreamDeckCommand::ShowAlert {
            context: context.to_owned(),
        });
    }

    // ---- Stream Deck events ----

    fn stream_deck(&mut self, event: StreamDeckEvent) {
        match event {
            StreamDeckEvent::WillAppear {
                action,
                context,
                payload,
            } => {
                let config = ActionConfig::from_settings(&action, &payload.settings);
                self.keys.insert(
                    context.clone(),
                    Key {
                        action,
                        config,
                        last: None,
                    },
                );
                self.update_visibility();
                self.render(&context);
            }
            StreamDeckEvent::WillDisappear { context } => {
                self.keys.remove(&context);
                self.update_visibility();
            }
            StreamDeckEvent::DidReceiveSettings {
                action,
                context,
                payload,
            } => {
                if let Some(key) = self.keys.get_mut(&context) {
                    key.config = ActionConfig::from_settings(&action, &payload.settings);
                    key.action = action;
                }
                self.render(&context);
            }
            StreamDeckEvent::DidReceiveGlobalSettings { payload } => {
                self.install_path = payload
                    .settings
                    .get("installPath")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from);
            }
            StreamDeckEvent::KeyDown {
                action,
                context,
                payload,
            } => {
                // Prefer our tracked settings; fall back to the event's (e.g.
                // inside a multi-action)
                let config = self.keys.get(&context).map_or_else(
                    || ActionConfig::from_settings(&action, &payload.settings),
                    |k| k.config.clone(),
                );
                self.key_down(&context, &config);
            }
            StreamDeckEvent::PropertyInspectorDidAppear { action, context } => {
                self.inspectors.insert(context.clone(), action);
                self.inspector_state(&context);
            }
            StreamDeckEvent::PropertyInspectorDidDisappear { context } => {
                self.inspectors.remove(&context);
            }
            StreamDeckEvent::SendToPlugin {
                action,
                context,
                payload,
            } => match payload.get("command").and_then(Value::as_str) {
                Some("getState") => {
                    self.inspectors.insert(context.clone(), action);
                    self.inspector_state(&context);
                }
                Some("reconnect") => self.bridge.kick(),
                _ => {}
            },
            StreamDeckEvent::SystemDidWakeUp => {
                if self.client.is_none() {
                    self.bridge.kick();
                }
            }
            StreamDeckEvent::Other => {}
        }
    }

    /// Tell the agent whether any key is on screen (feeds its poll
    /// scheduler).
    fn update_visibility(&mut self) {
        let visible = !self.keys.is_empty();
        self.bridge.set_visible(visible);
        if visible == self.agent_visible {
            return;
        }
        if let Some(client) = self.client.clone() {
            self.agent_visible = visible;
            tokio::task::spawn_blocking(move || {
                if let Err(e) = client.set_visible(visible) {
                    log(format!("visibility({visible}) failed: {e}"));
                }
            });
        }
    }

    fn key_down(&mut self, context: &str, config: &ActionConfig) {
        match model::press(config, &self.world) {
            Press::Set(change) => {
                let Some(client) = self.client.clone() else {
                    return self.alert(context);
                };
                log(format!("Key {context}: set {change:?}"));
                let inputs = self.inputs.clone();
                let context = context.to_owned();
                tokio::task::spawn_blocking(move || {
                    let result = client.set(None, None, change.clone());
                    let _ = inputs.send(Input::SetDone {
                        context,
                        change,
                        result,
                    });
                });
            }
            Press::Refresh => {
                let Some(client) = self.client.clone() else {
                    return self.alert(context);
                };
                let inputs = self.inputs.clone();
                let context = context.to_owned();
                tokio::task::spawn_blocking(move || {
                    let result = client.refresh(None);
                    let _ = inputs.send(Input::RefreshDone { context, result });
                });
            }
            Press::LaunchAgent => self.launch_agent(context),
            Press::OpenReleases => {
                log("Agent protocol mismatch: opening the releases page");
                self.open_releases();
            }
            Press::Alert(reason) => {
                log(format!("Key {context}: {reason}"));
                self.alert(context);
            }
            Press::Nothing => {}
        }
    }

    fn open_releases(&self) {
        self.send(StreamDeckCommand::OpenUrl {
            payload: UrlPayload {
                url: launch::RELEASES_URL.into(),
            },
        });
    }

    fn launch_agent(&mut self, context: &str) {
        if self
            .last_launch
            .is_some_and(|t| t.elapsed() < LAUNCH_COOLDOWN)
        {
            self.bridge.kick();
            return;
        }
        match launch::find(self.install_path.as_deref()) {
            Some(exe) => match launch::spawn(&exe) {
                Ok(()) => {
                    log(format!("Started {}", exe.display()));
                    self.last_launch = Some(Instant::now());
                    self.bridge.kick();
                }
                Err(e) => {
                    log(format!("Cannot start {}: {e}", exe.display()));
                    self.alert(context);
                }
            },
            None => {
                log("lamzud not found: opening the releases page");
                self.open_releases();
            }
        }
    }

    // ---- Agent events ----

    fn agent(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::Connected {
                client,
                snapshot,
                devices,
                visible,
            } => {
                self.client = Some(client);
                self.agent_visible = visible;
                self.world.agent = AgentStatus::Connected;
                self.world.devices = devices;
                self.world.snapshot = snapshot;
                self.update_visibility();
            }
            AgentEvent::NotRunning | AgentEvent::Disconnected => {
                self.disconnected(AgentStatus::NotRunning);
            }
            AgentEvent::Mismatch => self.disconnected(AgentStatus::Mismatch),
            AgentEvent::State(changed) => self.apply_snapshot(changed.snapshot),
            AgentEvent::Devices(changed) => {
                if changed.devices.is_empty() {
                    self.world.snapshot = None;
                }
                self.world.devices = changed.devices;
            }
        }
        self.changed();
    }

    fn disconnected(&mut self, status: AgentStatus) {
        self.client = None;
        self.world.agent = status;
        self.world.snapshot = None;
        self.world.devices.clear();
    }

    /// Take a new snapshot, keeping the last known state of the same device
    /// when the new one has none (asleep since the agent last read it).
    fn apply_snapshot(&mut self, mut snapshot: Snapshot) {
        if snapshot.state.is_none()
            && let Some(old) = self.world.snapshot.take()
            && old.device.eq_ignore_ascii_case(&snapshot.device)
        {
            snapshot.state = old.state;
        }
        self.world.snapshot = Some(snapshot);
    }

    fn set_done(&mut self, context: &str, change: &Change, result: Result<SetResult, ClientError>) {
        match result {
            Ok(r) => {
                log(format!(
                    "Key {context}: {change:?} applied as {:?}",
                    r.applied
                ));
                self.apply_snapshot(r.snapshot);
                self.changed();
            }
            Err(e) => self.request_failed(context, &format!("set {change:?}"), &e),
        }
    }

    fn request_failed(&mut self, context: &str, what: &str, e: &ClientError) {
        match e {
            ClientError::Rpc(rpc) => {
                let detail = rpc.data.as_deref().and_then(|d| {
                    d.reason.clone().or_else(|| {
                        d.reverted_value
                            .as_ref()
                            .map(|v| format!("device reports {v}"))
                    })
                });
                log(format!(
                    "Key {context}: {what} failed [{}]: {rpc}{}",
                    rpc.kind(),
                    detail.map(|d| format!(" ({d})")).unwrap_or_default()
                ));
                if rpc.kind() == ErrorCode::Asleep
                    && let Some(s) = &mut self.world.snapshot
                {
                    s.link = Link::Asleep;
                    self.changed();
                }
            }
            other => log(format!("Key {context}: {what} failed: {other}")),
        }
        self.alert(context);
    }

    // ---- Output ----

    /// The world changed: redraw keys and update open inspectors.
    fn changed(&mut self) {
        let contexts: Vec<String> = self.keys.keys().cloned().collect();
        for context in &contexts {
            self.render(context);
        }
        let inspectors: Vec<String> = self.inspectors.keys().cloned().collect();
        for context in &inspectors {
            self.inspector_state(context);
        }
    }

    /// Redraw one key, sending only what changed since the last draw.
    fn render(&mut self, context: &str) {
        let Some(key) = self.keys.get(context) else {
            return;
        };
        let new = model::render(&key.config, &self.world);
        let old = key.last.clone();
        if old.as_ref() == Some(&new) {
            return;
        }
        if old.as_ref().is_none_or(|o| o.image != new.image) {
            self.send(StreamDeckCommand::SetImage {
                context: context.to_owned(),
                payload: ImagePayload {
                    image: new.image.clone(),
                },
            });
        }
        if old.as_ref().is_none_or(|o| o.title != new.title) {
            self.send(StreamDeckCommand::SetTitle {
                context: context.to_owned(),
                payload: TitlePayload {
                    title: new.title.clone(),
                },
            });
        }
        if old.as_ref().is_none_or(|o| o.state != new.state) {
            self.send(StreamDeckCommand::SetState {
                context: context.to_owned(),
                payload: StatePayload { state: new.state },
            });
        }
        if let Some(key) = self.keys.get_mut(context) {
            key.last = Some(new);
        }
    }

    /// Send the Property Inspector what it shows: agent and mouse status,
    /// and the profiles/stages it offers.
    fn inspector_state(&self, context: &str) {
        let Some(action) = self.inspectors.get(context) else {
            return;
        };
        self.send(StreamDeckCommand::SendToPropertyInspector {
            action: action.clone(),
            context: context.to_owned(),
            payload: inspector_payload(&self.world, self.install_path.as_deref()),
        });
    }
}

/// The `deviceState` message for the Property Inspector.
pub fn inspector_payload(world: &World, install_path: Option<&std::path::Path>) -> Value {
    let agent = match world.agent {
        AgentStatus::Connecting => "connecting",
        AgentStatus::NotRunning => "not_running",
        AgentStatus::Mismatch => "mismatch",
        AgentStatus::Connected => "connected",
    };
    let (status, state) = match world.view() {
        MouseView::Ready(s) => ("connected", Some(s)),
        MouseView::Asleep(s) => ("asleep", s),
        _ => ("disconnected", None),
    };
    let mut payload = json!({
        "event": "deviceState",
        "agent": agent,
        "status": status,
        "deviceName": world.device_name(),
        "installPath": install_path.map(|p| p.display().to_string()),
    });
    if let Some(s) = state {
        let stages: Vec<u16> = s
            .active()
            .map(|p| p.dpi_stages.iter().map(|d| d.x).collect())
            .unwrap_or_default();
        payload["profile"] = json!(s.active_profile);
        payload["dpiStage"] = json!(s.active_dpi_stage);
        payload["battery"] = json!(s.battery.percentage);
        payload["charging"] = json!(s.battery.charging);
        payload["profiles"] = json!(s.profiles.len().max(1));
        payload["stages"] = json!(stages);
    }
    payload
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{state, world};
    use crate::protocol::SettingsPayload;
    use crate::settings::{ACTION_DPI, ACTION_STATUS};
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    /// A plugin whose agent endpoint never answers.
    fn plugin() -> (
        Plugin,
        UnboundedReceiver<StreamDeckCommand>,
        UnboundedReceiver<Input>,
    ) {
        let (out, out_rx) = unbounded_channel();
        let (inputs, in_rx) = unbounded_channel();
        let endpoint = if cfg!(windows) {
            format!(r"\\.\pipe\lamzu-sd-unit-{}", std::process::id())
        } else {
            std::env::temp_dir()
                .join(format!("lamzu-sd-unit-{}.sock", std::process::id()))
                .to_string_lossy()
                .into_owned()
        };
        (Plugin::new(endpoint, out, inputs), out_rx, in_rx)
    }

    fn appear(action: &str, context: &str, settings: Value) -> Input {
        Input::StreamDeck(StreamDeckEvent::WillAppear {
            action: action.into(),
            context: context.into(),
            payload: SettingsPayload { settings },
        })
    }

    fn drain(rx: &mut UnboundedReceiver<StreamDeckCommand>) -> Vec<StreamDeckCommand> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    fn titles(cmds: &[StreamDeckCommand]) -> Vec<(String, String)> {
        cmds.iter()
            .filter_map(|c| match c {
                StreamDeckCommand::SetTitle { context, payload } => {
                    Some((context.clone(), payload.title.clone()))
                }
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn visibility_follows_appear_and_disappear() {
        crate::log::redirect(std::env::temp_dir().join("lamzu-streamdeck-unit-test.log"));
        let (mut p, _out, _in) = plugin();
        assert!(!p.visible());
        p.handle(appear(ACTION_DPI, "a", json!({})));
        p.handle(appear(ACTION_STATUS, "b", json!({})));
        assert!(p.visible());
        p.handle(Input::StreamDeck(StreamDeckEvent::WillDisappear {
            context: "a".into(),
        }));
        assert!(p.visible());
        p.handle(Input::StreamDeck(StreamDeckEvent::WillDisappear {
            context: "b".into(),
        }));
        assert!(!p.visible());
    }

    #[tokio::test]
    async fn renders_from_agent_events_and_only_sends_changes() {
        crate::log::redirect(std::env::temp_dir().join("lamzu-streamdeck-unit-test.log"));
        let (mut p, mut out, _in) = plugin();
        p.handle(appear(ACTION_DPI, "k", json!({})));
        assert_eq!(titles(&drain(&mut out)), [("k".into(), "...".into())]);

        p.handle(Input::Agent(AgentEvent::NotRunning));
        let cmds = drain(&mut out);
        assert_eq!(titles(&cmds), [("k".into(), "lamzuctl".into())]);
        assert!(cmds.iter().any(
            |c| matches!(c, StreamDeckCommand::SetImage { payload, .. } if !payload.image.is_empty())
        ));

        // (No key press here: it would start an installed lamzud.)
        let w = world(Link::Connected, Some(state(1, 2, &[400, 800, 1600])));
        p.handle(Input::Agent(AgentEvent::State(lamzu_ipc::StateChanged {
            snapshot: w.snapshot.clone().unwrap(),
            cause: lamzu_ipc::Cause::Event,
            origin_client: None,
        })));
        // Still "not running": a stray state without a connection doesn't
        // make the agent appear connected.
        assert!(titles(&drain(&mut out)).is_empty());

        p.handle(Input::Agent(AgentEvent::Mismatch));
        assert_eq!(
            titles(&drain(&mut out)),
            [("k".into(), "Update\nlamzuctl".into())]
        );
        p.handle(Input::StreamDeck(StreamDeckEvent::KeyDown {
            action: ACTION_DPI.into(),
            context: "k".into(),
            payload: SettingsPayload::default(),
        }));
        assert!(drain(&mut out).iter().any(|c| matches!(
            c,
            StreamDeckCommand::OpenUrl { payload } if payload.url == launch::RELEASES_URL
        )));
    }

    #[test]
    fn asleep_keeps_last_state_and_inspector_payload() {
        let mut w = world(Link::Connected, Some(state(2, 3, &[400, 800, 1600])));
        let p = inspector_payload(&w, None);
        assert_eq!(p["status"], "connected");
        assert_eq!(p["profile"], 2);
        assert_eq!(p["stages"], json!([400, 800, 1600]));
        assert_eq!(p["deviceName"], "Maya X");
        w.snapshot.as_mut().unwrap().link = Link::Asleep;
        assert_eq!(inspector_payload(&w, None)["status"], "asleep");
        w.agent = AgentStatus::NotRunning;
        let p = inspector_payload(&w, None);
        assert_eq!(
            (p["agent"].as_str(), p["status"].as_str()),
            (Some("not_running"), Some("disconnected"))
        );
    }
}
