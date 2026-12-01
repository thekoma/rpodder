//! Per-user daily download budget for analyses the user requested
//! (`RPODDER_ANALYSIS_USER_DAILY_MB`, docs/specs/analysis-requests-phase1.md).
//!
//! Counted in memory per UTC day: a restart resets today's counts. The cap is
//! applied when a job is claimed: jobs charged to a user who is over it stay
//! queued until the day changes, unless they are promoted to "playing".

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use chrono::NaiveDate;
use uuid::Uuid;

static USED: LazyLock<Mutex<HashMap<Uuid, (NaiveDate, i64)>>> = LazyLock::new(Default::default);

fn used_map() -> MutexGuard<'static, HashMap<Uuid, (NaiveDate, i64)>> {
    USED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Add bytes to the user's count for `day`; an entry for any other day is
/// replaced.
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
pub fn add(user: Uuid, day: NaiveDate, bytes: i64) {
    let mut used = used_map();
    let entry = used.entry(user).or_insert((day, 0));
    if entry.0 != day {
        *entry = (day, 0);
    }
    entry.1 = entry.1.saturating_add(bytes.max(0));
}

/// Bytes counted for the user on `day`; 0 when the entry is for another day
/// or absent.
pub fn used(user: Uuid, day: NaiveDate) -> i64 {
    used_map()
        .get(&user)
        .filter(|(d, _)| *d == day)
        .map_or(0, |(_, bytes)| *bytes)
}

/// Users whose count for `day` is at or above `cap` (bytes). Drops the
/// entries of other days.
pub fn over_cap(day: NaiveDate, cap: i64) -> Vec<Uuid> {
    let mut used = used_map();
    used.retain(|_, (d, _)| *d == day);
    used.iter()
        .filter(|(_, (_, bytes))| *bytes >= cap)
        .map(|(user, _)| *user)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real current day: `over_cap` drops other days' entries for every
    /// user, and parallel tests count bytes for today.
    fn today() -> NaiveDate {
        chrono::Utc::now().date_naive()
    }

    #[test]
    fn add_then_used() {
        let user = Uuid::now_v7();
        assert_eq!(used(user, today()), 0);
        add(user, today(), 1_000);
        add(user, today(), 500);
        assert_eq!(used(user, today()), 1_500);
        assert_eq!(used(Uuid::now_v7(), today()), 0);
    }

    #[test]
    fn other_day_is_zero_and_replaced() {
        let user = Uuid::now_v7();
        let yesterday = today().pred_opt().unwrap();
        add(user, yesterday, 1_000);
        assert_eq!(used(user, today()), 0);
        add(user, today(), 300);
        assert_eq!(used(user, today()), 300);
        assert_eq!(used(user, yesterday), 0, "the old day's entry was replaced");
    }

    #[test]
    fn over_cap_lists_at_or_above_and_drops_old_days() {
        let (at, above, below, old) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        let yesterday = today().pred_opt().unwrap();
        add(old, yesterday, 5_000);
        add(at, today(), 1_000);
        add(above, today(), 1_001);
        add(below, today(), 999);
        let over = over_cap(today(), 1_000);
        assert!(over.contains(&at) && over.contains(&above), "{over:?}");
        assert!(!over.contains(&below) && !over.contains(&old), "{over:?}");
        assert!(
            !used_map().contains_key(&old),
            "the other day's entry is dropped"
        );
    }
}
