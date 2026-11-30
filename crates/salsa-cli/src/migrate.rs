use sha2::{Digest, Sha256};
use sqlx::{Acquire, PgPool, Row, postgres::PgPoolOptions};

const MIGRATION_LOCK_KEY: i64 = 9_002_003;

#[derive(Debug, Clone, Copy)]
pub(crate) struct EmbeddedMigration {
    pub(crate) identity: &'static str,
    pub(crate) sql: &'static str,
}

const REGISTRY: &[EmbeddedMigration] = &[
    EmbeddedMigration {
        identity: "evidence/0001_evidence_store.sql",
        sql: include_str!("../../evidence/migrations/0001_evidence_store.sql"),
    },
    EmbeddedMigration {
        identity: "model-gateway/0001_model_attribution.sql",
        sql: include_str!("../../model-gateway/migrations/0001_model_attribution.sql"),
    },
    EmbeddedMigration {
        identity: "model-gateway/0002_daily_spend_ledger.sql",
        sql: include_str!("../../model-gateway/migrations/0002_daily_spend_ledger.sql"),
    },
    EmbeddedMigration {
        identity: "artifact-store/0001_artifact_store.sql",
        sql: include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
    },
    EmbeddedMigration {
        identity: "artifact-store/0002_operator_provenance.sql",
        sql: include_str!("../../artifact-store/migrations/0002_operator_provenance.sql"),
    },
    EmbeddedMigration {
        identity: "approvals/0001_approvals.sql",
        sql: include_str!("../../approvals/migrations/0001_approvals.sql"),
    },
    EmbeddedMigration {
        identity: "orchestration/0001_execution_state.sql",
        sql: include_str!("../../orchestration/migrations/0001_execution_state.sql"),
    },
    EmbeddedMigration {
        identity: "gh/0001_credential_audit.sql",
        sql: include_str!("../../gh/migrations/0001_credential_audit.sql"),
    },
    EmbeddedMigration {
        identity: "gh/0002_publication_target.sql",
        sql: include_str!("../../gh/migrations/0002_publication_target.sql"),
    },
    EmbeddedMigration {
        identity: "intake/0001_intake_records.sql",
        sql: include_str!("../../intake/migrations/0001_intake_records.sql"),
    },
];

#[derive(Debug)]
pub(crate) enum MigrationError {
    Database(sqlx::Error),
    UnknownIdentity(String),
    AlreadyApplied(String),
    Drift(String),
}

impl std::fmt::Display for MigrationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(error) => error.fmt(formatter),
            Self::UnknownIdentity(identity) => {
                write!(formatter, "unknown migration identity: {identity}")
            }
            Self::AlreadyApplied(identity) => {
                write!(formatter, "migration is already recorded: {identity}")
            }
            Self::Drift(identity) => {
                write!(formatter, "applied migration content drift: {identity}")
            }
        }
    }
}

impl From<sqlx::Error> for MigrationError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

pub(crate) async fn migrate(
    database_url: &str,
    baseline: &[String],
    applied_by: &str,
) -> Result<(), MigrationError> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(database_url)
        .await?;
    let result = migrate_pool(&pool, baseline, applied_by).await;
    pool.close().await;
    result
}

async fn migrate_pool(
    pool: &PgPool,
    baseline: &[String],
    applied_by: &str,
) -> Result<(), MigrationError> {
    let mut connection = pool.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(MIGRATION_LOCK_KEY)
        .execute(&mut *connection)
        .await?;
    let result = migrate_connection(&mut connection, baseline, applied_by).await;
    if result.is_ok() {
        sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(MIGRATION_LOCK_KEY)
            .execute(&mut *connection)
            .await?;
    }
    drop(connection);
    result
}

