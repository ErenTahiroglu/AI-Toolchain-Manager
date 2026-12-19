# CR-04: the end-to-end chain runs in a disposable root

Status: author documentation, 2026-12-19. Not independently accepted. `src-tauri` parts are verified only by hosted CI.

This note SUPERSEDES the real-profile description in `C1B_C2_STORAGE_AND_TRUST_CONTRACT.md` and `RT07_PROPOSAL_STATUS_DESIGN.md` (the
`e2e_anchor` / `real_anchor_or_panic` guard no longer exists).

## What changed

- The chain (export, MCP read, proposal, desktop confirmation, status read) writes ONLY inside a root that the shared stage
  `tools/ci_verify.sh e2e` creates fresh: `$RUNNER_TEMP/atm-e2e-<run id>`. The stage passes it as `ATM_E2E_DISPOSABLE_ROOT`.
  The account's real application folder is never read or written. The root is removed at the end and the stage fails if it remains.
- `src-tauri/src/e2e_disposable.rs` (standard library only) decides: GitHub Actions and hosted facts (an accidental-execution check, NOT the
  boundary), absolute root with no `.` or `..`, strictly below `RUNNER_TEMP` (component test, so `<temp>-evil` fails), name prefix
  `atm-e2e-`, no overlap with the real per-user folder in either direction, a plain directory (no symlink, no Windows reparse point),
  and empty at the start. Seven unit tests; one mutation check was run (see ledger).
- `ensure_app_folder` creates the application folder only inside that checked root, after it re-checks the parent as a plain directory.
  The earlier absolute `create_dir` on the real path is gone.
- The MCP read steps run IN PROCESS through the shared native reader core (`read_under`, `read_file_under`) and the tool functions with an
  injected reader. The built binary does not read the disposable root, because the shipped reader has no location override by design.
  The binary's own location logic is covered by the process tests, not by this chain. Step 1 (proposal) still uses the real binary.
- Boundary of the guard: the workflow step condition (`runner.environment == 'github-hosted'`) plus the path rule. A same-host actor who sets
  every fact can still pick a root below `RUNNER_TEMP`; that only writes inside a throw-away folder.

## Release guard for the synthetic test feature

`atm-mcp/build.rs` refuses the feature `synthetic-e2e` when `OPT_LEVEL` is not `0` or the profile is `release`. The older
`not(debug_assertions)` compile error stays, but the decision no longer depends on it. Checked by hand: `opt-level=3` with the feature
failed before and passes the refusal now; `--release --features synthetic-e2e` is refused; the plain dev build passes.
A source pin (`source_scan::cr04_...`) keeps `debug_assertions` out of the build script.

## Not covered

- Real-profile resolution is no longer exercised by CI chain steps. The native location functions keep their unit and parity tests.
- `ci.yml` calls the same stage but cannot run on the review branch: NOT_RUN there.
