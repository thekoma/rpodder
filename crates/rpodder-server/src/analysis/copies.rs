//! Copy requests: fetch the copy of an episode a listener plays, align it to
//! the analysed copy and store the alignment
//! (docs/specs/skip-segments-dai-copies.md).
//!
//! Logs carry ids and reason codes only, never the `copy_url` or any feed or
//! enclosure URL.

use std::collections::BTreeSet;

use reqwest::Url;
use tracing::{debug, warn};
use uuid::Uuid;

use rpodder_audio::blob::decode_fingerprint;
use rpodder_audio::copies::{CopyAlignment, CopyInput, align_copies};
use rpodder_audio::matching::AlgoParams;
use rpodder_core::error::AppError;
use rpodder_core::repo::{AnalysisRepo, CopyRepo, EpisodeRepo, PodcastRepo};
use rpodder_core::types::{COPY_TOLERANCE_MS, CopyPiece, CopySlot, NewCopy, is_analysable};

use super::copy_queue::CopyRequest;
use super::pipeline::download_and_fingerprint;
use super::worker::{Clock, StepError, Worker};
use super::{MATCH_LOCK, from_feed, metrics};

const P: AlgoParams = AlgoParams::V1;

/// The result of a copy request and the failure to remember for its
/// (episode, length), if any.
pub(super) type Processed = (&'static str, Option<&'static str>);

