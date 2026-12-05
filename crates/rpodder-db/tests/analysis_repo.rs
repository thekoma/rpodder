//! Repo tests for audio analysis (docs/specs/skip-segments-phase1.md,
//! "Verification criteria → rpodder-db").
//!
//! Each test is a generic function over a repo. `both!` runs it on an
//! in-memory SQLite database and, when `RPODDER_TEST_PG_URL` is set, on
//! PostgreSQL inside a fresh schema (dropped when the test passes), so the
//! global operations (`claim_next`, `stats`, `purge(None)`, …) see only the
//! test's own rows. Without the variable the PostgreSQL half is skipped.
//! The harness is in `common/mod.rs`.

#[macro_use]
mod common;

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{
    AnalysisRepo, CopyRepo, DeviceRepo, EpisodeActionRepo, EpisodeCacheRepo, EpisodeRepo,
    InstanceSettingsRepo, ListeningRepo, PodcastRepo, SegmentRepo, SubscriptionRepo, UserRepo,
};
use rpodder_core::types::*;
use rpodder_db::Db;
use rpodder_db::postgres::PgRepo;
use rpodder_db::sqlite::SqliteRepo;

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

/// How a timestamp is spelled in a SQLite `episodes.created_at` column.
#[derive(Clone, Copy)]
enum Style {
    /// The migration default: `strftime('%Y-%m-%dT%H:%M:%fZ')`.
    Default,
    /// `DateTime::to_rfc3339()`, as the repo code writes it.
    Rfc3339,
    /// `datetime('now')`: a space instead of `T`, no zone.
    Space,
}

/// Backend-specific SQL for setups the repo traits do not cover. The SQL is
/// built from test-controlled values only.
trait Raw {
    async fn exec(&self, sql: String);
    async fn count(&self, sql: String) -> i64;
    async fn set_created_at(&self, episode: Uuid, at: DateTime<Utc>, style: Style);
    async fn migrate_again(&self);
    /// The backend's `.down.sql` files of migrations 012 to 009, in that order.
    async fn run_request_downs(&self);
    async fn column_exists(&self, table: &str, column: &str) -> bool;
}

impl Raw for SqliteRepo {
    async fn exec(&self, sql: String) {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&self.pool)
            .await
            .unwrap();
    }

    async fn count(&self, sql: String) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn set_created_at(&self, episode: Uuid, at: DateTime<Utc>, style: Style) {
        let text = match style {
            Style::Default => at.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
            Style::Rfc3339 => at.to_rfc3339(),
            Style::Space => at.format("%Y-%m-%d %H:%M:%S").to_string(),
        };
        self.exec(format!(
            "UPDATE episodes SET created_at = '{text}' WHERE id = '{episode}'"
        ))
        .await;
    }

    async fn migrate_again(&self) {
        Db::Sqlite(self.pool.clone()).migrate().await.unwrap();
    }

    async fn run_request_downs(&self) {
        for down in [
            include_str!("../../../migrations/sqlite/012_analysis_requests_backfill.down.sql"),
            include_str!("../../../migrations/sqlite/011_fingerprints_last_used.down.sql"),
            include_str!("../../../migrations/sqlite/010_analysis_jobs_requested_by.down.sql"),
            include_str!("../../../migrations/sqlite/009_analysis_jobs_origin.down.sql"),
        ] {
            sqlx::raw_sql(down).execute(&self.pool).await.unwrap();
        }
    }

    async fn column_exists(&self, table: &str, column: &str) -> bool {
        sqlx::query_scalar("SELECT COUNT(*) > 0 FROM pragma_table_info(?) WHERE name = ?")
            .bind(table)
            .bind(column)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

impl Raw for PgRepo {
    async fn exec(&self, sql: String) {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&self.pool)
            .await
            .unwrap();
    }

    async fn count(&self, sql: String) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn set_created_at(&self, episode: Uuid, at: DateTime<Utc>, _style: Style) {
        self.exec(format!(
            "UPDATE episodes SET created_at = '{}' WHERE id = '{episode}'",
            at.to_rfc3339()
        ))
        .await;
    }

    async fn migrate_again(&self) {
        Db::Postgres(self.pool.clone()).migrate().await.unwrap();
    }

    async fn run_request_downs(&self) {
        for down in [
            include_str!("../../../migrations/postgresql/012_analysis_requests_backfill.down.sql"),
            include_str!("../../../migrations/postgresql/011_fingerprints_last_used.down.sql"),
            include_str!("../../../migrations/postgresql/010_analysis_jobs_requested_by.down.sql"),
            include_str!("../../../migrations/postgresql/009_analysis_jobs_origin.down.sql"),
        ] {
            sqlx::raw_sql(down).execute(&self.pool).await.unwrap();
        }
    }

    async fn column_exists(&self, table: &str, column: &str) -> bool {
        sqlx::query_scalar(
            "SELECT COUNT(*) > 0 FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = $1 AND column_name = $2",
        )
        .bind(table)
        .bind(column)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
}

trait Repo:
    AnalysisRepo
    + CopyRepo
    + SegmentRepo
    + EpisodeRepo
    + PodcastRepo
    + UserRepo
    + DeviceRepo
    + SubscriptionRepo
    + ListeningRepo
    + EpisodeActionRepo
    + InstanceSettingsRepo
    + EpisodeCacheRepo
    + Raw
{
}

impl<T> Repo for T where
    T: AnalysisRepo
        + CopyRepo
        + SegmentRepo
        + EpisodeRepo
        + PodcastRepo
        + UserRepo
        + DeviceRepo
        + SubscriptionRepo
        + ListeningRepo
        + EpisodeActionRepo
        + InstanceSettingsRepo
        + EpisodeCacheRepo
        + Raw
{
}

both!(
    analysis_tables_and_migration_rerun,
    enqueue_promote_and_delete,
    claim_order_and_max_priority,
    claim_reclaims_expired_lease_then_crashes,
    concurrent_claims_never_share_a_job,
    lease_token_checks,
    finish_job_rules,
    reset_running_rules,
    requeue_outdated_rules,
    queued_or_running_counts,
    usage_ledger,
    marker_and_subscribed_podcasts,
    fingerprinted_podcasts_lists_each_once,
    episode_candidates_order_and_filters,
    drop_queued_for_unsubscribed_rules,
    store_fingerprint_rules,
    prune_returns_deleted_and_partners,
    lookup_postings_rules,
    matches_both_orientations,
    segments_rules,
    requeue_scope,
    purge_one_and_all,
    stats_rules,
    subscriptions_and_episode_lookup,
    reports_add_remove_and_suppression,
    reports_cascade_with_user_and_segment,
    reports_follow_segment_identity,
    recent_reports_rules,
    store_copy_round_trips_json,
    store_copy_none_without_fingerprint,
    store_copy_replaces_same_length,
    store_copy_keeps_four,
    store_copy_slotless_does_not_replace_slot_copy,
    store_copy_eviction_keeps_slot_copies,
    store_copy_never_evicts_the_new_copy,
    copies_cascade_with_fingerprint,
    primary_slots_concatenates,
    analysed_content_length_reads_fingerprint,
    enqueue_stores_origin_and_requester,
    claim_next_skips_excluded_users_except_playing,
    finish_job_clears_requester_on_terminal_only,
    requeue_sets_origin_requeue,
    jobs_for_episodes_returns_listed,
    episodes_after_ascending_ties_and_undated,
    peer_fingerprints_nearest_by_release,
    peer_fingerprints_undated_target_newest_first,
    prune_keeps_newest_then_recently_used,
    prune_removes_unused_outside_newest,
    prune_all_podcasts_when_none,
    segment_counts_counts_per_episode,
    podcast_cuts_rules,
    cut_rows_rules,
    list_for_podcast_breaks_ties_by_created_at,
    migrations_down_then_up_on_existing_rows,
    matches_for_returns_other_start,
    listening_add_skips_upserts,
    listening_data_reads_stretches_and_skips,
    instance_settings_apply_and_list,
    cache_entry_claim,
    cache_entry_guards,
    cache_entry_adopt,
    cache_eviction_queries_and_usage,
    cache_entry_prefetch_claims,
);

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

const LEASE_MIN: i64 = 45;

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap()
}

fn mins(m: i64) -> Duration {
    Duration::minutes(m)
}

fn year(y: i32) -> Option<DateTime<Utc>> {
    Some(Utc.with_ymd_and_hms(y, 6, 1, 0, 0, 0).unwrap())
}

/// An `unused_before` that no fingerprint is older than.
fn long_ago() -> DateTime<Utc> {
    t0() - Duration::days(3_650)
}

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()
}

async fn podcast<R: Repo>(r: &R, subscribers: i64) -> Podcast {
    let url = format!("https://feeds.example.com/{}.xml", Uuid::now_v7());
    let (p, _) = PodcastRepo::get_or_create_for_url(r, &url).await.unwrap();
    r.exec(format!(
        "UPDATE podcasts SET subscribers = {subscribers} WHERE id = '{}'",
        p.id
    ))
    .await;
    PodcastRepo::find_by_id(r, p.id).await.unwrap().unwrap()
}

/// An episode whose title is still its URL, as an action upload creates it.
async fn bare_episode<R: Repo>(r: &R, podcast: Uuid) -> (Episode, String) {
    let url = format!("https://media.example.com/{}.mp3", Uuid::now_v7());
    let (ep, created) = EpisodeRepo::get_or_create_for_url(r, podcast, &url)
        .await
        .unwrap();
    assert!(created);
    (ep, url)
}

async fn episode<R: Repo>(r: &R, podcast: Uuid, released: Option<DateTime<Utc>>) -> Episode {
    let (mut ep, _) = bare_episode(r, podcast).await;
    ep.title = format!("Episode {}", ep.id);
    ep.released = released;
    ep.mimetype = Some("audio/mpeg".to_string());
    EpisodeRepo::update(r, &ep).await.unwrap();
    ep
}

async fn job<R: Repo>(r: &R, episode: Uuid) -> AnalysisJob {
    r.job_for_episode(episode)
        .await
        .unwrap()
        .expect("job exists")
}

async fn claim<R: Repo>(r: &R, now: DateTime<Utc>, max_priority: i16) -> Option<AnalysisJob> {
    r.claim_next(now, now + mins(LEASE_MIN), max_priority, &[])
        .await
        .unwrap()
}

fn outcome(status: JobStatus, reason: Option<&str>) -> JobOutcome {
    JobOutcome {
        status,
        reason: reason.map(str::to_string),
        not_before: None,
        analysed_duration_ms: if status == JobStatus::Done {
            Some(150_000)
        } else {
            None
        },
    }
}

fn new_fp(ep: &Episode, private: bool, version: i16) -> NewFingerprint {
    NewFingerprint {
        episode_id: ep.id,
        podcast_id: ep.podcast_id,
        private,
        algo_version: version,
        duration_ms: 150_000,
        content_length: Some(2_400_000),
        etag: Some("\"abc\"".to_string()),
        fingerprint: vec![1, 0, 0, 0, 2, 0, 0, 0, 0xff, 0xff, 0xff, 0xff],
        energy: vec![0, 46, 96],
    }
}

/// Claims the episode's job alone at priority 1 and ends it with `status`,
/// returning the claimed attempts token. Other queued jobs of a test sit at
/// priority 2 or above, so they are never claimed here.
async fn run_job<R: Repo>(
    r: &R,
    ep: &Episode,
    status: JobStatus,
    reason: Option<&str>,
    at: DateTime<Utc>,
) -> i32 {
    assert!(
        r.enqueue(
            ep.id,
            ep.podcast_id,
            PRIORITY_PLAYING,
            0,
            JobOrigin::Playing,
            None,
            at
        )
        .await
        .unwrap()
    );
    let j = claim(r, at, PRIORITY_PLAYING).await.expect("claimable");
    assert_eq!(j.episode_id, ep.id);
    if status != JobStatus::Running {
        assert!(
            r.finish_job(ep.id, j.attempts, &outcome(status, reason), at)
                .await
                .unwrap()
        );
    }
    j.attempts
}

/// The worker's normal path: claim, store a fingerprint, finish `done`.
async fn fingerprint<R: Repo>(
    r: &R,
    ep: &Episode,
    private: bool,
    version: i16,
    postings: &[(i64, i32)],
) -> i64 {
    fingerprint_at(r, ep, private, version, postings, t0()).await
}

/// `fingerprint` at `at`, which is also the stored `last_used_at`.
async fn fingerprint_at<R: Repo>(
    r: &R,
    ep: &Episode,
    private: bool,
    version: i16,
    postings: &[(i64, i32)],
    at: DateTime<Utc>,
) -> i64 {
    assert!(
        r.enqueue(
            ep.id,
            ep.podcast_id,
            PRIORITY_PLAYING,
            0,
            JobOrigin::Playing,
            None,
            at
        )
        .await
        .unwrap()
    );
    let j = claim(r, at, PRIORITY_PLAYING).await.expect("claimable");
    assert_eq!(j.episode_id, ep.id);
    let id = r
        .store_fingerprint(&new_fp(ep, private, version), postings, j.attempts, at)
        .await
        .unwrap()
        .expect("job is current")
        .id;
    assert!(
        r.finish_job(ep.id, j.attempts, &outcome(JobStatus::Done, None), at)
            .await
            .unwrap()
    );
    id
}

fn fp_match(fp_a: i64, fp_b: i64, a: (i32, i32), b: (i32, i32)) -> FingerprintMatch {
    FingerprintMatch {
        fp_a,
        fp_b,
        a_start: a.0,
        a_end: a.1,
        b_start: b.0,
        b_end: b.1,
    }
}

fn view(m: &MatchView) -> (i32, i32, i32, i64, Uuid, Uuid, bool) {
    (
        m.start,
        m.end,
        m.other_start,
        m.other_fp,
        m.other_episode,
        m.other_podcast,
        m.other_private,
    )
}

fn posting(p: &Posting) -> (i64, i64, i32, Uuid) {
    (p.key, p.fp_id, p.item, p.podcast_id)
}

fn seg(
    episode: Uuid,
    start_ms: i64,
    end_ms: i64,
    kind: SegmentKind,
    version: i16,
) -> EpisodeSegment {
    EpisodeSegment {
        id: Uuid::now_v7(),
        episode_id: episode,
        start_ms,
        end_ms,
        kind,
        confidence: 0.875,
        algo_version: version,
        created_at: t0() + Duration::microseconds(123_456),
    }
}

type SegTuple = (Uuid, Uuid, i64, i64, SegmentKind, f32, i16, DateTime<Utc>);

fn seg_tuple(s: &EpisodeSegment) -> SegTuple {
    (
        s.id,
        s.episode_id,
        s.start_ms,
        s.end_ms,
        s.kind,
        s.confidence,
        s.algo_version,
        s.created_at,
    )
}

async fn segments<R: Repo>(r: &R, episode: Uuid) -> Vec<SegTuple> {
    SegmentRepo::list_for_episode(r, episode)
        .await
        .unwrap()
        .iter()
        .map(seg_tuple)
        .collect()
}

// ---------------------------------------------------------------------------
// Migration
// ---------------------------------------------------------------------------

async fn analysis_tables_and_migration_rerun<R: Repo>(r: &R) {
    r.migrate_again().await;
    for table in [
        "analysis_jobs",
        "analysis_podcasts",
        "analysis_usage",
        "episode_fingerprints",
        "fingerprint_postings",
        "fingerprint_matches",
        "episode_segments",
        "segment_reports",
    ] {
        assert_eq!(r.count(format!("SELECT COUNT(*) FROM {table}")).await, 0);
    }
}

// ---------------------------------------------------------------------------
// Queue
// ---------------------------------------------------------------------------

async fn enqueue_promote_and_delete<R: Repo>(r: &R) {
    let p = podcast(r, 2).await;
    let e = episode(r, p.id, year(2024)).await;

    assert!(
        r.enqueue(
            e.id,
            p.id,
            PRIORITY_BACKFILL,
            2,
            JobOrigin::Backfill,
            None,
            t0()
        )
        .await
        .unwrap()
    );
    assert!(
        !r.enqueue(
            e.id,
            p.id,
            PRIORITY_PLAYING,
            0,
            JobOrigin::Playing,
            None,
            t0() + mins(1)
        )
        .await
        .unwrap(),
        "a second enqueue changes nothing"
    );
    let j = job(r, e.id).await;
    assert_eq!(j.podcast_id, p.id);
    assert_eq!(j.status, JobStatus::Queued);
    assert_eq!(
        (j.priority, j.sort_rank, j.attempts),
        (PRIORITY_BACKFILL, 2, 0)
    );
    assert_eq!(
        (j.not_before, j.enqueued_at, j.updated_at),
        (t0(), t0(), t0())
    );
    assert!(j.lease_until.is_none() && j.reason.is_none() && j.analysed_duration_ms.is_none());

    assert!(
        !r.promote(e.id, PRIORITY_LOW).await.unwrap(),
        "never demotes"
    );
    assert!(r.promote(e.id, PRIORITY_PLAYING).await.unwrap());
    assert!(!r.promote(e.id, PRIORITY_PLAYING).await.unwrap());
    assert_eq!(job(r, e.id).await.priority, PRIORITY_PLAYING);

    let other = episode(r, p.id, year(2023)).await;
    assert!(
        r.enqueue(
            other.id,
            p.id,
            PRIORITY_LOW,
            0,
            JobOrigin::Requeue,
            None,
            t0()
        )
        .await
        .unwrap()
    );
    let claimed = claim(r, t0(), PRIORITY_LOW).await.unwrap();
    assert_eq!(claimed.episode_id, e.id);
    assert!(
        !r.promote(e.id, PRIORITY_PLAYING).await.unwrap(),
        "only queued jobs are promoted"
    );

    assert!(r.job_for_episode(Uuid::now_v7()).await.unwrap().is_none());
    r.delete_job(e.id).await.unwrap();
    assert!(r.job_for_episode(e.id).await.unwrap().is_none());
    assert!(r.job_for_episode(other.id).await.unwrap().is_some());

    let missing = r
        .enqueue(
            Uuid::now_v7(),
            p.id,
            PRIORITY_NEW,
            0,
            JobOrigin::New,
            None,
            t0(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(missing, AppError::Conflict(_)),
        "an FK violation is a conflict: {missing:?}"
    );
}

async fn claim_order_and_max_priority<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let mut eps = Vec::new();
    for _ in 0..5 {
        eps.push(episode(r, p.id, year(2024)).await);
    }
    let [a, b, c, d, e] = [&eps[0], &eps[1], &eps[2], &eps[3], &eps[4]];
    r.enqueue(
        a.id,
        p.id,
        PRIORITY_BACKFILL,
        5,
        JobOrigin::Backfill,
        None,
        t0(),
    )
    .await
    .unwrap();
    r.enqueue(
        b.id,
        p.id,
        PRIORITY_BACKFILL,
        10,
        JobOrigin::Backfill,
        None,
        t0(),
    )
    .await
    .unwrap();
    r.enqueue(
        c.id,
        p.id,
        PRIORITY_NEW,
        0,
        JobOrigin::New,
        None,
        t0() + mins(1),
    )
    .await
    .unwrap();
    r.enqueue(
        d.id,
        p.id,
        PRIORITY_BACKFILL,
        10,
        JobOrigin::Backfill,
        None,
        t0() - mins(1),
    )
    .await
    .unwrap();
    r.enqueue(
        e.id,
        p.id,
        PRIORITY_LOW,
        100,
        JobOrigin::Requeue,
        None,
        t0(),
    )
    .await
    .unwrap();

    let now = t0() + mins(2);
    assert!(claim(r, now, PRIORITY_PLAYING).await.is_none());
    // priority ASC, then sort_rank DESC, then enqueued_at ASC
    for expected in [c, d, b, a] {
        let j = claim(r, now, PRIORITY_BACKFILL).await.expect("a job");
        assert_eq!(j.episode_id, expected.id);
        assert_eq!(j.status, JobStatus::Running);
        assert_eq!(j.attempts, 1);
        assert_eq!(j.lease_until, Some(now + mins(LEASE_MIN)));
        assert_eq!(j.updated_at, now);
    }
    assert!(
        claim(r, now, PRIORITY_BACKFILL).await.is_none(),
        "priority 4 is above the limit"
    );
    assert_eq!(claim(r, now, PRIORITY_LOW).await.unwrap().episode_id, e.id);
    assert!(
        claim(r, now, PRIORITY_LOW).await.is_none(),
        "never claims twice"
    );

    // A retry is not claimable before its not_before.
    let retry = JobOutcome {
        status: JobStatus::Queued,
        reason: Some("network".to_string()),
        not_before: Some(now + mins(10)),
        analysed_duration_ms: None,
    };
    assert!(r.finish_job(c.id, 1, &retry, now).await.unwrap());
    assert!(claim(r, now + mins(5), PRIORITY_LOW).await.is_none());
    let again = claim(r, now + mins(11), PRIORITY_LOW).await.unwrap();
    assert_eq!((again.episode_id, again.attempts), (c.id, 2));
}

