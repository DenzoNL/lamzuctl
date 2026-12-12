//! Known Lamzu devices and their capabilities.
//!
//! Derived from the official web app's per-model configuration,
//! <https://www.lamzu.net/Config/env-models.json> (LAMZU Aurora / WEB HUB
//! 1.0.40), and re-expressed as our own table. Capability flags other than
//! the polling-rate and DPI limits are informational: the app uses them to
//! show or hide UI controls.

/// Lamzu USB Vendor IDs
#[rustfmt::skip]
pub const LAMZU_VID: u16 = 0x373E; // Maya X series
pub const LAMZU_AURORA_VID: u16 = 0x37B0; // Aurora series (TACHI, INCA, Maya, PARO, THORN, etc.)
#[rustfmt::skip]
pub const ATLANTIS_VID: u16 = 0x3554; // Original Atlantis (different protocol, unsupported)

/// All known Lamzu vendor IDs
pub const LAMZU_VIDS: &[u16] = &[LAMZU_VID, LAMZU_AURORA_VID, ATLANTIS_VID];

/// Check if a vendor ID belongs to Lamzu
pub fn is_lamzu_vendor(vid: u16) -> bool {
    LAMZU_VIDS.contains(&vid)
}

/// How a USB device connects the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Connection {
    /// The mouse itself, on a USB cable.
    Wired,
    /// 1 kHz wireless receiver.
    Dongle1K,
    /// 4 kHz wireless receiver.
    Dongle4K,
    /// 8 kHz wireless receiver.
    Dongle8K,
}

impl Connection {
    /// Whether this is a wireless receiver.
    pub fn is_dongle(self) -> bool {
        self != Connection::Wired
    }
}

/// Which command protocol a device speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum Protocol {
    /// 64-byte feature-report protocol (every VID 0x373E / 0x37B0 model).
    /// Supported.
    Aurora,
    /// 16-byte report-ID-8 protocol of the original Atlantis (VID 0x3554).
    /// Not supported.
    Compx,
}

/// What a mouse model supports.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Capabilities {
    /// Command protocol.
    pub protocol: Protocol,
    /// Highest DPI value. (The app lowers it to 26000 for some editions and
    /// derives it from the sensor model on others.)
    pub max_dpi: u16,
    /// Maximum number of DPI stages.
    pub max_dpi_stages: u8,
    /// Number of onboard profiles shown by the app (pending hardware
    /// verification).
    pub profiles: u8,
    /// Polling rates (Hz) selectable on a USB cable.
    pub polling_wired: &'static [u16],
    /// Polling rates (Hz) selectable through a 1K dongle.
    pub polling_1k_dongle: &'static [u16],
    /// Polling rates (Hz) selectable through a 4K dongle.
    pub polling_4k_dongle: &'static [u16],
    /// Polling rates (Hz) selectable through an 8K dongle.
    pub polling_8k_dongle: &'static [u16],
    /// Lift-off distance options in millimeters.
    pub lod_mm: &'static [f32],
    /// Sleep timeout options in seconds.
    pub sleep_times_s: &'static [u16],
    /// 20K FPS mode flag from the model table. (The app also shows the
    /// option on any firmware >= 0.0.0.16.)
    pub extreme_20k_fps: bool,
    /// Angle tune is supported.
    pub angle_tune: bool,
    /// Separate X/Y DPI is supported.
    pub xy_split: bool,
    /// Adaptive ("dynamic sensitivity") DPI is supported. Informational.
    pub adaptive_dpi: bool,
    /// Glass-surface mode is supported. Informational.
    pub glass_mode: bool,
}

impl Capabilities {
    /// Polling rates selectable over the given connection.
    pub fn polling_rates(&self, connection: Connection) -> &'static [u16] {
        match connection {
            Connection::Wired => self.polling_wired,
            Connection::Dongle1K => self.polling_1k_dongle,
            Connection::Dongle4K => self.polling_4k_dongle,
            Connection::Dongle8K => self.polling_8k_dongle,
        }
    }
}

/// A mouse model.
#[derive(Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Model {
    /// Model name.
    pub name: &'static str,
    /// Model capabilities.
    pub capabilities: Capabilities,
}

