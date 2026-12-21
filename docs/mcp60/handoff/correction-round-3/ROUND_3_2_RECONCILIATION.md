# Round 3.2: reconciliation of R31-01..R31-05

Written 2026-12-20. This file ADDS to the Round 3 and Round 3.1 handoff. It does not rewrite them.

Source candidate: `738d1ed7287bba5b3543666b54c2d955682828c3` on `review/mcp60-s1-windows-v3` (a later docs-only commit may follow; it changes no code).
Path: `70e7c14` (the five corrections) -> `738d1ed` (fixes for the EGM findings of section 5).
Hosted run **50631736433** (workflow "ATM MCP MVP review-branch verification", exact SHA `738d1ed`): SUCCESS. Windows job `156231834946` (`windows-x64-msvc`) SUCCESS. macOS job `156231835147` (`macos-arm64`) SUCCESS.
Artifacts of the run: **0**. Protected refs after the push: `main` `ecf4cea4ad5db97f30b9fa89be787e6579274c55`, `development` `0fa04d8d30b2ce416ff5909f6d27af738c49326e` (unchanged).
No pull request, merge, dispatch, release, install, removal or jq allowance change was made. #59, #60, #61 stay OPEN. NEXT-13 stays PAUSED.

Input report note. The order named the independent report with SHA-256 `0a65de7b...2d03` and 21127 bytes. The file on disk (`_local-evidence/ATM_MCP_Round_3_1_Independent_Review.md`) has SHA-256 `5dd1bcdc...f595` and 8328 bytes. That is a MISMATCH. The disk file was not used. The report text pasted in the order was the authority. The mismatch is recorded here and in the private ledger.

## 1. Closure matrix

| ID | Status | Change (source) | Tests (name; where they ran) |
|---|---|---|---|
| R31-01 (P2) | CLOSED, with limits (section 6) | `src-tauri/src/e2e_guard.rs`: `open_bound`, `bind_root`, `check_root`, `verified_root`, `ensure_app_folder`, `adopt_or_create_app_folder`; `tools/ci_verify.sh` `stage_e2e` (no `rm -rf`, no `stat`, pin outside the root, step 0 and a final check); tests `e2e_bind_disposable_root`, `e2e_root_is_still_the_bound_root` in `mcp_export_tests.rs`; `docs/mcp60/CR04_DISPOSABLE_ROOT_E2E.md` | `r3_2_the_happy_path_...`, `r3_2_a_replaced_root_is_refused_before_any_write`, `r3_2_an_identity_mismatch_before_the_desktop_write_creates_nothing`, `r3_2_a_mismatch_between_stages_...`, `r3_2_a_redirected_ancestor_is_refused`, `r3_2_a_root_that_is_not_the_direct_child_...`, `r3_2_bind_refuses_...`, `r3_2_unrelated_descendants_are_preserved`, `r3_2_there_is_no_application_directed_removal` (both OS, hosted) |
| R31-02 (P3) | CLOSED | `atm-mcp/src/supervisor.rs` `begin_write`, `is_writing`, `writing`; `writer.rs` `submit_with_done`; `guard.rs` `Session::begin_write`, `finish_write`, `send_line`, `receive` (park for a writing id, `front_waits_for_a_write`, wake on `freed`) | `an_id_stays_reserved_while_its_answer_is_being_written`, `a_malformed_frame_with_an_id_that_is_being_written_gets_no_reply`, `a_cancel_during_an_active_write_changes_nothing`, `a_complete_write_retires_the_admission_and_a_failed_write_ends_the_session`, `the_id_stays_reserved_while_...`, `on_done_runs_after_the_write_for_written_and_withdrawn_lines` (local and hosted, four feature sets) |
| R31-03 (P3) | CLOSED, Windows (hosted only) | `src-tauri/src/mcp_snapshot.rs`: `holds`, `Held`, `replace_checked` (4b and 4c branches), `roll_back`; new outcome `WriteOutcome::ReplacedOldUnconfirmed` -> `REPLACED_OLD_UNCONFIRMED` in `mcp_export.rs`, `CiEvidencePanel.tsx`; the order 4a->4b->4v->4c is unchanged | `r3_2_a_successful_restoration_move_is_not_reported_as_restored_when_the_name_changed`, `r3_2_a_missing_aside_file_is_uncertain_not_kept`, `r3_2_a_taken_name_at_step_4b_...`, `r3_2_step_4b_failure_with_a_missing_aside_file_is_uncertain`, `r3_2_step_4b_failure_says_not_published_only_when_the_old_file_is_back`, `r3_2_a_failed_removal_is_described_by_what_the_aside_name_holds` (Windows, hosted); TS test for the new label |
| R31-04 (P3) | CLOSED | `.github/msix-prototype/ownership.py` (`expected_from_package`, `classify`); `mcp-mvp-review.yml` MSIX step (expected identity from the generated package, pre-install state, `OURS` required before any removal, late verdict never removes) | `tests/test_msix_ownership_contract.py` (14 cases incl. `[null]` shapes), `tests/test_msix_probe_contract.py`; hosted log: `ownership=OURS`, `cleanup_complete=True`, `snapshotStatus=NOT_ASSESSED reason=NO_SNAPSHOT` |
| R31-05 (P3) | CLOSED | `tools/ci_verify.sh` `expect_ignored_exact` (the only gate; no `sort -u`); `IGNORED_EXACT label=... count=...` | `tests/test_ci_desktop_gates.py` class `IgnoredGateBehavior` (duplicate, missing, different, correct multiset, empty log); hosted: `IGNORED_EXACT` counts 2, 4, 2, 4 per feature set |

