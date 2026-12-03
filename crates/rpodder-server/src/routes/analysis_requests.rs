//! Analysis on request (docs/specs/analysis-requests-phase1.md):
//! `POST /api/2/me/analysis/requests` queues an episode, and optionally the
//! next 5, from the podcast page; [`analysis_views`] gives the per-episode
//! `analysis` object of `episodes.json`.
//!
//! Logs carry ids only, never URLs or titles. `requested_by` never leaves the
//! server: the `user_cap` reason says that some requester's budget is used
//! up, never whose.

use std::collections::{HashMap, HashSet};

use axum::{Extension, Json, body::Bytes, extract::State, http::StatusCode};
use chrono::{NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rpodder_core::repo::{AnalysisRepo, EpisodeRepo, SegmentRepo, SubscriptionRepo};
use rpodder_core::types::{
    AnalysisJob, Episode, EpisodeCandidate, JobOrigin, JobStatus, PRIORITY_BACKFILL,
    PRIORITY_PLAYING, PRIORITY_SOON, Podcast, REQUEST_RANK, is_analysable,
};

use crate::analysis::scheduler::LEARNING_EPISODES;
use crate::analysis::{self, AnalysisSettings, REQUEST_QUEUE_MAX, budget, metrics};
use crate::middleware::auth::AuthUser;
use crate::routes::segments::{find_episode, start_backfill};
use crate::state::AppState;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};

macro_rules! with_repo {
    ($state:expr, |$repo:ident| $body:expr) => {
        match &*$state.db {
            Db::Postgres(pool) => {
                let $repo = PgRepo::new(pool.clone());
                $body
            }
            Db::Sqlite(pool) => {
                let $repo = SqliteRepo::new(pool.clone());
                $body
            }
        }
    };
}

fn internal<E>(_: E) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

/// "Analyse this and the next 5": the most episodes after the clicked one.
const MAX_FOLLOWING: u8 = 5;

#[derive(Deserialize)]
struct RequestBody {
    podcast: String,
    episode: String,
    /// JSON integers only: `5.0`, `"5"` and `-1` fail `u8` deserialisation.
    #[serde(default)]
    following: u8,
}

/// 400 for a body that is not a JSON object with string `podcast` and
/// `episode`, or a `following` outside 0..=5. `Content-Type` is ignored.
fn parse_body(body: &[u8]) -> Result<RequestBody, StatusCode> {
    let parsed: RequestBody = serde_json::from_slice(body).map_err(|_| StatusCode::BAD_REQUEST)?;
    if parsed.following > MAX_FOLLOWING {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(parsed)
}

#[derive(Debug, Serialize)]
pub struct RequestResponse {
    pub result: &'static str,
    pub queued: u64,
    pub deferred: Option<Deferred>,
}

#[derive(Debug, Serialize)]
pub struct Deferred {
    pub reason: &'static str,
    pub resumes_at: String,
}

/// What [`enqueue_requested`] did.
struct Enqueued {
    queued: u64,
    clicked_has_job: bool,
    clicked_analysable: bool,
}

impl Enqueued {
    fn result(&self) -> &'static str {
        if self.queued > 0 {
            "queued"
        } else if !self.clicked_has_job && !self.clicked_analysable {
            "unsupported"
        } else {
            "already"
        }
    }
}

/// POST /api/2/me/analysis/requests
/// `{"podcast": "<feed url>", "episode": "<episode url>", "following": 5}`
pub async fn request_analysis(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    body: Bytes,
) -> Result<Json<RequestResponse>, StatusCode> {
    if !analysis::enabled(&state.config) {
        return Err(StatusCode::NOT_FOUND);
    }
    let req = parse_body(&body)?;
    let user_id = auth_user.0.id;
    let (podcast, episode) = find_episode(&state, user_id, &req.podcast, &req.episode).await?;
    let subscribed = with_repo!(state, |repo| {
        SubscriptionRepo::is_subscribed(&repo, user_id, podcast.id).await
    })
    .map_err(internal)?;
    if !subscribed {
        return Err(StatusCode::FORBIDDEN);
    }
    let waiting = with_repo!(state, |repo| {
        AnalysisRepo::queued_requests_for(&repo, user_id).await
    })
    .map_err(internal)?;
    if waiting >= REQUEST_QUEUE_MAX {
        metrics::record_request("limited");
        tracing::info!(%user_id, podcast_id = %podcast.id, episode_id = %episode.id,
            result = "limited", "analysis request refused");
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }

    let s = state.settings.analysis();
    let today = Utc::now().date_naive();
    // Before the backfill, so the first request on a podcast gets "soon" and
    // is charged even for its newest episodes.
    let enqueued = enqueue_requested(&state, user_id, &podcast, &episode, req.following).await?;
    start_backfill(&state, &podcast).await?;
    if enqueued.queued > 0 {
        analysis::notify_work();
    }
    let result = enqueued.result();
    let deferred = if result == "queued" {
        deferral(&state, &s, user_id, today).await?
    } else {
        None
    };
    metrics::record_request(if deferred.is_some() {
        "deferred"
    } else {
        result
    });
    tracing::info!(%user_id, podcast_id = %podcast.id, episode_id = %episode.id, result,
        queued = enqueued.queued, "analysis requested");
    Ok(Json(RequestResponse {
        result,
        queued: enqueued.queued,
        deferred,
    }))
}

