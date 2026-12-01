//! In-memory queue of copy requests (docs/specs/skip-segments-dai-copies.md):
//! fetch and align the copy of an episode a listener plays. Nothing here is
//! persisted, and no request keeps a URL past its run.
//!
//! Always compiled: the route needs the queue without the `audio-analysis`
//! feature (the worker that pops requests is the part that needs it).
#![cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]

use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use uuid::Uuid;

use rpodder_core::types::{COPY_NEGATIVE_TTL_MINUTES, COPY_QUEUE_MAX, COPY_TOLERANCE_MS};

/// One copy to fetch and align.
pub struct CopyRequest {
    pub episode_id: Uuid,
    pub podcast_id: Uuid,
    /// The episode's mimetype, the decoder hint.
    pub mime: Option<String>,
    /// The player's duration.
    pub duration_ms: i64,
    /// The final URL of the player's source; never logged.
    pub copy_url: Option<String>,
}

/// What the queue knows about a copy of some length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyState {
    Pending,
    Unavailable(&'static str),
}

/// The failure reason that applies to every request of the episode and length.
const DAILY_CAP: &str = "daily_cap";

/// `None` for a request without `copy_url`, else a hash of it: the failure map never keeps the
/// URL itself.
fn url_key(copy_url: Option<&str>) -> Option<u64> {
    copy_url.map(|u| {
        let mut hasher = DefaultHasher::new();
        u.hash(&mut hasher);
        hasher.finish()
    })
}

/// A remembered failure of one (length, URL) of an episode.
struct Failure {
    duration_ms: i64,
    url_key: Option<u64>,
    expiry: Instant,
    reason: &'static str,
}

/// What [`CopyQueue::push`] did with a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pushed {
    Queued,
    /// The same length is already queued or running.
    InFlight,
    /// The queue is at `COPY_QUEUE_MAX`.
    Full,
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<CopyRequest>,
    /// Queued or running: (episode, duration_ms).
    in_flight: Vec<(Uuid, i64)>,
    /// Episode to failures.
    failures: HashMap<Uuid, Vec<Failure>>,
}

#[derive(Default)]
pub struct CopyQueue(Mutex<Inner>);

/// Returned by [`CopyQueue::pop`]. [`InFlight::finish`] consumes it; a guard
/// dropped without `finish` (a panic) frees the key, counts a `failed` result
/// and remembers nothing.
pub struct InFlight {
    queue: Arc<CopyQueue>,
    episode_id: Uuid,
    duration_ms: i64,
    url_key: Option<u64>,
    done: bool,
}

fn within_tolerance(a: i64, b: i64) -> bool {
    (a - b).abs() <= COPY_TOLERANCE_MS
}

impl CopyQueue {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `Pending` when an in-flight entry of the episode is within the
    /// tolerance of `duration_ms`; else `Unavailable(reason)` when an
    /// unexpired failure of that length is for the same `copy_url` (or none,
    /// for a request without one) or is a `daily_cap`; else `None`. One
    /// listener's false length or URL never blocks another URL.
    pub fn state(
        &self,
        episode_id: Uuid,
        duration_ms: i64,
        copy_url: Option<&str>,
        now: Instant,
    ) -> Option<CopyState> {
        let key = url_key(copy_url);
        let inner = self.inner();
        if inner
            .in_flight
            .iter()
            .any(|(e, d)| *e == episode_id && within_tolerance(*d, duration_ms))
        {
            return Some(CopyState::Pending);
        }
        inner
            .failures
            .get(&episode_id)?
            .iter()
            .find(|f| {
                f.expiry > now
                    && within_tolerance(f.duration_ms, duration_ms)
                    && (f.reason == DAILY_CAP || f.url_key == key)
            })
            .map(|f| CopyState::Unavailable(f.reason))
    }

    /// In-flight entries.
    pub fn len(&self) -> usize {
        self.inner().in_flight.len()
    }

