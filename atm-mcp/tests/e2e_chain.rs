//! RT-07 end-to-end chain, CI only: the REAL MCP binary → the desktop → the REAL MCP binary. Built only with the test feature
//! `synthetic-e2e` (never default; a compile error in release builds), which makes `synthetic-hello` proposable.
//!
//! Step 1 `e2e_chain_1_propose` prints the selector. Step 2 is the desktop test `rt07_e2e_chain_2_desktop` (src-tauri): it confirms a
//! preview with that selector and creates the status record in the runner's real application folder (guarded: hosted runner account
//! only). Step 3 `e2e_chain_3_status` asks the real binary for the record and checks the binding; a different selector is a mismatch.
//! The record is a synthetic desktop report on a disposable runner: not an installation of anything real, not an authorization.
#![cfg(feature = "synthetic-e2e")]

mod common;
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
    let (_p, mut s) = session();
    let r = s.call(modern_call(1, "atm_proposal_status_v1", json!({"proposalDigest": selector})), 1);
    let v = structured(&r).clone();
    let other = "0".repeat(64);
    let m = s.call(modern_call(2, "atm_proposal_status_v1", json!({"proposalDigest": other})), 2);
    let mismatch = structured(&m).clone();
    let _ = s.finish();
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
}
