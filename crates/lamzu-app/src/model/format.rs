//! Value formatting: units inside the value, fixed decimals (SPEC §12).

use lamzu_core::{Connection, DpiStage, PerformanceMode};

/// "1000 Hz".
pub fn hz(hz: u16) -> String {
    format!("{hz} Hz")
}

/// "0.7 mm", "1.0 mm" (one fixed decimal).
pub fn mm(mm: f32) -> String {
    format!("{mm:.1} mm")
}

/// "2 ms".
pub fn ms(ms: u8) -> String {
    format!("{ms} ms")
}

/// "+5°", "0°", "-5°".
pub fn degrees(d: i8) -> String {
    if d > 0 {
        format!("+{d}°")
    } else {
        format!("{d}°")
    }
}

/// "800" or "800 × 1600" (without the unit, which the row sets apart).
pub fn dpi_value(stage: DpiStage) -> String {
    if stage.x == stage.y {
        format!("{}", stage.x)
    } else {
        format!("{} × {}", stage.x, stage.y)
    }
}

/// "10 s", "1 min", "30 min".
pub fn sleep(seconds: u16) -> String {
    if seconds < 60 || !seconds.is_multiple_of(60) {
        format!("{seconds} s")
    } else {
        format!("{} min", seconds / 60)
    }
}

/// "72%".
pub fn percent(p: u8) -> String {
    format!("{p}%")
}

/// "8K Dongle", "Wired".
pub fn connection(c: Connection) -> &'static str {
    match c {
        Connection::Wired => "Wired",
        Connection::Dongle1K => "1K Dongle",
        Connection::Dongle4K => "4K Dongle",
        Connection::Dongle8K => "8K Dongle",
    }
}

/// "High-Speed" / "Competition".
pub fn perf_mode(m: PerformanceMode) -> String {
    m.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_and_decimals() {
        assert_eq!(hz(500), "500 Hz");
        assert_eq!(mm(1.0), "1.0 mm");
        assert_eq!(mm(0.7), "0.7 mm");
        assert_eq!(ms(2), "2 ms");
        assert_eq!(degrees(5), "+5°");
        assert_eq!(degrees(-3), "-3°");
        assert_eq!(degrees(0), "0°");
        assert_eq!(sleep(10), "10 s");
        assert_eq!(sleep(60), "1 min");
        assert_eq!(sleep(1800), "30 min");
        assert_eq!(dpi_value(DpiStage { x: 800, y: 800 }), "800");
        assert_eq!(dpi_value(DpiStage { x: 800, y: 1600 }), "800 × 1600");
    }
}
