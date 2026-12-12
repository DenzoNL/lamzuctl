//! Fixture tests: byte layouts follow PROTOCOL.md and the responses
//! observed on a Maya X 8K (see the `protocol` module docs).

use super::*;
use crate::transport::mock::{MockTransport, response};

const M: u8 = DEVICE_ID_MOUSE;

fn controller(mock: MockTransport) -> DeviceController<MockTransport> {
    DeviceController::with_transport(mock).without_delays()
}

/// Per-profile single-value response: profile echo, value.
fn per_profile(category: u8, opcode: u8, profile: u8, value: u8) -> Vec<u8> {
    response(M, category, opcode, &[profile, value])
}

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
fn sleep_time_big_endian_seconds() {
    for (bytes, expected) in [([0x07, 0x08], Some(1800)), ([0xFF, 0xFF], None)] {
        let mock = MockTransport::new().on(
            (M, CATEGORY_GENERAL, OP_GET_SLEEP_TIME, 1),
            response(
                M,
                CATEGORY_GENERAL,
                OP_GET_SLEEP_TIME,
                &[1, bytes[0], bytes[1]],
            ),
        );
        assert_eq!(controller(mock).get_sleep_time(1).unwrap(), expected);
    }
}

#[test]
fn active_dpi_stage() {
    let mock = MockTransport::new().on(
        (M, CATEGORY_CONFIG, OP_GET_ACTIVE_DPI, 1),
        per_profile(CATEGORY_CONFIG, OP_GET_ACTIVE_DPI, 1, 3),
    );
    assert_eq!(controller(mock).get_active_dpi_stage(1).unwrap(), 3);
}

#[test]
fn dpi_stages() {
    // Profile 1, 3 stages: 400, 800x1600, 30000 (big-endian X then Y).
    let data = [
        1, 3, 0x01, 0x90, 0x01, 0x90, 0x03, 0x20, 0x06, 0x40, 0x75, 0x30, 0x75, 0x30,
    ];
    let mock = MockTransport::new().on(
        (M, CATEGORY_CONFIG, OP_GET_DPI_STAGES, 1),
        response(M, CATEGORY_CONFIG, OP_GET_DPI_STAGES, &data),
    );
    let stages = controller(mock).get_dpi_stages(1, 6).unwrap();
    let pairs: Vec<_> = stages.iter().map(|s| (s.x, s.y)).collect();
    assert_eq!(pairs, [(400, 400), (800, 1600), (30000, 30000)]);
}

