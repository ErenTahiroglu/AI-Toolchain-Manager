//! S2-C2 end to end, CI only (`#[ignore]`): the desktop test `e2e_export_writes_the_snapshot_for_the_mcp_reader` has just exported the
//! synthetic `passed()` report for commit dd37b04f…, run 41217731446, attempt 1 into the DISPOSABLE ROOT (CR-04: `ATM_E2E_DISPOSABLE_ROOT`,
//! created by the native test setup below the runner's temporary folder). Here the shared native reader core reads it from that root, in this process,
//! through `atm_checkpoint_summary_v2`. The account's real application folder is never read or written. The built binary's own location
//! logic (OS identity, no override) is covered by the process tests; this test does not claim it.
//! The runner is ephemeral; the exported report is a synthetic desktop test report, not an ECE verification.

use atm_mcp::{snapshot_reader, tools};
use serde_json::json;

#[path = "common/fixture_pin.rs"]
mod fixture_pin;

#[test]
#[ignore = "CI end-to-end step only: runs after the desktop export step"]
fn e2e_v2_reports_the_desktop_export() {
    // R3.3 (R31-01): the read is BOUND to the native identities that the desktop setup recorded in the pin (outside the root). The reader
    // compares them with the folders it ACTUALLY opened and goes on from those handles; there is no second open by path.
    let base = fixture_pin::root_from_env();
    let bound = fixture_pin::load_from_env().expect("the fixture pin");
    let args = json!({"commitSha": "dd37b04f730569c3a8ad1b929ee6b80052ef22e2", "runId": 41_217_731_446u64, "runAttempt": 1});
    let v = tools::checkpoint_v2(
        args.as_object().unwrap(),
        || snapshot_reader::read_file_under_bound(&base, snapshot_reader::EvidenceFile::CheckpointSnapshot, &bound, &mut |_| {}),
        snapshot_reader::now_unix(),
    )
    .expect("the tool answers");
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
