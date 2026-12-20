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
//! 3. The destination is judged: absent, or exactly one plain single-link file (anything else is refused and left untouched). R3.1 (N2): if
//!    that file already holds EXACTLY the input (read through a handle whose identity was checked; on Windows its owner and DACL too), the
//!    call ends with [`WriteOutcome::Unchanged`]. Nothing is staged, moved or left behind, and this also works at the retention limit.
//! 4. The folder is listed ONCE to count the leftovers this module keeps: plain files named exactly `stage-` or `previous-` plus 32
//!    lowercase hex digits plus `.tmp` ([`MAX_RETAINED`]; R3.1, N9: nothing else is counted, and nothing in the listing is ever deleted
//!    or changed). At the limit the call is refused before anything is created ([`WriteError::RetainedLimit`]). A folder with more
//!    entries than the adapter lists is [`WriteError::FolderTooManyEntries`].
//! 5. A uniquely named staging file is created EXCLUSIVELY, written, flushed to stable storage and read back through the same handle.
//!    The content must equal the input. On Windows (R3.1, N1) the owner, the DACL, the kind and the link count are read from this same
//!    open handle too, so a staged file that the reader would refuse is never published. The handle is then CLOSED (Windows refuses to
//!    rename a file that is open without delete share).
//! 6. Publication (see THE RESERVED SLOT). If the destination is absent, the staging file is moved there with an OS-checked no-clobber
//!    rename. If a plain single-link file is there, exactly that identity is replaced.
//! 7. Windows only (R3.1, N1/N5): the file at the name is judged through ONE handle (kind, link count, identity == the staged file, owner,
//!    DACL, content). Only after that does the previous record get deleted. macOS reads the final file back once, by name.
//!
//! THE RESERVED SLOT (RT-03). `mcp-evidence/ece-checkpoint.v1.json` is ATM's reserved slot: the folder is created owner-only by ATM and
//! the name is fixed. A replacement acts only on the identity checked before it, never on "whatever has the name now":
//! * macOS exchanges the two names atomically (`RENAME_SWAP`), then checks what was displaced and what moved in, and swaps back if
//!   either is wrong. A reader always sees the old or the new file. The displaced previous record is KEPT under the staging name: macOS has
//!   no deletion that is bound to an object, so ATM does not delete by name (R2-03). The cost is one kept file per CHANGED export, up to
//!   [`MAX_RETAINED`]; see `docs/mcp60/CR03_PUBLICATION_ROLLBACK_AND_RECOVERY.md` for the owner decision that this leaves open.
//! * Windows cannot pin a destination against replacement (a file opened without delete sharing cannot be replaced). So ATM does NOT
//!   use a name-based replace there. Step 4a moves the checked old file aside to a temporary name through the handle whose identity
//!   was verified; step 4b moves the new file into the now free name with the no-clobber rename (the OS refuses if anything appeared);
//!   step 4v judges the file at the name (step 7 above); step 4c deletes the moved-aside file by its verified identity. If 4b fails, the
//!   old file is moved back by identity. If 4v fails, [`roll_back`] moves the new file out again (only if the name still holds exactly
//!   it) and moves the previous record back (only if the name is free), then READS THE NAME AGAIN. LIMITS: between 4a and 4b a reader can
//!   find no file for a moment (the MCP server then reports that nothing was exported); between each identity check and its rename a
//!   program with write access to the folder can still swap an entry, which makes the OS-checked rename fail (nothing foreign is displaced);
//!   and a rollback that cannot put the previous record back leaves it under its temporary name and says so.
//!
//! WHAT FAILURE MEANS. A [`Failure`] says which step failed and what is known about the slot ([`Publication`]): nothing changed (said only
//! after the name was read again when a rollback ran); the previous record was moved aside and could not be put back; the new file is in
//! place; or the final state is not known. A message that says "the previous record did not change" is used only for
//! [`Publication::NotPublished`]. After [`WriteError::PublishedMismatch`], [`WriteError::PublishedUnreadable`] or
//! [`WriteError::PublishedFileNotOwnerOnly`] the new file WAS moved into place: on macOS the module does not roll back and says so; on
//! Windows it tries, and the [`Publication`] value is the state it could confirm. The staging file is removed (Windows) only when its
//! identity is known and is still the one this call created; when that is not possible (removal failed, identity never read, or the final
//! state is uncertain), `staging_left_behind` is true. This module lists the folder only to count its own leftovers, and never removes a
//! file whose identity it did not check.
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
    /// R3.1 (N9): the folder holds more entries than `managed_fs` lists (4,096). Nothing was created or changed. This is NOT the retention
    /// limit: a person must look at what else is in the folder.
    FolderTooManyEntries,
    /// The staging file could not be created, written, flushed or read.
    Stage(FsError),
    /// The staging file did not hold exactly the input after the flush.
    StageMismatch,
    /// R3.1 (N1, Windows): the staging file was created, but its owner or DACL (read from its own open handle) is not the owner-only form that
    /// the reader requires. It was NOT published. The snapshot name was not touched.
    StageNotOwnerOnly,
    /// The destination is not a plain single-link file (or could not be inspected): nothing was moved.
    DestinationRefused(FsError),
    /// The move or the replace was refused or failed.
    Publish(FsError),
    /// The new file was moved into place, but reading it back failed (or the object at the name is not the one that was published). Its
    /// content is unknown. On macOS no rollback is made. On Windows a rollback is tried: [`Failure::publication`] says what is KNOWN after it.
    PublishedUnreadable(FsError),
    /// The new file was moved into place, but it does not hold exactly the input. Rollback as above.
    PublishedMismatch,
    /// R2-08 (Windows): the new file was moved into place, but its owner or its DACL is not the owner-only form that the reader requires.
    /// A rollback is tried (R3.1); the file is not to be trusted and is not readable by the MCP server.
    PublishedFileNotOwnerOnly,
    /// R2-03: the folder already holds [`MAX_RETAINED`] or more staging or moved-aside FILES with exactly the names this module generates.
    /// They are kept and never deleted by guess. Nothing was created. A person removes the leftovers they have checked. R3.1 (N9): other
    /// names (any other length or characters, folders, links) are not counted and are never touched.
    RetainedLimit,
}

