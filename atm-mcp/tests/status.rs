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
    assert!(evaluate_status(Some(COMPLETED.as_bytes()), &asked(), RECORDED).is_ok(), "RECORDED is the fixture time");
    assert_eq!(evaluate_status(Some(COMPLETED.as_bytes()), &asked(), RECORDED - 1), Err(Reason::Future));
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
        let _ = evaluate_status(Some(&good[..cut]), &asked(), NOW);
    }
    for now in [i64::MIN, -1, 0, RECORDED, i64::MAX] {
        let _ = evaluate_status(Some(good), &asked(), now);
    }
}
