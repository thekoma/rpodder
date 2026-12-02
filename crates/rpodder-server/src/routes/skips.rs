//! `POST /api/2/me/skips`: the web player reports how many seconds of each
//! segment kind it skipped (docs/specs/player-phase-a.md). The counters are
//! per user, podcast, UTC day and kind, and only the user's own are written;
//! nobody reads them yet (phase D adds the reads).
//!
//! Feed and episode URLs arrive in the body and are never logged.

use axum::{Extension, body::Bytes, extract::State, http::StatusCode};
use chrono::Utc;
use serde::Deserialize;

use rpodder_core::repo::ListeningRepo;
use rpodder_core::types::SegmentKind;

use crate::middleware::auth::AuthUser;
use crate::routes::segments::find_episode;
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

/// One report holds at most one entry per counted kind (ad, intro, outro).
const MAX_ITEMS: usize = 3;
/// 12 hours: longer than any episode.
const MAX_SECONDS: i64 = 43_200;

#[derive(Deserialize)]
struct SkipsBody {
    podcast: String,
    episode: String,
    skipped: Vec<SkipItem>,
}

#[derive(Deserialize)]
struct SkipItem {
    kind: String,
    seconds: i64,
}

/// The skips to count: 1 to 3 entries, each of ad, intro or outro at most
/// once, with 1 to 43 200 seconds. Anything else is 400.
fn validate(items: &[SkipItem]) -> Result<Vec<(SegmentKind, i64)>, StatusCode> {
    if items.is_empty() || items.len() > MAX_ITEMS {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut out: Vec<(SegmentKind, i64)> = Vec::with_capacity(items.len());
    for item in items {
        let kind = SegmentKind::parse(&item.kind)
            .filter(|k| matches!(k, SegmentKind::Ad | SegmentKind::Intro | SegmentKind::Outro))
            .ok_or(StatusCode::BAD_REQUEST)?;
        let repeated = out.iter().any(|(k, _)| *k == kind);
        if repeated || !(1..=MAX_SECONDS).contains(&item.seconds) {
            return Err(StatusCode::BAD_REQUEST);
        }
        out.push((kind, item.seconds));
    }
    Ok(out)
}

/// POST /api/2/me/skips
/// `{"podcast": "<feed url>", "episode": "<episode url>",
///   "skipped": [{"kind": "ad", "seconds": 15}]}`
///
/// 204 when counted; 400 for a body that does not parse or validate (checked
/// before any lookup); 404 for an unknown podcast or episode, or a private
/// feed the caller does not subscribe to.
pub async fn report_skips(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    body: Bytes,
) -> Result<StatusCode, StatusCode> {
    let body: SkipsBody = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let skips = validate(&body.skipped)?;
    let user_id = auth_user.0.id;
    let (podcast, _) = find_episode(&state, user_id, &body.podcast, &body.episode).await?;
    let day = Utc::now().date_naive();
    with_repo!(state, |repo| {
        ListeningRepo::add_skips(&repo, user_id, podcast.id, day, &skips).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(list: &[(&str, i64)]) -> Vec<SkipItem> {
        list.iter()
            .map(|(kind, seconds)| SkipItem {
                kind: kind.to_string(),
                seconds: *seconds,
            })
            .collect()
    }

    #[test]
    fn validation() {
        let ok = validate(&items(&[("ad", 15), ("intro", 8), ("outro", 43_200)])).unwrap();
        assert_eq!(
            ok,
            vec![
                (SegmentKind::Ad, 15),
                (SegmentKind::Intro, 8),
                (SegmentKind::Outro, 43_200)
            ]
        );
        for bad in [
            items(&[]),
            items(&[("ad", 1), ("intro", 1), ("outro", 1), ("ad", 1)]),
            items(&[("unknown", 5)]),
            items(&[("jingle", 5)]),
            items(&[("ad", 0)]),
            items(&[("ad", 43_201)]),
            items(&[("ad", -3)]),
            items(&[("ad", 5), ("ad", 6)]),
        ] {
            assert_eq!(validate(&bad), Err(StatusCode::BAD_REQUEST));
        }
    }
}