/// What is known about the snapshot name after a failure (RT-03).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Publication {
    /// Nothing at the snapshot name is changed by this call. After a Windows rollback (R3.1) this is said ONLY when the previous record's
    /// identity was read again at the name (or, with no previous record, the name was read as empty).
    NotPublished,
    /// Windows only: the previous record was moved aside (step 4a), the new file could not be moved in, and moving the previous record
    /// back failed. The previous record is in the folder under a temporary name; the snapshot name is empty or holds another item.
    PreviousDisplaced,
    /// The new file was moved into place and is still there (the failure came after the move, or its removal from the name failed).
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
    /// R3.1 (N2): a plain single-link file with EXACTLY these bytes was already there (read through a handle whose identity was checked, and on
    /// Windows its owner and DACL too). Nothing was staged, moved or left behind.
    Unchanged,
    /// Replaced, but the displaced old file could not be removed. It is still in the folder under THIS CALL'S staging name. It is not
    /// deleted by this module and it is not restored.
    ReplacedOldKept,
    /// R3.2 (R31-03, Windows): replaced and the new file was verified, but the displaced old file could not be removed and what is left under its
    /// temporary name could NOT be confirmed afterwards (a different object, or an unreadable state). Nothing is claimed about it and nothing is deleted.
    #[cfg_attr(not(windows), allow(dead_code))]
    ReplacedOldUnconfirmed,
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
    // A destination that would be refused leaves nothing behind: the refusal comes before any staging file exists.
    let existing = destination_state(&folder, name, slot).map_err(|error| Failure::before_publication(error, false))?;
    // R3.1 (N2): the same evidence again is not a new record. It needs no staging file and leaves nothing behind, and it works at the
    // retention limit too (the limit is about NEW files).
    if let Some(old) = existing {
        if identical_to(&folder, name, old, bytes) {
            return Ok(Written { outcome: WriteOutcome::Unchanged, directory_flushed: folder.sync() });
        }
    }
    match retained_count(&folder) {
        Ok(n) if n < MAX_RETAINED => {}
        Ok(_) => return Err(Failure::before_publication(WriteError::RetainedLimit, false)),
        Err(FsError::TooLarge) => return Err(Failure::before_publication(WriteError::FolderTooManyEntries, false)),
        Err(e) => return Err(Failure::before_publication(WriteError::Folder(e), false)),
    }
    let stage_name = format!("{STAGE_PREFIX}{}{STAGE_SUFFIX}", uuid::Uuid::new_v4().simple());

    let staged = match stage_file(&folder, &stage_name, bytes) {
        Ok(identity) => identity,
        Err((created, error)) => return Err(Failure::before_publication(error, remove_own_stage(&folder, &stage_name, created))),
    };
    let outcome = match publish(&folder, &stage_name, staged, name, slot, bytes) {
        Ok(outcome) => outcome,
        Err(PublishFailure { error, publication, displaced_kept }) => {
            let staging_left_behind = match publication {
                // the staging file is still under its own name: remove exactly it
                Publication::NotPublished | Publication::PreviousDisplaced => remove_own_stage(&folder, &stage_name, Staged::Known(staged)),
                // R3.1: the new file is known to be AT THE NAME (a rollback tried to move it out and could not), not under the staging name
                Publication::Published => false,
                // not known where it is: never touch a file by guess
                Publication::Uncertain => true,
            };
            return Err(Failure { error, staging_left_behind, publication, displaced_kept });
        }
    };

    finish(&folder, name, bytes, outcome)
}

