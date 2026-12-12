//! Fixture tests.
//!
//! The golden fixtures are real replies captured read-only from a Maya X
//! with its 8K dongle (373E:001E), mouse awake. Each line gives the bytes
//! of the hidapi buffer from index 1 (the status byte) on; index 0 is the
//! report ID.

use super::*;
use crate::device_db::Connection;
use crate::transport::mock::{Key, MockTransport, response};

const M: u8 = DEVICE_ID_MOUSE;

/// (target, category, opcode, param, hidapi bytes [1..] as hex)
#[rustfmt::skip]
const CAPTURES: &[(u8, u8, u8, u8, &str)] = &[
    // fw mouse: 0.0.0.18, wired PID 0x001C
    (2, 0x00, 0x81, 0, "a1 00 02 06 00 81 00 00 00 12 00 1c 00 00 00 00 00 00 00 00 00 00 00"),
    // fw dongle (target 0)
    (0, 0x00, 0x81, 0, "a1 00 00 10 00 81 00 00 00 12 00 37 b0 00 01 00 00 00 00 00 00 00 00"),
    // battery: not charging, 100 %
    (2, 0x00, 0x83, 0, "a1 00 02 02 00 83 00 64 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    // profile 1
    (2, 0x00, 0x85, 0, "a1 00 02 01 00 85 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    // polling p1: 0x01 = 1000 Hz
    (2, 0x01, 0x80, 1, "a1 00 02 02 01 80 01 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    (2, 0x01, 0x81, 3, DPI_TABLE_P3),
    // active stage p1: 2
    (2, 0x01, 0x82, 1, "a1 00 02 02 01 82 01 02 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    // DPI colors p1
    (2, 0x02, 0x81, 1, "a1 00 02 13 02 81 01 d0 00 67 00 a5 d1 0f b0 00 ff ff ff ca c7 00 00"),
    // LOD p1: 1 mm
    (2, 0x01, 0x88, 1, "a1 00 02 02 01 88 01 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    // debounce p1: 0 ms
    (2, 0x00, 0x88, 1, "a1 00 02 02 00 88 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    // sleep p1: 0x003C = 60 s
    (2, 0x00, 0x87, 1, "a1 00 02 03 00 87 01 00 3c 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    // angle snap / motion sync / ripple / hyper / 20K FPS / angle tune p1: all 0
    (2, 0x01, 0x84, 1, "a1 00 02 02 01 84 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    (2, 0x01, 0x89, 1, "a1 00 02 02 01 89 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    (2, 0x01, 0x8a, 1, "a1 00 02 02 01 8a 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    (2, 0x01, 0x8b, 1, "a1 00 02 02 01 8b 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    (2, 0x01, 0x93, 1, "a1 00 02 02 01 93 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
    (2, 0x01, 0x94, 1, "a1 00 02 02 01 94 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00"),
];

/// DPI table of profile 3, full 64-byte reply (examples/dump.rs): 5 stages
/// 400/800/1600/3200/6400, unused slot 6 and everything after it zero. The
/// length echo 0x16 is 2 + 4 * count, not the 0x0A that was sent.
#[rustfmt::skip]
const DPI_TABLE_P3: &str = concat!(
    "a1 00 02 16 01 81 03 05 01 90 01 90 03 20 03 20 06 40 06 40 0c 80 0c 80 19 00 19 00 ",
    "00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 ",
    "00 00 00 00 00 00 00 00",
);

mod setters;

/// Turn a capture line into a 65-byte hidapi buffer.
fn capture_bytes(hex: &str) -> Vec<u8> {
    let mut bytes = vec![0u8; 65];
    for (i, b) in hex.split_whitespace().enumerate() {
        bytes[1 + i] = u8::from_str_radix(b, 16).unwrap();
    }
    bytes
}

/// A mock that answers like the captured, awake Maya X.
fn maya_x() -> MockTransport {
    CAPTURES
        .iter()
        .fold(MockTransport::new(), |mock, &(t, c, o, p, hex)| {
            mock.on((t, c, o, p), capture_bytes(hex))
        })
}

fn controller(mock: MockTransport) -> DeviceController<MockTransport> {
    DeviceController::with_transport(mock).without_delays()
}

/// Per-profile single-value response: profile echo, value.
fn per_profile(category: u8, opcode: u8, profile: u8, value: u8) -> Vec<u8> {
    response(M, category, opcode, &[profile, value])
}

/// What the dongle answers to a mouse command while the mouse sleeps:
/// status 0xA0, echo intact, zero payload.
fn asleep(key: Key) -> Vec<u8> {
    let mut r = response(key.0, key.1, key.2, &[]);
    r[1] = 0xA0;
    r
}

// ---------------------------------------------------------------------------
// Golden captures
// ---------------------------------------------------------------------------

#[test]
fn golden_firmware() {
    let c = controller(maya_x());
    assert_eq!(c.get_firmware_version().unwrap().to_string(), "0.0.0.18");
    assert_eq!(
        c.get_dongle_firmware_version().unwrap().to_string(),
        "0.0.0.18"
    );
}

#[test]
fn golden_battery_and_profile() {
    let c = controller(maya_x());
    let b = c.get_battery().unwrap();
    assert_eq!((b.percentage, b.charging), (100, false));
    assert_eq!(c.get_profile().unwrap(), 1);
}

#[test]
fn golden_dpi() {
    let c = controller(maya_x());
    assert_eq!(c.get_polling_rate(1).unwrap(), 1000);
    assert_eq!(c.get_active_dpi_stage(1).unwrap(), 2);
    assert_eq!(DPI_TABLE_P3.split_whitespace().count(), 64);
    let table = c.read_dpi_table(3).unwrap();
    assert_eq!((table.count, table.slots[5]), (5, DpiStage { x: 0, y: 0 }));
    let stages = c.get_dpi_stages(3, 6).unwrap();
    let xy: Vec<_> = stages.iter().map(|s| (s.x, s.y)).collect();
    assert_eq!(
        xy,
        [
            (400, 400),
            (800, 800),
            (1600, 1600),
            (3200, 3200),
            (6400, 6400)
        ]
    );
    let colors: Vec<_> = c
        .get_dpi_colors(1, 5)
        .unwrap()
        .iter()
        .map(RgbColor::to_hex)
        .collect();
    assert_eq!(
        colors,
        ["#D00067", "#00A5D1", "#0FB000", "#FFFFFF", "#CAC700"]
    );
}

#[test]
fn golden_sensor_settings() {
    let c = controller(maya_x());
    let s = c.get_sensor_settings(1).unwrap();
    assert!((s.lod_mm - 1.0).abs() < 1e-6);
    assert_eq!(s.debounce_ms, 0);
    assert!(!s.angle_snap && !s.motion_sync && !s.ripple_control && !s.extreme_20k_fps);
    assert_eq!(s.angle_tune, 0);
    assert_eq!(s.performance_mode, PerformanceMode::HighSpeed);
    assert_eq!(c.get_sleep_time(1).unwrap(), Some(60));
}

#[test]
fn golden_awake_mouse_needs_one_read_per_command() {
    let c = controller(maya_x());
    c.get_battery().unwrap();
    c.get_dpi_stages(3, 6).unwrap();
    let t = c.transport().unwrap();
    assert_eq!((t.sends.get(), t.reads.get()), (2, 2));
}

// ---------------------------------------------------------------------------
// Synthetic encodings not covered by the captures
// ---------------------------------------------------------------------------

#[test]
fn polling_rate_all_values() {
    for (raw, hz) in [
        (0x08, 125),
        (0x04, 250),
        (0x02, 500),
        (0x01, 1000),
        (0x10, 1000),
        (0x20, 2000),
        (0x40, 4000),
        (0x80, 8000),
    ] {
        let mock = MockTransport::new().on(
            (M, CATEGORY_CONFIG, OP_GET_POLLING_RATE, 2),
            per_profile(CATEGORY_CONFIG, OP_GET_POLLING_RATE, 2, raw),
        );
        assert_eq!(
            controller(mock).get_polling_rate(2).unwrap(),
            hz,
            "raw {raw:#x}"
        );
    }
}

#[test]
fn lod_encodings() {
    for (raw, mm) in [(1, 1.0), (2, 2.0), (0x87, 0.7), (0x15, 1.5)] {
        let mock = MockTransport::new().on(
            (M, CATEGORY_CONFIG, OP_GET_LOD, 1),
            per_profile(CATEGORY_CONFIG, OP_GET_LOD, 1, raw),
        );
        let lod = controller(mock).get_lod(1).unwrap();
        assert!((lod - mm).abs() < 1e-6, "raw {raw:#x} -> {lod}");
    }
}

#[test]
fn debounce_and_lod_share_an_opcode() {
    // Both use opcode 0x88; only the category tells them apart.
    let mock = MockTransport::new()
        .on(
            (M, CATEGORY_GENERAL, OP_GET_DEBOUNCE, 1),
            per_profile(CATEGORY_GENERAL, OP_GET_DEBOUNCE, 1, 4),
        )
        .on(
            (M, CATEGORY_CONFIG, OP_GET_LOD, 1),
            per_profile(CATEGORY_CONFIG, OP_GET_LOD, 1, 2),
        );
    let c = controller(mock);
    assert_eq!(c.get_debounce_time(1).unwrap(), 4);
    assert!((c.get_lod(1).unwrap() - 2.0).abs() < 1e-6);
}

#[test]
fn boolean_settings_on() {
    let mock = [
        OP_GET_MOTION_SYNC,
        OP_GET_ANGLE_SNAP,
        OP_GET_RIPPLE_CONTROL,
        OP_GET_TRACKING_MODE,
        OP_GET_HYPER_MODE,
    ]
    .into_iter()
    .fold(MockTransport::new(), |m, op| {
        m.on(
            (M, CATEGORY_CONFIG, op, 1),
            per_profile(CATEGORY_CONFIG, op, 1, 1),
        )
    });
    let c = controller(mock);
    assert!(c.get_motion_sync(1).unwrap());
    assert!(c.get_angle_snap(1).unwrap());
    assert!(c.get_ripple_control(1).unwrap());
    assert!(c.get_extreme_20k_fps(1).unwrap());
    assert_eq!(
        c.get_performance_mode(1).unwrap(),
        PerformanceMode::Competition
    );
}

#[test]
fn angle_tune_is_signed() {
    for (raw, deg) in [(0u8, 0i8), (15, 15), (0xF6, -10)] {
        let mock = MockTransport::new().on(
            (M, CATEGORY_CONFIG, OP_GET_ANGLE_TUNE, 1),
            per_profile(CATEGORY_CONFIG, OP_GET_ANGLE_TUNE, 1, raw),
        );
        assert_eq!(controller(mock).get_angle_tune(1).unwrap(), deg);
    }
}

#[test]
fn sleep_time_disabled_sentinel() {
    let mock = MockTransport::new().on(
        (M, CATEGORY_GENERAL, OP_GET_SLEEP_TIME, 1),
        response(M, CATEGORY_GENERAL, OP_GET_SLEEP_TIME, &[1, 0xFF, 0xFF]),
    );
    assert_eq!(controller(mock).get_sleep_time(1).unwrap(), None);
}

#[test]
fn charging_battery() {
    let mock = MockTransport::new().on(
        (M, CATEGORY_GENERAL, OP_GET_BATTERY, 0),
        response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[1, 87]),
    );
    let b = controller(mock).get_battery().unwrap();
    assert_eq!((b.percentage, b.charging), (87, true));
}

// ---------------------------------------------------------------------------
// Status byte handling and sleep detection
// ---------------------------------------------------------------------------

/// `r` with a different status byte.
fn with_status(mut r: Vec<u8>, status: u8) -> Vec<u8> {
    r[1] = status;
    r
}

const BATTERY: Key = (M, CATEGORY_GENERAL, OP_GET_BATTERY, 0);

#[test]
fn not_ready_status_is_reread_without_resending() {
    let good = response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[0, 55]);
    let mock = MockTransport::new()
        .queue(with_status(good.clone(), 0xA0))
        .queue(vec![0; 65])
        .on(BATTERY, good);
    let c = controller(mock);
    assert_eq!(c.get_battery().unwrap().percentage, 55);
    assert_eq!(c.transport().unwrap().sends.get(), 1);
    assert_eq!(c.transport().unwrap().reads.get(), 3);
}

#[test]
fn sleeping_mouse_is_detected_after_rereads_without_resending() {
    let c = controller(MockTransport::new().on(BATTERY, asleep(BATTERY)));
    assert!(matches!(c.get_battery(), Err(Error::MouseAsleep)));
    let t = c.transport().unwrap();
    assert_eq!(t.sends.get(), 1);
    assert_eq!(t.reads.get(), (NOT_READY_REREADS + 1) as usize);
}

#[test]
fn every_mouse_getter_reports_asleep() {
    let keys = [
        (M, CATEGORY_GENERAL, OP_GET_PROFILE, 0),
        BATTERY,
        (M, CATEGORY_GENERAL, OP_GET_FIRMWARE_VERSION, 0),
        (M, CATEGORY_CONFIG, OP_GET_MOTION_SYNC, 1),
        (M, CATEGORY_CONFIG, OP_GET_POLLING_RATE, 1),
        (M, CATEGORY_CONFIG, OP_GET_DPI_STAGES, 1),
    ];
    let mock = keys
        .into_iter()
        .fold(MockTransport::new(), |m, k| m.on(k, asleep(k)));
    let c = controller(mock);
    assert!(matches!(c.get_profile(), Err(Error::MouseAsleep)));
    assert!(!c.is_mouse_responding().unwrap());
    assert!(matches!(c.get_battery(), Err(Error::MouseAsleep)));
    assert!(matches!(c.get_firmware_version(), Err(Error::MouseAsleep)));
    assert!(matches!(c.get_motion_sync(1), Err(Error::MouseAsleep)));
    assert!(matches!(c.get_polling_rate(1), Err(Error::MouseAsleep)));
    assert!(matches!(c.set_dpi_stage(1, 2), Err(Error::MouseAsleep)));
}

#[test]
fn dongle_answers_while_mouse_sleeps() {
    // Dongle commands still get 0xA1 while the mouse sleeps.
    let mock = maya_x().on(BATTERY, asleep(BATTERY));
    let c = controller(mock);
    assert!(matches!(c.get_battery(), Err(Error::MouseAsleep)));
    assert_eq!(
        c.get_dongle_firmware_version().unwrap().to_string(),
        "0.0.0.18"
    );
}

#[test]
fn profile_zero_is_asleep() {
    let mock = MockTransport::new().on(
        (M, CATEGORY_GENERAL, OP_GET_PROFILE, 0),
        response(M, CATEGORY_GENERAL, OP_GET_PROFILE, &[0]),
    );
    assert!(matches!(
        controller(mock).get_profile(),
        Err(Error::MouseAsleep)
    ));
}

#[test]
fn rejected_status_is_resent() {
    let good = response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[0, 55]);
    let mock = MockTransport::new()
        .queue(with_status(good.clone(), 0xA3))
        .on(BATTERY, good);
    let c = controller(mock);
    assert_eq!(c.get_battery().unwrap().percentage, 55);
    assert_eq!(c.transport().unwrap().sends.get(), 2);
}

#[test]
fn persistent_rejection_is_stale() {
    let good = response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[0, 55]);
    let c = controller(MockTransport::new().on(BATTERY, with_status(good, 0xA2)));
    assert!(matches!(c.get_battery(), Err(Error::StaleResponse { .. })));
    assert_eq!(c.transport().unwrap().sends.get(), MAX_SENDS as usize);
}

#[test]
fn stale_responses_exhaust_retries() {
    // The device keeps answering with the previous command's response.
    let stale = response(M, CATEGORY_CONFIG, OP_GET_POLLING_RATE, &[1, 0x40]);
    let mock = MockTransport::new().on((M, CATEGORY_CONFIG, OP_GET_LOD, 1), stale);
    let c = controller(mock);
    let err = c.get_lod(1).unwrap_err();
    assert!(
        matches!(
            err,
            Error::StaleResponse {
                expected_category: CATEGORY_CONFIG,
                expected_opcode: OP_GET_LOD,
            }
        ),
        "{err:?}"
    );
    assert_eq!(c.transport().unwrap().sends.get(), MAX_SENDS as usize);
}

#[test]
fn stale_then_valid_response_is_retried() {
    let mock = MockTransport::new()
        .queue(vec![0; 65]) // not ready: re-read, no resend
        .queue(response(
            M,
            CATEGORY_CONFIG,
            OP_GET_POLLING_RATE,
            &[1, 0x40],
        )) // finished reply to another command: resend
        .on(
            (M, CATEGORY_CONFIG, OP_GET_ACTIVE_DPI, 1),
            per_profile(CATEGORY_CONFIG, OP_GET_ACTIVE_DPI, 1, 2),
        );
    let c = controller(mock);
    assert_eq!(c.get_active_dpi_stage(1).unwrap(), 2);
    assert_eq!(c.transport().unwrap().sends.get(), 2);
}

#[test]
fn never_ready_gives_up() {
    // Unknown command: the mock reads back an all-zero (not ready) buffer,
    // which is not the 0xA0 "asleep" reply, so resend and finally give up.
    let c = controller(MockTransport::new());
    assert!(matches!(c.get_battery(), Err(Error::StaleResponse { .. })));
    let t = c.transport().unwrap();
    assert_eq!(t.sends.get(), MAX_SENDS as usize);
    assert_eq!(
        t.reads.get(),
        (MAX_SENDS * (NOT_READY_REREADS + 1)) as usize
    );
}

#[test]
fn blocked_commands_never_reach_the_device() {
    let c = controller(MockTransport::new());
    let factory_reset = build_command(M, 2, CATEGORY_GENERAL, 0x00, &[0xC0, 1]);
    assert!(matches!(
        c.send_and_receive(&factory_reset),
        Err(Error::Unsupported(_))
    ));
    assert_eq!(c.transport().unwrap().sends.get(), 0);
}

#[test]
fn setters_validate_ranges_before_sending() {
    let c = controller(MockTransport::new());
    for result in [
        c.set_profile(0),
        c.set_profile(DEFAULT_PROFILE_COUNT + 1),
        c.set_dpi_stage(1, 0).map(drop),
        c.set_dpi_stage(1, 6).map(drop),
        c.set_dpi_stage(9, 1).map(drop),
    ] {
        assert!(matches!(result, Err(Error::InvalidArgument(_))));
    }
    assert_eq!(c.transport().unwrap().sends.get(), 0);
}

#[test]
fn not_connected() {
    let c = DeviceController::new().unwrap();
    assert!(matches!(c.get_battery(), Err(Error::Disconnected)));
}

// ---------------------------------------------------------------------------
// DeviceState snapshot
// ---------------------------------------------------------------------------

/// The captured Maya X, extended to answer for all three profiles.
fn maya_x_all_profiles() -> MockTransport {
    let mut mock = maya_x().on(
        (M, CATEGORY_CONFIG, OP_GET_XY_SPLIT, 1),
        per_profile(CATEGORY_CONFIG, OP_GET_XY_SPLIT, 1, 0),
    );
    for p in 1..=DEFAULT_PROFILE_COUNT {
        let stages = [p, 2, 0x01, 0x90, 0x01, 0x90, 0x03, 0x20, 0x03, 0x20];
        mock = mock
            .on(
                (M, CATEGORY_CONFIG, OP_GET_POLLING_RATE, p),
                per_profile(CATEGORY_CONFIG, OP_GET_POLLING_RATE, p, 0x80),
            )
            .on(
                (M, CATEGORY_CONFIG, OP_GET_ACTIVE_DPI, p),
                per_profile(CATEGORY_CONFIG, OP_GET_ACTIVE_DPI, p, p.min(2)),
            )
            .on(
                (M, CATEGORY_CONFIG, OP_GET_DPI_STAGES, p),
                response(M, CATEGORY_CONFIG, OP_GET_DPI_STAGES, &stages),
            )
            .on(
                (M, CATEGORY_LIGHTING, OP_GET_DPI_COLORS, p),
                response(
                    M,
                    CATEGORY_LIGHTING,
                    OP_GET_DPI_COLORS,
                    &[p, 0xFF, 0, 0, 0, 0, 0xFF],
                ),
            );
    }
    mock
}

#[test]
fn read_state_snapshot() {
    let c = controller(maya_x_all_profiles()).with_usb_ids(0x373E, 0x001E);
    let state = c.read_state().unwrap();

    assert_eq!(state.model.as_deref(), Some("Maya X"));
    assert_eq!(state.connection, Some(Connection::Dongle8K));
    assert_eq!(state.active_profile, 1);
    assert_eq!(state.active_dpi_stage, 1);
    assert_eq!(state.profiles.len(), usize::from(DEFAULT_PROFILE_COUNT));
    let active = state.active().unwrap();
    assert_eq!(active.polling_rate, 8000);
    assert_eq!(active.dpi_stages.len(), 2);
    assert_eq!(active.dpi_colors.len(), 2);
    assert_eq!(state.sleep_time_s, Some(60));
    assert_eq!(state.battery.percentage, 100);
    assert_eq!(state.firmware.to_string(), "0.0.0.18");
    assert_eq!(state.dongle_firmware.unwrap().to_string(), "0.0.0.18");

    // One round trip per value: profile, 4 per profile, 8 sensor settings,
    // X/Y split, sleep, battery, mouse and dongle firmware.
    let expected = 1 + 4 * usize::from(DEFAULT_PROFILE_COUNT) + 8 + 1 + 1 + 1 + 2;
    assert_eq!(c.transport().unwrap().sends.get(), expected);
}

#[test]
fn read_state_wired_skips_dongle_firmware() {
    let c = controller(maya_x_all_profiles()).with_usb_ids(0x373E, 0x001C);
    let state = c.read_state().unwrap();
    assert_eq!(state.connection, Some(Connection::Wired));
    assert_eq!(state.dongle_firmware, None);
}

#[test]
fn read_state_asleep() {
    let key = (M, CATEGORY_GENERAL, OP_GET_PROFILE, 0);
    let c = controller(maya_x_all_profiles().on(key, asleep(key)));
    assert!(matches!(c.read_state(), Err(Error::MouseAsleep)));
}

#[cfg(feature = "serde")]
#[test]
fn device_state_is_serde() {
    fn assert_serde<T: serde::Serialize + for<'de> serde::Deserialize<'de>>() {}
    assert_serde::<crate::DeviceState>();
}

// ---------------------------------------------------------------------------
// Settling after a profile switch (PROTOCOL.md §3.3, §6.2)
// ---------------------------------------------------------------------------

const PROFILE: Key = (M, CATEGORY_GENERAL, OP_GET_PROFILE, 0);

/// Reads of 0xA0 that fit in `ms` at the 15 ms re-read interval.
fn a0_reads(ms: u64) -> usize {
    (ms / REREAD_INTERVAL.as_millis() as u64) as usize
}

/// Queue `n` copies of `reply`.
fn queue_n(mut mock: MockTransport, n: usize, reply: &[u8]) -> MockTransport {
    for _ in 0..n {
        mock = mock.queue(reply.to_vec());
    }
    mock
}

/// A mock whose first read answers the set-profile write to `profile`,
/// then `a0` reads of 0xA0 (the radio re-linking), then `reads_back` for
/// every profile read.
fn relinking(profile: u8, a0: usize, reads_back: u8) -> MockTransport {
    let mock =
        MockTransport::new().queue(response(M, CATEGORY_GENERAL, OP_SET_PROFILE, &[profile]));
    queue_n(mock, a0, &asleep(PROFILE)).on(
        PROFILE,
        response(M, CATEGORY_GENERAL, OP_GET_PROFILE, &[reads_back]),
    )
}

#[test]
fn profile_switch_rides_out_a_second_of_a0() {
    // ~1 s of 0xA0 is well past the ~450 ms "asleep" rule.
    let a0 = a0_reads(1000);
    assert!(a0 > NOT_READY_REREADS as usize);
    let c = controller(relinking(2, a0, 2));
    assert_eq!(c.set_active_profile(2).unwrap(), 2);
    let t = c.transport().unwrap();
    // One write, one read-back command: no resends.
    assert_eq!(t.sends.get(), 2);
    assert_eq!(t.reads.get(), 1 + a0 + 1);
    // Still inside the window afterwards.
    assert!(c.is_settling());
}

#[test]
fn profile_switch_a0_past_the_deadline_is_asleep() {
    let c = controller(
        MockTransport::new()
            .queue(response(M, CATEGORY_GENERAL, OP_SET_PROFILE, &[2]))
            .on(PROFILE, asleep(PROFILE)),
    );
    assert!(matches!(c.set_active_profile(2), Err(Error::MouseAsleep)));
    assert!(!c.is_settling());
    // It kept re-reading for the whole window, not just ~450 ms.
    let reads = c.transport().unwrap().reads.get();
    let window = PROFILE_SWITCH_SETTLE.as_millis() as u64;
    assert!(reads >= a0_reads(window - 100), "{reads} reads");
}

#[test]
fn profile_switch_that_does_not_apply_fails_after_the_window() {
    let c = controller(relinking(2, 0, 1));
    assert!(matches!(
        c.set_active_profile(2),
        Err(Error::WriteNotApplied { .. })
    ));
}

#[test]
fn other_commands_in_the_window_get_the_same_grace() {
    // Switch (10 reads of 0xA0), then a battery read while the radio
    // re-links again for ~700 ms.
    let mock = relinking(3, 10, 3).queue(response(M, CATEGORY_GENERAL, OP_GET_PROFILE, &[3]));
    let mock = queue_n(mock, a0_reads(700), &asleep(BATTERY)).on(
        BATTERY,
        response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[0, 80]),
    );
    let c = controller(mock);
    c.set_active_profile(3).unwrap();
    assert_eq!(c.get_battery().unwrap().percentage, 80);
}

#[test]
fn link_up_settle_window_gives_grace() {
    let mock = queue_n(MockTransport::new(), a0_reads(600), &asleep(BATTERY)).on(
        BATTERY,
        response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[0, 64]),
    );
    let c = controller(mock);
    // What lamzud's event thread does on `04 06 01`.
    c.settle_handle().extend(crate::settle::LINK_UP_SETTLE);
    assert_eq!(c.get_battery().unwrap().percentage, 64);
}

#[test]
fn without_a_window_a0_is_still_asleep_at_450_ms() {
    let mock = queue_n(MockTransport::new(), a0_reads(600), &asleep(BATTERY)).on(
        BATTERY,
        response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[0, 64]),
    );
    let c = controller(mock);
    assert!(matches!(c.get_battery(), Err(Error::MouseAsleep)));
}
