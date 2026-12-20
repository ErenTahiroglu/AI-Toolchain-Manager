# ATM MCP #60 — S2-C1b / S2-C2 storage and trust contract

Status: AUTHOR DESIGN, revision 2 (master order 2026-12-08, Phases 1 and 2). Revision 2 applies the findings of three native EGM
Goldfish reviewers (design critic, implementation readiness, codebase details; see section 7). Not independently reviewed. Not an acceptance.

## 0. Problem, goals, non-goals

Problem: an AI host that uses ATM through MCP cannot see whether a checkpoint's CI evidence was assessed. `atm_checkpoint_summary_v1`
always answers `NOT_ASSESSED`, and the MCP server must not call GitHub itself (ECE network access stays behind a human click).

Goals: (G1) a person can hand ONE recent desktop ECE result to the local MCP server by an explicit action; (G2) the MCP host can read
it as a labelled, unattested machine observation with its exact provenance and age; (G3) every failure is a closed non-success state.

Non-goals: no attestation or signature; no human-decision record; no network access from MCP; no automatic or background export
of the checkpoint snapshot; no second ECE verifier; no history of results; no cleanup of other files; no real installation decision is
based on it.

RT-07 amendment (owner decision 2026-12-08, option A): the SAME folder holds a second closed file, `proposal-status.v1.json`, written by
the desktop after a person confirms a preview that carries an MCP proposal selector (`docs/mcp60/RT07_PROPOSAL_STATUS_DESIGN.md`). That
write is not a background export of the checkpoint snapshot, and in this build it exists in TEST builds only (release, `synthetic-pilot`
and `jq-pilot` builds answer `NOT_WRITTEN_IN_THIS_BUILD`), so it cannot reach the owner's real profile.

Baseline: `review/mcp60-s1-windows-v3` at `9dbf1527` (C1a). C0 validator: `atm-mcp/src/snapshot.rs`. C1a serializer/writer:
`src-tauri/src/mcp_snapshot.rs`. ECE command: `src-tauri/src/ece_ci_live.rs` + `commands::assess_atm_checkpoint`.

## 1. Purpose and data flow

A person runs the existing explicit ECE assessment in the desktop app. The desktop keeps ONLY the last completed result in memory. The
person may then press a separate export button. The desktop writes exactly that result as one snapshot file. A local MCP host may later
call `atm_checkpoint_summary_v2`; the MCP server reads that one file, validates it with the unchanged C0 validator and reports it as a
desktop-reported, unattested machine observation.

```
ECE typed report (assess_atm_checkpoint, user click)
  -> backend in-memory LastAssessment (no disk)
  -> export_atm_checkpoint_snapshot (second user click, exact binding)
  -> mcp_snapshot::build (C1a, pure) -> mcp_snapshot::write (C1a, managed_fs)
  -> <local app data>/mcp-evidence/ece-checkpoint.v1.json
  -> atm-mcp snapshot_reader (C2, no-follow, bounded) -> snapshot::evaluate_snapshot (C0, pure)
  -> atm_checkpoint_summary_v2 structured result
```

## 2. Storage contract (shared by C1b writer and C2 reader)

