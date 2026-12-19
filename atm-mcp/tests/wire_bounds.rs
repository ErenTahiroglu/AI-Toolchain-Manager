//! RT-05: derived whole-line bounds for EVERY answer class, measured on the SDK's own encoding.
//!
//! rmcp 3.9.0 writes one message as `serde_json::to_writer(message)` followed by one newline (`transport/async_rw.rs`,
//! `JsonRpcMessageCodec::encode`). So `serde_json::to_vec(&message).len() + 1` IS the stdout line length. `tests/process.rs` measures the
//! classes that the real process can produce without a desktop export on the real per-user folder. A SUCCESSFUL v2 answer needs such an
//! export, and no test may write one there (RT-02 removed every location override), so it is measured here with the pinned C1a desktop bytes.
//!
//! The ids are the longest a 16 KiB request frame can carry, as plain text, as quotes (2 bytes each when encoded) and as control
//! characters (6 bytes each when encoded). The bounds come from `atm_mcp::tools` (`tool_wire_bound`, `list_wire_bound`, `error_wire_bound`).

use atm_mcp::guard::MAX_FRAME_BYTES;
use atm_mcp::snapshot_reader::ReadFailure;
use atm_mcp::{catalog, server, tools};
use rmcp::model::{CallToolResult, ErrorCode, ErrorData, JsonRpcMessage, NumberOrString, RequestId, ServerResult};
use rmcp::service::TxJsonRpcMessage;
use rmcp::RoleServer;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

const MANIFEST: &str = include_str!("fixtures/c1a/MANIFEST.json");
/// Room for the rest of a request frame next to the id.
const ID_BUDGET: usize = MAX_FRAME_BYTES - 400;

fn control() -> String {
    char::from(1u8).to_string()
}

fn ids() -> Vec<RequestId> {
    vec![
        NumberOrString::Number(i64::MIN),
        NumberOrString::String(Arc::from("x".repeat(ID_BUDGET))),
        NumberOrString::String(Arc::from("\"".repeat(ID_BUDGET / 2))),
        NumberOrString::String(Arc::from(control().repeat(ID_BUDGET / 6))),
    ]
}

fn encoded_len<T: serde::Serialize>(v: &T) -> usize {
    serde_json::to_vec(v).unwrap().len()
}

fn line_len(message: &TxJsonRpcMessage<RoleServer>) -> usize {
    encoded_len(message) + 1
}