/// Queue the clicked episode at "soon" unless it has a job (in any state: it
/// is not promoted) or can't be analysed, then the next `following` dated feed
/// episodes without a job at backfill level, in podcast order. All charged to
/// `user_id`.
async fn enqueue_requested(
    state: &AppState,
    user_id: Uuid,
    podcast: &Podcast,
    episode: &Episode,
    following: u8,
) -> Result<Enqueued, StatusCode> {
    let next: Vec<EpisodeCandidate> = if following == 0 {
        Vec::new()
    } else {
        with_repo!(state, |repo| {
            AnalysisRepo::episodes_after(&repo, podcast.id, episode.id, i64::from(following)).await
        })
        .map_err(internal)?
    };
    let ids: Vec<Uuid> = std::iter::once(episode.id)
        .chain(next.iter().map(|c| c.id))
        .collect();
    let with_job: HashSet<Uuid> = with_repo!(state, |repo| {
        AnalysisRepo::jobs_for_episodes(&repo, &ids).await
    })
    .map_err(internal)?
    .into_iter()
    .map(|j| j.episode_id)
    .collect();
    let primary = with_repo!(state, |repo| {
        EpisodeRepo::primary_urls(&repo, &[episode.id]).await
    })
    .map_err(internal)?
    .remove(&episode.id);
    let clicked_analysable = analysis::episode_analysable(podcast, episode, primary.as_deref());
    let clicked_has_job = with_job.contains(&episode.id);

    let mut queued = 0;
    if !clicked_has_job && clicked_analysable {
        let rank = (PRIORITY_SOON, REQUEST_RANK);
        queued += enqueue(
            state,
            podcast.id,
            episode.id,
            rank,
            user_id,
            JobOrigin::Request,
        )
        .await?;
    }
    for (i, c) in next.iter().enumerate() {
        let analysable = c.url.is_some() && is_analysable(c.mimetype.as_deref(), c.url.as_deref());
        if with_job.contains(&c.id) || !analysable {
            continue;
        }
        let rank = REQUEST_RANK - 1 - i64::try_from(i).unwrap_or(0);
        let rank = (PRIORITY_BACKFILL, rank);
        queued += enqueue(state, podcast.id, c.id, rank, user_id, JobOrigin::Request).await?;
    }
    Ok(Enqueued {
        queued,
        clicked_has_job,
        clicked_analysable,
    })
}

/// Enqueue one job charged to `user_id` (a request, or an Up next item); 1 if
/// inserted.
pub(crate) async fn enqueue(
    state: &AppState,
    podcast_id: Uuid,
    episode_id: Uuid,
    (priority, sort_rank): (i16, i64),
    user_id: Uuid,
    origin: JobOrigin,
) -> Result<u64, StatusCode> {
    let inserted = with_repo!(state, |repo| {
        AnalysisRepo::enqueue(
            &repo,
            episode_id,
            podcast_id,
            priority,
            sort_rank,
            origin,
            Some(user_id),
            Utc::now(),
        )
        .await
    })
    .map_err(internal)?;
    Ok(u64::from(inserted))
}

/// Why newly queued jobs won't run today, if they won't: the instance's
/// daily cap first (it stops claims before the user exclusion), then the
/// user's.
async fn deferral(
    state: &AppState,
    s: &AnalysisSettings,
    user_id: Uuid,
    today: NaiveDate,
) -> Result<Option<Deferred>, StatusCode> {
    let reason = if instance_capped(state, s, today).await? {
        Some("instance_cap")
    } else if s
        .user_cap_bytes
        .is_some_and(|cap| budget::used(user_id, today) >= cap)
    {
        Some("user_cap")
    } else {
        None
    };
    Ok(reason.map(|reason| Deferred {
        reason,
        resumes_at: analysis::resumes_at(today),
    }))
}

