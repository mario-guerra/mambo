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
        identity: "model-gateway/0003_reservation_rows.sql",
        sql: include_str!("../../model-gateway/migrations/0003_reservation_rows.sql"),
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
        identity: "orchestration/0002_execution_dispatches.sql",
        sql: include_str!("../../orchestration/migrations/0002_execution_dispatches.sql"),
    },
    EmbeddedMigration {
        identity: "orchestration/0003_stage_transcripts.sql",
        sql: include_str!("../../orchestration/migrations/0003_stage_transcripts.sql"),
    },
    EmbeddedMigration {
        identity: "orchestration/0004_planning_operations.sql",
        sql: include_str!("../../orchestration/migrations/0004_planning_operations.sql"),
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
    EmbeddedMigration {
        identity: "intake/0002_declared_ticket_path.sql",
        sql: include_str!("../../intake/migrations/0002_declared_ticket_path.sql"),
    },
    // ADR-0014 §S2: the run-state projection the resume loop scans.
    EmbeddedMigration {
        identity: "run-state/0001_run_state.sql",
        sql: include_str!("../../run-state/migrations/0001_run_state.sql"),
    },
    // Identity strings are frozen history: they key rows already recorded
    // in the live `factory_schema_migrations` table, so they keep the
    // pre-rebrand `salsa-cli/` prefix even though the crate is `mambo-cli`.
    EmbeddedMigration {
        identity: "salsa-cli/0001_operator_actions.sql",
        sql: include_str!("../migrations/0001_operator_actions.sql"),
    },
    EmbeddedMigration {
        identity: "salsa-cli/0002_request_measures.sql",
        sql: include_str!("../migrations/0002_request_measures.sql"),
    },
];

/// One factory-managed table whose owner is not the role `mambo migrate`
/// is connecting as (escalation E3-07).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnershipMismatch {
    schema: String,
    table: String,
    actual_owner: String,
    expected_owner: String,
}

impl OwnershipMismatch {
    /// The exact statement an operator must run to repair the mismatch.
    /// The tool never executes it (reporting only; repair is out of scope).
    fn corrective_sql(&self) -> String {
        format!(
            "ALTER TABLE {}.{} OWNER TO {};",
            quote_identifier(&self.schema),
            quote_identifier(&self.table),
            quote_identifier(&self.expected_owner)
        )
    }
}

/// Double-quotes a PostgreSQL identifier, escaping embedded quotes.
fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

#[derive(Debug)]
pub(crate) enum MigrationError {
    Database(sqlx::Error),
    UnknownIdentity(String),
    AlreadyApplied(String),
    Drift(String),
    OwnershipSkew(Vec<OwnershipMismatch>),
}

