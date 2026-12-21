//! CR-05: the DEFAULT build must not offer, name, read or reveal the proposal-status surface. The desktop's status record cannot yet be
//! correlated to one exact operation (a selector is not an operation id), so the tool is withheld by construction: it exists only under
//! the CI-only feature `synthetic-e2e`. These tests run on the default feature set and are skipped when that feature is on.
#![cfg(not(feature = "synthetic-e2e"))]

mod common;
use common::*;
use serde_json::json;

const WITHHELD_TOOL: &str = "atm_proposal_status_v1";
const WITHHELD_FILE: &str = "proposal-status.v1.json";

/// CONTRACT: `tools/list` of a default build has exactly the six remaining tools and not the withheld one.
#[test]
fn the_default_tool_list_has_six_tools_and_no_status_tool() {
    let names: Vec<String> = atm_mcp::server::list_tools_result().tools.iter().map(|t| t.name.to_string()).collect();
    assert_eq!(names.len(), 6, "{names:?}");
    assert!(!names.iter().any(|n| n == WITHHELD_TOOL), "{names:?}");
    assert_eq!(atm_mcp::tools::TOOL_NAMES.len(), 6);
    assert!(!atm_mcp::tools::TOOL_NAMES.contains(&WITHHELD_TOOL));
}

/// CONTRACT: asking for the withheld tool is answered EXACTLY like asking for any other unknown tool, so the answer does not reveal that
/// the tool ever existed (the tool name is the only difference between the two answers).
#[test]
fn the_withheld_tool_is_answered_like_any_unknown_tool() {
    let p = Probe::new();
    let mut s = Session::start(&p, &[]);
    let args = json!({"proposalDigest": "c".repeat(64)});
    let withheld = s.call(modern_call(1, WITHHELD_TOOL, args.clone()), 1);
    let other = s.call(modern_call(2, "atm_no_such_tool_v1", args), 2);
    let mut a = withheld.clone();
    let mut b = other.clone();
    a["id"] = json!(0);
    b["id"] = json!(0);
    assert!(a.get("error").is_some(), "must be a protocol error: {withheld}");
    assert_eq!(a, b, "withheld: {withheld}\nunknown: {other}");
    let f = s.finish();
    assert!(f.success && p.listing().is_empty());
}

/// CONTRACT (excluded by construction, not by a runtime check): the binary contains neither the withheld tool name nor the file name of
/// the second evidence file; it contains the test-hook names only when `supervised-tests` is on.
#[test]
fn the_default_binary_contains_no_trace_of_the_withheld_surface() {
    let bytes = std::fs::read(exe()).expect("read the built binary");
    let has = |needle: &str| bytes.windows(needle.len()).any(|w| w == needle.as_bytes());
    for needle in [WITHHELD_TOOL, WITHHELD_FILE, "proposal_status.v1", "atm.mcp.proposal-status"] {
        assert!(!has(needle), "the binary contains {needle:?}");
    }
    // The delay hooks exist only with the non-default feature `supervised-tests`; without it the bytes must not name them.
    assert_eq!(has("ATM_TEST_"), cfg!(feature = "supervised-tests"), "ATM_TEST_ hook names must appear exactly when their feature is on");
}