/// A known USB device (a wired mouse or a receiver).
#[derive(Debug, Clone, Copy)]
pub struct KnownDevice {
    /// Vendor ID
    pub vid: u16,
    /// Product ID
    pub pid: u16,
    /// Device name
    pub name: &'static str,
    /// Wired mouse or dongle type
    pub connection: Connection,
    /// Models this device can be. One for wired mice and model-specific
    /// dongles; several for receivers shared between models (the paired
    /// mouse then has to be asked who it is); empty for generic receivers.
    pub models: &'static [&'static Model],
}

impl KnownDevice {
    /// The model, when the USB IDs identify exactly one.
    pub fn model(&self) -> Option<&'static Model> {
        match self.models {
            [model] => Some(model),
            _ => None,
        }
    }
}

// Polling-rate option sets.
const POLL_1K: &[u16] = &[125, 250, 500, 1000];
const POLL_4K: &[u16] = &[125, 500, 1000, 2000, 4000];
const POLL_8K: &[u16] = &[500, 1000, 2000, 4000, 8000];
const POLL_8K_FROM_125: &[u16] = &[125, 500, 1000, 2000, 4000, 8000];

// Sleep-time option sets (seconds).
const SLEEP_SHORT: &[u16] = &[10, 30, 60, 300, 600, 1800];
const SLEEP_LONG: &[u16] = &[60, 300, 600, 900, 1200, 1500];

const LOD_DEFAULT: &[f32] = &[0.7, 1.0, 2.0];

/// First-generation models (PAW3950-era, 1 kHz wired).
const GEN1: Capabilities = Capabilities {
    protocol: Protocol::Aurora,
    max_dpi: 30000,
    max_dpi_stages: 5,
    profiles: 3,
    polling_wired: POLL_1K,
    polling_1k_dongle: POLL_1K,
    polling_4k_dongle: POLL_4K,
    polling_8k_dongle: POLL_8K,
    lod_mm: LOD_DEFAULT,
    sleep_times_s: SLEEP_SHORT,
    extreme_20k_fps: false,
    angle_tune: true,
    xy_split: true,
    adaptive_dpi: false,
    glass_mode: false,
};

/// First-generation models with the 20K FPS flag.
const GEN1_20K: Capabilities = Capabilities {
    extreme_20k_fps: true,
    ..GEN1
};

/// 54H20-based models (8 kHz wired).
const H20: Capabilities = Capabilities {
    polling_wired: POLL_8K,
    extreme_20k_fps: true,
    ..GEN1
};

/// 54H20-based models with 50000 DPI and the long sleep-time set.
const H20_50K: Capabilities = Capabilities {
    max_dpi: 50000,
    sleep_times_s: SLEEP_LONG,
    ..H20
};

/// LM20-based models.
const LM20: Capabilities = Capabilities {
    adaptive_dpi: true,
    glass_mode: true,
    ..H20_50K
};

macro_rules! model {
    ($ident:ident, $name:expr, $caps:expr) => {
        static $ident: Model = Model {
            name: $name,
            capabilities: $caps,
        };
    };
}

