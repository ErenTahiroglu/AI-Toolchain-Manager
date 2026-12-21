//! CR-01 test hooks. This module exists ONLY with the Cargo feature `supervised-tests` (never default). The supervised process tests set
//! the `ATM_TEST_*` variables to stage a slow handler, a stuck native read and short watchdog bounds in the real child process.
//! `tests/source_scan.rs` pins that this is the only file that names `ATM_TEST_` or reads the environment, and CI checks that a default
//! release build contains none of these names.

use crate::supervisor::Bounds;
use std::time::Duration;

fn ms(name: &str) -> Option<Duration> {
    std::env::var(name).ok()?.parse::<u64>().ok().map(Duration::from_millis)
}

/// Delay of EVERY tool call (async sleep; fills the admission table).
pub fn handler_delay() -> Option<Duration> {
    ms("ATM_TEST_HANDLER_DELAY_MS")
}

/// Delay inside the native read worker (a blocking sleep: stands in for a stuck file acquisition).
pub fn native_delay() -> Option<Duration> {
    ms("ATM_TEST_NATIVE_DELAY_MS")
}

/// R2-02: makes the start of the watchdog fail, so the process must refuse to serve.
pub fn watchdog_start_fails() -> bool {
    std::env::var("ATM_TEST_WATCHDOG_FAIL").is_ok_and(|v| v == "1")
}

/// S5: makes the start of the writer thread fail, so the process must refuse to serve.
pub fn writer_start_fails() -> bool {
    std::env::var("ATM_TEST_WRITER_FAIL").is_ok_and(|v| v == "1")
}

pub fn bounds(mut b: Bounds) -> Bounds {
    if let Some(d) = ms("ATM_TEST_WORKER_DEADLINE_MS") {
        b.worker_deadline = d;
    }
    if let Some(d) = ms("ATM_TEST_ADMISSION_DEADLINE_MS") {
        b.admission_deadline = d;
    }
    b
}
