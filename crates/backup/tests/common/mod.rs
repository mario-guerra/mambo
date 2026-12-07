//! Shared offline test helpers: per-test scratch directories under
//! Cargo's target tmpdir (never the live filesystem paths and never any
//! database).

// Each integration-test binary includes this module and uses a subset.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use backup::config::{Config, ENV_ADMIN_DATABASE_URL};

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A unique, auto-created scratch directory for one test.
pub fn scratch_dir(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "{tag}-{}-{}",
        std::process::id(),
        SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

/// A validated config over `dir` with `extra` env overlays.
pub fn test_config(admin_url: &str, dir: &Path, extra: &[(&str, &str)]) -> Config {
    let mut vars = HashMap::from([
        (ENV_ADMIN_DATABASE_URL.to_owned(), admin_url.to_owned()),
        (
            "MAMBO_BACKUP_DIR".to_owned(),
            dir.to_string_lossy().into_owned(),
        ),
    ]);
    for (key, value) in extra {
        vars.insert((*key).to_owned(), (*value).to_owned());
    }
    Config::from_vars(&vars).expect("valid test config")
}