async fn claim_reclaims_expired_lease_then_crashes<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    r.enqueue(e.id, p.id, PRIORITY_NEW, 0, JobOrigin::New, None, t0())
        .await
        .unwrap();

    assert_eq!(claim(r, t0(), PRIORITY_LOW).await.unwrap().attempts, 1);
    assert!(
        claim(r, t0() + mins(10), PRIORITY_LOW).await.is_none(),
        "the lease still holds"
    );
    let second = claim(r, t0() + mins(46), PRIORITY_LOW).await.unwrap();
    assert_eq!((second.episode_id, second.attempts), (e.id, 2));
    let third = claim(r, t0() + mins(92), PRIORITY_LOW).await.unwrap();
    assert_eq!(third.attempts, 3);

    let at = t0() + mins(140);
    assert!(claim(r, at, PRIORITY_LOW).await.is_none());
    let j = job(r, e.id).await;
    assert_eq!(j.status, JobStatus::Failed);
    assert_eq!(j.reason.as_deref(), Some("crashed"));
    assert_eq!((j.lease_until, j.updated_at, j.attempts), (None, at, 3));
}

async fn concurrent_claims_never_share_a_job<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let mut expected = HashSet::new();
    for _ in 0..4 {
        let e = episode(r, p.id, year(2024)).await;
        r.enqueue(e.id, p.id, PRIORITY_NEW, 0, JobOrigin::New, None, t0())
            .await
            .unwrap();
        expected.insert(e.id);
    }
    let (a, b, c, d, e, f) = tokio::join!(
        claim(r, t0(), PRIORITY_LOW),
        claim(r, t0(), PRIORITY_LOW),
        claim(r, t0(), PRIORITY_LOW),
        claim(r, t0(), PRIORITY_LOW),
        claim(r, t0(), PRIORITY_LOW),
        claim(r, t0(), PRIORITY_LOW),
    );
    let claimed: Vec<Uuid> = [a, b, c, d, e, f]
        .into_iter()
        .flatten()
        .map(|j| j.episode_id)
        .collect();
    assert_eq!(claimed.len(), 4, "{claimed:?}");
    assert_eq!(claimed.into_iter().collect::<HashSet<_>>(), expected);
}

async fn lease_token_checks<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    r.enqueue(e.id, p.id, PRIORITY_NEW, 0, JobOrigin::New, None, t0())
        .await
        .unwrap();
    assert_eq!(claim(r, t0(), PRIORITY_LOW).await.unwrap().attempts, 1);

    assert!(r.renew_lease(e.id, 1, t0() + mins(60)).await.unwrap());
    assert_eq!(job(r, e.id).await.lease_until, Some(t0() + mins(60)));
    assert!(!r.renew_lease(e.id, 2, t0() + mins(70)).await.unwrap());
    assert_eq!(job(r, e.id).await.lease_until, Some(t0() + mins(60)));
    assert!(r.job_is_current(e.id, 1).await.unwrap());
    assert!(!r.job_is_current(e.id, 2).await.unwrap());
    assert!(!r.job_is_current(Uuid::now_v7(), 1).await.unwrap());

    // Another worker reclaims the job after the lease: the old token is lost.
    let reclaimed = claim(r, t0() + mins(61), PRIORITY_LOW).await.unwrap();
    assert_eq!(reclaimed.attempts, 2);
    assert!(!r.job_is_current(e.id, 1).await.unwrap());
    assert!(!r.renew_lease(e.id, 1, t0() + mins(200)).await.unwrap());
    assert!(r.job_is_current(e.id, 2).await.unwrap());

    assert!(
        r.finish_job(e.id, 2, &outcome(JobStatus::Done, None), t0() + mins(62))
            .await
            .unwrap()
    );
    assert!(
        !r.job_is_current(e.id, 2).await.unwrap(),
        "done is not running"
    );
    assert!(!r.renew_lease(e.id, 2, t0() + mins(200)).await.unwrap());
}

async fn finish_job_rules<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    r.enqueue(e.id, p.id, PRIORITY_NEW, 0, JobOrigin::New, None, t0())
        .await
        .unwrap();
    claim(r, t0(), PRIORITY_LOW).await.unwrap();

    assert!(
        !r.finish_job(e.id, 2, &outcome(JobStatus::Done, None), t0())
            .await
            .unwrap(),
        "a stale token is dropped"
    );
    assert_eq!(job(r, e.id).await.status, JobStatus::Running);

    let retry = JobOutcome {
        status: JobStatus::Queued,
        reason: Some("network".to_string()),
        not_before: Some(t0() + mins(10)),
        analysed_duration_ms: Some(149_000),
    };
    assert!(r.finish_job(e.id, 1, &retry, t0() + mins(1)).await.unwrap());
    let j = job(r, e.id).await;
    assert_eq!(j.status, JobStatus::Queued);
    assert_eq!(j.reason.as_deref(), Some("network"));
    assert_eq!(j.not_before, t0() + mins(10), "a retry sets not_before");
    assert_eq!((j.lease_until, j.updated_at), (None, t0() + mins(1)));
    assert_eq!((j.attempts, j.analysed_duration_ms), (1, Some(149_000)));
    assert!(
        !r.finish_job(e.id, 1, &retry, t0() + mins(2)).await.unwrap(),
        "a queued job is not finished"
    );

    let again = claim(r, t0() + mins(10), PRIORITY_LOW).await.unwrap();
    assert_eq!(again.attempts, 2);
    let done = JobOutcome {
        status: JobStatus::Done,
        reason: None,
        not_before: None,
        analysed_duration_ms: None,
    };
    assert!(r.finish_job(e.id, 2, &done, t0() + mins(12)).await.unwrap());
    let j = job(r, e.id).await;
    assert_eq!(j.status, JobStatus::Done);
    assert_eq!(j.reason, None);
    assert_eq!(
        j.analysed_duration_ms,
        Some(149_000),
        "None keeps the stored duration"
    );
    assert_eq!(j.not_before, t0() + mins(10), "None keeps not_before");
}

async fn reset_running_rules<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let [a, b, c] = [
        episode(r, p.id, year(2024)).await,
        episode(r, p.id, year(2024)).await,
        episode(r, p.id, year(2024)).await,
    ];
    // b reaches its 3rd attempt through two expired one-minute leases.
    r.enqueue(
        b.id,
        p.id,
        PRIORITY_PLAYING,
        0,
        JobOrigin::Playing,
        None,
        t0(),
    )
    .await
    .unwrap();
    for (at, attempts) in [(0, 1), (2, 2), (4, 3)] {
        let now = t0() + mins(at);
        let j = r
            .claim_next(now, now + mins(1), PRIORITY_PLAYING, &[])
            .await
            .unwrap()
            .unwrap();
        assert_eq!((j.episode_id, j.attempts), (b.id, attempts));
    }
    r.enqueue(
        a.id,
        p.id,
        PRIORITY_PLAYING,
        0,
        JobOrigin::Playing,
        None,
        t0() + mins(4),
    )
    .await
    .unwrap();
    assert_eq!(
        claim(r, t0() + mins(4), PRIORITY_PLAYING)
            .await
            .unwrap()
            .episode_id,
        a.id
    );
    r.enqueue(
        c.id,
        p.id,
        PRIORITY_NEW,
        0,
        JobOrigin::New,
        None,
        t0() + mins(4),
    )
    .await
    .unwrap();

    assert_eq!(r.reset_running(t0() + mins(6)).await.unwrap(), 2);
    let ja = job(r, a.id).await;
    assert_eq!(ja.status, JobStatus::Queued);
    assert_eq!(
        (ja.lease_until, ja.attempts, ja.updated_at),
        (None, 1, t0() + mins(6))
    );
    let jb = job(r, b.id).await;
    assert_eq!(jb.status, JobStatus::Failed);
    assert_eq!(jb.reason.as_deref(), Some("crashed"));
    let jc = job(r, c.id).await;
    assert_eq!(
        (jc.status, jc.updated_at),
        (JobStatus::Queued, t0() + mins(4))
    );
    assert_eq!(r.reset_running(t0() + mins(7)).await.unwrap(), 0);
}

async fn requeue_outdated_rules<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let old_fp = episode(r, p.id, year(2021)).await;
    let old_seg = episode(r, p.id, year(2022)).await;
    let current = episode(r, p.id, year(2023)).await;
    let failed = episode(r, p.id, year(2024)).await;

    fingerprint(r, &old_fp, false, 0, &[]).await;
    fingerprint(r, &old_seg, false, 1, &[]).await;
    r.replace_for_episode(
        old_seg.id,
        &[seg(old_seg.id, 0, 9_000, SegmentKind::Intro, 0)],
    )
    .await
    .unwrap();
    fingerprint(r, &current, false, 1, &[]).await;
    r.replace_for_episode(
        current.id,
        &[seg(current.id, 0, 9_000, SegmentKind::Intro, 1)],
    )
    .await
    .unwrap();
    r.enqueue(
        failed.id,
        p.id,
        PRIORITY_PLAYING,
        0,
        JobOrigin::Playing,
        None,
        t0(),
    )
    .await
    .unwrap();
    let j = claim(r, t0(), PRIORITY_PLAYING).await.unwrap();
    r.store_fingerprint(&new_fp(&failed, false, 0), &[], j.attempts, t0())
        .await
        .unwrap()
        .unwrap();
    r.finish_job(
        failed.id,
        j.attempts,
        &outcome(JobStatus::Failed, Some("decode_error")),
        t0(),
    )
    .await
    .unwrap();

    let at = t0() + mins(1);
    assert_eq!(r.requeue_outdated(1, at).await.unwrap(), 2);
    for e in [&old_fp, &old_seg] {
        let j = job(r, e.id).await;
        assert_eq!(j.status, JobStatus::Queued);
        assert_eq!(
            (j.priority, j.attempts, j.not_before),
            (PRIORITY_LOW, 0, at)
        );
        assert!(j.reason.is_none() && j.lease_until.is_none());
    }
    assert_eq!(job(r, current.id).await.status, JobStatus::Done);
    assert_eq!(job(r, failed.id).await.status, JobStatus::Failed);
}

async fn queued_or_running_counts<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let q = podcast(r, 1).await;
    let done = episode(r, p.id, year(2020)).await;
    let failed = episode(r, p.id, year(2021)).await;
    let running = episode(r, p.id, year(2022)).await;
    let queued = episode(r, p.id, year(2023)).await;
    let other = episode(r, q.id, year(2023)).await;

    run_job(r, &done, JobStatus::Done, None, t0()).await;
    run_job(r, &failed, JobStatus::Failed, Some("http_404"), t0()).await;
    run_job(r, &running, JobStatus::Running, None, t0()).await;
    r.enqueue(queued.id, p.id, PRIORITY_NEW, 0, JobOrigin::New, None, t0())
        .await
        .unwrap();
    r.enqueue(other.id, q.id, PRIORITY_NEW, 0, JobOrigin::New, None, t0())
        .await
        .unwrap();

    assert_eq!(r.queued_or_running_for_podcast(p.id).await.unwrap(), 2);
    assert_eq!(r.queued_or_running_for_podcast(q.id).await.unwrap(), 1);
    assert_eq!(
        r.queued_or_running_for_podcast(Uuid::now_v7())
            .await
            .unwrap(),
        0
    );
}

// ---------------------------------------------------------------------------
// Scheduling
// ---------------------------------------------------------------------------

async fn usage_ledger<R: Repo>(r: &R) {
    let d1 = day();
    let d2 = d1.succ_opt().unwrap();
    assert_eq!(r.usage_for(d1).await.unwrap(), 0);
    r.add_usage(d1, 100).await.unwrap();
    r.add_usage(d1, 50).await.unwrap();
    r.add_usage(d2, 7).await.unwrap();
    assert_eq!(r.usage_for(d1).await.unwrap(), 150);
    assert_eq!(r.usage_for(d2).await.unwrap(), 7);
    assert_eq!(r.usage_for(d2.succ_opt().unwrap()).await.unwrap(), 0);
}

async fn marker_and_subscribed_podcasts<R: Repo>(r: &R) {
    let p = podcast(r, 3).await;
    let unsubscribed = podcast(r, 0).await;
    let s = podcast(r, 1).await;

    assert_eq!(r.analysis_started_at(p.id).await.unwrap(), None);
    r.mark_analysis_started(p.id, t0()).await.unwrap();
    assert_eq!(r.analysis_started_at(p.id).await.unwrap(), Some(t0()));
    r.mark_analysis_started(p.id, t0() + mins(5)).await.unwrap();
    assert_eq!(
        r.analysis_started_at(p.id).await.unwrap(),
        Some(t0()),
        "the first marker stays"
    );

    let subscribed = r.subscribed_podcasts().await.unwrap();
    assert_eq!(subscribed, vec![(p.id, 3), (s.id, 1)]);
    assert!(!subscribed.iter().any(|(id, _)| *id == unsubscribed.id));
}

async fn fingerprinted_podcasts_lists_each_once<R: Repo>(r: &R) {
    assert!(r.fingerprinted_podcasts().await.unwrap().is_empty());
    // Nobody subscribes to `orphan` any more; it still has fingerprints.
    let orphan = podcast(r, 0).await;
    let busy = podcast(r, 2).await;
    let bare = podcast(r, 1).await;
    fingerprint(r, &episode(r, orphan.id, year(2024)).await, false, 1, &[]).await;
    fingerprint(r, &episode(r, busy.id, year(2023)).await, false, 1, &[]).await;
    fingerprint(r, &episode(r, busy.id, year(2024)).await, false, 1, &[]).await;
    episode(r, bare.id, year(2024)).await;

    let listed = r.fingerprinted_podcasts().await.unwrap();
    assert_eq!(listed.len(), 2, "each podcast once: {listed:?}");
    assert_eq!(
        listed.into_iter().collect::<HashSet<_>>(),
        HashSet::from([orphan.id, busy.id])
    );
}

async fn episode_candidates_order_and_filters<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let new = episode(r, p.id, year(2024)).await;
    let old = episode(r, p.id, year(2020)).await;
    let undated_newer = episode(r, p.id, None).await;
    let undated_older = episode(r, p.id, None).await;
    // Each field a feed read sets is enough on its own: only a date...
    let (mut released_only, _) = bare_episode(r, p.id).await;
    released_only.released = year(2022);
    EpisodeRepo::update(r, &released_only).await.unwrap();
    // ...or only a guid (a feed item with no type and no date).
    let (mut guid_only, _) = bare_episode(r, p.id).await;
    guid_only.guid = Some("guid-only".to_string());
    EpisodeRepo::update(r, &guid_only).await.unwrap();
    // Created by an episode-action upload (URL only, created last): never a
    // candidate, though it would sort first among the undated episodes.
    let (planted, _) = bare_episode(r, p.id).await;
    // On SQLite the formats are mixed so that text comparison would get both
    // the order and the `created_after` filter wrong; julianday() does not.
    let at = |d: u32, h: u32| Utc.with_ymd_and_hms(2026, 1, d, h, 0, 0).unwrap();
    r.set_created_at(new.id, at(2, 11), Style::Rfc3339).await;
    r.set_created_at(old.id, at(2, 13), Style::Space).await;
    r.set_created_at(undated_newer.id, at(3, 5), Style::Space)
        .await;
    r.set_created_at(undated_older.id, at(3, 4), Style::Default)
        .await;
    r.set_created_at(guid_only.id, at(1, 1), Style::Default)
        .await;
    r.set_created_at(released_only.id, at(2, 10), Style::Space)
        .await;
    r.set_created_at(planted.id, at(4, 0), Style::Rfc3339).await;

    let ids = |c: Vec<EpisodeCandidate>| c.into_iter().map(|c| c.id).collect::<Vec<_>>();
    let all = r.episode_candidates(p.id, None, false, 10).await.unwrap();
    let urls = EpisodeRepo::primary_urls(r, &[new.id]).await.unwrap();
    assert!(all[0].url.is_some());
    assert_eq!(all[0].url, urls.get(&new.id).cloned(), "the primary URL");
    assert_eq!(all[0].mimetype.as_deref(), Some("audio/mpeg"));
    assert_eq!(
        ids(all),
        vec![
            new.id,
            released_only.id,
            old.id,
            undated_newer.id,
            undated_older.id,
            guid_only.id
        ],
        "(released IS NULL), released DESC, created_at DESC; no action-created episode"
    );
    assert_eq!(
        ids(r.episode_candidates(p.id, None, false, 2).await.unwrap()),
        vec![new.id, released_only.id]
    );
    // The planted episode does not take a slot of the window.
    assert_eq!(
        ids(r.episode_candidates(p.id, None, false, 4).await.unwrap()),
        vec![new.id, released_only.id, old.id, undated_newer.id]
    );

    let after = Some(at(2, 12));
    assert_eq!(
        ids(r.episode_candidates(p.id, after, false, 10).await.unwrap()),
        vec![old.id, undated_newer.id, undated_older.id]
    );

    r.enqueue(old.id, p.id, PRIORITY_NEW, 0, JobOrigin::New, None, t0())
        .await
        .unwrap();
    assert_eq!(
        ids(r.episode_candidates(p.id, None, true, 10).await.unwrap()),
        vec![
            new.id,
            released_only.id,
            undated_newer.id,
            undated_older.id,
            guid_only.id
        ]
    );
    assert_eq!(
        ids(r.episode_candidates(p.id, after, true, 10).await.unwrap()),
        vec![undated_newer.id, undated_older.id]
    );
    assert!(
        r.episode_candidates(Uuid::now_v7(), None, false, 10)
            .await
            .unwrap()
            .is_empty()
    );
}

