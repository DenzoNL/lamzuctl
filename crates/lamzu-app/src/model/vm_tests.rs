//! View-model tests: snapshot → rows, rules, write states, undo, external
//! changes and the §8 phases. No window, no agent.

use std::time::{Duration, Instant};

use lamzu_core::fake::FakeMouse;
use lamzu_core::{PerformanceMode, Setting};
use lamzu_ipc::{Cause, Change, DeviceInfo, HelloResult, Link, SetResult, Snapshot, StateChanged};

use super::state_ops::apply_change;
use super::vm::{Outgoing, Phase, ViewModel};
use super::{Banner, RowStatus, WriteFailure, screen::REASON_NEEDS_COMPETITION};
use crate::agent::AgentEvent;

const ID: &str = "373e:001e";

fn snapshot(link: Link) -> Snapshot {
    Snapshot {
        device: ID.into(),
        link,
        state: Some(FakeMouse::new().controller().read_state().unwrap()),
    }
}

fn connected(
    vm: &mut ViewModel,
    snapshot: Option<Snapshot>,
    devices: Vec<DeviceInfo>,
    now: Instant,
) {
    vm.on_event(
        AgentEvent::Connected {
            hello: HelloResult {
                proto: 1,
                agent_version: "test".into(),
                client_id: 7,
            },
            devices,
            snapshot,
        },
        now,
    );
}

/// What the agent would answer: the change applied and read back.
fn ok(vm: &ViewModel, out: &Outgoing) -> AgentEvent {
    let mut snap = vm.snapshot().unwrap().clone();
    apply_change(
        snap.state.as_mut().unwrap(),
        out.profile,
        &out.change,
        30000,
    );
    AgentEvent::SetDone {
        id: out.id,
        result: Ok(SetResult {
            snapshot: snap,
            profile: out.profile,
            applied: Some(out.change.clone()),
        }),
    }
}

fn changed(snapshot: Snapshot, cause: Cause, origin_client: Option<u64>) -> AgentEvent {
    AgentEvent::State(StateChanged {
        snapshot,
        cause,
        origin_client,
    })
}

fn set(s: Setting) -> Change {
    Change::Setting(s)
}

#[test]
fn snapshot_becomes_rows() {
    let t = Instant::now();
    let mut vm = ViewModel::new();
    assert_eq!(vm.phase(), &Phase::Connecting);
    connected(&mut vm, Some(snapshot(Link::Connected)), Vec::new(), t);
    assert_eq!(vm.phase(), &Phase::Device);
    let s = vm.screen(t).unwrap();
    assert_eq!(s.header.model, "Maya X");
    assert_eq!(s.header.connection, Some("8K Dongle"));
    assert_eq!(s.header.usb_ids, "373E:001E");
    assert_eq!(s.profiles.count, 3);
    assert_eq!(s.stages.rows.len(), 3);
    assert!(s.stages.rows[1].active);
    assert_eq!(s.stages.rows[0].swatch, 0xE5484D);
    assert_eq!(s.stages.max_dpi, 30000);
    let labels: Vec<_> = s.polling.options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(
        labels,
        ["500 Hz", "1000 Hz", "2000 Hz", "4000 Hz", "8000 Hz"]
    );
    assert_eq!(s.polling.selected, Some(1));
    assert_eq!(s.lift_off.options[1].label, "1.0 mm");
    assert_eq!(s.lift_off.selected, Some(1));
    assert_eq!(s.debounce.label, "2 ms");
    assert_eq!(s.sleep.as_ref().unwrap().options[0].label, "10 s");
    assert_eq!(s.sleep.as_ref().unwrap().selected, Some(2));
    assert!(!s.read_only && s.banner.is_none());
    assert!(s.angle_tune.is_some() && s.xy_split.is_some());
    // Maya X (GEN1) has no 20K FPS flag.
    assert!(s.fps20k.is_none());
}

#[test]
fn fps20k_needs_competition() {
    let t = Instant::now();
    let mut vm = ViewModel::new();
    let snap = snapshot(Link::Connected);
    let mut caps = super::caps::effective(snap.state.as_ref().unwrap(), None).caps;
    caps.extreme_20k_fps = true;
    let device = DeviceInfo {
        id: ID.into(),
        model: Some("Maya X".into()),
        product: None,
        connection: None,
        vendor_id: 0x373E,
        product_id: 0x001E,
        capabilities: Some(caps),
    };
    connected(&mut vm, Some(snap), vec![device], t);
    let fps = vm.screen(t).unwrap().fps20k.unwrap();
    assert!(!fps.enabled);
    assert_eq!(fps.reason, Some(REASON_NEEDS_COMPETITION));

    let out = vm
        .request(
            set(Setting::PerformanceMode(PerformanceMode::Competition)),
            t,
        )
        .unwrap();
    // Optimistic: enabled before the read-back.
    let fps = vm.screen(t).unwrap().fps20k.unwrap();
    assert!(fps.enabled && fps.reason.is_none());

    vm.on_event(
        AgentEvent::SetDone {
            id: out.id,
            result: Err(WriteFailure {
                code: None,
                reason: "no".into(),
            }),
        },
        t,
    );
    // Failed: reverted, with the reason on the row until the next interaction.
    let s = vm.screen(t).unwrap();
    assert!(!s.fps20k.unwrap().enabled);
    assert_eq!(
        s.perf_mode.meta.status,
        RowStatus::Failed {
            reason: "no".into()
        }
    );
    vm.touch();
    assert_eq!(vm.screen(t).unwrap().perf_mode.meta.status, RowStatus::Idle);
}

