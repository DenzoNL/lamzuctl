//! Setters: exact request bytes (PROTOCOL.md §7-§10), read-back handling,
//! validation and dependency rules.

use super::*;
use crate::rules;
use crate::transport::mock::Writes;

const P: u8 = 3;

/// A 65-byte request buffer from its leading bytes (hidapi indices, report
/// ID at [0]).
fn req(head: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; 65];
    b[..head.len()].copy_from_slice(head);
    b
}

/// Profile 3 of an awake Maya X. Starts with: 1000 Hz, LOD 1 mm, debounce
/// 0, all toggles off, High-Speed, sleep 60 s, X/Y split off, five stages
/// 400..6400 (captured), active stage 2, five colours.
fn device(writes: Writes) -> MockTransport {
    let mut mock = MockTransport::new().writes(writes);
    for (cat, op, value) in [
        (CATEGORY_CONFIG, OP_GET_POLLING_RATE, 0x01),
        (CATEGORY_CONFIG, OP_GET_LOD, 0x01),
        (CATEGORY_GENERAL, OP_GET_DEBOUNCE, 0),
        (CATEGORY_CONFIG, OP_GET_MOTION_SYNC, 0),
        (CATEGORY_CONFIG, OP_GET_ANGLE_SNAP, 0),
        (CATEGORY_CONFIG, OP_GET_RIPPLE_CONTROL, 0),
        (CATEGORY_CONFIG, OP_GET_HYPER_MODE, 0),
        (CATEGORY_CONFIG, OP_GET_TRACKING_MODE, 0),
        (CATEGORY_CONFIG, OP_GET_ANGLE_TUNE, 0),
        (CATEGORY_CONFIG, OP_GET_XY_SPLIT, 0),
        (CATEGORY_CONFIG, OP_GET_ACTIVE_DPI, 2),
    ] {
        mock = mock.on((M, cat, op, P), per_profile(cat, op, P, value));
    }
    mock.on(
        (M, CATEGORY_GENERAL, OP_GET_SLEEP_TIME, P),
        response(M, CATEGORY_GENERAL, OP_GET_SLEEP_TIME, &[P, 0x00, 0x3C]),
    )
    .on(
        (M, CATEGORY_CONFIG, OP_GET_DPI_STAGES, P),
        capture_bytes(DPI_TABLE_P3),
    )
    .on(
        (M, CATEGORY_LIGHTING, OP_GET_DPI_COLORS, P),
        response(
            M,
            CATEGORY_LIGHTING,
            OP_GET_DPI_COLORS,
            &[
                P, 0xFF, 0, 0, 0, 0, 0xFF, 0, 0xFF, 0, 0xFF, 0, 0xFF, 0xFF, 0xFF, 0,
            ],
        ),
    )
}

fn maya_x_8k(mock: MockTransport) -> DeviceController<MockTransport> {
    controller(mock).with_usb_ids(0x373E, 0x001E)
}

fn writes_of(c: &DeviceController<MockTransport>) -> Vec<Vec<u8>> {
    c.transport().unwrap().sent_writes()
}

fn stage(x: u16, y: u16) -> DpiStage {
    DpiStage { x, y }
}

/// Stage table write: [4] = 0x1A, [7] profile, [8] count, then
/// X_hi X_lo Y_hi Y_lo per stage, rest zero.
fn table_write(stages: &[(u16, u16)]) -> Vec<u8> {
    let mut head = vec![0, 0, 0, 2, 0x1A, 1, 0x01, P, stages.len() as u8];
    for &(x, y) in stages {
        head.extend(x.to_be_bytes());
        head.extend(y.to_be_bytes());
    }
    req(&head)
}

const STAGES_P3: [(u16, u16); 5] = [
    (400, 400),
    (800, 800),
    (1600, 1600),
    (3200, 3200),
    (6400, 6400),
];

#[test]
fn polling_rate() {
    let c = maya_x_8k(device(Writes::Store));
    assert_eq!(c.set_polling_rate(P, 8000).unwrap(), 8000);
    assert_eq!(c.set_polling_rate(P, 2000).unwrap(), 2000);
    assert_eq!(
        writes_of(&c),
        [
            req(&[0, 0, 0, 2, 2, 1, 0x00, P, 0x80]),
            req(&[0, 0, 0, 2, 2, 1, 0x00, P, 0x20])
        ]
    );
}

#[test]
fn lod() {
    let c = maya_x_8k(device(Writes::Store));
    assert!((c.set_lod(P, 0.7).unwrap() - 0.7).abs() < 1e-6);
    assert!((c.set_lod(P, 2.0).unwrap() - 2.0).abs() < 1e-6);
    assert_eq!(
        writes_of(&c),
        [
            req(&[0, 0, 0, 2, 2, 1, 0x08, P, 0x87]),
            req(&[0, 0, 0, 2, 2, 1, 0x08, P, 0x02])
        ]
    );
}