async fn drop_queued_for_unsubscribed_rules<R: Repo>(r: &R) {
    let gone = podcast(r, 0).await;
    let kept = podcast(r, 1).await;
    let running = episode(r, gone.id, year(2023)).await;
    let queued = episode(r, gone.id, year(2024)).await;
    let other = episode(r, kept.id, year(2024)).await;

    run_job(r, &running, JobStatus::Running, None, t0()).await;
    r.enqueue(
        queued.id,
        gone.id,
        PRIORITY_NEW,
        0,
        JobOrigin::New,
        None,
        t0(),
    )
    .await
    .unwrap();
    r.enqueue(
        other.id,
        kept.id,
        PRIORITY_NEW,
        0,
        JobOrigin::New,
        None,
        t0(),
    )
    .await
    .unwrap();
    r.mark_analysis_started(gone.id, t0()).await.unwrap();
    r.mark_analysis_started(kept.id, t0()).await.unwrap();

    assert_eq!(r.drop_queued_for_unsubscribed().await.unwrap(), 1);
    assert!(r.job_for_episode(queued.id).await.unwrap().is_none());
    assert_eq!(job(r, running.id).await.status, JobStatus::Running);
    assert_eq!(
        r.analysis_started_at(gone.id).await.unwrap(),
        None,
        "marker deleted"
    );
    assert!(r.job_for_episode(other.id).await.unwrap().is_some());
    assert_eq!(r.analysis_started_at(kept.id).await.unwrap(), Some(t0()));
}

// ---------------------------------------------------------------------------
// Fingerprints
// ---------------------------------------------------------------------------

async fn store_fingerprint_rules<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let a = episode(r, p.id, year(2023)).await;
    let b = episode(r, p.id, year(2024)).await;

    r.enqueue(
        a.id,
        p.id,
        PRIORITY_PLAYING,
        0,
        JobOrigin::Playing,
        None,
        t0(),
    )
    .await
    .unwrap();
    let ja = claim(r, t0(), PRIORITY_PLAYING).await.unwrap();
    assert!(
        r.store_fingerprint(&new_fp(&a, false, 1), &[(1, 1)], ja.attempts + 1, t0())
            .await
            .unwrap()
            .is_none(),
        "a stale token aborts"
    );
    assert_eq!(r.analysed_count(p.id).await.unwrap(), 0);

    // More than one batch of postings.
    let postings: Vec<(i64, i32)> = (0..1_200)
        .map(|i| (i64::from(u32::MAX) - i, i as i32))
        .collect();
    let stored_a = r
        .store_fingerprint(&new_fp(&a, false, 1), &postings, ja.attempts, t0())
        .await
        .unwrap()
        .unwrap();
    assert!(stored_a.old_partners.is_empty(), "nothing replaced");
    let a1 = stored_a.id;
    assert_eq!(
        r.count(format!(
            "SELECT COUNT(*) FROM fingerprint_postings WHERE fp_id = {a1}"
        ))
        .await,
        1_200
    );
    assert_eq!(
        r.count(format!(
            "SELECT COUNT(*) FROM fingerprint_postings WHERE fp_id = {a1} AND key = {}",
            u32::MAX
        ))
        .await,
        1,
        "keys keep the full u32 range"
    );
    let data = r.load_fingerprint(a1).await.unwrap().unwrap();
    let expected = new_fp(&a, false, 1);
    assert_eq!(data.meta.id, a1);
    assert_eq!((data.meta.episode_id, data.meta.podcast_id), (a.id, p.id));
    assert_eq!(
        (
            data.meta.private,
            data.meta.algo_version,
            data.meta.duration_ms
        ),
        (false, 1, 150_000)
    );
    assert_eq!(data.fingerprint, expected.fingerprint);
    assert_eq!(data.energy, expected.energy);
    assert!(r.load_fingerprint(a1 + 1_000).await.unwrap().is_none());

    r.enqueue(
        b.id,
        p.id,
        PRIORITY_PLAYING,
        0,
        JobOrigin::Playing,
        None,
        t0(),
    )
    .await
    .unwrap();
    let jb = claim(r, t0(), PRIORITY_PLAYING).await.unwrap();
    assert_eq!(jb.episode_id, b.id);
    let b1 = r
        .store_fingerprint(&new_fp(&b, true, 1), &[(7, 1)], jb.attempts, t0())
        .await
        .unwrap()
        .unwrap()
        .id;
    assert!(b1 > a1);
    assert!(r.load_fingerprint(b1).await.unwrap().unwrap().meta.private);
    r.replace_matches(b1, &[fp_match(b1, a1, (0, 10), (5, 15))])
        .await
        .unwrap();

    // Replacing b's fingerprint cascades its postings and matches, reports
    // the fingerprints those matches linked it to (to recompute them), and
    // the new row never reuses the old (highest) id.
    let stored_b = r
        .store_fingerprint(&new_fp(&b, false, 1), &[(8, 2)], jb.attempts, t0())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored_b.old_partners, vec![a1]);
    let b2 = stored_b.id;
    assert!(b2 > b1, "ids are never reused ({b2} after {b1})");
    assert!(r.load_fingerprint(b1).await.unwrap().is_none());
    assert_eq!(
        r.count(format!(
            "SELECT COUNT(*) FROM fingerprint_postings WHERE fp_id = {b1}"
        ))
        .await,
        0
    );
    assert!(r.matches_for(a1).await.unwrap().is_empty());
    assert_eq!(r.analysed_count(p.id).await.unwrap(), 2);

    r.finish_job(b.id, jb.attempts, &outcome(JobStatus::Done, None), t0())
        .await
        .unwrap();
    assert!(
        r.store_fingerprint(&new_fp(&b, false, 1), &[], jb.attempts, t0())
            .await
            .unwrap()
            .is_none(),
        "a finished job refuses the write"
    );
    assert!(r.load_fingerprint(b2).await.unwrap().is_some());

    // A match against a fingerprint deleted concurrently is a conflict.
    let err = r
        .replace_matches(a1, &[fp_match(a1, b2 + 1_000, (0, 1), (0, 1))])
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)), "{err:?}");
}

async fn prune_returns_deleted_and_partners<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let q = podcast(r, 1).await;
    let e1 = episode(r, p.id, year(2020)).await;
    let e2 = episode(r, p.id, year(2021)).await;
    let e3 = episode(r, p.id, year(2022)).await;
    let e4 = episode(r, p.id, None).await;
    let x = episode(r, q.id, year(2022)).await;
    let f1 = fingerprint(r, &e1, false, 1, &[(1, 1)]).await;
    let f2 = fingerprint(r, &e2, false, 1, &[]).await;
    let f3 = fingerprint(r, &e3, false, 1, &[]).await;
    let f4 = fingerprint(r, &e4, false, 1, &[(2, 2)]).await;
    let fx = fingerprint(r, &x, false, 1, &[]).await;

    let order: Vec<i64> = r
        .fingerprints_for_podcast(p.id)
        .await
        .unwrap()
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(
        order,
        vec![f3, f2, f1, f4],
        "newest first, NULL released last"
    );

    r.replace_matches(f4, &[fp_match(f4, f3, (0, 9), (0, 9))])
        .await
        .unwrap();
    r.replace_matches(
        f1,
        &[
            fp_match(f1, fx, (0, 9), (0, 9)),
            fp_match(f1, f4, (20, 29), (20, 29)),
        ],
    )
    .await
    .unwrap();

    // max = keep: every fingerprint past the newest 2 goes, however recent.
    let (mut deleted, partners) = r
        .prune_fingerprints(Some(p.id), 2, 2, long_ago())
        .await
        .unwrap();
    deleted.sort_unstable();
    let mut expected_deleted = vec![f1, f4];
    expected_deleted.sort_unstable();
    let mut expected_partners = vec![f3, fx];
    expected_partners.sort_unstable();
    assert_eq!(deleted, expected_deleted);
    assert_eq!(
        partners, expected_partners,
        "surviving partners only, other podcasts included"
    );

    let left: Vec<i64> = r
        .fingerprints_for_podcast(p.id)
        .await
        .unwrap()
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(left, vec![f3, f2]);
    assert!(r.matches_for(f3).await.unwrap().is_empty());
    assert!(r.matches_for(fx).await.unwrap().is_empty());
    assert_eq!(
        r.count(format!(
            "SELECT COUNT(*) FROM fingerprint_postings WHERE fp_id IN ({f1}, {f4})"
        ))
        .await,
        0
    );
    assert_eq!(r.analysed_count(p.id).await.unwrap(), 2);
    assert_eq!(r.analysed_count(q.id).await.unwrap(), 1);
    assert_eq!(
        r.prune_fingerprints(Some(p.id), 2, 2, long_ago())
            .await
            .unwrap(),
        (vec![], vec![])
    );
    assert_eq!(
        r.prune_fingerprints(Some(p.id), 20, 200, t0())
            .await
            .unwrap(),
        (vec![], vec![]),
        "fewer than keep: nothing goes, even if unused"
    );
}

async fn lookup_postings_rules<R: Repo>(r: &R) {
    let own = podcast(r, 1).await;
    let public_b = podcast(r, 1).await;
    let private_c = podcast(r, 1).await;
    let public_d = podcast(r, 1).await;
    let ea = episode(r, own.id, year(2024)).await;
    let eb = episode(r, public_b.id, year(2024)).await;
    let ec = episode(r, private_c.id, year(2024)).await;
    let ed = episode(r, public_d.id, year(2024)).await;

    let mut own_postings = vec![(100, 1)];
    own_postings.extend((10..20).map(|i| (200, i)));
    let fa = fingerprint(r, &ea, false, 1, &own_postings).await;
    let fb = fingerprint(r, &eb, false, 1, &[(100, 5), (200, 1), (200, 2)]).await;
    let mut private_postings = vec![(100, 6)];
    private_postings.extend((1..6).map(|i| (200, i)));
    fingerprint(r, &ec, true, 1, &private_postings).await;
    let fd = fingerprint(r, &ed, false, 1, &[(200, 3), (300, 4)]).await;

    let found = |v: Vec<Posting>| v.iter().map(posting).collect::<Vec<_>>();
    assert_eq!(
        found(r.lookup_postings(&[100], own.id, 256).await.unwrap()),
        vec![(100, fb, 5, public_b.id)],
        "own podcast and private fingerprints are excluded"
    );
    let key_200 = vec![
        (200, fb, 1, public_b.id),
        (200, fb, 2, public_b.id),
        (200, fd, 3, public_d.id),
    ];
    assert_eq!(
        found(r.lookup_postings(&[200], own.id, 3).await.unwrap()),
        key_200,
        "the cutoff counts only eligible postings (3), not own or private ones"
    );
    assert!(
        r.lookup_postings(&[200], own.id, 2)
            .await
            .unwrap()
            .is_empty()
    );

    // Several batches, with duplicates and keys nobody has.
    let mut keys: Vec<i64> = (1_000..2_200).collect();
    keys.extend([300, 100, 200, 100]);
    let mut all = found(r.lookup_postings(&keys, own.id, 3).await.unwrap());
    all.sort_unstable();
    let mut expected = vec![(100, fb, 5, public_b.id), (300, fd, 4, public_d.id)];
    expected.extend(key_200);
    expected.sort_unstable();
    assert_eq!(all, expected);

    assert_eq!(
        found(r.lookup_postings(&[100], public_b.id, 256).await.unwrap()),
        vec![(100, fa, 1, own.id)]
    );
    assert!(
        r.lookup_postings(&[300], public_d.id, 256)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        r.lookup_postings(&[], own.id, 256)
            .await
            .unwrap()
            .is_empty()
    );
}

async fn matches_both_orientations<R: Repo>(r: &R) {
    let pa = podcast(r, 1).await;
    let pb = podcast(r, 1).await;
    let pc = podcast(r, 1).await;
    let ea = episode(r, pa.id, year(2024)).await;
    let eb = episode(r, pb.id, year(2024)).await;
    let ec = episode(r, pc.id, year(2024)).await;
    let fa = fingerprint(r, &ea, false, 1, &[]).await;
    let fb = fingerprint(r, &eb, true, 1, &[]).await;
    let fc = fingerprint(r, &ec, false, 1, &[]).await;

    r.replace_matches(
        fa,
        &[
            fp_match(fa, fb, (10, 50), (100, 140)),
            fp_match(fa, fc, (60, 90), (0, 30)),
        ],
    )
    .await
    .unwrap();
    let views = |v: Vec<MatchView>| v.iter().map(view).collect::<Vec<_>>();
    assert_eq!(
        views(r.matches_for(fa).await.unwrap()),
        vec![
            (10, 50, 100, fb, eb.id, pb.id, true),
            (60, 90, 0, fc, ec.id, pc.id, false)
        ]
    );
    assert_eq!(
        views(r.matches_for(fb).await.unwrap()),
        vec![(100, 140, 10, fa, ea.id, pa.id, false)],
        "seen from b, the other side is a (public)"
    );
    assert_eq!(
        views(r.matches_for(fc).await.unwrap()),
        vec![(0, 30, 60, fa, ea.id, pa.id, false)]
    );

    // Replacing b's matches removes every row involving b.
    r.replace_matches(fb, &[fp_match(fb, fc, (1, 2), (3, 4))])
        .await
        .unwrap();
    assert_eq!(
        views(r.matches_for(fa).await.unwrap()),
        vec![(60, 90, 0, fc, ec.id, pc.id, false)]
    );
    assert_eq!(
        views(r.matches_for(fb).await.unwrap()),
        vec![(1, 2, 3, fc, ec.id, pc.id, false)]
    );
    assert_eq!(
        views(r.matches_for(fc).await.unwrap()),
        vec![
            (0, 30, 60, fa, ea.id, pa.id, false),
            (3, 4, 1, fb, eb.id, pb.id, true)
        ]
    );

    r.replace_matches(fa, &[]).await.unwrap();
    assert!(r.matches_for(fa).await.unwrap().is_empty());
    assert_eq!(r.matches_for(fc).await.unwrap().len(), 1);
}

// ---------------------------------------------------------------------------
// Segments and admin
// ---------------------------------------------------------------------------

async fn segments_rules<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e1 = episode(r, p.id, year(2022)).await;
    let e2 = episode(r, p.id, year(2023)).await;
    let e3 = episode(r, p.id, year(2024)).await;

    let ad = EpisodeSegment {
        confidence: 0.75,
        ..seg(e1.id, 40_000, 60_000, SegmentKind::Ad, 1)
    };
    let intro = seg(e1.id, 800, 12_000, SegmentKind::Intro, 1);
    r.replace_for_episode(e1.id, &[ad.clone(), intro.clone()])
        .await
        .unwrap();
    assert_eq!(
        segments(r, e1.id).await,
        vec![seg_tuple(&intro), seg_tuple(&ad)]
    );

    let outro = seg(e1.id, 140_000, 149_000, SegmentKind::Outro, 1);
    r.replace_for_episode(e1.id, std::slice::from_ref(&outro))
        .await
        .unwrap();
    assert_eq!(segments(r, e1.id).await, vec![seg_tuple(&outro)]);

    let ids = [e1.id, e2.id, e3.id];
    assert_eq!(
        r.segment_counts(&ids).await.unwrap(),
        HashMap::from([(e1.id, 1)])
    );
    assert!(r.segment_counts(&[]).await.unwrap().is_empty());
    r.replace_for_episode(e2.id, &[seg(e2.id, 0, 5_000, SegmentKind::Unknown, 1)])
        .await
        .unwrap();
    assert_eq!(
        r.segment_counts(&ids).await.unwrap(),
        HashMap::from([(e1.id, 1), (e2.id, 1)])
    );
    r.replace_for_episode(e1.id, &[]).await.unwrap();
    assert!(segments(r, e1.id).await.is_empty());
    assert_eq!(
        r.segment_counts(&ids).await.unwrap(),
        HashMap::from([(e2.id, 1)])
    );

    assert_eq!(r.analysed_count(p.id).await.unwrap(), 0);
    fingerprint(r, &e3, false, 1, &[]).await;
    assert_eq!(r.analysed_count(p.id).await.unwrap(), 1);

    let missing = Uuid::now_v7();
    let err = r
        .replace_for_episode(missing, &[seg(missing, 0, 5_000, SegmentKind::Ad, 1)])
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)), "{err:?}");
}

async fn requeue_scope<R: Repo>(r: &R) {
    let p = podcast(r, 5).await;
    let q = podcast(r, 0).await;
    let done_fp = episode(r, p.id, year(2020)).await;
    let done_transient = episode(r, p.id, year(2021)).await;
    let failed = episode(r, p.id, year(2022)).await;
    let unsupported = episode(r, p.id, year(2023)).await;
    let running = episode(r, p.id, year(2024)).await;
    let queued = episode(r, p.id, year(2025)).await;
    let other = episode(r, q.id, year(2024)).await;

    fingerprint(r, &done_fp, false, 1, &[]).await;
    run_job(r, &done_transient, JobStatus::Done, None, t0()).await;
    run_job(r, &failed, JobStatus::Failed, Some("http_404"), t0()).await;
    run_job(
        r,
        &unsupported,
        JobStatus::Unsupported,
        Some("not_audio"),
        t0(),
    )
    .await;
    run_job(r, &other, JobStatus::Failed, Some("too_large"), t0()).await;
    run_job(r, &running, JobStatus::Running, None, t0()).await;
    r.enqueue(queued.id, p.id, PRIORITY_NEW, 0, JobOrigin::New, None, t0())
        .await
        .unwrap();

    let at = t0() + mins(1);
    assert_eq!(r.requeue(Some(p.id), at).await.unwrap(), 3);
    for e in [&done_fp, &failed, &unsupported] {
        let j = job(r, e.id).await;
        assert_eq!(j.status, JobStatus::Queued);
        assert_eq!(
            (j.priority, j.sort_rank, j.attempts),
            (PRIORITY_BACKFILL, 5, 0)
        );
        assert_eq!((j.not_before, j.updated_at, j.lease_until), (at, at, None));
        assert!(j.reason.is_none());
    }
    assert_eq!(
        job(r, done_transient.id).await.status,
        JobStatus::Done,
        "no fingerprint"
    );
    assert_eq!(job(r, running.id).await.status, JobStatus::Running);
    let jq = job(r, queued.id).await;
    assert_eq!((jq.status, jq.priority), (JobStatus::Queued, PRIORITY_NEW));
    assert_eq!(
        job(r, other.id).await.status,
        JobStatus::Failed,
        "other podcast untouched"
    );

    assert_eq!(r.requeue(None, t0() + mins(2)).await.unwrap(), 1);
    let jo = job(r, other.id).await;
    assert_eq!(
        (jo.status, jo.priority, jo.sort_rank),
        (JobStatus::Queued, PRIORITY_BACKFILL, 0)
    );
}

