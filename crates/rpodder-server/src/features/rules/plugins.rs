//! The provider plugins entry (docs/specs/status-plugins.md, "State"): one
//! query for the `providers` rows, the rest from the loaded entries in
//! memory. No call reaches a plugin.

use chrono::{DateTime, Utc};
use tracing::warn;

use rpodder_core::repo::ProviderRepo;
use rpodder_core::types::ProviderRow;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};
use rpodder_provider_sdk::ProcessStatus;

use super::{Eval, better_with, needs, needs_reason};
use crate::features::{Requirement, RequirementKind, State};
use crate::providers::Origin;
use crate::state::AppState;

const BASE_URL: &str = "A public base URL for feed links (RPODDER_BASE_URL)";
/// Names in a reason, before " and {n} more".
const MAX_NAMES: usize = 3;

/// A present row: it has a loaded entry, or it was installed from GitHub.
struct Plugin {
    row: ProviderRow,
    name: String,
    down: bool,
}

pub(super) async fn plugins_eval(state: &AppState) -> Eval {
    let feeds = state.feed_base.is_some();
    let dir = state.providers.dir();
    let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let dir = dir.display();
    let requirements = vec![
        needs(BASE_URL, feeds),
        better_with(
            format!("A writable directory at {dir}, to install plugins"),
            state.providers.dir_usable(),
        ),
        not_checked(format!(
            "A volume holding {dir}, so installed plugins survive a restart"
        )),
    ];
    let mut rows = match list_providers(&state.db).await {
        Ok(rows) => rows,
        Err(e) => {
            // The snapshot is infallible: a database error raises nothing.
            warn!(error = %e, "features: cannot list providers");
            let reason = "Couldn't read the plugin list";
            return Eval::new(true, State::Off, reason, requirements);
        }
    };
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    let mut present = Vec::new();
    let mut lost = Vec::new();
    for row in rows {
        match state.providers.entry(&row.id).await {
            Some(entry) => {
                let down = matches!(&entry.origin, Origin::External { process, .. }
                    if matches!(process.status(), ProcessStatus::Down { .. }));
                let name = entry.describe.name.clone();
                present.push(Plugin { row, name, down });
            }
            None if row.install_repo.is_some() => {
                if row.enabled {
                    lost.push(row.id.clone());
                }
                let name = row.id.clone();
                present.push(Plugin {
                    row,
                    name,
                    down: false,
                });
            }
            // A leftover: removed, refused at start, or a built-in this build
            // leaves out. Its card in Server settings says "Plugin not loaded".
            None => {}
        }
    }
    decide(&present, &lost, feeds, requirements)
}

/// Rules 1-5, the first that matches wins.
fn decide(
    present: &[Plugin],
    lost: &[String],
    feeds: bool,
    requirements: Vec<Requirement>,
) -> Eval {
    if !lost.is_empty() {
        let reason = format!("Not loaded: {}", names_list(lost));
        return Eval::new(true, State::Failing, reason, requirements);
    }
    let enabled: Vec<String> = present
        .iter()
        .filter(|p| p.row.enabled)
        .map(|p| p.name.clone())
        .collect();
    let notice = present.iter().any(|p| p.row.disabled_reason.is_some());
    if enabled.is_empty() && !notice {
        let reason = if present.is_empty() {
            "No plugins installed".to_owned()
        } else {
            let names: Vec<String> = present.iter().map(|p| p.name.clone()).collect();
            format!("Installed, none enabled: {}", names_list(&names))
        };
        return Eval::new(true, State::Off, reason, requirements);
    }
    if !feeds {
        return Eval::new(true, State::Attention, needs_reason(BASE_URL), requirements);
    }
    let troubles: Vec<_> = present
        .iter()
        .filter_map(|p| row_trouble(&p.row, &p.name, p.down))
        .collect();
    if let Some((text, since)) = troubles.first() {
        let reason = match troubles.len() - 1 {
            0 => text.clone(),
            more => format!("{text} (+{more} more)"),
        };
        return Eval::new(true, State::Attention, reason, requirements).since(*since);
    }
    let reason = format!("Enabled: {}", names_list(&enabled));
    Eval::new(true, State::On, reason, requirements)
}

/// The first trouble of one present row, with its `since`: a health value,
/// then a process down, then a failed sync (enabled rows only), then the
/// notice of an update that disabled it.
fn row_trouble(
    row: &ProviderRow,
    name: &str,
    down: bool,
) -> Option<(String, Option<DateTime<Utc>>)> {
    if row.enabled {
        if let Some(health) = row.health.as_deref().filter(|h| *h != "ok") {
            let text = format!("{name}: {}", health_label(health));
            return Some((text, row.health_checked_at));
        }
        if down {
            return Some((format!("{name}: process down"), None));
        }
        if row.last_sync_error.is_some() {
            return Some((format!("{name}: last sync failed"), row.last_sync_at));
        }
    }
    row.disabled_reason.as_ref().map(|_| {
        (
            format!("{name}: disabled by an update; fill in its settings"),
            None,
        )
    })
}