impl MigrationError {
    fn ownership_skew(mut mismatches: Vec<OwnershipMismatch>) -> Self {
        mismatches.sort_by(|left, right| {
            (left.schema.as_str(), left.table.as_str())
                .cmp(&(right.schema.as_str(), right.table.as_str()))
        });
        Self::OwnershipSkew(mismatches)
    }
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
            Self::OwnershipSkew(mismatches) => {
                write!(
                    formatter,
                    "ownership preflight refused the run before any DDL; \
                     {} factory-managed table(s) are not owned by the migration role:",
                    mismatches.len()
                )?;
                for mismatch in mismatches {
                    write!(
                        formatter,
                        "\n  {}.{}: owned by \"{}\", expected \"{}\"; corrective: {}",
                        mismatch.schema,
                        mismatch.table,
                        mismatch.actual_owner,
                        mismatch.expected_owner,
                        mismatch.corrective_sql()
                    )?;
                }
                Ok(())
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

/// Table names created by one embedded migration. Every registry statement
/// has the shape `CREATE TABLE <unqualified_lowercase_name> (...)` in the
/// default `public` schema; `IF NOT EXISTS` is tolerated for robustness.
fn created_tables(sql: &str) -> Vec<String> {
    let tokens: Vec<&str> = sql.split_whitespace().collect();
    let mut tables = Vec::new();
    let mut index = 0;
    while index + 1 < tokens.len() {
        if tokens[index].eq_ignore_ascii_case("create")
            && tokens[index + 1].eq_ignore_ascii_case("table")
        {
            let mut name_index = index + 2;
            if tokens
                .get(name_index)
                .is_some_and(|token| token.eq_ignore_ascii_case("if"))
                && tokens
                    .get(name_index + 1)
                    .is_some_and(|token| token.eq_ignore_ascii_case("not"))
                && tokens
                    .get(name_index + 2)
                    .is_some_and(|token| token.eq_ignore_ascii_case("exists"))
            {
                name_index += 3;
            }
            if let Some(raw) = tokens.get(name_index) {
                let name = raw.split('(').next().unwrap_or("").to_ascii_lowercase();
                if !name.is_empty() {
                    tables.push(name);
                }
            }
            index = name_index;
        }
        index += 1;
    }
    tables
}

/// Parallel (identity, table) columns for every table any registry
/// migration creates, for array binding into the preflight query.
fn managed_registry_tables() -> (Vec<String>, Vec<String>) {
    let mut identities = Vec::new();
    let mut tables = Vec::new();
    for migration in REGISTRY {
        for table in created_tables(migration.sql) {
            identities.push(migration.identity.to_owned());
            tables.push(table);
        }
    }
    (identities, tables)
}

/// Single read-only catalog query: of the candidate (identity, table)
/// pairs, keep those whose identity is recorded in
/// `factory_schema_migrations` (factory-managed) and whose table currently
/// exists in `public`, and return the ones not owned by `current_user` —
/// the active migration role on this very connection.
const OWNERSHIP_PREFLIGHT_QUERY: &str = "SELECT DISTINCT n.nspname AS schema_name, c.relname AS table_name, \
     pg_get_userbyid(c.relowner) AS actual_owner, current_user AS expected_owner \
     FROM unnest($1::text[], $2::text[]) AS m(identity, table_name) \
     JOIN factory_schema_migrations f ON f.identity = m.identity \
     JOIN pg_catalog.pg_class c ON c.relname = m.table_name AND c.relkind = 'r' \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace AND n.nspname = 'public' \
     WHERE pg_get_userbyid(c.relowner) <> current_user \
     ORDER BY schema_name, table_name";

/// Read-only ownership preflight (E3-07). Runs on the same physical
/// connection as all migration DDL, before any DDL — including the
/// `factory_schema_migrations` setup statement. Issues no ownership or
/// privilege mutation; on mismatch it reports every mis-owned table with
/// the exact corrective statement and fails closed.
async fn assert_managed_table_ownership(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Postgres>,
) -> Result<(), MigrationError> {
    let (identities, tables) = managed_registry_tables();
    let rows = match sqlx::query(OWNERSHIP_PREFLIGHT_QUERY)
        .bind(identities)
        .bind(tables)
        .fetch_all(&mut **connection)
        .await
    {
        Ok(rows) => rows,
        // 42P01 (undefined_table): factory_schema_migrations has never been
        // created, so the database has no factory-managed tables yet.
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => {
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    let mismatches = rows
        .into_iter()
        .map(|row| {
            Ok(OwnershipMismatch {
                schema: row.try_get("schema_name")?,
                table: row.try_get("table_name")?,
                actual_owner: row.try_get("actual_owner")?,
                expected_owner: row.try_get("expected_owner")?,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    if mismatches.is_empty() {
        Ok(())
    } else {
        Err(MigrationError::ownership_skew(mismatches))
    }
}

async fn migrate_connection(
    connection: &mut sqlx::pool::PoolConnection<sqlx::Postgres>,
    baseline: &[String],
    applied_by: &str,
) -> Result<(), MigrationError> {
    assert_managed_table_ownership(connection).await?;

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

    use super::{
        MigrationError, OwnershipMismatch, REGISTRY, created_tables, migrate, migration_hash,
        quote_identifier,
    };
    use sqlx::{ConnectOptions, PgPool, postgres::PgConnectOptions};

    fn unique_database(label: &str) -> String {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("mambo_migrate_{label}_{}_{}", std::process::id(), suffix)
    }

    fn disposable_options(database: &str) -> PgConnectOptions {
        let url = std::env::var("MAMBO_TEST_MIGRATE_DATABASE_URL")
            .expect("explicit disposable migration database URL");
        PgConnectOptions::from_str(&url).unwrap().database(database)
    }

    fn admin_options(database: &str) -> PgConnectOptions {
        let url = std::env::var("MAMBO_TEST_ADMIN_DATABASE_URL")
            .expect("explicit disposable maintenance database URL");
        PgConnectOptions::from_str(&url).unwrap().database(database)
    }

    fn maintenance_options() -> PgConnectOptions {
        admin_options("postgres")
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
                    let crate_dir = migration
                        .path()
                        .parent()
                        .unwrap()
                        .parent()
                        .unwrap()
                        .file_name()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned();
                    // Registry identities are frozen history: the rows in
                    // the live `factory_schema_migrations` table were
                    // recorded under the pre-rebrand `salsa-cli/` prefix,
                    // so the renamed `mambo-cli` crate keeps that identity.
                    let identity_dir = if crate_dir == "mambo-cli" {
                        "salsa-cli".to_owned()
                    } else {
                        crate_dir
                    };
                    migrations.push(format!(
                        "{}/{}",
                        identity_dir,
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
    fn created_tables_derives_managed_set_from_registry_sql() {
        let find = |identity: &str| {
            REGISTRY
                .iter()
                .find(|migration| migration.identity == identity)
                .unwrap()
        };
        assert_eq!(
            created_tables(find("artifact-store/0001_artifact_store.sql").sql),
            ["artifacts"]
        );
        assert_eq!(
            created_tables(find("gh/0001_credential_audit.sql").sql),
            [
                "credential_mints",
                "credential_revocation_outcomes",
                "publication_records",
                "credential_dispositions"
            ]
        );
        // ALTER-only migrations manage no new tables.
        assert!(created_tables(find("gh/0002_publication_target.sql").sql).is_empty());
        assert!(created_tables(find("artifact-store/0002_operator_provenance.sql").sql).is_empty());
        // IF NOT EXISTS and case variants are tolerated.
        assert_eq!(
            created_tables("create table if not exists Widgets (id int);"),
            ["widgets"]
        );
        // Every derived name across the registry is a plain lowercase identifier.
        for migration in REGISTRY {
            for table in created_tables(migration.sql) {
                assert!(
                    table
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
                    "unexpected derived table name {table:?} in {}",
                    migration.identity
                );
            }
        }
    }

    #[test]
    fn quote_identifier_escapes_embedded_quotes() {
        assert_eq!(quote_identifier("factory_migrate"), "\"factory_migrate\"");
        assert_eq!(quote_identifier("odd\"role"), "\"odd\"\"role\"");
    }

    #[test]
    fn ownership_skew_aggregates_orders_and_renders_corrective_sql() {
        let mismatch = |table: &str, owner: &str| OwnershipMismatch {
            schema: "public".to_owned(),
            table: table.to_owned(),
            actual_owner: owner.to_owned(),
            expected_owner: "factory_migrate".to_owned(),
        };
        let error = MigrationError::ownership_skew(vec![
            mismatch("publication_records", "postgres"),
            mismatch("credential_mints", "postgres"),
        ]);
        let rendered = error.to_string();
        assert!(rendered.contains("2 factory-managed table(s)"));
        let first = rendered.find("public.credential_mints").unwrap();
        let second = rendered.find("public.publication_records").unwrap();
        assert!(
            first < second,
            "mismatches must be deterministically ordered"
        );
        assert!(
            rendered.contains(
                "ALTER TABLE \"public\".\"credential_mints\" OWNER TO \"factory_migrate\";"
            )
        );
        assert!(rendered.contains(
            "ALTER TABLE \"public\".\"publication_records\" OWNER TO \"factory_migrate\";"
        ));
        assert!(rendered.contains("owned by \"postgres\""));
        assert!(rendered.contains("expected \"factory_migrate\""));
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
    async fn migration_refuses_on_managed_table_ownership_skew() {
        // E3-07: a managed table created with admin (superuser) credentials
        // is owned by the wrong role; `mambo migrate` must refuse before any
        // pending DDL, name the table, and emit the exact correction.
        let database = unique_database("ownership");
        create_database(&database).await;
        let url = disposable_options(&database).to_url_lossy().to_string();

        let admin = PgPool::connect_with(admin_options(&database))
            .await
            .unwrap();
        let admin_role: String = sqlx::query_scalar("SELECT current_user")
            .fetch_one(&admin)
            .await
            .unwrap();
        let migrator = PgPool::connect(&url).await.unwrap();
        let migrate_role: String = sqlx::query_scalar("SELECT current_user")
            .fetch_one(&migrator)
            .await
            .unwrap();
        assert_ne!(
            admin_role, migrate_role,
            "harness must provide distinct admin and migrate roles"
        );

        // Recreate the live defect: the table applied out-of-band with admin
        // credentials, then recorded as a baseline through the normal entry
        // point (which inserts ledger rows but runs no migration DDL).
        let v0001 = REGISTRY
            .iter()
            .find(|migration| migration.identity == "artifact-store/0001_artifact_store.sql")
            .unwrap();
        sqlx::raw_sql(v0001.sql).execute(&admin).await.unwrap();
        migrate(&url, &[v0001.identity.to_owned()], "test:ownership")
            .await
            .unwrap();

        // Incremental run has nine pending migrations and one mis-owned
        // managed table: refusal, before any pending DDL.
        let error = migrate(&url, &[], "test:ownership").await.unwrap_err();
        let MigrationError::OwnershipSkew(mismatches) = &error else {
            panic!("expected ownership skew, got: {error}");
        };
        assert_eq!(mismatches.len(), 1);
        assert_eq!(mismatches[0].schema, "public");
        assert_eq!(mismatches[0].table, "artifacts");
        assert_eq!(mismatches[0].actual_owner, admin_role);
        assert_eq!(mismatches[0].expected_owner, migrate_role);
        let corrective =
            format!("ALTER TABLE \"public\".\"artifacts\" OWNER TO \"{migrate_role}\";");
        let rendered = error.to_string();
        assert!(
            rendered.contains(&corrective),
            "missing correction: {rendered}"
        );
        assert!(rendered.contains(&format!("owned by \"{admin_role}\"")));

        // No pending DDL took effect (evidence/0001 is the first pending
        // migration) and the migration history was not mutated.
        assert!(
            sqlx::query_scalar::<_, bool>("SELECT to_regclass('public.chain_head') IS NULL")
                .fetch_one(&migrator)
                .await
                .unwrap()
        );
        let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM factory_schema_migrations")
            .fetch_one(&migrator)
            .await
            .unwrap();
        assert_eq!(recorded, 1);

        // The reported statement is the exact repair: applying it restores
        // the clean path and the same entry point applies all pending work.
        sqlx::raw_sql(&corrective).execute(&admin).await.unwrap();
        migrate(&url, &[], "test:ownership").await.unwrap();
        let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM factory_schema_migrations")
            .fetch_one(&migrator)
            .await
            .unwrap();
        assert_eq!(recorded, REGISTRY.len() as i64);
        assert!(
            sqlx::query_scalar::<_, bool>("SELECT to_regclass('public.chain_head') IS NOT NULL")
                .fetch_one(&migrator)
                .await
                .unwrap()
        );

        admin.close().await;
        migrator.close().await;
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
