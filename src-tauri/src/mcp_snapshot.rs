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
//! WHAT THIS IS NOT. Since S2-C1b the checkpoint snapshot is reachable ONLY through `mcp_export.rs`, which only the explicit,
//! user-requested command `export_atm_checkpoint_snapshot` calls (a test pins this). RT-07 adds ONE more caller, `mcp_status.rs`, for the
//! second closed file (`EvidenceFile::ProposalStatus`); it writes only to an anchor that test code supplies (see that module). It records nothing after an assessment. It does not read the snapshot back for any consumer. The label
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
//!    is there, exactly that identity is replaced (see THE RESERVED SLOT). Anything else (folder, link, hard-linked file) is refused and
//!    left untouched.
//! 5. The destination is read back once more and compared.
//!
//! THE RESERVED SLOT (RT-03). `mcp-evidence/ece-checkpoint.v1.json` is ATM's reserved slot: the folder is created owner-only by ATM and
//! the name is fixed. A replacement acts only on the identity checked before it, never on "whatever has the name now":
//! * macOS exchanges the two names atomically (`RENAME_SWAP`), then checks what was displaced and what moved in, and swaps back if
//!   either is wrong. A reader always sees the old or the new file.
//! * Windows cannot pin a destination against replacement (a file opened without delete sharing cannot be replaced). So ATM does NOT
//!   use a name-based replace there. Step 4a moves the checked old file aside to a temporary name through the handle whose identity
//!   was verified; step 4b moves the new file into the now free name with the no-clobber rename (the OS refuses if anything appeared);
//!   step 4c deletes the moved-aside file by its verified identity. If 4b fails, the old file is moved back by identity. LIMIT: between
//!   4a and 4b a reader can find no file for a moment (the MCP server then reports that nothing was exported). A file that another
//!   process put at the name is never displaced and never deleted.
//!
//! WHAT FAILURE MEANS. A [`Failure`] says which step failed and what is known about the slot ([`Publication`]): nothing changed; the
//! previous record was moved aside and could not be put back; the new file is in place; or the final state is not known. A message
//! that says "the previous record did not change" is used only for [`Publication::NotPublished`]. After [`WriteError::PublishedMismatch`]
//! or [`WriteError::PublishedUnreadable`] the new file WAS moved into place and its content is not known to be the input: the module
//! does not roll back. The staging file is removed only when its identity is known and is still the one this call created; when that is
//! not possible (removal failed, identity never read, or the final state is uncertain), `staging_left_behind` is true. This module
//! never lists the folder and never removes a file whose identity it did not check.
//!
//! WHAT IS NOT GUARANTEED. The directory entry is flushed only best effort (see [`Written::directory_flushed`]). The snapshot is not
//! authenticated: a same-user process can write the same file.
#![allow(dead_code)] // the test seam and some error payloads are read only by tests; S2-C1b (`mcp_export.rs`) is the one caller

#[cfg(windows)]
use crate::managed_fs::Expect;
use crate::{
    ece_ci::CiEvidenceReport,
    managed_fs::{Dir, FsError, Identity, Kind, MoveFailure, MoveState, ReplaceOutcome},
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
/// RT-07: the desktop's latest MCP proposal status record (`crate::mcp_status`). Same folder, same writer, same reader in `atm-mcp`.
pub const STATUS_FILE: &str = "proposal-status.v1.json";

/// The closed set of files this writer may store. It mirrors `atm-mcp/src/snapshot_reader.rs` `EvidenceFile` (a parity test compares the
/// names). No caller value chooses a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceFile {
    CheckpointSnapshot,
    ProposalStatus,
}

impl EvidenceFile {
    pub fn name(self) -> &'static str {
        match self {
            EvidenceFile::CheckpointSnapshot => SNAPSHOT_FILE,
            EvidenceFile::ProposalStatus => STATUS_FILE,
        }
    }
}

