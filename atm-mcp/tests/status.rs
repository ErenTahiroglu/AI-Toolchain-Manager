//! RT-07: `atm_proposal_status_v1` and the status record validator. Pinned record bytes (`fixtures/proposal-status/`) are the exact
//! bytes the desktop builder produces (`src-tauri` test `rt07_status_bytes_equal_the_pinned_fixtures`). Success, failure, mismatch,
//! missing and corrupt records; every reader failure; the clock.
#![cfg(feature = "synthetic-e2e")]

use atm_mcp::snapshot_reader::{ReadFailure, READ_FAILURES};
use atm_mcp::status::{evaluate_status, Reason, MAX_AGE_SECONDS, REASONS};
use atm_mcp::tools;
use serde_json::{json, Map, Value};

const COMPLETED: &str = include_str!("fixtures/proposal-status/completed.json");
const REFUSED: &str = include_str!("fixtures/proposal-status/refused.json");
const FAILED: &str = include_str!("fixtures/proposal-status/failed.json");
/// 2026-12-08T20:00:00Z
const RECORDED: i64 = 1_796_760_000;
const NOW: i64 = RECORDED + 60;

fn asked() -> String {
    "a".repeat(64)
}

fn args(digest: &str) -> Map<String, Value> {
    json!({"proposalDigest": digest}).as_object().unwrap().clone()
}

fn answer(bytes: Result<Vec<u8>, ReadFailure>, now: Option<i64>) -> Value {
    tools::proposal_status(&args(&asked()), move || bytes, now).unwrap()
}

fn not_assessed(v: &Value, reason: &str) {
    assert_eq!(v["statusState"], "NOT_ASSESSED", "{v}");
    assert_eq!(v["reason"], reason, "{v}");
    assert!(v["observation"].is_null());
    assert_eq!(v["layers"]["machineObservation"], "NOT_OBSERVED");
    assert_eq!(v["binding"]["proposalDigest"], asked());
    assert_eq!(v["limitations"], json!(tools::STATUS_LIMITATIONS));
}

fn edited(base: &str, f: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut v: Value = serde_json::from_str(base).unwrap();
    f(&mut v);
    serde_json::to_vec(&v).unwrap()
}

#[test]
fn rt07_the_fixture_time_is_the_constant() {
    let v: Value = serde_json::from_str(COMPLETED).unwrap();
    assert_eq!(v["recordedAt"], "2026-12-08T20:00:00Z");
    assert!(evaluate_status(Some(COMPLETED.as_bytes()), &asked(), RECORDED, None, None).is_ok(), "RECORDED is the fixture time");
    assert_eq!(evaluate_status(Some(COMPLETED.as_bytes()), &asked(), RECORDED - 1, None, None), Err(Reason::Future));
}

#[test]
fn rt07_a_completed_record_is_reported_with_its_closed_fields_only() {
    let v = answer(Ok(COMPLETED.as_bytes().to_vec()), Some(NOW));
    assert_eq!(v["statusState"], "DESKTOP_REPORTED", "{v}");
    assert!(v["reason"].is_null());
    let o = &v["observation"];
    assert_eq!(o["source"], "DESKTOP_REPORTED_UNATTESTED");
    assert_eq!(o["ageSeconds"], 60);
    assert_eq!(o["proposal"]["proposalDigest"], asked());
    assert_eq!(o["plan"]["planReference"], "b".repeat(64));
    assert_eq!(o["result"]["operationId"], "0123456789abcdef".repeat(2));
    assert_eq!(o["result"]["outcome"], "COMPLETED");
    assert_eq!(o["result"]["receiptDigest"], "0123456789abcdef".repeat(4));
    assert_eq!(v["layers"]["machineObservation"], "DESKTOP_REPORTED_UNATTESTED");
    assert_eq!(v["layers"]["humanDecision"], "NOT_RECORDED", "a status record is never a human decision");
    let original: Value = serde_json::from_str(COMPLETED).unwrap();
    for part in ["proposal", "plan", "result"] {
        assert_eq!(o[part], original[part], "{part} is copied unchanged");
    }
    assert!(serde_json::to_vec(&v).unwrap().len() <= tools::CAP_PROPOSAL_STATUS);
}