## 2. Failing-before and passing-after (actual)

* R31-01. The guard of `HEAD` `6718817` was compiled with the real `managed_fs` in a scratch crate (outside the repository). A replaced root: the OLD guard created the application folder in the replacement (`OLD_GUARD_RESULT created_in_replacement=true`, the refusal assertion failed). The scenario was written by inlining the two calls of the old `ensure_app_folder`. After: the same real native code ran the new guard tests locally: 21 passed, 0 failed (Windows). Hosted: all `r3_2_*` guard tests passed on both OS.
* R31-02. On the old code three new tests failed (two terminal messages for id 1 in the malformed-frame test). After: `cargo test --lib` 64 passed. The EGM wakeup test failed with the wakeup disabled (`admitted without a new stdin line: Elapsed`) and passed with it.
* R31-05. The OLD `expect_ignored` accepted a duplicated ignored name (`OLD_GATE_ACCEPTED_THE_DUPLICATE`). The new gate rejects it (6 behaviour tests).
* R31-03. `src-tauri` cannot be built on the author machine (EL-02). The six `r3_2_*` recovery tests have no failing-before run. Hosted CI on `738d1ed` is the only evidence; they passed on Windows.
* R31-04. The pure decision tests ran locally (Python). The workflow itself ran only on the hosted runner (success).

Counts, hosted run 50631736433: desktop suite Windows 1170 passed, 0 failed, 6 ignored; macOS 1168 passed, 0 failed, 6 ignored. `MCP_VERIFY_OK feature_sets=4` on both OS. `DESKTOP_CRITICAL_TESTS_OK` lists the four E2E-class ignored tests. CONFIG-02C: 66 pass, 4 skipped, 0 fail on both OS. Local: Python full suite 583 tests (two working-tree-versus-HEAD guards fail only while files are uncommitted; they were green on the committed tree in the hosted run); `ci_verify.sh mcp` `MCP_VERIFY_OK feature_sets=4`.

Hosted proof lines of R31-01 (both OS): `E2E_ROOT_BOUND created_by=runner identity=native identity_captured=true writes_into_root=none`, then the chain, then `E2E_ROOT_STILL_BOUND identity=unchanged retained_for_runner_disposal=true application_directed_deletion=none`, then `E2E_CHAIN_OK ... created_by=runner identity_captured=true writes_completed=true retained_for_runner_disposal=true application_directed_recursive_deletion=none`. No line says `removed=true`.

## 3. Behaviour in plain words

* R31-01. The runner creates the root. The test binary opens it through the native walk and reads the volume and object identity from the open handle. It requires the root to be empty and the direct child of `RUNNER_TEMP`. It stores the identity in a pin outside the root. Every later step opens the root again, repeats the ancestor proof and compares with the pin before it writes. The application never removes the root.
* R31-02. A request id stays reserved while its answer is written. A new frame with that id waits in the parking lot and is admitted after the write. A malformed frame with that id gets no reply. A cancel during the write is ignored. The parked request is woken when the slot is freed.
* R31-03. "Restored" and "kept aside" are said only after the name was read again and holds the same object. If that cannot be shown, the result is `Uncertain`, or the new `REPLACED_OLD_UNCONFIRMED`. Nothing is deleted or exchanged to improve the picture.
* R31-04. The expected package identity comes from the generated package. A pre-existing match is refused. Only one installed package that matches every field after a successful install is `OURS` and removable. Anything else stays on the runner and fails the cleanup gate.

## 4. Five-tool ledger (honest)