model!(MAYA_X, "Maya X", GEN1);
model!(TACHI, "TACHI", GEN1);
model!(INCA, "INCA", GEN1);
model!(MAYA, "Maya", GEN1);
model!(PARO, "PARO", GEN1);
model!(THORN, "THORN", GEN1);
model!(THORN_V2, "THORN V2", GEN1);
model!(TACHI_LITE, "Tachi Lite", GEN1);
model!(MAYA_X_V2, "Maya X V2", GEN1);
model!(
    ATLANTIS,
    "Atlantis",
    Capabilities {
        protocol: Protocol::Compx,
        polling_8k_dongle: POLL_8K_FROM_125,
        angle_tune: false,
        xy_split: false,
        ..GEN1
    }
);
model!(ATLANTIS_OG_CHAMPION, "Atlantis OG Champion", GEN1_20K);
model!(ATLANTIS_MINI, "Atlantis Mini", GEN1_20K);
model!(MAYA_M_H20, "Maya M (54H20)", H20);
model!(THORN_V2_H20, "THORN V2 (54H20)", H20_50K);
model!(DM198_H20, "DM198 (54H20)", H20);
model!(DM198_OP_H20, "DM198 OP (54H20)", H20);
model!(MAYA_X_H20, "Maya X (54H20)", H20);
model!(MAYA_H20, "Maya (54H20)", H20);
model!(
    ATLANTIS_MINI_H20,
    "Atlantis Mini (54H20)",
    Capabilities {
        polling_8k_dongle: POLL_8K_FROM_125,
        xy_split: false,
        ..H20
    }
);
model!(ORCUS, "ORCUS", H20_50K);
model!(MAYA_X_LM20, "Maya X (LM20)", LM20);
model!(MAYA_M_LM20, "Maya M (LM20)", LM20);
model!(MAYA_LM20, "Maya (LM20)", LM20);
model!(MINI_LM20, "Mini (LM20)", LM20);
model!(
    ORCUS_V2_LM20,
    "Orcus V2 (LM20)",
    Capabilities {
        glass_mode: false,
        ..LM20
    }
);
model!(LX11_LM20, "LX11 (LM20)", LM20);
model!(INCA_V2_LM20, "Inca V2 (LM20)", LM20);

/// Every known model.
pub static MODELS: &[&Model] = &[
    &MAYA_X,
    &TACHI,
    &INCA,
    &MAYA,
    &PARO,
    &THORN,
    &THORN_V2,
    &TACHI_LITE,
    &MAYA_X_V2,
    &ATLANTIS,
    &ATLANTIS_OG_CHAMPION,
    &ATLANTIS_MINI,
    &MAYA_M_H20,
    &THORN_V2_H20,
    &DM198_H20,
    &DM198_OP_H20,
    &MAYA_X_H20,
    &MAYA_H20,
    &ATLANTIS_MINI_H20,
    &ORCUS,
    &MAYA_X_LM20,
    &MAYA_M_LM20,
    &MAYA_LM20,
    &MINI_LM20,
    &ORCUS_V2_LM20,
    &LX11_LM20,
    &INCA_V2_LM20,
];

macro_rules! dev {
    ($vid:expr, $pid:expr, $name:expr, $conn:ident, [$($model:ident),*]) => {
        KnownDevice {
            vid: $vid,
            pid: $pid,
            name: $name,
            connection: Connection::$conn,
            models: &[$(&$model),*],
        }
    };
}

const MX: u16 = LAMZU_VID;
const AU: u16 = LAMZU_AURORA_VID;
const AT: u16 = ATLANTIS_VID;

