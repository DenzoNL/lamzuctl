//! The view-model driven by a real agent: `lamzud`'s `--mock` backend
//! (the simulated Maya X) in-process on a test-specific endpoint, the app's
//! own agent link, and real IPC. Asserts on view-model state, not pixels.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use lamzu_app::agent::{AgentCmd, AgentEvent, AgentLink, AgentOptions};
use lamzu_app::model::{Banner, Phase, RowStatus, ViewModel};
use lamzu_core::Setting;
use lamzu_core::fake::FakeMouse;
use lamzu_ipc::{Change, Client, client_kind};
use lamzud::{Agent, FakeBackend, Timings};

const WAIT: Duration = Duration::from_secs(10);

fn endpoint() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let name = format!("lamzuctl-app-test-{}-{n}", std::process::id());
    if cfg!(windows) {
        format!(r"\\.\pipe\{name}")
    } else {
        std::env::temp_dir()
            .join(format!("{name}.sock"))
            .to_string_lossy()
            .into_owned()
    }
}

fn timings() -> Timings {
    Timings {
        health: Duration::from_secs(120),
        visible: Duration::from_secs(120),
        asleep_probe: Duration::from_secs(120),
        discovery: Duration::from_millis(100),
        reread_coalesce: Duration::from_millis(50),
    }
}

struct Harness {
    _agent: Agent,
    endpoint: String,
    link: AgentLink,
    events: Receiver<AgentEvent>,
    vm: ViewModel,
}

impl Harness {
    fn start(mouse: &FakeMouse) -> Self {
        let endpoint = endpoint();
        let agent = Agent::start(
            FakeBackend::new(mouse.clone()),
            &endpoint,
            "test",
            timings(),
        )
        .expect("agent starts");
        let (tx, events) = mpsc::channel();
        let link = AgentLink::start(
            AgentOptions {
                endpoint: Some(endpoint.clone()),
                spawn: false,
                connect_for: Duration::from_secs(3),
                visible: true,
            },
            move |e| {
                let _ = tx.send(e);
            },
        );
        let mut h = Self {
            _agent: agent,
            endpoint,
            link,
            events,
            vm: ViewModel::new(),
        };
        h.pump_until("main screen", |vm| {
            vm.phase() == &Phase::Device && vm.screen(Instant::now()).is_some()
        });
        h
    }

    /// Feed agent events into the view-model until `done` holds.
    fn pump_until(&mut self, what: &str, done: impl Fn(&ViewModel) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done(&self.vm) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(e) => self.vm.on_event(e, Instant::now()),
                Err(_) => panic!("timed out waiting for {what}"),
            }
        }
    }

    fn request(&mut self, change: Change) -> u64 {
        let out = self
            .vm
            .request(change, Instant::now())
            .expect("write allowed");
        self.link.send(AgentCmd::Set {
            id: out.id,
            profile: out.profile,
            change: out.change,
        });
        out.id
    }
}

#[test]
fn set_polling_is_confirmed_after_read_back() {
    let mouse = FakeMouse::new();
    mouse.set_write_delay(Duration::from_millis(200));
    let mut h = Harness::start(&mouse);
    let screen = h.vm.screen(Instant::now()).unwrap();
    assert_eq!(screen.polling.selected, Some(1)); // 1000 Hz

    h.request(Change::Setting(Setting::PollingRate(4000)));
    // Optimistic, and writing (the write takes 200 ms).
    let s = h.vm.screen(Instant::now()).unwrap();
    assert_eq!(s.polling.options[s.polling.selected.unwrap()].value, 4000);
    assert!(matches!(s.polling.meta.status, RowStatus::Writing { .. }));
    assert!(h.vm.is_busy());

    h.pump_until("confirmed", |vm| !vm.is_busy());
    let s = h.vm.screen(Instant::now()).unwrap();
    assert!(
        matches!(
            s.polling.meta.status,
            RowStatus::Confirmed { note: None, .. }
        ),
        "{:?}",
        s.polling.meta.status
    );
    assert_eq!(s.polling.options[s.polling.selected.unwrap()].value, 4000);
    assert_eq!(h.vm.undo_depth(), (1, 0));
    // The agent really has it.
    let client =
        Client::connect_to(&h.endpoint, client_kind::CLI, "t", Duration::from_secs(2)).unwrap();
    let state = client.state(None).unwrap().state.unwrap();
    assert_eq!(state.active().unwrap().polling_rate, 4000);
}