| Item | Value |
|---|---|
| Application folder name | `com.erentahiroglu.aitoolchainmanager` (the Tauri `identifier`) |
| Windows base | RT-02, ONE per-user contract for writer and reader (`src-tauri/src/evidence_location.rs` and `atm-mcp/src/snapshot_reader.rs` `os::base`; `atm-mcp/tests/parity.rs` pins the same calls): `SHGetKnownFolderPath(FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, <this process's token>)`, and the result must lie strictly below `GetUserProfileDirectoryW(<the same token>)`. The reader also requires a drive-letter path (never UNC) whose drive type (`GetDriveTypeW`) is removable, fixed or RAM disk, the same set as the writer, before anything on the volume is opened. No environment variable is read. |
| macOS base | The effective user's home folder from the user database (`getpwuid_r(geteuid())`), never `HOME`, + `Library/Application Support`. Writer and reader use the same rule. |
| Other OS | Reader: `SNAPSHOT_LOCATION_UNAVAILABLE`. Writer: not a supported product target. |
| Relative layout | `mcp-evidence/ece-checkpoint.v1.json` (C1a constants `SNAPSHOT_DIR`, `SNAPSHOT_FILE`). |
| Size | 1..=4096 bytes. |
| Folder | `mcp-evidence` is created owner-only by C1a. Exact rule: Windows — writer: the DACL rendered as SDDL equals `D:P(A;OICI;FA;;;OW)`; reader (RT-02): the same DACL rule AND the owner SID equals the TokenUser or the TokenOwner (default owner) SID of the reader's own process token; macOS (writer and reader, RT-02) — `st_uid == geteuid() && (st_mode & 0o077) == 0` AND no ALLOW entry in the extended ACL (`acl_get_fd_np`; DENY entries are allowed). An existing folder that fails the rule is refused. Recovery: the person deletes `mcp-evidence` by hand; ATM never does. |
| Links | No component of the path may be a symbolic link, junction or other reparse point. Writer: `Dir::open_anchor` handle-relative walk from the volume root. Reader (RT-02): the same idea. The volume root is opened once; every folder below it and finally the file is opened RELATIVE TO THE HANDLE OF ITS CHECKED PARENT, without following a link (Windows `NtCreateFile` with a root handle, `FILE_OPEN` and `FILE_OPEN_REPARSE_POINT`; macOS `openat` with `O_NOFOLLOW`). A folder renamed or replaced at the same name after its check cannot redirect the read. Every opened folder and the file must be on a local volume (Windows: no `FILE_REMOTE_DEVICE` from `NtQueryVolumeInformationFile`; macOS: `MNT_LOCAL` from `fstatfs`), and the file must be on the same volume as the evidence folder. Purpose: the server must not be steerable to other files (its reason codes must not become an oracle on other files); same-user forgery of the snapshot itself is out of scope (section 5). |
| Test override | Desktop: the existing `ATM_DATA_DIR` isolation variable. When it is set, the snapshot anchor is `ATM_DATA_DIR` (the same isolation folder as the database), never the real profile; the MCP reader then does not see that export. The MCP reader has NO override and reads NO environment variable (RT-02; history: review run 48075510495 showed that the known-folder call WITHOUT a token followed `LOCALAPPDATA`/`USERPROFILE`, and the reader used `HOME` on macOS). `atm-mcp/tests/known_folder_env.rs` changes `LOCALAPPDATA`, `USERPROFILE`, `HOMEDRIVE`, `HOMEPATH` (Windows) or `HOME` (macOS) in its own process and requires the base to stay the same. Unit tests call the reader core `read_under` with a disposable base; `read_under_observed` adds step callbacks for replacement tests. |
| Fallback | None. A missing or refused location is a closed error / `NOT_ASSESSED`, never another folder. |
| Cleanup | None. The writer never lists or deletes other files (C1a). The reader never writes, creates, lists or deletes. |

Rationale for LocalAppData instead of the database folder (`app_data_dir`, Roaming on Windows): the snapshot is machine-local evidence
with a one-hour life; it must not roam to another computer. The writer creates nothing above `mcp-evidence`: if the application folder
under the base does not exist, the export is refused (`CI_EXPORT_FOLDER_UNAVAILABLE`). On Windows, WebView2 creates that folder at the
first start; on macOS the start-up code creates the data folder.

## 3. C1b — export binding (desktop)

### 3.1 Backend state

`AppState` gains one field `ci_export: mcp_export::ExportService { last: Arc<Mutex<Option<LastAssessment>>>, anchor: Option<PathBuf> }`.
`LastAssessment { id: String, request: CiEvidenceRequest, report: CiEvidenceReport, completed_at_unix: i64 }`. `id` is an opaque
assessment id (RT-01): a new random UUIDv4 in "simple" form (32 lowercase hex characters) for every completed assessment. The anchor is resolved once in
`setup` by `resolve_evidence_anchor` (section 2); no command argument can name it.

Serialization rule (review finding R1): assessment and export share ONE single-flight token, `AppState::ci_assess_in_flight`
(`ece_ci_live::InFlight`). While an export runs, `assess_atm_checkpoint` returns `CI_ASSESS_BUSY`; while an assessment runs, the export
returns `CI_EXPORT_BUSY`.

* When `assess_atm_checkpoint` holds the token (after input validation) it clears the record. Input errors and `CI_ASSESS_BUSY` do not touch it.
* INSIDE the blocking work, before the token is released, a `Recorder` stores `LastAssessment` with `completed_at_unix = chrono::Utc::now().timestamp()`.
  An older record can therefore never overwrite a newer assessment's state.
