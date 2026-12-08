//! ATM MCP #60, S2-C1a: the ECE snapshot serializer and its atomic writer.
//!
//! WHAT THIS IS. Two separate parts, and nothing else.
//!
//! * [`build`] is a PURE function. It takes one typed `CiEvidenceReport` and an injected UTC time (Unix seconds) and returns the bytes
//!   of one snapshot in the contract `atm.ece-checkpoint-snapshot.v1` that `atm-mcp/src/snapshot.rs` (S2-C0) accepts. It reads no clock,
//!   no environment, no file and no network. The `report` member is the derived serialization of the original report. Nothing of ECE's
//!   rules is repeated here: C0 decides whether a report is consistent.
//! * [`write`] stores those bytes as ONE file, `mcp-evidence/ece-checkpoint.v1.json`, below an anchor folder the CALLER (application
//!   code) supplies. It uses `managed_fs` only. The names are compile-time constants: no UI value, no MCP value and no caller value
//!   chooses a path.
//!
//! WHAT THIS IS NOT. Since S2-C1b it is reachable ONLY through `mcp_export.rs`, which only the explicit, user-requested command
//! `export_atm_checkpoint_snapshot` calls (a test pins this). It records nothing after an assessment. It does not read the snapshot back for any consumer. The label
//! `DESKTOP_REPORTED_UNATTESTED` is exact: a same-user file can be forged, so the snapshot is neither a signature, nor an
//! attestation, nor an independent review, nor a human authorization. `recordedAt` is the time the CALLER says the assessment
//! finished; this module does not verify it against anything.
//!
//! THE WRITE STEPS (each one is a refusal point; the first failure ends the call):
//! 1. The input must be 1..=4,096 bytes. Nothing is touched before this check.
//! 2. The folder `mcp-evidence` below the anchor is opened without following links, or created owner-only. An existing folder must
//!    still be owner-only.
//! 3. A uniquely named staging file is created EXCLUSIVELY, written, flushed to stable storage and read back through the same handle.
//!    The content must equal the input. The handle is then CLOSED (Windows refuses to rename a file that is open without delete share).
//! 4. If the destination is absent, the staging file is moved there with an OS-checked no-clobber rename. If a plain single-link file
//!    is there, that exact identity is replaced. Anything else (folder, link, hard-linked file) is refused and left untouched.
//! 5. The destination is read back once more and compared.
//!
//! WHAT FAILURE MEANS. A [`Failure`] says which step failed. After a failure in steps 1 to 4 the OS refused the move or the replace,
//! so this module did not replace the destination; it does NOT re-verify the destination after such a failure. After
//! [`WriteError::PublishedMismatch`] or [`WriteError::PublishedUnreadable`] the new file WAS moved into place and its content is not
//! known to be the input: the module does not roll back. The staging file is removed only when its identity is still the one this call
//! created; if that removal fails, `staging_left_behind` is true. This module never lists or removes any other file.
//!
//! WHAT IS NOT GUARANTEED. Atomicity means a reader sees the old file or the new file, not a mix. The directory entry is flushed only
//! best effort (see [`Written::directory_flushed`]). A same-user process can change the destination in the microseconds between the
//! identity check and the rename (documented for `managed_fs` on both platforms). On Windows a replaced file is gone; only macOS can
//! keep the displaced old file ([`Written::ReplacedOldKept`], under its staging name).
#![allow(dead_code)] // the test seam and some error payloads are read only by tests; S2-C1b (`mcp_export.rs`) is the one caller

use crate::{
    ece_ci::CiEvidenceReport,
    managed_fs::{Dir, Expect, FsError, Identity, Kind, ReplaceOutcome},
};
use serde::Serialize;

/// The accepted C0 contract (`atm-mcp/src/snapshot.rs`). A test compares these values with that file's text.
pub const SNAPSHOT_SCHEMA: &str = "atm.ece-checkpoint-snapshot.v1";
pub const SOURCE_LABEL: &str = "DESKTOP_REPORTED_UNATTESTED";
/// C0 refuses larger input; so does the writer, before it creates anything.
pub const MAX_SNAPSHOT_BYTES: usize = 4096;
/// C0 reads `YYYY-MM-DDTHH:MM:SSZ` in the years 2026 to 2100 only: 2026-01-01T00:00:00Z and 2100-12-31T23:59:59Z.
pub const MIN_RECORDED_AT_UNIX: i64 = 1_767_225_600;
pub const MAX_RECORDED_AT_UNIX: i64 = 4_133_980_799;

/// Fixed names. All pass `managed_fs::valid_name`.
pub const SNAPSHOT_DIR: &str = "mcp-evidence";
pub const SNAPSHOT_FILE: &str = "ece-checkpoint.v1.json";
const STAGE_PREFIX: &str = "stage-";
const STAGE_SUFFIX: &str = ".tmp";

