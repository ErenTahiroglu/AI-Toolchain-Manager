//! RT-07: validation of the desktop's latest MCP proposal status record (`mcp-evidence/proposal-status.v1.json`).
//!
//! Pure functions: bytes in, a closed verdict out. The file is read only by `snapshot_reader` (RT-02 confinement). The record is
//! `DESKTOP_REPORTED_UNATTESTED`: any program of the same user can write it, so a valid record is not cryptographic evidence, not a
//! human authorization and not an independent observation of the managed folder. See `docs/mcp60/RT07_PROPOSAL_STATUS_DESIGN.md`.

use crate::guard::{check_frame, Reject};
use crate::snapshot::{keys_are, nesting_depth, parse_recorded_at};
use serde::Deserialize;
use serde_json::{json, Value};

pub const STATUS_SCHEMA: &str = "atm.mcp.proposal-status.v1";
pub const SOURCE_LABEL: &str = "DESKTOP_REPORTED_UNATTESTED";
pub const MAX_STATUS_BYTES: usize = 4096;
/// A record older than this is `STATUS_STALE`: the person confirms, the client asks soon after.
pub const MAX_AGE_SECONDS: u64 = 86_400;
const MAX_DEPTH: usize = 2;
pub const OUTCOMES: [&str; 5] = ["COMPLETED", "ALREADY_APPLIED", "FAILED", "REFUSED", "NEEDS_ATTENTION"];
pub const ROLLBACK_STATUSES: [&str; 4] = ["not_needed", "restored", "partial", "failed"];

/// The closed result codes; identical to `src-tauri/src/mcp_status.rs` (`tests/parity.rs` compares the two lists).
pub const STATUS_CODES: [&str; 46] = [
    "consent_bad_identifier",
    "consent_unknown",
    "consent_already_used",
    "consent_cancelled",
    "consent_expired",
    "consent_superseded",
    "consent_preview_changed",
    "consent_not_acknowledged",
    "confirmation_policy_denied",
    "consent_binding_mismatch",
    "consent_actor_mismatch",
    "mcp_proposal_bad_shape",
    "mcp_proposal_unsupported_operation",
    "mcp_proposal_mismatch",
    "mcp_proposal_not_proposable",
    "preview_stale",
    "no_reviewed_recipe",
    "not_available",
    "already_installed",
    "not_installed",
    "needs_attention",
    "busy",
    "database_unavailable",
    "artifact_not_available",
    "artifact_does_not_match_recipe",
    "artifact_format_mismatch",
    "artifact_not_authenticated_for_this_platform",
    "artifact_not_a_plain_file",
    "artifact_size_mismatch",
    "audit_unavailable",
    "audit_outcome_not_persisted",
    "post_verification_failed",
    "production_adapter_not_enabled",
    "pilot_allowance_consumed",
    "pilot_allowance_unavailable",
    "pilot_allowance_unresolved",
    "real_install_locked",
    "approval_expired",
    "injected_failure",
    "fs_access_denied",
    "fs_io",
    "installed_state_mismatch",
    "root_state_unexpected",
    "fs_other",
    "pilot_other",
    "other",
];

const ROOT_KEYS: [&str; 6] = ["schema", "source", "recordedAt", "proposal", "plan", "result"];
const PROPOSAL_KEYS: [&str; 3] = ["proposalDigest", "catalogId", "operation"];
const PLAN_KEYS: [&str; 5] = ["planReference", "toolVersion", "recipeDigest", "artifactDigest", "effectsDigest"];
const RESULT_KEYS: [&str; 6] = ["operationId", "outcome", "code", "rollbackStatus", "receiptDigest", "auditRecorded"];

/// Every reason a record is not reported, in check order. Reader failures are mapped to `STATUS_*` by [`reader_reason`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    NoStatus,
    TooLarge,
    NotJson,
    DuplicateKey,
    ShapeInvalid,
    SchemaUnsupported,
    SourceUnsupported,
    FieldInvalid,
    TimeInvalid,
    Future,
    Stale,
    ProposalMismatch,
    OperationMismatch,
    ReceiptMismatch,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::NoStatus => "NO_STATUS",
            Reason::TooLarge => "STATUS_TOO_LARGE",
            Reason::NotJson => "STATUS_NOT_JSON",
            Reason::DuplicateKey => "STATUS_DUPLICATE_KEY",
            Reason::ShapeInvalid => "STATUS_SHAPE_INVALID",
            Reason::SchemaUnsupported => "STATUS_SCHEMA_UNSUPPORTED",
            Reason::SourceUnsupported => "STATUS_SOURCE_UNSUPPORTED",
            Reason::FieldInvalid => "STATUS_FIELD_INVALID",
            Reason::TimeInvalid => "STATUS_TIME_INVALID",
            Reason::Future => "STATUS_FUTURE",
            Reason::Stale => "STATUS_STALE",
            Reason::ProposalMismatch => "STATUS_PROPOSAL_MISMATCH",
            Reason::OperationMismatch => "STATUS_OPERATION_MISMATCH",
            Reason::ReceiptMismatch => "STATUS_RECEIPT_MISMATCH",
        }
    }
}