#[test]
fn rt07_failed_and_refused_records_are_reported_as_what_they_are() {
    let r = answer(Ok(REFUSED.as_bytes().to_vec()), Some(NOW));
    assert_eq!(r["observation"]["result"]["outcome"], "REFUSED");
    assert_eq!(r["observation"]["result"]["code"], "preview_stale");
    assert!(r["observation"]["result"]["receiptDigest"].is_null());
    let f = answer(Ok(FAILED.as_bytes().to_vec()), Some(NOW));
    assert_eq!(f["observation"]["result"]["outcome"], "FAILED");
    assert_eq!(f["observation"]["result"]["auditRecorded"], false);
    assert_eq!(f["observation"]["result"]["rollbackStatus"], "restored");
    assert_eq!(f["observation"]["result"]["code"], "fs_io");
    assert_eq!(f["observation"]["proposal"]["operation"], "REMOVE");
}

#[test]
fn rt07_another_selector_is_a_mismatch_and_never_shows_the_record() {
    let other = "9".repeat(64);
    let v = tools::proposal_status(&args(&other), || Ok(COMPLETED.as_bytes().to_vec()), Some(NOW)).unwrap();
    assert_eq!(v["statusState"], "NOT_ASSESSED");
    assert_eq!(v["reason"], "STATUS_PROPOSAL_MISMATCH");
    assert!(v["observation"].is_null(), "nothing of another proposal's record is shown");
    assert_eq!(v["binding"]["proposalDigest"], other);
}

#[test]
fn rt07_missing_and_every_reader_failure_have_their_own_reason() {
    not_assessed(&answer(Err(ReadFailure::Missing), Some(NOW)), "NO_STATUS");
    for f in READ_FAILURES {
        let v = answer(Err(f), Some(NOW));
        let reason = v["reason"].as_str().unwrap().to_string();
        assert!(reason.starts_with("STATUS_") || reason == "NO_STATUS", "{reason}");
        assert!(tools::STATUS_REASONS.contains(&reason.as_str()), "{reason}");
        not_assessed(&v, &reason);
    }
}

#[test]
fn rt07_without_a_clock_or_with_bad_input_nothing_is_read() {
    let v = tools::proposal_status(&args(&asked()), || panic!("no read without a clock"), None).unwrap();
    not_assessed(&v, "CLOCK_UNAVAILABLE");
    for bad in [
        json!({}),
        json!({"proposalDigest": "A".repeat(64)}),
        json!({"proposalDigest": "a".repeat(63)}),
        json!({"proposalDigest": asked(), "extra": 1}),
        json!({"proposalDigest": 5}),
    ] {
        let e = tools::proposal_status(bad.as_object().unwrap(), || panic!("no read for invalid input"), Some(NOW)).unwrap_err();
        assert_eq!(e.code, "ATM_INPUT_INVALID");
    }
}

