//! Lamzu Stream Deck plugin: a thin client of the lamzud agent (SPEC §10).
//!
//! The plugin never touches the mouse. It subscribes to the agent's state
//! over `lamzu-ipc`, renders keys from `state.changed` notifications, and
//! turns key presses into `set` requests.
//!
//! - [`protocol`]: Stream Deck WebSocket messages.
//! - [`settings`]: action UUIDs and per-key settings.
//! - [`model`]: what a key shows and what a press does (pure).
//! - [`agent`]: the connection thread (connect, subscribe, reconnect).
//! - [`plugin`]: the state machine tying them together.
//! - [`launch`]: finding and starting lamzud.

pub mod agent;
pub mod image;
pub mod launch;
pub mod log;
pub mod model;
pub mod plugin;
pub mod protocol;
pub mod settings;

use anyhow::Result;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc::unbounded_channel;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message};

use crate::log::log;
use crate::plugin::{Input, Plugin};
use crate::protocol::{StreamDeckCommand, StreamDeckEvent};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;
pub type WsWriter = SplitSink<Ws, Message>;
pub type WsReader = SplitStream<Ws>;

/// Run the plugin until Stream Deck closes the connection.
///
/// One task owns all state ([`Plugin`]); a second one only forwards its
/// commands to the WebSocket. Nothing polls: the loop sleeps until Stream
/// Deck or the agent says something.
pub async fn run(
    mut reader: WsReader,
    mut writer: WsWriter,
    plugin_uuid: String,
    endpoint: String,
) -> Result<()> {
    let (out, mut out_rx) = unbounded_channel::<StreamDeckCommand>();
    let (inputs, mut inputs_rx) = unbounded_channel::<Input>();

    let mut forward = tokio::spawn(async move {
        while let Some(command) = out_rx.recv().await {
            let Ok(json) = serde_json::to_string(&command) else {
                continue;
            };
            if let Err(e) = writer.send(Message::Text(json.into())).await {
                log(format!("Cannot write to Stream Deck: {e}"));
                break;
            }
        }
    });

    let mut plugin = Plugin::new(endpoint, out.clone(), inputs);
    let _ = out.send(StreamDeckCommand::GetGlobalSettings {
        context: plugin_uuid,
    });

    let result = loop {
        tokio::select! {
            Some(input) = inputs_rx.recv() => plugin.handle(input),
            msg = reader.next() => match msg {
                Some(Ok(Message::Text(text))) => {
                    match serde_json::from_str::<StreamDeckEvent>(&text) {
                        Ok(event) => plugin.handle(Input::StreamDeck(event)),
                        Err(e) => log(format!("Ignoring unparseable message ({e}): {text}")),
                    }
                }
                Some(Ok(Message::Close(_))) | None => {
                    log("Stream Deck closed the connection");
                    break Ok(());
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => break Err(e.into()),
            },
            _ = &mut forward => break Ok(()),
        }
    };
    forward.abort();
    result
}