pub const REASONS: [Reason; 14] = [
    Reason::NoStatus,
    Reason::TooLarge,
    Reason::NotJson,
    Reason::DuplicateKey,
    Reason::ShapeInvalid,
    Reason::SchemaUnsupported,
    Reason::SourceUnsupported,
    Reason::FieldInvalid,
    Reason::TimeInvalid,
    Reason::Future,
    Reason::Stale,
    Reason::ProposalMismatch,
    Reason::OperationMismatch,
    Reason::ReceiptMismatch,
];

/// The reader failure as a status reason (the same causes as the checkpoint reader, named for this file).
pub fn reader_reason(f: crate::snapshot_reader::ReadFailure) -> &'static str {
    use crate::snapshot_reader::ReadFailure as F;
    match f {
        F::Missing => "NO_STATUS",
        F::LocationUnavailable => "STATUS_LOCATION_UNAVAILABLE",
        F::PathRefused => "STATUS_PATH_REFUSED",
        F::FolderNotOwnerOnly => "STATUS_FOLDER_NOT_OWNER_ONLY",
        F::NotRegularFile => "STATUS_NOT_REGULAR_FILE",
        F::HardLinked => "STATUS_HARD_LINKED",
        F::Empty => "STATUS_EMPTY",
        F::TooLarge => "STATUS_TOO_LARGE",
        F::ChangedDuringRead => "STATUS_CHANGED_DURING_READ",
        F::ReadFailed => "STATUS_READ_FAILED",
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Record {
    schema: String,
    source: String,
    recorded_at: String,
    proposal: Proposal,
    plan: Plan,
    result: Outcome,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Proposal {
    proposal_digest: String,
    catalog_id: String,
    operation: String,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Plan {
    plan_reference: String,
    tool_version: String,
    recipe_digest: String,
    artifact_digest: String,
    effects_digest: String,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Outcome {
    operation_id: String,
    outcome: String,
    code: Option<String>,
    rollback_status: Option<String>,
    receipt_digest: Option<String>,
    audit_recorded: bool,
}

pub fn is_hex64(s: &str) -> bool {
    is_hex(s, 64)
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_catalog_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn is_label(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// T7: an outcome of `COMPLETED` or `ALREADY_APPLIED` cannot carry a rollback that ran. The desktop writer enforces the same rule.
pub fn rollback_consistent(outcome: &str, rollback_status: Option<&str>) -> bool {
    !matches!(outcome, "COMPLETED" | "ALREADY_APPLIED") || matches!(rollback_status, None | Some("not_needed"))
}

/// T7: the opaque reference of ONE operation: a digest over the selector, the plan reference and the operation id of the record.
/// A client that holds it can later ask for exactly that operation; a different operation under the same selector is a different reference.
/// It is not a secret and not an authorization: the record is same-user writable.
pub fn operation_ref(proposal_digest: &str, plan_reference: &str, operation_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"atm.mcp.operation-ref.v1\n");
    for part in [proposal_digest, plan_reference, operation_id] {
        h.update(part.as_bytes());
        h.update(b"\n");
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn fields_valid(r: &Record) -> bool {
    let p = &r.proposal;
    let plan = &r.plan;
    let res = &r.result;
    let receipt_ok = match (res.outcome.as_str(), &res.receipt_digest) {
        ("COMPLETED", Some(d)) => is_hex64(d),
        ("COMPLETED", None) => false,
        (_, None) => true,
        (_, Some(_)) => false,
    };
    is_hex64(&p.proposal_digest)
        && is_catalog_id(&p.catalog_id)
        && matches!(p.operation.as_str(), "INSTALL" | "REMOVE")
        && is_hex64(&plan.plan_reference)
        && is_label(&plan.tool_version)
        && is_hex64(&plan.recipe_digest)
        && is_hex64(&plan.artifact_digest)
        && is_hex64(&plan.effects_digest)
        && is_hex(&res.operation_id, 32)
        && OUTCOMES.contains(&res.outcome.as_str())
        && res.code.as_deref().is_none_or(|c| STATUS_CODES.contains(&c))
        && res.rollback_status.as_deref().is_none_or(|s| ROLLBACK_STATUSES.contains(&s))
        && receipt_ok
        && rollback_consistent(&res.outcome, res.rollback_status.as_deref())
}

/// The validated record as it is reported (only the closed fields above, copied).
#[derive(Debug, Clone, PartialEq)]
pub struct Reported {
    pub observation: Value,
}

/// `bytes == None` means "no file". `asked` is the caller's selector (already shape-checked). `now_unix` is whole seconds since 1970.
pub fn evaluate_status(
    bytes: Option<&[u8]>,
    asked: &str,
    now_unix: i64,
    pinned_operation: Option<&str>,
    expected_receipt: Option<&str>,
) -> Result<Reported, Reason> {
    let bytes = bytes.ok_or(Reason::NoStatus)?;
    if bytes.len() > MAX_STATUS_BYTES {
        return Err(Reason::TooLarge);
    }
    match check_frame(bytes) {
        Ok(()) => {}
        Err(Reject::NotJson) => return Err(Reason::NotJson),
        Err(Reject::DuplicateKey) => return Err(Reason::DuplicateKey),
        Err(Reject::TooDeep) => return Err(Reason::ShapeInvalid),
    }
    if nesting_depth(bytes) > MAX_DEPTH {
        return Err(Reason::ShapeInvalid);
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| Reason::NotJson)?;
    let shape_ok = keys_are(&value, &ROOT_KEYS)
        && value.get("proposal").is_some_and(|v| keys_are(v, &PROPOSAL_KEYS))
        && value.get("plan").is_some_and(|v| keys_are(v, &PLAN_KEYS))
        && value.get("result").is_some_and(|v| keys_are(v, &RESULT_KEYS));
    if !shape_ok {
        return Err(Reason::ShapeInvalid);
    }
    let r: Record = serde_json::from_value(value).map_err(|_| Reason::ShapeInvalid)?;
    if r.schema != STATUS_SCHEMA {
        return Err(Reason::SchemaUnsupported);
    }
    if r.source != SOURCE_LABEL {
        return Err(Reason::SourceUnsupported);
    }
    if !fields_valid(&r) {
        return Err(Reason::FieldInvalid);
    }
    let recorded = parse_recorded_at(&r.recorded_at).ok_or(Reason::TimeInvalid)?;
    let age = now_unix.checked_sub(recorded).ok_or(Reason::TimeInvalid)?;
    if age < 0 {
        return Err(Reason::Future);
    }
    let age_seconds = u64::try_from(age).map_err(|_| Reason::TimeInvalid)?;
    if age_seconds > MAX_AGE_SECONDS {
        return Err(Reason::Stale);
    }
    if r.proposal.proposal_digest != asked {
        return Err(Reason::ProposalMismatch);
    }
    let reference = operation_ref(&r.proposal.proposal_digest, &r.plan.plan_reference, &r.result.operation_id);
    // T7: a pinned reference names ONE operation. A later record for the same selector is a different operation, never silently reported.
    if pinned_operation.is_some_and(|pin| pin != reference) {
        return Err(Reason::OperationMismatch);
    }
    // T7: the receipt digest the caller expects must be exactly the one recorded; a record without a receipt never matches.
    if expected_receipt.is_some_and(|d| r.result.receipt_digest.as_deref() != Some(d)) {
        return Err(Reason::ReceiptMismatch);
    }
    let correlation = match (pinned_operation.is_some(), expected_receipt.is_some()) {
        (false, false) => "NOT_REQUESTED",
        (true, false) => "OPERATION_PINNED",
        (false, true) => "RECEIPT_MATCHED",
        (true, true) => "OPERATION_PINNED_AND_RECEIPT_MATCHED",
    };
    let (p, plan, res) = (r.proposal, r.plan, r.result);
    Ok(Reported {
        observation: json!({
            "source": SOURCE_LABEL,
            "operationRef": reference,
            "correlation": correlation,
            "recordedAt": r.recorded_at,
            "ageSeconds": age_seconds,
            "proposal": {"proposalDigest": p.proposal_digest, "catalogId": p.catalog_id, "operation": p.operation},
            "plan": {"planReference": plan.plan_reference, "toolVersion": plan.tool_version,
                "recipeDigest": plan.recipe_digest, "artifactDigest": plan.artifact_digest, "effectsDigest": plan.effects_digest},
            "result": {"operationId": res.operation_id, "outcome": res.outcome, "code": res.code,
                "rollbackStatus": res.rollback_status, "receiptDigest": res.receipt_digest, "auditRecorded": res.audit_recorded},
        }),
    })
}
