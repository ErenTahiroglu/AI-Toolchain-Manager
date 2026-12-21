//! CR-01: tests of the independent supervisor itself. A kill REQUEST is not proof that the child ended, so the supervisor must record
//! what it actually observed: the child exited on its own, the child was killed AND seen gone, or the kill could not be confirmed.
#[path = "supervised/mod.rs"]
mod supervised;

use std::time::{Duration, Instant};
use supervised::{confirm_exit, Consumer, Proc, Termination};

/// CONTRACT: `confirm_exit` returns true as soon as the child is seen gone.
#[test]
fn confirm_exit_returns_true_when_the_child_is_seen_gone() {
    let mut calls = 0;
    let seen = confirm_exit(
        || {
            calls += 1;
            calls >= 3
        },
        Duration::from_secs(5),
        Duration::from_millis(5),
    );
    assert!(seen);
    assert_eq!(calls, 3);
}

/// CONTRACT: when the child is never seen gone, `confirm_exit` returns false at the limit; it never waits longer.
#[test]
fn confirm_exit_gives_up_at_its_limit_and_says_so() {
    let start = Instant::now();
    let seen = confirm_exit(|| false, Duration::from_millis(150), Duration::from_millis(10));
    assert!(!seen, "an unconfirmed kill must not be reported as gone");
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(150) && took < Duration::from_secs(3), "{took:?}");
}

/// CONTRACT: the three observable endings are distinct, and only a seen exit counts as ended.
#[test]
fn termination_distinguishes_exit_confirmed_kill_and_unconfirmed_kill() {
    assert_eq!(Termination::from_observation(false, true), Termination::Exited);
    assert_eq!(Termination::from_observation(true, true), Termination::KilledConfirmed);
    assert_eq!(Termination::from_observation(true, false), Termination::KillUnconfirmed);
    assert!(Termination::Exited.ended() && Termination::KilledConfirmed.ended());
    assert!(!Termination::KillUnconfirmed.ended());
}

/// CONTRACT: a child that ends by itself is recorded as `Exited` with its real exit code, and is not marked killed.
#[test]
fn a_child_that_ends_by_itself_is_recorded_as_exited() {
    let mut p = Proc::spawn(&[], Consumer::Normal);
    p.close_stdin();
    let (out, _parsed, _raw) = p.finish(Duration::from_secs(20));
    assert_eq!(out.termination, Termination::Exited);
    assert!(!out.killed && out.success, "{:?} {}", out.code, out.stderr);
    assert_eq!(out.code, Some(0));
}

/// CONTRACT: a child that outlives the outer limit is killed, and the supervisor records that it SAW it gone; the outcome is never a pass.
#[test]
fn a_child_that_outlives_the_limit_is_recorded_as_killed_and_confirmed_gone() {
    let p = Proc::spawn(&[], Consumer::Normal); // stdin stays open: the child waits for input
    let (out, _parsed, _raw) = p.finish(Duration::from_millis(300));
    assert_eq!(out.termination, Termination::KilledConfirmed);
    assert!(out.killed && !out.success);
    assert!(out.elapsed >= Duration::from_millis(300) && out.elapsed < Duration::from_secs(10), "{:?}", out.elapsed);
}
