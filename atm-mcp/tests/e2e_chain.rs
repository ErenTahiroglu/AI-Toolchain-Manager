//! RT-07 end-to-end chain, CI only: the REAL MCP binary → the desktop → the REAL MCP binary. Built only with the test feature
//! `synthetic-e2e` (never default; a compile error in release builds), which makes `synthetic-hello` proposable.
//!
//! Step 1 `e2e_chain_1_propose` (the real binary) prints the selector. Step 2 is the desktop test `rt07_e2e_chain_2_desktop` (src-tauri): it
//! confirms a preview with that selector and creates the status record in the DISPOSABLE ROOT (CR-04: `ATM_E2E_DISPOSABLE_ROOT`, created by
//! the native test setup below the runner's temporary folder; the account's real application folder is never used). Step 3 `e2e_chain_3_status`
//! reads the record from that root through the shared reader core, in process, and checks the binding; a different selector is a mismatch
//! (the `mismatchReason` in the printed line comes from that deliberate second call with a wrong digest).
//! The record is a synthetic desktop report in a throw-away folder: not an installation of anything real, not an authorization.
#![cfg(feature = "synthetic-e2e")]

mod common;
#[path = "common/fixture_pin.rs"]
mod fixture_pin;
use atm_mcp::{catalog, tools};
use common::*;
use serde_json::{json, Value};

fn session() -> (Probe, Session) {
    let p = Probe::new();
    let mut env: Vec<(&str, String)> = Vec::new();
    for key in ["HOME", "USERPROFILE", "LOCALAPPDATA"] {
        if let Ok(v) = std::env::var(key) {
            env.push((key, v));
        }
    }
    let env_refs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let s = Session::start(&p, &env_refs);
    (p, s)
}

