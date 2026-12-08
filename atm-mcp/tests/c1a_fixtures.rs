//! S2-C2 cross-crate check: the exact bytes that the desktop serializer (`src-tauri/src/mcp_snapshot.rs::build`) produces for every desktop
//! test report class are accepted by the C0 validator and reported by `atm_checkpoint_summary_v2` with the report copied unchanged.
//! The desktop side pins the same bytes (`c1a_fixtures_equal_the_real_serializer_output`), so neither side can drift alone.
//! Synthetic reports only; nothing here is an ECE verification.

use atm_mcp::snapshot::{evaluate_snapshot, CheckpointRequest, MachineCiSummary, Verdict};
use atm_mcp::tools;
use serde_json::{json, Value};

const MANIFEST: &str = include_str!("fixtures/c1a/MANIFEST.json");

#[test]
fn c1a_fixture_bytes_are_accepted_by_c0_and_reported_by_v2() {
    let m: Value = serde_json::from_str(MANIFEST).expect("manifest");
    let sha = m["commitSha"].as_str().unwrap();
    let run = m["runId"].as_u64().unwrap();
    let attempt = m["runAttempt"].as_u64().unwrap();
    let now = m["evaluateAtUnix"].as_i64().unwrap();
    let request = CheckpointRequest::new(sha, run, attempt).expect("request");
    let cases = m["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 14, "4 report classes + provider failure without a kind + 9 provider-failure kinds");
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let text = c["bytes"].as_str().unwrap();
        if text == "PENDING_FROM_CI" {
            // One CI round only: the desktop test prints the real bytes; the next commit pins them and removes this branch.
            println!("NOT_RUN {name}: fixture not pinned yet");
            continue;
        }
        let reported = match evaluate_snapshot(Some(text.as_bytes()), &request, now) {
            Verdict::DesktopReported(r) => r,
            Verdict::NotAssessed(reason) => panic!("{name}: C0 refused the desktop bytes: {}", reason.as_str()),
        };
        let want =
            if c["machineCiSummary"] == "REPORTED_PASS" { MachineCiSummary::ReportedPass } else { MachineCiSummary::NotReportedPass };
        assert_eq!(reported.machine_ci_summary, want, "{name}");
        assert_eq!(reported.age_seconds, 60, "{name}");

        let args = json!({"commitSha": sha, "runId": run, "runAttempt": attempt});
        let bytes = text.as_bytes().to_vec();
        let v = tools::checkpoint_v2(args.as_object().unwrap(), move || Ok(bytes), Some(now)).expect("v2");
        assert_eq!(v["snapshotStatus"], "DESKTOP_REPORTED", "{name}");
        let original: Value = serde_json::from_str(text).unwrap();
        assert_eq!(v["observation"]["report"], original["report"], "{name}: the report is copied unchanged");
        assert!(serde_json::to_vec(&v).unwrap().len() <= tools::CAP_CHECKPOINT_V2, "{name}");
    }
}
