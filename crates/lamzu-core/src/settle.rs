//! The settling window after a profile switch or a radio re-link.
//!
//! Hardware (Maya X + 8K dongle, 2026-12-12, PROTOCOL.md §3.3): a
//! host-initiated profile switch makes the mouse re-link its 2.4 GHz
//! connection. For somewhere between 0 and ~1 s mouse commands answer
//! 0xA0, exactly like a sleeping mouse, then the device sends `04 06 01`
//! (link up) and `04 A5` (identity), sometimes twice, and a second short
//! 0xA0 window can follow a link-up. Treating that as "asleep" after the
//! usual ~450 ms of 0xA0 makes a successful switch look like a failure.
//!
//! While a [`SettleHandle`] is settling, the controller keeps re-reading a
//! persistent 0xA0 until the deadline instead of failing with
//! [`crate::Error::MouseAsleep`]. The handle is shared (`Clone`), so an
//! event thread can extend the window the moment it sees a link-up,
//! even while the command thread is in the middle of a read.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long after a set-active-profile write a persistent 0xA0 is taken as
/// the radio re-linking rather than the mouse sleeping.
///
/// The longest 0xA0 run seen on hardware right after a switch was ~1.1 s
/// (two back-to-back windows); 2.5 s leaves margin for a slow re-link while
/// still reporting a mouse that really fell asleep within a few seconds.
pub const PROFILE_SWITCH_SETTLE: Duration = Duration::from_millis(2500);

/// How long after a `04 06 01` / `04 A5` event a persistent 0xA0 is taken as
/// the re-link still settling. On hardware a second 0xA0 window (~0.6 s)
/// started ~0.3 s after a link-up, and a late link-up arrived 3.7 s after a
/// switch, so link-ups get their own window rather than relying on the
/// switch's.
pub const LINK_UP_SETTLE: Duration = Duration::from_millis(2500);

#[derive(Default)]
struct Inner {
    /// Time skipped by a controller whose waits are disabled (tests and the
    /// simulated device), so deadlines still pass as it re-reads.
    virtual_nanos: AtomicU64,
    deadline: Mutex<Option<Instant>>,
}

/// Shared settling state of one device (see the module docs).
#[derive(Clone, Default)]
pub struct SettleHandle {
    inner: Arc<Inner>,
}

impl SettleHandle {
    /// A handle that is not settling.
    pub fn new() -> Self {
        Self::default()
    }

    /// The handle's clock: real time plus any time skipped by
    /// [`Self::advance`].
    pub fn now(&self) -> Instant {
        Instant::now() + Duration::from_nanos(self.inner.virtual_nanos.load(Ordering::Relaxed))
    }

    /// Skip `by` on this handle's clock (a controller with its waits
    /// disabled does this instead of sleeping).
    pub(crate) fn advance(&self, by: Duration) {
        let nanos = u64::try_from(by.as_nanos()).unwrap_or(u64::MAX);
        self.inner.virtual_nanos.fetch_add(nanos, Ordering::Relaxed);
    }

    /// Settle for at least `window` from now (never shortens a running
    /// window).
    pub fn extend(&self, window: Duration) {
        let until = self.now() + window;
        let mut deadline = self.lock();
        if deadline.is_none_or(|d| d < until) {
            *deadline = Some(until);
        }
    }

    /// End the window now.
    pub fn clear(&self) {
        *self.lock() = None;
    }

    /// Time left in the window, `None` when not settling.
    pub fn remaining(&self) -> Option<Duration> {
        let deadline = (*self.lock())?;
        let left = deadline.saturating_duration_since(self.now());
        (!left.is_zero()).then_some(left)
    }

    /// Whether a window is running.
    pub fn is_settling(&self) -> bool {
        self.remaining().is_some()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Instant>> {
        self.inner
            .deadline
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
}

impl std::fmt::Debug for SettleHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettleHandle")
            .field("remaining", &self.remaining())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_extends_and_expires_on_virtual_time() {
        let s = SettleHandle::new();
        assert!(!s.is_settling());
        s.extend(Duration::from_secs(2));
        assert!(s.is_settling());
        // A shorter extension does not shorten it.
        s.extend(Duration::from_millis(10));
        assert!(s.remaining().unwrap() > Duration::from_secs(1));
        s.advance(Duration::from_millis(2100));
        assert!(!s.is_settling());
        s.extend(Duration::from_secs(1));
        assert!(s.is_settling());
        s.clear();
        assert!(!s.is_settling());
    }

    #[test]
    fn clones_share_the_window() {
        let a = SettleHandle::new();
        let b = a.clone();
        b.extend(Duration::from_secs(1));
        assert!(a.is_settling());
    }
}
