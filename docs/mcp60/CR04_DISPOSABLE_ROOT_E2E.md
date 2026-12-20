# CR-04: the end-to-end chain runs in a disposable root

Status: author documentation, 2026-12-19. Not independently accepted. `src-tauri` parts are verified only by hosted CI.

This note SUPERSEDES the real-profile description in `C1B_C2_STORAGE_AND_TRUST_CONTRACT.md` and `RT07_PROPOSAL_STATUS_DESIGN.md` (the
`e2e_anchor` / `real_anchor_or_panic` guard no longer exists).

## What changed

- The chain (export, MCP read, proposal, desktop confirmation, status read) writes ONLY inside a root that the shared stage
  `tools/ci_verify.sh e2e` creates fresh: `$RUNNER_TEMP/atm-e2e-<run id>`. The stage passes it as `ATM_E2E_DISPOSABLE_ROOT`.
  The account's real application folder is never read or written. (R3.2: the root is NOT removed by the stage; the hosted runner disposes of it. See the Round 3.2 section.)
- `src-tauri/src/e2e_disposable.rs` (standard library only) decides: GitHub Actions and hosted facts (an accidental-execution check, NOT the
  boundary), absolute root with no `.` or `..`, strictly below `RUNNER_TEMP` (component test, so `<temp>-evil` fails), name prefix
  `atm-e2e-`, no overlap with the real per-user folder in either direction, a plain directory (no symlink, no Windows reparse point),
  and empty at the start. Seven unit tests; one mutation check was run (see ledger).
- `ensure_app_folder` creates the application folder only inside that checked root, after it compares the root's native identity with the pin recorded at step 0 (R3.2).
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

## Round 3 (R2-04): handle-bound creation and identity-bound cleanup

- Creation. `e2e_guard::ensure_app_folder` no longer calls `create_dir` on a path text after a separate check. It opens the disposable
  root with `Dir::open_anchor` (the production native walk: from the volume root, handle by handle, refusing a link, junction or other
  redirection in ANY ancestor) and creates `com.erentahiroglu.aitoolchainmanager` RELATIVE TO THAT OPEN HANDLE with
  `create_owner_only_child` (create-only, owner-only, read back). The CREATION itself uses no path text. R3.1 (N6): the path text of the
  root is nevertheless resolved TWICE overall (the pure `disposable_root` decision is lexical, and its `root_is_plain_dir` and
  `root_is_empty` facts are passed as `true` by the R3.1 guard, not measured; then `open_anchor` walks the text again). A
  plain directory swapped in at that path between the two steps is not detected, a link is. Earlier text that said "no second lookup" was
  too strong and is withdrawn. A folder that already exists (an earlier step of the same chain) is
  accepted only if it opens without following a link and is owner-only for this user. It is never replaced or deleted.
- Tests (desktop crate, hosted CI; the R3 names for the happy path and the redirected root were replaced by `r3_2_*` tests below):
  `r2_04_a_link_at_the_app_folder_name_is_refused_and_its_target_is_untouched`, `r2_04_an_existing_folder_that_is_not_owner_only_is_refused` (unix),
  `r2_04_the_creation_is_bound_to_the_root_handle` (source check). The link tests print `NOT_RUN` where an account cannot create links.
- Cleanup (WITHDRAWN in Round 3.2): the R3 identity-bound `rm -rf` and `E2E_ROOT_PRESERVED` no longer exist. See the Round 3.2 section.
- What stays as before: lexical comparison of the root against the runner temp folder and the account's native base is a pre-check, not
  filesystem identity; the hosted-runner facts (`GITHUB_ACTIONS`, `RUNNER_ENVIRONMENT`) are an accidental-execution guard and NOT native
  host attestation; the workflow condition (GitHub-hosted runner only) is an additional boundary. A caller-selected root override stays
  prohibited in production: the production reader has no such input, and `atm-mcp/build.rs` plus the feature scan keep the test authority out
  of the default build.
- Evidence classes (kept separate): (a) real child process: the MCP server binary answers over its pipes in `e2e` and `e2e_chain`;
  (b) injected readers: the positive snapshot and status reads use `read_under` / `read_file_under` with the disposable base (the production
  native reader core, a test entry point, not the production base selection); (c) pure decisions: `e2e_disposable` (std only).

## Round 3.2 (R31-01): [SUPERSEDED by Round 3.3 below] the lifecycle is bound to the native identity of the runner-created root; no application-directed cleanup

This section REPLACES the "identity-bound cleanup" bullet and the `disposable_anchor_or_panic` description above. The R3.1 text that says the
stage removes the root, prints `E2E_ROOT_PRESERVED` or prints `removed=true` is withdrawn: nothing in the application or in the shared stage
removes the root now.

- **Who creates, who disposes.** The runner (the `stage_e2e` shell step) creates `$RUNNER_TEMP/atm-e2e-<run id>`. The hosted runner disposes
  of it when the job ends. The application does no recursive removal. The shared stage has no `rm -rf` and prints nothing about removal.
- **Native identity, captured from the opened object.** Step 0 is the ignored test `e2e_bind_disposable_root` (`e2e_guard::bind_root`). It opens
  the root through `Dir::open_anchor` (handle walk from the volume root, a link or junction in any ancestor is refused) and reads
  `Dir::identity()` (volume serial and file index on Windows, device and inode on macOS) from that handle. A shell `stat` inode is not used:
  it is not a native object identity. The test also requires the root to be EMPTY (measured through the handle, no longer supplied as `true`)
  and to be the DIRECT child `<RUNNER_TEMP>/<name>`: the child of the already opened `RUNNER_TEMP` folder with that name must be the same
  object, on the same volume (ancestor and volume constraints, proved with handles, not with text).