#[test]
fn rejected_write_reverts_with_a_reason() {
    let mouse = FakeMouse::new();
    let mut h = Harness::start(&mouse);
    mouse.set_reject_writes(true);
    h.request(Change::Setting(Setting::Debounce(6)));
    h.pump_until("failure", |vm| !vm.is_busy());
    let s = h.vm.screen(Instant::now()).unwrap();
    assert_eq!(s.debounce.value, 2);
    assert!(matches!(s.debounce.meta.status, RowStatus::Failed { .. }));
    assert_eq!(h.vm.undo_depth(), (0, 0));
}

#[test]
fn asleep_turns_read_only() {
    let mouse = FakeMouse::new();
    let mut h = Harness::start(&mouse);
    mouse.set_asleep(true);
    h.pump_until("asleep", |vm| {
        vm.screen(Instant::now()).is_some_and(|s| s.read_only)
    });
    let s = h.vm.screen(Instant::now()).unwrap();
    assert_eq!(s.banner, Some(Banner::Asleep));
    // Last-known values stay.
    assert_eq!(s.stages.rows.len(), 3);
    assert!(!s.polling.enabled && !s.stages.enabled);
    assert!(
        h.vm.request(Change::Setting(Setting::PollingRate(2000)), Instant::now())
            .is_none()
    );

    mouse.set_asleep(false);
    h.pump_until("awake", |vm| {
        vm.screen(Instant::now()).is_some_and(|s| !s.read_only)
    });
}

#[test]
fn external_change_highlights_without_undo_entry() {
    let mouse = FakeMouse::new();
    let mut h = Harness::start(&mouse);
    // A DPI button press on the mouse: stage 2 → 3.
    mouse.press_dpi_button();
    h.pump_until("stage 3 active", |vm| {
        vm.screen(Instant::now())
            .is_some_and(|s| s.stages.rows[2].active)
    });
    let s = h.vm.screen(Instant::now()).unwrap();
    assert!(s.stages.rows[2].meta.highlight);
    assert_eq!(h.vm.undo_depth(), (0, 0));

    // Another client (the CLI, Stream Deck) writes.
    let other =
        Client::connect_to(&h.endpoint, client_kind::CLI, "t", Duration::from_secs(2)).unwrap();
    other
        .set(None, None, Change::Setting(Setting::MotionSync(true)))
        .unwrap();
    h.pump_until("motion sync on", |vm| {
        vm.screen(Instant::now()).is_some_and(|s| s.motion_sync.on)
    });
    let s = h.vm.screen(Instant::now()).unwrap();
    assert!(s.motion_sync.meta.highlight);
    assert_eq!(s.motion_sync.meta.status, RowStatus::Idle);
    assert_eq!(h.vm.undo_depth(), (0, 0));
}

#[test]
fn intentional_shutdown_is_not_undone() {
    let mouse = FakeMouse::new();
    let mut h = Harness::start(&mouse);
    // `lamzuctl agent stop` from another client.
    let cli =
        Client::connect_to(&h.endpoint, client_kind::CLI, "t", Duration::from_secs(2)).unwrap();
    cli.shutdown_agent().unwrap();
    h.pump_until("stopped", |vm| vm.phase() == &Phase::Stopped);
    // No reconnect attempt (which could start the agent) on its own.
    let deadline = Instant::now() + Duration::from_millis(500);
    while let Ok(e) = h
        .events
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
    {
        assert!(
            !matches!(e, AgentEvent::Connecting | AgentEvent::Connected { .. }),
            "reconnected by itself: {e:?}"
        );
        h.vm.on_event(e, Instant::now());
    }
    assert_eq!(h.vm.phase(), &Phase::Stopped);
    // "Start agent" (Retry) connects again. The in-process agent is still
    // listening, standing in for a freshly started one.
    h.link.send(AgentCmd::Retry);
    h.pump_until("reconnected", |vm| vm.phase() == &Phase::Device);
}

#[test]
fn unreachable_agent_is_reported() {
    let (tx, rx) = mpsc::channel();
    let _link = AgentLink::start(
        AgentOptions {
            endpoint: Some(endpoint()),
            spawn: false,
            connect_for: Duration::from_millis(300),
            visible: true,
        },
        move |e| {
            let _ = tx.send(e);
        },
    );
    let mut vm = ViewModel::new();
    let deadline = Instant::now() + WAIT;
    while !matches!(vm.phase(), Phase::Unreachable { .. }) {
        let e = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("unreachable event");
        vm.on_event(e, Instant::now());
    }
}
