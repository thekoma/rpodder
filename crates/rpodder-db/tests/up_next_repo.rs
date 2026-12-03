//! Repo tests for Up next (docs/specs/player-phase-c.md, "Verification
//! criteria → Repo tests"). `both!` runs each test on an in-memory SQLite
//! database and, when `RPODDER_TEST_PG_URL` is set, on PostgreSQL inside a
//! fresh schema (dropped when the test passes).

use std::str::FromStr;

use chrono::{DateTime, Duration, TimeZone, Utc};
use uuid::Uuid;

use rpodder_core::repo::{
    DeviceRepo, EpisodeRepo, PodcastRepo, SubscriptionRepo, UpNextRepo, UserRepo,
};
use rpodder_core::types::*;
use rpodder_db::Db;
use rpodder_db::postgres::PgRepo;
use rpodder_db::sqlite::SqliteRepo;

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

/// Backend SQL for setups the traits do not cover, built from test values only.
trait Raw {
    async fn exec(&self, sql: String);
}

impl Raw for SqliteRepo {
    async fn exec(&self, sql: String) {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&self.pool)
            .await
            .unwrap();
    }
}

impl Raw for PgRepo {
    async fn exec(&self, sql: String) {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&self.pool)
            .await
            .unwrap();
    }
}

trait Repo:
    UpNextRepo + EpisodeRepo + PodcastRepo + UserRepo + DeviceRepo + SubscriptionRepo + Raw
{
}

impl<T> Repo for T where
    T: UpNextRepo + EpisodeRepo + PodcastRepo + UserRepo + DeviceRepo + SubscriptionRepo + Raw
{
}

async fn sqlite_repo() -> SqliteRepo {
    let db = Db::connect("sqlite::memory:").await.unwrap();
    db.migrate().await.unwrap();
    let Db::Sqlite(pool) = db else {
        unreachable!("sqlite URL")
    };
    SqliteRepo::new(pool)
}

/// A repo on a fresh schema of the `RPODDER_TEST_PG_URL` database.
async fn pg_repo() -> Option<(PgRepo, String)> {
    let url = std::env::var("RPODDER_TEST_PG_URL")
        .ok()
        .filter(|u| !u.is_empty())?;
    let schema = format!("up_next_test_{}", Uuid::now_v7().simple());
    let admin = sqlx::PgPool::connect(&url)
        .await
        .expect("connect to RPODDER_TEST_PG_URL");
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
    let opts = sqlx::postgres::PgConnectOptions::from_str(&url)
        .unwrap()
        .options([("search_path", schema.as_str())]);
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect_with(opts)
        .await
        .unwrap();
    Db::Postgres(pool.clone()).migrate().await.unwrap();
    Some((PgRepo::new(pool), schema))
}

async fn drop_pg_schema(repo: PgRepo, schema: &str) {
    repo.exec(format!("DROP SCHEMA {schema} CASCADE")).await;
    repo.pool.close().await;
}

/// `both!(name, …)` adds `name::sqlite` and `name::postgres` tests that run
/// the generic `async fn name(&impl Repo)`.
macro_rules! both {
    ($($name:ident),+ $(,)?) => {$(
        mod $name {
            #[tokio::test]
            async fn sqlite() {
                let repo = super::sqlite_repo().await;
                super::$name(&repo).await;
            }

            #[tokio::test]
            async fn postgres() {
                let Some((repo, schema)) = super::pg_repo().await else {
                    eprintln!("skipped: RPODDER_TEST_PG_URL is not set");
                    return;
                };
                super::$name(&repo).await;
                super::drop_pg_schema(repo, &schema).await;
            }
        }
    )+};
}

both!(
    add_places_and_moves,
    full_at_max_purges_hidden_rows,
    read_order_fields_and_hidden_items,
    reorder_rules,
    remove_and_clear_touch_only_the_caller,
    adding_twice_is_unchanged,
);

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 3, 10, 0, 0).unwrap()
}

fn at(minutes: i64) -> DateTime<Utc> {
    t0() + Duration::minutes(minutes)
}