    /// `InFlight` when an in-flight entry matches within the tolerance (the
    /// request and its `copy_url` are dropped, that length is already being
    /// fetched), `Full` when [`Self::len`] is at `COPY_QUEUE_MAX`.
    pub fn push(&self, req: CopyRequest) -> Pushed {
        let mut inner = self.inner();
        if inner
            .in_flight
            .iter()
            .any(|(e, d)| *e == req.episode_id && within_tolerance(*d, req.duration_ms))
        {
            return Pushed::InFlight;
        }
        if inner.in_flight.len() >= COPY_QUEUE_MAX {
            return Pushed::Full;
        }
        inner.in_flight.push((req.episode_id, req.duration_ms));
        inner.queue.push_back(req);
        Pushed::Queued
    }

    /// The oldest queued request, with the guard that keeps it in flight.
    pub fn pop(self: &Arc<Self>) -> Option<(CopyRequest, InFlight)> {
        let req = self.inner().queue.pop_front()?;
        let guard = InFlight {
            queue: self.clone(),
            episode_id: req.episode_id,
            duration_ms: req.duration_ms,
            url_key: url_key(req.copy_url.as_deref()),
            done: false,
        };
        Some((req, guard))
    }

    /// Drops the episode's failures (a new fingerprint of it was stored).
    pub fn forget(&self, episode_id: Uuid) {
        self.inner().failures.remove(&episode_id);
    }

    fn release(&self, episode_id: Uuid, duration_ms: i64) {
        let mut inner = self.inner();
        if let Some(i) = inner
            .in_flight
            .iter()
            .position(|(e, d)| *e == episode_id && *d == duration_ms)
        {
            inner.in_flight.swap_remove(i);
        }
    }
}