#[test]
fn write_confirm_undo_redo() {
    let t = Instant::now();
    let mut vm = ViewModel::new();
    connected(&mut vm, Some(snapshot(Link::Connected)), Vec::new(), t);
    // Selecting the current value writes nothing.
    assert!(vm.request(set(Setting::PollingRate(1000)), t).is_none());
    let out = vm.request(set(Setting::PollingRate(4000)), t).unwrap();
    assert_eq!(out.profile, Some(1));
    let s = vm.screen(t).unwrap();
    assert_eq!(s.polling.selected, Some(3));
    assert_eq!(s.polling.meta.status, RowStatus::Writing { spinner: false });
    let later = t + Duration::from_millis(200);
    assert_eq!(
        vm.screen(later).unwrap().polling.meta.status,
        RowStatus::Writing { spinner: true }
    );
    vm.on_event(ok(&vm, &out), later);
    let s = vm.screen(later).unwrap();
    assert!(matches!(
        s.polling.meta.status,
        RowStatus::Confirmed { note: None, .. }
    ));
    assert!(s.can_undo && !s.can_redo);
    assert!(!s.polling.meta.highlight);

    let undo = vm.undo(later).unwrap();
    assert_eq!(undo.change, set(Setting::PollingRate(1000)));
    assert_eq!(undo.profile, Some(1));
    assert_eq!(vm.screen(later).unwrap().polling.selected, Some(1));
    vm.on_event(ok(&vm, &undo), later);
    assert_eq!(vm.undo_depth(), (0, 1));
    let redo = vm.redo(later).unwrap();
    assert_eq!(redo.change, set(Setting::PollingRate(4000)));
    vm.on_event(ok(&vm, &redo), later);
    assert_eq!(vm.undo_depth(), (1, 0));
    assert_eq!(vm.screen(later).unwrap().polling.selected, Some(3));
}

#[test]
fn clamped_values_show_the_device_value_with_a_note() {
    let t = Instant::now();
    let mut vm = ViewModel::new();
    connected(&mut vm, Some(snapshot(Link::Connected)), Vec::new(), t);
    let out = vm.request(set(Setting::Debounce(9)), t).unwrap();
    let mut snap = vm.snapshot().unwrap().clone();
    snap.state.as_mut().unwrap().sensor.debounce_ms = 8;
    vm.on_event(
        AgentEvent::SetDone {
            id: out.id,
            result: Ok(SetResult {
                snapshot: snap,
                profile: Some(1),
                applied: Some(set(Setting::Debounce(8))),
            }),
        },
        t,
    );
    let s = vm.screen(t).unwrap();
    assert_eq!(s.debounce.value, 8);
    assert!(matches!(
        s.debounce.meta.status,
        RowStatus::Confirmed { note: Some(_), .. }
    ));
}

#[test]
fn external_changes_highlight_and_skip_undo() {
    let t = Instant::now();
    let mut vm = ViewModel::new();
    connected(&mut vm, Some(snapshot(Link::Connected)), Vec::new(), t);
    let mut snap = vm.snapshot().unwrap().clone();
    apply_change(
        snap.state.as_mut().unwrap(),
        None,
        &set(Setting::ActiveDpiStage(3)),
        30000,
    );
    vm.on_event(changed(snap.clone(), Cause::Event, None), t);
    let s = vm.screen(t).unwrap();
    assert!(s.stages.rows[2].active && s.stages.rows[2].meta.highlight);
    assert!(s.stages.rows[1].meta.highlight);
    assert!(!s.stages.rows[0].meta.highlight);
    assert_eq!(vm.undo_depth(), (0, 0));
    let later = t + Duration::from_secs(2);
    assert!(!vm.screen(later).unwrap().stages.rows[2].meta.highlight);

    // Another client's write is external too; our own is not highlighted.
    apply_change(
        snap.state.as_mut().unwrap(),
        None,
        &set(Setting::Ripple(true)),
        30000,
    );
    vm.on_event(changed(snap.clone(), Cause::Write, Some(99)), t);
    assert!(vm.screen(t).unwrap().ripple.meta.highlight);
    apply_change(
        snap.state.as_mut().unwrap(),
        None,
        &set(Setting::AngleSnap(true)),
        30000,
    );
    vm.on_event(changed(snap, Cause::Write, Some(7)), t);
    assert!(!vm.screen(t).unwrap().angle_snap.meta.highlight);
    assert_eq!(vm.undo_depth(), (0, 0));
}

