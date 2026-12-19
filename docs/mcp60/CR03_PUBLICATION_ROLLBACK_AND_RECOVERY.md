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
- Remaining limit: the existing verified cleanup on macOS still has a check-to-unlink window that the OS offers no primitive to close.

## Windows: replacement is move-aside, publish, delete-aside (mcp_snapshot.rs steps 4a to 4c)

- Step 4a moves the verified old file to a temporary `previous-<id>.tmp` name. Step 4b publishes the new file into the now free name with a
  no-clobber rename. Step 4c deletes the aside file by its verified identity.
- EMPTY SLOT: between 4a and 4b there is no file at the evidence name. The MCP server then reports that nothing was exported. The interval is
  the time of one rename call.
- INTERRUPTION: if the process ends between 4a and 4b, the old record stays in the folder under `previous-<id>.tmp`, no file is at the evidence
  name, and no code removes the aside file. The next export finds a free name and creates the file (no-clobber). The old bytes remain
  recoverable by a person: rename the aside file back to `ci-checkpoint-snapshot.v1.json` if the newer export is not wanted.
  Test: `cr03_the_state_after_an_interrupted_move_aside_is_recoverable_and_deletes_nothing` models that exact state (a real kill cannot be
  staged inside a unit test).
- If 4b fails, the old file is moved back by identity. If that also fails the outcome is `PreviousDisplaced` and the aside file is kept.

## Not changed, stated

- The older shared Windows replacement primitive remains for other managed-file-system callers outside the snapshot path. They are unchanged
  by this round and were not re-reviewed here. This round does not arm or broaden the jq pilot.
- No automatic cleanup of `previous-*.tmp` files exists. That is deliberate: deleting by guess is the failure this finding warns about.