#[test]
fn debounce() {
    let c = maya_x_8k(device(Writes::Store));
    assert_eq!(c.set_debounce_time(P, 4).unwrap(), 4);
    // Category 0x00, unlike LOD on the same opcode.
    assert_eq!(writes_of(&c), [req(&[0, 0, 0, 2, 2, 0, 0x08, P, 4])]);
}

#[test]
fn sensor_toggles() {
    let c = maya_x_8k(device(Writes::Store));
    assert!(c.set_motion_sync(P, true).unwrap());
    assert!(c.set_angle_snap(P, true).unwrap());
    assert!(c.set_ripple_control(P, true).unwrap());
    assert!(!c.set_ripple_control(P, false).unwrap());
    assert_eq!(
        writes_of(&c),
        [
            req(&[0, 0, 0, 2, 2, 1, 0x09, P, 1]),
            req(&[0, 0, 0, 2, 2, 1, 0x04, P, 1]),
            req(&[0, 0, 0, 2, 2, 1, 0x0A, P, 1]),
            req(&[0, 0, 0, 2, 2, 1, 0x0A, P, 0]),
        ]
    );
}

#[test]
fn angle_tune_is_twos_complement() {
    let c = maya_x_8k(device(Writes::Store));
    assert_eq!(c.set_angle_tune(P, -10).unwrap(), -10);
    assert_eq!(c.set_angle_tune(P, 30).unwrap(), 30);
    assert_eq!(
        writes_of(&c),
        [
            req(&[0, 0, 0, 2, 2, 1, 0x14, P, 0xF6]),
            req(&[0, 0, 0, 2, 2, 1, 0x14, P, 0x1E])
        ]
    );
}

#[test]
fn sleep_time_is_u16_be_seconds() {
    let c = maya_x_8k(device(Writes::Store));
    assert_eq!(c.set_sleep_time(P, 1800).unwrap(), 1800);
    assert_eq!(
        writes_of(&c),
        [req(&[0, 0, 0, 2, 3, 0, 0x07, P, 0x07, 0x08])]
    );
}

#[test]
fn high_speed_also_turns_20k_fps_off_after_the_mode() {
    let c = maya_x_8k(device(Writes::Store));
    assert_eq!(
        c.set_performance_mode(P, PerformanceMode::Competition)
            .unwrap(),
        PerformanceMode::Competition
    );
    assert!(c.set_extreme_20k_fps(P, true).unwrap());
    assert_eq!(
        c.set_performance_mode(P, PerformanceMode::HighSpeed)
            .unwrap(),
        PerformanceMode::HighSpeed
    );
    assert!(!c.get_extreme_20k_fps(P).unwrap());
    assert_eq!(
        writes_of(&c),
        [
            req(&[0, 0, 0, 2, 2, 1, 0x0B, P, 1]),
            req(&[0, 0, 0, 2, 2, 1, 0x13, P, 1]),
            req(&[0, 0, 0, 2, 2, 1, 0x0B, P, 0]),
            req(&[0, 0, 0, 2, 2, 1, 0x13, P, 0]),
        ]
    );
}

#[test]
fn fps_20k_needs_competition() {
    let c = maya_x_8k(device(Writes::Store));
    let err = c.set_extreme_20k_fps(P, true).unwrap_err();
    assert!(
        matches!(err, Error::Blocked(r) if r == rules::RULE_20K_FPS_NEEDS_COMPETITION),
        "{err:?}"
    );
    assert!(writes_of(&c).is_empty());
    // Turning it off is always allowed.
    assert!(!c.set_extreme_20k_fps(P, false).unwrap());
    assert_eq!(writes_of(&c), [req(&[0, 0, 0, 2, 2, 1, 0x13, P, 0])]);
}

#[test]
fn dpi_stage_table_shrink_clamps_active_stage_first() {
    let mock = device(Writes::Store).on(
        (M, CATEGORY_CONFIG, OP_GET_ACTIVE_DPI, P),
        per_profile(CATEGORY_CONFIG, OP_GET_ACTIVE_DPI, P, 5),
    );
    let c = maya_x_8k(mock);
    let stages = [stage(400, 400), stage(800, 800), stage(1600, 1600)];
    assert_eq!(c.set_dpi_stages(P, &stages).unwrap(), stages);
    assert_eq!(
        writes_of(&c),
        [
            req(&[0, 0, 0, 2, 2, 1, 0x02, P, 3]),
            table_write(&[(400, 400), (800, 800), (1600, 1600)]),
        ]
    );
    assert_eq!(c.get_active_dpi_stage(P).unwrap(), 3);
}

