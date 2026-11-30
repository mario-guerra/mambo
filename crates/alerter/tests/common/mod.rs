//! Shared offline test helpers: a scriptable in-memory channel and
//! per-test scratch directories under Cargo's target tmpdir (never the
//! live filesystem paths and never any database).

// Each integration-test binary includes this module and uses a subset.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use alerter::channel::{AlertChannel, ChannelError, DeliverFuture};
use alerter::config::ChannelKind;
use alerter::event::AlertEvent;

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

/// A channel whose per-delivery outcomes are scripted up front; records
/// every event it accepted. After the script is exhausted it succeeds.
#[derive(Default)]
pub struct FakeChannel {
    pub script: Mutex<Vec<Result<(), String>>>,
    pub delivered: Mutex<Vec<AlertEvent>>,
}

impl FakeChannel {
    pub fn always_ok() -> Self {
        Self::default()
    }

    pub fn scripted(outcomes: Vec<Result<(), String>>) -> Self {
        Self {
            script: Mutex::new(outcomes),
            delivered: Mutex::new(Vec::new()),
        }
    }

    pub fn delivered_events(&self) -> Vec<AlertEvent> {
        self.delivered.lock().unwrap().clone()
    }
}

impl AlertChannel for FakeChannel {
    fn kind(&self) -> ChannelKind {
        ChannelKind::Local
    }

    fn deliver<'a>(&'a self, event: &'a AlertEvent) -> DeliverFuture<'a> {
        Box::pin(async move {
            let outcome = {
                let mut script = self.script.lock().unwrap();
                if script.is_empty() {
                    Ok(())
                } else {
                    script.remove(0)
                }
            };
            match outcome {
                Ok(()) => {
                    self.delivered.lock().unwrap().push(event.clone());
                    Ok(())
                }
                Err(message) => Err(ChannelError(message)),
            }
        })
    }
}