async fn migrate_connection(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Postgres>,
    baseline: &[String],
    applied_by: &str,
) -> Result<(), MigrationError> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS factory_schema_migrations (\
         identity TEXT PRIMARY KEY, sha256 TEXT NOT NULL, \
         applied_at TIMESTAMPTZ NOT NULL DEFAULT now(), applied_by TEXT NOT NULL)",
    )
    .execute(&mut **connection)
    .await?;

    let applied = sqlx::query("SELECT identity, sha256 FROM factory_schema_migrations")
        .fetch_all(&mut **connection)
        .await?
        .into_iter()
        .map(|row| {
            Ok((
                row.try_get::<String, _>("identity")?,
                row.try_get::<String, _>("sha256")?,
            ))
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    for (identity, recorded) in &applied {
        if let Some(migration) = REGISTRY
            .iter()
            .find(|migration| migration.identity == identity)
            && recorded != &migration_hash(migration)
        {
            return Err(MigrationError::Drift(identity.clone()));
        }
    }

    if !baseline.is_empty() {
        for identity in baseline {
            if !REGISTRY
                .iter()
                .any(|migration| migration.identity == identity)
            {
                return Err(MigrationError::UnknownIdentity(identity.clone()));
            }
            if applied.iter().any(|(recorded, _)| recorded == identity) {
                return Err(MigrationError::AlreadyApplied(identity.clone()));
            }
        }
        let mut transaction = connection.begin().await?;
        for identity in baseline {
            let migration = REGISTRY
                .iter()
                .find(|migration| migration.identity == identity)
                .expect("validated registry identity");
            sqlx::query(
                "INSERT INTO factory_schema_migrations (identity, sha256, applied_by) VALUES ($1, $2, $3)",
            )
            .bind(migration.identity)
            .bind(migration_hash(migration))
            .bind(applied_by)
            .execute(&mut *transaction)
            .await?;
        }
        transaction.commit().await?;
        return Ok(());
    }

    for migration in REGISTRY {
        if applied
            .iter()
            .any(|(recorded, _)| recorded == migration.identity)
        {
            continue;
        }
        let mut transaction = connection.begin().await?;
        sqlx::raw_sql(migration.sql)
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "INSERT INTO factory_schema_migrations (identity, sha256, applied_by) VALUES ($1, $2, $3)",
        )
        .bind(migration.identity)
        .bind(migration_hash(migration))
        .bind(applied_by)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
    }
    Ok(())
}

fn migration_hash(migration: &EmbeddedMigration) -> String {
    format!("{:x}", Sha256::digest(migration.sql.as_bytes()))
}

#[cfg(test)]
mod tests {
    use std::{
        str::FromStr,
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::{MigrationError, REGISTRY, migrate, migration_hash};
    use sqlx::{ConnectOptions, PgPool, postgres::PgConnectOptions};

    fn unique_database(label: &str) -> String {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("salsa_migrate_{label}_{}_{}", std::process::id(), suffix)
    }

    fn disposable_options(database: &str) -> PgConnectOptions {
        let url = std::env::var("SALSA_TEST_MIGRATE_DATABASE_URL")
            .expect("explicit disposable migration database URL");
        PgConnectOptions::from_str(&url).unwrap().database(database)
    }

    fn maintenance_options() -> PgConnectOptions {
        let url = std::env::var("SALSA_TEST_ADMIN_DATABASE_URL")
            .expect("explicit disposable maintenance database URL");
        PgConnectOptions::from_str(&url)
            .unwrap()
            .database("postgres")
    }

    async fn create_database(database: &str) {
        let maintenance = PgPool::connect_with(maintenance_options()).await.unwrap();
        sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
            .execute(&maintenance)
            .await
            .unwrap();
        maintenance.close().await;
    }

    async fn drop_database(database: &str) {
        let maintenance = PgPool::connect_with(maintenance_options()).await.unwrap();
        // FORCE: pool shutdown through the local proxy can leave the
        // server-side session lingering briefly after close() returns.
        sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
            .execute(&maintenance)
            .await
            .unwrap();
        maintenance.close().await;
    }

    #[test]
    fn registry_contains_every_workspace_migration() {
        let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let mut migrations = Vec::new();
        for entry in std::fs::read_dir(workspace).unwrap() {
            let path = entry.unwrap().path().join("migrations");
            if !path.is_dir() {
                continue;
            }
            for migration in std::fs::read_dir(path).unwrap() {
                let migration = migration.unwrap();
                if migration
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "sql")
                {
                    migrations.push(format!(
                        "{}/{}",
                        migration
                            .path()
                            .parent()
                            .unwrap()
                            .parent()
                            .unwrap()
                            .file_name()
                            .unwrap()
                            .to_str()
                            .unwrap(),
                        migration.file_name().to_str().unwrap()
                    ));
                }
            }
        }
        migrations.sort();
        let mut registered = REGISTRY
            .iter()
            .map(|migration| migration.identity.to_owned())
            .collect::<Vec<_>>();
        registered.sort();
        assert_eq!(registered, migrations);
    }

    #[test]
    fn migration_hash_is_stable_lowercase_sha256() {
        assert_eq!(migration_hash(&REGISTRY[0]).len(), 64);
        assert!(
            migration_hash(&REGISTRY[0])
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        );
    }