/// The failure to remember for a result: every one but `matched` and `gone`.
fn remembered(result: &'static str) -> Option<&'static str> {
    (result != "matched" && result != "gone").then_some(result)
}

fn db_error(e: AppError) -> String {
    e.to_string()
}

fn step_error(e: StepError) -> String {
    match e {
        StepError::Db(e) => e.to_string(),
        StepError::Panic(msg) => format!("panic: {msg}"),
    }
}

/// Run one copy request. Any error from a repo call, the recompute or the
/// analysis thread is logged with the episode id and ends as `failed`.
pub(super) async fn process_copy(w: &Worker, req: &CopyRequest, clock: &Clock) -> Processed {
    match run(w, req, clock).await {
        Ok(processed) => processed,
        Err(error) => {
            warn!(episode_id = %req.episode_id, error, "copy request failed");
            ("failed", remembered("failed"))
        }
    }
}

async fn run(w: &Worker, req: &CopyRequest, clock: &Clock) -> Result<Processed, String> {
    let db = &*w.db;

    // 1. Daily cap (copy bytes count against the analysis cap).
    if let Some(cap) = w.s().daily_cap_bytes {
        let today = clock.now().date_naive();
        let used =
            with_repo!(db, |repo| AnalysisRepo::usage_for(&repo, today).await).map_err(db_error)?;
        if used >= cap {
            return Ok(("daily_cap", Some("daily_cap")));
        }
    }

    // 2. Target.
    let episode = with_repo!(db, |repo| EpisodeRepo::find_by_id(&repo, req.episode_id)
        .await)
    .map_err(db_error)?;
    let podcast = with_repo!(db, |repo| PodcastRepo::find_by_id(&repo, req.podcast_id)
        .await)
    .map_err(db_error)?;
    let (Some(episode), Some(podcast)) = (episode, podcast) else {
        return Ok(("gone", None));
    };
    let mut urls = with_repo!(db, |repo| EpisodeRepo::primary_urls(&repo, &[episode.id])
        .await)
    .map_err(db_error)?;
    let primary = urls
        .remove(&episode.id)
        .filter(|u| is_analysable(episode.mimetype.as_deref(), Some(u)));
    let (true, Some(primary)) = (from_feed(&podcast, &episode), primary) else {
        return Ok(("failed", remembered("failed")));
    };

    // 3. Analysed copy.
    let metas = with_repo!(db, |repo| AnalysisRepo::fingerprints_for_podcast(
        &repo, podcast.id
    )
    .await)
    .map_err(db_error)?;
    let Some(meta) = metas.into_iter().find(|m| m.episode_id == episode.id) else {
        return Ok(("failed", remembered("failed")));
    };
    // A copy in use keeps the analysed fingerprint from the unused cleanup.
    let now = clock.now();
    with_repo!(db, |repo| AnalysisRepo::touch_fingerprints(
        &repo,
        &[meta.id],
        now
    )
    .await)
    .map_err(db_error)?;
    let data = with_repo!(db, |repo| AnalysisRepo::load_fingerprint(&repo, meta.id)
        .await)
    .map_err(db_error)?;
    let Some(data) = data else {
        return Ok(("failed", remembered("failed")));
    };
    let Some(analysed) = decode_fingerprint(&data.fingerprint) else {
        warn!(episode_id = %episode.id, "stored fingerprint is malformed");
        return Ok(("failed", remembered("failed")));
    };

    // 4. Which URL.
    let mut url = primary.clone();
    let mut own_choice = true;
    let mut rejected = false;
    if let Some(copy_url) = &req.copy_url {
        let own = w.fetcher.resolve(&primary).await.ok();
        if own
            .as_deref()
            .is_some_and(|own| copy_url_allowed(copy_url, own))
        {
            own_choice = own.as_deref().is_some_and(|own| same_url(copy_url, own));
            url = copy_url.clone();
        } else {
            debug!(episode_id = %episode.id, "copy url not usable, the primary url is downloaded");
            rejected = true;
        }
    }
    let ended = |result: &'static str, remember: Option<&'static str>| -> Processed {
        if rejected && result != "matched" {
            // Not blocking: the queue hands it to the next poll only.
            ("rejected_url", Some("rejected_url"))
        } else {
            (result, remember)
        }
    };

    // 5. Download.
    let downloaded = download_and_fingerprint(
        &w.fetcher,
        &w.thread,
        &url,
        req.mime.as_deref(),
        &w.s(),
        None,
    )
    .await;
    w.account(&downloaded, None, None, clock)
        .await
        .map_err(db_error)?;
    let fingerprinted = match downloaded.result {
        Ok(f) => f,
        Err(e) => {
            debug!(episode_id = %episode.id, reason = ?e, "copy download failed");
            return Ok(ended("failed", remembered("failed")));
        }
    };
    let copy_duration_ms = fingerprinted.duration_ms;

    // 6. Align, on the analysis thread.
    let analysed_duration_ms = meta.duration_ms;
    let energy = data.energy;
    let (alignment, cpu) = w
        .thread
        .run(move || {
            align_copies(
                &CopyInput {
                    fingerprint: &analysed,
                    energy: &energy,
                    duration_ms: analysed_duration_ms,
                },
                &CopyInput {
                    fingerprint: &fingerprinted.fingerprint,
                    energy: &fingerprinted.energy,
                    duration_ms: fingerprinted.duration_ms,
                },
                &P,
            )
        })
        .await
        .map_err(|msg| format!("panic: {msg}"))?;
    metrics::add_cpu(cpu);
    let Some(alignment) = alignment else {
        return Ok(ended("not_aligned", remembered("not_aligned")));
    };
    if alignment.is_identity() {
        // The same file as the analysed copy says something about the player only when the server
        // downloaded the player's own URL; otherwise the server just got the analysed copy again.
        let result = if req.copy_url.is_some() && !rejected {
            "same_copy"
        } else {
            "different_copy"
        };
        return Ok(ended(result, remembered(result)));
    }

    // 7. Store, and recompute the analysed copy's segments when its slots changed.
    let new_copy = new_copy(
        episode.id,
        meta.id,
        copy_duration_ms,
        &alignment,
        own_choice,
    );
    let stored = {
        let _guard = MATCH_LOCK.lock().await;
        let stored = with_repo!(db, |repo| CopyRepo::store_copy(
            &repo,
            &new_copy,
            clock.now()
        )
        .await)
        .map_err(db_error)?;
        if let Some(stored) = stored
            && (stored.removed_slots || !new_copy.primary_slots.is_empty())
        {
            w.recompute(&BTreeSet::from([meta.id]), clock)
                .await
                .map_err(step_error)?;
        }
        stored
    };
    if stored.is_none() {
        // The fingerprint was replaced meanwhile.
        return Ok(ended("failed", remembered("failed")));
    }

    // 8. Outcome.
    if (copy_duration_ms - req.duration_ms).abs() <= COPY_TOLERANCE_MS {
        Ok(ended("matched", None))
    } else {
        Ok(ended("different_copy", remembered("different_copy")))
    }
}

/// The row to store: primary slots only for a copy fetched from the server's own URL.
fn new_copy(
    episode_id: Uuid,
    fingerprint_id: i64,
    duration_ms: i64,
    alignment: &CopyAlignment,
    own_choice: bool,
) -> NewCopy {
    NewCopy {
        episode_id,
        fingerprint_id,
        duration_ms,
        pieces: alignment
            .pieces
            .iter()
            .map(|p| CopyPiece {
                start_ms: p.start_ms,
                end_ms: p.end_ms,
                offset_ms: p.offset_ms,
            })
            .collect(),
        primary_slots: if own_choice {
            alignment.primary_slots.clone()
        } else {
            Vec::new()
        },
        copy_slots: alignment
            .copy_slots
            .iter()
            .map(|&(start_ms, end_ms)| CopySlot {
                id: Uuid::now_v7(),
                start_ms,
                end_ms,
            })
            .collect(),
    }
}

/// The directory of a URL: its path up to and including the last `/`.
fn directory(url: &Url) -> &str {
    let path = url.path();
    path.rfind('/').map_or("/", |i| &path[..=i])
}

/// Whether two URLs are the same, ignoring the fragment.
fn same_url(a: &str, b: &str) -> bool {
    match (Url::parse(a), Url::parse(b)) {
        (Ok(mut a), Ok(mut b)) => {
            a.set_fragment(None);
            b.set_fragment(None);
            a == b
        }
        _ => false,
    }
}

/// The URL check: whether the server may download `copy_url`, the final URL
/// of the player's source, given `own`, the final URL the server reaches from
/// the episode's primary URL.
///
/// Before parsing, a `copy_url` whose text holds `%2f` or `%5c` (any case) or
/// a `/./` or `/../` segment, or ends with `/..`, is rejected. Then both must
/// be `http`/`https` URLs, `copy_url` without user info, with the same scheme,
/// host (ASCII case-insensitive), port (explicit or default) and directory.
/// The fragment is ignored; the query is kept.
fn copy_url_allowed(copy_url: &str, own: &str) -> bool {
    let lower = copy_url.to_ascii_lowercase();
    if lower.contains("%2f")
        || lower.contains("%5c")
        || lower.contains("/./")
        || lower.contains("/../")
        || lower.ends_with("/..")
    {
        return false;
    }
    let (Ok(copy), Ok(own)) = (Url::parse(copy_url), Url::parse(own)) else {
        return false;
    };
    matches!(copy.scheme(), "http" | "https")
        && !copy.cannot_be_a_base()
        && copy.username().is_empty()
        && copy.password().is_none()
        && copy.scheme() == own.scheme()
        && match (copy.host_str(), own.host_str()) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => false,
        }
        && copy.port_or_known_default() == own.port_or_known_default()
        && directory(&copy) == directory(&own)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rpodder_audio::segments::SLOT_CONFIDENCE;
    use rpodder_core::types::COPY_SLOT_CONFIDENCE;

    const OWN: &str = "https://cdn.example.com/audio/ep/default.mp3_1_abc_100.mp3";

    #[test]
    fn same_directory_is_allowed() {
        for ok in [
            "https://cdn.example.com/audio/ep/default.mp3_2_def_200.mp3",
            "https://CDN.example.com/audio/ep/other.mp3",
            "https://cdn.example.com:443/audio/ep/other.mp3",
            OWN,
        ] {
            assert!(copy_url_allowed(ok, OWN), "{ok}");
        }
    }

    #[test]
    fn query_is_kept_and_fragment_ignored() {
        let with_query = "https://cdn.example.com/audio/ep/a.mp3?sig=abc&exp=1";
        assert!(copy_url_allowed(with_query, OWN));
        assert!(copy_url_allowed(
            "https://cdn.example.com/audio/ep/a.mp3#frag",
            OWN
        ));
        // The query of the own URL does not matter either.
        assert!(copy_url_allowed(with_query, &format!("{OWN}?x=1")));
        // The fragment does not make two URLs differ.
        assert!(same_url(&format!("{OWN}#a"), OWN));
        assert!(!same_url(&format!("{OWN}?x=1"), OWN));
    }

    #[test]
    fn other_places_are_rejected() {
        for bad in [
            // Other directory.
            "https://cdn.example.com/audio/other/a.mp3",
            "https://cdn.example.com/audio/ep/sub/a.mp3",
            "https://cdn.example.com/a.mp3",
            // Other host.
            "https://evil.example.com/audio/ep/a.mp3",
            "https://cdn.example.com.evil.net/audio/ep/a.mp3",
            // Other port.
            "https://cdn.example.com:8443/audio/ep/a.mp3",
            // Other scheme.
            "http://cdn.example.com/audio/ep/a.mp3",
            // User info.
            "https://user@cdn.example.com/audio/ep/a.mp3",
            "https://user:pw@cdn.example.com/audio/ep/a.mp3",
            // Not http(s) or not a URL.
            "ftp://cdn.example.com/audio/ep/a.mp3",
            "not a url",
            "",
        ] {
            assert!(!copy_url_allowed(bad, OWN), "{bad}");
        }
    }

    #[test]
    fn separator_tricks_are_rejected() {
        for bad in [
            "https://cdn.example.com/audio/ep/a%2fb.mp3",
            "https://cdn.example.com/audio/ep/a%2Fb.mp3",
            "https://cdn.example.com/audio/ep/a%5cb.mp3",
            "https://cdn.example.com/audio/ep/a%5Cb.mp3",
            "https://cdn.example.com/audio/ep/../ep/a.mp3",
            "https://cdn.example.com/audio/ep/./a.mp3",
            "https://cdn.example.com/audio/ep/..",
            "https://cdn.example.com/audio/x/../ep/a.mp3",
        ] {
            assert!(!copy_url_allowed(bad, OWN), "{bad}");
        }
        // A trailing dot in a file name is not a dot segment.
        assert!(copy_url_allowed(
            "https://cdn.example.com/audio/ep/a..mp3",
            OWN
        ));
    }

    #[test]
    fn default_ports_are_equal() {
        let own = "http://cdn.example.com:80/a/b.mp3";
        assert!(copy_url_allowed("http://cdn.example.com/a/c.mp3", own));
        assert!(!copy_url_allowed("http://cdn.example.com:81/a/c.mp3", own));
    }

    #[test]
    fn copy_min_segment_matches_params() {
        assert_eq!(
            rpodder_core::types::COPY_MIN_SEGMENT_MS,
            AlgoParams::V1.min_segment_ms
        );
    }

    #[test]
    fn copy_slot_confidence_matches_the_audio_crate() {
        assert_eq!(COPY_SLOT_CONFIDENCE, SLOT_CONFIDENCE);
    }
}