/// What the writer may do with a file that is already at the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Replace exactly the checked plain file (THE RESERVED SLOT below).
    ReplaceOwn,
    /// RT-07 E2E: never replace. An existing entry of any kind is refused (`DestinationRefused(Exists)`) and left untouched, so this mode
    /// never moves aside or deletes a file that it did not create.
    CreateOnly,
}
/// R2-03: how many staging or moved-aside entries may stay in the evidence folder before a new export is refused. Such entries are kept,
/// never deleted by a name check. 32 is a conservative author choice, not an owner policy.
pub const MAX_RETAINED: usize = 32;
const STAGE_PREFIX: &str = "stage-";
const STAGE_SUFFIX: &str = ".tmp";
/// Windows only: the temporary name of the moved-aside previous record during a replacement (step 4a).
#[cfg_attr(not(windows), allow(dead_code))]
const ASIDE_PREFIX: &str = "previous-";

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
    /// R2-08 (Windows): the new file was moved into place, but its owner or its DACL is not the owner-only form that the reader requires.
    /// No rollback was made; the file is not to be trusted and is not readable by the MCP server.
    PublishedFileNotOwnerOnly,
    /// R2-03: the folder already holds [`MAX_RETAINED`] or more staging or moved-aside entries that this module keeps and never deletes by
    /// guess. Nothing was created. A person removes the leftovers they have checked.
    RetainedLimit,
}

/// What is known about the snapshot name after a failure (RT-03).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Publication {
    /// Nothing at the snapshot name was changed by this call.
    NotPublished,
    /// Windows only: the previous record was moved aside (step 4a), the new file could not be moved in, and moving the previous record
    /// back failed. The previous record is in the folder under a temporary name; the snapshot name is empty or holds another item.
    PreviousDisplaced,
    /// The new file was moved into place (the failure came after the move).
    Published,
    /// A rename happened or may have happened and could not be verified or undone. The final state is not known.
    Uncertain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure {
    pub error: WriteError,
    /// True when a staging file created by this call is, or may be, still in the folder.
    pub staging_left_behind: bool,
    pub publication: Publication,
    /// True when a previous record is kept in the folder under a temporary name (after [`Publication::PreviousDisplaced`], or after a
    /// replacement whose displaced old file could not be removed and a later step failed).
    pub displaced_kept: bool,
}

impl Failure {
    /// A failure before anything was moved.
    pub fn before_publication(error: WriteError, staging_left_behind: bool) -> Failure {
        Failure { error, staging_left_behind, publication: Publication::NotPublished, displaced_kept: false }
    }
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
#[cfg_attr(not(test), allow(dead_code))]
pub fn outcome_of_replace(r: ReplaceOutcome) -> WriteOutcome {
    match r {
        ReplaceOutcome::Done => WriteOutcome::Replaced,
        ReplaceOutcome::DisplacedKept => WriteOutcome::ReplacedOldKept,
    }
}

/// Stores `bytes` as the one snapshot file below `anchor`. See the module text for every step and every limit.
pub fn write(anchor: &Dir, bytes: &[u8]) -> Result<Written, Failure> {
    write_file(anchor, EvidenceFile::CheckpointSnapshot, Slot::ReplaceOwn, bytes)
}

/// The same steps for one of the closed evidence files. `Slot::CreateOnly` refuses any existing entry at the name.
pub fn write_file(anchor: &Dir, file: EvidenceFile, slot: Slot, bytes: &[u8]) -> Result<Written, Failure> {
    let name = file.name();
    if bytes.is_empty() || bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err(Failure::before_publication(WriteError::InvalidInput, false));
    }
    let folder = open_folder(anchor).map_err(|error| Failure::before_publication(error, false))?;
    match retained_count(&folder) {
        Ok(n) if n < MAX_RETAINED => {}
        Ok(_) => return Err(Failure::before_publication(WriteError::RetainedLimit, false)),
        Err(e) => return Err(Failure::before_publication(WriteError::Stage(e), false)),
    }
    // A destination that would be refused leaves nothing behind: the refusal comes before any staging file exists.
    destination_state(&folder, name, slot).map_err(|error| Failure::before_publication(error, false))?;
    let stage_name = format!("{STAGE_PREFIX}{}{STAGE_SUFFIX}", uuid::Uuid::new_v4().simple());

    let staged = match stage_file(&folder, &stage_name, bytes) {
        Ok(identity) => identity,
        Err((created, error)) => return Err(Failure::before_publication(error, remove_own_stage(&folder, &stage_name, created))),
    };
    let outcome = match publish(&folder, &stage_name, staged, name, slot) {
        Ok(outcome) => outcome,
        Err(PublishFailure { error, publication }) => {
            let staging_left_behind = match publication {
                // the staging file is still under its own name: remove exactly it
                Publication::NotPublished | Publication::PreviousDisplaced => remove_own_stage(&folder, &stage_name, Staged::Known(staged)),
                // not known where it is: never touch a file by guess
                Publication::Published | Publication::Uncertain => true,
            };
            let displaced_kept = publication == Publication::PreviousDisplaced;
            return Err(Failure { error, staging_left_behind, publication, displaced_kept });
        }
    };