| Tool | Use this round |
|---|---|
| Superpowers | TDD and systematic-debugging skills were invoked at the start; red-green evidence is in section 2 where it exists. No retrospective TDD claim is made for R31-03 (no local build) or for the workflow edit. |
| EGM | Three fresh reviewers (`egm-codebase-details`), one per boundary: filesystem (R31-01, R31-03), transport (R31-02), CI/MSIX (R31-04, R31-05, e2e stage). Findings in section 5. |
| Fastsh | Used successfully inside its configured root (`rg`, `git status`, `rg` of gate names in one batch). Root not changed. |
| Graphify | `graphify update` on the export of `70e7c14` (6948 nodes, 17430 edges); `explain ensure_app_folder` and a `begin_write` query. The export does not contain the small `738d1ed` fixes. |
| Codebase Memory MCP | `index_repository` (fast) on the same export, project `atm-r32-final` (7386 nodes). `trace_path ensure_app_folder`: callers are exactly the two E2E tests. `Supervisor.begin_write` callers: the graph shows only `Session::begin_write`; the call from the closure in `send_line` was verified from source with `rg`. |

## 5. EGM findings and disposition

| # | Sev | Finding | Disposition |
|---|---|---|---|
| T1 | P2 | Missed wakeup: a parked request waited only on stdin, so it could stay unanswered after the write ended | FIXED (`select` on `freed` and the cancel-safe `read_frame`); test starts `receive` before the write ends; fails with the fix disabled |
| T2 | P3 | `wrote` was true for an id that was never admitted | FIXED (`write && is_writing`) |
| T3 | P3 | Two tests waited on `is_active` and passed only by timeout | FIXED (`is_writing`) |
| T4 | P3 | Writer test name said "failed" but covered only written and withdrawn | FIXED (renamed, mirrored in `ci_verify.sh`; the failed write is covered in `guard.rs`) |
| T5 | nit | README text said the id is retired at dequeue | FIXED |
| M1 | P2 | MSIX: PowerShell sends `[null]` for an empty result, so every clean run would be refused | FIXED in PowerShell and in `classify`; tests with the PowerShell shapes |
| M2 | P3 | MSIX contract tests only grep the workflow | PARTLY: added shape tests for `classify`; no PowerShell execution test; the hosted run is the real proof |
| M3 | P3 | Final cleanup check outside try/catch | FIXED (`package_verify_failed`); the other `Test-Path` checks stay unguarded (they do not throw for a missing path) |
| M4 | nit | `$installed.Count` printed the key count | FIXED (`@($installed).Count`; hosted `installed_count=1`) |
| M5 | nit | Negative controls assert only a non-zero exit | LEFT (the positive controls guard the bash setup) |
| F1 | P3 | Headline text said "every later step compares before it writes"; the chain-2 status write is only checked before and after | FIXED in the module text and the stage comment; limit 3 in section 6 |
| F2 | P3 | Stale text in `CR04_DISPOSABLE_ROOT_E2E.md` (removal, old test names) | FIXED; historical handoff files are left as history |
| F3 | nit | Empty pin path gave a misleading reason | FIXED (`E2E_GUARD_NO_PIN_ENV`) |
| F5 | P3 | `roll_back` Published branch claimed "kept" without reading the aside name | FIXED (reads it); no dedicated test for this branch |
| F6-F8 | nit | `Replaced` after an empty aside name; hook name `after-restore` also fires when the move failed; 4b `Uncertain` returns `displaced_kept=false` | LEFT (conservative; no false claim) |

## 6. Unresolved limits

1. The root is created by the runner before step 0 captures its identity. The window is the time between `mkdir` and the next command.
2. The pin, the environment variables and the runner markers are scheduling safeguards. A program with the runner's rights can edit them. They are not attestation.
3. The production status write of chain step 2 opens the application folder again by path text. The guard checks the root right before and right after. It cannot check inside that call. `atm-mcp/tests/e2e.rs` and `e2e_chain.rs` read the root from the environment without the pin check.
4. A failed job leaves the root until the runner is recycled.
5. R31-03 has Windows tests only; macOS keeps its source compatibility and the Round 3.1 retention rule (D-R31-1, temporary).
6. Parity stays scoped: equivalent permanent-only stages, not an actual `ci.yml` run, merge-tree CI or post-merge CI.
7. No local build of `src-tauri` exists (EL-02). Hosted CI is the only judge of that crate.

## 7. Windows-first integration and trusted-delivery steps (owner decisions, not done here)

1. Independent targeted review of R31-01..05 (not started).
2. Owner decision on opening the pull request and on actual `ci.yml` / merge-tree CI.
3. Merge to `development` only after those gates; macOS physical acceptance and macOS distribution stay deferred.
4. Trusted delivery of the Windows MCP build stays a separate owner decision. No release, artifact or install was made.

## 8. Final word

`ATM_MCP_ROUND3_2_READY_FOR_TARGETED_INDEPENDENT_REVIEW`. No known material blocker remains. Limits are in section 6.