#[test]
fn asleep_is_read_only_with_last_known_values() {
    let t = Instant::now();
    let mut vm = ViewModel::new();
    connected(&mut vm, Some(snapshot(Link::Connected)), Vec::new(), t);
    let mut asleep = snapshot(Link::Asleep);
    asleep.state = None;
    vm.on_event(changed(asleep, Cause::Event, None), t);
    let s = vm.screen(t).unwrap();
    assert!(s.read_only);
    assert_eq!(s.banner, Some(Banner::Asleep));
    assert!(!s.polling.enabled && !s.motion_sync.enabled && !s.stages.can_add);
    assert!(!s.profiles.enabled);
    assert_eq!(s.polling.selected, Some(1));
    assert!(vm.request(set(Setting::PollingRate(4000)), t).is_none());
}

#[test]
fn phases() {
    let t = Instant::now();
    let mut vm = ViewModel::new();
    connected(&mut vm, None, Vec::new(), t);
    assert_eq!(vm.phase(), &Phase::NoDevice);
    assert!(vm.screen(t).is_none());
    vm.on_event(AgentEvent::Unreachable { reason: "x".into() }, t);
    assert!(matches!(vm.phase(), Phase::Unreachable { .. }));
    vm.on_event(
        AgentEvent::Mismatch {
            agent: 2,
            client: 1,
        },
        t,
    );
    assert_eq!(vm.phase(), &Phase::Mismatch);
    connected(&mut vm, Some(snapshot(Link::Disconnected)), Vec::new(), t);
    let s = vm.screen(t).unwrap();
    assert_eq!(s.banner, Some(Banner::Disconnected));
}

#[test]
fn unknown_model_uses_conservative_caps() {
    let t = Instant::now();
    let mut vm = ViewModel::new();
    let mut snap = snapshot(Link::Connected);
    let st = snap.state.as_mut().unwrap();
    st.model = None;
    st.product_id = 0x0ABC;
    connected(&mut vm, Some(snap), Vec::new(), t);
    let s = vm.screen(t).unwrap();
    assert_eq!(s.header.model, "Lamzu device (PID 0x0ABC)");
    assert!(s.header.unknown_model);
    assert!(s.angle_tune.is_none() && s.xy_split.is_none() && s.fps20k.is_none());
    assert_eq!(s.polling.options.len(), 2);
}

#[test]
fn lost_connection_fails_pending_writes() {
    let t = Instant::now();
    let mut vm = ViewModel::new();
    connected(&mut vm, Some(snapshot(Link::Connected)), Vec::new(), t);
    vm.request(set(Setting::MotionSync(true)), t).unwrap();
    assert!(vm.is_busy());
    vm.on_event(AgentEvent::Lost, t);
    assert!(!vm.is_busy());
    assert_eq!(vm.phase(), &Phase::Connecting);
}

#[test]
fn stage_rows_add_remove_limits() {
    let t = Instant::now();
    let mut vm = ViewModel::new();
    connected(&mut vm, Some(snapshot(Link::Connected)), Vec::new(), t);
    let out = vm.request(set(Setting::DpiStageCount(5)), t).unwrap();
    let s = vm.screen(t).unwrap();
    assert_eq!(s.stages.rows.len(), 5);
    assert!(!s.stages.can_add && s.stages.can_remove);
    vm.on_event(ok(&vm, &out), t);
    // Undo restores the old table.
    let undo = vm.undo(t).unwrap();
    assert!(matches!(&undo.change, Change::Setting(Setting::DpiStages(v)) if v.len() == 3));
}

#[test]
fn quick_profile_switches_build_on_the_pending_target() {
    let t = Instant::now();
    let mut vm = ViewModel::new();
    connected(&mut vm, Some(snapshot(Link::Connected)), Vec::new(), t);
    // Two clicks on the profile control before the first is confirmed:
    // 1 -> 2 -> 1, the second built on the pending 2.
    let to2 = vm.request(Change::ActiveProfile(2), t).unwrap();
    assert_eq!(vm.screen(t).unwrap().profiles.active, 2);
    let to1 = vm.request(Change::ActiveProfile(1), t).unwrap();
    assert_eq!(to1.change, Change::ActiveProfile(1));
    assert_eq!(vm.screen(t).unwrap().profiles.active, 1);
    // A click on the pending target itself writes nothing.
    assert!(vm.request(Change::ActiveProfile(1), t).is_none());

    // The agent answers the first switch at once; the new profile's
    // sensor settings follow in its re-read after the radio settles, as
    // our own write (no external-change highlight).
    vm.on_event(ok(&vm, &to2), t);
    assert_eq!(vm.screen(t).unwrap().profiles.active, 1);
    let mut reread = vm.snapshot().unwrap().clone();
    reread.state.as_mut().unwrap().sensor.debounce_ms = 9;
    vm.on_event(changed(reread, Cause::Write, Some(7)), t);
    vm.on_event(ok(&vm, &to1), t);
    let s = vm.screen(t).unwrap();
    assert_eq!(s.profiles.active, 1);
    assert!(!s.read_only && s.banner.is_none());
    assert!(matches!(
        s.profiles.meta.status,
        RowStatus::Confirmed { .. }
    ));
    assert!(!s.debounce.meta.highlight);
    assert!(!vm.is_busy());
}