struct Listener {
    user: Uuid,
    device: Uuid,
}

async fn listener<R: Repo>(r: &R, device_name: &str) -> Listener {
    let user = UserRepo::create(r, &format!("u{}", Uuid::now_v7().simple()), "hash", None)
        .await
        .unwrap();
    let device = DeviceRepo::upsert(
        r,
        &Device {
            id: Uuid::now_v7(),
            user_id: user.id,
            device_id: device_name.to_string(),
            caption: String::new(),
            device_type: DeviceType::Mobile,
            sync_group_id: None,
            created_at: t0(),
            updated_at: t0(),
        },
    )
    .await
    .unwrap();
    Listener {
        user: user.id,
        device: device.id,
    }
}

async fn podcast<R: Repo>(r: &R) -> Podcast {
    let url = format!("https://feeds.example.com/{}.xml", Uuid::now_v7());
    PodcastRepo::get_or_create_for_url(r, &url).await.unwrap().0
}

/// A subscribed podcast's feed URL as this listener subscribed to it.
async fn follow<R: Repo>(r: &R, l: &Listener, p: &Podcast) -> String {
    let ref_url = format!("https://feeds.example.com/{}.xml?ref", p.id);
    r.subscribe(l.user, l.device, p.id, &ref_url).await.unwrap();
    ref_url
}

/// An audio episode with a description (the list must not read it) and its URL.
async fn episode<R: Repo>(r: &R, podcast: Uuid) -> (Episode, String) {
    let url = format!("https://media.example.com/{}.mp3", Uuid::now_v7());
    let (mut ep, _) = EpisodeRepo::get_or_create_for_url(r, podcast, &url)
        .await
        .unwrap();
    ep.title = format!("Episode {}", ep.id);
    ep.description = "A long description".to_string();
    ep.mimetype = Some("audio/mpeg".to_string());
    EpisodeRepo::update(r, &ep).await.unwrap();
    (ep, url)
}

async fn episodes<R: Repo>(r: &R, podcast: Uuid, n: usize) -> Vec<Uuid> {
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(episode(r, podcast).await.0.id);
    }
    out
}

async fn order<R: Repo>(r: &R, user: Uuid) -> Vec<Uuid> {
    r.up_next(user)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.episode.id)
        .collect()
}

