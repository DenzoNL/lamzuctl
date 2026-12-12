//! End-to-end: the agent in-process on the simulated mouse, real IPC
//! clients over a test-specific pipe/socket.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use lamzu_core::Setting;
use lamzu_core::fake::FakeMouse;
use lamzu_ipc::{
    Cause, Change, Client, ClientError, ErrorCode, Link, Notification, PROTO_VERSION, StateChanged,
    client_kind, topic,
};
use lamzud::{Agent, FakeBackend, Timings};

const WAIT: Duration = Duration::from_secs(5);

fn endpoint() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let name = format!("lamzuctl-test-{}-{n}", std::process::id());
    if cfg!(windows) {
        format!(r"\\.\pipe\{name}")
    } else {
        std::env::temp_dir()
            .join(format!("{name}.sock"))
            .to_string_lossy()
            .into_owned()
    }
}

fn fast() -> Timings {
    Timings {
        health: Duration::from_secs(120),
        visible: Duration::from_secs(120),
        asleep_probe: Duration::from_secs(120),
        discovery: Duration::from_millis(100),
        reread_coalesce: Duration::from_millis(50),
    }
}

fn start(mouse: &FakeMouse) -> (Agent, String) {
    let ep = endpoint();
    let agent = Agent::start(FakeBackend::new(mouse.clone()), &ep, "test", fast()).unwrap();
    let deadline = Instant::now() + WAIT;
    while agent.hub().snapshot().is_none() {
        assert!(Instant::now() < deadline, "device never discovered");
        std::thread::sleep(Duration::from_millis(10));
    }
    (agent, ep)
}

fn connect(ep: &str) -> Client {
    Client::connect_to(ep, client_kind::CLI, "test", Duration::from_secs(2)).unwrap()
}

/// Wait for a `state.changed` matching `pred`, skipping others.
fn wait_state(client: &Client, pred: impl Fn(&StateChanged) -> bool) -> StateChanged {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match client.next_notification(left) {
            Some(Notification::StateChanged(s)) if pred(&s) => return s,
            Some(_) => {}
            None => panic!("no matching state.changed within {WAIT:?}"),
        }
    }
}

#[test]
fn set_from_one_client_notifies_the_other() {
    let mouse = FakeMouse::new();
    let (_agent, ep) = start(&mouse);
    let writer = connect(&ep);
    let watcher = connect(&ep);
    assert_eq!(writer.hello().proto, PROTO_VERSION);
    assert_ne!(writer.hello().client_id, watcher.hello().client_id);
    watcher
        .subscribe(&[topic::STATE, topic::DEVICES], true)
        .unwrap();

    let devices = writer.devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].model.as_deref(), Some("Maya X"));
    assert!(devices[0].capabilities.is_some());

    let before = writer.state(None).unwrap();
    assert_eq!(before.link, Link::Connected);
    assert_eq!(
        before.state.as_ref().unwrap().profiles[1].polling_rate,
        4000
    );

    // Write an inactive profile's polling rate.
    let result = writer
        .set(None, Some(2), Change::Setting(Setting::PollingRate(2000)))
        .unwrap();
    assert_eq!(result.profile, Some(2));
    assert_eq!(
        result.applied,
        Some(Change::Setting(Setting::PollingRate(2000)))
    );
    assert_eq!(
        result.snapshot.state.as_ref().unwrap().profiles[1].polling_rate,
        2000
    );
    let seen = wait_state(&watcher, |s| s.cause == Cause::Write);
    assert_eq!(seen.origin_client, Some(writer.hello().client_id));
    assert_eq!(
        seen.snapshot.state.as_ref().unwrap().profiles[1].polling_rate,
        2000
    );

    // Switch profile: the sensor settings in the snapshot follow.
    let result = writer.set(None, None, Change::ActiveProfile(3)).unwrap();
    let state = result.snapshot.state.unwrap();
    assert_eq!(state.active_profile, 3);
    assert_eq!(state.active_dpi_stage, state.profiles[2].active_dpi_stage);
    let seen = wait_state(&watcher, |s| {
        s.snapshot.state.as_ref().unwrap().active_profile == 3
    });
    assert_eq!(seen.origin_client, Some(writer.hello().client_id));

    // A stage-count change re-reads the profile (colours, stages).
    let result = writer
        .set(None, None, Change::Setting(Setting::DpiStageCount(2)))
        .unwrap();
    let p3 = &result.snapshot.state.unwrap().profiles[2];
    assert_eq!((p3.dpi_stages.len(), p3.dpi_colors.len()), (2, 2));

    // Validation errors come back typed; nothing is written.
    let writes = mouse.write_count();
    let err = writer
        .set(None, None, Change::Setting(Setting::Debounce(99)))
        .unwrap_err();
    let ClientError::Rpc(e) = err else {
        panic!("{err:?}")
    };
    assert_eq!(e.kind(), ErrorCode::InvalidArgument);
    let err = writer
        .set(None, None, Change::Setting(Setting::Fps20k(true)))
        .unwrap_err();
    let ClientError::Rpc(e) = err else {
        panic!("{err:?}")
    };
    assert_eq!(e.kind(), ErrorCode::Blocked);
    assert!(e.data.unwrap().reason.is_some());
    assert_eq!(mouse.write_count(), writes);

    // Unknown device and method.
    let err = writer.state(Some("dead:beef")).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(e) if e.kind() == ErrorCode::NotFound));
    let err = writer.call::<serde_json::Value>("nope", ()).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(e) if e.kind() == ErrorCode::MethodNotFound));
}