/// Whether the instance's daily download cap is reached.
async fn instance_capped(
    state: &AppState,
    s: &AnalysisSettings,
    today: NaiveDate,
) -> Result<bool, StatusCode> {
    let Some(cap) = s.daily_cap_bytes else {
        return Ok(false);
    };
    let used =
        with_repo!(state, |repo| AnalysisRepo::usage_for(&repo, today).await).map_err(internal)?;
    Ok(used >= cap)
}

// ---------------------------------------------------------------------------
// The `analysis` object of episodes.json
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AnalysisView {
    /// none | queued | running | waiting | learning | done | failed | unsupported
    pub state: &'static str,
    /// From a feed read, and its primary URL is audio.
    pub analysable: bool,
    /// learning, done: the episode's segment count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub segments: Option<i64>,
    /// failed, unsupported: the job's reason; waiting: `user_cap` or
    /// `instance_cap`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// waiting: the next 00:00 UTC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resumes_at: Option<String>,
}

/// What holds queued jobs back today.
struct Holds {
    instance_cap: bool,
    users_over: HashSet<Uuid>,
    resumes_at: String,
}

/// The view of one episode from its job (if any).
fn job_view(
    job: Option<&AnalysisJob>,
    analysable: bool,
    segments: i64,
    learning: bool,
    holds: &Holds,
) -> AnalysisView {
    let base = |state| AnalysisView {
        state,
        analysable,
        segments: None,
        reason: None,
        resumes_at: None,
    };
    let Some(job) = job else {
        return base("none");
    };
    match job.status {
        // Priority 1 runs whatever the caps, as in the worker.
        JobStatus::Queued if job.priority > PRIORITY_PLAYING => {
            let held_by_user = job
                .requested_by
                .is_some_and(|u| holds.users_over.contains(&u));
            let reason = if holds.instance_cap {
                Some("instance_cap")
            } else if held_by_user {
                Some("user_cap")
            } else {
                None
            };
            match reason {
                Some(reason) => AnalysisView {
                    reason: Some(reason.to_string()),
                    resumes_at: Some(holds.resumes_at.clone()),
                    ..base("waiting")
                },
                None => base("queued"),
            }
        }
        JobStatus::Queued => base("queued"),
        JobStatus::Running => base("running"),
        JobStatus::Done => AnalysisView {
            segments: Some(segments),
            ..base(if learning { "learning" } else { "done" })
        },
        JobStatus::Failed | JobStatus::Unsupported => AnalysisView {
            reason: job.reason.clone(),
            ..base(job.status.as_str())
        },
    }
}

