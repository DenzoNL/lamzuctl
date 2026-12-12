//! End-to-end: the plugin's IPC layer against a real `lamzud --mock`
//! process on a test-specific endpoint (never the user's agent).
//!
//! lamzud is built with a nested `cargo build` into its own target
//! directory (set `LAMZUD_TEST_BIN` to use a prebuilt binary instead).
//! Its log and instance lock go to a temporary `LOCALAPPDATA`.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use lamzu_ipc::{Client, client_kind};
use lamzu_streamdeck::model::{AgentStatus, MouseView};
use lamzu_streamdeck::plugin::{Input, Plugin};
use lamzu_streamdeck::protocol::{SettingsPayload, StreamDeckCommand, StreamDeckEvent};
use lamzu_streamdeck::settings::{ACTION_DPI, ACTION_STATUS};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

const WAIT: Duration = Duration::from_secs(15);

fn lamzud_exe() -> PathBuf {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| {
        if let Some(p) = std::env::var_os("LAMZUD_TEST_BIN") {
            return PathBuf::from(p);
        }
        // A separate target dir: the outer `cargo test` may still hold the
        // lock on the main one.
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("lamzud");
        let status = Command::new(env!("CARGO"))
            .args([
                "build",
                "--quiet",
                "-p",
                "lamzud",
                "--bin",
                "lamzud",
                "--target-dir",
            ])
            .arg(&dir)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .expect("run cargo build -p lamzud");
        assert!(status.success(), "building lamzud failed");
        dir.join("debug")
            .join(format!("lamzud{}", std::env::consts::EXE_SUFFIX))
    })
    .clone()
}