#[test]
fn push_events_update_subscribers() {
    let mouse = FakeMouse::new();
    let (_agent, ep) = start(&mouse);
    let client = connect(&ep);
    client.subscribe(&[topic::STATE], false).unwrap();

    mouse.press_dpi_button();
    let seen = wait_state(&client, |s| s.cause == Cause::Event);
    let state = seen.snapshot.state.unwrap();
    assert_eq!(state.active_dpi_stage, 3);
    assert_eq!(seen.origin_client, None);

    mouse.set_battery(42, true);
    let seen = wait_state(&client, |s| {
        s.snapshot.state.as_ref().unwrap().battery.percentage == 42
    });
    assert!(seen.snapshot.state.unwrap().battery.charging);
}

#[test]
fn asleep_mouse() {
    let mouse = FakeMouse::new();
    let (_agent, ep) = start(&mouse);
    let client = connect(&ep);
    client.subscribe(&[topic::STATE], false).unwrap();

    mouse.set_asleep(true);
    let seen = wait_state(&client, |s| s.snapshot.link == Link::Asleep);
    // Last known values stay available.
    assert!(seen.snapshot.state.is_some());
    assert_eq!(client.state(None).unwrap().link, Link::Asleep);

    let err = client
        .set(None, None, Change::Setting(Setting::MotionSync(true)))
        .unwrap_err();
    let ClientError::Rpc(e) = err else {
        panic!("{err:?}")
    };
    assert_eq!(e.kind(), ErrorCode::Asleep);
    assert!(matches!(e.to_core(), Some(lamzu_core::Error::MouseAsleep)));

    // 04 06 01: full re-read, back to connected.
    mouse.set_asleep(false);
    wait_state(&client, |s| s.snapshot.link == Link::Connected);
}

#[test]
fn asleep_at_startup_reports_asleep() {
    let mouse = FakeMouse::new();
    mouse.set_asleep(true);
    let (_agent, ep) = start(&mouse);
    let client = connect(&ep);
    let err = client.state(None).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(e) if e.kind() == ErrorCode::Asleep));
    client.subscribe(&[topic::STATE], false).unwrap();
    mouse.set_asleep(false);
    let seen = wait_state(&client, |s| s.snapshot.link == Link::Connected);
    assert!(seen.snapshot.state.is_some());
}

#[test]
fn unplug_and_replug() {
    let mouse = FakeMouse::new();
    let (agent, ep) = start(&mouse);
    let client = connect(&ep);
    client
        .subscribe(&[topic::STATE, topic::DEVICES], false)
        .unwrap();

    mouse.unplug();
    wait_state(&client, |s| s.snapshot.link == Link::Disconnected);
    let err = client.state(None).unwrap_err();
    assert!(matches!(err, ClientError::Rpc(e) if e.kind() == ErrorCode::NotFound));
    assert!(agent.hub().devices().is_empty());

    mouse.replug();
    wait_state(&client, |s| s.snapshot.link == Link::Connected);
    assert_eq!(client.devices().unwrap().len(), 1);
}