async fn purge_one_and_all<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let q = podcast(r, 1).await;
    let e1 = episode(r, p.id, year(2022)).await;
    let e2 = episode(r, p.id, year(2023)).await;
    let e3 = episode(r, p.id, year(2024)).await;
    let f = episode(r, q.id, year(2024)).await;

    let fp_e1 = fingerprint(r, &e1, false, 1, &[(5, 5)]).await;
    r.replace_for_episode(e1.id, &[seg(e1.id, 0, 9_000, SegmentKind::Intro, 1)])
        .await
        .unwrap();
    r.enqueue(e2.id, p.id, PRIORITY_NEW, 0, JobOrigin::New, None, t0())
        .await
        .unwrap();
    r.replace_for_episode(e3.id, &[seg(e3.id, 0, 9_000, SegmentKind::Intro, 1)])
        .await
        .unwrap();
    r.mark_analysis_started(p.id, t0()).await.unwrap();
    let fp_f = fingerprint(r, &f, false, 1, &[(5, 6)]).await;
    r.replace_for_episode(f.id, &[seg(f.id, 0, 9_000, SegmentKind::Ad, 1)])
        .await
        .unwrap();
    r.mark_analysis_started(q.id, t0()).await.unwrap();
    r.replace_matches(fp_f, &[fp_match(fp_f, fp_e1, (0, 60), (0, 60))])
        .await
        .unwrap();

    assert_eq!(r.purge(Some(p.id)).await.unwrap(), 3, "e1, e2 and e3");
    for e in [&e1, &e2, &e3] {
        assert!(r.job_for_episode(e.id).await.unwrap().is_none());
        assert!(segments(r, e.id).await.is_empty());
        assert!(
            EpisodeRepo::find_by_id(r, e.id).await.unwrap().is_some(),
            "episodes stay"
        );
    }
    assert!(r.fingerprints_for_podcast(p.id).await.unwrap().is_empty());
    assert_eq!(r.analysis_started_at(p.id).await.unwrap(), None);
    assert_eq!(
        r.count(format!(
            "SELECT COUNT(*) FROM fingerprint_postings WHERE fp_id = {fp_e1}"
        ))
        .await,
        0
    );
    // q keeps everything but its matches with p.
    assert_eq!(job(r, f.id).await.status, JobStatus::Done);
    assert_eq!(r.analysed_count(q.id).await.unwrap(), 1);
    assert_eq!(segments(r, f.id).await.len(), 1);
    assert_eq!(r.analysis_started_at(q.id).await.unwrap(), Some(t0()));
    assert!(r.matches_for(fp_f).await.unwrap().is_empty());
    assert_eq!(r.purge(Some(p.id)).await.unwrap(), 0);

    assert_eq!(r.purge(None).await.unwrap(), 1);
    assert!(r.job_for_episode(f.id).await.unwrap().is_none());
    assert_eq!(r.analysed_count(q.id).await.unwrap(), 0);
    assert!(segments(r, f.id).await.is_empty());
    assert_eq!(r.analysis_started_at(q.id).await.unwrap(), None);
    let stats = r.stats(day(), 10).await.unwrap();
    assert_eq!(
        (stats.queued, stats.done, stats.intro, stats.ad),
        (0, 0, 0, 0)
    );
}

async fn stats_rules<R: Repo>(r: &R) {
    let mut p = podcast(r, 1).await;
    p.title = "A show".to_string();
    PodcastRepo::update(r, &p).await.unwrap();
    // q's title is still its URL: it must not reach the admin card.
    let q = podcast(r, 1).await;

    let done = episode(r, p.id, year(2020)).await;
    let failed = episode(r, p.id, year(2021)).await;
    let unsupported = episode(r, p.id, year(2022)).await;
    let (failed_bare, _) = bare_episode(r, q.id).await;
    let running = episode(r, p.id, year(2023)).await;
    let queued = [
        episode(r, p.id, year(2024)).await,
        episode(r, q.id, year(2024)).await,
    ];

    fingerprint(r, &done, false, 1, &[]).await;
    run_job(
        r,
        &failed,
        JobStatus::Failed,
        Some("http_404"),
        t0() + mins(5),
    )
    .await;
    run_job(
        r,
        &unsupported,
        JobStatus::Unsupported,
        Some("not_audio"),
        t0() + mins(6),
    )
    .await;
    run_job(
        r,
        &failed_bare,
        JobStatus::Failed,
        Some("timeout"),
        t0() + mins(7),
    )
    .await;
    run_job(r, &running, JobStatus::Running, None, t0() + mins(8)).await;
    for e in &queued {
        r.enqueue(
            e.id,
            e.podcast_id,
            PRIORITY_NEW,
            0,
            JobOrigin::New,
            None,
            t0(),
        )
        .await
        .unwrap();
    }
    r.replace_for_episode(
        done.id,
        &[
            seg(done.id, 0, 9_000, SegmentKind::Intro, 1),
            seg(done.id, 140_000, 149_000, SegmentKind::Outro, 1),
            seg(done.id, 40_000, 60_000, SegmentKind::Ad, 1),
        ],
    )
    .await
    .unwrap();
    r.replace_for_episode(
        failed.id,
        &[seg(failed.id, 0, 9_000, SegmentKind::Intro, 1)],
    )
    .await
    .unwrap();
    r.add_usage(day(), 1_000).await.unwrap();

    let s = r.stats(day(), 10).await.unwrap();
    assert_eq!(
        (s.queued, s.running, s.done, s.failed, s.unsupported),
        (2, 1, 1, 2, 1)
    );
    assert_eq!((s.intro, s.outro, s.ad, s.unknown), (2, 1, 1, 0));
    assert_eq!(s.bytes_today, 1_000);
    let errors: Vec<(String, String, JobStatus, String, DateTime<Utc>)> = s
        .recent_errors
        .iter()
        .map(|e| {
            (
                e.episode_title.clone(),
                e.podcast_title.clone(),
                e.status,
                e.reason.clone(),
                e.updated_at,
            )
        })
        .collect();
    assert_eq!(
        errors,
        vec![
            (
                String::new(),
                String::new(),
                JobStatus::Failed,
                "timeout".into(),
                t0() + mins(7)
            ),
            (
                unsupported.title.clone(),
                "A show".into(),
                JobStatus::Unsupported,
                "not_audio".into(),
                t0() + mins(6)
            ),
            (
                failed.title.clone(),
                "A show".into(),
                JobStatus::Failed,
                "http_404".into(),
                t0() + mins(5)
            ),
        ],
        "newest first, titles that are URLs blanked"
    );
    assert_eq!(r.stats(day(), 2).await.unwrap().recent_errors.len(), 2);
    assert_eq!(
        r.stats(day().succ_opt().unwrap(), 10)
            .await
            .unwrap()
            .bytes_today,
        0
    );
}

async fn subscriptions_and_episode_lookup<R: Repo>(r: &R) {
    let user = UserRepo::create(r, &format!("u{}", Uuid::now_v7().simple()), "hash", None)
        .await
        .unwrap();
    let stranger = UserRepo::create(r, &format!("u{}", Uuid::now_v7().simple()), "hash", None)
        .await
        .unwrap();
    let device = DeviceRepo::upsert(
        r,
        &Device {
            id: Uuid::now_v7(),
            user_id: user.id,
            device_id: "phone".to_string(),
            caption: String::new(),
            device_type: DeviceType::Mobile,
            sync_group_id: None,
            created_at: t0(),
            updated_at: t0(),
        },
    )
    .await
    .unwrap();
    let p = podcast(r, 0).await;
    let q = podcast(r, 0).await;

    assert!(!r.is_subscribed(user.id, p.id).await.unwrap());
    r.subscribe(user.id, device.id, p.id, "https://feeds.example.com/p.xml")
        .await
        .unwrap();
    assert!(r.is_subscribed(user.id, p.id).await.unwrap());
    assert!(!r.is_subscribed(user.id, q.id).await.unwrap());
    assert!(!r.is_subscribed(stranger.id, p.id).await.unwrap());

    let (e, url) = bare_episode(r, p.id).await;
    let alias = format!("https://cdn.example.com/{}.mp3", Uuid::now_v7());
    r.exec(format!(
        "INSERT INTO episode_urls (id, episode_id, url, \"order\") VALUES ('{}', '{}', '{alias}', 1)",
        Uuid::now_v7(),
        e.id
    ))
    .await;
    let found = |o: Option<Episode>| o.map(|e| e.id);
    assert_eq!(
        found(EpisodeRepo::find_by_url(r, p.id, &url).await.unwrap()),
        Some(e.id)
    );
    assert_eq!(
        found(EpisodeRepo::find_by_url(r, p.id, &alias).await.unwrap()),
        Some(e.id),
        "any URL order"
    );
    assert_eq!(
        found(EpisodeRepo::find_by_url(r, q.id, &url).await.unwrap()),
        None
    );
    assert_eq!(
        found(
            EpisodeRepo::find_by_url(r, p.id, "https://media.example.com/unknown.mp3")
                .await
                .unwrap()
        ),
        None
    );
    assert_eq!(
        r.count(format!(
            "SELECT COUNT(*) FROM episodes WHERE podcast_id = '{}'",
            p.id
        ))
        .await,
        1,
        "find_by_url never creates"
    );
}

// ---------------------------------------------------------------------------
// Reports (docs/specs/skip-segments-phase2-3.md, phase 3)
// ---------------------------------------------------------------------------

async fn user<R: Repo>(r: &R, admin: bool) -> Uuid {
    let name = format!("u{}", Uuid::now_v7().simple());
    let u = UserRepo::create(r, &name, "hash", None).await.unwrap();
    if admin {
        UserRepo::set_admin(r, u.id, true).await.unwrap();
    }
    u.id
}

async fn reports_add_remove_and_suppression<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let intro = seg(e.id, 0, 9_000, SegmentKind::Intro, 1);
    let ad = seg(e.id, 40_000, 60_000, SegmentKind::Ad, 1);
    r.replace_for_episode(e.id, &[ad.clone(), intro.clone()])
        .await
        .unwrap();
    let (alice, bob, root) = (
        user(r, false).await,
        user(r, false).await,
        user(r, true).await,
    );

    assert_eq!(r.report_count().await.unwrap(), 0);
    assert!(r.add_report(ad.id, alice, t0()).await.unwrap());
    assert!(
        !r.add_report(ad.id, alice, t0() + mins(1)).await.unwrap(),
        "a repeat is a no-op"
    );
    assert_eq!(r.report_count().await.unwrap(), 1);
    // In start order: intro, ad.
    assert_eq!(
        r.report_states(e.id, alice).await.unwrap(),
        vec![(intro.id, false, false), (ad.id, true, false)]
    );
    assert_eq!(
        r.report_states(e.id, bob).await.unwrap(),
        vec![(intro.id, false, false), (ad.id, false, false)]
    );

    // A second user suppresses it, for everyone.
    assert!(r.add_report(ad.id, bob, t0()).await.unwrap());
    assert_eq!(
        r.report_states(e.id, root).await.unwrap(),
        vec![(intro.id, false, false), (ad.id, false, true)]
    );
    assert!(r.remove_report(ad.id, bob).await.unwrap());
    assert!(
        !r.remove_report(ad.id, bob).await.unwrap(),
        "a repeat is a no-op"
    );
    assert_eq!(
        r.report_states(e.id, bob).await.unwrap(),
        vec![(intro.id, false, false), (ad.id, false, false)]
    );

    // One admin is enough.
    assert!(r.add_report(intro.id, root, t0()).await.unwrap());
    assert_eq!(
        r.report_states(e.id, alice).await.unwrap(),
        vec![(intro.id, false, true), (ad.id, true, false)]
    );
    assert_eq!(r.report_count().await.unwrap(), 2);

    assert_eq!(
        r.find_segment(ad.id).await.unwrap().map(|s| seg_tuple(&s)),
        Some(seg_tuple(&ad))
    );
    assert!(r.find_segment(Uuid::now_v7()).await.unwrap().is_none());
    assert!(
        r.report_states(Uuid::now_v7(), alice)
            .await
            .unwrap()
            .is_empty()
    );
    // A segment deleted meanwhile: the foreign key refuses the report.
    let err = r.add_report(Uuid::now_v7(), alice, t0()).await.unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)), "{err:?}");
}

async fn reports_cascade_with_user_and_segment<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let a = seg(e.id, 0, 9_000, SegmentKind::Intro, 1);
    let b = seg(e.id, 40_000, 60_000, SegmentKind::Ad, 1);
    r.replace_for_episode(e.id, &[a.clone(), b.clone()])
        .await
        .unwrap();
    let (alice, bob) = (user(r, false).await, user(r, false).await);
    r.add_report(a.id, alice, t0()).await.unwrap();
    r.add_report(b.id, alice, t0()).await.unwrap();
    r.add_report(a.id, bob, t0()).await.unwrap();
    assert_eq!(r.report_count().await.unwrap(), 3);

    // Deleting the account deletes its reports.
    UserRepo::delete(r, alice).await.unwrap();
    assert_eq!(r.report_count().await.unwrap(), 1);
    // A segment that is gone takes its reports with it.
    r.replace_for_episode(e.id, std::slice::from_ref(&b))
        .await
        .unwrap();
    assert_eq!(r.report_count().await.unwrap(), 0);
    r.add_report(b.id, bob, t0()).await.unwrap();
    r.replace_for_episode(e.id, &[]).await.unwrap();
    assert_eq!(r.report_count().await.unwrap(), 0);
}

async fn reports_follow_segment_identity<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let other = episode(r, p.id, year(2023)).await;
    let ad = seg(e.id, 40_000, 60_000, SegmentKind::Ad, 1);
    let elsewhere = seg(other.id, 0, 9_000, SegmentKind::Intro, 1);
    r.replace_for_episode(e.id, std::slice::from_ref(&ad))
        .await
        .unwrap();
    r.replace_for_episode(other.id, std::slice::from_ref(&elsewhere))
        .await
        .unwrap();
    let alice = user(r, false).await;
    r.add_report(ad.id, alice, t0()).await.unwrap();

    // A recompute keeps the id: the row is updated and the report stays.
    let kept = EpisodeSegment {
        start_ms: 40_500,
        end_ms: 60_800,
        confidence: 0.9375,
        algo_version: 2,
        ..ad.clone()
    };
    r.replace_for_episode(e.id, std::slice::from_ref(&kept))
        .await
        .unwrap();
    assert_eq!(segments(r, e.id).await, vec![seg_tuple(&kept)]);
    assert_eq!(
        r.report_states(e.id, alice).await.unwrap(),
        vec![(ad.id, true, false)]
    );
    // A relabel keeps the id and the report, and stores the caller's
    // `created_at` (the worker moves it to now, for `since` syncs).
    let relabelled = EpisodeSegment {
        kind: SegmentKind::Intro,
        created_at: t0() + mins(30),
        ..kept.clone()
    };
    r.replace_for_episode(e.id, std::slice::from_ref(&relabelled))
        .await
        .unwrap();
    assert_eq!(segments(r, e.id).await, vec![seg_tuple(&relabelled)]);
    assert_eq!(
        r.report_states(e.id, alice).await.unwrap(),
        vec![(ad.id, true, false)]
    );
    // Other episodes are untouched.
    assert_eq!(segments(r, other.id).await, vec![seg_tuple(&elsewhere)]);

    // A segment that moved further is a new one: the old report is gone.
    let moved = seg(e.id, 45_000, 65_000, SegmentKind::Ad, 1);
    r.replace_for_episode(e.id, std::slice::from_ref(&moved))
        .await
        .unwrap();
    assert_eq!(
        r.report_states(e.id, alice).await.unwrap(),
        vec![(moved.id, false, false)]
    );
    assert_eq!(r.report_count().await.unwrap(), 0);
}

async fn recent_reports_rules<R: Repo>(r: &R) {
    let mut p = podcast(r, 1).await;
    p.title = "A show".to_string();
    PodcastRepo::update(r, &p).await.unwrap();
    // q's title and the bare episode's title are still their URLs.
    let q = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let (bare, _) = bare_episode(r, q.id).await;
    let ad = seg(e.id, 40_000, 60_000, SegmentKind::Ad, 1);
    let intro = seg(e.id, 0, 9_000, SegmentKind::Intro, 1);
    let outro = seg(bare.id, 140_000, 149_000, SegmentKind::Outro, 1);
    r.replace_for_episode(e.id, &[ad.clone(), intro.clone()])
        .await
        .unwrap();
    r.replace_for_episode(bare.id, std::slice::from_ref(&outro))
        .await
        .unwrap();
    let (alice, bob, root) = (
        user(r, false).await,
        user(r, false).await,
        user(r, true).await,
    );
    r.add_report(ad.id, alice, t0()).await.unwrap();
    r.add_report(ad.id, bob, t0() + mins(2)).await.unwrap();
    r.add_report(intro.id, root, t0() + mins(1)).await.unwrap();
    r.add_report(outro.id, alice, t0() + mins(5)).await.unwrap();

    let rows: Vec<_> = r
        .recent_reports(10)
        .await
        .unwrap()
        .into_iter()
        .map(|x| {
            (
                x.episode_title,
                x.podcast_title,
                x.kind,
                x.start_ms,
                x.end_ms,
                x.reports,
                x.suppressed,
                x.last_report_at,
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                String::new(),
                String::new(),
                SegmentKind::Outro,
                140_000,
                149_000,
                1,
                false,
                t0() + mins(5)
            ),
            (
                e.title.clone(),
                "A show".to_string(),
                SegmentKind::Ad,
                40_000,
                60_000,
                2,
                true,
                t0() + mins(2)
            ),
            (
                e.title.clone(),
                "A show".to_string(),
                SegmentKind::Intro,
                0,
                9_000,
                1,
                true,
                t0() + mins(1)
            ),
        ]
    );
    assert_eq!(r.recent_reports(2).await.unwrap().len(), 2);
    assert!(r.recent_reports(0).await.unwrap().is_empty());
    assert_eq!(r.report_count().await.unwrap(), 4);
}

// ---------------------------------------------------------------------------
// Copies (docs/specs/skip-segments-dai-copies.md)
// ---------------------------------------------------------------------------

fn new_copy(ep: &Episode, fp_id: i64, duration_ms: i64, primary: &[(i64, i64)]) -> NewCopy {
    NewCopy {
        episode_id: ep.id,
        fingerprint_id: fp_id,
        duration_ms,
        pieces: vec![
            CopyPiece {
                start_ms: 0,
                end_ms: 60_000,
                offset_ms: 0,
            },
            CopyPiece {
                start_ms: 60_000,
                end_ms: 150_000,
                offset_ms: duration_ms - 150_000,
            },
        ],
        primary_slots: primary.to_vec(),
        copy_slots: vec![CopySlot {
            id: Uuid::now_v7(),
            start_ms: 60_000,
            end_ms: duration_ms - 90_000,
        }],
    }
}

async fn store<R: Repo>(r: &R, c: &NewCopy, at: DateTime<Utc>) -> StoredCopy {
    r.store_copy(c, at)
        .await
        .unwrap()
        .expect("fingerprint exists")
}

async fn store_copy_round_trips_json<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let fp = fingerprint(r, &e, false, 1, &[(5, 5)]).await;
    let c = new_copy(&e, fp, 175_000, &[(0, 15_000), (75_000, 95_000)]);
    let stored = store(r, &c, t0()).await;
    assert!(!stored.removed_slots);

    let got = r.copies_for_episode(e.id).await.unwrap();
    assert_eq!(got.len(), 1);
    let g = &got[0];
    assert_eq!(g.id, stored.id);
    assert_eq!(g.episode_id, e.id);
    assert_eq!(g.fingerprint_id, fp);
    assert_eq!(g.duration_ms, 175_000);
    assert_eq!(g.pieces, c.pieces);
    assert_eq!(g.primary_slots, c.primary_slots);
    assert_eq!(g.copy_slots, c.copy_slots);
    assert_eq!(g.created_at, t0());

    // A row that does not parse is skipped, not an error.
    r.exec(format!(
        "UPDATE episode_copies SET pieces = 'not json' WHERE id = '{}'",
        stored.id
    ))
    .await;
    assert!(r.copies_for_episode(e.id).await.unwrap().is_empty());
}