/// Database of known Lamzu USB devices.
///
/// Devices not in this list may still work if they use VID 0x373E / 0x37B0.
#[rustfmt::skip]
pub const KNOWN_DEVICES: &[KnownDevice] = &[
    // === Maya X (VID 0x373E) ===
    dev!(MX, 0x001C, "Maya X (Wired)", Wired, [MAYA_X]),
    dev!(MX, 0x001D, "Maya X 1K Dongle", Dongle1K, [MAYA_X]),
    dev!(MX, 0x001E, "Maya X 8K Dongle", Dongle8K, [MAYA_X]),
    // Maya X V2: wired PID under the Aurora VID, 8K dongle under 0x373E.
    dev!(AU, 0x001F, "Maya X V2 (Wired)", Wired, [MAYA_X_V2]),
    dev!(MX, 0x0016, "Maya X V2 8K Dongle", Dongle8K, [MAYA_X_V2]),

    // === First generation (VID 0x37B0) ===
    dev!(AU, 0x0005, "TACHI (Wired)", Wired, [TACHI]),
    dev!(AU, 0x000B, "TACHI 1K Dongle", Dongle1K, [TACHI]),
    dev!(AU, 0x000C, "TACHI 8K Dongle", Dongle8K, [TACHI]),
    dev!(AU, 0x0009, "INCA (Wired)", Wired, [INCA]),
    dev!(AU, 0x000F, "INCA 1K Dongle", Dongle1K, [INCA]),
    dev!(AU, 0x0010, "INCA 8K Dongle", Dongle8K, [INCA]),
    dev!(AU, 0x0011, "Maya (Wired)", Wired, [MAYA]),
    // 0x0013 is also listed as Tachi Lite's "IDVD" 8K dongle PID; the
    // Maya 1K dongle entry is kept.
    dev!(AU, 0x0013, "Maya 1K Dongle", Dongle1K, [MAYA]),
    dev!(AU, 0x0015, "Maya 8K Dongle", Dongle8K, [MAYA]),
    dev!(AU, 0x0007, "PARO (Wired)", Wired, [PARO]),
    dev!(AU, 0x000D, "PARO 1K Dongle", Dongle1K, [PARO]),
    dev!(AU, 0x000E, "PARO 8K Dongle", Dongle8K, [PARO]),
    dev!(AU, 0x0017, "THORN (Wired)", Wired, [THORN]),
    dev!(AU, 0x0019, "THORN 1K Dongle", Dongle1K, [THORN]),
    dev!(AU, 0x001B, "THORN 8K Dongle", Dongle8K, [THORN]),
    dev!(AU, 0x0021, "THORN V2 (Wired)", Wired, [THORN_V2]),
    dev!(AU, 0x0023, "THORN V2 8K Dongle", Dongle8K, [THORN_V2]),
    dev!(AU, 0x001C, "Tachi Lite (Wired)", Wired, [TACHI_LITE]),
    dev!(AU, 0x001E, "Tachi Lite 8K Dongle", Dongle8K, [TACHI_LITE]),
    dev!(AU, 0x0025, "Atlantis OG Champion (Wired)", Wired, [ATLANTIS_OG_CHAMPION]),
    dev!(AU, 0x0027, "Atlantis OG Champion 8K Dongle", Dongle8K, [ATLANTIS_OG_CHAMPION]),
    dev!(AU, 0x0028, "Atlantis Mini (Wired)", Wired, [ATLANTIS_MINI]),
    dev!(AU, 0x002A, "Atlantis Mini 8K Dongle", Dongle8K, [ATLANTIS_MINI]),
    dev!(AU, 0x002B, "Atlantis Mini 1K Dongle", Dongle1K, [ATLANTIS_MINI]),

    // === 54H20 generation (VID 0x37B0) ===
    dev!(AU, 0x002C, "Maya M 54H20 (Wired)", Wired, [MAYA_M_H20]),
    dev!(AU, 0x0030, "THORN V2 54H20 (Wired)", Wired, [THORN_V2_H20]),
    dev!(AU, 0x0040, "THORN V2 54H20 (Wired, rev. 2)", Wired, [THORN_V2_H20]),
    dev!(AU, 0x0032, "THORN V2 54H20 8K Dongle", Dongle8K, [THORN_V2_H20]),
    dev!(AU, 0x002E, "54H20 8K Dongle (Maya M / THORN V2)", Dongle8K, [MAYA_M_H20, THORN_V2_H20]),
    dev!(AU, 0x0034, "DM198 54H20 (Wired)", Wired, [DM198_H20]),
    dev!(AU, 0x0038, "DM198 OP 54H20 (Wired)", Wired, [DM198_OP_H20]),
    dev!(AU, 0x003C, "Maya 54H20 (Wired)", Wired, [MAYA_H20]),
    dev!(AU, 0x0042, "ORCUS (Wired)", Wired, [ORCUS]),
    dev!(AU, 0x0036, "54H20 8K Dongle (DM198 / Maya / ORCUS)", Dongle8K,
         [DM198_H20, DM198_OP_H20, MAYA_H20, ORCUS]),
    dev!(AU, 0x003A, "Maya X 54H20 (Wired)", Wired, [MAYA_X_H20]),
    dev!(AU, 0x003B, "Maya X 54H20 8K Dongle", Dongle8K, [MAYA_X_H20]),
    dev!(AU, 0x003E, "Atlantis Mini 54H20 (Wired)", Wired, [ATLANTIS_MINI_H20]),
    dev!(AU, 0x003F, "Atlantis Mini 54H20 8K Dongle", Dongle8K, [ATLANTIS_MINI_H20]),

    // === LM20 generation (VID 0x37B0) ===
    dev!(AU, 0x0044, "Maya X LM20 (Wired)", Wired, [MAYA_X_LM20]),
    dev!(AU, 0x0052, "Maya M LM20 (Wired)", Wired, [MAYA_M_LM20]),
    dev!(AU, 0x0050, "Maya LM20 (Wired)", Wired, [MAYA_LM20]),
    dev!(AU, 0x0056, "Orcus V2 LM20 (Wired)", Wired, [ORCUS_V2_LM20]),
    dev!(AU, 0x0058, "LX11 LM20 (Wired)", Wired, [LX11_LM20]),
    dev!(AU, 0x005A, "Inca V2 LM20 (Wired)", Wired, [INCA_V2_LM20]),
    dev!(AU, 0x0048, "LM20 8K Dongle", Dongle8K,
         [MAYA_X_LM20, MAYA_M_LM20, MAYA_LM20, ORCUS_V2_LM20, LX11_LM20, INCA_V2_LM20]),
    dev!(AU, 0x0046, "Mini LM20 (Wired)", Wired, [MINI_LM20]),
    dev!(AU, 0x0054, "Mini LM20 8K Dongle", Dongle8K, [MINI_LM20]),

    // === Generic receivers shared across models ("IDVD" dongles) ===
    dev!(AU, 0x0001, "Lamzu 8K Dongle", Dongle8K, []),
    dev!(AU, 0x0003, "Lamzu 1K Dongle", Dongle1K, []),

    // === Original Atlantis (VID 0x3554, different protocol, unsupported) ===
    dev!(AT, 0xF50F, "Atlantis (Wired)", Wired, [ATLANTIS]),
    dev!(AT, 0xF50D, "Atlantis 1K Dongle", Dongle1K, [ATLANTIS]),
    dev!(AT, 0xF510, "Atlantis 8K Dongle", Dongle8K, [ATLANTIS]),
];