#[test]
fn rt07_corrupt_records_are_refused_with_a_closed_reason() {
    let dup = COMPLETED.replacen("\"schema\":", "\"schema\":\"x\",\"schema\":", 1);
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("not json", b"not json".to_vec(), "STATUS_NOT_JSON"),
        ("truncated", COMPLETED.as_bytes()[..100].to_vec(), "STATUS_NOT_JSON"),
        ("duplicate key", dup.into_bytes(), "STATUS_DUPLICATE_KEY"),
        ("too large", vec![b' '; 4097], "STATUS_TOO_LARGE"),
        ("extra key", edited(COMPLETED, |v| v["extra"] = json!(1)), "STATUS_SHAPE_INVALID"),
        (
            "missing key",
            edited(COMPLETED, |v| {
                let _ = v.as_object_mut().unwrap().remove("plan");
            }),
            "STATUS_SHAPE_INVALID",
        ),
        ("extra inner key", edited(COMPLETED, |v| v["result"]["path"] = json!("C:/x")), "STATUS_SHAPE_INVALID"),
        ("deep", edited(COMPLETED, |v| v["result"]["code"] = json!({"a": {"b": 1}})), "STATUS_SHAPE_INVALID"),
        ("schema", edited(COMPLETED, |v| v["schema"] = json!("atm.mcp.proposal-status.v2")), "STATUS_SCHEMA_UNSUPPORTED"),
        ("source", edited(COMPLETED, |v| v["source"] = json!("VERIFIED")), "STATUS_SOURCE_UNSUPPORTED"),
        ("outcome", edited(COMPLETED, |v| v["result"]["outcome"] = json!("APPROVED")), "STATUS_FIELD_INVALID"),
        ("hex", edited(COMPLETED, |v| v["plan"]["planReference"] = json!("B".repeat(64))), "STATUS_FIELD_INVALID"),
        ("code text", edited(REFUSED, |v| v["result"]["code"] = json!("see C:/Users/x")), "STATUS_FIELD_INVALID"),
        ("open code", edited(REFUSED, |v| v["result"]["code"] = json!("some_new_code")), "STATUS_FIELD_INVALID"),
        ("rollback", edited(FAILED, |v| v["result"]["rollbackStatus"] = json!("maybe")), "STATUS_FIELD_INVALID"),
        ("operation id", edited(COMPLETED, |v| v["result"]["operationId"] = json!("0".repeat(31))), "STATUS_FIELD_INVALID"),
        ("plan id is gone", edited(COMPLETED, |v| v["plan"]["planId"] = json!("c".repeat(64))), "STATUS_SHAPE_INVALID"),
        ("receipt on refusal", edited(REFUSED, |v| v["result"]["receiptDigest"] = json!("0".repeat(64))), "STATUS_FIELD_INVALID"),
        ("no receipt on completion", edited(COMPLETED, |v| v["result"]["receiptDigest"] = Value::Null), "STATUS_FIELD_INVALID"),
        ("operation", edited(COMPLETED, |v| v["proposal"]["operation"] = json!("UPDATE")), "STATUS_FIELD_INVALID"),
        ("catalog id", edited(COMPLETED, |v| v["proposal"]["catalogId"] = json!("../x")), "STATUS_FIELD_INVALID"),
        ("audit type", edited(COMPLETED, |v| v["result"]["auditRecorded"] = json!("yes")), "STATUS_SHAPE_INVALID"),
        ("time", edited(COMPLETED, |v| v["recordedAt"] = json!("2026-12-08 20:00:00")), "STATUS_TIME_INVALID"),
    ];
    for (what, bytes, reason) in cases {
        not_assessed(&answer(Ok(bytes), Some(NOW)), reason);
        let _ = what;
    }
}

#[test]
fn rt07_old_and_future_records_are_refused() {
    let bytes = COMPLETED.as_bytes().to_vec();
    not_assessed(&answer(Ok(bytes.clone()), Some(RECORDED + MAX_AGE_SECONDS as i64 + 1)), "STATUS_STALE");
    assert_eq!(answer(Ok(bytes.clone()), Some(RECORDED + MAX_AGE_SECONDS as i64))["statusState"], "DESKTOP_REPORTED");
    not_assessed(&answer(Ok(bytes), Some(RECORDED - 1)), "STATUS_FUTURE");
}

#[test]
fn rt07_the_reason_list_is_closed_and_complete() {
    let mut all: Vec<&str> = REASONS.iter().map(|r| r.as_str()).collect();
    all.extend(READ_FAILURES.iter().map(|f| atm_mcp::status::reader_reason(*f)));
    all.push("CLOCK_UNAVAILABLE");
    all.sort_unstable();
    all.dedup();
    let mut listed = tools::STATUS_REASONS.to_vec();
    listed.sort_unstable();
    assert_eq!(all, listed);
}