async fn add<R: Repo>(r: &R, user: Uuid, ep: Uuid, place: UpNextAt, minute: i64) -> UpNextAdd {
    r.up_next_add(user, ep, place, UP_NEXT_MAX, at(minute))
        .await
        .unwrap()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

async fn add_places_and_moves<R: Repo>(r: &R) {
    let l = listener(r, "phone").await;
    let p = podcast(r).await;
    follow(r, &l, &p).await;
    let e = episodes(r, p.id, 4).await;

    assert_eq!(
        add(r, l.user, e[0], UpNextAt::End, 0).await,
        UpNextAdd::Added
    );
    assert_eq!(
        add(r, l.user, e[1], UpNextAt::End, 1).await,
        UpNextAdd::Added
    );
    assert_eq!(
        add(r, l.user, e[2], UpNextAt::Next, 2).await,
        UpNextAdd::Added
    );
    assert_eq!(order(r, l.user).await, vec![e[2], e[0], e[1]]);

    assert_eq!(
        add(r, l.user, e[1], UpNextAt::Next, 3).await,
        UpNextAdd::Moved
    );
    assert_eq!(order(r, l.user).await, vec![e[1], e[2], e[0]]);
    assert_eq!(
        add(r, l.user, e[1], UpNextAt::Next, 4).await,
        UpNextAdd::Unchanged
    );
    assert_eq!(
        add(r, l.user, e[0], UpNextAt::End, 5).await,
        UpNextAdd::Unchanged
    );
    assert_eq!(order(r, l.user).await, vec![e[1], e[2], e[0]]);

    // Ties left by concurrent adds: the earlier added_at is first.
    assert_eq!(
        add(r, l.user, e[3], UpNextAt::End, 6).await,
        UpNextAdd::Added
    );
    r.exec(format!(
        "UPDATE up_next SET position = 0 WHERE user_id = '{}'",
        l.user
    ))
    .await;
    assert_eq!(order(r, l.user).await, vec![e[0], e[1], e[2], e[3]]);
    assert_eq!(
        add(r, l.user, e[0], UpNextAt::Next, 7).await,
        UpNextAdd::Unchanged
    );
    assert_eq!(
        add(r, l.user, e[3], UpNextAt::Next, 8).await,
        UpNextAdd::Moved
    );
    assert_eq!(order(r, l.user).await, vec![e[3], e[0], e[1], e[2]]);
}

async fn full_at_max_purges_hidden_rows<R: Repo>(r: &R) {
    let l = listener(r, "phone").await;
    let kept = podcast(r).await;
    let left = podcast(r).await;
    follow(r, &l, &kept).await;
    follow(r, &l, &left).await;
    let e = episodes(r, kept.id, 3).await;
    let gone = episode(r, left.id).await.0.id;
    let max = 3;
    let add_max = |ep: Uuid, minute: i64| r.up_next_add(l.user, ep, UpNextAt::End, max, at(minute));

    assert_eq!(add_max(e[0], 0).await.unwrap(), UpNextAdd::Added);
    assert_eq!(add_max(e[1], 1).await.unwrap(), UpNextAdd::Added);
    assert_eq!(add_max(gone, 2).await.unwrap(), UpNextAdd::Added);
    assert_eq!(add_max(e[2], 3).await.unwrap(), UpNextAdd::Full);
    // A present item is still found at the cap.
    assert_eq!(add_max(e[0], 4).await.unwrap(), UpNextAdd::Unchanged);

    r.unsubscribe(l.user, l.device, left.id).await.unwrap();
    assert_eq!(add_max(e[2], 5).await.unwrap(), UpNextAdd::Added);
    assert_eq!(order(r, l.user).await, vec![e[0], e[1], e[2]]);
    // The hidden row was deleted, not just hidden: following again does not bring it back.
    follow(r, &l, &left).await;
    assert_eq!(order(r, l.user).await, vec![e[0], e[1], e[2]]);
}

async fn read_order_fields_and_hidden_items<R: Repo>(r: &R) {
    let l = listener(r, "phone").await;
    let tablet = DeviceRepo::upsert(
        r,
        &Device {
            id: Uuid::now_v7(),
            user_id: l.user,
            device_id: "tablet".to_string(),
            caption: String::new(),
            device_type: DeviceType::Mobile,
            sync_group_id: None,
            created_at: t0(),
            updated_at: t0(),
        },
    )
    .await
    .unwrap();
    let p = podcast(r).await;
    let q = podcast(r).await;
    let first_url = follow(r, &l, &p).await;
    r.subscribe(
        l.user,
        tablet.id,
        p.id,
        "https://feeds.example.com/later.xml",
    )
    .await
    .unwrap();
    follow(r, &l, &q).await;
    let (ep, url) = episode(r, p.id).await;
    let alias = format!("https://cdn.example.com/{}.mp3", Uuid::now_v7());
    r.exec(format!(
        "INSERT INTO episode_urls (id, episode_id, url, \"order\") VALUES ('{}', '{}', '{alias}', 1)",
        Uuid::now_v7(),
        ep.id
    ))
    .await;
    let other = episode(r, q.id).await.0.id;
    add(r, l.user, ep.id, UpNextAt::End, 0).await;
    add(r, l.user, other, UpNextAt::End, 1).await;

    let items = r.up_next(l.user).await.unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].episode.id, ep.id);
    assert_eq!(items[0].episode.title, ep.title);
    assert_eq!(items[0].episode.description, "");
    assert_eq!(items[0].podcast_url, first_url);
    assert_eq!(items[0].episode_url, url);

    r.unsubscribe(l.user, l.device, q.id).await.unwrap();
    assert_eq!(order(r, l.user).await, vec![ep.id]);
    follow(r, &l, &q).await;
    assert_eq!(order(r, l.user).await, vec![ep.id, other]);
}

