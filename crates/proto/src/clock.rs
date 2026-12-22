//! A clock that goes on while the computer sleeps.
//!
//! `std::time::Instant` stands still during sleep. A deadline that another program keeps by the
//! wall (or that the owner experiences) has to count it.

use std::time::Duration;

/// A moment on the system's monotonic clock that includes sleep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment(Duration);

impl Moment {
    pub fn now() -> Self {
        // macOS: CLOCK_MONOTONIC counts sleep. Linux: only CLOCK_BOOTTIME does.
        #[cfg(target_os = "linux")]
        const CLOCK: libc::clockid_t = libc::CLOCK_BOOTTIME;
        #[cfg(not(target_os = "linux"))]
        const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC;
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: fills the timespec; the clock exists on both systems.
        unsafe { libc::clock_gettime(CLOCK, &mut t) };
        Self(Duration::new(t.tv_sec as u64, t.tv_nsec as u32))
    }

    pub fn elapsed(self) -> Duration {
        Self::now().0.saturating_sub(self.0)
    }

    /// What is left until `length` has passed since this moment.
    pub fn left(self, length: Duration) -> Duration {
        length.saturating_sub(self.elapsed())
    }
}