/// Windows: the final verification already ran inside `publish`, BEFORE the previous record was deleted (R3.1, N1/N5). Nothing is read again.
#[cfg(windows)]
fn finish(folder: &Dir, _name: &str, _bytes: &[u8], outcome: WriteOutcome) -> Result<Written, Failure> {
    Ok(Written { outcome, directory_flushed: folder.sync() })
}

/// macOS (and other non-Windows builds): the new file is in place. There is no rollback after this point, and a kept old file stays reported.
#[cfg(not(windows))]
fn finish(folder: &Dir, name: &str, bytes: &[u8], outcome: WriteOutcome) -> Result<Written, Failure> {
    let after = |error: WriteError| Failure {
        error,
        staging_left_behind: false,
        publication: Publication::Published,
        displaced_kept: outcome == WriteOutcome::ReplacedOldKept,
    };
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
    // R3.1 (N1, Windows): the staged object is judged BEFORE anything is published: kind, link count, owner and DACL, all read from this
    // still-open handle (no second lookup by name). A staged file that the reader would refuse is never moved to the evidence name.
    #[cfg(windows)]
    {
        if fault::take(fault::Fault::StageNotOwnerOnly) || file.verify_owner_only().is_err() {
            return Err((Staged::Known(identity), WriteError::StageNotOwnerOnly));
        }
    }
    // `file` is dropped here: the handle is closed before any rename or removal.
    Ok(identity)
}

struct PublishFailure {
    error: WriteError,
    publication: Publication,
    /// True when the previous record is kept in the folder under a temporary name.
    displaced_kept: bool,
}

