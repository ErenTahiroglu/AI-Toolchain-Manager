//! MVP C (#61) bridge, the safe part: an MCP install proposal (`atm-mcp` tool `atm_install_proposal_v1`) may be carried into the
//! desktop installation preview by its digest, and nothing more.
//!
//! The MCP server only names WHAT is proposed: one catalog id, its kind, the embedded catalog data digest, the platform and the
//! operation. It holds no recipe, artifact, path or approval. The desktop recomputes that digest here from its OWN catalog and the
//! entry it resolved; a different digest (another tool, another operation, other catalog data, another platform) refuses the preview.
//! When it matches, the digest becomes part of the preview content, so the person's single-use confirmation ([`crate::consent`]) is
//! bound to it together with everything the desktop preview already binds (version, recipe, artifact digest, effects, plan, offer,
//! expiry). The proposal never authorizes anything: it cannot open a preview by itself, cannot confirm one, and does not change which
//! recipes, artifacts or gates exist (in a release build the supply is empty, so every preview is refused before this check matters).

use crate::approval::Action;
use serde_json::json;
use sha2::{Digest, Sha256};

pub const SCHEMA: &str = "atm.mcp.install_proposal.v1";
/// The only platform name the MCP server reports as supported (its build target); every other desktop platform is `"other"`.
pub const MCP_TARGET_MSVC: &str = "x86_64-pc-windows-msvc";

/// SHA-256 over the seven catalog data files, framed exactly like `atm-mcp/src/catalog.rs` (name, NUL, length as u64 LE, bytes).
pub fn catalog_data_sha256() -> String {
    let mut h = Sha256::new();
    for (name, raw) in crate::catalog::data_files() {
        h.update(name.as_bytes());
        h.update([0]);
        h.update((raw.len() as u64).to_le_bytes());
        h.update(raw.as_bytes());
    }
    hex(&h.finalize())
}

/// The MCP platform name for a desktop plan platform (`windows-x64` | `macos-arm64`).
pub fn mcp_platform(desktop_platform: &str) -> &'static str {
    if desktop_platform == "windows-x64" {
        MCP_TARGET_MSVC
    } else {
        "other"
    }
}

/// The MCP operation for a desktop action. An update has no MCP proposal (fails closed).
pub fn operation(action: Action) -> Option<&'static str> {
    match action {
        Action::Install => Some("INSTALL"),
        Action::Uninstall => Some("REMOVE"),
        Action::Update => None,
    }
}

/// The digest `atm-mcp` `tools::proposal_digest` computes for the same inputs. Keys are written in sorted order, so the compact text is
/// the same whether or not `serde_json` preserves insertion order.
pub fn proposal_digest(catalog_id: &str, kind: &str, catalog_data_sha256: &str, platform: &str, operation: &str) -> String {
    let canonical = json!({"operation": operation, "schema": SCHEMA, "target": {
        "catalogDataSha256": catalog_data_sha256, "catalogId": catalog_id, "kind": kind, "platform": platform}})
    .to_string();
    hex(&Sha256::digest(canonical.as_bytes()))
}

/// Shape check only: 64 lower-case hex characters.
pub fn is_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Why a carried MCP proposal digest was refused (closed list; every one means "nothing was offered").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mismatch {
    BadShape,
    /// The id is not in the embedded public catalog data (a user entry, a pilot entry such as `jq`), so no MCP server could have
    /// proposed it. Synthetic test ids are the only exception, and only in test / `synthetic-pilot` builds.
    NotProposable,
    UnsupportedOperation,
    DifferentProposal,
}

impl Mismatch {
    pub fn code(self) -> &'static str {
        match self {
            Mismatch::BadShape => "mcp_proposal_bad_shape",
            Mismatch::NotProposable => "mcp_proposal_not_proposable",
            Mismatch::UnsupportedOperation => "mcp_proposal_unsupported_operation",
            Mismatch::DifferentProposal => "mcp_proposal_mismatch",
        }
    }
}

/// Recomputes the proposal for what the desktop resolved and compares it with the carried digest.
pub fn check(carried: &str, catalog_id: &str, kind: &str, desktop_platform: &str, action: Action) -> Result<(), Mismatch> {
    if !is_digest(carried) {
        return Err(Mismatch::BadShape);
    }
    let op = operation(action).ok_or(Mismatch::UnsupportedOperation)?;
    match crate::catalog::embedded_kind(catalog_id) {
        // the database row must still say what the embedded data says
        Some(embedded) if embedded != kind => return Err(Mismatch::DifferentProposal),
        Some(_) => {}
        None if synthetic_test_id(catalog_id) => {}
        None => return Err(Mismatch::NotProposable),
    }
    let expected = proposal_digest(catalog_id, kind, &catalog_data_sha256(), mcp_platform(desktop_platform), op);
    if expected == carried {
        Ok(())
    } else {
        Err(Mismatch::DifferentProposal)
    }
}

/// Synthetic test ids are proposable only in test and `synthetic-pilot` builds (never in a release or `jq-pilot` build).
#[cfg(any(test, feature = "synthetic-pilot"))]
fn synthetic_test_id(catalog_id: &str) -> bool {
    catalog_id.starts_with("synthetic-")
}

#[cfg(not(any(test, feature = "synthetic-pilot")))]
fn synthetic_test_id(_catalog_id: &str) -> bool {
    false
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