/// Look up a device by its vendor and product ID
pub fn lookup_device(vid: u16, pid: u16) -> Option<&'static KnownDevice> {
    KNOWN_DEVICES.iter().find(|d| d.vid == vid && d.pid == pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_ids() {
        let mut ids: Vec<_> = KNOWN_DEVICES.iter().map(|d| (d.vid, d.pid)).collect();
        ids.sort_unstable();
        let before = ids.len();
        ids.dedup();
        assert_eq!(before, ids.len(), "duplicate VID/PID in KNOWN_DEVICES");
    }

    #[test]
    fn every_model_has_a_device() {
        for model in MODELS {
            assert!(
                KNOWN_DEVICES
                    .iter()
                    .any(|d| d.models.iter().any(|m| std::ptr::eq(*m, *model))),
                "{} has no device",
                model.name
            );
        }
    }

    #[test]
    fn owner_maya_x_8k() {
        let d = lookup_device(0x373E, 0x001E).unwrap();
        assert_eq!(d.connection, Connection::Dongle8K);
        let caps = d.model().unwrap().capabilities;
        assert_eq!(caps.protocol, Protocol::Aurora);
        assert_eq!(caps.max_dpi, 30000);
        assert_eq!(
            caps.polling_rates(d.connection),
            &[500, 1000, 2000, 4000, 8000]
        );
        assert_eq!(
            caps.polling_rates(Connection::Wired),
            &[125, 250, 500, 1000]
        );
    }

    #[test]
    fn maya_x_v2_dongle_is_under_the_maya_x_vid() {
        assert_eq!(
            lookup_device(0x373E, 0x0016).unwrap().name,
            "Maya X V2 8K Dongle"
        );
        assert!(lookup_device(0x37B0, 0x0016).is_none());
    }

    #[test]
    fn shared_dongles_have_no_single_model() {
        let d = lookup_device(0x37B0, 0x0048).unwrap();
        assert!(d.model().is_none());
        assert!(d.models.len() > 1);
        assert!(lookup_device(0x37B0, 0x0001).unwrap().models.is_empty());
    }

    #[test]
    fn atlantis_is_compx() {
        let d = lookup_device(ATLANTIS_VID, 0xF510).unwrap();
        assert_eq!(d.model().unwrap().capabilities.protocol, Protocol::Compx);
    }
}