fn moved(f: MoveFailure) -> PublishFailure {
    PublishFailure {
        error: WriteError::Publish(f.error),
        publication: match f.state {
            MoveState::NotMoved => Publication::NotPublished,
            MoveState::Uncertain => Publication::Uncertain,
        },
        displaced_kept: false,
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

fn publish(folder: &Dir, stage_name: &str, staged: Identity, name: &str, slot: Slot, bytes: &[u8]) -> Result<WriteOutcome, PublishFailure> {
    let refused = |error: WriteError| PublishFailure { error, publication: Publication::NotPublished, displaced_kept: false };
    match destination_state(folder, name, slot).map_err(refused)? {
        None => {
            folder.move_file_tracked(stage_name, folder, name, Some(staged)).map_err(moved)?;
            // R3.1 (Windows): the new file is judged at the name before this call reports anything. There is no previous record to protect.
            #[cfg(windows)]
            {
                if let Err(error) = verify_published(folder, name, staged, bytes) {
                    let undo = roll_back(folder, stage_name, staged, name, None);
                    return Err(PublishFailure { error, publication: undo.publication, displaced_kept: undo.displaced_kept });
                }
            }
            #[cfg(not(windows))]
            let _ = bytes;
            Ok(WriteOutcome::Created)
        }
        Some(old) => replace_checked(folder, stage_name, staged, old, name, bytes),
    }
}

/// macOS (and other non-Windows builds): one atomic exchange of the names, verified afterwards and swapped back when wrong. R2-03: the
/// displaced previous record is KEPT under this call's staging name. A deletion by name after a check is not bound to the checked
/// object, and another program with write access to the folder could have replaced the entry in between.
#[cfg(not(windows))]
fn replace_checked(
    folder: &Dir,
    stage_name: &str,
    staged: Identity,
    old: Identity,
    name: &str,
    _bytes: &[u8],
) -> Result<WriteOutcome, PublishFailure> {
    match folder.replace_owned_file_retaining(stage_name, folder, name, staged, old) {
        Ok(true) => Ok(WriteOutcome::ReplacedOldKept),
        Ok(false) => Ok(WriteOutcome::Replaced),
        Err(f) => Err(moved(f)),
    }
}

/// Windows: steps 4a to 4c of the module text. Every rename is bound to a handle whose identity was checked; no name is replaced.
/// R3.1 (N1/N5): the order is 4a move the previous record aside, 4b move the new file in, 4v VERIFY the file at the name through one handle
/// (identity, kind, links, owner, DACL, content), and only then 4c delete the previous record. The previous record is never deleted before 4v
/// has passed. If 4v fails, [`roll_back`] tries to put everything back, and the failure says what is KNOWN afterwards.
#[cfg(windows)]
fn replace_checked(
    folder: &Dir,
    stage_name: &str,
    staged: Identity,
    old: Identity,
    name: &str,
    bytes: &[u8],
) -> Result<WriteOutcome, PublishFailure> {
    let aside = format!("{ASIDE_PREFIX}{}{STAGE_SUFFIX}", uuid::Uuid::new_v4().simple());
    // 4a: exactly the checked old file leaves the name (a different file there now is refused, not moved)
    folder.move_file_tracked(name, folder, &aside, Some(old)).map_err(moved)?;
    // 4b: the new file takes the free name; the OS refuses atomically if anything appeared there meanwhile
    crate::managed_fs::hook::fire("before-publish-move");
    if let Err(f) = folder.move_file_tracked(stage_name, folder, name, Some(staged)) {
        let failed = moved(f);
        if failed.publication == Publication::Uncertain {
            return Err(failed);
        }
        // put exactly the old file back; if the name is taken now, keep it aside. R3.2 (R31-03): neither claim comes from the move result alone.
        // "Restored" is said only when the name was read again and holds exactly the old file. "Kept aside" is said only when the aside name
        // was read again and holds exactly the old file. Anything else is Uncertain, and nothing is deleted or exchanged to improve the picture.
        crate::managed_fs::hook::fire("after-publish-failed");
        let back = folder.move_file_tracked(&aside, folder, name, Some(old));
        crate::managed_fs::hook::fire("after-restore");
        let (publication, displaced_kept) = if back.is_ok() {
            match holds(folder, name, old) {
                Held::Old => (Publication::NotPublished, false),
                _ => (Publication::Uncertain, holds(folder, &aside, old) == Held::Old),
            }
        } else if holds(folder, &aside, old) == Held::Old {
            (Publication::PreviousDisplaced, true)
        } else {
            (Publication::Uncertain, false)
        };
        return Err(PublishFailure { error: failed.error, publication, displaced_kept });
    }
    // 4v: judge the file at the name BEFORE the previous record is touched again
    if let Err(error) = verify_published(folder, name, staged, bytes) {
        let undo = roll_back(folder, stage_name, staged, name, Some((aside.as_str(), old)));
        return Err(PublishFailure { error, publication: undo.publication, displaced_kept: undo.displaced_kept });
    }
    // 4c: delete the moved-aside old file by its verified identity; if that fails it stays and the outcome says so
    let expect = Expect { identity: Some(old), size: None, sha256: None };
    if crate::managed_fs::hook::fails("remove-displaced") || folder.remove_file_verified(&aside, &expect).is_err() {
        // R3.2 (R31-03): "kept" is said only after the aside name was read again and holds exactly the old file. An empty aside name means that nothing
        // is kept. Anything else (a different object, an unreadable state) is reported as unconfirmed, not as kept.
        crate::managed_fs::hook::fire("after-remove-failed");
        Ok(match holds(folder, &aside, old) {
            Held::Old => WriteOutcome::ReplacedOldKept,
            Held::Nothing => WriteOutcome::Replaced,
            Held::Other | Held::Unknown => WriteOutcome::ReplacedOldUnconfirmed,
        })
    } else {
        Ok(WriteOutcome::Replaced)
    }
}

/// R3.2 (R31-03): what a name holds NOW, judged against the previous record `old`. A claim that the previous record is restored or kept is made
/// only for `Old`: the same plain file object, seen by a fresh read of the name.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Old,
    Nothing,
    Other,
    Unknown,
}

#[cfg(windows)]
fn holds(folder: &Dir, name: &str, old: Identity) -> Held {
    match folder.stat(name) {
        Ok(Some(s)) if s.kind == Kind::File && s.identity == old => Held::Old,
        Ok(None) => Held::Nothing,
        Ok(Some(_)) => Held::Other,
        Err(_) => Held::Unknown,
    }
}

/// Windows, step 4v: ONE open of the evidence name. On that handle: the kind is a plain file, the link count is 1, the identity is exactly the
/// file this call published, the owner is this process's user and the DACL is the owner-only form; then the content is read from the same
/// handle and compared. A substituted object, a link, a folder, a wrong DACL, a read failure and different content are all failures.
#[cfg(windows)]
fn verify_published(folder: &Dir, name: &str, staged: Identity, bytes: &[u8]) -> Result<(), WriteError> {
    if fault::take(fault::Fault::FileNotOwnerOnly) {
        return Err(WriteError::PublishedFileNotOwnerOnly);
    }
    let read = if fault::take(fault::Fault::ReadBack) {
        Err(FsError::Io)
    } else {
        folder.read_published_verified(name, staged, MAX_SNAPSHOT_BYTES as u64)
    };
    match read {
        Ok(back) if back == bytes && !fault::take(fault::Fault::PublishedMismatch) => Ok(()),
        Ok(_) => Err(WriteError::PublishedMismatch),
        Err(FsError::Denied) => Err(WriteError::PublishedFileNotOwnerOnly),
        Err(e) => Err(WriteError::PublishedUnreadable(e)),
    }
}

/// What is KNOWN after [`roll_back`].
#[cfg(windows)]
struct Undo {
    publication: Publication,
    displaced_kept: bool,
}

/// Windows: undoes a publication whose step 4v failed. Every move is bound to an identity and refuses to replace anything, and no file is
/// deleted here.
/// * R1 moves the new file out of the evidence name back to its staging name, only if the name still holds exactly that file.
/// * R2 (only when a previous record exists) moves the previous record from its temporary name back to the evidence name, only if it is
///   still exactly that file and the name is free. A foreign object at the name makes the move fail: it is never displaced.
/// * `NotPublished` is returned ONLY after the evidence name was read again and holds exactly the previous record (or is empty when there was
///   none). A step that cannot be confirmed gives `Uncertain`. A previous record that stays under its temporary name gives `PreviousDisplaced`.
#[cfg(windows)]
fn roll_back(folder: &Dir, stage_name: &str, staged: Identity, name: &str, previous: Option<(&str, Identity)>) -> Undo {
    let kept = previous.is_some();
    // R1
    if folder.move_file_tracked(name, folder, stage_name, Some(staged)).is_err() {
        // The new file could not be taken out of the name. Read what is at the name now.
        return match folder.stat(name) {
            Ok(Some(s)) if s.identity == staged => Undo {
                publication: Publication::Published,
                // R3.2: "kept" only when the aside name was read again and holds exactly the previous record
                displaced_kept: previous.is_some_and(|(aside, old)| holds(folder, aside, old) == Held::Old),
            },
            // R3.2: "kept aside" only when the aside name was read again and holds exactly the previous record
            Ok(_) if kept => match previous {
                Some((aside, old)) if holds(folder, aside, old) == Held::Old => {
                    Undo { publication: Publication::PreviousDisplaced, displaced_kept: true }
                }
                _ => Undo { publication: Publication::Uncertain, displaced_kept: false },
            },
            _ => Undo { publication: Publication::Uncertain, displaced_kept: false },
        };
    }
    let Some((aside, old)) = previous else {
        // no previous record: the name must now be empty
        return match folder.stat(name) {
            Ok(None) => Undo { publication: Publication::NotPublished, displaced_kept: false },
            _ => Undo { publication: Publication::Uncertain, displaced_kept: false },
        };
    };
    // R2
    crate::managed_fs::hook::fire("before-restore");
    if crate::managed_fs::hook::fails("restore-previous") || folder.move_file_tracked(aside, folder, name, Some(old)).is_err() {
        // R3.2: the restoration did not happen; the previous record is "kept aside" only if the aside name still holds exactly that file
        return if holds(folder, aside, old) == Held::Old {
            Undo { publication: Publication::PreviousDisplaced, displaced_kept: true }
        } else {
            Undo { publication: Publication::Uncertain, displaced_kept: false }
        };
    }
    crate::managed_fs::hook::fire("after-restore");
    // R3.2: "restored" only after the name was read again and holds exactly the previous record. Otherwise: Uncertain, and the previous record is
    // reported as kept only if the aside name still holds it (after a successful move it normally does not).
    match holds(folder, name, old) {
        Held::Old => Undo { publication: Publication::NotPublished, displaced_kept: false },
        _ => Undo { publication: Publication::Uncertain, displaced_kept: holds(folder, aside, old) == Held::Old },
    }
}

/// True when `name` is exactly a name this module generates: `prefix` + 32 lowercase hex digits + `.tmp`. Anything else with the same start
/// (another length, other characters) is somebody else's entry.
fn is_generated_name(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(STAGE_SUFFIX))
        .is_some_and(|hex| hex.len() == 32 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// R3.1 (N9): how many entries of this folder are PLAIN FILES with exactly a generated staging or moved-aside name. Folders, links and every
/// other name are not counted (they are not what this module keeps) and are never touched.
fn retained_count(folder: &Dir) -> Result<usize, FsError> {
    Ok(folder
        .list()?
        .iter()
        .filter(|(n, kind)| *kind == Kind::File && (is_generated_name(n, STAGE_PREFIX) || is_generated_name(n, ASIDE_PREFIX)))
        .count())
}

/// R3.1 (N2): whether the file at `name` is the checked plain single-link file `old` AND holds exactly `bytes`. Windows also requires the
/// owner-only owner and DACL (read through the same handle), so a file with changed permissions is replaced, not skipped. Any doubt is `false`.
#[cfg(windows)]
fn identical_to(folder: &Dir, name: &str, old: Identity, bytes: &[u8]) -> bool {
    folder.read_published_verified(name, old, MAX_SNAPSHOT_BYTES as u64).is_ok_and(|back| back == bytes)
}

#[cfg(not(windows))]
fn identical_to(folder: &Dir, name: &str, old: Identity, bytes: &[u8]) -> bool {
    let Ok(mut file) = folder.open_file(name) else { return false };
    match file.stat() {
        Ok(s) if s.kind == Kind::File && s.links == 1 && s.identity == old => {}
        _ => return false,
    }
    file.read_bounded(MAX_SNAPSHOT_BYTES as u64).is_ok_and(|back| back == bytes)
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
        /// R3.1 (Windows): the staged file's owner or DACL check fails (before publication).
        StageNotOwnerOnly,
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
        StageNotOwnerOnly,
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
