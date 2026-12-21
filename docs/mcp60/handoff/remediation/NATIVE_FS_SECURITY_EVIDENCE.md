# Native filesystem security evidence (RT-02 reader, RT-03 writer, RT-07 create-only; run 48197285155)

## Reader (`atm-mcp/src/snapshot_reader.rs`, the only module with a file API or `unsafe`)

- Location: from the process token (Windows `FOLDERID_LocalAppData`) or the user database (macOS), never from the environment
  (`KNOWN_FOLDER_ENV base_resolved=true same_after_env_change=true` on both runners).
- Every folder and the file are opened relative to the checked parent handle. Tests (`tests/reader.rs`): folder replaced after its
  check, ancestor replaced after the walk (`PROTECTED_BY_OS` on Windows: the OS refused the rename, so this case is not staged there),
  file replaced after open, parent component in the base, non-fixed drive root, folder ACL with an allow entry, hard link, FIFO, size
  limit, folder at the file name, linked component, and (RT-07) the status file through the same reader under its own name only.
- NOT_TESTED: a remote or non-local volume and a Windows evidence folder owned by another account (no such volume or privilege on
  hosted runners).

## Writer (`src-tauri/src/mcp_snapshot.rs`, `managed_fs*`)

- Publication states WRITTEN / NOT_WRITTEN / STATE_UNCERTAIN / PREVIOUS_DISPLACED are carried to the answer (RT-03). Fault-hook tests
  `rt03_*` (failed first stat of the stage file, read-back failure after publication, kept displaced file, substitution during
  replacement, metadata failure after the move, failed rollback) are green on both runners.
- RT-07 adds `Slot::CreateOnly`: an existing entry of any kind is refused and left untouched (`rt07_create_only_never_replaces_or_deletes`).
  The writer removes only its own staging file, by verified identity.
- The CI E2E steps write only on the hosted runner account (`e2e_guard`), require the file to be absent, and write create-only:
  `E2E_EXPORT outcome=Created`, `E2E_CHAIN_DESKTOP write=WRITTEN`.

## MSIX packaged process (Phase 7 prototype, Windows runner)

The packaged server, started through its execution alias, read the export that the desktop E2E step wrote to the runner's normal
per-user folder (`MSIX_PROTOTYPE checkpoint_v2 snapshotStatus=DESKTOP_REPORTED`). So on that runner, package identity did not move the
reader to another folder. Not shown: the same on a client Windows edition, or for a package installed from the Store.
