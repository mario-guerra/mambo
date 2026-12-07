use std::{
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};

use artifact_store::{ArtifactStore, ArtifactStoreError, Provenance, digest};
use sqlx::{PgPool, Row, postgres::PgConnectOptions};

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn artifact_store_conformance_uses_a_disposable_database() {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let database = format!("mambo_artifact_test_{}_{}", std::process::id(), suffix);
    let maintenance = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_ADMIN_DATABASE_URL",
        "postgres",
    ))
    .await
    .unwrap();
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&maintenance)
        .await
        .unwrap();

    let migrator = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_MIGRATE_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    let writer = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_WRITER_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0001_artifact_store.sql"))
        .execute(&migrator)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0002_operator_provenance.sql"))
        .execute(&migrator)
        .await
        .unwrap();
    let store = ArtifactStore::new(writer.clone());
    let content = b"verified artifact bytes";
    let expected = "sha256:55fb3957861b92899befc14f648c8b337c759c05fc3a2b72ff6f9cccc6cff651";
    assert_eq!(digest(content), expected);
    assert_eq!(
        store
            .put(content, "text/plain", Provenance::Factory)
            .await
            .unwrap(),
        expected
    );
    assert_eq!(
        store
            .put(content, "text/plain", Provenance::Factory)
            .await
            .unwrap(),
        expected
    );
    assert!(store.exists(expected).await.unwrap());
    assert_eq!(store.get(expected).await.unwrap().unwrap().content, content);
    assert!(matches!(
        store
            .put(content, "text/plain\n", Provenance::Factory)
            .await,
        Err(ArtifactStoreError::InvalidMediaType)
    ));

    // SALSA-2-14: operator-authored content (escalation dispositions) round
    // trips with its own provenance label, and a pre-existing row keeps its
    // original provenance — identical bytes under another provenance stay
    // observable so callers can fail closed on the metadata mismatch.
    let disposition = b"# Disposition\n\nAccept: residual risk is bounded.\n";
    let disposition_digest = store
        .put(disposition, "text/markdown", Provenance::OperatorAuthored)
        .await
        .unwrap();
    let stored = store.get(&disposition_digest).await.unwrap().unwrap();
    assert_eq!(stored.provenance, Provenance::OperatorAuthored);
    assert_eq!(stored.media_type, "text/markdown");
    assert_eq!(stored.content, disposition);
    assert_eq!(
        store
            .put(content, "text/plain", Provenance::OperatorAuthored)
            .await
            .unwrap(),
        expected
    );
    assert_eq!(
        store.get(expected).await.unwrap().unwrap().provenance,
        Provenance::Factory
    );

    let stores = [store.clone(), store.clone()];
    let mut tasks = Vec::new();
    for store in stores {
        tasks.push(tokio::spawn(async move {
            store.put(b"race", "text/plain", Provenance::Factory).await
        }));
    }
    let race_digest = digest(b"race");
    for task in tasks {
        assert_eq!(task.await.unwrap().unwrap(), race_digest);
    }
    let count: i64 = sqlx::query("SELECT count(*) AS count FROM artifacts WHERE digest = $1")
        .bind(&race_digest)
        .fetch_one(&writer)
        .await
        .unwrap()
        .try_get("count")
        .unwrap();
    assert_eq!(count, 1);
    assert!(
        sqlx::query("UPDATE artifacts SET media_type = 'text/html'")
            .execute(&writer)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("DELETE FROM artifacts")
            .execute(&writer)
            .await
            .is_err()
    );
    let grants = sqlx::query("SELECT has_table_privilege('factory_writer', 'artifacts', 'UPDATE') AS update_allowed, has_table_privilege('factory_writer', 'artifacts', 'DELETE') AS delete_allowed, has_schema_privilege('factory_writer', 'public', 'CREATE') AS create_allowed")
        .fetch_one(&migrator).await.unwrap();
    assert!(!grants.try_get::<bool, _>("update_allowed").unwrap());
    assert!(!grants.try_get::<bool, _>("delete_allowed").unwrap());
    assert!(!grants.try_get::<bool, _>("create_allowed").unwrap());

    sqlx::query("UPDATE artifacts SET content = $1 WHERE digest = $2")
        .bind(b"corrupt".as_slice())
        .bind(expected)
        .execute(&migrator)
        .await
        .unwrap();
    assert!(matches!(
        store.get(expected).await,
        Err(ArtifactStoreError::DigestMismatch)
    ));
    sqlx::query("UPDATE artifacts SET content = $1, media_type = $2 WHERE digest = $3")
        .bind(content.as_slice())
        .bind("text/plain/extra")
        .bind(expected)
        .execute(&migrator)
        .await
        .unwrap();
    assert!(matches!(
        store.get(expected).await,
        Err(ArtifactStoreError::InvalidMediaType)
    ));

    drop(store);
    writer.close().await;
    migrator.close().await;
    maintenance.close().await;
    let maintenance = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_ADMIN_DATABASE_URL",
        "postgres",
    ))
    .await
    .unwrap();
    // FORCE: pool shutdown through the local proxy can leave the server-side
    // session lingering briefly after close() returns.
    sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .execute(&maintenance)
        .await
        .unwrap();
    maintenance.close().await;
}
