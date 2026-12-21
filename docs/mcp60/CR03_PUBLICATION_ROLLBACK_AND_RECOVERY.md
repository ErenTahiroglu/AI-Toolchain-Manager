# CR-03: publication, rollback and recovery states

Status: author documentation, 2026-12-19. Not independently accepted. The `src-tauri` code and tests below run only on hosted CI (EL-02).

## macOS: rollback after a wrong exchange (managed_fs_unix.rs)

The replacement is an atomic exchange (`RENAME_SWAP`). If the check after the exchange sees a different file than expected, the code
exchanges the names back. Before this round a successful rollback was reported as "not moved" without looking at the result.

- Now, after the rollback exchange succeeds, BOTH names are read again and must hold exactly the identities they held before the wrong
  exchange. If they do not (a second change happened between the check and the rollback), the state is `Uncertain`
  (`CI_EXPORT_STATE_UNCERTAIN`), the staging file is kept, and NOTHING is exchanged or deleted again.
- A failed rollback was already `Uncertain`. A failed check after the move was already `Uncertain`.
- Tests (macOS only, hosted CI): `rt03_a_failed_rollback_...`, `rt03_a_metadata_failure_...`, and the new
  `cr03_a_second_substitution_before_the_rollback_is_uncertain_and_deletes_nothing` (new test stage `before-move-back`).
- Round 3 (R2-03): BEFORE the rollback exchange, both names are read again. If they no longer hold what was observed after the wrong
  exchange, the rollback is refused and the state is `Uncertain`. Nothing is exchanged again. Test (macOS, hosted CI):
  `r2_03_a_second_change_before_the_rollback_of_a_create_is_uncertain_and_moves_nothing`.

## macOS: no deletion by name (R2-03)

A check of an entry followed by a removal of the same NAME is two steps. macOS offers no unlink bound to the checked object. Another
program with write access to the folder can replace the entry between the steps, and the removal then deletes that program's entry.
The evidence folder is owner-only, so only a program of the same user can do this. The writer therefore does NOT delete by name:

- A staging file of a failed export is KEPT. The failure result says `staging_left_behind`.
- The displaced previous record of a replacement is KEPT under this call's staging name (`ReplacedOldKept`).
- The writer counts its leftovers: plain files named exactly `stage-` or `previous-` + 32 lowercase hex digits + `.tmp` (R3.1; the earlier
  rule counted every name with that start, so foreign entries could use up the budget). At `MAX_RETAINED` (32, an author choice) a new
  CHANGED export is refused before anything is created (`CI_EXPORT_NOT_WRITTEN`, closed text); an identical export still succeeds. No
  leftover is deleted.
- A destination that would be refused (hard link, folder, link, create-only conflict) is refused BEFORE a staging file exists, so these
  refusals leave nothing behind.
- Windows is different: its deletion is bound to the verified handle, so the staging file is still removed there.
- Cleanup procedure (a person, never automatic): list the evidence folder. Leave `ece-checkpoint.v1.json` and `proposal-status.v1.json`
  alone. A `stage-*.tmp` or `previous-*.tmp` file is safe to delete only after you have checked that it is not the record you want.
- Tests: `r2_03_a_replacement_keeps_the_displaced_record_and_deletes_nothing`,
  `r2_03_at_the_retained_limit_a_new_export_is_refused_and_nothing_is_deleted`, `r2_03_below_the_retained_limit_an_export_works`.
- Not changed: the shared `remove_file_verified` on macOS still has this window for its other callers (the managed-tool adapter). Those
  callers are outside the evidence path and were not changed (no change to the jq pilot authority).

## Windows: replacement is move-aside, publish, delete-aside (mcp_snapshot.rs steps 4a to 4c)

- Step 4a moves the verified old file to a temporary `previous-<id>.tmp` name. Step 4b publishes the new file into the now free name with a
  no-clobber rename. Step 4c deletes the aside file by its verified identity.
- EMPTY SLOT: between 4a and 4b there is no file at the evidence name. The MCP server then reports that nothing was exported. The interval is
  the time of one rename call.
- INTERRUPTION: if the process ends between 4a and 4b, the old record stays in the folder under `previous-<id>.tmp`, no file is at the evidence
  name, and no code removes the aside file. The next export finds a free name and creates the file (no-clobber). The old bytes remain
  recoverable by a person: use the procedure below.
  Test: `cr03_the_state_after_an_interrupted_move_aside_is_recoverable_and_deletes_nothing` models that exact state (a real kill cannot be
  staged inside a unit test).
- If 4b fails, the old file is moved back by identity. If that also fails the outcome is `PreviousDisplaced` and the aside file is kept.

### Recovery of an interrupted Windows replacement (R2-07)

The evidence file name is `ece-checkpoint.v1.json` (constant `SNAPSHOT_FILE`; the reader uses the same name). The name
`ci-checkpoint-snapshot.v1.json` that an earlier text gave is WRONG. Use it nowhere.

Where the evidence folder is (per OS; the desktop writer and the MCP reader use the same place):