    // The new file is in place. From here on there is no rollback, and a kept old file stays reported.
    let after = |error: WriteError| Failure {
        error,
        staging_left_behind: false,
        publication: Publication::Published,
        displaced_kept: outcome == WriteOutcome::ReplacedOldKept,
    };
    // R2-08 (Windows): the reader refuses a final file whose owner or DACL is not the owner-only form, so the writer reads the SAME facts from
    // the published file and does not report success for a file that the reader would refuse. The creation request is not trusted.
    #[cfg(windows)]
    {
        if folder.verify_file_owner_only(name).is_err() || fault::take(fault::Fault::FileNotOwnerOnly) {
            return Err(after(WriteError::PublishedFileNotOwnerOnly));
        }
    }
    let published = if fault::take(fault::Fault::ReadBack) { Err(FsError::Io) } else { folder.read_file(name, MAX_SNAPSHOT_BYTES as u64) }
        .map_err(|e| after(WriteError::PublishedUnreadable(e)))?;
    if published != bytes || fault::take(fault::Fault::PublishedMismatch) {
        return Err(after(WriteError::PublishedMismatch));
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

/// What this call knows about the staging file it tried to create.
#[derive(Debug, Clone, Copy)]
enum Staged {
    /// Not created.
    No,
    /// Created, but its identity could not be read: it cannot be removed safely and is reported as left behind.
    IdentityUnknown,
    Known(Identity),
}

/// Creates, fills, flushes and verifies the staging file, then closes it. On failure, what is known about the file this call created
/// is returned too, so that exactly that file (and nothing else) can be removed.
fn stage_file(folder: &Dir, name: &str, bytes: &[u8]) -> Result<Identity, (Staged, WriteError)> {
    let mut file = folder.create_file(name).map_err(|e| (Staged::No, WriteError::Stage(e)))?;
    let stat = if fault::take(fault::Fault::StageStat) { Err(FsError::Io) } else { file.stat() };
    let identity = stat.map_err(|e| (Staged::IdentityUnknown, WriteError::Stage(e)))?.identity;
    let fail = |e: FsError| (Staged::Known(identity), WriteError::Stage(e));

    fault::check(fault::Fault::Write).map_err(fail)?;
    file.write_all(bytes).map_err(fail)?;
    fault::check(fault::Fault::Sync).map_err(fail)?;
    file.sync_all().map_err(fail)?;
    let back = file.read_bounded(MAX_SNAPSHOT_BYTES as u64).map_err(fail)?;
    if back != bytes || fault::take(fault::Fault::StageMismatch) {
        return Err((Staged::Known(identity), WriteError::StageMismatch));
    }
    // `file` is dropped here: the handle is closed before any rename or removal.
    Ok(identity)
}

struct PublishFailure {
    error: WriteError,
    publication: Publication,
}

fn moved(f: MoveFailure) -> PublishFailure {
    PublishFailure {
        error: WriteError::Publish(f.error),
        publication: match f.state {
            MoveState::NotMoved => Publication::NotPublished,
            MoveState::Uncertain => Publication::Uncertain,
        },
    }
}

/// What is at the evidence name now, judged for `slot`: nothing (`Ok(None)`), or exactly one plain single-link file that may be replaced
/// (`Ok(Some(identity))`). Anything else is a refusal. Called BEFORE a staging file is created (so a refused destination leaves nothing
/// behind) and again at publication (the destination can change in between).
fn destination_state(folder: &Dir, name: &str, slot: Slot) -> Result<Option<Identity>, WriteError> {
    let refused = WriteError::DestinationRefused;
    match folder.stat(name).map_err(refused)? {
        None => Ok(None),
        Some(_) if slot == Slot::CreateOnly => Err(refused(FsError::Exists)),
        Some(old) if old.kind == Kind::File && old.links == 1 => Ok(Some(old.identity)),
        Some(old) => Err(refused(match (old.kind, old.links) {
            (Kind::Link, _) => FsError::Link,
            (Kind::File, _) => FsError::Changed,
            _ => FsError::NotFile,
        })),
    }
}

fn publish(folder: &Dir, stage_name: &str, staged: Identity, name: &str, slot: Slot) -> Result<WriteOutcome, PublishFailure> {
    let refused = |error: WriteError| PublishFailure { error, publication: Publication::NotPublished };
    match destination_state(folder, name, slot).map_err(refused)? {
        None => folder.move_file_tracked(stage_name, folder, name, Some(staged)).map(|()| WriteOutcome::Created).map_err(moved),
        Some(old) => replace_checked(folder, stage_name, staged, old, name),
    }
}

/// macOS (and other non-Windows builds): one atomic exchange of the names, verified afterwards and swapped back when wrong. R2-03: the
/// displaced previous record is KEPT under this call's staging name. A deletion by name after a check is not bound to the checked
/// object, and another program with write access to the folder could have replaced the entry in between.
#[cfg(not(windows))]
fn replace_checked(folder: &Dir, stage_name: &str, staged: Identity, old: Identity, name: &str) -> Result<WriteOutcome, PublishFailure> {
    match folder.replace_owned_file_retaining(stage_name, folder, name, staged, old) {
        Ok(true) => Ok(WriteOutcome::ReplacedOldKept),
        Ok(false) => Ok(WriteOutcome::Replaced),
        Err(f) => Err(moved(f)),
    }
}

/// Windows: steps 4a to 4c of the module text. Every rename is bound to a handle whose identity was checked; no name is replaced.
#[cfg(windows)]
fn replace_checked(folder: &Dir, stage_name: &str, staged: Identity, old: Identity, name: &str) -> Result<WriteOutcome, PublishFailure> {
    let aside = format!("{ASIDE_PREFIX}{}{STAGE_SUFFIX}", uuid::Uuid::new_v4().simple());
    // 4a: exactly the checked old file leaves the name (a different file there now is refused, not moved)
    folder.move_file_tracked(name, folder, &aside, Some(old)).map_err(moved)?;
    // 4b: the new file takes the free name; the OS refuses atomically if anything appeared there meanwhile
    if let Err(f) = folder.move_file_tracked(stage_name, folder, name, Some(staged)) {
        let failed = moved(f);
        if failed.publication == Publication::Uncertain {
            return Err(failed);
        }
        // put exactly the old file back; if the name is taken now, keep it aside and say so
        let back = folder.move_file_tracked(&aside, folder, name, Some(old));
        let publication = if back.is_ok() { Publication::NotPublished } else { Publication::PreviousDisplaced };
        return Err(PublishFailure { error: failed.error, publication });
    }
    // 4c: delete the moved-aside old file by its verified identity; if that fails it stays and the outcome says so
    let expect = Expect { identity: Some(old), size: None, sha256: None };
    if crate::managed_fs::hook::fails("remove-displaced") || folder.remove_file_verified(&aside, &expect).is_err() {
        Ok(WriteOutcome::ReplacedOldKept)
    } else {
        Ok(WriteOutcome::Replaced)
    }
}

/// How many entries of this folder are staging or moved-aside leftovers (names this module creates). Unlisted kinds count too.
fn retained_count(folder: &Dir) -> Result<usize, FsError> {
    Ok(folder.list()?.iter().filter(|(n, _)| n.starts_with(STAGE_PREFIX) || n.starts_with(ASIDE_PREFIX)).count())
}

/// macOS (and other non-Windows builds), R2-03: the staging file this call created is KEPT, not deleted. The check of an entry and its
/// removal by name are two steps, and another program with write access can replace the entry between them; a delete would then remove
/// that program's entry. Returns true: the entry may still be there. It is counted by [`retained_count`], and a person removes it.
#[cfg(not(windows))]
fn remove_own_stage(_folder: &Dir, _name: &str, created: Staged) -> bool {
    !matches!(created, Staged::No)
}

/// Windows: removes the staging file this call created, if it is still exactly that file (the deletion is bound to the checked handle).
/// Returns whether it is (or may be) STILL there.
#[cfg(windows)]
fn remove_own_stage(folder: &Dir, name: &str, created: Staged) -> bool {
    let identity = match created {
        Staged::No => return false,
        Staged::IdentityUnknown => return true,
        Staged::Known(identity) => identity,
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
        /// The first `stat` of the new staging file fails (its identity is then unknown).
        StageStat,
        /// The read-back after publication fails.
        ReadBack,
        /// R2-08 (Windows): the final file's owner or DACL check fails.
        FileNotOwnerOnly,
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
        StageStat,
        ReadBack,
        FileNotOwnerOnly,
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