#[test]
fn dpi_colors() {
    let data = [
        1, // profile echo
        0xFF, 0, 0, 0, 0, 0xFF, 0, 0xFF, 0, 0xFF, 0, 0xFF, 0xFF, 0xFF, 0, 0xFF, 0xFF, 0xFF,
    ];
    let mock = MockTransport::new().on(
        (M, CATEGORY_LIGHTING, OP_GET_DPI_COLORS, 1),
        response(M, CATEGORY_LIGHTING, OP_GET_DPI_COLORS, &data),
    );
    let colors = controller(mock).get_dpi_colors(1, 6).unwrap();
    assert_eq!(colors.len(), 6);
    let hex: Vec<_> = colors.iter().map(RgbColor::to_hex).collect();
    assert_eq!(
        hex,
        [
            "#FF0000", "#0000FF", "#00FF00", "#FF00FF", "#FFFF00", "#FFFFFF"
        ]
    );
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
fn boolean_settings() {
    let mock = MockTransport::new()
        .on(
            (M, CATEGORY_CONFIG, OP_GET_MOTION_SYNC, 1),
            per_profile(CATEGORY_CONFIG, OP_GET_MOTION_SYNC, 1, 1),
        )
        .on(
            (M, CATEGORY_CONFIG, OP_GET_ANGLE_SNAP, 1),
            per_profile(CATEGORY_CONFIG, OP_GET_ANGLE_SNAP, 1, 0),
        )
        .on(
            (M, CATEGORY_CONFIG, OP_GET_RIPPLE_CONTROL, 1),
            per_profile(CATEGORY_CONFIG, OP_GET_RIPPLE_CONTROL, 1, 1),
        )
        .on(
            (M, CATEGORY_CONFIG, OP_GET_TRACKING_MODE, 1),
            per_profile(CATEGORY_CONFIG, OP_GET_TRACKING_MODE, 1, 1),
        )
        .on(
            (M, CATEGORY_CONFIG, OP_GET_HYPER_MODE, 1),
            per_profile(CATEGORY_CONFIG, OP_GET_HYPER_MODE, 1, 1),
        );
    let c = controller(mock);
    assert!(c.get_motion_sync(1).unwrap());
    assert!(!c.get_angle_snap(1).unwrap());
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
fn battery_charging_then_percent() {
    let mock = MockTransport::new().on(
        (M, CATEGORY_GENERAL, OP_GET_BATTERY, 0),
        response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[1, 87]),
    );
    let b = controller(mock).get_battery().unwrap();
    assert_eq!((b.percentage, b.charging), (87, true));
}

#[test]
fn firmware_versions() {
    let mock = MockTransport::new()
        .on(
            (M, CATEGORY_GENERAL, OP_GET_FIRMWARE_VERSION, 0),
            // Observed on a Maya X 8K mouse: 00 00 00 12 00 1c.
            response(
                M,
                CATEGORY_GENERAL,
                OP_GET_FIRMWARE_VERSION,
                &[0, 0, 0, 0x12, 0, 0x1c],
            ),
        )
        .on(
            (
                DEVICE_ID_DONGLE,
                CATEGORY_GENERAL,
                OP_GET_FIRMWARE_VERSION,
                0,
            ),
            response(
                DEVICE_ID_DONGLE,
                CATEGORY_GENERAL,
                OP_GET_FIRMWARE_VERSION,
                &[1, 2, 3, 4],
            ),
        );
    let c = controller(mock);
    assert_eq!(c.get_firmware_version().unwrap().to_string(), "0.0.0.18");
    assert_eq!(
        c.get_dongle_firmware_version().unwrap().to_string(),
        "1.2.3.4"
    );
}

/// `response` with a different status byte.
fn with_status(mut r: Vec<u8>, status: u8) -> Vec<u8> {
    r[1] = status;
    r
}

#[test]
fn not_ready_status_is_reread_without_resending() {
    // 0xA0 with a matching echo used to be accepted as data; it means
    // "not ready", so the same report is read again until it says 0xA1.
    let good = response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[0, 55]);
    let mock = MockTransport::new()
        .queue(with_status(good.clone(), 0xA0))
        .queue(vec![0; 65])
        .on((M, CATEGORY_GENERAL, OP_GET_BATTERY, 0), good);
    let c = controller(mock);
    assert_eq!(c.get_battery().unwrap().percentage, 55);
    assert_eq!(c.transport().unwrap().sends.get(), 1);
    assert_eq!(c.transport().unwrap().reads.get(), 3);
}

#[test]
fn persistent_a2_with_matching_echo_is_accepted_for_compat() {
    let good = response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[0, 55]);
    let mock = MockTransport::new().on(
        (M, CATEGORY_GENERAL, OP_GET_BATTERY, 0),
        with_status(good, 0xA2),
    );
    let c = controller(mock);
    assert_eq!(c.get_battery().unwrap().percentage, 55);
    assert_eq!(c.transport().unwrap().sends.get(), MAX_SENDS as usize);
    assert_eq!(c.compat_accepts(), 1);
}

#[test]
fn persistent_a2_with_wrong_echo_is_stale() {
    let other = response(M, CATEGORY_CONFIG, OP_GET_POLLING_RATE, &[1, 0x40]);
    let mock = MockTransport::new().on(
        (M, CATEGORY_GENERAL, OP_GET_BATTERY, 0),
        with_status(other, 0xA2),
    );
    let c = controller(mock);
    assert!(matches!(c.get_battery(), Err(Error::StaleResponse { .. })));
    assert_eq!(c.compat_accepts(), 0);
}

#[test]
fn rejected_status_is_resent() {
    let good = response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[0, 55]);
    let mock = MockTransport::new()
        .queue(with_status(good.clone(), 0xA3))
        .on((M, CATEGORY_GENERAL, OP_GET_BATTERY, 0), good);
    let c = controller(mock);
    assert_eq!(c.get_battery().unwrap().percentage, 55);
    assert_eq!(c.transport().unwrap().sends.get(), 2);
}

