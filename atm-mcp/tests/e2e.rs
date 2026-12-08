//! S2-C2 end to end, CI only (`#[ignore]`): the desktop test `e2e_export_writes_the_snapshot_for_the_mcp_reader` has just exported the
//! synthetic `passed()` report for commit dd37b04f…, run 41217731446, attempt 1 into this runner's real application folder. Here the BUILT
//! server process (RT-02: its location comes from the token / user database, so the environment passed below does not matter) must
//! report it through `atm_checkpoint_summary_v2`.
//! The runner is ephemeral; the exported report is a synthetic desktop test report, not an ECE verification.

mod common;
use common::*;
use serde_json::json;

#[test]
#[ignore = "CI end-to-end step only: runs after the desktop export step"]
fn e2e_v2_reports_the_desktop_export() {
    let p = Probe::new();
    let mut env: Vec<(&str, String)> = Vec::new();
    for key in ["HOME", "USERPROFILE", "LOCALAPPDATA"] {
        if let Ok(v) = std::env::var(key) {
            env.push((key, v));
        }
    }
    let env_refs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let mut s = Session::start(&p, &env_refs);
    let r = s.call(
        modern_call(
            1,
            "atm_checkpoint_summary_v2",
            json!({"commitSha": "dd37b04f730569c3a8ad1b929ee6b80052ef22e2", "runId": 41_217_731_446u64, "runAttempt": 1}),
        ),
        1,
    );
    let v = structured(&r).clone();
    let _ = s.finish();
    println!(
        "E2E_MCP snapshotStatus={} reason={} ageSeconds={} machineCiSummary={} outcome={}",
        v["snapshotStatus"].as_str().unwrap_or("?"),
        v["reason"],
        v["observation"]["ageSeconds"],
        v["observation"]["machineCiSummary"],
        v["observation"]["report"]["outcome"]
    );
    assert_eq!(v["snapshotStatus"], "DESKTOP_REPORTED", "{v}");
    assert_eq!(v["observation"]["source"], "DESKTOP_REPORTED_UNATTESTED");
    assert_eq!(v["layers"]["humanDecision"], "NOT_RECORDED");
    assert!(v["observation"]["ageSeconds"].as_u64().unwrap() <= 3600);
}
