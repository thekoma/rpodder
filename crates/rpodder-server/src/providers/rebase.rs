//! `rpodder providers rebase [--yes]`: moves the provider feeds to the
//! current `RPODDER_BASE_URL` (docs/specs/provider-plugins.md, "rpodder
//! providers rebase"). Run with rpodder stopped: a running server keeps the
//! old base in memory.

use anyhow::{Context, anyhow, bail};

use rpodder_core::own_feeds::{FeedBase, base_of_feed_url};
use rpodder_core::repo::{PodcastRepo, ProviderRepo};
use rpodder_core::types::{MediaMove, RebaseCounts};
use rpodder_db::Db;

use crate::config::AppConfig;

/// What a run did, or would do.
#[derive(Debug, PartialEq)]
pub struct RebaseReport {
    /// None: there was nothing to move.
    pub old_base: Option<String>,
    pub new_base: String,
    /// False for a dry run, "nothing to move" and "already at".
    pub applied: bool,
    /// Zero when nothing was counted.
    pub counts: RebaseCounts,
}

/// The steps of the command. `apply = false` is the dry run: the same
/// transaction, rolled back, so its counts are exactly what `--yes` changes.
/// Every refusal is an `Err` that changed nothing.
pub async fn run(db: &Db, config: &AppConfig, apply: bool) -> anyhow::Result<RebaseReport> {
    let new = FeedBase::new(&config.base_url)
        .ok_or_else(|| anyhow!("RPODDER_BASE_URL is empty or invalid"))?;
    let new_base = new.to_string();
    let rows = with_repo!(db, |repo| ProviderRepo::provider_podcast_urls(&repo).await)?;
    let Some((first_id, first_provider, first_external, first_url)) = rows.first() else {
        return Ok(RebaseReport {
            old_base: None,
            new_base,
            applied: false,
            counts: RebaseCounts::default(),
        });
    };
    let old_base = base_of_feed_url(first_url).with_context(|| {
        format!("podcast {first_id}: its feed URL does not end in /feeds/<provider>/<id>.xml")
    })?;
    for (podcast_id, _, _, url) in &rows {
        if base_of_feed_url(url).as_deref() != Some(old_base.as_str()) {
            bail!(
                "podcast {podcast_id}: its feed URL was not built with {old_base}; nothing was changed"
            );
        }
    }
    if new.feed_url(first_provider, first_external) == *first_url {
        return Ok(RebaseReport {
            old_base: Some(old_base),
            new_base,
            applied: false,
            counts: RebaseCounts::default(),
        });
    }

    let pairs: Vec<(String, String)> = rows
        .iter()
        .map(|(_, provider, external_id, url)| (url.clone(), new.feed_url(provider, external_id)))
        .collect();
    for ((podcast_id, ..), (_, new_url)) in rows.iter().zip(&pairs) {
        let taken = with_repo!(db, |repo| PodcastRepo::find_by_url(&repo, new_url).await)?;
        if let Some(other) = taken
            && other.id != *podcast_id
        {
            bail!(
                "podcast {podcast_id} cannot move: podcast {} already has the new URL; nothing was changed",
                other.id
            );
        }
    }
    // The own media URLs of these podcasts' episodes move with them.
    let old = FeedBase::new(&old_base)
        .ok_or_else(|| anyhow!("the old base {old_base} is not a valid URL"))?;
    let media: Vec<MediaMove> = rows
        .iter()
        .map(|(podcast_id, provider, external_id, _)| MediaMove {
            podcast_id: *podcast_id,
            old_prefix: old.media_prefix(provider, external_id),
            new_prefix: new.media_prefix(provider, external_id),
        })
        .collect();
    let counts = with_repo!(db, |repo| ProviderRepo::rebase_feed_urls(
        &repo, &pairs, &media, apply
    )
    .await)?;
    Ok(RebaseReport {
        old_base: Some(old_base),
        new_base,
        applied: apply,
        counts,
    })
}

/// The command's output.
pub fn print(report: &RebaseReport) {
    let Some(old) = &report.old_base else {
        println!("nothing to move: there are no provider podcasts");
        return;
    };
    // A dry run that moves anything counts at least one podcast, so zero
    // means the feeds already use the new base.
    if !report.applied && report.counts.podcasts == 0 {
        println!("already at {}", report.new_base);
        return;
    }
    let c = &report.counts;
    let verb = if report.applied {
        "moved"
    } else {
        "would move"
    };
    println!("{old} -> {}", report.new_base);
    println!(
        "{verb}: {} podcasts, {} subscriptions, {} subscription changes, {} episode actions, {} episode URLs, {} episode action URLs",
        c.podcasts,
        c.subscriptions,
        c.subscription_changes,
        c.episode_actions,
        c.episode_urls,
        c.episode_refs
    );
    if !report.applied {
        println!("run again with --yes to apply");
    }
}