async fn store_copy_none_without_fingerprint<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let c = new_copy(&e, 987_654, 175_000, &[]);
    assert_eq!(r.store_copy(&c, t0()).await.unwrap(), None);
    assert!(r.copies_for_episode(e.id).await.unwrap().is_empty());
}

async fn store_copy_replaces_same_length<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let fp = fingerprint(r, &e, false, 1, &[(5, 5)]).await;

    let first = store(r, &new_copy(&e, fp, 175_000, &[(75_000, 95_000)]), t0()).await;
    let other = store(r, &new_copy(&e, fp, 190_000, &[]), t0() + mins(1)).await;
    // 1.5 s away: the same length. The old copy had primary slots, so has this one.
    let second = store(
        r,
        &new_copy(&e, fp, 176_500, &[(75_000, 95_000)]),
        t0() + mins(2),
    )
    .await;
    assert!(second.removed_slots);
    assert_ne!(second.id, first.id);
    let ids: Vec<Uuid> = r
        .copies_for_episode(e.id)
        .await
        .unwrap()
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(ids, vec![second.id, other.id], "newest first");

    // Replacing a copy without primary slots reports none removed.
    let third = store(r, &new_copy(&e, fp, 190_500, &[]), t0() + mins(3)).await;
    assert!(!third.removed_slots);
    // 3 s away is another length.
    let fourth = store(r, &new_copy(&e, fp, 179_500, &[]), t0() + mins(4)).await;
    assert!(!fourth.removed_slots);
    assert_eq!(r.copies_for_episode(e.id).await.unwrap().len(), 3);
}

async fn store_copy_keeps_four<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let other = episode(r, p.id, year(2023)).await;
    let fp = fingerprint(r, &e, false, 1, &[(5, 5)]).await;
    let fp_other = fingerprint(r, &other, false, 1, &[(5, 6)]).await;
    store(r, &new_copy(&other, fp_other, 200_000, &[]), t0()).await;

    let mut ids = Vec::new();
    for n in 0..5i64 {
        let c = new_copy(&e, fp, 160_000 + n * 10_000, &[(10_000, 20_000)]);
        let stored = store(r, &c, t0() + mins(n)).await;
        // The fifth store evicts the first copy, which had primary slots.
        assert_eq!(stored.removed_slots, n == 4);
        ids.push(stored.id);
    }
    let kept: Vec<Uuid> = r
        .copies_for_episode(e.id)
        .await
        .unwrap()
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(kept, vec![ids[4], ids[3], ids[2], ids[1]]);
    assert_eq!(r.copies_for_episode(other.id).await.unwrap().len(), 1);
}

async fn store_copy_slotless_does_not_replace_slot_copy<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let fp = fingerprint(r, &e, false, 1, &[(5, 5)]).await;
    let own = store(r, &new_copy(&e, fp, 175_000, &[(75_000, 95_000)]), t0()).await;
    // The same length, from a listener: the server's own copy stays.
    let listener = store(r, &new_copy(&e, fp, 176_000, &[]), t0() + mins(1)).await;
    assert!(!listener.removed_slots);
    let ids: Vec<Uuid> = r
        .copies_for_episode(e.id)
        .await
        .unwrap()
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(ids, vec![listener.id, own.id]);
    assert_eq!(r.primary_slots(e.id).await.unwrap(), vec![(75_000, 95_000)]);
}

async fn store_copy_eviction_keeps_slot_copies<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let fp = fingerprint(r, &e, false, 1, &[(5, 5)]).await;
    // The oldest copy is the server's own.
    let own = store(r, &new_copy(&e, fp, 160_000, &[(10_000, 20_000)]), t0()).await;
    let mut listeners = Vec::new();
    for n in 1..5i64 {
        let c = new_copy(&e, fp, 160_000 + n * 10_000, &[]);
        let stored = store(r, &c, t0() + mins(n)).await;
        // Only slotless copies are evicted.
        assert!(!stored.removed_slots);
        listeners.push(stored.id);
    }
    let kept: Vec<Uuid> = r
        .copies_for_episode(e.id)
        .await
        .unwrap()
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(kept, vec![listeners[3], listeners[2], listeners[1], own.id]);
}

async fn store_copy_never_evicts_the_new_copy<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let fp = fingerprint(r, &e, false, 1, &[(5, 5)]).await;
    let mut slotted = Vec::new();
    for n in 0..4i64 {
        let c = new_copy(&e, fp, 160_000 + n * 10_000, &[(10_000, 20_000)]);
        slotted.push(store(r, &c, t0() + mins(n)).await.id);
    }
    // A fifth copy, without slots, is kept: the oldest slotted copy goes instead.
    let new = store(r, &new_copy(&e, fp, 210_000, &[]), t0() + mins(10)).await;
    assert!(new.removed_slots);
    let kept: Vec<Uuid> = r
        .copies_for_episode(e.id)
        .await
        .unwrap()
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(kept, vec![new.id, slotted[3], slotted[2], slotted[1]]);
}

async fn copies_cascade_with_fingerprint<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let keep = episode(r, p.id, year(2023)).await;
    let fp = fingerprint(r, &e, false, 1, &[(5, 5)]).await;
    let fp_keep = fingerprint(r, &keep, false, 1, &[(5, 6)]).await;
    store(r, &new_copy(&e, fp, 175_000, &[(0, 15_000)]), t0()).await;
    store(r, &new_copy(&keep, fp_keep, 175_000, &[]), t0()).await;

    r.exec(format!("DELETE FROM episode_fingerprints WHERE id = {fp}"))
        .await;
    assert!(r.copies_for_episode(e.id).await.unwrap().is_empty());
    assert!(r.primary_slots(e.id).await.unwrap().is_empty());
    assert_eq!(r.copies_for_episode(keep.id).await.unwrap().len(), 1);

    // Purging the podcast removes the rest.
    r.purge(Some(p.id)).await.unwrap();
    assert!(r.copies_for_episode(keep.id).await.unwrap().is_empty());
    assert_eq!(
        r.count("SELECT COUNT(*) FROM episode_copies".to_string())
            .await,
        0
    );
}

async fn primary_slots_concatenates<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let other = episode(r, p.id, year(2023)).await;
    let fp = fingerprint(r, &e, false, 1, &[(5, 5)]).await;
    assert!(r.primary_slots(e.id).await.unwrap().is_empty());

    store(
        r,
        &new_copy(&e, fp, 175_000, &[(0, 15_000), (75_000, 95_000)]),
        t0(),
    )
    .await;
    store(r, &new_copy(&e, fp, 190_000, &[]), t0() + mins(1)).await;
    store(
        r,
        &new_copy(&e, fp, 205_000, &[(70_000, 90_000)]),
        t0() + mins(2),
    )
    .await;

    let mut slots = r.primary_slots(e.id).await.unwrap();
    slots.sort();
    assert_eq!(slots, vec![(0, 15_000), (70_000, 90_000), (75_000, 95_000)]);
    assert!(r.primary_slots(other.id).await.unwrap().is_empty());
}

async fn analysed_content_length_reads_fingerprint<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let none = episode(r, p.id, year(2023)).await;
    assert_eq!(r.analysed_content_length(e.id).await.unwrap(), None);
    fingerprint(r, &e, false, 1, &[(5, 5)]).await;
    assert_eq!(
        r.analysed_content_length(e.id).await.unwrap(),
        Some(2_400_000)
    );
    assert_eq!(r.analysed_content_length(none.id).await.unwrap(), None);

    // A fingerprint stored without a Content-Length reads as None.
    r.exec(format!(
        "UPDATE episode_fingerprints SET content_length = NULL WHERE episode_id = '{}'",
        e.id
    ))
    .await;
    assert_eq!(r.analysed_content_length(e.id).await.unwrap(), None);
}

// ---------------------------------------------------------------------------
// Analysis on request (docs/specs/analysis-requests-phase1.md)
// ---------------------------------------------------------------------------

fn date(y: i32, m: u32, d: u32) -> Option<DateTime<Utc>> {
    Some(Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap())
}

fn episode_ids(metas: Vec<FingerprintMeta>) -> Vec<Uuid> {
    metas.into_iter().map(|m| m.episode_id).collect()
}

fn candidate_ids(c: Vec<EpisodeCandidate>) -> Vec<Uuid> {
    c.into_iter().map(|c| c.id).collect()
}

async fn fingerprint_ids<R: Repo>(r: &R, podcast: Uuid) -> Vec<i64> {
    let mut ids: Vec<i64> = r
        .fingerprints_for_podcast(podcast)
        .await
        .unwrap()
        .iter()
        .map(|m| m.id)
        .collect();
    ids.sort_unstable();
    ids
}

fn sorted(mut v: Vec<i64>) -> Vec<i64> {
    v.sort_unstable();
    v
}

async fn enqueue_stores_origin_and_requester<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let u = user(r, false).await;
    let other = user(r, false).await;
    let asked = episode(r, p.id, year(2024)).await;
    let auto = episode(r, p.id, year(2023)).await;

    assert!(
        r.enqueue(
            asked.id,
            p.id,
            PRIORITY_SOON,
            REQUEST_RANK,
            JobOrigin::Request,
            Some(u),
            t0()
        )
        .await
        .unwrap()
    );
    assert!(
        r.enqueue(
            auto.id,
            p.id,
            PRIORITY_BACKFILL,
            1,
            JobOrigin::Backfill,
            None,
            t0()
        )
        .await
        .unwrap()
    );
    let j = job(r, asked.id).await;
    assert_eq!(
        (j.origin, j.requested_by, j.priority, j.sort_rank),
        (JobOrigin::Request, Some(u), PRIORITY_SOON, REQUEST_RANK)
    );
    let j = job(r, auto.id).await;
    assert_eq!((j.origin, j.requested_by), (JobOrigin::Backfill, None));

    // A second enqueue changes nothing: no promotion, no new requester.
    assert!(
        !r.enqueue(
            auto.id,
            p.id,
            PRIORITY_SOON,
            REQUEST_RANK,
            JobOrigin::Request,
            Some(other),
            t0()
        )
        .await
        .unwrap()
    );
    let j = job(r, auto.id).await;
    assert_eq!(
        (j.origin, j.requested_by, j.priority),
        (JobOrigin::Backfill, None, PRIORITY_BACKFILL)
    );

    // queued_requests_for counts the user's queued jobs only.
    assert_eq!(r.queued_requests_for(u).await.unwrap(), 1);
    assert_eq!(r.queued_requests_for(other).await.unwrap(), 0);
    assert_eq!(
        claim(r, t0(), PRIORITY_SOON).await.unwrap().episode_id,
        asked.id
    );
    assert_eq!(
        r.queued_requests_for(u).await.unwrap(),
        0,
        "running is not queued"
    );

    // Rows from before migration 009 (NULL) or with an unknown value count as requeue.
    r.exec(format!(
        "UPDATE analysis_jobs SET origin = NULL WHERE episode_id = '{}'",
        auto.id
    ))
    .await;
    assert_eq!(job(r, auto.id).await.origin, JobOrigin::Requeue);
    r.exec(format!(
        "UPDATE analysis_jobs SET origin = 'ahead' WHERE episode_id = '{}'",
        auto.id
    ))
    .await;
    assert_eq!(job(r, auto.id).await.origin, JobOrigin::Requeue);

    // Every origin round-trips.
    for o in JobOrigin::ALL {
        let e = episode(r, p.id, year(2020)).await;
        r.enqueue(e.id, p.id, PRIORITY_LOW, 0, o, None, t0())
            .await
            .unwrap();
        assert_eq!(job(r, e.id).await.origin, o);
    }
}

async fn claim_next_skips_excluded_users_except_playing<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let capped = user(r, false).await;
    let free = user(r, false).await;
    let bystander = user(r, false).await;
    let asked = episode(r, p.id, year(2024)).await; // capped, soon
    let promoted = episode(r, p.id, year(2023)).await; // capped, then playing
    let automatic = episode(r, p.id, year(2022)).await; // nobody, new
    let free_next = episode(r, p.id, year(2021)).await; // free, backfill

    r.enqueue(
        asked.id,
        p.id,
        PRIORITY_SOON,
        REQUEST_RANK,
        JobOrigin::Request,
        Some(capped),
        t0(),
    )
    .await
    .unwrap();
    r.enqueue(
        promoted.id,
        p.id,
        PRIORITY_SOON,
        REQUEST_RANK,
        JobOrigin::Request,
        Some(capped),
        t0(),
    )
    .await
    .unwrap();
    assert!(r.promote(promoted.id, PRIORITY_PLAYING).await.unwrap());
    r.enqueue(
        automatic.id,
        p.id,
        PRIORITY_NEW,
        0,
        JobOrigin::New,
        None,
        t0(),
    )
    .await
    .unwrap();
    r.enqueue(
        free_next.id,
        p.id,
        PRIORITY_BACKFILL,
        REQUEST_RANK - 1,
        JobOrigin::Request,
        Some(free),
        t0(),
    )
    .await
    .unwrap();

    let excluded = [bystander, capped];
    let mut claimed = Vec::new();
    while let Some(j) = r
        .claim_next(t0(), t0() + mins(LEASE_MIN), PRIORITY_LOW, &excluded)
        .await
        .unwrap()
    {
        claimed.push(j.episode_id);
    }
    assert_eq!(
        claimed,
        vec![promoted.id, automatic.id, free_next.id],
        "the capped user's soon job waits; promoted to playing it does not"
    );
    assert_eq!(job(r, asked.id).await.status, JobStatus::Queued);

    // An empty list excludes nobody.
    let j = r
        .claim_next(t0(), t0() + mins(LEASE_MIN), PRIORITY_LOW, &[])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(j.episode_id, asked.id);
}

async fn finish_job_clears_requester_on_terminal_only<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let u = user(r, false).await;
    for status in [JobStatus::Done, JobStatus::Failed, JobStatus::Unsupported] {
        let e = episode(r, p.id, year(2024)).await;
        r.enqueue(
            e.id,
            p.id,
            PRIORITY_SOON,
            REQUEST_RANK,
            JobOrigin::Request,
            Some(u),
            t0(),
        )
        .await
        .unwrap();
        let j = claim(r, t0(), PRIORITY_SOON).await.unwrap();
        assert_eq!((j.episode_id, j.requested_by), (e.id, Some(u)));
        assert!(
            r.finish_job(e.id, j.attempts, &outcome(status, Some("x")), t0())
                .await
                .unwrap()
        );
        let j = job(r, e.id).await;
        assert_eq!(j.status, status);
        assert_eq!(j.requested_by, None, "{status:?} clears the requester");
        assert_eq!(j.origin, JobOrigin::Request, "the origin stays");
    }

    let e = episode(r, p.id, year(2024)).await;
    r.enqueue(
        e.id,
        p.id,
        PRIORITY_SOON,
        REQUEST_RANK,
        JobOrigin::Request,
        Some(u),
        t0(),
    )
    .await
    .unwrap();
    let j = claim(r, t0(), PRIORITY_SOON).await.unwrap();
    let retry = JobOutcome {
        status: JobStatus::Queued,
        reason: Some("network".to_string()),
        not_before: Some(t0() + mins(10)),
        analysed_duration_ms: None,
    };
    assert!(r.finish_job(e.id, j.attempts, &retry, t0()).await.unwrap());
    assert_eq!(job(r, e.id).await.requested_by, Some(u), "a retry keeps it");
    assert_eq!(r.queued_requests_for(u).await.unwrap(), 1);
    let j = claim(r, t0() + mins(10), PRIORITY_SOON).await.unwrap();
    assert_eq!(j.requested_by, Some(u));
    assert!(
        r.finish_job(
            e.id,
            j.attempts,
            &outcome(JobStatus::Done, None),
            t0() + mins(11)
        )
        .await
        .unwrap()
    );
    assert_eq!(job(r, e.id).await.requested_by, None);
}

async fn requeue_sets_origin_requeue<R: Repo>(r: &R) {
    let p = podcast(r, 2).await;
    let u = user(r, false).await;
    let done_fp = episode(r, p.id, year(2021)).await;
    let failed = episode(r, p.id, year(2022)).await;
    let outdated = episode(r, p.id, year(2023)).await;

    fingerprint(r, &done_fp, false, 1, &[]).await;
    run_job(r, &failed, JobStatus::Failed, Some("http_404"), t0()).await;
    fingerprint(r, &outdated, false, 0, &[]).await;
    // Finishing cleared the requester; put one back to see the requeues clear it.
    for e in [&done_fp, &failed, &outdated] {
        r.exec(format!(
            "UPDATE analysis_jobs SET origin = 'request', requested_by = '{u}' WHERE episode_id = '{}'",
            e.id
        ))
        .await;
    }

    assert_eq!(r.requeue_outdated(1, t0() + mins(1)).await.unwrap(), 1);
    let j = job(r, outdated.id).await;
    assert_eq!(
        (j.status, j.priority, j.origin, j.requested_by),
        (JobStatus::Queued, PRIORITY_LOW, JobOrigin::Requeue, None)
    );

    assert_eq!(r.requeue(Some(p.id), t0() + mins(2)).await.unwrap(), 2);
    for e in [&done_fp, &failed] {
        let j = job(r, e.id).await;
        assert_eq!(
            (j.status, j.priority, j.sort_rank, j.origin, j.requested_by),
            (
                JobStatus::Queued,
                PRIORITY_BACKFILL,
                2,
                JobOrigin::Requeue,
                None
            )
        );
    }
    assert_eq!(r.queued_requests_for(u).await.unwrap(), 0);
}

async fn jobs_for_episodes_returns_listed<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let q = podcast(r, 1).await;
    let u = user(r, false).await;
    let a = episode(r, p.id, year(2022)).await;
    let b = episode(r, p.id, year(2023)).await;
    let without_job = episode(r, p.id, year(2024)).await;
    let elsewhere = episode(r, q.id, year(2024)).await;
    r.enqueue(a.id, p.id, PRIORITY_NEW, 0, JobOrigin::New, None, t0())
        .await
        .unwrap();
    r.enqueue(
        b.id,
        p.id,
        PRIORITY_SOON,
        REQUEST_RANK,
        JobOrigin::Request,
        Some(u),
        t0(),
    )
    .await
    .unwrap();
    r.enqueue(
        elsewhere.id,
        q.id,
        PRIORITY_NEW,
        0,
        JobOrigin::New,
        None,
        t0(),
    )
    .await
    .unwrap();

    let mut jobs = r
        .jobs_for_episodes(&[b.id, without_job.id, a.id])
        .await
        .unwrap();
    jobs.sort_by_key(|j| j.episode_id);
    let mut expected = vec![
        (a.id, JobOrigin::New, None, PRIORITY_NEW),
        (b.id, JobOrigin::Request, Some(u), PRIORITY_SOON),
    ];
    expected.sort_by_key(|e| e.0);
    assert_eq!(
        jobs.iter()
            .map(|j| (j.episode_id, j.origin, j.requested_by, j.priority))
            .collect::<Vec<_>>(),
        expected
    );
    assert!(r.jobs_for_episodes(&[]).await.unwrap().is_empty());
    assert!(
        r.jobs_for_episodes(&[without_job.id])
            .await
            .unwrap()
            .is_empty()
    );
}

