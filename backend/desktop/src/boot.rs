//! Boot timing: the first time each startup stage is reached, logged in
//! milliseconds since `main`. Run with `RUST_LOG=info` to see it.

use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
static SEEN: Mutex<BTreeSet<&str>> = Mutex::new(BTreeSet::new());

pub fn start() {
    START.get_or_init(Instant::now);
}

pub fn mark(stage: &'static str) {
    let Some(start) = START.get() else { return };
    if SEEN.lock().unwrap_or_else(|e| e.into_inner()).insert(stage) {
        log::info!(
            "boot {stage} {:.1}ms",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
}