#[test]
fn rt07_no_input_crashes_the_validator() {
    let good = COMPLETED.as_bytes();
    for cut in 0..good.len() {
        let _ = evaluate_status(Some(&good[..cut]), &asked(), NOW, None, None);
    }
    for now in [i64::MIN, -1, 0, RECORDED, i64::MAX] {
        let _ = evaluate_status(Some(good), &asked(), now, None, None);
    }
}

// ---- T7 / CR-05: one exact operation, receipt correlation, internal consistency -----------------------------------------------------

fn completed_observation() -> Value {
    answer(Ok(COMPLETED.as_bytes().to_vec()), Some(NOW))["observation"].clone()
}

#[test]
fn t7_the_report_carries_an_opaque_reference_of_exactly_this_operation() {
    let o = completed_observation();
    let r = o["operationRef"].as_str().unwrap().to_string();
    assert_eq!(r.len(), 64);
    assert_eq!(o["correlation"], "NOT_REQUESTED");
    let want = atm_mcp::status::operation_ref(
        o["proposal"]["proposalDigest"].as_str().unwrap(),
        o["plan"]["planReference"].as_str().unwrap(),
        o["result"]["operationId"].as_str().unwrap(),
    );
    assert_eq!(r, want, "the reference is a pure function of selector, plan reference and operation id");
}

#[test]
fn t7_another_operation_gets_another_reference() {
    let a = atm_mcp::status::operation_ref(&"a".repeat(64), &"b".repeat(64), &"c".repeat(32));
    assert_ne!(a, atm_mcp::status::operation_ref(&"a".repeat(64), &"b".repeat(64), &"d".repeat(32)), "operation id");
    assert_ne!(a, atm_mcp::status::operation_ref(&"a".repeat(64), &"e".repeat(64), &"c".repeat(32)), "plan reference");
    assert_ne!(a, atm_mcp::status::operation_ref(&"f".repeat(64), &"b".repeat(64), &"c".repeat(32)), "selector");
    // field boundaries are part of the input: moving a character between two parts changes the digest
    assert_ne!(atm_mcp::status::operation_ref("ab", "c", "d"), atm_mcp::status::operation_ref("a", "bc", "d"),);
}

#[test]
fn t7_a_pinned_reference_is_reported_only_for_that_operation() {
    let pin = completed_observation()["operationRef"].as_str().unwrap().to_string();
    let ok = evaluate_status(Some(COMPLETED.as_bytes()), &asked(), NOW, Some(&pin), None).unwrap();
    assert_eq!(ok.observation["correlation"], "OPERATION_PINNED");
    // a later record of ANOTHER operation under the same selector is refused, not reported in place of the pinned one
    let later = edited(COMPLETED, |v| v["result"]["operationId"] = json!("fedcba9876543210fedcba9876543210"));
    assert_eq!(evaluate_status(Some(&later), &asked(), NOW, Some(&pin), None), Err(Reason::OperationMismatch));
    // without the pin the same record is reported (the selector alone cannot tell the two operations apart)
    assert!(evaluate_status(Some(&later), &asked(), NOW, None, None).is_ok());
    let other_plan = edited(COMPLETED, |v| v["plan"]["planReference"] = json!("9".repeat(64)));
    assert_eq!(evaluate_status(Some(&other_plan), &asked(), NOW, Some(&pin), None), Err(Reason::OperationMismatch));
}