async fn reorder_rules<R: Repo>(r: &R) {
    let l = listener(r, "phone").await;
    let other = listener(r, "laptop").await;
    let p = podcast(r).await;
    let hidden_podcast = podcast(r).await;
    follow(r, &l, &p).await;
    follow(r, &l, &hidden_podcast).await;
    follow(r, &other, &p).await;
    let e = episodes(r, p.id, 3).await;
    let h = episode(r, hidden_podcast.id).await.0.id;
    let theirs = episode(r, p.id).await.0.id;
    for (i, id) in [e[0], h, e[1], e[2]].into_iter().enumerate() {
        add(r, l.user, id, UpNextAt::End, i64::try_from(i).unwrap()).await;
    }
    add(r, other.user, theirs, UpNextAt::End, 0).await;

    r.up_next_reorder(l.user, &[e[2], e[0], e[1]])
        .await
        .unwrap();
    assert_eq!(order(r, l.user).await, vec![e[2], e[0], e[1], h]);
    // Unknown ids, another user's id and repeats are dropped; missing ids go last.
    r.up_next_reorder(l.user, &[e[1], theirs, e[1], Uuid::now_v7()])
        .await
        .unwrap();
    assert_eq!(order(r, l.user).await, vec![e[1], e[2], e[0], h]);
    assert_eq!(order(r, other.user).await, vec![theirs]);

    // The hidden item keeps its place after the visible ones and comes back there.
    r.unsubscribe(l.user, l.device, hidden_podcast.id)
        .await
        .unwrap();
    r.up_next_reorder(l.user, &[e[0], e[2], e[1]])
        .await
        .unwrap();
    assert_eq!(order(r, l.user).await, vec![e[0], e[2], e[1]]);
    follow(r, &l, &hidden_podcast).await;
    assert_eq!(order(r, l.user).await, vec![e[0], e[2], e[1], h]);
}

async fn remove_and_clear_touch_only_the_caller<R: Repo>(r: &R) {
    let l = listener(r, "phone").await;
    let other = listener(r, "laptop").await;
    let p = podcast(r).await;
    follow(r, &l, &p).await;
    follow(r, &other, &p).await;
    let e = episodes(r, p.id, 3).await;
    for (i, id) in e.iter().enumerate() {
        add(r, l.user, *id, UpNextAt::End, i64::try_from(i).unwrap()).await;
        add(r, other.user, *id, UpNextAt::End, i64::try_from(i).unwrap()).await;
    }

    assert!(r.up_next_remove(l.user, e[0]).await.unwrap());
    assert!(!r.up_next_remove(l.user, e[0]).await.unwrap());
    assert_eq!(order(r, l.user).await, vec![e[1], e[2]]);
    assert_eq!(order(r, other.user).await, e);

    // Deleting an episode cascades to every list.
    r.exec(format!("DELETE FROM episodes WHERE id = '{}'", e[1]))
        .await;
    assert_eq!(order(r, l.user).await, vec![e[2]]);
    assert_eq!(order(r, other.user).await, vec![e[0], e[2]]);

    r.up_next_clear(l.user).await.unwrap();
    assert!(order(r, l.user).await.is_empty());
    assert_eq!(order(r, other.user).await, vec![e[0], e[2]]);
}

async fn adding_twice_is_unchanged<R: Repo>(r: &R) {
    let l = listener(r, "phone").await;
    let p = podcast(r).await;
    follow(r, &l, &p).await;
    let ep = episode(r, p.id).await.0.id;
    assert_eq!(
        add(r, l.user, ep, UpNextAt::Next, 0).await,
        UpNextAdd::Added
    );
    assert_eq!(
        add(r, l.user, ep, UpNextAt::Next, 1).await,
        UpNextAdd::Unchanged
    );
    assert_eq!(
        add(r, l.user, ep, UpNextAt::End, 2).await,
        UpNextAdd::Unchanged
    );
    assert_eq!(order(r, l.user).await, vec![ep]);
}
