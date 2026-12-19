//! CR-01 supervised process tests that need staged slowness. They run the real child BUILT WITH the feature `supervised-tests`
//! (`required-features` on this target; not `#[ignore]`). The `ATM_TEST_*` variables are read only by `src/test_hooks.rs`.

mod supervised;
use serde_json::Value;
use std::time::Duration;
use supervised::*;

const OUTER: Duration = Duration::from_secs(40);

fn is_internal_error(v: &Value) -> bool {
    v.pointer("/result/isError") == Some(&Value::Bool(true))
        && v.pointer("/result/structuredContent/error/code") == Some(&Value::String("ATM_INTERNAL".into()))
}

/// Duplicate ACTIVE ids: the second request with a live id is dropped and the first keeps exactly one answer. The id is usable again
/// after its answer.
#[test]
fn a_duplicate_active_id_gets_one_answer_and_the_id_is_reusable_afterwards() {
    let mut p = Proc::spawn(&[("ATM_TEST_HANDLER_DELAY_MS", "800")], Consumer::Normal);
    p.send(&get(1));
    std::thread::sleep(Duration::from_millis(200));
    p.send(&get(1)); // id 1 is still active (handler sleeps 800 ms)
    assert!(p.wait_lines(1, Duration::from_secs(10)));
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(p.answers_for(1), 1, "exactly one terminal response for the duplicated active id");
    p.send(&get(1)); // free again
    assert!(p.wait_lines(2, Duration::from_secs(10)));
    assert_eq!(p.answers_for(1), 2);
    p.close_stdin();
    let (out, parsed, _) = p.finish(OUTER);
    assert_eq!(parsed.iter().filter(|v| v["id"] == serde_json::json!(1)).count(), 2, "one answer per admitted request, none late");
    report("duplicate active id", &out, "");
    assert!(!out.killed && out.success, "{:?} {}", out.code, out.stderr);
}

/// Cancellation while admission is full: 8 slow requests fill the table, a 9th waits unread, cancellations for live ids arrive. Every
/// request (including the cancelled ones and the 9th) gets exactly one answer, and the child exits cleanly. A cancelled request is
/// DELIBERATELY still answered (see guard.rs, point 7).
#[test]
fn cancellation_while_admission_is_full_never_loses_or_doubles_an_answer() {
    let mut p = Proc::spawn(&[("ATM_TEST_HANDLER_DELAY_MS", "600")], Consumer::Normal);
    // Each cancel follows its own request at once, while that request's handler still sleeps (ids 1..=7 are read before the table is full).
    let mut lines: Vec<String> = Vec::new();
    for id in 1..=9 {
        lines.push(get(id));
        lines.push(notification("notifications/cancelled", id));
    }
    p.send(&lines.join("\n"));
    assert!(p.wait_lines(9, Duration::from_secs(20)), "all nine answers");
    for id in 1..=9 {
        assert_eq!(p.answers_for(id), 1, "id {id}");
    }
    p.close_stdin();
    let (out, parsed, _) = p.finish(OUTER);
    report("cancel while full", &out, "");
    assert!(!out.killed && out.success);
    assert_eq!(parsed.len(), 9);
}

/// Native acquisition delay while another request is active: a stuck native read must not stop catalog answers, and it is answered
/// `ATM_INTERNAL` at the native request deadline (10 s), not left open. The native worker keeps its permit meanwhile.
#[test]
fn a_stuck_native_read_does_not_block_catalog_answers_and_is_answered_at_its_deadline() {
    let mut p = Proc::spawn(&[("ATM_TEST_NATIVE_DELAY_MS", "15000")], Consumer::Normal);
    let sent_at = std::time::Instant::now();
    p.send(&native(1));
    std::thread::sleep(Duration::from_millis(300));
    p.send(&get(2));
    assert!(p.wait_lines(1, Duration::from_secs(5)), "catalog request answered while the native read is stuck");
    assert_eq!(p.answers_for(2), 1);
    assert_eq!(p.answers_for(1), 0, "the native request is still open");
    assert!(p.wait_lines(2, Duration::from_secs(20)), "the native request is answered at its deadline");
    let r = p.responses();
    let native_answer = r.iter().find(|v| v["id"] == serde_json::json!(1)).expect("answer for 1");
    assert!(is_internal_error(native_answer), "{native_answer}");
    let waited = p.got.last().map(|(t, _)| t.duration_since(sent_at)).unwrap();
    assert!(waited >= Duration::from_secs(9) && waited < Duration::from_secs(14), "answered after {waited:?}");
    p.close_stdin();
    let (out, _, _) = p.finish(OUTER);
    report("stuck native read", &out, "");
    // EOF with a worker still sleeping: the process must still end within the shutdown bound.
    assert!(!out.killed, "outer kill needed: shutdown bound failed");
    assert!(out.elapsed < Duration::from_secs(10 + 10), "elapsed {:?}", out.elapsed);
}

/// Bounded worker creation: 6 concurrent native requests with 2 permits. Exactly 2 are served (after the delay), the other 4 are
/// answered `ATM_INTERNAL` at once. No more than 2 native workers ever run.
#[test]
fn native_workers_are_bounded_by_the_permit_count() {
    let mut p = Proc::spawn(&[("ATM_TEST_NATIVE_DELAY_MS", "5000")], Consumer::Normal);
    let burst: Vec<String> = (1..=6).map(native).collect();
    p.send(&burst.join("\n"));
    assert!(p.wait_lines(4, Duration::from_secs(5)), "the four refused requests are answered at once");
    assert!(p.responses().iter().all(is_internal_error));
    assert!(p.wait_lines(6, Duration::from_secs(15)), "the two permitted reads finish");
    let served = p.responses().iter().filter(|v| !is_internal_error(v)).count();
    assert_eq!(served, 2, "exactly NATIVE_PERMITS requests were served");
    p.close_stdin();
    let (out, _, _) = p.finish(OUTER);
    assert!(!out.killed && out.success, "{:?} {}", out.code, out.stderr);
}

/// Watchdog: a native worker that passes its deadline ends the PROCESS (exit code 3) although the runtime and stdin are alive.
#[test]
fn a_worker_that_passes_its_deadline_ends_the_process() {
    let p = Proc::spawn(&[("ATM_TEST_NATIVE_DELAY_MS", "60000"), ("ATM_TEST_WORKER_DEADLINE_MS", "1500")], Consumer::Normal);
    p.send(&native(1));
    let (out, _, _) = p.finish(OUTER);
    report("worker deadline", &out, "");
    assert!(!out.killed, "the watchdog, not the outer supervisor, must end the child");
    assert_eq!(out.code, Some(3), "{:?} {}", out.code, out.stderr);
    assert!(out.elapsed < Duration::from_secs(6), "elapsed {:?}", out.elapsed);
    assert_eq!(out.stderr.trim(), "atm-mcp: session bound passed");
}
