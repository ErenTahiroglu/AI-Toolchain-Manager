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
- The writer counts its leftovers (names that start with `stage-` or `previous-`). At `MAX_RETAINED` (32, an author choice) a new export
  is refused before anything is created (`CI_EXPORT_NOT_WRITTEN`, closed text). No leftover is deleted.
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

1. Close the ATM desktop application so that no export runs.
2. Open the evidence folder `mcp-evidence` under the ATM data folder.
3. If `ece-checkpoint.v1.json` exists, the next export already succeeded. Do nothing, or delete the aside file only after you have
   decided that you do not need the old record.
4. If it does not exist and one `previous-<32 hex>.tmp` file exists, that file is the previous record. Check its content: it is one JSON
   text with `"schema": "atm.ece-checkpoint-snapshot.v1"`. To restore it, rename the file to `ece-checkpoint.v1.json`.
5. If several `previous-*.tmp` files exist, do not guess. Keep all of them. Pick the one with the latest `recordedAt` value only after you
   have read each file.
6. Never move, rename or delete any other file. Do the steps in a copy of the folder first if you are unsure.
This procedure is for a person. ATM does not run it, does not migrate, and does not delete. It was written from the code constants and
tested only as a state model in disposable fixtures.

## Not changed, stated

- The older shared Windows replacement primitive remains for other managed-file-system callers outside the snapshot path. They are unchanged
  by this round and were not re-reviewed here. This round does not arm or broaden the jq pilot.
- No automatic cleanup of `previous-*.tmp` files exists. That is deliberate: deleting by guess is the failure this finding warns about.
