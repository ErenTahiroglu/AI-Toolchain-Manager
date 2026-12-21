//! RT-07: the desktop's latest MCP proposal status record, `mcp-evidence/proposal-status.v1.json`.
//!
//! WHAT THIS IS. After a person confirms, in the desktop app, a preview that carries an MCP proposal selector, the desktop states what
//! happened in one small closed record. The MCP tool `atm_proposal_status_v1` (`atm-mcp/src/status.rs`) reads it with the RT-02 reader.
//! Contract: `docs/mcp60/RT07_PROPOSAL_STATUS_DESIGN.md`.
//!
//! * [`build`] is PURE: closed fields in, compact JSON bytes out (fixed key order, at most 4096 bytes). Every field is checked again
//!   here, so a record that the MCP validator would refuse is never written.
//! * [`publish`] stores the bytes through the C1a writer (`mcp_snapshot::write_file`, `EvidenceFile::ProposalStatus`), one write at a
//!   time in this process.
//!
//! WHERE IT WRITES (review B1). Only to a [`Target`] that TEST code supplies. Production builds have no way to set one, so a release,
//! `synthetic-pilot` or `jq-pilot` build never writes this file and answers `NOT_WRITTEN_IN_THIS_BUILD`. So no automatic write can reach
//! the owner's real profile. In this build only synthetic operations can produce a record at all, and only in the CI end-to-end test.
//!
//! WHAT IT IS NOT. The record is `DESKTOP_REPORTED_UNATTESTED`: any program of the same user can write the same file. It is not
//! cryptographic evidence, not a human authorization and not an independent observation of the managed folder. The selector names what
//! was proposed; it never authorizes anything. The `planReference` is the preview digest: content-addressed, so the same plan gives the
//! same reference again; the random `operationId` tells one confirmation from another.

use crate::{
    consent::Binding,
    install_flow::InstallResult,
    managed_fs::Dir,
    mcp_snapshot::{self, EvidenceFile, Publication, Slot, MAX_RECORDED_AT_UNIX, MAX_SNAPSHOT_BYTES, MIN_RECORDED_AT_UNIX},
};
use serde::Serialize;
use std::sync::Mutex;

pub const STATUS_SCHEMA: &str = "atm.mcp.proposal-status.v1";
pub const SOURCE_LABEL: &str = "DESKTOP_REPORTED_UNATTESTED";
pub const OUTCOMES: [&str; 5] = ["COMPLETED", "ALREADY_APPLIED", "FAILED", "REFUSED", "NEEDS_ATTENTION"];
pub const ROLLBACK_STATUSES: [&str; 4] = ["not_needed", "restored", "partial", "failed"];

/// The closed list of result codes a record may carry (review N1). Identical to `atm-mcp/src/status.rs` `STATUS_CODES` (a parity test
/// compares them). A desktop code outside the list is written as its family (`installed_state_mismatch`, `root_state_unexpected`,
/// `fs_other`, `pilot_other`) or as `other`. No caller text reaches the record.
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

/// The closed code for a desktop code (see [`STATUS_CODES`]).
pub fn closed_code(code: &str) -> &'static str {
    if code == "Busy" {
        return "busy";
    }
    if let Some(c) = STATUS_CODES.iter().find(|c| **c == code) {
        return c;
    }
    if code.starts_with("installed_") || code == "pointer_unreadable" {
        "installed_state_mismatch"
    } else if code.starts_with("root_") {
        "root_state_unexpected"
    } else if code.starts_with("fs_") {
        "fs_other"
    } else if code.starts_with("pilot_") {
        "pilot_other"
    } else {
        "other"
    }
}

