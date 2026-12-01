//! Per-user rate limit on "analyse this episode now" requests.
//!
//! A token is taken only when a `/me/segments` request would insert a
//! priority-1 job or promote a queued one; polls of a job that is already at
//! priority 1, running or finished take none.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use uuid::Uuid;

/// Promotions a user may make per rolling window.
pub const PROMOTIONS_PER_HOUR: usize = 10;
const WINDOW: Duration = Duration::from_secs(3600);

static TAKEN: LazyLock<Mutex<HashMap<Uuid, VecDeque<Instant>>>> = LazyLock::new(Default::default);

/// Take one of the user's promotion tokens at `now`. False once
/// [`PROMOTIONS_PER_HOUR`] were taken within the last hour.
pub fn try_take(user_id: Uuid, now: Instant) -> bool {
    let mut taken = TAKEN.lock().unwrap_or_else(PoisonError::into_inner);
    let times = taken.entry(user_id).or_default();
    while times
        .front()
        .is_some_and(|t| now.saturating_duration_since(*t) >= WINDOW)
    {
        times.pop_front();
    }
    if times.len() >= PROMOTIONS_PER_HOUR {
        return false;
    }
    times.push_back(now);
    true
}

/// Forget every token taken. Tests run in parallel and each uses its own
/// users, so no test calls this while another depends on the limiter.
#[cfg(test)]
#[allow(dead_code)]
pub fn reset_for_tests() {
    TAKEN.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_per_rolling_hour() {
        let user = Uuid::now_v7();
        let start = Instant::now();
        for _ in 0..PROMOTIONS_PER_HOUR {
            assert!(try_take(user, start));
        }
        assert!(!try_take(user, start + Duration::from_secs(10)));
        // Another user is not affected.
        assert!(try_take(Uuid::now_v7(), start));
        // An hour after the first ones, tokens come back.
        assert!(try_take(user, start + WINDOW));
    }
}