* A task failure (`CI_ASSESS_TASK_FAILED`) leaves the record empty (it was cleared at the start and never written).
* Nothing is written to disk by the assessment. `assess_atm_checkpoint` keeps its accepted input. RT-01 changes its answer to
  `{ assessmentId, report }` (`mcp_export::AssessedCheckpoint`): the id the `Recorder` stored with exactly that report. The UI shows
  the report and keeps the id with it; an answer without a well-formed id is shown as "not recognized" and cannot be exported.

### 3.2 Export command

`export_atm_checkpoint_snapshot(request: { assessmentId, commitSha, runId, runAttempt })` (`mcp_export::ExportCheckpointRequest`) —
`deny_unknown_fields`, the same validation as the assessment input plus the id format. No path, no report JSON, no time is accepted from
the UI. Checks, in order (first failure ends the call):

1. Input valid (`mcp_export::check_input`), else `CI_EXPORT_INVALID_ASSESSMENT_ID` / `CI_EXPORT_INVALID_COMMIT` /
   `CI_EXPORT_INVALID_RUN_ID` / `CI_EXPORT_INVALID_ATTEMPT`.
2. The shared single-flight token is acquired, else `CI_EXPORT_BUSY`. It is held until step 8 ends.
3. The record is `Some`, else `CI_EXPORT_NO_RESULT`.
4. The record's id equals `assessmentId` AND its request equals the requested commit, run and attempt exactly, else
   `CI_EXPORT_SUPERSEDED` (RT-01: a newer assessment of the SAME commit, run and attempt has a different id, so its report is never
   written in the name of the result the page displays).
5. Backend clock `now` (`chrono::Utc::now`): `0 <= now - completed_at_unix <= 3600`, else `CI_EXPORT_EXPIRED` (also for a clock that moved backwards).
6. `mcp_snapshot::build(report, completed_at_unix)` — the snapshot time is the assessment completion time, never the export time. A time
   outside 2026..2100 → `CI_EXPORT_INTERNAL`. Steps 3-6 are `ExportService::prepare(request, now)` (pure, testable).
7. On a blocking worker: open the anchor with `Dir::open_anchor`; no anchor or a failure → `CI_EXPORT_FOLDER_UNAVAILABLE`.
8. `mcp_snapshot::write(anchor, bytes)`. Steps 7-8 are `mcp_export::write_prepared`. A panic of the worker → `CI_EXPORT_TASK_FAILED`.

Every report outcome may be exported, including `NOT_ASSESSED` and provider failures: the person exports the result they see, and it
replaces any earlier snapshot. An export near the end of the hour produces a snapshot that goes stale soon; the UI shows `validUntil`.

The binding is "exactly the assessment whose id the page received with the displayed report, if it is still the latest completed one,
for exactly this commit, run and attempt, younger than one hour, with no newer assessment running" (enforced by the id and the shared
token). The id is not a secret and not an authentication: it names a result, it does not prove a human. The export is not a human
acceptance.

### 3.3 Export result (closed)

Success: `{ schema: "atm.ci-export.v1", outcome: "CREATED" | "REPLACED" | "REPLACED_OLD_KEPT" | "REPLACED_OLD_UNCONFIRMED" (R3.2: Windows, old record state not confirmed) | "UNCHANGED" (R3.1: the same bytes were already there), directoryFlushed: bool, recordedAt, validUntil }`
(UTC `YYYY-MM-DDTHH:MM:SSZ`, `validUntil = recordedAt + 3600 s`). No path.

Write failures map to closed `AppError` codes with Turkish text and no OS text or path. RT-03: a failure carries the publication state
`mcp_snapshot::Publication` (`NotPublished`, `PreviousDisplaced`, `Published`, `Uncertain`). The state decides first; the old codes are
used only for `NotPublished`, so "the previous record did not change" is never said when it may have changed:

