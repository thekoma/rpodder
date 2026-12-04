//! Repo tests for the SSO identity link (`users.sso_subject`, migration 017).
//! Each test runs on an in-memory SQLite database and, when
//! `RPODDER_TEST_PG_URL` is set, on PostgreSQL inside a fresh schema (dropped
//! when the test passes).

use std::str::FromStr;

use chrono::{Duration, Utc};
use uuid::Uuid;

use rpodder_core::repo::{SessionRepo, UserRepo};
use rpodder_core::types::Session;
use rpodder_db::Db;
use rpodder_db::postgres::PgRepo;
use rpodder_db::sqlite::SqliteRepo;

const SQLITE_DOWN: &str = include_str!("../../../migrations/sqlite/017_sso_subject.down.sql");
const PG_DOWN: &str = include_str!("../../../migrations/postgresql/017_sso_subject.down.sql");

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
    let schema = format!("sso_subject_test_{}", Uuid::now_v7().simple());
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
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&repo.pool)
        .await
        .unwrap();
    repo.pool.close().await;
}

#[tokio::test]
async fn sqlite() {
    let repo = sqlite_repo().await;
    link_follows_the_subject(&repo).await;
    let db = Db::Sqlite(repo.pool.clone());
    grace_from_the_upgrade(&repo, &db, SQLITE_DOWN).await;
}

#[tokio::test]
async fn postgres() {
    let Some((repo, schema)) = pg_repo().await else {
        eprintln!("skipped: RPODDER_TEST_PG_URL is not set");
        return;
    };
    link_follows_the_subject(&repo).await;
    let db = Db::Postgres(repo.pool.clone());
    grace_from_the_upgrade(&repo, &db, PG_DOWN).await;
    drop_pg_schema(repo, &schema).await;
}

/// An account is found by the subject linked to it; a linked account keeps
/// its subject, and a subject belongs to one account.
async fn link_follows_the_subject(repo: &impl UserRepo) {
    let alice = repo.create("alice", "hash", None).await.unwrap();
    let bob = repo.create("bob", "hash", None).await.unwrap();
    assert!(repo.find_by_sso_subject("sub-a").await.unwrap().is_none());

    assert!(repo.link_sso_subject(alice.id, "sub-a").await.unwrap());
    let found = repo.find_by_sso_subject("sub-a").await.unwrap().unwrap();
    assert_eq!(found.id, alice.id);
    assert_eq!(found.username, "alice");

    assert!(
        !repo.link_sso_subject(alice.id, "sub-b").await.unwrap(),
        "a linked account keeps its subject"
    );
    assert!(repo.find_by_sso_subject("sub-b").await.unwrap().is_none());

    assert!(
        repo.link_sso_subject(bob.id, "sub-a").await.is_err(),
        "a subject belongs to one account"
    );
    assert!(repo.link_sso_subject(bob.id, "sub-b").await.unwrap());
    assert_eq!(
        repo.find_by_sso_subject("sub-b").await.unwrap().unwrap().id,
        bob.id
    );
}

/// Migration 017 run on the rows of an older release (simulated by reverting
/// it): an account's grace is the expiry of its latest SSO session, set once,
/// so a logout and a re-run leave it.
async fn grace_from_the_upgrade(repo: &(impl UserRepo + SessionRepo), db: &Db, down: &'static str) {
    let erin = UserRepo::create(repo, "erin", "hash", None).await.unwrap();
    let frank = UserRepo::create(repo, "frank", "hash", None).await.unwrap();
    let gina = UserRepo::create(repo, "gina", "hash", None).await.unwrap();
    let session = |user_id, token: &str, hours: i64| Session {
        id: Uuid::now_v7(),
        user_id,
        token: token.to_string(),
        expires_at: Utc::now() + Duration::hours(hours),
        created_at: Utc::now(),
    };
    for row in [
        session(erin.id, "sso-erin-old", -1),
        session(erin.id, "sso-erin", 2),
        session(frank.id, "session-frank", 1),
        session(gina.id, "sso-gina-expired", -1),
    ] {
        SessionRepo::create(repo, &row).await.unwrap();
    }

    match db {
        Db::Sqlite(pool) => sqlx::raw_sql(down).execute(pool).await.map(drop),
        Db::Postgres(pool) => sqlx::raw_sql(down).execute(pool).await.map(drop),
    }
    .unwrap();
    db.migrate().await.unwrap();
    assert!(
        repo.sso_grace_open(erin.id).await.unwrap(),
        "live SSO session"
    );
    assert!(
        !repo.sso_grace_open(frank.id).await.unwrap(),
        "no SSO session"
    );
    assert!(!repo.sso_grace_open(gina.id).await.unwrap(), "expired");

    SessionRepo::delete(repo, "sso-erin").await.unwrap();
    db.migrate().await.unwrap();
    assert!(
        repo.sso_grace_open(erin.id).await.unwrap(),
        "a logout and a re-run leave the grace"
    );
}
