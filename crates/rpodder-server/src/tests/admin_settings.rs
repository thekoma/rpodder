//! `GET` and `PUT /api/admin/settings`: configuration defaults, admin
//! overrides and resets, all-or-nothing validation, and live reads by the
//! analysis worker (docs/specs/episode-cache.md, "Part 1: settings").

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use chrono::Utc;
use serde_json::{Value, json};

use rpodder_core::repo::{InstanceSettingsRepo, UserRepo};

use super::{TestApp, TestUser};
use crate::settings::LiveSettings;

const URI: &str = "/api/admin/settings";
const MIB: i64 = 1 << 20;
const GIB: i64 = 1 << 30;

async fn admin(app: &TestApp, name: &str) -> TestUser {
    let user = app.create_user(name).await;
    UserRepo::set_admin(&app.repo(), user.user.id, true)
        .await
        .unwrap();
    user
}

async fn put(app: &TestApp, cookie: &str, body: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("PUT")
        .uri(URI)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, _, json) = app.send_full(req).await;
    (status, json)
}

async fn put_json(app: &TestApp, cookie: &str, patch: Value) -> (StatusCode, Value) {
    put(app, cookie, &patch.to_string()).await
}

async fn rows(app: &TestApp) -> Vec<(String, String)> {
    InstanceSettingsRepo::all_settings(&app.repo())
        .await
        .unwrap()
}

