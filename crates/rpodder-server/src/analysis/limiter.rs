//! Per-user rate limits over a rolling window, kept in memory (reset on
//! restart).
//!
//! [`PROMOTIONS`]: "analyse this episode now" requests. A token is taken only
//! when a `/me/segments` request would insert a priority-1 job or promote a
//! queued one; polls of a job that is already at priority 1, running or
//! finished take none. The provider resolve route has its own limit
//! (`providers::resolve`).

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use uuid::Uuid;

/// Promotions a user may make per rolling window.
pub const PROMOTIONS_PER_HOUR: usize = 10;
const HOUR: Duration = Duration::from_secs(3600);

/// The promotion limit: [`PROMOTIONS_PER_HOUR`] per rolling hour.
pub static PROMOTIONS: RollingLimit = RollingLimit::new(PROMOTIONS_PER_HOUR, HOUR);

/// At most `max` tokens per user within any `window`. The map keeps one entry
/// per user who ever took a token, so it is bounded by the number of users.
pub struct RollingLimit {
    max: usize,
    window: Duration,
    taken: LazyLock<Mutex<HashMap<Uuid, VecDeque<Instant>>>>,
}

impl RollingLimit {
    pub const fn new(max: usize, window: Duration) -> Self {
        Self {
            max,
            window,
            taken: LazyLock::new(Default::default),
        }
    }

    /// Take one of the user's tokens at `now`. False once `max` were taken
    /// within the last `window`.
    pub fn try_take(&self, user_id: Uuid, now: Instant) -> bool {
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        let times = taken.entry(user_id).or_default();
        while times
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= self.window)
        {
            times.pop_front();
        }
        if times.len() >= self.max {
            return false;
        }
        times.push_back(now);
        true
    }

    /// Forget every token taken. Tests run in parallel and each uses its own
    /// users, so no test calls this while another depends on the limiter.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn reset_for_tests(&self) {
        self.taken
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_per_rolling_hour() {
        let user = Uuid::now_v7();
        let start = Instant::now();
        for _ in 0..PROMOTIONS_PER_HOUR {
            assert!(PROMOTIONS.try_take(user, start));
        }
        assert!(!PROMOTIONS.try_take(user, start + Duration::from_secs(10)));
        // Another user is not affected.
        assert!(PROMOTIONS.try_take(Uuid::now_v7(), start));
        // An hour after the first ones, tokens come back.
        assert!(PROMOTIONS.try_take(user, start + HOUR));
    }

    #[test]
    fn limits_are_independent() {
        static OTHER: RollingLimit = RollingLimit::new(1, Duration::from_secs(60));
        let user = Uuid::now_v7();
        let now = Instant::now();
        assert!(OTHER.try_take(user, now));
        assert!(!OTHER.try_take(user, now));
        assert!(PROMOTIONS.try_take(user, now), "another limit's tokens");
        assert!(OTHER.try_take(user, now + Duration::from_secs(60)));
    }
}