#[test]
fn dpi_stage_table_shrink_keeps_a_lower_active_stage() {
    let c = maya_x_8k(device(Writes::Store));
    c.set_dpi_stages(P, &[stage(400, 400), stage(800, 800)])
        .unwrap();
    // Active stage 2 fits: only the table is written.
    assert_eq!(writes_of(&c), [table_write(&[(400, 400), (800, 800)])]);
}

#[test]
fn dpi_stage_value_is_read_modify_write() {
    let c = maya_x_8k(device(Writes::Store));
    let stages = c.set_dpi_stage_value(P, 3, stage(1750, 1750)).unwrap();
    assert_eq!(stages[2], stage(1750, 1750));
    let mut expected = STAGES_P3;
    expected[2] = (1750, 1750);
    assert_eq!(writes_of(&c), [table_write(&expected)]);
}

#[test]
fn dpi_stage_count_grow_fills_defaults() {
    let c = maya_x_8k(device(Writes::Store));
    c.set_dpi_stages(P, &[stage(500, 500), stage(900, 900)])
        .unwrap();
    // The stored table has zeroed slots; growing fills in the defaults.
    let stages = c.set_dpi_stage_count(P, 4).unwrap();
    assert_eq!(
        stages,
        [
            stage(500, 500),
            stage(900, 900),
            stage(1600, 1600),
            stage(3200, 3200)
        ]
    );
    assert_eq!(
        writes_of(&c)[1],
        table_write(&[(500, 500), (900, 900), (1600, 1600), (3200, 3200)])
    );
}

#[test]
fn dpi_stage_count_grow_keeps_leftover_slots() {
    // Count 2, but slot 3 still holds 2000 from before.
    let table = response(
        M,
        CATEGORY_CONFIG,
        OP_GET_DPI_STAGES,
        &[
            P, 2, 0x01, 0x90, 0x01, 0x90, 0x03, 0x20, 0x03, 0x20, 0x07, 0xD0, 0x07, 0xD0,
        ],
    );
    let c = maya_x_8k(device(Writes::Store).on((M, CATEGORY_CONFIG, OP_GET_DPI_STAGES, P), table));
    let stages = c.set_dpi_stage_count(P, 3).unwrap();
    assert_eq!(stages[2], stage(2000, 2000));
}

#[test]
fn active_dpi_stage() {
    let c = maya_x_8k(device(Writes::Store));
    assert_eq!(c.set_dpi_stage(P, 4).unwrap(), 4);
    assert_eq!(writes_of(&c), [req(&[0, 0, 0, 2, 2, 1, 0x02, P, 4])]);
    // Beyond the stage count: refused before sending.
    c.set_dpi_stages(P, &[stage(400, 400), stage(800, 800), stage(1600, 1600)])
        .unwrap();
    let before = writes_of(&c).len();
    assert!(matches!(
        c.set_dpi_stage(P, 4),
        Err(Error::InvalidArgument(_))
    ));
    assert_eq!(writes_of(&c).len(), before);
}

#[test]
fn xy_split_off_rewrites_y_as_x() {
    let c = maya_x_8k(device(Writes::Store));
    assert!(c.set_xy_split(P, true).unwrap());
    c.set_dpi_stage_value(P, 2, stage(800, 1200)).unwrap();
    assert!(!c.set_xy_split(P, false).unwrap());
    let writes = writes_of(&c);
    assert_eq!(writes.len(), 4);
    assert_eq!(writes[0], req(&[0, 0, 0, 2, 2, 1, 0x0D, P, 1]));
    assert_eq!(writes[2], req(&[0, 0, 0, 2, 2, 1, 0x0D, P, 0]));
    assert_eq!(writes[3], table_write(&STAGES_P3));
}

#[test]
fn xy_split_off_without_split_stages_writes_only_the_flag() {
    let c = maya_x_8k(device(Writes::Store));
    assert!(!c.set_xy_split(P, false).unwrap());
    assert_eq!(writes_of(&c), [req(&[0, 0, 0, 2, 2, 1, 0x0D, P, 0])]);
}

#[test]
fn dpi_color_is_read_modify_write() {
    let c = maya_x_8k(device(Writes::Store));
    let colors = c
        .set_dpi_color(P, 2, RgbColor::new(0x12, 0x34, 0x56))
        .unwrap();
    assert_eq!(colors.len(), 5);
    assert_eq!(colors[1], RgbColor::new(0x12, 0x34, 0x56));
    #[rustfmt::skip]
    let expected = req(&[
        0, 0, 0, 2, 0x13, 2, 0x01, P,
        0xFF, 0, 0,
        0x12, 0x34, 0x56,
        0, 0xFF, 0,
        0xFF, 0, 0xFF,
        0xFF, 0xFF, 0,
    ]);
    assert_eq!(writes_of(&c), [expected]);
}