async fn episodes_after_ascending_ties_and_undated<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let q = podcast(r, 1).await;
    let e2020 = episode(r, p.id, year(2020)).await;
    // Three episodes released together: created_at, then id, breaks the tie.
    let tie_late = episode(r, p.id, year(2021)).await;
    let tie_early = episode(r, p.id, year(2021)).await;
    let tie_early_2 = episode(r, p.id, year(2021)).await;
    let e2022 = episode(r, p.id, year(2022)).await;
    let e2023 = episode(r, p.id, year(2023)).await;
    let undated = episode(r, p.id, None).await;
    let elsewhere = episode(r, q.id, date(2020, 12, 1)).await;
    let at = |h: u32| Utc.with_ymd_and_hms(2026, 1, 2, h, 0, 0).unwrap();
    // Mixed formats on SQLite: the order must not come from text comparison.
    r.set_created_at(tie_late.id, at(13), Style::Space).await;
    r.set_created_at(tie_early.id, at(9), Style::Default).await;
    r.set_created_at(tie_early_2.id, at(9), Style::Default)
        .await;
    r.enqueue(e2022.id, p.id, PRIORITY_NEW, 0, JobOrigin::New, None, t0())
        .await
        .unwrap();

    let after = |e: Uuid, n: i64| r.episodes_after(p.id, e, n);
    let all = after(e2020.id, 10).await.unwrap();
    let urls = EpisodeRepo::primary_urls(r, &[tie_early.id]).await.unwrap();
    assert_eq!(all[0].url, urls.get(&tie_early.id).cloned(), "primary URL");
    assert_eq!(all[0].mimetype.as_deref(), Some("audio/mpeg"));
    assert_eq!(
        candidate_ids(all),
        vec![
            tie_early.id,
            tie_early_2.id,
            tie_late.id,
            e2022.id,
            e2023.id
        ],
        "nearest first; jobs included; undated and other podcasts left out"
    );
    assert_eq!(
        candidate_ids(after(tie_early.id, 2).await.unwrap()),
        vec![tie_early_2.id, tie_late.id]
    );
    assert_eq!(
        candidate_ids(after(tie_late.id, 5).await.unwrap()),
        vec![e2022.id, e2023.id]
    );
    assert!(
        after(e2023.id, 5).await.unwrap().is_empty(),
        "nothing newer"
    );
    assert!(
        after(undated.id, 5).await.unwrap().is_empty(),
        "undated target"
    );
    assert!(after(e2020.id, 0).await.unwrap().is_empty());
    assert!(after(Uuid::now_v7(), 5).await.unwrap().is_empty());
    assert!(!candidate_ids(after(e2020.id, 10).await.unwrap()).contains(&elsewhere.id));
}

async fn peer_fingerprints_nearest_by_release<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let q = podcast(r, 1).await;
    let target = episode(r, p.id, date(2020, 6, 1)).await;
    let may = episode(r, p.id, date(2020, 5, 1)).await; // 31 days
    let july = episode(r, p.id, date(2020, 7, 15)).await; // 44 days
    let march = episode(r, p.id, date(2020, 3, 1)).await; // 92 days
    let next_year = episode(r, p.id, date(2021, 1, 1)).await; // 214 days
    let old = episode(r, p.id, date(2018, 6, 1)).await;
    let ancient = episode(r, p.id, date(2010, 6, 1)).await;
    let undated = episode(r, p.id, None).await;
    let elsewhere = episode(r, q.id, date(2020, 6, 2)).await;
    for e in [
        &target, &may, &july, &march, &next_year, &old, &ancient, &undated, &elsewhere,
    ] {
        fingerprint(r, e, false, 1, &[]).await;
    }

    let peers = episode_ids(r.peer_fingerprints(p.id, target.id, 3).await.unwrap());
    assert_eq!(peers, vec![may.id, july.id, march.id]);
    let peers = episode_ids(r.peer_fingerprints(p.id, target.id, 20).await.unwrap());
    assert_eq!(
        peers,
        vec![
            may.id,
            july.id,
            march.id,
            next_year.id,
            old.id,
            ancient.id,
            undated.id
        ],
        "own fingerprint and other podcasts left out, undated last"
    );
    let metas = r.peer_fingerprints(p.id, target.id, 1).await.unwrap();
    assert_eq!(metas[0].podcast_id, p.id);
    assert!(
        r.peer_fingerprints(p.id, target.id, 0)
            .await
            .unwrap()
            .is_empty()
    );

    // An episode without a fingerprint of its own still gets its neighbours.
    let unanalysed = episode(r, p.id, date(2010, 7, 1)).await;
    let peers = episode_ids(r.peer_fingerprints(p.id, unanalysed.id, 2).await.unwrap());
    assert_eq!(peers, vec![ancient.id, old.id]);
}

async fn peer_fingerprints_undated_target_newest_first<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let target = episode(r, p.id, None).await;
    let e2018 = episode(r, p.id, year(2018)).await;
    let e2021 = episode(r, p.id, year(2021)).await;
    let e2020 = episode(r, p.id, year(2020)).await;
    let undated_old = episode(r, p.id, None).await;
    let undated_new = episode(r, p.id, None).await;
    let day = |d: u32| Utc.with_ymd_and_hms(2026, 1, d, 0, 0, 0).unwrap();
    r.set_created_at(undated_old.id, day(1), Style::Default)
        .await;
    r.set_created_at(undated_new.id, day(2), Style::Default)
        .await;
    r.set_created_at(target.id, day(3), Style::Default).await;
    for e in [&target, &e2018, &e2021, &e2020, &undated_old, &undated_new] {
        fingerprint(r, e, false, 1, &[]).await;
    }
    let newest_first = vec![e2021.id, e2020.id, e2018.id, undated_new.id, undated_old.id];
    assert_eq!(
        episode_ids(r.peer_fingerprints(p.id, target.id, 20).await.unwrap()),
        newest_first
    );
    assert_eq!(
        episode_ids(r.peer_fingerprints(p.id, target.id, 2).await.unwrap()),
        vec![e2021.id, e2020.id]
    );
    // An unknown episode excludes nothing and also gets the newest order.
    assert_eq!(
        episode_ids(r.peer_fingerprints(p.id, Uuid::now_v7(), 20).await.unwrap()),
        vec![
            e2021.id,
            e2020.id,
            e2018.id,
            target.id,
            undated_new.id,
            undated_old.id
        ]
    );
}

async fn prune_keeps_newest_then_recently_used<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let mut eps = Vec::new();
    for y in 2001..=2006 {
        eps.push(episode(r, p.id, year(y)).await);
    }
    let mut fps = Vec::new();
    for e in &eps {
        fps.push(fingerprint(r, e, false, 1, &[]).await);
    }
    let [f1, f2, f3, f4, f5, f6] = [fps[0], fps[1], fps[2], fps[3], fps[4], fps[5]];
    r.touch_fingerprints(&[], t0() + mins(9)).await.unwrap();
    r.touch_fingerprints(&[f1], t0() + mins(3)).await.unwrap();
    r.touch_fingerprints(&[f3], t0() + mins(2)).await.unwrap();
    r.replace_matches(f6, &[fp_match(f6, f2, (0, 9), (0, 9))])
        .await
        .unwrap();

    // keep 2 (f6, f5, newest by release), then max - keep = 2 of the older ones
    // by last use: f1 (+3 min), f3 (+2 min). f4 and f2 (stored at t0) go.
    let (deleted, partners) = r
        .prune_fingerprints(Some(p.id), 2, 4, long_ago())
        .await
        .unwrap();
    assert_eq!(deleted, sorted(vec![f2, f4]));
    assert_eq!(partners, vec![f6]);
    assert_eq!(fingerprint_ids(r, p.id).await, sorted(vec![f1, f3, f5, f6]));
    assert_eq!(
        r.prune_fingerprints(Some(p.id), 2, 4, long_ago())
            .await
            .unwrap(),
        (vec![], vec![])
    );
    // A smaller max drops the least recently used of the older ones.
    let (deleted, _) = r
        .prune_fingerprints(Some(p.id), 2, 3, long_ago())
        .await
        .unwrap();
    assert_eq!(deleted, vec![f3]);
}

async fn prune_removes_unused_outside_newest<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e0 = episode(r, p.id, year(2000)).await;
    let e1 = episode(r, p.id, year(2001)).await;
    let e2 = episode(r, p.id, year(2002)).await;
    let e3 = episode(r, p.id, year(2003)).await;
    let e4 = episode(r, p.id, year(2004)).await;
    let e5 = episode(r, p.id, year(2005)).await;
    let late = episode(r, p.id, year(1999)).await;
    let f0 = fingerprint(r, &e0, false, 1, &[]).await;
    let f1 = fingerprint(r, &e1, false, 1, &[(1, 1)]).await;
    let f2 = fingerprint(r, &e2, false, 1, &[]).await;
    let f3 = fingerprint(r, &e3, false, 1, &[]).await;
    let f4 = fingerprint(r, &e4, false, 1, &[]).await;
    let f5 = fingerprint(r, &e5, false, 1, &[]).await;
    // Stored 40 days later: a new fingerprint is "used" when stored.
    let f_late = fingerprint_at(r, &late, false, 1, &[], t0() + Duration::days(40)).await;
    r.touch_fingerprints(&[f2], t0() + Duration::days(30))
        .await
        .unwrap();
    // A row from before migration 012 ran: no last use. It is never "unused
    // since", and ranks last by use.
    r.exec(format!(
        "UPDATE episode_fingerprints SET last_used_at = NULL WHERE id = {f0}"
    ))
    .await;

    // keep 2 (f5, f4) whatever their use; f1 and f3 unused since t0.
    let cutoff = t0() + Duration::days(20);
    let (deleted, partners) = r
        .prune_fingerprints(Some(p.id), 2, 200, cutoff)
        .await
        .unwrap();
    assert_eq!(deleted, sorted(vec![f1, f3]));
    assert!(partners.is_empty());
    assert_eq!(
        fingerprint_ids(r, p.id).await,
        sorted(vec![f0, f2, f4, f5, f_late])
    );
    assert_eq!(
        r.count(format!(
            "SELECT COUNT(*) FROM fingerprint_postings WHERE fp_id = {f1}"
        ))
        .await,
        0
    );
    // max - keep = 2 of the older ones: f_late (+40 d), f2 (+30 d); NULL ranks last.
    let (deleted, _) = r
        .prune_fingerprints(Some(p.id), 2, 4, cutoff)
        .await
        .unwrap();
    assert_eq!(deleted, vec![f0]);
}

async fn prune_all_podcasts_when_none<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let q = podcast(r, 1).await;
    let mut by_podcast = Vec::new();
    for pod in [&p, &q] {
        let mut fps = Vec::new();
        for y in [2001, 2002, 2003] {
            let e = episode(r, pod.id, year(y)).await;
            fps.push(fingerprint(r, &e, false, 1, &[]).await);
        }
        by_podcast.push(fps);
    }
    let (p_fps, q_fps) = (&by_podcast[0], &by_podcast[1]);

    let (deleted, _) = r
        .prune_fingerprints(Some(p.id), 1, 1, long_ago())
        .await
        .unwrap();
    assert_eq!(
        deleted,
        sorted(vec![p_fps[0], p_fps[1]]),
        "one podcast only"
    );
    assert_eq!(fingerprint_ids(r, q.id).await, sorted(q_fps.clone()));

    // None: each podcast keeps its own newest (ranked per podcast).
    let (deleted, _) = r.prune_fingerprints(None, 1, 1, long_ago()).await.unwrap();
    assert_eq!(deleted, sorted(vec![q_fps[0], q_fps[1]]));
    assert_eq!(fingerprint_ids(r, p.id).await, vec![p_fps[2]]);
    assert_eq!(fingerprint_ids(r, q.id).await, vec![q_fps[2]]);
    assert_eq!(
        r.prune_fingerprints(None, 1, 1, t0() + Duration::days(365))
            .await
            .unwrap(),
        (vec![], vec![]),
        "the newest keep are never removed for age"
    );
}

async fn segment_counts_counts_per_episode<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let three = episode(r, p.id, year(2022)).await;
    let one = episode(r, p.id, year(2023)).await;
    let none = episode(r, p.id, year(2024)).await;
    r.replace_for_episode(
        three.id,
        &[
            seg(three.id, 0, 9_000, SegmentKind::Intro, 1),
            seg(three.id, 40_000, 60_000, SegmentKind::Ad, 1),
            seg(three.id, 140_000, 149_000, SegmentKind::Outro, 1),
        ],
    )
    .await
    .unwrap();
    r.replace_for_episode(one.id, &[seg(one.id, 0, 5_000, SegmentKind::Unknown, 1)])
        .await
        .unwrap();
    assert_eq!(
        r.segment_counts(&[three.id, one.id, none.id, Uuid::now_v7(), one.id])
            .await
            .unwrap(),
        HashMap::from([(three.id, 3), (one.id, 1)])
    );
}

/// The podcast page fixture of docs/specs/player-phase-b.md: e1, e2 and e3
/// come from a feed read, e4 from an action upload; e1, e2 and e4 are
/// analysed, e3 failed. Returns the podcast, the four episodes and three users.
async fn cuts_fixture<R: Repo>(r: &R) -> (Podcast, [Episode; 4], [Uuid; 3]) {
    let p = podcast(r, 1).await;
    let e1 = episode(r, p.id, Some(t0())).await;
    let e2 = episode(r, p.id, Some(t0())).await;
    let e3 = episode(r, p.id, Some(t0())).await;
    let (e4, _) = bare_episode(r, p.id).await;
    run_job(r, &e1, JobStatus::Done, None, t0()).await;
    run_job(r, &e2, JobStatus::Done, None, t0()).await;
    run_job(r, &e3, JobStatus::Failed, Some("http_404"), t0()).await;
    run_job(r, &e4, JobStatus::Done, None, t0()).await;
    let (u1, u2, u3) = (
        user(r, false).await,
        user(r, false).await,
        user(r, false).await,
    );

    let suppressed = seg(e1.id, 90_000, 95_000, SegmentKind::Ad, 1);
    r.replace_for_episode(
        e1.id,
        &[
            seg(e1.id, 0, 5_000, SegmentKind::Intro, 1),
            seg(e1.id, 30_000, 60_000, SegmentKind::Ad, 1),
            suppressed.clone(),
        ],
    )
    .await
    .unwrap();
    let mine = seg(e2.id, 120_000, 125_000, SegmentKind::Ad, 1);
    r.replace_for_episode(
        e2.id,
        &[
            seg(e2.id, 70_000, 100_000, SegmentKind::Ad, 1),
            seg(e2.id, 140_000, 150_000, SegmentKind::Outro, 1),
            mine.clone(),
        ],
    )
    .await
    .unwrap();
    r.replace_for_episode(e3.id, &[seg(e3.id, 0, 10_000, SegmentKind::Ad, 1)])
        .await
        .unwrap();
    r.replace_for_episode(e4.id, &[seg(e4.id, 0, 10_000, SegmentKind::Ad, 1)])
        .await
        .unwrap();
    // Two users suppress the 90 000 ad for everyone; the 120 000 one is only u1's.
    assert!(r.add_report(suppressed.id, u2, t0()).await.unwrap());
    assert!(r.add_report(suppressed.id, u3, t0()).await.unwrap());
    assert!(r.add_report(mine.id, u1, t0()).await.unwrap());
    (p, [e1, e2, e3, e4], [u1, u2, u3])
}

async fn podcast_cuts_rules<R: Repo>(r: &R) {
    let (p, _, [u1, u2, _]) = cuts_fixture(r).await;
    // e3 failed and e4 not from a feed count nowhere.
    assert_eq!(
        r.podcast_cuts(p.id, u1).await.unwrap(),
        PodcastCuts {
            episodes: 3,
            analysed: 2,
            analysed_ms: 300_000,
            ad_ms: 60_000,
            intros: 1,
            outros: 1,
        }
    );
    // The 120 000 ad is only u1's report.
    assert_eq!(
        r.podcast_cuts(p.id, u2).await.unwrap(),
        PodcastCuts {
            episodes: 3,
            analysed: 2,
            analysed_ms: 300_000,
            ad_ms: 65_000,
            intros: 1,
            outros: 1,
        }
    );

    let p2 = podcast(r, 1).await;
    episode(r, p2.id, Some(t0())).await;
    assert_eq!(
        r.podcast_cuts(p2.id, u1).await.unwrap(),
        PodcastCuts {
            episodes: 1,
            ..PodcastCuts::default()
        }
    );
}

async fn cut_rows_rules<R: Repo>(r: &R) {
    let (_, [e1, e2, e3, e4], [u1, u2, _]) = cuts_fixture(r).await;
    let rows = r.cut_rows(&[e1.id, e2.id, e3.id], u1).await.unwrap();
    let mut expected_ids = vec![e1.id, e1.id, e1.id, e2.id, e2.id, e2.id, e3.id];
    expected_ids.sort();
    assert_eq!(
        rows.iter().map(|c| c.episode_id).collect::<Vec<_>>(),
        expected_ids
    );
    let of = |ep: Uuid| -> Vec<(i64, i64, SegmentKind, Option<i64>, bool, bool)> {
        rows.iter()
            .filter(|c| c.episode_id == ep)
            .map(|c| {
                (
                    c.start_ms,
                    c.end_ms,
                    c.kind,
                    c.analysed_duration_ms,
                    c.reported_by_me,
                    c.suppressed,
                )
            })
            .collect()
    };
    assert_eq!(
        of(e1.id),
        vec![
            (0, 5_000, SegmentKind::Intro, Some(150_000), false, false),
            (30_000, 60_000, SegmentKind::Ad, Some(150_000), false, false),
            (90_000, 95_000, SegmentKind::Ad, Some(150_000), false, true),
        ]
    );
    assert_eq!(
        of(e2.id),
        vec![
            (
                70_000,
                100_000,
                SegmentKind::Ad,
                Some(150_000),
                false,
                false
            ),
            (
                120_000,
                125_000,
                SegmentKind::Ad,
                Some(150_000),
                true,
                false
            ),
            (
                140_000,
                150_000,
                SegmentKind::Outro,
                Some(150_000),
                false,
                false
            ),
        ]
    );
    // `outcome` sets a duration only for a done job.
    assert_eq!(
        of(e3.id),
        vec![(0, 10_000, SegmentKind::Ad, None, false, false)]
    );

    // The map does not filter on feed reads.
    let e4_rows = r.cut_rows(&[e4.id], u1).await.unwrap();
    assert_eq!(e4_rows.len(), 1);
    assert_eq!(e4_rows[0].episode_id, e4.id);
    assert!(r.cut_rows(&[], u1).await.unwrap().is_empty());

    let for_u2 = r.cut_rows(&[e1.id], u2).await.unwrap();
    let reported = for_u2.iter().find(|c| c.start_ms == 90_000).unwrap();
    assert!(reported.reported_by_me && reported.suppressed);
}

async fn list_for_podcast_breaks_ties_by_created_at<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let first = episode(r, p.id, year(2024)).await;
    let second = episode(r, p.id, year(2024)).await;
    let third = episode(r, p.id, year(2024)).await;
    let at = |h: u32| Utc.with_ymd_and_hms(2026, 1, 2, h, 0, 0).unwrap();
    // created_at against the insertion order, so the id cannot explain the result.
    r.set_created_at(first.id, at(12), Style::Default).await;
    r.set_created_at(second.id, at(8), Style::Default).await;
    r.set_created_at(third.id, at(10), Style::Default).await;

    let mut seen = Vec::new();
    for offset in [0, 2] {
        let page = EpisodeRepo::list_for_podcast(r, p.id, 2, offset)
            .await
            .unwrap();
        seen.extend(page.into_iter().map(|e| e.id));
    }
    assert_eq!(seen, vec![first.id, third.id, second.id]);
}