| Publication | C1a result | Code | Meaning shown |
|---|---|---|---|
| `Uncertain` | any | `CI_EXPORT_STATE_UNCERTAIN` | A rename happened or may have happened and could not be verified or undone. The final state is not known. |
| `PreviousDisplaced` | any | `CI_EXPORT_PREVIOUS_DISPLACED` | Windows: the previous record was moved aside, the new file could not be moved in, and moving it back failed. |
| `Published` | `PublishedUnreadable`, `PublishedMismatch` | `CI_EXPORT_PUBLISHED_UNVERIFIED` | The new file WAS put in place but could not be confirmed. No rollback. Do not trust it. |
| `NotPublished` | `Folder`, `FolderNotOwnerOnly` | `CI_EXPORT_FOLDER_REFUSED` | The evidence folder is not usable; nothing written. |
| `NotPublished` | `Stage`, `StageMismatch`, `Publish` | `CI_EXPORT_NOT_WRITTEN` | The old snapshot (if any) was not replaced. |
| `NotPublished` | `DestinationRefused` | `CI_EXPORT_DESTINATION_REFUSED` | The existing entry is not a plain single-link file; untouched. |
| `NotPublished` | `InvalidInput`, build `TooLarge`/`Serialize`/`TimestampInvalid` | `CI_EXPORT_INTERNAL` | Nothing written. |

`staging_left_behind = true` adds the fixed sentence that a temporary file may remain in the evidence folder. `displaced_kept = true`
adds the fixed sentence that the previous record is in the evidence folder under a temporary name and that ATM does not delete it.
A staging file whose identity was never read, or whose place is uncertain, is never removed by guess; it is reported as left behind.

Replacement (RT-03, "the reserved slot", see the module text of `mcp_snapshot.rs`): macOS exchanges the names atomically
(`RENAME_SWAP`), verifies both sides and swaps back when either is wrong. Windows moves the checked old file aside through the handle
whose identity was verified (4a), moves the new file in with the no-clobber rename (4b) and deletes the moved-aside file by identity
(4c); a failed 4b moves the old file back. LIMIT (Windows): between 4a and 4b a reader can find no file for a moment; the MCP server then
reports that nothing was exported. A file that another process put at the name is never displaced or deleted. Deterministic tests:
`mcp_snapshot_tests.rs` `rt03_*` (fault points `post-move-stat`, `move-back`, `remove-displaced`, `Fault::StageStat`, `Fault::ReadBack`,
and a substitution at `before-rename`).

### 3.4 UI (Turkish)

The existing texts "Yazma yapılmaz; hiçbir şey kaydedilmez" (panel) and "Nothing is stored" (command doc) become false and are revised:
the assessment still writes nothing; only the separate export button writes one file. `REPLACED_OLD_KEPT` (macOS) is shown with the
sentence that the old snapshot remains in the evidence folder under a temporary name.


RT-01/2.2: an export that was started is never hidden. Its outcome (pending, success, unrecognized answer, refusal or uncertain state)
is kept in the panel module's memory, not in browser storage, together with the commit, run and attempt it belongs to, in a separate
region "Son dışa aktarma sonucu". Edits, a new assessment and leaving and reopening the page do not remove it; when it does not belong to
the displayed result, the region says so. LIMIT: a WebView reload loses the displayed outcome (the file itself is not changed by that).
While an export is pending, no new assessment can be submitted, also after the page is reopened.

The export block appears only under a recognized displayed result that carries an assessment id and only while no assessment is pending. It states: what is written
(one file, the result shown above, with its assessment time), what it replaces (the previous ATM snapshot only), the one-hour validity,
that the record is unattested (any program of the same user can write that file), and that it is neither a human acceptance nor an
installation authorization. One button, no automatic export.

## 4. C2 — reader and `atm_checkpoint_summary_v2` (MCP)

### 4.1 Reader (`atm-mcp/src/snapshot_reader.rs`)

`read_snapshot() -> Result<Vec<u8>, ReadFailure>` (production base), the testable core `read_under(base: &Path)` and, for tests only,
`read_under_observed(base, step_callback)` (steps `folder-checked`, `file-opened`). RT-02 rewrote the algorithm: every open is relative
to an already checked handle. The first failing step decides the reason:

