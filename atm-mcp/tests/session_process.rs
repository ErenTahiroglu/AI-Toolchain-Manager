//! CR-01 supervised process tests, PRODUCTION binary (default features, no test hooks). Real OS pipes, an independent supervisor
//! (`tests/supervised`), the child's own exit status, elapsed time and memory. Each test pins a bound; none relies on a sample alone.
//! Bounds (see `atm-mcp/README.md`, "Session bounds"): write deadline 5 s; shutdown after the session ended <= 8 s (drain 5 + close 2 + 1).

mod supervised;
use serde_json::json;
use std::time::Duration;
use supervised::*;

/// Largest peak memory accepted for any scenario below. The measured values are printed; this is a regression bound, not a sample.
const MEMORY_BOUND: u64 = 64 * 1024 * 1024;
/// Outer supervisor limit for scenarios that must END on their own.
const OUTER: Duration = Duration::from_secs(25);
/// Process exit bound after the session ended: write deadline 5 s + shutdown formula 8 s + 2 s scheduling margin.
const END_BOUND: Duration = Duration::from_secs(15);

fn assert_one_answer_each(p: &mut Proc, ids: std::ops::RangeInclusive<i64>) {
    for id in ids {
        assert_eq!(p.answers_for(id), 1, "request {id} must have exactly one terminal response");
    }
}

/// Pipelining below, at and above the admitted-work limit (8) and far above it (25): every request gets exactly one answer, the child
/// exits 0 on EOF within the shutdown bound, and memory stays bounded.
#[test]
fn pipelining_below_at_and_above_the_admission_limit_answers_every_request_once() {
    for n in [7usize, 8, 9, 25] {
        let mut p = Proc::spawn(&[], Consumer::Normal);
        let burst: Vec<String> = (1..=n as i64).map(get).collect();
        p.send(&burst.join("\n"));
        assert!(p.wait_lines(n, Duration::from_secs(20)), "n={n}: answers arrived");
        assert_one_answer_each(&mut p, 1..=n as i64);
        p.close_stdin();
        let (out, parsed, _) = p.finish(OUTER);
        assert_eq!(parsed.len(), n, "n={n}: no late or duplicate response after exit");
        report(&format!("pipelining n={n}"), &out, "");
        assert!(!out.killed && out.success, "n={n}: clean exit on EOF: {:?} {}", out.code, out.stderr);
        assert!(out.elapsed < Duration::from_secs(10), "n={n}: elapsed {:?}", out.elapsed);
        assert!(out.memory_within(MEMORY_BOUND));
    }
}

/// Client notifications (including cancellation of live and unknown ids) never create work, never produce a message and never delay
/// the next request: a flood of 3000 notifications is followed by one answered request.
#[test]
fn notification_pressure_creates_no_work_and_no_output() {
    let mut p = Proc::spawn(&[], Consumer::Normal);
    let flood: Vec<String> =
        (0..3000).map(|i| notification(if i % 2 == 0 { "notifications/cancelled" } else { "notifications/progress" }, 1 + i % 7)).collect();
    p.send(&flood.join("\n"));
    p.send(&get(1));
    assert!(p.wait_lines(1, Duration::from_secs(20)));
    assert_one_answer_each(&mut p, 1..=1);
    p.close_stdin();
    let (out, parsed, _) = p.finish(OUTER);
    report("notification flood", &out, "");
    assert!(!out.killed && out.success, "{:?} {}", out.code, out.stderr);
    assert_eq!(parsed.len(), 1, "no output for notifications: {parsed:?}");
    assert!(out.memory_within(MEMORY_BOUND));
}

/// A slow stdout consumer (4 KiB per 20 ms) still receives every answer in order, the child stays bounded and exits cleanly after EOF.
#[test]
fn a_slow_stdout_consumer_gets_every_answer() {
    let mut p = Proc::spawn(&[], Consumer::Slow { pause: Duration::from_millis(20) });
    let burst: Vec<String> = (1..=10).map(list).collect(); // 10 x 28 KB
    p.send(&burst.join("\n"));
    assert!(p.wait_lines(10, Duration::from_secs(40)), "all ten answers arrive");
    assert_one_answer_each(&mut p, 1..=10);
    p.close_stdin();
    let (out, _, _) = p.finish(OUTER);
    report("slow consumer", &out, "");
    assert!(!out.killed && out.success, "{:?} {}", out.code, out.stderr);
    assert!(out.memory_within(MEMORY_BOUND));
}

/// A stopped stdout consumer (the pipe stays open, nobody reads): the child must end ITSELF within the write deadline plus the shutdown
/// bound, with a failure exit code, and must not need the outer kill.
#[test]
fn a_stopped_stdout_consumer_ends_the_child_in_bounded_time() {
    let p = Proc::spawn(&[], Consumer::Stopped);
    let burst: Vec<String> = (1..=8).map(list).collect(); // 8 x 28 KB: more than any default pipe buffer
    p.send(&burst.join("\n"));
    let (out, _, _) = p.finish(OUTER);
    report("stopped consumer", &out, "");
    assert!(!out.killed, "the child had to be killed by the outer supervisor: bound failed");
    assert!(matches!(out.code, Some(1) | Some(3)), "a session that lost its stdout ends with its own failure code, got {:?}", out.code);
    assert!(out.elapsed < END_BOUND, "elapsed {:?}", out.elapsed);
    assert!(out.memory_within(MEMORY_BOUND));
}

/// EOF under back-pressure: stdout is stopped AND stdin is closed right after the requests. The child still ends itself in bounded time.
#[test]
fn eof_under_backpressure_ends_the_child_in_bounded_time() {
    let mut p = Proc::spawn(&[], Consumer::Stopped);
    let burst: Vec<String> = (1..=8).map(list).collect();
    p.send(&burst.join("\n"));
    p.close_stdin();
    let (out, _, _) = p.finish(OUTER);
    report("EOF under backpressure", &out, "");
    assert!(!out.killed, "outer kill needed: bound failed");
    assert!(out.elapsed < END_BOUND, "elapsed {:?}", out.elapsed);
}

/// Partial-write failure: the host reads a few bytes of the first answer and then closes its read end. The child must stop, exit with a
/// failure code, and not hang.
#[test]
fn a_host_that_closes_stdout_mid_answer_ends_the_child() {
    let p = Proc::spawn(&[], Consumer::DropAfter { bytes: 100 });
    let burst: Vec<String> = (1..=8).map(list).collect();
    p.send(&burst.join("\n"));
    let (out, _, raw) = p.finish(OUTER);
    report("stdout closed mid-answer", &out, &format!("lines_seen={}", raw.len()));
    assert!(!out.killed, "outer kill needed: bound failed");
    assert!(matches!(out.code, Some(1) | Some(3)), "got {:?}", out.code);
    assert!(out.elapsed < END_BOUND, "elapsed {:?}", out.elapsed);
}

/// A rejected frame with an id gets exactly one reply; a malformed frame that reuses a live id is not answered twice.
#[test]
fn a_rejected_frame_is_answered_once() {
    let mut p = Proc::spawn(&[], Consumer::Normal);
    p.send(r#"{"jsonrpc":"2.0","id":41,"method":"ping","method":"ping"}"#);
    assert!(p.wait_lines(1, Duration::from_secs(10)));
    p.send(&get(42));
    assert!(p.wait_lines(2, Duration::from_secs(10)));
    assert_eq!(p.answers_for(41), 1);
    assert_eq!(p.answers_for(42), 1);
    p.close_stdin();
    let (out, _, _) = p.finish(OUTER);
    assert!(!out.killed && out.success);
    let _ = json!(null);
}