#[test]
fn protocol_mismatch_is_rejected() {
    let mouse = FakeMouse::new();
    let (_agent, ep) = start(&mouse);
    let err = Client::connect_with_proto(
        &ep,
        client_kind::APP,
        "test",
        Duration::from_secs(2),
        PROTO_VERSION + 1,
    )
    .err()
    .expect("mismatch accepted");
    assert!(
        matches!(err, ClientError::ProtocolMismatch { .. }),
        "{err:?}"
    );
}

#[test]
fn no_agent_is_not_running() {
    let err = Client::connect_to(
        &endpoint(),
        client_kind::CLI,
        "test",
        Duration::from_millis(150),
    )
    .err()
    .expect("connected to nothing");
    assert!(matches!(err, ClientError::NotRunning(_)), "{err:?}");
}

#[test]
fn visible_subscriber_gets_periodic_snapshots() {
    let mouse = FakeMouse::new();
    let ep = endpoint();
    let timings = Timings {
        visible: Duration::from_millis(200),
        ..fast()
    };
    let agent = Agent::start(FakeBackend::new(mouse.clone()), &ep, "test", timings).unwrap();
    while agent.hub().snapshot().is_none() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let client = connect(&ep);
    client.subscribe(&[topic::STATE], true).unwrap();
    // A change the device makes without an event (another program wrote
    // it) shows up through the visible-client snapshot.
    let other = mouse.controller();
    other.set_debounce_time(1, 7).unwrap();
    let seen = wait_state(&client, |s| {
        s.cause == Cause::Poll && s.snapshot.state.as_ref().unwrap().sensor.debounce_ms == 7
    });
    assert_eq!(seen.snapshot.link, Link::Connected);
}

/// Every `state.changed` that arrives within `quiet` of the previous one.
fn collect_states(client: &Client, quiet: Duration) -> Vec<StateChanged> {
    std::iter::from_fn(|| {
        loop {
            if let Notification::StateChanged(s) = client.next_notification(quiet)? {
                return Some(s);
            }
        }
    })
    .collect()
}

/// Full state reads so far (each sends one mouse firmware read).
fn full_reads(mouse: &FakeMouse) -> usize {
    mouse.sent_count(2, 0x00, 0x81)
}

#[test]
fn profile_switch_rides_out_the_relink() {
    let mouse = FakeMouse::new();
    // The default fake re-links like the Maya X: 0xA0 for longer than the
    // ~450 ms "asleep" rule, then two link-up + identity pairs.
    assert!(lamzu_core::fake::DEFAULT_RELINK_A0 > Duration::from_millis(450));
    // Profile 2's sensor settings differ from profile 1's.
    mouse.controller().set_debounce_time(2, 9).unwrap();
    let (_agent, ep) = start(&mouse);
    let writer = connect(&ep);
    let watcher = connect(&ep);
    watcher.subscribe(&[topic::STATE], false).unwrap();
    let reads_before = full_reads(&mouse);

    let result = writer.set(None, None, Change::ActiveProfile(2)).unwrap();
    assert_eq!(result.applied, Some(Change::ActiveProfile(2)));
    assert_eq!(result.snapshot.link, Link::Connected);
    let state = result.snapshot.state.unwrap();
    assert_eq!(state.active_profile, 2);
    assert_eq!(state.active_dpi_stage, state.profiles[1].active_dpi_stage);
    assert!(!mouse.is_relinking());

    let seen = collect_states(&watcher, Duration::from_millis(800));
    assert!(
        seen.iter().all(|s| s.snapshot.link == Link::Connected),
        "published a link other than connected: {seen:?}"
    );
    // The subscriber gets the switch, then the new profile's sensor
    // settings from the single re-read.
    let last = seen.last().expect("no state.changed");
    let state = last.snapshot.state.as_ref().unwrap();
    assert_eq!(state.active_profile, 2);
    assert_eq!(state.sensor.debounce_ms, 9);
    assert_eq!(state.profiles[1].polling_rate, 4000);
    assert_eq!(last.cause, Cause::Write);
    assert_eq!(last.origin_client, Some(writer.hello().client_id));
    // Four re-read triggers (2x link-up, 2x 0xA5) plus the switch itself:
    // exactly one full re-read.
    assert_eq!(full_reads(&mouse) - reads_before, 1);
    assert_eq!(writer.state(None).unwrap().link, Link::Connected);
}

