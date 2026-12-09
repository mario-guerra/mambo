//! Shared DB-gated test helper (MAMBO-3-64): directory-driven
//! application of every `gh/migrations/*.sql` file, in filename order.
//!
//! Prior to this fix, `credential_store.rs` and `publication.rs` each
//! hard-coded `include_str!("../migrations/0001_credential_audit.sql")`
//! and silently never applied `0002_publication_target.sql`, so both
//! credentialed suites failed against the current schema. Reading the
//! migrations directory at test time — rather than naming files one by
//! one — means a future migration added to `gh/migrations/` is applied
//! automatically and this gap cannot reopen.

use sqlx::PgPool;

/// Applies every `*.sql` file under this crate's `migrations/` directory
/// to `migrator`, in filename order, and returns how many files were
/// applied. Asserts more than one file was applied so a regression to a
/// single hard-coded migration (the defect this module fixes) fails
/// loudly instead of silently under-migrating the scratch database.
pub async fn apply_gh_migrations(migrator: &PgPool) -> usize {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/migrations");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("read gh migrations dir {dir}: {err}"))
        .map(|entry| {
            entry
                .unwrap_or_else(|err| panic!("read dir entry in {dir}: {err}"))
                .path()
        })
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("sql"))
        .collect();
    files.sort();
    assert!(
        files.len() > 1,
        "expected more than one gh migration file under {dir}, found {} \
         (MAMBO-3-64 requires directory-driven application of all of them)",
        files.len()
    );
    for path in &files {
        let sql = std::fs::read_to_string(path)
            .unwrap_or_else(|err| panic!("read migration {}: {err}", path.display()));
        sqlx::raw_sql(&sql)
            .execute(migrator)
            .await
            .unwrap_or_else(|err| panic!("apply migration {}: {err}", path.display()));
    }
    files.len()
}