fn env_hex(key: &str, len: usize) -> String {
    let v = std::env::var(key).unwrap_or_default();
    assert!(v.len() == len && v.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{key} is not {len} hex");
    v
}

/// Runs in the feature build (not ignored): the feature adds ONE proposable id and changes nothing else.
#[test]
fn rt07_the_feature_changes_only_the_proposal_of_one_synthetic_id() {
    let vectors: Value = serde_json::from_str(include_str!("fixtures/proposal/VECTORS.json")).unwrap();
    assert_eq!(catalog::catalog().unwrap().data_sha256, vectors["catalogDataSha256"].as_str().unwrap(), "catalog data unchanged");
    let a = |v: Value| v.as_object().unwrap().clone();
    let search = tools::search(&a(json!({"query": "synthetic"}))).unwrap();
    assert_eq!(search["totalMatches"], 0, "search does not list it");
    assert_eq!(tools::get(&a(json!({"id": "synthetic-hello"}))).unwrap_err().code, "ATM_UNKNOWN_CATALOG_ID", "get does not list it");
    let p = tools::proposal(&a(json!({"id": "synthetic-hello", "operation": "install"}))).unwrap();
    assert_eq!(p["status"], "BLOCKED");
    assert_eq!(p["canExecuteFromMcp"], false);
    for other in ["synthetic-unverified", "synthetic-x", "jq"] {
        let e = tools::proposal(&a(json!({"id": other, "operation": "install"}))).unwrap_err();
        assert_eq!(e.code, "ATM_UNKNOWN_CATALOG_ID", "{other}");
    }
}

#[test]
#[ignore = "CI end-to-end step 1 of 3"]
fn e2e_chain_1_propose() {
    let (_p, mut s) = session();
    let r = s.call(modern_call(1, "atm_install_proposal_v1", json!({"id": "synthetic-hello", "operation": "install"})), 1);
    let v = structured(&r).clone();
    let _ = s.finish();
    assert_eq!(v["status"], "BLOCKED", "{v}");
    assert_eq!(v["canExecuteFromMcp"], false);
    let d = v["proposalDigest"].as_str().expect("selector");
    println!("E2E_CHAIN_SELECTOR={d}");
}

#[test]
#[ignore = "CI end-to-end step 3 of 3"]
fn e2e_chain_3_status() {
    let selector = env_hex("ATM_E2E_SELECTOR", 64);
    let plan = env_hex("ATM_E2E_PLAN_REFERENCE", 64);
    let operation = env_hex("ATM_E2E_OPERATION_ID", 32);
    let receipt = env_hex("ATM_E2E_RECEIPT_DIGEST", 64);
    // CR-04: read from the disposable root through the shared reader core, in this process (the real profile is never read).
    // R3.3 (R31-01): BOUND to the native root and application-folder identities in the pin (see `common/fixture_pin.rs`).
    let base = fixture_pin::root_from_env();
    let bound = fixture_pin::load_from_env().expect("the fixture pin");
    let read = || {
        atm_mcp::snapshot_reader::read_file_under_bound(&base, atm_mcp::snapshot_reader::EvidenceFile::ProposalStatus, &bound, &mut |_| {})
    };
    let now = atm_mcp::snapshot_reader::now_unix();
    let ask = |digest: &str| {
        let args = json!({"proposalDigest": digest});
        tools::proposal_status(args.as_object().unwrap(), read, now).expect("the tool answers")
    };
    let ask_with = |pin: Option<&str>, expected: Option<&str>| {
        let mut args = json!({"proposalDigest": selector});
        if let Some(p) = pin {
            args["operationRef"] = json!(p);
        }
        if let Some(r) = expected {
            args["expectedReceiptDigest"] = json!(r);
        }
        tools::proposal_status(args.as_object().unwrap(), read, now).expect("the tool answers")
    };
    let v = ask(&selector);
    let other = "0".repeat(64);
    let mismatch = ask(&other);
    println!(
        "E2E_CHAIN_STATUS statusState={} outcome={} planMatches={} operationMatches={} mismatchReason={}",
        v["statusState"].as_str().unwrap_or("?"),
        v["observation"]["result"]["outcome"].as_str().unwrap_or("?"),
        v["observation"]["plan"]["planReference"] == plan.as_str(),
        v["observation"]["result"]["operationId"] == operation.as_str(),
        mismatch["reason"].as_str().unwrap_or("?")
    );
    assert_eq!(v["statusState"], "DESKTOP_REPORTED", "{v}");
    assert_eq!(v["observation"]["source"], "DESKTOP_REPORTED_UNATTESTED");
    assert_eq!(v["observation"]["proposal"]["proposalDigest"], selector.as_str());
    assert_eq!(v["observation"]["proposal"]["catalogId"], "synthetic-hello");
    assert_eq!(v["observation"]["plan"]["planReference"], plan.as_str());
    assert_eq!(v["observation"]["result"]["operationId"], operation.as_str());
    assert_eq!(v["observation"]["result"]["outcome"], "COMPLETED");
    assert_eq!(v["layers"]["humanDecision"], "NOT_RECORDED");
    assert!(v["limitations"].as_array().unwrap().iter().any(|l| l == "SAME_USER_FORGERY_POSSIBLE"));
    assert_eq!(mismatch["statusState"], "NOT_ASSESSED");
    assert_eq!(mismatch["reason"], "STATUS_PROPOSAL_MISMATCH");
    assert!(mismatch["observation"].is_null());

    // T7 / CR-05: the exact operation and the receipt digest. The expected reference is computed HERE from the three values that the
    // desktop step produced, not read back from the reader's answer.
    let expected_ref = atm_mcp::status::operation_ref(&selector, &plan, &operation);
    assert_eq!(v["observation"]["operationRef"], expected_ref.as_str(), "the reader's reference equals the reference computed from the desktop step's three values (the digest itself is pinned by a known-answer test in status.rs)");
    assert_eq!(v["observation"]["result"]["receiptDigest"], receipt.as_str(), "the receipt digest is the one the desktop printed");
    let both = ask_with(Some(&expected_ref), Some(&receipt));
    assert_eq!(both["statusState"], "DESKTOP_REPORTED", "{both}");
    assert_eq!(both["observation"]["correlation"], "OPERATION_PINNED_AND_RECEIPT_MATCHED");
    let wrong_pin = ask_with(Some(&"0".repeat(64)), None);
    let wrong_receipt = ask_with(None, Some(&"0".repeat(64)));
    assert_eq!(wrong_pin["reason"], "STATUS_OPERATION_MISMATCH");
    assert_eq!(wrong_receipt["reason"], "STATUS_RECEIPT_MISMATCH");
    assert!(wrong_pin["observation"].is_null() && wrong_receipt["observation"].is_null());
    println!(
        "E2E_CHAIN_CORRELATION operationRefIndependent=true receiptMatches=true pinned={} wrongPin={} wrongReceipt={}",
        both["observation"]["correlation"].as_str().unwrap_or("?"),
        wrong_pin["reason"].as_str().unwrap_or("?"),
        wrong_receipt["reason"].as_str().unwrap_or("?")
    );
}