    #[tokio::test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    async fn migration_runner_applies_baselines_and_rejects_drift_atomically() {
        let database = unique_database("runner");
        create_database(&database).await;
        let url = disposable_options(&database).to_url_lossy().to_string();

        migrate(&url, &[], "test:runner").await.unwrap();
        migrate(&url, &[], "test:runner").await.unwrap();
        let pool = PgPool::connect(&url).await.unwrap();
        let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM factory_schema_migrations")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(applied, REGISTRY.len() as i64);
        sqlx::query("UPDATE factory_schema_migrations SET sha256 = 'drift' WHERE identity = $1")
            .bind(REGISTRY[0].identity)
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(
            migrate(&url, &[], "test:runner").await,
            Err(MigrationError::Drift(_))
        ));
        pool.close().await;
        drop_database(&database).await;

        let database = unique_database("baseline");
        create_database(&database).await;
        let url = disposable_options(&database).to_url_lossy().to_string();
        let identity = REGISTRY[0].identity.to_owned();
        migrate(&url, std::slice::from_ref(&identity), "test:baseline")
            .await
            .unwrap();
        let pool = PgPool::connect(&url).await.unwrap();
        assert!(
            !sqlx::query_scalar::<_, bool>("SELECT to_regclass('public.chain_head') IS NOT NULL")
                .fetch_one(&pool)
                .await
                .unwrap()
        );
        assert!(matches!(
            migrate(&url, std::slice::from_ref(&identity), "test:baseline").await,
            Err(MigrationError::AlreadyApplied(_))
        ));
        assert!(matches!(
            migrate(&url, &["unknown/0001.sql".to_owned()], "test:baseline").await,
            Err(MigrationError::UnknownIdentity(_))
        ));
        let second = REGISTRY[1].identity.to_owned();
        assert!(
            migrate(&url, &[second.clone(), second], "test:baseline")
                .await
                .is_err()
        );
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM factory_schema_migrations WHERE identity = $1",
        )
        .bind(REGISTRY[1].identity)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(count, 0);
        pool.close().await;
        drop_database(&database).await;
    }

    #[tokio::test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    async fn migration_path_widens_artifact_provenance_after_applied_0001() {
        // SALSA-2-19 AC2/AC3: with 0001 already applied, running the
        // migrator applies 0002 incrementally and the resulting schema
        // accepts all three provenance labels while rejecting unknown ones.
        let database = unique_database("provenance");
        create_database(&database).await;
        let url = disposable_options(&database).to_url_lossy().to_string();

        // Simulate the live factory state: 0001 applied out-of-band and
        // recorded as a baseline, 0002 not yet present.
        let pool = PgPool::connect(&url).await.unwrap();
        let v0001 = REGISTRY
            .iter()
            .find(|migration| migration.identity == "artifact-store/0001_artifact_store.sql")
            .unwrap();
        sqlx::raw_sql(v0001.sql).execute(&pool).await.unwrap();
        migrate(&url, &[v0001.identity.to_owned()], "test:provenance")
            .await
            .unwrap();
        // The original constraint rejects operator-authored provenance.
        assert!(
            insert_artifact(&pool, "00", "operator-authored")
                .await
                .is_err()
        );

        // Incremental run applies everything not yet recorded, incl. 0002.
        migrate(&url, &[], "test:provenance").await.unwrap();
        let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM factory_schema_migrations")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(applied, REGISTRY.len() as i64);

        insert_artifact(&pool, "01", "factory").await.unwrap();
        insert_artifact(&pool, "02", "imported-post-hoc")
            .await
            .unwrap();
        insert_artifact(&pool, "03", "operator-authored")
            .await
            .unwrap();
        assert!(insert_artifact(&pool, "04", "unknown-label").await.is_err());

        pool.close().await;
        drop_database(&database).await;
    }

    async fn insert_artifact(
        pool: &PgPool,
        suffix: &str,
        provenance: &str,
    ) -> Result<(), sqlx::Error> {
        let digest = format!("sha256:{}{suffix}", "ab".repeat(31));
        sqlx::query(
            "INSERT INTO artifacts (digest, content, size_bytes, media_type, provenance) \
             VALUES ($1, $2, $3, 'text/plain', $4)",
        )
        .bind(digest)
        .bind(b"bytes".as_slice())
        .bind(5_i64)
        .bind(provenance)
        .execute(pool)
        .await
        .map(|_| ())
    }
}