impl InFlight {
    /// Removes the in-flight entry; `Some(reason)` records a failure until
    /// `now` plus `COPY_NEGATIVE_TTL_MINUTES` for the request's length and
    /// URL (replacing one within the tolerance with the same URL key).
    /// Expired failures of all episodes are dropped here.
    pub fn finish(mut self, remember: Option<&'static str>, now: Instant) {
        self.done = true;
        let queue = self.queue.clone();
        // One guard for the release and the failure: no request can slip in between and queue the
        // same length again before its outcome is recorded.
        let mut inner = queue.inner();
        if let Some(i) = inner
            .in_flight
            .iter()
            .position(|(e, d)| *e == self.episode_id && *d == self.duration_ms)
        {
            inner.in_flight.swap_remove(i);
        }
        inner.failures.retain(|_, list| {
            list.retain(|f| f.expiry > now);
            !list.is_empty()
        });
        if let Some(reason) = remember {
            let ttl =
                Duration::from_secs(u64::try_from(COPY_NEGATIVE_TTL_MINUTES).unwrap_or(60) * 60);
            let list = inner.failures.entry(self.episode_id).or_default();
            list.retain(|f| {
                !(within_tolerance(f.duration_ms, self.duration_ms) && f.url_key == self.url_key)
            });
            list.push(Failure {
                duration_ms: self.duration_ms,
                url_key: self.url_key,
                expiry: now + ttl,
                reason,
            });
        }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        if !self.done {
            self.queue.release(self.episode_id, self.duration_ms);
            super::metrics::record_copy_result("failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(episode_id: Uuid, duration_ms: i64) -> CopyRequest {
        CopyRequest {
            episode_id,
            podcast_id: Uuid::nil(),
            mime: None,
            duration_ms,
            copy_url: None,
        }
    }

    fn minutes(n: u64) -> Duration {
        Duration::from_secs(n * 60)
    }

    #[test]
    fn push_pop_finish() {
        let q = Arc::new(CopyQueue::default());
        let e = Uuid::now_v7();
        let now = Instant::now();
        assert_eq!(q.state(e, 175_000, None, now), None);
        assert_eq!(q.push(request(e, 175_000)), Pushed::Queued);
        assert_eq!(q.len(), 1);
        assert_eq!(q.state(e, 175_000, None, now), Some(CopyState::Pending));
        let (req, guard) = q.pop().expect("queued");
        assert_eq!(req.duration_ms, 175_000);
        assert!(q.pop().is_none());
        // Running still counts as in flight.
        assert_eq!(q.len(), 1);
        assert_eq!(q.state(e, 175_000, None, now), Some(CopyState::Pending));
        guard.finish(None, now);
        assert_eq!(q.len(), 0);
        assert_eq!(q.state(e, 175_000, None, now), None);
    }

    #[test]
    fn push_refuses_at_cap() {
        let q = CopyQueue::default();
        for _ in 0..COPY_QUEUE_MAX {
            assert_eq!(q.push(request(Uuid::now_v7(), 100_000)), Pushed::Queued);
        }
        assert_eq!(q.push(request(Uuid::now_v7(), 100_000)), Pushed::Full);
        assert_eq!(q.len(), COPY_QUEUE_MAX);
    }

    #[test]
    fn push_refuses_within_tolerance() {
        let q = CopyQueue::default();
        let e = Uuid::now_v7();
        assert_eq!(q.push(request(e, 3_999)), Pushed::Queued);
        assert_eq!(q.push(request(e, 4_001)), Pushed::InFlight);
        assert_eq!(
            q.push(request(e, 3_999 + COPY_TOLERANCE_MS)),
            Pushed::InFlight
        );
        assert_eq!(
            q.push(request(e, 3_999 + COPY_TOLERANCE_MS + 1)),
            Pushed::Queued
        );
        // Another episode is independent.
        assert_eq!(q.push(request(Uuid::now_v7(), 3_999)), Pushed::Queued);
    }

    #[test]
    fn state_pending_then_failure() {
        let q = Arc::new(CopyQueue::default());
        let e = Uuid::now_v7();
        let now = Instant::now();
        assert_eq!(q.push(request(e, 175_000)), Pushed::Queued);
        let (_, guard) = q.pop().unwrap();
        guard.finish(Some("different_copy"), now);
        assert_eq!(
            q.state(e, 175_000, None, now),
            Some(CopyState::Unavailable("different_copy"))
        );
        // Within the tolerance it is the same length; 10 s away it is not.
        assert_eq!(
            q.state(e, 176_500, None, now),
            Some(CopyState::Unavailable("different_copy"))
        );
        assert_eq!(q.state(e, 185_000, None, now), None);
        assert_eq!(q.state(Uuid::now_v7(), 175_000, None, now), None);
    }

    fn request_with(episode_id: Uuid, duration_ms: i64, url: Option<&str>) -> CopyRequest {
        CopyRequest {
            copy_url: url.map(str::to_owned),
            ..request(episode_id, duration_ms)
        }
    }

    fn fail(q: &Arc<CopyQueue>, req: CopyRequest, reason: &'static str, now: Instant) {
        assert_eq!(q.push(req), Pushed::Queued);
        q.pop().unwrap().1.finish(Some(reason), now);
    }

    #[test]
    fn failure_is_reported_to_its_url_only() {
        let q = Arc::new(CopyQueue::default());
        let e = Uuid::now_v7();
        let now = Instant::now();
        let (a, b) = ("http://x.test/a.mp3", "http://x.test/b.mp3");
        fail(&q, request_with(e, 175_000, Some(a)), "different_copy", now);
        assert_eq!(
            q.state(e, 175_000, Some(a), now),
            Some(CopyState::Unavailable("different_copy"))
        );
        assert_eq!(q.state(e, 175_000, Some(b), now), None);
        assert_eq!(q.state(e, 175_000, None, now), None);
    }

    #[test]
    fn failure_without_url_is_reported_to_requests_without_url_only() {
        let q = Arc::new(CopyQueue::default());
        let e = Uuid::now_v7();
        let now = Instant::now();
        fail(&q, request_with(e, 175_000, None), "not_aligned", now);
        assert_eq!(
            q.state(e, 175_000, None, now),
            Some(CopyState::Unavailable("not_aligned"))
        );
        assert_eq!(q.state(e, 175_000, Some("http://x.test/a.mp3"), now), None);
    }

    #[test]
    fn daily_cap_is_reported_to_all() {
        let q = Arc::new(CopyQueue::default());
        let e = Uuid::now_v7();
        let now = Instant::now();
        fail(
            &q,
            request_with(e, 175_000, Some("http://x.test/a.mp3")),
            "daily_cap",
            now,
        );
        let capped = Some(CopyState::Unavailable("daily_cap"));
        assert_eq!(q.state(e, 175_000, None, now), capped);
        assert_eq!(
            q.state(e, 175_000, Some("http://x.test/a.mp3"), now),
            capped
        );
        assert_eq!(
            q.state(e, 175_000, Some("http://x.test/b.mp3"), now),
            capped
        );
        assert_eq!(q.state(e, 190_000, None, now), None);
    }

    #[test]
    fn failure_expires() {
        let q = Arc::new(CopyQueue::default());
        let e = Uuid::now_v7();
        let now = Instant::now();
        assert_eq!(q.push(request(e, 175_000)), Pushed::Queued);
        q.pop().unwrap().1.finish(Some("failed"), now);
        assert!(q.state(e, 175_000, None, now + minutes(59)).is_some());
        assert_eq!(q.state(e, 175_000, None, now + minutes(61)), None);
        // finish drops expired failures of the episode.
        assert_eq!(q.push(request(e, 100_000)), Pushed::Queued);
        q.pop().unwrap().1.finish(None, now + minutes(61));
        assert!(q.inner().failures.is_empty());
    }

    #[test]
    fn finish_drops_expired_failures_of_other_episodes() {
        let q = Arc::new(CopyQueue::default());
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        let now = Instant::now();
        assert_eq!(q.push(request(a, 175_000)), Pushed::Queued);
        q.pop().unwrap().1.finish(Some("failed"), now);
        assert_eq!(q.inner().failures.len(), 1);
        assert_eq!(q.push(request(b, 100_000)), Pushed::Queued);
        q.pop().unwrap().1.finish(None, now + minutes(61));
        assert!(q.inner().failures.is_empty());
    }

    #[test]
    fn finish_without_remember_records_nothing() {
        let q = Arc::new(CopyQueue::default());
        let e = Uuid::now_v7();
        let now = Instant::now();
        assert_eq!(q.push(request(e, 175_000)), Pushed::Queued);
        q.pop().unwrap().1.finish(None, now);
        assert!(q.inner().failures.is_empty());
        assert_eq!(q.state(e, 175_000, None, now), None);
    }

    #[test]
    fn forget_drops_failures() {
        let q = Arc::new(CopyQueue::default());
        let e = Uuid::now_v7();
        let now = Instant::now();
        assert_eq!(q.push(request(e, 175_000)), Pushed::Queued);
        q.pop().unwrap().1.finish(Some("daily_cap"), now);
        assert!(q.state(e, 175_000, None, now).is_some());
        q.forget(e);
        assert_eq!(q.state(e, 175_000, None, now), None);
    }

    #[test]
    fn dropped_in_flight_frees_the_key() {
        let q = Arc::new(CopyQueue::default());
        let e = Uuid::now_v7();
        let now = Instant::now();
        assert_eq!(q.push(request(e, 175_000)), Pushed::Queued);
        let (_, guard) = q.pop().unwrap();
        drop(guard);
        assert_eq!(q.len(), 0);
        assert_eq!(q.state(e, 175_000, None, now), None);
        assert_eq!(q.push(request(e, 175_000)), Pushed::Queued);
    }
}