#[tokio::test]
async fn settings_config_then_admin_override_then_reset() {
    let app = TestApp::with_config(json!({"analysis_daily_mb": 100, "cache_max_gb": 30})).await;
    let root = admin(&app, "root").await;

    // Configuration values first.
    let (status, body) = app.get(&root.cookie, URI).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["analysis"]["daily_mb"],
        json!({"value": 100, "config": 100, "source": "config", "min": -1, "max": 1_000_000})
    );
    assert_eq!(
        body["analysis"]["backfill_episodes"],
        json!({"value": 10, "config": 10, "source": "config", "min": 1, "max": 50})
    );
    assert_eq!(
        body["cache"]["max_gb"],
        json!({"value": 30, "config": 30, "source": "config", "min": 1, "max": 100_000})
    );
    let names = |group: &str| {
        let mut names: Vec<String> = body[group].as_object().unwrap().keys().cloned().collect();
        names.sort();
        names
    };
    assert_eq!(
        names("analysis"),
        [
            "backfill_episodes",
            "daily_mb",
            "episodes_per_podcast",
            "max_episode_mb",
            "max_rate_kb",
            "user_daily_mb"
        ]
    );
    assert_eq!(
        names("cache"),
        [
            "enabled",
            "low_space_gb",
            "max_gb",
            "prefetch_episodes",
            "retention_days"
        ]
    );
    assert_eq!(
        body["cache"]["prefetch_episodes"],
        json!({"value": 3, "config": 3, "source": "config", "min": 0, "max": 50})
    );
    assert_eq!(names("images"), ["max_mb", "retention_days"]);
    assert_eq!(
        body["images"]["max_mb"],
        json!({"value": 512, "config": 512, "source": "config", "min": 16, "max": 100_000})
    );
    assert_eq!(
        body["images"]["retention_days"],
        json!({"value": 90, "config": 90, "source": "config", "min": 1, "max": 365})
    );
    assert_eq!(body["fixed"]["analysis_workers"], 1);
    assert_eq!(body["fixed"]["analysis_start_delay_max_minutes"], 60);
    assert_eq!(body["fixed"]["cache_backend"], "off");
    assert!(body["fixed"]["analysis_enabled"].is_boolean());

    // An override applies at once and is persisted.
    let (status, body) = put_json(
        &app,
        &root.cookie,
        json!({"analysis": {"daily_mb": 5}, "cache": {"max_gb": 40}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["analysis"]["daily_mb"],
        json!({"value": 5, "config": 100, "source": "admin", "min": -1, "max": 1_000_000})
    );
    assert_eq!(body["cache"]["max_gb"]["value"], 40);
    assert_eq!(body["cache"]["max_gb"]["source"], "admin");
    let live = &app.state.settings;
    assert_eq!(live.analysis().daily_cap_bytes, Some(5 * MIB));
    assert_eq!(live.cache().max_bytes, 40 * GIB);
    assert_eq!(
        rows(&app).await,
        vec![
            ("analysis.daily_mb".to_string(), "5".to_string()),
            ("cache.max_gb".to_string(), "40".to_string()),
        ]
    );
    let restarted = LiveSettings::load(&app.state.config, &app.db)
        .await
        .unwrap();
    assert_eq!(restarted.analysis().daily_cap_bytes, Some(5 * MIB));
    assert_eq!(restarted.cache().max_bytes, 40 * GIB);

    // The cache's internal key is neither listed nor applied.
    InstanceSettingsRepo::apply_settings(
        &app.repo(),
        &[(
            "state.cache_warning".to_string(),
            json!({"deleted": 1}).to_string(),
        )],
        &[],
        None,
        Utc::now(),
    )
    .await
    .unwrap();

    // A reset goes back to the configuration and leaves the rest.
    let (status, body) =
        put_json(&app, &root.cookie, json!({"analysis": {"daily_mb": null}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["analysis"]["daily_mb"],
        json!({"value": 100, "config": 100, "source": "config", "min": -1, "max": 1_000_000})
    );
    assert_eq!(body["cache"]["max_gb"]["source"], "admin");
    assert!(body.get("state").is_none(), "{body}");
    assert_eq!(live.analysis().daily_cap_bytes, Some(100 * MIB));
    assert_eq!(live.cache().max_bytes, 40 * GIB);
    let (status, body) = app.get(&root.cookie, URI).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_object().unwrap().len(), 4, "{body}");
    assert!(body["analysis"].get("cache_warning").is_none());
}

#[tokio::test]
async fn settings_put_validates_all_or_nothing() {
    let app = TestApp::new().await;
    let root = admin(&app, "root").await;

    // An empty patch writes nothing and answers with the settings.
    for empty in [json!({}), json!({"analysis": {}})] {
        let (status, body) = put_json(&app, &root.cookie, empty).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["analysis"]["daily_mb"]["source"], "config");
    }
    assert!(rows(&app).await.is_empty());

    // Every refused patch also holds a valid entry, which must not be written.
    let refused = [
        (
            json!({"cache": {"max_gb": 40}, "state": {"cache_warning": 1}}),
            "state",
        ),
        (
            json!({"analysis": {"daily_mb": 5}, "bogus": {"x": 1}}),
            "bogus",
        ),
        (
            json!({"cache": {"max_gb": 40}, "analysis": {"workers": 4}}),
            "analysis.workers",
        ),
        (
            json!({"cache": {"max_gb": 40}, "analysis": {"daily_mb": 1.5}}),
            "analysis.daily_mb",
        ),
        (
            json!({"analysis": {"backfill_episodes": 5}, "cache": {"retention_days": 0}}),
            "cache.retention_days",
        ),
        (
            json!({"analysis": {"backfill_episodes": 5, "max_episode_mb": 4097}}),
            "analysis.max_episode_mb",
        ),
        (json!({"cache": "max_gb"}), "cache"),
        (
            json!({"cache": {"max_gb": 40, "prefetch_episodes": 51}}),
            "cache.prefetch_episodes",
        ),
        (
            json!({"cache": {"max_gb": 40, "prefetch_episodes": -1}}),
            "cache.prefetch_episodes",
        ),
    ];
    for (patch, field) in refused {
        let (status, body) = put_json(&app, &root.cookie, patch.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{patch}: {body}");
        assert_eq!(body["field"], field, "{patch}: {body}");
        assert!(body["error"].is_string(), "{body}");
    }
    for body in ["not json", "[1, 2]", ""] {
        let (status, json) = put(&app, &root.cookie, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body:?}");
        assert_eq!(json, json!({"error": "invalid body"}), "{body:?}");
    }
    assert!(rows(&app).await.is_empty(), "a refused patch wrote");
    let live = app.state.settings.snapshot();
    assert!(live.overridden.is_empty());
    assert_eq!(live.analysis.backfill, 10);
    assert_eq!(live.cache.max_bytes, 20 * GIB);

    // -1 and 0 are both "no cap", stored and shown as sent.
    for no_cap in [-1, 0] {
        let (status, body) = put_json(
            &app,
            &root.cookie,
            json!({"analysis": {"daily_mb": no_cap}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["analysis"]["daily_mb"]["value"], no_cap);
        assert_eq!(body["analysis"]["daily_mb"]["source"], "admin");
        assert_eq!(app.state.settings.analysis().daily_cap_bytes, None);
    }
    // The bounds themselves are accepted.
    let (status, body) = put_json(
        &app,
        &root.cookie,
        json!({"cache": {"retention_days": 365, "low_space_gb": 0}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(app.state.settings.cache().retention_days, 365);
    assert_eq!(app.state.settings.cache().low_space_bytes, 0);
    // The prefetch: 0 (only on play) through 50.
    for n in [0, 50] {
        let (status, body) = put_json(
            &app,
            &root.cookie,
            json!({"cache": {"prefetch_episodes": n}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["cache"]["prefetch_episodes"]["value"], n);
        assert_eq!(
            app.state.settings.cache().prefetch_episodes,
            u32::try_from(n).unwrap()
        );
    }
}

#[tokio::test]
async fn settings_require_an_admin() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;

    assert_eq!(app.get(&alice.cookie, URI).await.0, StatusCode::FORBIDDEN);
    let patch = json!({"cache": {"max_gb": 40}});
    assert_eq!(
        put_json(&app, &alice.cookie, patch.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(app.get("", URI).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(put_json(&app, "", patch).await.0, StatusCode::UNAUTHORIZED);
    assert!(rows(&app).await.is_empty());
}

#[tokio::test]
async fn cache_switch_setting() {
    let app = TestApp::new().await;
    let root = admin(&app, "root").await;
    let (status, body) = app.get(&root.cookie, URI).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["cache"]["enabled"],
        json!({"value": 1, "config": 1, "source": "config", "min": 0, "max": 1})
    );

    let (status, body) = put_json(&app, &root.cookie, json!({"cache": {"enabled": 0}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["cache"]["enabled"]["source"], "admin");
    assert_eq!(body["cache"]["enabled"]["value"], 0);
    assert!(!app.state.settings.cache().enabled);

    let (status, body) = put_json(&app, &root.cookie, json!({"cache": {"enabled": 2}})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["field"], "cache.enabled");

    let alice = app.create_user("alice").await;
    let patch = json!({"cache": {"enabled": 1}});
    assert_eq!(
        put_json(&app, &alice.cookie, patch).await.0,
        StatusCode::FORBIDDEN
    );
}

/// A PUT of `daily_mb` changes the cap the worker's next claim checks.
#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn analysis_worker_reads_live_settings() {
    use rpodder_core::repo::{AnalysisRepo, EpisodeRepo, PodcastRepo};
    use rpodder_core::types::{JobOrigin, JobStatus, PRIORITY_BACKFILL};

    use crate::analysis::{thread::AnalysisThread, worker::Worker};

    let app = TestApp::new().await;
    let root = admin(&app, "root").await;
    let repo = app.repo();

    // A subscribed podcast whose episode came from an action upload: its job
    // ends as unsupported without any download.
    let feed = "http://live-settings.example/feed.xml";
    let uri = format!("/api/2/subscriptions/{}/phone.json", root.user.username);
    let (status, body) = app
        .post_json(&root.cookie, &uri, json!({"add": [feed], "remove": []}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut podcast = PodcastRepo::find_by_url(&repo, feed)
        .await
        .unwrap()
        .unwrap();
    podcast.last_update = Some(Utc::now());
    PodcastRepo::update(&repo, &podcast).await.unwrap();
    let (episode, _) = EpisodeRepo::get_or_create_for_url(
        &repo,
        podcast.id,
        "http://live-settings.example/ep1.mp3",
    )
    .await
    .unwrap();
    let now = Utc::now();
    assert!(
        AnalysisRepo::enqueue(
            &repo,
            episode.id,
            podcast.id,
            PRIORITY_BACKFILL,
            0,
            JobOrigin::Backfill,
            None,
            now,
        )
        .await
        .unwrap()
    );
    AnalysisRepo::add_usage(&repo, now.date_naive(), 2 * MIB)
        .await
        .unwrap();

    let worker = Worker::new(
        app.db.clone(),
        app.state.settings.clone(),
        rpodder_feed::MediaFetcher::with_private("rpodder-test", true),
        AnalysisThread::spawn("test-analysis").unwrap(),
        tokio::time::Instant::now(),
        app.copies.clone(),
    );

    // 2 MB used, a 1 MB cap: only playing jobs are claimed.
    let (status, _) = put_json(&app, &root.cookie, json!({"analysis": {"daily_mb": 1}})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !worker.run_once(Utc::now()).await.unwrap(),
        "claimed over the cap"
    );

    // The same worker sees a raised cap at its next claim.
    let (status, _) = put_json(&app, &root.cookie, json!({"analysis": {"daily_mb": 4}})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        worker.run_once(Utc::now()).await.unwrap(),
        "not claimed under the cap"
    );
    let job = AnalysisRepo::job_for_episode(&repo, episode.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(job.status, JobStatus::Unsupported);
}

#[tokio::test]
async fn images_settings_round_trip() {
    let app = TestApp::new().await;
    let root = admin(&app, "root").await;
    let (status, body) = put_json(
        &app,
        &root.cookie,
        json!({"images": {"max_mb": 1024, "retention_days": 7}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["images"]["max_mb"]["value"], 1024);
    assert_eq!(body["images"]["max_mb"]["source"], "admin");
    assert_eq!(body["images"]["retention_days"]["value"], 7);
    let images = app.state.settings.images();
    assert_eq!(images.max_bytes, 1024 * MIB as u64);
    assert_eq!(images.retention_days, 7);

    for bad in [
        json!({"images": {"max_mb": 15}}),
        json!({"images": {"max_mb": 100_001}}),
        json!({"images": {"retention_days": 0}}),
    ] {
        let (status, body) = put_json(&app, &root.cookie, bad.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad} {body}");
    }
    assert_eq!(app.state.settings.images().max_bytes, 1024 * MIB as u64);

    let (status, body) = put_json(&app, &root.cookie, json!({"images": {"max_mb": null}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["images"]["max_mb"]["source"], "config");
    assert_eq!(app.state.settings.images().max_bytes, 512 * MIB as u64);
}