fn unique(prefix: &str) -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!(
        "{prefix}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

fn endpoint() -> String {
    let name = unique("lamzu-streamdeck-test");
    if cfg!(windows) {
        format!(r"\\.\pipe\{name}")
    } else {
        std::env::temp_dir()
            .join(format!("{name}.sock"))
            .to_string_lossy()
            .into_owned()
    }
}

/// A `lamzud --mock` child process, killed on drop.
struct MockAgent {
    child: Child,
}

impl MockAgent {
    fn start(endpoint: &str) -> Self {
        let home = std::env::temp_dir().join(unique("lamzu-streamdeck-test-home"));
        std::fs::create_dir_all(&home).unwrap();
        let child = Command::new(lamzud_exe())
            .arg("--mock")
            .env(lamzu_ipc::endpoint::ENDPOINT_ENV, endpoint)
            .env("LOCALAPPDATA", &home)
            .env("XDG_RUNTIME_DIR", &home)
            .env("XDG_STATE_HOME", &home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start lamzud --mock");
        let agent = Self { child };
        wait_listening(endpoint);
        agent
    }
}

impl Drop for MockAgent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait_listening(endpoint: &str) {
    let deadline = Instant::now() + WAIT;
    while Client::connect_to(
        endpoint,
        client_kind::CLI,
        "test",
        Duration::from_millis(200),
    )
    .is_err()
    {
        assert!(Instant::now() < deadline, "lamzud never started listening");
        std::thread::sleep(Duration::from_millis(50));
    }
}

struct Harness {
    plugin: Plugin,
    inputs: UnboundedReceiver<Input>,
    out: UnboundedReceiver<StreamDeckCommand>,
    /// Every command the plugin sent, in order
    sent: Vec<StreamDeckCommand>,
    /// Number of successful `set` results seen
    sets_ok: usize,
}

impl Harness {
    fn new(endpoint: &str) -> Self {
        lamzu_streamdeck::log::redirect(
            std::env::temp_dir().join("lamzu-streamdeck-integration-test.log"),
        );
        let (out_tx, out) = unbounded_channel();
        let (in_tx, inputs) = unbounded_channel();
        Self {
            plugin: Plugin::new(endpoint.to_owned(), out_tx, in_tx),
            inputs,
            out,
            sent: Vec::new(),
            sets_ok: 0,
        }
    }

    fn stream_deck(&mut self, event: StreamDeckEvent) {
        self.plugin.handle(Input::StreamDeck(event));
        self.collect();
    }

    fn collect(&mut self) {
        while let Ok(c) = self.out.try_recv() {
            self.sent.push(c);
        }
    }

    /// Feed inputs to the plugin until `done` holds.
    async fn until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let deadline = tokio::time::Instant::now() + WAIT;
        while !done(self) {
            let input = tokio::time::timeout_at(deadline, self.inputs.recv())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
                .expect("input channel closed");
            if let Input::SetDone { result, .. } = &input {
                assert!(result.is_ok(), "set failed: {result:?}");
                self.sets_ok += 1;
            }
            self.plugin.handle(input);
            self.collect();
        }
    }

    fn last_title(&self, context: &str) -> Option<&str> {
        self.sent.iter().rev().find_map(|c| match c {
            StreamDeckCommand::SetTitle {
                context: ctx,
                payload,
            } if ctx == context => Some(payload.title.as_str()),
            _ => None,
        })
    }

    fn ready_stage(&self) -> Option<(u8, Vec<u16>)> {
        match self.plugin.world().view() {
            MouseView::Ready(s) => Some((
                s.active_dpi_stage,
                s.active()
                    .map(|p| p.dpi_stages.iter().map(|d| d.x).collect())
                    .unwrap_or_default(),
            )),
            _ => None,
        }
    }
}

fn appear(action: &str, context: &str, settings: Value) -> StreamDeckEvent {
    StreamDeckEvent::WillAppear {
        action: action.into(),
        context: context.into(),
        payload: SettingsPayload { settings },
    }
}

fn key_down(action: &str, context: &str) -> StreamDeckEvent {
    StreamDeckEvent::KeyDown {
        action: action.into(),
        context: context.into(),
        payload: SettingsPayload::default(),
    }
}

fn stage_of(endpoint: &str) -> u8 {
    let client = Client::connect_to(endpoint, client_kind::CLI, "test", WAIT).unwrap();
    client.state(None).unwrap().state.unwrap().active_dpi_stage
}

#[tokio::test]
async fn dpi_cycle_sets_and_rerenders() {
    let ep = endpoint();
    let _agent = MockAgent::start(&ep);
    let mut h = Harness::new(&ep);

    h.stream_deck(appear(ACTION_DPI, "dpi", json!({"press": "cycle"})));
    h.stream_deck(appear(ACTION_STATUS, "status", json!({})));
    assert!(h.plugin.visible());

    // Subscribe + initial state (or the first state.changed after discovery)
    h.until("mouse ready", |h| h.ready_stage().is_some()).await;
    let (before, dpis) = h.ready_stage().unwrap();
    assert!(dpis.len() >= 2, "mock mouse has several stages: {dpis:?}");
    h.until("key shows the current DPI", |h| {
        h.last_title("dpi") == Some(dpis[usize::from(before) - 1].to_string().as_str())
    })
    .await;

    // Press: the plugin sends `set`, then renders the read-back.
    let count = u8::try_from(dpis.len()).unwrap();
    let expected = if before >= count { 1 } else { before + 1 };
    let want_title = dpis[usize::from(expected) - 1].to_string();
    h.stream_deck(key_down(ACTION_DPI, "dpi"));
    h.until("set acknowledged and key re-rendered", |h| {
        h.sets_ok == 1 && h.last_title("dpi") == Some(want_title.as_str())
    })
    .await;
    assert_eq!(h.ready_stage().unwrap().0, expected);
    // The agent (i.e. the mock mouse) really changed.
    assert_eq!(stage_of(&ep), expected);
    assert!(
        !h.sent
            .iter()
            .any(|c| matches!(c, StreamDeckCommand::ShowAlert { .. })),
        "no alerts expected: {:?}",
        h.sent
    );
}

#[tokio::test]
async fn reconnects_and_resubscribes_when_the_agent_comes_and_goes() {
    let ep = endpoint();
    let mut h = Harness::new(&ep);
    h.stream_deck(appear(ACTION_DPI, "dpi", json!({})));

    h.until("not running", |h| {
        h.plugin.world().agent == AgentStatus::NotRunning
    })
    .await;
    assert_eq!(h.last_title("dpi"), Some("lamzuctl"));

    // The agent appears: the backoff loop finds it and subscribes.
    let agent = MockAgent::start(&ep);
    h.until("connected and ready", |h| h.ready_stage().is_some())
        .await;
    assert_ne!(h.last_title("dpi"), Some("lamzuctl"));

    // It goes away again...
    drop(agent);
    h.until("not running again", |h| {
        h.plugin.world().agent == AgentStatus::NotRunning
    })
    .await;
    assert_eq!(h.last_title("dpi"), Some("lamzuctl"));

    // ...and comes back: state flows again (resubscribed).
    let _agent = MockAgent::start(&ep);
    h.until("ready after restart", |h| h.ready_stage().is_some())
        .await;
    let before = h.ready_stage().unwrap().0;
    h.stream_deck(key_down(ACTION_DPI, "dpi"));
    h.until("set after reconnect", |h| h.sets_ok == 1).await;
    assert_ne!(stage_of(&ep), before);
}