#[test]
fn link_down_during_settling_is_not_asleep() {
    let mouse = FakeMouse::new();
    let (_agent, ep) = start(&mouse);
    let client = connect(&ep);
    client.subscribe(&[topic::STATE], false).unwrap();

    client.set(None, None, Change::ActiveProfile(3)).unwrap();
    // A `04 06 00` while the radio re-links.
    mouse.emit_raw(&[0x06, 0x00]);
    let seen = collect_states(&client, Duration::from_millis(800));
    assert!(
        seen.iter().all(|s| s.snapshot.link == Link::Connected),
        "{seen:?}"
    );
    assert_eq!(client.state(None).unwrap().link, Link::Connected);
}

#[test]
fn real_sleep_during_settling_is_still_reported() {
    let mouse = FakeMouse::new();
    let (_agent, ep) = start(&mouse);
    let client = connect(&ep);
    client.subscribe(&[topic::STATE], false).unwrap();

    client.set(None, None, Change::ActiveProfile(2)).unwrap();
    // The mouse really falls asleep right after the switch: once the settle
    // window is over, the re-read reports it.
    mouse.set_asleep(true);
    wait_state(&client, |s| s.snapshot.link == Link::Asleep);
}

#[test]
fn quick_profile_switches_all_apply() {
    let mouse = FakeMouse::new();
    let (_agent, ep) = start(&mouse);
    let client = connect(&ep);
    client.subscribe(&[topic::STATE], false).unwrap();
    for p in [2, 1, 3, 1] {
        let r = client.set(None, None, Change::ActiveProfile(p)).unwrap();
        assert_eq!(r.snapshot.state.unwrap().active_profile, p);
    }
    let seen = collect_states(&client, Duration::from_millis(800));
    assert!(seen.iter().all(|s| s.snapshot.link == Link::Connected));
    let last = seen.last().unwrap().snapshot.state.as_ref().unwrap();
    assert_eq!(last.active_profile, 1);
}

/// Wait for `agent.shutting_down`, skipping other notifications.
fn wait_shutting_down(client: &Client) -> lamzu_ipc::ShuttingDown {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match client.next_notification(left) {
            Some(Notification::ShuttingDown(n)) => return n,
            Some(_) => {}
            None => panic!("no agent.shutting_down within {WAIT:?}"),
        }
    }
}

#[test]
fn shutdown_request_answers_then_tells_subscribers() {
    let mouse = FakeMouse::new();
    let (agent, ep) = start(&mouse);
    // A subscriber for devices only still hears about the shutdown.
    let app = connect(&ep);
    app.subscribe(&[topic::DEVICES], true).unwrap();
    let cli = connect(&ep);
    assert!(!agent.hub().shutdown_requested());

    cli.shutdown_agent().unwrap();

    let notice = wait_shutting_down(&app);
    assert_eq!(notice.reason, lamzu_ipc::shutdown_reason::REQUEST);
    let deadline = Instant::now() + WAIT;
    while !agent.hub().shutdown_requested() {
        assert!(Instant::now() < deadline, "shutdown never flagged");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Only the first request is announced.
    agent.hub().begin_shutdown(lamzu_ipc::shutdown_reason::TRAY);
    let again = app.next_notification(Duration::from_millis(200));
    assert!(!matches!(again, Some(Notification::ShuttingDown(_))));
}

#[test]
fn tray_quit_tells_subscribers() {
    let mouse = FakeMouse::new();
    let (agent, ep) = start(&mouse);
    let app = connect(&ep);
    app.subscribe(&[topic::STATE, topic::DEVICES], true)
        .unwrap();
    agent.hub().begin_shutdown(lamzu_ipc::shutdown_reason::TRAY);
    assert!(agent.hub().shutdown_requested());
    assert_eq!(
        wait_shutting_down(&app).reason,
        lamzu_ipc::shutdown_reason::TRAY
    );
}