/// The closed fields of one record, before serialization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusInput {
    pub proposal_digest: String,
    pub catalog_id: String,
    /// `INSTALL` | `REMOVE`
    pub operation: &'static str,
    pub plan_reference: String,
    pub tool_version: String,
    pub recipe_digest: String,
    pub artifact_digest: String,
    pub effects_digest: String,
    /// 32 lower-case hex: random per confirmation, never derived from anything local.
    pub operation_id: String,
    /// One of [`OUTCOMES`].
    pub outcome: &'static str,
    pub code: Option<&'static str>,
    pub rollback_status: Option<&'static str>,
    /// The receipt's own digest; only for `COMPLETED`.
    pub receipt_digest: Option<String>,
    pub audit_recorded: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Record<'a> {
    schema: &'static str,
    source: &'static str,
    recorded_at: String,
    proposal: ProposalPart<'a>,
    plan: PlanPart<'a>,
    result: ResultPart<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProposalPart<'a> {
    proposal_digest: &'a str,
    catalog_id: &'a str,
    operation: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanPart<'a> {
    plan_reference: &'a str,
    tool_version: &'a str,
    recipe_digest: &'a str,
    artifact_digest: &'a str,
    effects_digest: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResultPart<'a> {
    operation_id: &'a str,
    outcome: &'static str,
    code: Option<&'static str>,
    rollback_status: Option<&'static str>,
    receipt_digest: Option<&'a str>,
    audit_recorded: bool,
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

/// Why [`build`] refused (nothing is written then).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildError {
    FieldInvalid,
    TimeOutOfRange,
    TooLarge,
}

/// T7: an outcome of `COMPLETED` or `ALREADY_APPLIED` cannot carry a rollback that ran. The MCP reader enforces the same rule
/// (`atm-mcp/src/status.rs`, pinned by `atm-mcp/tests/parity.rs`).
pub fn rollback_consistent(outcome: &str, rollback_status: Option<&str>) -> bool {
    !matches!(outcome, "COMPLETED" | "ALREADY_APPLIED") || matches!(rollback_status, None | Some("not_needed"))
}

fn valid(i: &StatusInput) -> bool {
    let receipt_ok = match (i.outcome, &i.receipt_digest) {
        ("COMPLETED", Some(d)) => is_hex(d, 64),
        ("COMPLETED", None) | (_, Some(_)) => false,
        (_, None) => true,
    };
    is_hex(&i.proposal_digest, 64)
        && is_catalog_id(&i.catalog_id)
        && matches!(i.operation, "INSTALL" | "REMOVE")
        && is_hex(&i.plan_reference, 64)
        && is_label(&i.tool_version)
        && is_hex(&i.recipe_digest, 64)
        && is_hex(&i.artifact_digest, 64)
        && is_hex(&i.effects_digest, 64)
        && is_hex(&i.operation_id, 32)
        && OUTCOMES.contains(&i.outcome)
        && i.code.is_none_or(|c| STATUS_CODES.contains(&c))
        && i.rollback_status.is_none_or(|s| ROLLBACK_STATUSES.contains(&s))
        && rollback_consistent(i.outcome, i.rollback_status)
        && receipt_ok
}

/// Compact JSON in the fixed key order of the contract. `recorded_at_unix` is whole seconds since 1970 (UTC), injected.
pub fn build(i: &StatusInput, recorded_at_unix: i64) -> Result<Vec<u8>, BuildError> {
    if !valid(i) {
        return Err(BuildError::FieldInvalid);
    }
    if !(MIN_RECORDED_AT_UNIX..=MAX_RECORDED_AT_UNIX).contains(&recorded_at_unix) {
        return Err(BuildError::TimeOutOfRange);
    }
    let recorded_at =
        chrono::DateTime::from_timestamp(recorded_at_unix, 0).ok_or(BuildError::TimeOutOfRange)?.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let record = Record {
        schema: STATUS_SCHEMA,
        source: SOURCE_LABEL,
        recorded_at,
        proposal: ProposalPart { proposal_digest: &i.proposal_digest, catalog_id: &i.catalog_id, operation: i.operation },
        plan: PlanPart {
            plan_reference: &i.plan_reference,
            tool_version: &i.tool_version,
            recipe_digest: &i.recipe_digest,
            artifact_digest: &i.artifact_digest,
            effects_digest: &i.effects_digest,
        },
        result: ResultPart {
            operation_id: &i.operation_id,
            outcome: i.outcome,
            code: i.code,
            rollback_status: i.rollback_status,
            receipt_digest: i.receipt_digest.as_deref(),
            audit_recorded: i.audit_recorded,
        },
    };
    let bytes = serde_json::to_vec(&record).map_err(|_| BuildError::FieldInvalid)?;
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err(BuildError::TooLarge);
    }
    Ok(bytes)
}