/// 009–012 on a database with jobs and a fingerprint: the down files restore
/// the four-level scale, and running the migrations again shifts once. On
/// PostgreSQL this is the only run of 012 against existing rows.
async fn migrations_down_then_up_on_existing_rows<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let analysed = episode(r, p.id, year(2020)).await;
    fingerprint(r, &analysed, false, 1, &[]).await;
    let levels = [
        (PRIORITY_PLAYING, JobOrigin::Playing),
        (PRIORITY_NEW, JobOrigin::New),
        (PRIORITY_BACKFILL, JobOrigin::Backfill),
        (PRIORITY_LOW, JobOrigin::Requeue),
    ];
    let mut eps = Vec::new();
    for (priority, origin) in levels {
        let e = episode(r, p.id, year(2024)).await;
        r.enqueue(e.id, p.id, priority, 0, origin, None, t0())
            .await
            .unwrap();
        eps.push(e);
    }
    let columns = [
        ("analysis_jobs", "origin"),
        ("analysis_jobs", "requested_by"),
        ("episode_fingerprints", "last_used_at"),
    ];

    r.run_request_downs().await;
    for (table, column) in columns {
        assert!(!r.column_exists(table, column).await, "{column} dropped");
    }
    let mut old = Vec::new();
    for e in &eps {
        old.push(
            r.count(format!(
                "SELECT CAST(priority AS BIGINT) FROM analysis_jobs WHERE episode_id = '{}'",
                e.id
            ))
            .await,
        );
    }
    assert_eq!(old, vec![1, 2, 3, 4], "back to the old scale");

    r.migrate_again().await;
    for (table, column) in columns {
        assert!(r.column_exists(table, column).await, "{column} added again");
    }
    let mut jobs = Vec::new();
    for e in &eps {
        let j = job(r, e.id).await;
        jobs.push((j.priority, j.origin));
    }
    assert_eq!(jobs, levels.to_vec(), "shifted once, origins derived");
    assert_eq!(
        r.count(
            "SELECT COUNT(*) FROM episode_fingerprints WHERE last_used_at = analysed_at"
                .to_string()
        )
        .await,
        1
    );
    r.migrate_again().await;
    assert_eq!(
        job(r, eps[1].id).await.priority,
        PRIORITY_NEW,
        "a re-run shifts nothing"
    );
}

/// `other_start` is where the run starts on the other fingerprint, from
/// whichever side `matches_for` is asked (docs/specs/ad-detection-fixes.md,
/// the pre-roll slot: `y0 = other_start + (item - start)`).
async fn matches_for_returns_other_start<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let new = episode(r, p.id, year(2024)).await;
    let old = episode(r, p.id, year(2023)).await;
    let f_new = fingerprint(r, &new, false, 1, &[]).await;
    let f_old = fingerprint(r, &old, false, 1, &[]).await;
    // Two runs between the same pair, at different offsets: a pre-roll
    // (items 0..240 here, 2..242 there) and a mid-roll spot.
    r.replace_matches(
        f_new,
        &[
            fp_match(f_new, f_old, (0, 240), (2, 242)),
            fp_match(f_new, f_old, (5_000, 5_160), (7_311, 7_471)),
        ],
    )
    .await
    .unwrap();

    let from_new: Vec<(i32, i32, i32, i64)> = r
        .matches_for(f_new)
        .await
        .unwrap()
        .iter()
        .map(|m| (m.start, m.end, m.other_start, m.other_fp))
        .collect();
    assert_eq!(
        from_new,
        vec![(0, 240, 2, f_old), (5_000, 5_160, 7_311, f_old)]
    );

    let from_old: Vec<(i32, i32, i32, i64)> = r
        .matches_for(f_old)
        .await
        .unwrap()
        .iter()
        .map(|m| (m.start, m.end, m.other_start, m.other_fp))
        .collect();
    assert_eq!(
        from_old,
        vec![(2, 242, 0, f_new), (7_311, 7_471, 5_000, f_new)],
        "the stored a/b orientation does not leak into the view"
    );

    // Each view carries the other fingerprint's duration, in both orientations.
    r.exec(format!(
        "UPDATE episode_fingerprints SET duration_ms = 3696000 WHERE id = {f_old}"
    ))
    .await;
    let durations =
        |views: Vec<MatchView>| -> Vec<i64> { views.iter().map(|m| m.other_duration_ms).collect() };
    assert_eq!(
        durations(r.matches_for(f_new).await.unwrap()),
        vec![3_696_000, 3_696_000]
    );
    assert_eq!(
        durations(r.matches_for(f_old).await.unwrap()),
        vec![150_000, 150_000]
    );

    // An item inside the run maps to the same audio on the other side.
    let item = 5_100;
    let spot = r
        .matches_for(f_new)
        .await
        .unwrap()
        .into_iter()
        .find(|m| m.start <= item && item < m.end)
        .unwrap();
    assert_eq!(spot.other_start + (item - spot.start), 7_411);
}

// ---------------------------------------------------------------------------
// Listening skips (docs/specs/player-phase-a.md)
// ---------------------------------------------------------------------------

async fn listening_add_skips_upserts<R: Repo>(r: &R) {
    let u = user(r, false).await;
    let p = podcast(r, 1).await;
    let (d1, d2) = (day(), day().succ_opt().unwrap());
    r.add_skips(
        u,
        p.id,
        d1,
        &[(SegmentKind::Ad, 15), (SegmentKind::Intro, 8)],
    )
    .await
    .unwrap();
    r.add_skips(u, p.id, d1, &[(SegmentKind::Ad, 30)])
        .await
        .unwrap();
    r.add_skips(u, p.id, d2, &[(SegmentKind::Ad, 5)])
        .await
        .unwrap();

    // CAST: `skips` is INTEGER, read back as i64 on both backends.
    let read = |kind: &str, d: NaiveDate, column: &str| {
        format!(
            "SELECT CAST({column} AS BIGINT) FROM listening_skips
             WHERE user_id = '{u}' AND podcast_id = '{}' AND day = '{}' AND kind = '{kind}'",
            p.id,
            d.format("%Y-%m-%d")
        )
    };
    // Two calls on the same day add up seconds and skips.
    assert_eq!(r.count(read("ad", d1, "seconds")).await, 45);
    assert_eq!(r.count(read("ad", d1, "skips")).await, 2);
    // Another kind gets its own row.
    assert_eq!(r.count(read("intro", d1, "seconds")).await, 8);
    assert_eq!(r.count(read("intro", d1, "skips")).await, 1);
    // Another day gets its own row.
    assert_eq!(r.count(read("ad", d2, "seconds")).await, 5);
    assert_eq!(r.count(read("ad", d2, "skips")).await, 1);
    assert_eq!(
        r.count("SELECT COUNT(*) FROM listening_skips".to_string())
            .await,
        3
    );
}

async fn device<R: Repo>(r: &R, user: Uuid, uid: &str) -> Device {
    let now = Utc::now();
    DeviceRepo::upsert(
        r,
        &Device {
            id: Uuid::now_v7(),
            user_id: user,
            device_id: uid.to_string(),
            caption: uid.to_string(),
            device_type: DeviceType::Mobile,
            sync_group_id: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .unwrap()
}

/// One action of `user` on `episode` from `device`, total 1800.
#[allow(clippy::too_many_arguments)]
async fn action<R: Repo>(
    r: &R,
    user: Uuid,
    device: Uuid,
    episode: Uuid,
    kind: EpisodeActionType,
    started: Option<i32>,
    position: i32,
    at: DateTime<Utc>,
) {
    EpisodeActionRepo::create(
        r,
        &EpisodeAction {
            id: Uuid::now_v7(),
            user_id: user,
            device_id: Some(device),
            episode_id: episode,
            action: kind,
            podcast_ref_url: None,
            episode_ref_url: None,
            started,
            position: Some(position),
            total: Some(1800),
            timestamp: at,
            created_at: Utc::now(),
        },
    )
    .await
    .unwrap();
}

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

/// The stretch of `data` with this web flag and `started`.
fn find(
    data: &rpodder_core::listening::ListeningData,
    web: bool,
    started: Option<i64>,
) -> Option<rpodder_core::listening::Stretch> {
    data.stretches
        .iter()
        .find(|s| s.web == web && s.started == started)
        .cloned()
}

async fn listening_data_reads_stretches_and_skips<R: Repo>(r: &R) {
    let u = user(r, false).await;
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, None).await;
    let phone = device(r, u, "phone").await;
    let browser = device(r, u, "rpodder-web").await;
    let base = at("2026-06-10T12:00:00Z");
    let play = EpisodeActionType::Play;
    for (dev, started, position, when) in [
        (phone.id, Some(0), 60, base),
        (phone.id, Some(0), 300, base + mins(1)),
        (phone.id, Some(0), 50, at("2026-01-05T08:00:00Z")),
        (browser.id, Some(300), 600, base + mins(2)),
        (phone.id, None, 100, base + mins(3)),
        (phone.id, Some(0), 900, at("1970-01-01T00:00:10Z")),
        (phone.id, Some(10), 70, at("2026-06-01T00:00:00Z")),
        (phone.id, Some(20), 80, at("2026-05-31T23:59:59Z")),
        (phone.id, Some(30), 90, at("2026-06-01T00:00:00.500Z")),
    ] {
        action(r, u, dev, e.id, play, started, position, when).await;
    }
    action(
        r,
        u,
        phone.id,
        e.id,
        EpisodeActionType::Download,
        None,
        0,
        base + mins(4),
    )
    .await;
    r.add_skips(
        u,
        p.id,
        NaiveDate::from_ymd_opt(2026, 6, 10).unwrap(),
        &[(SegmentKind::Ad, 15)],
    )
    .await
    .unwrap();

    let june = NaiveDate::from_ymd_opt(2026, 6, 1);
    let data = r.listening_data(u, june).await.unwrap();
    assert_eq!(data.stretches.len(), 5);
    let phone0 = find(&data, false, Some(0)).expect("phone stretch at 0");
    assert_eq!(
        (phone0.position, phone0.total, phone0.first_at),
        (Some(300), Some(1800), base)
    );
    assert_eq!(phone0.podcast.id, p.id);
    assert_eq!(phone0.episode_id, e.id);
    assert_eq!(find(&data, true, Some(300)).unwrap().position, Some(600));
    assert_eq!(find(&data, false, None).unwrap().position, Some(100));
    assert!(find(&data, false, Some(10)).is_some(), "midnight is in");
    assert!(
        find(&data, false, Some(30)).is_some(),
        "a fraction past midnight is in"
    );
    assert!(
        find(&data, false, Some(20)).is_none(),
        "the second before is out"
    );
    assert_eq!(data.skips.len(), 1);
    let skip = &data.skips[0];
    assert_eq!(
        (
            skip.kind,
            skip.seconds,
            skip.skips,
            skip.podcast.title.as_str()
        ),
        (SegmentKind::Ad, 15, 1, p.title.as_str())
    );

    let all = r.listening_data(u, None).await.unwrap();
    assert_eq!(
        all.stretches.len(),
        6,
        "the 1970 play stays below the floor"
    );
    assert_eq!(
        find(&all, false, Some(0)).unwrap().first_at,
        at("2026-01-05T08:00:00Z")
    );
    assert!(find(&all, false, Some(20)).is_some());

    // A deleted device leaves its actions with a NULL device, still counted.
    r.exec(format!("DELETE FROM devices WHERE id = '{}'", phone.id))
        .await;
    let after = r.listening_data(u, None).await.unwrap();
    assert_eq!(after.stretches.len(), 6);
    assert_eq!(find(&after, false, Some(0)).unwrap().position, Some(300));
    assert_eq!(find(&after, false, None).unwrap().position, Some(100));

    let stranger = user(r, false).await;
    let none = r.listening_data(stranger, None).await.unwrap();
    assert!(none.stretches.is_empty() && none.skips.is_empty());
}

// ---------------------------------------------------------------------------
// Instance settings and the shared episode cache (docs/specs/episode-cache.md)
// ---------------------------------------------------------------------------

fn kv(key: &str, value: &str) -> (String, String) {
    (key.to_string(), value.to_string())
}

async fn instance_settings_apply_and_list<R: Repo>(r: &R) {
    let admin = user(r, true).await;
    assert!(r.all_settings().await.unwrap().is_empty());

    r.apply_settings(
        &[kv("cache.max_gb", "40"), kv("analysis.daily_mb", "100")],
        &[],
        Some(admin),
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(
        r.all_settings().await.unwrap(),
        vec![kv("analysis.daily_mb", "100"), kv("cache.max_gb", "40")],
        "ordered by key"
    );

    // Sets and removes in one call; the cache's own write has no author.
    let warning = r#"{"at":"2026-12-01T10:00:00Z","deleted":2}"#;
    r.apply_settings(
        &[
            kv("analysis.daily_mb", "-1"),
            kv("state.cache_warning", warning),
        ],
        &["cache.max_gb".to_string()],
        None,
        t0() + mins(1),
    )
    .await
    .unwrap();
    let kept = vec![
        kv("analysis.daily_mb", "-1"),
        kv("state.cache_warning", warning),
    ];
    assert_eq!(r.all_settings().await.unwrap(), kept);
    assert_eq!(
        r.count("SELECT COUNT(*) FROM instance_settings WHERE updated_by IS NULL".to_string())
            .await,
        2
    );

    // A failing call (no such user in `by`) writes nothing: its delete is
    // rolled back with the failed insert.
    let failed = r
        .apply_settings(
            &[kv("cache.retention_days", "7")],
            &["analysis.daily_mb".to_string()],
            Some(Uuid::now_v7()),
            t0() + mins(2),
        )
        .await;
    assert!(failed.is_err());
    assert_eq!(r.all_settings().await.unwrap(), kept);

    // An empty call writes nothing.
    r.apply_settings(&[], &[], Some(admin), t0() + mins(3))
        .await
        .unwrap();
    assert_eq!(r.all_settings().await.unwrap(), kept);

    // A deleted author leaves the row, without an author.
    let other = user(r, true).await;
    r.apply_settings(
        &[kv("cache.retention_days", "7")],
        &[],
        Some(other),
        t0() + mins(4),
    )
    .await
    .unwrap();
    let by_other = format!(
        "SELECT COUNT(*) FROM instance_settings
         WHERE key = 'cache.retention_days' AND updated_by = '{other}'"
    );
    assert_eq!(r.count(by_other).await, 1);
    UserRepo::delete(r, other).await.unwrap();
    assert_eq!(
        r.count(
            "SELECT COUNT(*) FROM instance_settings
             WHERE key = 'cache.retention_days' AND updated_by IS NULL"
                .to_string()
        )
        .await,
        1
    );
}

fn fresh_key() -> String {
    format!("episodes/{}.mp3", Uuid::now_v7())
}

fn ready_file(bytes: i64) -> ReadyFile {
    ReadyFile {
        bytes,
        mime: Some("audio/mpeg".to_string()),
        etag: Some("\"v1\"".to_string()),
        content_length: Some(bytes),
    }
}

async fn cache_entry<R: Repo>(r: &R, id: Uuid) -> CacheEntry {
    r.entry_by_id(id)
        .await
        .unwrap()
        .expect("cache entry exists")
}

/// A claim with a fresh id and key that must not hit the limit.
async fn claim_as<R: Repo>(
    r: &R,
    user: Uuid,
    episode: Uuid,
    reset_ready: bool,
    max_preparing: i64,
    at: DateTime<Utc>,
) -> (CacheEntry, bool) {
    match r
        .claim_entry(
            Some(user),
            episode,
            Uuid::now_v7(),
            &fresh_key(),
            reset_ready,
            max_preparing,
            at,
        )
        .await
        .unwrap()
    {
        ClaimOutcome::Claimed { entry, started } => (entry, started),
        ClaimOutcome::LimitReached => panic!("unexpected LimitReached"),
    }
}

/// How many of the claims started, and the entry ids they returned.
fn started_and_ids(claims: &[(CacheEntry, bool)]) -> (usize, HashSet<Uuid>) {
    (
        claims.iter().filter(|(_, started)| *started).count(),
        claims.iter().map(|(e, _)| e.id).collect(),
    )
}

async fn cache_entry_claim<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e1 = episode(r, p.id, year(2024)).await;
    let (alice, bob) = (user(r, false).await, user(r, false).await);

    // No row: the insert starts a download with the given id and key.
    let (id, k1) = (Uuid::now_v7(), fresh_key());
    let ClaimOutcome::Claimed { entry, started } = r
        .claim_entry(Some(alice), e1.id, id, &k1, false, 2, t0())
        .await
        .unwrap()
    else {
        panic!("limit reached")
    };
    assert!(started);
    let first = CacheEntry {
        id,
        episode_id: Some(e1.id),
        requested_by: Some(alice),
        state: CacheState::Preparing,
        match_kind: CacheMatch::Pending,
        alignment: None,
        storage_key: k1.clone(),
        mime: None,
        bytes: 0,
        duration_ms: None,
        etag: None,
        content_length: None,
        error: None,
        created_at: t0(),
        last_used_at: t0(),
    };
    assert_eq!(entry, first);
    assert_eq!(
        r.entry_for_episode(e1.id).await.unwrap(),
        Some(first.clone())
    );
    assert_eq!(r.preparing_entries().await.unwrap(), vec![first.clone()]);

    // Another user joins the download: not started, no limit check (max 0).
    let (joined, started) = claim_as(r, bob, e1.id, false, 0, t0() + mins(1)).await;
    assert!(!started);
    assert_eq!(joined, first);

    // A failed row restarts for whoever claims it, under the new key.
    r.entry_failed(id, &k1, "download", t0() + mins(1))
        .await
        .unwrap();
    let failed = cache_entry(r, id).await;
    assert_eq!(
        (failed.state, failed.error.as_deref()),
        (CacheState::Failed, Some("download"))
    );
    let k2 = fresh_key();
    let ClaimOutcome::Claimed { entry, started } = r
        .claim_entry(
            Some(bob),
            e1.id,
            Uuid::now_v7(),
            &k2,
            false,
            2,
            t0() + mins(2),
        )
        .await
        .unwrap()
    else {
        panic!("limit reached")
    };
    assert!(started);
    assert_eq!(
        (
            entry.id,
            entry.state,
            entry.requested_by,
            entry.storage_key.as_str(),
            entry.error.as_deref(),
            entry.last_used_at,
        ),
        (
            id,
            CacheState::Preparing,
            Some(bob),
            k2.as_str(),
            None,
            t0() + mins(2)
        )
    );

    // A ready row is shared as it is, with no limit check.
    assert!(r.entry_ready(id, &k2, &ready_file(1_000)).await.unwrap());
    assert!(
        r.entry_matched(id, &k2, CacheMatch::Identical, Some(150_000), None)
            .await
            .unwrap()
    );
    let (shared, started) = claim_as(r, alice, e1.id, false, 0, t0() + mins(3)).await;
    assert!(!started);
    assert_eq!(shared, cache_entry(r, id).await);
    assert_eq!(
        (shared.state, shared.match_kind, shared.storage_key.as_str()),
        (CacheState::Ready, CacheMatch::Identical, k2.as_str())
    );

    // With reset_ready (its object is gone): a new download under a new key.
    let k3 = fresh_key();
    let ClaimOutcome::Claimed { entry, started } = r
        .claim_entry(
            Some(alice),
            e1.id,
            Uuid::now_v7(),
            &k3,
            true,
            2,
            t0() + mins(4),
        )
        .await
        .unwrap()
    else {
        panic!("limit reached")
    };
    assert!(started);
    assert_eq!(
        (
            entry.id,
            entry.state,
            entry.match_kind,
            entry.requested_by,
            entry.storage_key.as_str(),
            entry.bytes,
            entry.duration_ms,
            entry.alignment.clone(),
            entry.created_at,
            entry.last_used_at,
        ),
        (
            id,
            CacheState::Preparing,
            CacheMatch::Pending,
            Some(alice),
            k3.as_str(),
            0,
            None,
            None,
            t0(),
            t0() + mins(4)
        )
    );

    // Concurrent claims of one episode: exactly one starts, all share one entry.
    let e2 = episode(r, p.id, year(2024)).await;
    let mut us = Vec::new();
    for _ in 0..4 {
        us.push(user(r, false).await);
    }
    let (a, b, c, d) = tokio::join!(
        claim_as(r, us[0], e2.id, false, 2, t0()),
        claim_as(r, us[1], e2.id, false, 2, t0()),
        claim_as(r, us[2], e2.id, false, 2, t0()),
        claim_as(r, us[3], e2.id, false, 2, t0()),
    );
    let (started, ids) = started_and_ids(&[a.clone(), b, c, d]);
    assert_eq!(started, 1);
    assert_eq!(ids.len(), 1);

    // Concurrent restarts of its failed row: exactly one starts.
    r.entry_failed(a.0.id, &a.0.storage_key, "download", t0())
        .await
        .unwrap();
    let (a, b, c, d) = tokio::join!(
        claim_as(r, us[0], e2.id, false, 2, t0() + mins(1)),
        claim_as(r, us[1], e2.id, false, 2, t0() + mins(1)),
        claim_as(r, us[2], e2.id, false, 2, t0() + mins(1)),
        claim_as(r, us[3], e2.id, false, 2, t0() + mins(1)),
    );
    let claims = [a, b, c, d];
    let (started, ids) = started_and_ids(&claims);
    assert_eq!(started, 1);
    assert_eq!(ids.len(), 1);
    let starter = claims.iter().find(|(_, s)| *s).unwrap().0.clone();
    let now = cache_entry(r, starter.id).await;
    assert_eq!(now, starter);
    assert_eq!(now.state, CacheState::Preparing);

    // The per-user limit: a third episode while carol has 2 preparing.
    let (carol, dave) = (user(r, false).await, user(r, false).await);
    let e3 = episode(r, p.id, year(2024)).await;
    let e4 = episode(r, p.id, year(2024)).await;
    let e5 = episode(r, p.id, year(2024)).await;
    let (c3, started) = claim_as(r, carol, e3.id, false, 2, t0()).await;
    assert!(started);
    assert!(claim_as(r, carol, e4.id, false, 2, t0()).await.1);
    assert_eq!(
        r.claim_entry(
            Some(carol),
            e5.id,
            Uuid::now_v7(),
            &fresh_key(),
            false,
            2,
            t0()
        )
        .await
        .unwrap(),
        ClaimOutcome::LimitReached
    );
    assert_eq!(r.entry_for_episode(e5.id).await.unwrap(), None);
    // Another user's claim of that episode succeeds, and carol may join it:
    // joining takes no slot.
    let (c5, started) = claim_as(r, dave, e5.id, false, 2, t0()).await;
    assert!(started);
    let (joined, started) = claim_as(r, carol, e5.id, false, 2, t0()).await;
    assert!(!started);
    assert_eq!(joined.id, c5.id);
    // Restarting a failed row needs a slot too.
    r.entry_failed(c5.id, &c5.storage_key, "download", t0())
        .await
        .unwrap();
    assert_eq!(
        r.claim_entry(
            Some(carol),
            e5.id,
            Uuid::now_v7(),
            &fresh_key(),
            false,
            2,
            t0()
        )
        .await
        .unwrap(),
        ClaimOutcome::LimitReached
    );
    assert_eq!(cache_entry(r, c5.id).await.state, CacheState::Failed);
    // A finished download frees the slot.
    assert!(
        r.entry_ready(c3.id, &c3.storage_key, &ready_file(10))
            .await
            .unwrap()
    );
    let (restarted, started) = claim_as(r, carol, e5.id, false, 2, t0()).await;
    assert!(started);
    assert_eq!((restarted.id, restarted.requested_by), (c5.id, Some(carol)));
}

async fn cache_entry_guards<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e = episode(r, p.id, year(2024)).await;
    let u = user(r, false).await;
    let (preparing, _) = claim_as(r, u, e.id, false, 2, t0()).await;
    let (id, key) = (preparing.id, preparing.storage_key.clone());
    let stale = fresh_key();

    // A stale key changes nothing, and a preparing row takes no match.
    assert!(!r.entry_ready(id, &stale, &ready_file(5)).await.unwrap());
    r.entry_failed(id, &stale, "download", t0()).await.unwrap();
    r.delete_entry(id, &stale).await.unwrap();
    assert!(
        !r.entry_matched(id, &key, CacheMatch::Identical, Some(1), None)
            .await
            .unwrap()
    );
    assert_eq!(cache_entry(r, id).await, preparing);

    // The download's own key marks it ready, once.
    let file = ReadyFile {
        bytes: 36_355_497,
        mime: Some("audio/mpeg".to_string()),
        etag: Some("\"abc\"".to_string()),
        content_length: Some(36_355_497),
    };
    assert!(r.entry_ready(id, &key, &file).await.unwrap());
    let ready = cache_entry(r, id).await;
    assert_eq!(
        (
            ready.state,
            ready.match_kind,
            ready.bytes,
            ready.mime.as_deref(),
            ready.etag.as_deref(),
            ready.content_length
        ),
        (
            CacheState::Ready,
            CacheMatch::Pending,
            36_355_497,
            Some("audio/mpeg"),
            Some("\"abc\""),
            Some(36_355_497)
        )
    );
    assert!(r.preparing_entries().await.unwrap().is_empty());
    assert_eq!(r.pending_matches().await.unwrap(), vec![ready.clone()]);
    assert!(!r.entry_ready(id, &key, &file).await.unwrap());
    // A ready row never turns failed.
    r.entry_failed(id, &key, "download", t0()).await.unwrap();
    assert_eq!(cache_entry(r, id).await, ready);

    // Matches: a stale key is dropped; unmatched is not terminal.
    assert!(
        !r.entry_matched(id, &stale, CacheMatch::Identical, Some(150_000), None)
            .await
            .unwrap()
    );
    assert_eq!(cache_entry(r, id).await, ready);
    assert!(
        r.entry_matched(id, &key, CacheMatch::Unmatched, Some(150_000), None)
            .await
            .unwrap()
    );
    assert_eq!(cache_entry(r, id).await.match_kind, CacheMatch::Unmatched);
    assert!(r.pending_matches().await.unwrap().is_empty());
    assert!(
        r.entry_matched(id, &key, CacheMatch::Identical, Some(150_000), None)
            .await
            .unwrap()
    );
    let identical = cache_entry(r, id).await;
    assert_eq!(
        (
            identical.match_kind,
            identical.duration_ms,
            identical.alignment
        ),
        (CacheMatch::Identical, Some(150_000), None)
    );

    // The alignment JSON round-trips.
    let alignment = CacheAlignment {
        pieces: vec![
            CopyPiece {
                start_ms: 0,
                end_ms: 60_000,
                offset_ms: 0,
            },
            CopyPiece {
                start_ms: 60_000,
                end_ms: 150_000,
                offset_ms: 25_000,
            },
        ],
        copy_slots: vec![CopySlot {
            id: Uuid::now_v7(),
            start_ms: 60_000,
            end_ms: 85_000,
        }],
    };
    assert!(
        r.entry_matched(
            id,
            &key,
            CacheMatch::Aligned,
            Some(175_000),
            Some(&alignment)
        )
        .await
        .unwrap()
    );
    let aligned = cache_entry(r, id).await;
    assert_eq!(
        (aligned.match_kind, aligned.duration_ms, aligned.alignment),
        (CacheMatch::Aligned, Some(175_000), Some(alignment))
    );

    // An alignment that does not parse reads as unmatched, not as an error.
    r.exec(format!(
        "UPDATE cache_entries SET alignment = 'not json' WHERE id = '{id}'"
    ))
    .await;
    let broken = cache_entry(r, id).await;
    assert_eq!(
        (broken.match_kind, broken.alignment),
        (CacheMatch::Unmatched, None)
    );

    // Touch; then only the right key deletes.
    r.touch_entry(id, t0() + mins(30)).await.unwrap();
    assert_eq!(cache_entry(r, id).await.last_used_at, t0() + mins(30));
    r.delete_entry(id, &key).await.unwrap();
    assert_eq!(r.entry_by_id(id).await.unwrap(), None);
    assert_eq!(r.entry_for_episode(e.id).await.unwrap(), None);
}