/// The label of a health value, which a failed check writes as
/// `ProviderError::kind()` (rpodder-provider-sdk `src/error.rs`). The same
/// table as `HEALTH_LABELS` in web/src/lib/providers.ts: keep them together.
fn health_label(health: &str) -> &'static str {
    match health {
        "auth" => "Credentials rejected",
        "limited" => "Rate limited",
        "blocked" => "Blocked",
        "timeout" => "Timed out",
        "crashed" => "Plugin crashed",
        _ => "Error",
    }
}

/// "a, b, c and 2 more": at most three names.
fn names_list(items: &[String]) -> String {
    let shown = items[..items.len().min(MAX_NAMES)].join(", ");
    match items.len().saturating_sub(MAX_NAMES) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// A requirement the server cannot check.
fn not_checked(label: String) -> Requirement {
    Requirement {
        kind: RequirementKind::BetterWith,
        label,
        met: None,
    }
}

async fn list_providers(db: &Db) -> rpodder_core::repo::Result<Vec<ProviderRow>> {
    match db {
        Db::Postgres(pool) => ProviderRepo::list_providers(&PgRepo::new(pool.clone())).await,
        Db::Sqlite(pool) => ProviderRepo::list_providers(&SqliteRepo::new(pool.clone())).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rpodder_core::types::ProviderAccess;

    fn row() -> ProviderRow {
        let now = Utc::now();
        ProviderRow {
            id: "yt".into(),
            enabled: true,
            access: ProviderAccess::All,
            config: "{}".into(),
            settings_rev: 1,
            plugin_version: None,
            config_version: None,
            disabled_reason: None,
            disabled_detail: None,
            install_repo: None,
            install_tag: None,
            latest_tag: None,
            latest_checked_at: None,
            health: None,
            health_message: None,
            health_checked_at: None,
            last_sync_at: None,
            last_sync_error: None,
            last_sync_report: None,
            created_at: now,
            updated_at: now,
        }
    }

    fn text(row: &ProviderRow, down: bool) -> Option<String> {
        row_trouble(row, "YouTube", down).map(|(text, _)| text)
    }

    #[test]
    fn row_trouble_order_and_conditions() {
        let t = Utc::now();
        let healthy = row();
        assert_eq!(text(&healthy, false), None);
        assert_eq!(
            text(&healthy, true).as_deref(),
            Some("YouTube: process down")
        );

        let auth = ProviderRow {
            health: Some("auth".into()),
            health_checked_at: Some(t),
            ..row()
        };
        assert_eq!(
            row_trouble(&auth, "YouTube", true),
            Some(("YouTube: Credentials rejected".into(), Some(t))),
            "a health value comes before a process down"
        );

        for health in [None, Some("ok".to_owned())] {
            let failed = ProviderRow {
                health,
                last_sync_error: Some("x".into()),
                last_sync_at: Some(t),
                ..row()
            };
            assert_eq!(
                row_trouble(&failed, "YouTube", false),
                Some(("YouTube: last sync failed".into(), Some(t)))
            );
        }
        let failed_auth = ProviderRow {
            last_sync_error: Some("x".into()),
            ..auth.clone()
        };
        assert_eq!(
            text(&failed_auth, false).as_deref(),
            Some("YouTube: Credentials rejected")
        );

        let notice = ProviderRow {
            enabled: false,
            disabled_reason: Some("config_changed".into()),
            ..row()
        };
        assert_eq!(
            text(&notice, false).as_deref(),
            Some("YouTube: disabled by an update; fill in its settings")
        );
        let off = ProviderRow {
            enabled: false,
            health: Some("auth".into()),
            ..row()
        };
        assert_eq!(
            text(&off, true),
            None,
            "a disabled row without a notice is fine"
        );
    }

    #[test]
    fn health_labels_cover_the_sdk_kinds() {
        let labelled = [
            ("auth", "Credentials rejected"),
            ("limited", "Rate limited"),
            ("blocked", "Blocked"),
            ("timeout", "Timed out"),
            ("crashed", "Plugin crashed"),
        ];
        for (kind, label) in labelled {
            assert_eq!(health_label(kind), label);
        }
        for kind in [
            "unsupported",
            "bad_request",
            "internal",
            "incompatible",
            "Auth",
            "new",
        ] {
            assert_eq!(health_label(kind), "Error", "{kind}");
        }
    }

    #[test]
    fn names_list_caps_at_three() {
        let names = |n: usize| (1..=n).map(|i| format!("p{i}")).collect::<Vec<_>>();
        assert_eq!(names_list(&names(0)), "");
        assert_eq!(names_list(&names(1)), "p1");
        assert_eq!(names_list(&names(3)), "p1, p2, p3");
        assert_eq!(names_list(&names(5)), "p1, p2, p3 and 2 more");
    }
}