1. Base (section 2; any failure, another OS, a relative path, a `..` component or a non-drive-letter Windows path →
   `SNAPSHOT_LOCATION_UNAVAILABLE`). Windows: the drive type must be removable, fixed or RAM disk (the writer's set) before the root is opened.
2. The volume root is opened (Windows `\??\X:\`; macOS `/`); it must be local, else `SNAPSHOT_LOCATION_UNAVAILABLE`. Then each name
   down to `mcp-evidence` is opened relative to the previous handle, as a directory, without following a link (Windows rights
   `FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE`, plus `READ_CONTROL` for `mcp-evidence`; macOS
   `O_RDONLY | O_NOFOLLOW | O_DIRECTORY | O_NONBLOCK`). Missing → `NO_SNAPSHOT`; a link/reparse point, not a directory or a non-local
   volume → `SNAPSHOT_PATH_REFUSED`.
3. Owner-only rule of section 2 on the `mcp-evidence` handle → else `SNAPSHOT_FOLDER_NOT_OWNER_ONLY`.
4. The file is opened relative to the `mcp-evidence` handle, read-only, no-follow (Windows `FILE_NON_DIRECTORY_FILE |
   FILE_OPEN_REPARSE_POINT`, share READ|WRITE|DELETE, no DELETE access, so a concurrent export can still replace it; macOS
   `O_NOFOLLOW | O_NONBLOCK`, so a FIFO cannot hang the server). Missing → `NO_SNAPSHOT`; a link → `SNAPSHOT_PATH_REFUSED`; a folder →
   `SNAPSHOT_NOT_REGULAR_FILE`. Through the handle: plain file (`SNAPSHOT_NOT_REGULAR_FILE`), link count 1 (`SNAPSHOT_HARD_LINKED`), same
   volume as the folder and local (`SNAPSHOT_PATH_REFUSED`), size 1..=4096 (`SNAPSHOT_TOO_LARGE`; size 0 → `SNAPSHOT_EMPTY`).
   Identity: Windows volume serial + 128-bit file id (`FILE_ID_INFO`), size, last-write time, link count; macOS `st_dev`, `st_ino`,
   size, `mtime` (ns), link count.
5. Read at most 4097 bytes; the count must equal the size. Handle identity again must be unchanged. A second read from offset 0 must be
   byte-identical. A final no-follow open of the name RELATIVE TO THE SAME FOLDER HANDLE must show the same identity. Any difference →
   `SNAPSHOT_CHANGED_DURING_READ`; an I/O error → `SNAPSHOT_READ_FAILED`.
6. There is no path comparison any more (`GetFinalPathNameByHandleW` / `F_GETPATH` are gone): the handle-relative walk replaces it.
7. Handles are closed. Nothing is written, created, listed, renamed or deleted. The read is a blocking call of at most 8 KiB on the
   current-thread runtime (the S1 scan forbids `spawn_blocking`); the FIFO case cannot block because of `O_NONBLOCK`.

FFI surface (the only `unsafe` in the package, all in `snapshot_reader.rs`, each call with a `SAFETY:` comment), declared with
`#[link(kind = "raw-dylib")]` exactly like `src-tauri/src/managed_fs_windows.rs`, so NO new crate and no `Cargo.toml` change.
Windows: `shell32!SHGetKnownFolderPath`, `ole32!CoTaskMemFree`, `userenv!GetUserProfileDirectoryW`, `kernel32!GetFileInformationByHandle`,
`kernel32!GetFileInformationByHandleEx`, `kernel32!GetDriveTypeW`, `kernel32!GetCurrentProcess`, `kernel32!LocalFree`,
`advapi32!OpenProcessToken`, `advapi32!GetTokenInformation`, `advapi32!EqualSid`, `advapi32!GetSecurityInfo`,
`advapi32!ConvertSecurityDescriptorToStringSecurityDescriptorW`, `ntdll!NtCreateFile` (disposition `FILE_OPEN` only),
`ntdll!NtQueryVolumeInformationFile`. macOS (libSystem): `geteuid`, `getpwuid_r`, `openat`, `fstatfs` (`fstatfs$INODE64` on x86_64),
`acl_get_fd_np`, `acl_get_entry`, `acl_get_tag_type`, `acl_free`, `__error`. Clock: `std::time::SystemTime::now()` in the same file; a
clock before 1970 → `CLOCK_UNAVAILABLE`.

Source-scan change: the S1 test `t22c` keeps every forbidden token for every other file. `snapshot_reader.rs` is exempt only from
`std::fs`, `std::os::`, `File::`, `OpenOptions` and `unsafe` (RT-02: no longer from `std::env::`), and
`reader_file_is_read_only_and_every_unsafe_has_a_safety_comment` requires that file to contain no write, create, rename, remove,
`read_dir`, network, process, `O_CREAT`/`O_WRONLY`/`O_RDWR`/`O_TRUNC` or non-`FILE_OPEN` disposition token, no environment access, exactly
the 24 foreign functions above, handle-relative opens, and a `SAFETY:` comment for every `unsafe` block. A parity test pins the reader's
names against `src-tauri/tauri.conf.json` (identifier, and no `appDirectoriesOverride`), `src-tauri/src/mcp_snapshot.rs`
(`SNAPSHOT_DIR`, `SNAPSHOT_FILE`), `src-tauri/src/managed_fs_windows.rs` (`OWNER_ONLY_SDDL`), and the location calls against
`src-tauri/src/evidence_location.rs`.

RT-02 tests (`atm-mcp/tests/reader.rs`): an evidence folder and an ancestor folder replaced after the walk (the read stays in the checked
folder); a file replaced after it was opened (`SNAPSHOT_CHANGED_DURING_READ`); a `..` component; macOS ALLOW versus DENY ACL entries;
Windows a drive letter that is not a fixed drive and a `\\?\UNC\` path. NOT_TESTED on hosted runners: a remote or non-local volume
and a Windows evidence folder owned by another account (no such volume or privilege there).

### 4.2 Tool contract

Input: identical to v1 (`commitSha`, `runId`, `runAttempt`; same patterns and ranges; unknown keys refused).
Output (`schema: "atm.mcp.checkpoint_summary.v2"`), all closed values:

* `binding` — identical to v1.
* `snapshotStatus` — `DESKTOP_REPORTED` or `NOT_ASSESSED` (not named `outcome`, so it cannot be confused with the ECE outcome).
* `reason` — `null` with `DESKTOP_REPORTED`; else exactly one value of the closed list: reader `SNAPSHOT_LOCATION_UNAVAILABLE`,
  `SNAPSHOT_PATH_REFUSED`, `SNAPSHOT_FOLDER_NOT_OWNER_ONLY`, `SNAPSHOT_NOT_REGULAR_FILE`, `SNAPSHOT_HARD_LINKED`, `SNAPSHOT_EMPTY`,
  `SNAPSHOT_CHANGED_DURING_READ`, `SNAPSHOT_READ_FAILED`, `CLOCK_UNAVAILABLE`; C0 `NO_SNAPSHOT`, `SNAPSHOT_TOO_LARGE` (also used by the
  reader for the same condition), `SNAPSHOT_NOT_JSON`, `SNAPSHOT_DUPLICATE_KEY`, `SNAPSHOT_SHAPE_INVALID`, `SNAPSHOT_SCHEMA_UNSUPPORTED`,
  `SNAPSHOT_SOURCE_UNSUPPORTED`, `SNAPSHOT_TARGET_MISMATCH`, `SNAPSHOT_REQUEST_MISMATCH`, `SNAPSHOT_TIME_INVALID`, `SNAPSHOT_FUTURE`,
  `SNAPSHOT_STALE`, `SNAPSHOT_INCONSISTENT`. A missing file is reported by calling C0 with `None` (C0's `NO_SNAPSHOT`).
* `observation` — `null` or `{ source: "DESKTOP_REPORTED_UNATTESTED", recordedAt, ageSeconds, maxAgeSeconds: 3600, machineCiSummary,
  outcome, ci, availability, review, authorization, freshness, limitations[], blocking[], error, providerFailure }` — the ECE values are
  copied, never raised.
* `layers` — `sourceDeclaration: "PRESENT"`, `machineObservation: "DESKTOP_REPORTED_UNATTESTED" | "NOT_OBSERVED"`,
  `humanDecision: "NOT_RECORDED"` (always).
* `limitations` — always `["SAME_USER_FILE_NOT_AUTHENTICATED", "NOT_AN_INDEPENDENT_REVIEW", "NOT_A_HUMAN_AUTHORIZATION", "HISTORICAL_RUN_NOT_CURRENT_HEAD", "NOT_WITHDRAWN_BY_LATER_DESKTOP_RESULTS"]`.
* The ECE enum values are emitted through an ADDITIVE `Serialize` derive on the C0 enums (same `SCREAMING_SNAKE_CASE`); `MachineCiSummary`
  serializes as `REPORTED_PASS` / `NOT_REPORTED_PASS`. The validator logic and its tests are unchanged. (`snapshot.rs` is SHA-pinned only
  inside the two historical one-time workflows, which are gated to their original pushes and never run again.)
* v2 has its own `layers` schema; the v1 tools keep the constant `machineObservation: NOT_OBSERVED`.
* The tool function is `checkpoint_v2(args, read: impl FnOnce() -> Result<Vec<u8>, ReadFailure>, now: Option<i64>)`; `dispatch` passes
  the production reader and clock, tests inject both.
* `humanPath` — `"ATM_DESKTOP_ASSESS_THEN_EXPORT"`.

Structured-result cap: 4096 bytes (`CAP_CHECKPOINT_V2`), measured on the serialized structured value. This is not the JSON-RPC wire size,
which also carries the envelope and a text copy; wire-size bounds are the separate master-order item P2-01.

`atm_checkpoint_summary_v1` is unchanged (always `NOT_ASSESSED`).

`atm_runtime_status_v1` declares `tools: 4`, `fileRead: NONE_BY_DESIGN`, `eceCheckpoint: OFFLINE_NOT_ASSESSED`, which becomes false once
v2 exists. It is REPLACED by `atm_runtime_status_v2` with true facts (`tools: 5`, `fileRead: ONE_FIXED_SNAPSHOT_FILE`,
`environmentRead: NONE_BY_DESIGN` (RT-02; was `HOME_ON_MACOS_ONLY`), `eceCheckpoint: DESKTOP_REPORTED_SNAPSHOT_V2`). Removing a v1 tool is a visible contract change;
keeping a false v1 status is worse. Hosts that cached the tool list (TTL one hour) get "Unknown tool" for v1 status until they refresh.
(Decision D-C2-01, author-side, for independent review.)

### 4.3 Cross-version compatibility (closes the C0/C1 gap)

Shared pinned fixtures: `atm-mcp/tests/fixtures/c1a/<case>.json`, each the exact bytes of `mcp_snapshot::build` for a fixed report and the
fixed time 2026-11-22T12:00:00Z (`T0`), commit `dd37b04f...e22e2`, run 41217731446, attempt 1. The atm-mcp test evaluates each with
`now = T0 + 60` and the expected verdict listed in `atm-mcp/tests/fixtures/c1a/MANIFEST.json`. A `src-tauri` test rebuilds every fixture with the real serializer and requires byte equality. An `atm-mcp` test passes the same
files to the real `evaluate_snapshot` and requires the expected verdict. Cases: the four outcomes; all nine provider-failure kinds and the
null kind; an assessed CI failure; an extra-job policy failure; null `error`/`providerFailure`; limitation lists of 3, 5 and 6 items.

### 4.4 End-to-end evidence (CI runners only)

A `#[ignore]`d `src-tauri` test (`e2e_export_writes_the_snapshot_for_the_mcp_reader`), run explicitly by the CI step, runs the real export
path (Recorder → prepare → write_prepared) with the CURRENT time. RT-07 (review B2): the folder is NOT taken from the environment. The
test guard `e2e_guard` derives it from the OS identity (token / user database) and refuses anywhere but the GitHub-hosted runner account
(`runneradmin` on Windows, `runner` on macOS); the CI variables and a hosted-image marker are extra, weaker checks. The test creates the
application folder if it is missing (no WebView2 ever ran there), requires the snapshot to be absent, and requires the outcome `Created`
(never a replacement). Then the `#[ignore]`d `atm-mcp` test `e2e_v2_reports_the_desktop_export` starts the built server binary with no
override and calls `atm_checkpoint_summary_v2`. This proves
typed report → serializer → writer → fixed file → reader → C0 → v2 with controlled fixture reports. It is NOT live ECE evidence.

## 5. Threat model and limits

* Same-user processes can write the snapshot. The label stays `DESKTOP_REPORTED_UNATTESTED`; no signature exists.
* RT-02: a same-user process can no longer redirect the read by swapping a path component: every folder and the file are opened
  relative to the handle of the checked parent, so a folder replaced at the same name after its check is never followed (tests:
  `rt02_*` in `atm-mcp/tests/reader.rs`; on Windows NTFS already refuses to rename an ancestor while a handle below it is open, which
  the ancestor test reports as `PROTECTED_BY_OS`). It can still replace the FILE ITSELF with other bytes: that is the same-user
  forgery limit above, and a file replaced during the read is `SNAPSHOT_CHANGED_DURING_READ`.
* RT-02 owner rule, Windows: the reader accepts an evidence folder whose owner is the reader's TokenUser OR TokenOwner SID. For an
  elevated administrator the default owner (TokenOwner) can be `BUILTIN\Administrators`; then a folder owned by Administrators with the
  owner-only DACL `D:P(A;OICI;FA;;;OW)` passes, and that DACL grants full access to every member of Administrators. This is accepted
  because the desktop writer, when elevated, creates the folder with exactly that owner. Administrators are outside the trust boundary
  of a same-user tool anyway.
* RT-02 reason codes differ by OS in one case: a directory link (junction or symbolic link) AT the file name gives
  `SNAPSHOT_NOT_REGULAR_FILE` on Windows (the NT open reports a directory first) and `SNAPSHOT_PATH_REFUSED` on macOS (`ELOOP`). Both
  refuse; neither reads.
* The base folder check on Windows compares the known-folder path with the profile folder by a case-insensitive prefix test. Both
  values come from the same user's own profile registration, so this check is a consistency check, not a security boundary.
* The snapshot is evidence about a historical run, never about the current HEAD, never an acceptance or an authorization.
* The MCP server performs no network access; ECE stays reachable only through the human-triggered desktop button.
* An exported snapshot is not withdrawn when the desktop later produces a different result for the same checkpoint; it stays
  readable until it is replaced or until its hour ends (v2 limitation `NOT_WITHDRAWN_BY_LATER_DESKTOP_RESULTS`). After
  `CI_EXPORT_PUBLISHED_UNVERIFIED` the reader still validates whatever file is there.
* Sandboxed hosts (macOS App Sandbox, MSIX virtualization) may see a different or no `Application Support` / `LocalAppData`; the result
  is `NO_SNAPSHOT` or `SNAPSHOT_*`, never a wrong success.
* Leftover `stage-*.tmp` files (macOS `REPLACED_OLD_KEPT`, or a failed removal) are never cleaned by ATM.

## 6. Alternatives considered

| Alternative | Decision and reason |
|---|---|
| Local IPC channel desktop → MCP (named pipe / UDS) | Rejected: a listener is forbidden by the master order (no listener, no background service), and it would require the GUI to run. |
| Signed/MACed snapshot (DPAPI, Keychain) | Rejected for this MVP: same-user code can call the same DPAPI/Keychain APIs, so it adds no authenticity against same-user processes; it adds platform code on both sides. Recorded as a future option. |
| One file per commit/run/attempt | Rejected: unbounded files and a cleanup duty; the MVP needs only the latest explicit hand-off. |
| No persistence (MCP cannot see results) | Rejected: fails goal G2; the master order requires C1b + C2. |
| Opaque assessment id returned by `assess_atm_checkpoint` | Deferred: it would change the accepted P2B return contract and the UI types. The shared single-flight token plus the clear-on-start record and the panel's clear-on-edit rule bind the export to the displayed result. Residual: if the UI has not yet rendered a newer answer for the SAME checkpoint, the export writes that newer answer (never an older one). |
| Handle-relative walk in the reader (port `managed_fs`) | Rejected for size: it needs `NtCreateFile`/`openat` ports. The path walk + no-follow open + final-path equality + identity re-check detects the same redirections for this one fixed path. |
| Keep `atm_runtime_status_v1` with a `RETIRED` error | Rejected: a removed tool already returns a closed protocol error; one status tool with true facts is simpler. |

## 7. Review record (EGM, 2026-12-08)

Native EGM Goldfish agents (fresh contexts; given the document and source paths only): `egm:egm-design`, `egm:egm-implementation-readiness`,
`egm:egm-codebase-details`. Accepted and applied in revision 2: export/assessment race (shared token, in-worker record); reader weaker than
writer (component walk, final-path equality, FIFO `O_NONBLOCK`, share mode, double read); C0 enums need `Serialize`; FFI/source-scan surface
stated; clock source; macOS `HOME` rule; parity tests for names; CI creation of the app folder; UI/doc texts that become false;
`snapshotStatus` naming; closed reason list; non-withdrawal limitation; Alternatives section. Not applied: an opaque assessment id
(deferred, see section 6). File list, task order and test list: `docs/superpowers/plans/2026-12-08-mcp-c1b-c2.md`.