#[test]
fn ignored_write_is_reported() {
    let c = maya_x_8k(device(Writes::Ignore));
    let err = c.set_polling_rate(P, 4000).unwrap_err();
    assert!(
        matches!(
            &err,
            Error::WriteNotApplied { setting: "polling rate", expected, actual }
                if expected == "4000" && actual == "1000"
        ),
        "{err:?}"
    );
    assert!(matches!(
        c.set_dpi_stage_value(P, 1, stage(450, 450)),
        Err(Error::WriteNotApplied { .. })
    ));
    // Writing the value the device already has is fine.
    assert!(!c.set_extreme_20k_fps(P, false).unwrap());
}

#[test]
fn write_to_sleeping_mouse_is_asleep() {
    let key = (M, CATEGORY_CONFIG, OP_SET_POLLING_RATE, P);
    let c = maya_x_8k(device(Writes::Canned).on(key, asleep(key)));
    assert!(matches!(
        c.set_polling_rate(P, 4000),
        Err(Error::MouseAsleep)
    ));
}

#[test]
fn invalid_values_are_refused_before_sending() {
    let c = maya_x_8k(device(Writes::Store));
    let results = [
        c.set_polling_rate(P, 3000).map(drop),
        // 125 Hz is not offered on the 8K dongle.
        c.set_polling_rate(P, 125).map(drop),
        // PAW3955-only LOD on a Maya X.
        c.set_lod(P, 1.5).map(drop),
        c.set_lod(P, 0.0).map(drop),
        c.set_debounce_time(P, 16).map(drop),
        c.set_angle_tune(P, 31).map(drop),
        c.set_angle_tune(P, -31).map(drop),
        c.set_sleep_time(P, 45).map(drop),
        c.set_sleep_time(P, 900).map(drop),
        c.set_dpi_stages(P, &[]).map(drop),
        c.set_dpi_stages(P, &[stage(400, 400); 6]).map(drop),
        c.set_dpi_stages(P, &[stage(0, 0)]).map(drop),
        c.set_dpi_stages(P, &[stage(425, 425)]).map(drop),
        c.set_dpi_stages(P, &[stage(30050, 30050)]).map(drop),
        // X != Y while X/Y split is off.
        c.set_dpi_stages(P, &[stage(400, 800)]).map(drop),
        c.set_dpi_stage_count(P, 0).map(drop),
        c.set_dpi_stage_count(P, 6).map(drop),
        c.set_dpi_stage_value(P, 6, stage(400, 400)).map(drop),
        c.set_dpi_colors(P, &[]).map(drop),
        c.set_dpi_color(P, 0, RgbColor::default()).map(drop),
        c.set_polling_rate(0, 1000).map(drop),
        c.set_motion_sync(4, true).map(drop),
    ];
    for (i, r) in results.iter().enumerate() {
        assert!(matches!(r, Err(Error::InvalidArgument(_))), "#{i}: {r:?}");
    }
    assert!(writes_of(&c).is_empty());
}

#[test]
fn wired_maya_x_offers_125_hz_but_not_8k() {
    let c = controller(device(Writes::Store)).with_usb_ids(0x373E, 0x001C);
    assert_eq!(c.set_polling_rate(P, 125).unwrap(), 125);
    assert!(matches!(
        c.set_polling_rate(P, 8000),
        Err(Error::InvalidArgument(_))
    ));
}

#[test]
fn apply_returns_the_read_back_setting() {
    let c = maya_x_8k(device(Writes::Store));
    for setting in [
        Setting::PollingRate(4000),
        Setting::LiftOff(0.7),
        Setting::Debounce(3),
        Setting::MotionSync(true),
        Setting::AngleSnap(true),
        Setting::AngleTune(-5),
        Setting::Ripple(true),
        Setting::PerformanceMode(PerformanceMode::Competition),
        Setting::Fps20k(true),
        Setting::SleepTime(600),
        Setting::XySplit(true),
        Setting::ActiveDpiStage(1),
        Setting::DpiColor {
            stage: 1,
            rgb: RgbColor::new(1, 2, 3),
        },
    ] {
        assert_eq!(c.apply(P, &setting).unwrap(), setting);
    }
    assert_eq!(
        c.apply(P, &Setting::DpiStageCount(2)).unwrap(),
        Setting::DpiStages(vec![stage(400, 400), stage(800, 800)])
    );
}