fn args(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

/// Every tool answer class with its structured cap: largest successes, refusals and tool errors.
fn tool_answers() -> Vec<(&'static str, CallToolResult, usize)> {
    let cat = catalog::catalog().unwrap();
    let mut out: Vec<(&'static str, CallToolResult, usize)> = Vec::new();
    let mut push = |class: &'static str, name: &str, a: Value| {
        let (result, cap) = match tools::dispatch(name, &args(a)).expect("known tool") {
            Ok((v, cap)) => (CallToolResult::structured(v), cap),
            Err(e) => (CallToolResult::structured_error(tools::error_value(e)), 2 * 1024),
        };
        out.push((class, result, cap));
    };
    for q in ["a", "e", "i", "o", "t"] {
        push("search", tools::T_SEARCH, json!({"query": q, "limit": 10}));
    }
    for e in &cat.entries {
        push("get", tools::T_GET, json!({"id": e.id}));
        for op in ["install", "remove"] {
            push("proposal", tools::T_PROPOSAL, json!({"id": e.id, "operation": op}));
        }
    }
    push("status", tools::T_STATUS, json!({}));
    let sha = "0123456789abcdef0123456789abcdef01234567";
    push("checkpoint_v1", tools::T_CHECKPOINT, json!({"commitSha": sha, "runId": 1, "runAttempt": 1}));
    push("tool_error", tools::T_SEARCH, json!({"query": 5}));
    push("tool_error", tools::T_PROPOSAL, json!({"id": "no-such-id", "operation": "install"}));
    // v2 success: every pinned desktop report class, copied into the answer.
    let m: Value = serde_json::from_str(MANIFEST).unwrap();
    let v2_args = json!({"commitSha": m["commitSha"], "runId": m["runId"], "runAttempt": m["runAttempt"]});
    let now = m["evaluateAtUnix"].as_i64();
    for c in m["cases"].as_array().unwrap() {
        let bytes = c["bytes"].as_str().unwrap().as_bytes().to_vec();
        let v = tools::checkpoint_v2(&args(v2_args.clone()), move || Ok(bytes), now).unwrap();
        assert_eq!(v["snapshotStatus"], "DESKTOP_REPORTED");
        out.push(("checkpoint_v2_success", CallToolResult::structured(v), tools::CAP_CHECKPOINT_V2));
    }
    let refused = tools::checkpoint_v2(&args(v2_args), || Err(ReadFailure::PathRefused), now).unwrap();
    out.push(("checkpoint_v2_not_assessed", CallToolResult::structured(refused), tools::CAP_CHECKPOINT_V2));
    // RT-07: the largest valid status record, reported; and a not-assessed answer (only where the status surface exists).
    #[cfg(feature = "synthetic-e2e")]
    {
        let mut big: Value = serde_json::from_str(include_str!("fixtures/proposal-status/completed.json")).unwrap();
        big["proposal"]["catalogId"] = json!("z".repeat(64));
        big["plan"]["toolVersion"] = json!("V".repeat(64));
        big["result"]["code"] = json!(atm_mcp::status::STATUS_CODES.iter().max_by_key(|c| c.len()).unwrap());
        big["result"]["rollbackStatus"] = json!("not_needed");
        let big = serde_json::to_vec(&big).unwrap();
        let asked = args(json!({"proposalDigest": "a".repeat(64)}));
        let recorded = 1_796_760_000i64; // the fixture time
        let reported = tools::proposal_status(&asked, move || Ok(big), Some(recorded)).unwrap();
        assert_eq!(reported["statusState"], "DESKTOP_REPORTED", "{reported}");
        out.push(("proposal_status_reported", CallToolResult::structured(reported), tools::CAP_PROPOSAL_STATUS));
        let missing = tools::proposal_status(&asked, || Err(ReadFailure::FolderNotOwnerOnly), Some(recorded)).unwrap();
        out.push(("proposal_status_not_assessed", CallToolResult::structured(missing), tools::CAP_PROPOSAL_STATUS));
    }
    out
}

#[test]
fn rt05_every_tool_answer_class_is_within_its_derived_bound() {
    let mut max: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (class, result, cap) in tool_answers() {
        assert!(result.structured_content.as_ref().map(encoded_len).unwrap_or(0) <= cap, "{class}: structured cap");
        for id in ids() {
            let n = line_len(&JsonRpcMessage::response(ServerResult::CallToolResult(result.clone()), id.clone()));
            let bound = tools::tool_wire_bound(cap, encoded_len(&id));
            assert!(n <= bound, "{class}: {n} bytes over the bound {bound}");
            let m = max.entry(class).or_insert((0, 0));
            if n > m.0 {
                *m = (n, bound);
            }
        }
    }
    for class in
        ["search", "get", "proposal", "status", "checkpoint_v1", "checkpoint_v2_success", "checkpoint_v2_not_assessed", "tool_error"]
    {
        assert!(max.contains_key(class), "class {class} was measured");
    }
    // CR-05: the status answer classes exist only where the status tool does.
    for class in ["proposal_status_reported", "proposal_status_not_assessed"] {
        assert_eq!(max.contains_key(class), cfg!(feature = "synthetic-e2e"), "class {class}");
    }
    for (class, (n, bound)) in &max {
        println!("WIRE_BYTES_DERIVED {class} max_bytes={n} bound={bound}");
    }
}

#[test]
fn rt05_tools_list_is_within_its_derived_bound() {
    let list = server::list_tools_result();
    let size = encoded_len(&list);
    println!("WIRE_BYTES_DERIVED tools/list result_bytes={size} cap={}", tools::CAP_TOOLS_LIST);
    assert!(size <= tools::CAP_TOOLS_LIST, "tools/list result is {size} bytes");
    for id in ids() {
        let n = line_len(&JsonRpcMessage::response(ServerResult::ListToolsResult(list.clone()), id.clone()));
        assert!(n <= tools::list_wire_bound(encoded_len(&id)), "tools/list line {n} bytes");
    }
}

#[test]
fn rt05_protocol_errors_are_within_their_derived_bound() {
    let fixed = [
        ErrorData::invalid_request("Invalid request", None),
        ErrorData::invalid_params("Unknown tool", None),
        ErrorData::invalid_params("Invalid parameters", None),
    ];
    for e in &fixed {
        for id in ids() {
            let n = line_len(&TxJsonRpcMessage::<RoleServer>::error(e.clone(), Some(id.clone())));
            assert!(n <= tools::error_wire_bound(encoded_len(&id)), "{n} bytes");
        }
    }
    // The SDK echoes an unknown method name. Id and method share one frame: split the budget between them.
    let half = ID_BUDGET / 2;
    let pairs = [
        ("x".repeat(half), "m".repeat(half)),
        ("\"".repeat(half / 2), "\"".repeat(half / 2)),
        (control().repeat(half / 6), control().repeat(half / 6)),
    ];
    for (id, method) in pairs {
        let id = NumberOrString::String(Arc::from(id));
        let echoed = encoded_len(&id) + encoded_len(&method);
        assert!(echoed <= MAX_FRAME_BYTES, "the pair fits in one frame");
        let e = ErrorData::new(ErrorCode::METHOD_NOT_FOUND, method, None);
        let n = line_len(&TxJsonRpcMessage::<RoleServer>::error(e, Some(id)));
        assert!(n <= tools::error_wire_bound(echoed), "unknown method error {n} bytes");
    }
}

/// The README table states the worst line as 65,836 bytes (search, 16 KiB id). The constants must say the same, and no other class may
/// exceed it.
#[test]
fn rt05_the_worst_line_is_the_documented_one() {
    let worst = tools::tool_wire_bound(tools::CAP_SEARCH, MAX_FRAME_BYTES);
    assert_eq!(worst, 65_836);
    for cap in [tools::CAP_GET, tools::CAP_STATUS, tools::CAP_CHECKPOINT, tools::CAP_CHECKPOINT_V2, tools::CAP_PROPOSAL] {
        assert!(tools::tool_wire_bound(cap, MAX_FRAME_BYTES) < worst);
    }
    assert!(tools::list_wire_bound(MAX_FRAME_BYTES) < worst);
    assert!(tools::error_wire_bound(MAX_FRAME_BYTES) < worst);
}
