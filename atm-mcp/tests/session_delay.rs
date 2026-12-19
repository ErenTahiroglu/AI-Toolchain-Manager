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

/// Cancellation while admission is full (MCP: a receiver SHOULD NOT answer a cancelled request): 9 slow requests are each followed by
/// their own cancellation. Ids 1..=8 fill the table, id 9 waits for a slot; every cancel is still READ (the table being full does not
/// hide it) and honored. No cancelled request gets a wire response, a later control request and a reused id are answered once, and the
/// child exits cleanly.
#[test]
fn cancellation_while_admission_is_full_is_honored_without_wire_responses() {
    let mut p = Proc::spawn(&[("ATM_TEST_HANDLER_DELAY_MS", "600")], Consumer::Normal);
    let mut lines: Vec<String> = Vec::new();
    for id in 1..=9 {
        lines.push(get(id));
        lines.push(notification("notifications/cancelled", id));
    }
    p.send(&lines.join("\n"));
    std::thread::sleep(Duration::from_millis(2500)); // every handler has finished; retired internally
    assert_eq!(p.responses().len(), 0, "no wire response for any cancelled request");
    p.send(&get(10));
    p.send(&get(1)); // the id of a cancelled request is free again
    assert!(p.wait_lines(2, Duration::from_secs(10)), "control requests are answered");
    assert_eq!(p.answers_for(10), 1);
    assert_eq!(p.answers_for(1), 1);
    p.close_stdin();
    let (out, parsed, _) = p.finish(OUTER);
    report("cancel while full", &out, "");
    assert!(!out.killed && out.success, "{:?} {}", out.code, out.stderr);
    assert_eq!(parsed.len(), 2, "exactly the two control answers: {parsed:?}");
}

/// A cancelled native read cannot be interrupted (MAY ignore: "cannot be cancelled"): its worker keeps its permit until the read really
/// returns, so resource accounting is not released early. Its answer is suppressed when it retires.
#[test]
fn a_cancelled_native_read_keeps_its_worker_until_it_retires() {
    let mut p = Proc::spawn(&[("ATM_TEST_NATIVE_DELAY_MS", "3000")], Consumer::Normal);
    p.send(&native(1));
    p.send(&notification("notifications/cancelled", 1));
    p.send(&native(2));
    p.send(&notification("notifications/cancelled", 2));
    std::thread::sleep(Duration::from_millis(500));
    p.send(&native(3)); // both permits are still held by the cancelled reads
    assert!(p.wait_lines(1, Duration::from_secs(3)), "no permit: answered at once");
    assert!(is_internal_error(&p.responses()[0]), "{:?}", p.responses());
    assert_eq!(p.answers_for(3), 1);
    std::thread::sleep(Duration::from_millis(3500)); // the cancelled reads have returned; permits are free again
    p.send(&native(4));
    assert!(p.wait_lines(2, Duration::from_secs(10)), "a permit is free after the cancelled reads retired");
    assert_eq!(p.answers_for(4), 1);
    p.close_stdin();
    let (out, parsed, _) = p.finish(OUTER);
    assert!(!out.killed && out.success, "{:?} {}", out.code, out.stderr);
    assert_eq!(
        parsed.iter().filter(|v| v["id"] == serde_json::json!(1) || v["id"] == serde_json::json!(2)).count(),
        0,
        "no answer for cancelled ids"
    );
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