/// The record for one confirmed, MCP-bound preview and the desktop's answer to it. `None` when the preview carried no selector or the
/// action has no MCP operation (an update).
pub fn input_for(b: &Binding, r: &InstallResult, operation_id: &str) -> Option<StatusInput> {
    let proposal_digest = b.mcp_proposal_digest.clone()?;
    let operation = crate::mcp_proposal::operation(b.action)?;
    let outcome = match r.outcome.as_str() {
        "completed" => "COMPLETED",
        "already_applied" => "ALREADY_APPLIED",
        "failed" => "FAILED",
        "refused" => "REFUSED",
        _ => "NEEDS_ATTENTION",
    };
    let receipt_digest = if outcome == "COMPLETED" { r.receipt.as_ref().map(|x| x.receipt_digest.clone()) } else { None };
    Some(StatusInput {
        proposal_digest,
        catalog_id: b.tool_id.clone(),
        operation,
        plan_reference: b.preview_digest.clone(),
        tool_version: b.version.clone(),
        recipe_digest: b.recipe_digest.clone(),
        artifact_digest: b.artifact_sha256.clone(),
        effects_digest: b.effects_digest.clone(),
        operation_id: operation_id.to_string(),
        outcome,
        code: r.code.as_deref().map(closed_code),
        rollback_status: r.rollback.as_ref().map(|x| ROLLBACK_STATUSES.iter().copied().find(|s| *s == x.status).unwrap_or("failed")),
        receipt_digest,
        audit_recorded: r.audit_recorded,
    })
}

/// Where a test lets the record be written. Production code cannot build one (see the module text), hence the allowance.
///
/// R3.3 (R31-01): the application folder is an OPEN, already verified [`Dir`] handle, never a path. [`publish`] writes through that handle
/// (`mcp_snapshot::write_file` opens `mcp-evidence` relative to it), so a folder that is renamed, replaced or restored at the same name after
/// the caller verified it cannot receive the record. The handle sits behind a mutex only so that the target stays `Sync`.
#[cfg_attr(not(test), allow(dead_code))]
pub struct Target {
    /// The application folder (the anchor below which `mcp-evidence` lives), open.
    pub anchor: Mutex<Dir>,
    pub slot: Slot,
}

impl Target {
    /// The only constructor: takes the verified handle itself.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn bound(anchor: Dir, slot: Slot) -> Target {
        Target { anchor: Mutex::new(anchor), slot }
    }
}

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Target").field("slot", &self.slot).finish_non_exhaustive()
    }
}

/// What the person is told about the record (review M4: the C1a publication states, never folded into "written").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StatusWrite {
    Written,
    /// Nothing changed at the name (the previous record, if any, is still there).
    NotWritten,
    /// The new file may or may not be in place.
    StateUncertain,
    /// The previous record was moved aside and could not be put back: there may be no record now.
    PreviousDisplaced,
    /// This build never writes the record (release, `synthetic-pilot` and `jq-pilot` builds).
    NotWrittenInThisBuild,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatusView {
    pub write: StatusWrite,
    /// The same random id as in the record, so the person can match the MCP answer to this confirmation.
    pub operation_id: String,
}

/// One record write at a time in this process (two confirmations for different tools may finish together).
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Stores the bytes at the target. Never changes the answer's outcome or audit flag; only reports what happened to the record.
pub fn publish(target: Option<&Target>, bytes: &[u8]) -> StatusWrite {
    let Some(target) = target else { return StatusWrite::NotWrittenInThisBuild };
    let _one = WRITE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let anchor = target.anchor.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match mcp_snapshot::write_file(&anchor, EvidenceFile::ProposalStatus, target.slot, bytes) {
        Ok(_) => StatusWrite::Written,
        Err(f) => match f.publication {
            Publication::NotPublished => StatusWrite::NotWritten,
            Publication::PreviousDisplaced => StatusWrite::PreviousDisplaced,
            Publication::Published | Publication::Uncertain => StatusWrite::StateUncertain,
        },
    }
}