/// The `analysis` view of each episode. `episodes`: each episode with its
/// primary URL (the `url` that `episodes.json` lists); `analysable` uses the
/// episode's media type and that URL. Four queries for the list:
/// `jobs_for_episodes`, `segment_counts`, `analysed_count`, and `usage_for`
/// only when some job is queued behind the caps.
pub async fn analysis_views(
    state: &AppState,
    s: &AnalysisSettings,
    today: NaiveDate,
    podcast: &Podcast,
    episodes: &[(&Episode, Option<&str>)],
) -> Result<HashMap<Uuid, AnalysisView>, StatusCode> {
    if episodes.is_empty() {
        return Ok(HashMap::new());
    }
    let ids: Vec<Uuid> = episodes.iter().map(|(e, _)| e.id).collect();
    let jobs: HashMap<Uuid, AnalysisJob> = with_repo!(state, |repo| {
        AnalysisRepo::jobs_for_episodes(&repo, &ids).await
    })
    .map_err(internal)?
    .into_iter()
    .map(|j| (j.episode_id, j))
    .collect();
    let counts = with_repo!(state, |repo| SegmentRepo::segment_counts(&repo, &ids).await)
        .map_err(internal)?;
    let analysed = with_repo!(state, |repo| {
        SegmentRepo::analysed_count(&repo, podcast.id).await
    })
    .map_err(internal)?;
    let held = jobs
        .values()
        .any(|j| j.status == JobStatus::Queued && j.priority > PRIORITY_PLAYING);
    let instance_cap = held && instance_capped(state, s, today).await?;
    let users_over = match s.user_cap_bytes {
        Some(cap) if held => budget::over_cap(today, cap).into_iter().collect(),
        _ => HashSet::new(),
    };
    let holds = Holds {
        instance_cap,
        users_over,
        resumes_at: analysis::resumes_at(today),
    };
    let learning = analysed < LEARNING_EPISODES;
    Ok(episodes
        .iter()
        .map(|(e, primary)| {
            let analysable = analysis::episode_analysable(podcast, e, *primary);
            let count = counts.get(&e.id).copied().unwrap_or(0);
            let view = job_view(jobs.get(&e.id), analysable, count, learning, &holds);
            (e.id, view)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(status: JobStatus, priority: i16, requested_by: Option<Uuid>) -> AnalysisJob {
        let now = Utc::now();
        AnalysisJob {
            episode_id: Uuid::now_v7(),
            podcast_id: Uuid::now_v7(),
            status,
            priority,
            sort_rank: 0,
            attempts: 0,
            not_before: now,
            lease_until: None,
            reason: None,
            analysed_duration_ms: None,
            enqueued_at: now,
            updated_at: now,
            origin: JobOrigin::Request,
            requested_by,
        }
    }

    fn holds(instance_cap: bool, users_over: &[Uuid]) -> Holds {
        Holds {
            instance_cap,
            users_over: users_over.iter().copied().collect(),
            resumes_at: "2026-12-02T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn body_parsing() {
        let ok = parse_body(br#"{"podcast": "p", "episode": "e", "following": 5}"#).unwrap();
        assert_eq!(
            (ok.podcast.as_str(), ok.episode.as_str(), ok.following),
            ("p", "e", 5)
        );
        assert_eq!(
            parse_body(br#"{"podcast": "p", "episode": "e"}"#)
                .unwrap()
                .following,
            0
        );
        for bad in [
            &b"nope"[..],
            br#"{"podcast": "p"}"#,
            br#"{"podcast": 1, "episode": "e"}"#,
            br#"{"podcast": "p", "episode": "e", "following": 6}"#,
            br#"{"podcast": "p", "episode": "e", "following": -1}"#,
            br#"{"podcast": "p", "episode": "e", "following": "5"}"#,
            br#"{"podcast": "p", "episode": "e", "following": 5.0}"#,
            br#"{"podcast": "p", "episode": "e", "following": 1.5}"#,
        ] {
            assert!(parse_body(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn analysis_views_instance_cap_wins() {
        let user = Uuid::now_v7();
        let queued = job(JobStatus::Queued, PRIORITY_SOON, Some(user));
        let view = job_view(Some(&queued), true, 0, false, &holds(true, &[user]));
        assert_eq!(view.state, "waiting");
        assert_eq!(view.reason.as_deref(), Some("instance_cap"));
        assert_eq!(view.resumes_at.as_deref(), Some("2026-12-02T00:00:00Z"));

        let view = job_view(Some(&queued), true, 0, false, &holds(false, &[user]));
        assert_eq!(view.reason.as_deref(), Some("user_cap"));
        // Another user's budget does not hold it.
        let view = job_view(
            Some(&queued),
            true,
            0,
            false,
            &holds(false, &[Uuid::now_v7()]),
        );
        assert_eq!(view.state, "queued");
        // Priority 1 runs whatever the caps.
        let playing = job(JobStatus::Queued, PRIORITY_PLAYING, Some(user));
        let view = job_view(Some(&playing), true, 0, false, &holds(true, &[user]));
        assert_eq!(view.state, "queued");
    }

    #[test]
    fn job_view_states() {
        let none = holds(false, &[]);
        assert_eq!(job_view(None, false, 0, false, &none).state, "none");
        let running = job(JobStatus::Running, PRIORITY_SOON, None);
        assert_eq!(
            job_view(Some(&running), true, 0, false, &none).state,
            "running"
        );
        let done = job(JobStatus::Done, PRIORITY_SOON, None);
        let view = job_view(Some(&done), true, 3, false, &none);
        assert_eq!((view.state, view.segments), ("done", Some(3)));
        let view = job_view(Some(&done), true, 0, true, &none);
        assert_eq!((view.state, view.segments), ("learning", Some(0)));
        let mut failed = job(JobStatus::Failed, PRIORITY_SOON, None);
        failed.reason = Some("http_404".to_string());
        let view = job_view(Some(&failed), true, 0, false, &none);
        assert_eq!(
            (view.state, view.reason.as_deref()),
            ("failed", Some("http_404"))
        );
    }
}
