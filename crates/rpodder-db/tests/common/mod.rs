//! The harness shared by the repo test files: each test is a generic function
//! over a repo, and `both!` runs it on an in-memory SQLite database and, when
//! `RPODDER_TEST_PG_URL` is set, on PostgreSQL inside a fresh schema (dropped
//! when the test passes), so global queries see only the test's own rows.
//! Without the variable the PostgreSQL half is skipped.
//!
//! A test file starts with `#[macro_use] mod common;`.

// Each test binary uses only part of the harness.
#![allow(dead_code)]

use std::str::FromStr;

use uuid::Uuid;

use rpodder_db::Db;
use rpodder_db::postgres::PgRepo;
use rpodder_db::sqlite::SqliteRepo;

pub async fn sqlite_repo() -> SqliteRepo {
    let db = Db::connect("sqlite::memory:").await.unwrap();
    db.migrate().await.unwrap();
    let Db::Sqlite(pool) = db else {
        unreachable!("sqlite URL")
    };
    SqliteRepo::new(pool)
}

/// A repo on a fresh schema of the `RPODDER_TEST_PG_URL` database.
pub async fn pg_repo() -> Option<(PgRepo, String)> {
    let url = std::env::var("RPODDER_TEST_PG_URL")
        .ok()
        .filter(|u| !u.is_empty())?;
    let schema = format!("repo_test_{}", Uuid::now_v7().simple());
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

pub async fn drop_pg_schema(repo: PgRepo, schema: &str) {
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&repo.pool)
        .await
        .unwrap();
    repo.pool.close().await;
}

/// `both!(name, …)` adds `name::sqlite` and `name::postgres` tests that run
/// the generic `async fn name(&impl Repo)` of the test file.
macro_rules! both {
    ($($name:ident),+ $(,)?) => {$(
        mod $name {
            #[tokio::test]
            async fn sqlite() {
                let repo = crate::common::sqlite_repo().await;
                super::$name(&repo).await;
            }

            #[tokio::test]
            async fn postgres() {
                let Some((repo, schema)) = crate::common::pg_repo().await else {
                    eprintln!("skipped: RPODDER_TEST_PG_URL is not set");
                    return;
                };
                super::$name(&repo).await;
                crate::common::drop_pg_schema(repo, &schema).await;
            }
        }
    )+};
}