async fn cache_entry_adopt<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let e1 = episode(r, p.id, year(2024)).await;
    let e2 = episode(r, p.id, year(2024)).await;
    let e3 = episode(r, p.id, year(2024)).await;
    let u = user(r, false).await;
    let file = ready_file(2_400_000);
    let adopted =
        |id: Uuid, episode: Uuid, key: &str, duration_ms: i64, at: DateTime<Utc>| CacheEntry {
            id,
            episode_id: Some(episode),
            requested_by: None,
            state: CacheState::Ready,
            match_kind: CacheMatch::Identical,
            alignment: None,
            storage_key: key.to_string(),
            mime: file.mime.clone(),
            bytes: file.bytes,
            duration_ms: Some(duration_ms),
            etag: file.etag.clone(),
            content_length: file.content_length,
            error: None,
            created_at: t0(),
            last_used_at: at,
        };

    // No row: adopted, ready and identical, with no requester.
    let (id1, k1) = (Uuid::now_v7(), fresh_key());
    assert!(
        r.adopt_entry(id1, e1.id, &k1, &file, 150_000, t0())
            .await
            .unwrap()
    );
    let first = adopted(id1, e1.id, &k1, 150_000, t0());
    assert_eq!(cache_entry(r, id1).await, first);

    // A ready row is left alone.
    assert!(
        !r.adopt_entry(
            Uuid::now_v7(),
            e1.id,
            &fresh_key(),
            &ready_file(9),
            1,
            t0() + mins(1)
        )
        .await
        .unwrap()
    );
    assert_eq!(cache_entry(r, id1).await, first);

    // A failed row is replaced, keeping its id.
    let (failed, _) = claim_as(r, u, e2.id, false, 2, t0()).await;
    r.entry_failed(failed.id, &failed.storage_key, "download", t0())
        .await
        .unwrap();
    let k2 = fresh_key();
    assert!(
        r.adopt_entry(Uuid::now_v7(), e2.id, &k2, &file, 120_000, t0() + mins(2))
            .await
            .unwrap()
    );
    assert_eq!(
        cache_entry(r, failed.id).await,
        adopted(failed.id, e2.id, &k2, 120_000, t0() + mins(2))
    );

    // A preparing row (a player's download) is left alone.
    let (preparing, _) = claim_as(r, u, e3.id, false, 2, t0()).await;
    assert!(
        !r.adopt_entry(
            Uuid::now_v7(),
            e3.id,
            &fresh_key(),
            &file,
            150_000,
            t0() + mins(3)
        )
        .await
        .unwrap()
    );
    assert_eq!(cache_entry(r, preparing.id).await, preparing);
    assert_eq!(
        r.count("SELECT COUNT(*) FROM cache_entries".to_string())
            .await,
        3
    );
}

async fn cache_eviction_queries_and_usage<R: Repo>(r: &R) {
    assert_eq!(r.cache_usage().await.unwrap(), CacheUsage::default());
    let p = podcast(r, 1).await;
    let alice = user(r, false).await;
    let mut eps = Vec::new();
    for _ in 0..5 {
        eps.push(episode(r, p.id, year(2024)).await);
    }
    let ids = |v: Vec<CacheEntry>| v.into_iter().map(|e| e.id).collect::<Vec<_>>();

    // Three ready entries of 100, 200 and 300 bytes, used at t0, +10 and +20 min.
    let mut ready = Vec::new();
    for (i, e) in eps[..3].iter().enumerate() {
        let id = Uuid::now_v7();
        let n = i as i64 + 1;
        assert!(
            r.adopt_entry(
                id,
                e.id,
                &fresh_key(),
                &ready_file(100 * n),
                150_000,
                t0() + mins(10 * (n - 1))
            )
            .await
            .unwrap()
        );
        ready.push(id);
    }
    let (a, b, c) = (ready[0], ready[1], ready[2]);
    // A preparing and a failed row, both older than any ready one.
    let (prep, _) = claim_as(r, alice, eps[3].id, false, 2, t0() - mins(60)).await;
    let (failed, _) = claim_as(r, alice, eps[4].id, false, 2, t0() - mins(60)).await;
    r.entry_failed(failed.id, &failed.storage_key, "download", t0() - mins(60))
        .await
        .unwrap();

    // Ready rows only, least recently used first, at most `limit`.
    assert_eq!(
        ids(r.evictable_entries(t0() + mins(30), 100).await.unwrap()),
        vec![a, b, c]
    );
    assert_eq!(
        ids(r.evictable_entries(t0() + mins(30), 2).await.unwrap()),
        vec![a, b]
    );
    assert_eq!(
        ids(r.evictable_entries(t0() + mins(15), 100).await.unwrap()),
        vec![a, b]
    );
    r.touch_entry(a, t0() + mins(40)).await.unwrap();
    assert_eq!(
        ids(r.evictable_entries(t0() + mins(60), 100).await.unwrap()),
        vec![b, c, a]
    );

    assert_eq!(
        r.cache_usage().await.unwrap(),
        CacheUsage {
            entries: 3,
            bytes: 600,
            preparing: 1,
            oldest_used: Some(t0() + mins(10)),
        }
    );

    // Expiry takes ready rows only…
    assert_eq!(
        ids(r.entries_to_expire(t0() + mins(15)).await.unwrap()),
        vec![b]
    );
    // …plus every row whose episode was deleted, whatever its state. Two rows
    // with a NULL episode coexist under the unique index.
    r.exec(format!("DELETE FROM episodes WHERE id = '{}'", eps[2].id))
        .await;
    r.exec(format!("DELETE FROM episodes WHERE id = '{}'", eps[3].id))
        .await;
    assert_eq!(cache_entry(r, c).await.episode_id, None);
    assert_eq!(cache_entry(r, prep.id).await.episode_id, None);
    assert_eq!(
        ids(r.entries_to_expire(t0() + mins(15)).await.unwrap()),
        vec![prep.id, b, c]
    );
    // A podcast delete reaches its episodes' entries too.
    let gone = podcast(r, 0).await;
    let ge = episode(r, gone.id, year(2024)).await;
    let g = Uuid::now_v7();
    assert!(
        r.adopt_entry(g, ge.id, &fresh_key(), &ready_file(1), 1, t0() + mins(50))
            .await
            .unwrap()
    );
    PodcastRepo::delete(r, gone.id).await.unwrap();
    assert_eq!(cache_entry(r, g).await.episode_id, None);
    assert_eq!(
        ids(r.entries_to_expire(t0() + mins(15)).await.unwrap()),
        vec![prep.id, b, c, g]
    );

    // A user delete keeps the rows, without a requester.
    UserRepo::delete(r, alice).await.unwrap();
    assert_eq!(cache_entry(r, prep.id).await.requested_by, None);
    assert_eq!(cache_entry(r, failed.id).await.requested_by, None);

    // A failed row restarted by a later claim, then failed again: created
    // at -60 min, last used at +30 min.
    let bob = user(r, false).await;
    let late = episode(r, p.id, year(2024)).await;
    let (old, _) = claim_as(r, bob, late.id, false, 2, t0() - mins(60)).await;
    r.entry_failed(old.id, &old.storage_key, "download", t0() - mins(60))
        .await
        .unwrap();
    let (restarted, started) = claim_as(r, bob, late.id, false, 2, t0() + mins(30)).await;
    assert!(started);
    assert_eq!(restarted.id, old.id);
    r.entry_failed(
        restarted.id,
        &restarted.storage_key,
        "busy",
        t0() + mins(30),
    )
    .await
    .unwrap();

    // Failed rows last used strictly before the cutoff, whatever their creation.
    assert_eq!(r.delete_failed_entries(t0() - mins(60)).await.unwrap(), 0);
    assert_eq!(r.delete_failed_entries(t0()).await.unwrap(), 1);
    assert_eq!(r.entry_by_id(failed.id).await.unwrap(), None);
    assert_eq!(cache_entry(r, old.id).await.state, CacheState::Failed);
    assert_eq!(r.delete_failed_entries(t0()).await.unwrap(), 0);
    assert_eq!(r.delete_failed_entries(t0() + mins(31)).await.unwrap(), 1);
    assert_eq!(r.entry_by_id(old.id).await.unwrap(), None);
    assert_eq!(
        r.count("SELECT COUNT(*) FROM cache_entries".to_string())
            .await,
        5
    );
}

/// A claim without a requester (a prefetch) counts only the rows without one,
/// a user's restart of such a failed row makes it that user's, and a failure
/// records its time (docs/specs/provider-media.md, "Cache").
async fn cache_entry_prefetch_claims<R: Repo>(r: &R) {
    let p = podcast(r, 1).await;
    let (e1, e2, e3) = (
        episode(r, p.id, year(2022)).await,
        episode(r, p.id, year(2023)).await,
        episode(r, p.id, year(2024)).await,
    );
    let alice = user(r, false).await;
    let claim = |requested_by: Option<Uuid>, episode: Uuid, at: DateTime<Utc>| async move {
        r.claim_entry(
            requested_by,
            episode,
            Uuid::now_v7(),
            &fresh_key(),
            false,
            1,
            at,
        )
        .await
    };

    // A user's preparing row does not count against the prefetch's slot.
    let (mine, _) = claim_as(r, alice, e1.id, false, 1, t0()).await;
    let ClaimOutcome::Claimed {
        entry: pre,
        started,
    } = claim(None, e2.id, t0()).await.unwrap()
    else {
        panic!("the prefetch's slot is free")
    };
    assert!(started);
    assert_eq!(pre.requested_by, None);
    // The prefetch's one slot is taken; the user's limit is untouched by it.
    assert_eq!(
        claim(None, e3.id, t0()).await.unwrap(),
        ClaimOutcome::LimitReached
    );
    assert_eq!(mine.requested_by, Some(alice));

    // A failure records its time.
    r.entry_failed(pre.id, &pre.storage_key, "download", t0() + mins(90))
        .await
        .unwrap();
    let failed = cache_entry(r, pre.id).await;
    assert_eq!(failed.state, CacheState::Failed);
    assert_eq!(failed.last_used_at, t0() + mins(90));

    // A user's play restarts it as that user's download.
    r.entry_failed(mine.id, &mine.storage_key, "download", t0() + mins(91))
        .await
        .unwrap();
    let (restarted, started) = claim_as(r, alice, e2.id, false, 1, t0() + mins(95)).await;
    assert!(started);
    assert_eq!(restarted.id, pre.id);
    assert_eq!(restarted.requested_by, Some(alice));
}