#[test]
fn never_ready_gives_up() {
    // Unknown command: the mock reads back an all-zero (not ready) buffer.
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
fn active_profile() {
    let mock = MockTransport::new().on(
        (M, CATEGORY_GENERAL, OP_GET_PROFILE, 0),
        response(M, CATEGORY_GENERAL, OP_GET_PROFILE, &[3]),
    );
    assert_eq!(controller(mock).active_profile().unwrap(), 3);
}

/// What the dongle answers while the mouse sleeps: a valid header with
/// all-zero data.
fn asleep(device: u8, category: u8, opcode: u8) -> Vec<u8> {
    response(device, category, opcode, &[])
}

#[test]
fn sleeping_mouse_profile() {
    let mock = MockTransport::new().on(
        (M, CATEGORY_GENERAL, OP_GET_PROFILE, 0),
        asleep(M, CATEGORY_GENERAL, OP_GET_PROFILE),
    );
    let c = controller(mock);
    assert!(matches!(c.active_profile(), Err(Error::MouseAsleep)));
    assert!(!c.is_mouse_responding().unwrap());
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
    assert_eq!(c.transport().unwrap().sends.get(), 5);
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
fn setters_validate_ranges_before_sending() {
    let c = controller(MockTransport::new());
    for result in [
        c.set_profile(0),
        c.set_profile(DEFAULT_PROFILE_COUNT + 1),
        c.set_dpi_stage(1, 0),
        c.set_dpi_stage(1, 6),
        c.set_dpi_stage(9, 1),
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

/// A mock whose mouse is asleep: every mouse query reads all-zero data.
fn sleeping_mouse() -> MockTransport {
    MockTransport::new()
        .on(
            (M, CATEGORY_GENERAL, OP_GET_PROFILE, 0),
            asleep(M, CATEGORY_GENERAL, OP_GET_PROFILE),
        )
        .on(
            (M, CATEGORY_GENERAL, OP_GET_BATTERY, 0),
            asleep(M, CATEGORY_GENERAL, OP_GET_BATTERY),
        )
        .on(
            (M, CATEGORY_GENERAL, OP_GET_FIRMWARE_VERSION, 0),
            asleep(M, CATEGORY_GENERAL, OP_GET_FIRMWARE_VERSION),
        )
        .on(
            (M, CATEGORY_CONFIG, OP_GET_MOTION_SYNC, 1),
            asleep(M, CATEGORY_CONFIG, OP_GET_MOTION_SYNC),
        )
        .on(
            (M, CATEGORY_CONFIG, OP_GET_POLLING_RATE, 1),
            asleep(M, CATEGORY_CONFIG, OP_GET_POLLING_RATE),
        )
}

#[test]
fn every_mouse_getter_reports_asleep() {
    let c = controller(sleeping_mouse());
    assert!(matches!(c.get_battery(), Err(Error::MouseAsleep)));
    assert!(matches!(c.get_firmware_version(), Err(Error::MouseAsleep)));
    assert!(matches!(c.get_motion_sync(1), Err(Error::MouseAsleep)));
    assert!(matches!(c.get_polling_rate(1), Err(Error::MouseAsleep)));
    assert!(matches!(c.get_profile(), Err(Error::MouseAsleep)));
}

#[test]
fn writes_refused_while_asleep() {
    let c = controller(sleeping_mouse());
    assert!(matches!(c.set_dpi_stage(1, 2), Err(Error::MouseAsleep)));
    // Only the profile probe was sent, never the write itself.
    let log = c.transport().unwrap().log.borrow().clone();
    assert!(log.iter().all(|k| k.2 == OP_GET_PROFILE), "{log:?}");
}

#[test]
fn dongle_firmware_is_not_sleep_checked() {
    // The dongle answers for itself; zeros there are just zeros.
    let c = controller(MockTransport::new().on(
        (
            DEVICE_ID_DONGLE,
            CATEGORY_GENERAL,
            OP_GET_FIRMWARE_VERSION,
            0,
        ),
        asleep(DEVICE_ID_DONGLE, CATEGORY_GENERAL, OP_GET_FIRMWARE_VERSION),
    ));
    assert_eq!(
        c.get_dongle_firmware_version().unwrap().to_string(),
        "0.0.0.0"
    );
}

#[test]
fn zero_transient_on_awake_mouse_is_reread() {
    // First battery read is all zero (settling after a write), the profile
    // probe says the mouse is awake, and the re-read has real data.
    let mock = MockTransport::new()
        .queue(asleep(M, CATEGORY_GENERAL, OP_GET_BATTERY))
        .on(
            (M, CATEGORY_GENERAL, OP_GET_PROFILE, 0),
            response(M, CATEGORY_GENERAL, OP_GET_PROFILE, &[1]),
        )
        .on(
            (M, CATEGORY_GENERAL, OP_GET_BATTERY, 0),
            response(M, CATEGORY_GENERAL, OP_GET_BATTERY, &[0, 64]),
        );
    let b = controller(mock).get_battery().unwrap();
    assert_eq!((b.percentage, b.charging), (64, false));
}