#[test]
fn t7_the_receipt_digest_is_compared_and_a_record_without_a_receipt_never_matches() {
    let receipt = completed_observation()["result"]["receiptDigest"].as_str().unwrap().to_string();
    let ok = evaluate_status(Some(COMPLETED.as_bytes()), &asked(), NOW, None, Some(&receipt)).unwrap();
    assert_eq!(ok.observation["correlation"], "RECEIPT_MATCHED");
    assert_eq!(evaluate_status(Some(COMPLETED.as_bytes()), &asked(), NOW, None, Some(&"0".repeat(64))), Err(Reason::ReceiptMismatch));
    let pin = completed_observation()["operationRef"].as_str().unwrap().to_string();
    let both = evaluate_status(Some(COMPLETED.as_bytes()), &asked(), NOW, Some(&pin), Some(&receipt)).unwrap();
    assert_eq!(both.observation["correlation"], "OPERATION_PINNED_AND_RECEIPT_MATCHED");
    // FAILED / REFUSED records have no receipt: any expected digest is a mismatch
    for record in [FAILED, REFUSED] {
        assert_eq!(evaluate_status(Some(record.as_bytes()), &asked(), NOW, None, Some(&receipt)), Err(Reason::ReceiptMismatch));
    }
}

#[test]
fn t7_a_completed_or_already_applied_record_cannot_report_a_rollback_that_ran() {
    use atm_mcp::status::rollback_consistent as ok;
    for outcome in ["COMPLETED", "ALREADY_APPLIED"] {
        assert!(ok(outcome, None) && ok(outcome, Some("not_needed")), "{outcome}");
        for bad in ["restored", "partial", "failed"] {
            assert!(!ok(outcome, Some(bad)), "{outcome} {bad}");
        }
    }
    for outcome in ["FAILED", "REFUSED", "NEEDS_ATTENTION"] {
        for any in [None, Some("not_needed"), Some("restored"), Some("partial"), Some("failed")] {
            assert!(ok(outcome, any), "{outcome} may report any rollback");
        }
    }
    let bad = edited(COMPLETED, |v| v["result"]["rollbackStatus"] = json!("failed"));
    assert_eq!(evaluate_status(Some(&bad), &asked(), NOW, None, None), Err(Reason::FieldInvalid));
}

#[test]
fn t7_the_tool_refuses_a_malformed_reference_or_receipt_digest() {
    for key in ["operationRef", "expectedReceiptDigest"] {
        for bad in [json!("xyz"), json!(5), json!("A".repeat(64)), json!("a".repeat(63))] {
            let mut a = args(&asked());
            a.insert(key.to_string(), bad);
            let e = tools::proposal_status(&a, || Err(ReadFailure::Missing), Some(NOW)).unwrap_err();
            assert_eq!(e.code, "ATM_INPUT_INVALID", "{key}");
            assert_eq!(e.field, Some(key));
        }
    }
}

#[test]
fn t7_the_tool_answers_with_the_new_closed_reasons() {
    let pin = "1".repeat(64);
    let mut a = args(&asked());
    a.insert("operationRef".into(), json!(pin));
    let v = tools::proposal_status(&a, || Ok(COMPLETED.as_bytes().to_vec()), Some(NOW)).unwrap();
    not_assessed(&v, "STATUS_OPERATION_MISMATCH");
    let mut b = args(&asked());
    b.insert("expectedReceiptDigest".into(), json!("2".repeat(64)));
    let v = tools::proposal_status(&b, || Ok(COMPLETED.as_bytes().to_vec()), Some(NOW)).unwrap();
    not_assessed(&v, "STATUS_RECEIPT_MISMATCH");
}

/// Known-answer vector, computed with an independent implementation (Python hashlib over the documented byte string), so a change of the
/// domain text, the field order or the separator is caught. The reader and the chain test share `operation_ref`; this test does not.
#[test]
fn t7_the_operation_reference_has_a_pinned_known_answer() {
    let got = atm_mcp::status::operation_ref(&"a".repeat(64), &"b".repeat(64), &"c".repeat(32));
    assert_eq!(got, "7b6504ebfe7e66020b60dffe64cdaf9d17217b4f477bee121f2fed85f93b0afc");
}