// ---------------------------------------------------------------------------------------------------------------------
// Part 1: the pure builder
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildError {
    /// The time is outside 2026-01-01T00:00:00Z to 2100-12-31T23:59:59Z, which is all that C0 can read.
    TimestampInvalid,
    Serialize,
    /// The bytes would be longer than [`MAX_SNAPSHOT_BYTES`].
    TooLarge,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot<'a> {
    schema: &'static str,
    source: &'static str,
    recorded_at: String,
    report: &'a CiEvidenceReport,
}

/// The snapshot bytes for one report. `recorded_at_unix_seconds` is the injected completion time of the assessment.
pub fn build(report: &CiEvidenceReport, recorded_at_unix_seconds: i64) -> Result<Vec<u8>, BuildError> {
    if !(MIN_RECORDED_AT_UNIX..=MAX_RECORDED_AT_UNIX).contains(&recorded_at_unix_seconds) {
        return Err(BuildError::TimestampInvalid);
    }
    let moment = chrono::DateTime::from_timestamp(recorded_at_unix_seconds, 0).ok_or(BuildError::TimestampInvalid)?;
    let snapshot =
        Snapshot { schema: SNAPSHOT_SCHEMA, source: SOURCE_LABEL, recorded_at: moment.format("%Y-%m-%dT%H:%M:%SZ").to_string(), report };
    let bytes = serde_json::to_vec(&snapshot).map_err(|_| BuildError::Serialize)?;
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err(BuildError::TooLarge);
    }
    Ok(bytes)
}