- **Pin outside the root.** The identity is written create-only to `$LOG/e2e/root.pin` (`ATM_E2E_ROOT_PIN`). A pin inside the root is refused.
  Nothing is written into the root by step 0.
- **Every later step compares before it writes.** `reopen_anchor_or_panic`, `ensure_app_folder` and `assert_root_still_bound` open the root
  again, repeat the ancestor proof and compare the identity with the pin. A different plain directory under the same name (replaced root), a
  changed ancestor, a redirected ancestor, a missing or damaged pin: refused with a fixed reason, before the application folder is created.
  The application folder is created RELATIVE TO THE VERIFIED ROOT HANDLE, and the desktop export writes through the handle of that folder.
- **Final step.** `e2e_root_is_still_the_bound_root` runs after the chain. A failed final check fails the stage and the root stays.
- **Report.** `E2E_CHAIN_OK ... created_by=runner identity_captured=true writes_completed=true retained_for_runner_disposal=true
  application_directed_recursive_deletion=none`. `removed=true` is never printed.
- **Tests (disposable fixtures, hosted CI):** `r3_2_the_happy_path_binds_checks_and_creates_through_the_verified_handle`,
  `r3_2_a_replaced_root_is_refused_before_any_write`, `r3_2_an_identity_mismatch_before_the_desktop_write_creates_nothing`,
  `r3_2_a_mismatch_between_stages_is_refused_and_earlier_files_are_preserved`, `r3_2_a_redirected_ancestor_is_refused`,
  `r3_2_a_root_that_is_not_the_direct_child_of_the_runner_temp_is_refused`,
  `r3_2_bind_refuses_a_used_root_an_existing_pin_and_a_pin_inside_the_root`, `r3_2_unrelated_descendants_are_preserved`,
  `r3_2_there_is_no_application_directed_removal` (source scan of the guard and of the stage). Python: `tests/test_ci_desktop_gates.py`.
- **Limits (stated).** (1) The root is empty and created by the runner BEFORE step 0 captures its identity; the capture window is the time
  between `mkdir` and the next command. (2) The pin, the environment variables and the runner markers are scheduling safeguards, not
  attestation: a program with the runner's rights can edit them. (3) The production writer of the chain-2 status record opens the application
  folder again by its path text; the guard checks the root before and after that call and cannot make the production reopen handle-bound.
  (4) Disposal is the runner's, so a failed job leaves the root until the runner is recycled.

## Round 3.3 (R31-01): native creation, verified handles for every operation

This section REPLACES the Round 3.2 text where they differ. Withdrawn from Round 3.2: "the runner (the shell) creates the root", the root-only pin
(`atm-e2e-root-pin-v1`), `bind_root`, `check_root`, `reopen_anchor_or_panic`, `ensure_app_folder`, `assert_root_still_bound`, and the limit
"(3) the production writer opens the application folder again by its path text".

- **Native creation.** The ignored test `e2e_bind_disposable_root` calls `e2e_guard::create_fixture_or_panic`. It opens `RUNNER_TEMP` with the
  anchor walk, creates the root as an owner-only child of that handle (create-only: an existing folder, file or link is refused and left alone),
  creates the application folder as an owner-only child of the root handle, and records the NATIVE identity of both objects (from the handles
  that created them) in the pin. The shell creates nothing; it only refuses an existing root.
- **Pin v2** (outside the root, create-only): `atm-e2e-fixture-pin-v2`, `root=<volume>:<object>`, `app=<volume>:<object>`, 16 lower-case hex digits
  each, exactly three lines. Windows: volume serial + file index of `BY_HANDLE_FILE_INFORMATION`. macOS: `st_dev` + `st_ino`. No inode-only form.
- **Every later operation consumes a verified handle.** `bound_app_or_panic` re-opens the root (anchor walk, ancestor proof), compares its identity
  with the pin, opens the application folder as a child of THAT handle, compares its identity with the pin and requires owner-only. The export
  step writes through that handle. The desktop step puts it into `mcp_status::Target::bound`; `mcp_status::publish` opens no path. The
  desktop reads the record back through the handle. Both positive MCP readers call `snapshot_reader::read_file_under_bound`, which compares the
  identities of the folders its OWN handle walk opened with the pin and continues from those handles.
- **Limits (stated).** (1) The pin, the environment variables and the runner markers are not attestation. (2) `mcp-evidence` has no pin of its
  own: the writer creates it, and the reader opens it, relative to the verified application-folder handle. (3) The anchor walk that opens
  `RUNNER_TEMP` and the root by path text is the verification step itself; the identity is read from the handles it opens. (4) Windows refuses
  to rename a folder that has an open handle, so a substitution AFTER a handle is held cannot run there; those tests print
  `PROTECTED_BY_OS` and do not claim the scenario ran. The substitution BEFORE the handle is taken is exercised on every OS. (5) The runner
  disposes of the root.
- **Tests.** `r3_3_*` in `e2e_guard.rs`, `mcp_status_tests.rs` (hosted CI); `r33_*` in `atm-mcp/tests/reader.rs` (local and hosted);
  `tests/test_ci_desktop_gates.py`.

