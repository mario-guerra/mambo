//! ADR-0007 named P1-exit check: the runtime writer's grants preserve the
//! evidence store's insert-only lifecycle.

use std::str::FromStr;

use sqlx::{
    postgres::PgConnectOptions,
    {PgPool, Row},
};

const EXPECTED_GRANTS: &[(&str, &str)] = &[
    ("attribution", "INSERT"),
    ("attribution", "SELECT"),
    ("chain_head", "SELECT"),
    ("chain_head", "UPDATE"),
    ("evidence_records", "INSERT"),
    ("evidence_records", "SELECT"),
    ("mint_audit", "INSERT"),
    ("mint_audit", "SELECT"),
];

fn assert_permission_denied(error: sqlx::Error) {
    let database_error = error
        .as_database_error()
        .expect("operation must fail with a PostgreSQL error");
    assert_eq!(database_error.code().as_deref(), Some("42501"));
}

#[tokio::test]
#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]
async fn writer_grants_match_adr_0007() {
    let migrate_url = std::env::var("FACTORY_MIGRATE_DATABASE_URL")
        .expect("FACTORY_MIGRATE_DATABASE_URL must identify factory_migrate");
    let writer_url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .expect("FACTORY_WRITER_DATABASE_URL must identify the runtime writer");
    let writer_options = PgConnectOptions::from_str(&writer_url)
        .expect("FACTORY_WRITER_DATABASE_URL must be a valid PostgreSQL URL");
    let writer_role = writer_options.get_username();
    let migrate_pool = PgPool::connect(&migrate_url).await.unwrap();

    sqlx::raw_sql(
        "DROP TABLE IF EXISTS evidence_records, chain_head, mint_audit, attribution CASCADE",
    )
    .execute(&migrate_pool)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0001_evidence_store.sql"))
        .execute(&migrate_pool)
        .await
        .unwrap();

    let writer_pool = PgPool::connect(&writer_url).await.unwrap();
    let connected_role: String = sqlx::query_scalar("SELECT current_user")
        .fetch_one(&writer_pool)
        .await
        .unwrap();
    assert_eq!(connected_role, writer_role);

    assert_permission_denied(
        sqlx::query("UPDATE evidence_records SET envelope = envelope")
            .execute(&writer_pool)
            .await
            .unwrap_err(),
    );
    assert_permission_denied(
        sqlx::query("DELETE FROM evidence_records")
            .execute(&writer_pool)
            .await
            .unwrap_err(),
    );

    sqlx::query("UPDATE chain_head SET last_seq = last_seq WHERE singleton = TRUE")
        .execute(&writer_pool)
        .await
        .unwrap();

    assert_permission_denied(
        sqlx::query("ALTER TABLE evidence_records ADD COLUMN forbidden BOOLEAN")
            .execute(&writer_pool)
            .await
            .unwrap_err(),
    );
    assert_permission_denied(
        sqlx::query("DROP TABLE evidence_records")
            .execute(&writer_pool)
            .await
            .unwrap_err(),
    );

    let mut actual_grants: Vec<(String, String)> = sqlx::query(
        "SELECT table_name, privilege_type \
         FROM information_schema.role_table_grants \
         WHERE grantee = $1 AND table_schema = 'public' \
         ORDER BY table_name, privilege_type",
    )
    .bind(writer_role)
    .fetch_all(&writer_pool)
    .await
    .unwrap()
    .into_iter()
    .map(|row| (row.get("table_name"), row.get("privilege_type")))
    .collect();
    actual_grants.sort_unstable();

    let mut expected_grants = EXPECTED_GRANTS
        .iter()
        .map(|(table_name, privilege_type)| {
            ((*table_name).to_owned(), (*privilege_type).to_owned())
        })
        .collect::<Vec<_>>();
    expected_grants.sort_unstable();
    assert_eq!(actual_grants, expected_grants);
}
