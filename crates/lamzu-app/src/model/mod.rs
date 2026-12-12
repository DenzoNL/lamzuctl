//! View-model: everything the main screen shows, derived from the agent's
//! snapshots, with no rendering types in it.

pub mod caps;
pub mod format;
pub mod led;
pub mod screen;
pub mod state_ops;
mod vm;
pub mod write;

#[cfg(test)]
mod vm_tests;

pub use screen::*;
pub use vm::{Outgoing, Phase, ViewModel};
pub use write::{RowStatus, WriteFailure};

/// One row (or row group) of the settings pane that can show write
/// feedback or an external-change highlight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowKey {
    /// The profile bar.
    Profile,
    /// One DPI stage (1-based): active marker, value and LED colour.
    Stage(u8),
    /// The stage list as a whole (adding / removing stages).
    Stages,
    /// X/Y split.
    XySplit,
    /// Polling rate.
    Polling,
    /// Lift-off distance.
    LiftOff,
    /// Debounce.
    Debounce,
    /// Motion sync.
    MotionSync,
    /// Angle snapping.
    AngleSnap,
    /// Angle tune.
    AngleTune,
    /// Ripple control.
    Ripple,
    /// High-Speed / Competition.
    PerfMode,
    /// 20K FPS.
    Fps20k,
    /// Sleep timeout.
    Sleep,
}