| OS | Evidence folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\com.erentahiroglu.aitoolchainmanager\mcp-evidence` |
| macOS | `~/Library/Application Support/com.erentahiroglu.aitoolchainmanager/mcp-evidence` |

Names that ATM generates in that folder (each is `<prefix><32 lowercase hex digits>.tmp`):

| Name | Where it appears | What it holds |
| --- | --- | --- |
| `previous-<hex>.tmp` | Windows only | The previous record, moved aside during a replacement. Normally deleted by identity at the end. It stays after an interruption, a failed restoration, or a failed deletion. |
| `stage-<hex>.tmp` | Both | A staging file. Windows removes its own after a failure by identity; it stays only if that removal failed or the state is uncertain. macOS keeps it: after a CHANGED export it holds the DISPLACED PREVIOUS RECORD; after a failed export it holds the rejected new record. |

1. Close the ATM desktop application so that no export runs.
2. Open the evidence folder `mcp-evidence` (table above).
3. If `ece-checkpoint.v1.json` exists, the next export already succeeded. Do nothing, or delete the aside file only after you have
   decided that you do not need the old record.
4. If it does not exist and one `previous-<32 hex>.tmp` file exists, that file is the previous record. Check its content: it is one JSON
   text with `"schema": "atm.ece-checkpoint-snapshot.v1"`. To restore it, rename the file to `ece-checkpoint.v1.json`. (On macOS the file
   name is `stage-<32 hex>.tmp`; the same check applies, and the evidence name is normally present there, so this step is rare.)
5. If several `previous-*.tmp` or `stage-*.tmp` files exist, do not guess. Keep all of them. Pick the one with the latest `recordedAt`
   value only after you have read each file.
6. Never move, rename or delete any other file. Do the steps in a copy of the folder first if you are unsure.
This procedure is for a person. ATM does not run it, does not migrate, and does not delete. It was written from the code constants and
tested only as a state model in disposable fixtures.

## Round 3.1 (N1, N2, N4, N5, N9): publication ordering, final-object check, retention

Status: author documentation. The `src-tauri` code and tests run only on hosted CI (EL-02). Nothing here is independently accepted.

### Windows: the order is now 4a, 4b, 4v, then 4c (N1, N5)

1. Before anything is published, the STAGED file is judged on its own open handle (created with `READ_CONTROL`): plain file, link count 1,
   owner is this process's user, DACL is one of the two owner-only forms. A staged file that fails is never moved
   (`WriteError::StageNotOwnerOnly`, `CI_EXPORT_NOT_WRITTEN`, previous record untouched).
2. 4a moves the checked previous record aside. 4b moves the staged file in with a no-clobber rename.
3. 4v (new): `Dir::read_published_verified` opens the evidence name ONCE (no link followed) and judges that handle: kind is a plain file,
   link count 1, identity is exactly the staged file, owner, DACL; then it reads the content from the same handle and compares. An
   object that is not the published file, a link, a folder, a wrong DACL, a read error and different content all fail 4v.
4. Only after 4v passes does 4c delete the previous record (by its verified identity). Before this change the DACL check ran AFTER 4c, so
   a bad final file had already cost the previous record. That is the defect (N1). The old name-based check and the old name-based read
   were two lookups; they are replaced by the single handle (N5).
5. If 4v fails, `roll_back` runs. R1 moves the new file out of the evidence name back to its staging name, only if the name still holds
   exactly the staged identity. R2 moves the previous record from `previous-<hex>.tmp` back to the evidence name, no-clobber, only if it is
   still exactly that identity. No file is deleted by `roll_back`; the rejected new file is removed afterwards by its verified identity.
6. What the result says (closed vocabulary):

| Situation after a failed 4v | `Publication` | Code |
| --- | --- | --- |
| R1 and R2 done, and the name was READ AGAIN and holds the previous identity (or is empty when none existed) | `NotPublished` | `CI_EXPORT_NOT_WRITTEN` (text says the restoration was confirmed by reading the name) |
| R1 done, R2 refused or failed (a foreign object took the name, or the move failed) | `PreviousDisplaced` | `CI_EXPORT_PREVIOUS_DISPLACED`; the previous record is under `previous-<hex>.tmp` |
| R1 refused or failed and the name still holds the unverified new file | `Published` | `CI_EXPORT_PUBLISHED_UNVERIFIED`; the previous record is kept aside |
| R1 refused or failed and the name holds something else, or nothing could be read | `PreviousDisplaced` when a previous record exists, else `Uncertain` | as above / `CI_EXPORT_STATE_UNCERTAIN` |
| R2 reported success but the name could not be confirmed to hold the previous identity | `Uncertain` | `CI_EXPORT_STATE_UNCERTAIN` |

   "Restored" is claimed only in the first row. Identity is re-read; the content of the restored file is not re-read (it was never
   modified, and a re-read would be another name-based lookup).
7. RESIDUAL RACE WINDOWS (stated, not closed): (a) between each identity check and the rename it guards, a program with write access to the
   folder can swap an entry. Each rename is one call on a handle whose identity was checked and refuses to replace an object (no-clobber),
   so the effect is a refused move, not a displaced foreign file. (b) 4v checks the object at the name at one moment. A program can still
   change the file AFTER 4v (the file is same-user, unattested). (c) Between 4a and 4b the evidence name is empty. (d) A process that ends
   between 4a and 4b leaves the previous record under `previous-<hex>.tmp` (recovery above).
8. Windows tests (hosted): `r3_1_a_staged_file_with_bad_permissions_is_never_published`,
   `r3_1_a_failed_final_verification_restores_the_previous_record_and_says_so_only_when_confirmed` (permissions, read-back, content; replace
   and create), `r3_1_the_previous_record_still_exists_when_the_final_file_is_verified` (ordering), `r3_1_a_substituted_final_object_is_refused_and_the_state_is_reported_truthfully`
   (identity), `r3_1_a_final_object_of_the_wrong_type_is_refused`, `r3_1_a_failed_restoration_keeps_the_previous_record_and_reports_it`,
   `r3_1_a_destination_conflict_during_restoration_is_refused_and_nothing_is_overwritten`, and the updated
   `r2_08_a_published_file_that_fails_the_owner_dacl_check_is_not_a_success`. Each test also reads the real folder.
9. macOS is unchanged here: its replacement is the atomic exchange with the checks of R2-03 and no 4v. The read-back after publication stays
   a name-based read and is reported as `Published` (no rollback) when it fails.

### Retention (N2, N9): what is fixed and what needs an owner decision

Fixed (all platforms):
- Identical evidence is skipped: if the file at the name is the checked plain single-link file and holds EXACTLY the new bytes, the call
  returns `UNCHANGED` (Windows also requires owner and DACL on the same handle). No file is staged, moved or kept. It works at the
  retention limit. Tests: `r3_1_the_same_evidence_again_adds_nothing` (100 exports), `r3_1_at_the_retention_limit_identical_evidence_succeeds_and_changed_evidence_is_refused`.
- Only plain FILES with exactly `stage-` or `previous-` + 32 lowercase hex digits + `.tmp` count against the limit. Other names with the
  same start, folders, links and unrelated files are not counted and are never touched (`r3_1_foreign_and_ambiguous_entries_are_not_counted_and_never_touched`).
- A folder with more than 4,096 entries is `FolderTooManyEntries` (`CI_EXPORT_FOLDER_REFUSED`), not a staging failure and not the retention
  error (`r3_1_a_folder_with_too_many_entries_has_its_own_error`).
- The retention error text names that the files are earlier records or rejected new records, that identical evidence adds nothing, and that
  a person deletes the checked files (location and steps: this document).

STILL OPEN, needs an owner decision (macOS only): each CHANGED export keeps its displaced previous record, so after 32 changed exports a
33rd changed export is refused until a person removes files (`r3_1_more_than_thirty_two_ordinary_exports_of_changing_evidence`;
Windows deletes by identity and never accumulates). The conflict, exactly:
- macOS has no deletion bound to an object. `unlinkat` takes a NAME. Any check before it can be invalidated by a swap, and the unlink then
  removes whatever has the name (the R2-03 hazard).
- Cleaning without a name-based unlink needs an in-place operation through a file descriptor (open with `O_NOFOLLOW`, `fstat` the SAME
  descriptor, then truncate or overwrite). That is object-bound, but it is irreversible loss of that file's content, and the module has no
  persistent proof that the file at a `stage-<hex>.tmp` name is its own (a same-user program can create the same name). A content check
  (the file parses as ATM's own record schema) lowers, but does not remove, the chance of destroying a foreign file.
Options for the owner (smallest first):
- A. Keep the present design (bounded, never deletes, the person cleans). Cost: a person must act after 32 changed exports. Risk: none new.
- B. Reuse ONE fixed reserved name for the displaced previous record and overwrite it in place through a verified descriptor. Cost: at most
  one older record is destroyed per export (the oldest displaced one); a foreign file at that exact name could be overwritten unless the
  content check is required. Storage: bounded to one file.
- C. Raise the limit. Rejected: it only moves the failure.
Recommendation: A, with the skip of identical evidence (done). This is an author recommendation, not a decision. Until the owner decides,
nothing deletes or overwrites any entry on macOS.

## Not changed, stated

- The older shared Windows replacement primitive remains for other managed-file-system callers outside the snapshot path. They are unchanged
  by this round and were not re-reviewed here. This round does not arm or broaden the jq pilot.
- No automatic cleanup of `previous-*.tmp` files exists. That is deliberate: deleting by guess is the failure this finding warns about.

## Round 3.2 (R31-03): recovery claims need a fresh read

On Windows, "restored" (`NotPublished` after a restoration) and "kept at the temporary name" (`PreviousDisplaced`, `ReplacedOldKept`) are said only after the final name or the aside name was read again and holds exactly the previous record (same plain file object). If that cannot be shown, the result is `Uncertain` (code `CI_EXPORT_STATE_UNCERTAIN`), or, after a verified replacement whose old record could not be removed and cannot be confirmed, the new outcome `REPLACED_OLD_UNCONFIRMED`. No-clobber is kept. No unrelated object is deleted or exchanged. The order 4a, 4b, 4v, 4c is unchanged. Tests: `r3_2_*` in `mcp_snapshot_tests.rs` (Windows, hosted).