// ---------------------------------------------------------------------------------------------------------------------
// Part 2: the atomic writer
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteError {
    /// Empty, or longer than [`MAX_SNAPSHOT_BYTES`]. Nothing was touched.
    InvalidInput,
    /// The folder could not be opened or created (a link there is [`FsError::Link`]).
    Folder(FsError),
    /// The folder exists but is not owner-only. It is not used and not changed.
    FolderNotOwnerOnly,
    /// The staging file could not be created, written, flushed or read.
    Stage(FsError),
    /// The staging file did not hold exactly the input after the flush.
    StageMismatch,
    /// The destination is not a plain single-link file (or could not be inspected): nothing was moved.
    DestinationRefused(FsError),
    /// The move or the replace was refused or failed.
    Publish(FsError),
    /// The new file was moved into place, but reading it back failed. Its content is unknown; no rollback was made.
    PublishedUnreadable(FsError),
    /// The new file was moved into place, but it does not hold exactly the input. No rollback was made.
    PublishedMismatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure {
    pub error: WriteError,
    /// True when a staging file created by this call is still in the folder (its removal failed).
    pub staging_left_behind: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOutcome {
    /// There was no snapshot; the new file was moved in with a no-clobber rename.
    Created,
    /// A plain file was there; the new file replaced exactly that file.
    Replaced,
    /// Replaced, but the displaced old file could not be removed. It is still in the folder under THIS CALL'S staging name. It is not
    /// deleted by this module and it is not restored.
    ReplacedOldKept,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub outcome: WriteOutcome,
    /// Whether the platform accepted the best-effort flush of the folder entry.
    pub directory_flushed: bool,
}

/// What `DisplacedKept` means for the caller: the replacement DID happen. It is never reported as a failure or as a rollback.
pub fn outcome_of_replace(r: ReplaceOutcome) -> WriteOutcome {
    match r {
        ReplaceOutcome::Done => WriteOutcome::Replaced,
        ReplaceOutcome::DisplacedKept => WriteOutcome::ReplacedOldKept,
    }
}

/// Stores `bytes` as the one snapshot file below `anchor`. See the module text for every step and every limit.
pub fn write(anchor: &Dir, bytes: &[u8]) -> Result<Written, Failure> {
    if bytes.is_empty() || bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err(Failure { error: WriteError::InvalidInput, staging_left_behind: false });
    }
    let folder = open_folder(anchor).map_err(|error| Failure { error, staging_left_behind: false })?;
    let stage_name = format!("{STAGE_PREFIX}{}{STAGE_SUFFIX}", uuid::Uuid::new_v4().simple());

    let staged = match stage_file(&folder, &stage_name, bytes) {
        Ok(identity) => identity,
        Err((created, error)) => return Err(Failure { error, staging_left_behind: remove_own_stage(&folder, &stage_name, created) }),
    };
    let outcome = match publish(&folder, &stage_name, staged) {
        Ok(outcome) => outcome,
        Err(error) => return Err(Failure { error, staging_left_behind: remove_own_stage(&folder, &stage_name, Some(staged)) }),
    };

    // The new file is in place. From here on there is no rollback.
    let published = folder
        .read_file(SNAPSHOT_FILE, MAX_SNAPSHOT_BYTES as u64)
        .map_err(|e| Failure { error: WriteError::PublishedUnreadable(e), staging_left_behind: false })?;
    if published != bytes || fault::take(fault::Fault::PublishedMismatch) {
        return Err(Failure { error: WriteError::PublishedMismatch, staging_left_behind: false });
    }
    Ok(Written { outcome, directory_flushed: folder.sync() })
}

fn open_folder(anchor: &Dir) -> Result<Dir, WriteError> {
    let folder = match anchor.child(SNAPSHOT_DIR) {
        Ok(d) => d,
        Err(FsError::NotFound) => anchor.create_owner_only_child(SNAPSHOT_DIR).map_err(WriteError::Folder)?,
        Err(e) => return Err(WriteError::Folder(e)),
    };
    if !folder.is_owner_only() {
        return Err(WriteError::FolderNotOwnerOnly);
    }
    Ok(folder)
}

/// Creates, fills, flushes and verifies the staging file, then closes it. On failure the identity of the file this call created (if
/// any) is returned too, so that exactly that file can be removed.
fn stage_file(folder: &Dir, name: &str, bytes: &[u8]) -> Result<Identity, (Option<Identity>, WriteError)> {
    let mut file = folder.create_file(name).map_err(|e| (None, WriteError::Stage(e)))?;
    let identity = file.stat().map_err(|e| (None, WriteError::Stage(e)))?.identity;
    let fail = |e: FsError| (Some(identity), WriteError::Stage(e));

    fault::check(fault::Fault::Write).map_err(fail)?;
    file.write_all(bytes).map_err(fail)?;
    fault::check(fault::Fault::Sync).map_err(fail)?;
    file.sync_all().map_err(fail)?;
    let back = file.read_bounded(MAX_SNAPSHOT_BYTES as u64).map_err(fail)?;
    if back != bytes || fault::take(fault::Fault::StageMismatch) {
        return Err((Some(identity), WriteError::StageMismatch));
    }
    // `file` is dropped here: the handle is closed before any rename or removal.
    Ok(identity)
}

fn publish(folder: &Dir, stage_name: &str, staged: Identity) -> Result<WriteOutcome, WriteError> {
    let current = folder.stat(SNAPSHOT_FILE).map_err(WriteError::DestinationRefused)?;
    match current {
        None => {
            folder.move_file(stage_name, folder, SNAPSHOT_FILE, Some(staged)).map(|()| WriteOutcome::Created).map_err(WriteError::Publish)
        }
        Some(old) if old.kind == Kind::File && old.links == 1 => folder
            .replace_owned_file(stage_name, folder, SNAPSHOT_FILE, staged, old.identity)
            .map(outcome_of_replace)
            .map_err(WriteError::Publish),
        Some(old) => Err(WriteError::DestinationRefused(match (old.kind, old.links) {
            (Kind::Link, _) => FsError::Link,
            (Kind::File, _) => FsError::Changed,
            _ => FsError::NotFile,
        })),
    }
}

/// Removes the staging file this call created, if it is still exactly that file. Returns whether it is STILL there.
fn remove_own_stage(folder: &Dir, name: &str, created: Option<Identity>) -> bool {
    let Some(identity) = created else {
        return false;
    };
    match folder.remove_file_verified(name, &Expect { identity: Some(identity), size: None, sha256: None }) {
        Ok(()) | Err(FsError::NotFound) => false,
        Err(_) => true,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Test seam. `managed_fs::hook` can act at the rename step only; it cannot make a write, a flush or a read-back fail. These faults can.
// They exist in test builds only and change nothing in `managed_fs`.
// ---------------------------------------------------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod fault {
    use crate::managed_fs::FsError;
    use std::cell::Cell;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Fault {
        Write,
        Sync,
        StageMismatch,
        PublishedMismatch,
    }

    thread_local! {
        static ARMED: Cell<Option<Fault>> = const { Cell::new(None) };
    }

    pub fn arm(f: Fault) {
        ARMED.with(|a| a.set(Some(f)));
    }

    pub fn clear() {
        ARMED.with(|a| a.set(None));
    }

    pub fn take(f: Fault) -> bool {
        ARMED.with(|a| {
            if a.get() == Some(f) {
                a.set(None);
                true
            } else {
                false
            }
        })
    }

    pub fn check(f: Fault) -> Result<(), FsError> {
        if take(f) {
            Err(FsError::Io)
        } else {
            Ok(())
        }
    }
}

#[cfg(not(test))]
mod fault {
    use crate::managed_fs::FsError;

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum Fault {
        Write,
        Sync,
        StageMismatch,
        PublishedMismatch,
    }

    #[inline(always)]
    pub fn take(_f: Fault) -> bool {
        false
    }

    #[inline(always)]
    pub fn check(_f: Fault) -> Result<(), FsError> {
        Ok(())
    }
}
