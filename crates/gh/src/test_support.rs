//! Test-only synchronization for subprocess fixtures shared by unit tests.

use std::sync::Mutex;

pub(crate) static SUBPROCESS_MUTEX: Mutex<()> = Mutex::new(());
