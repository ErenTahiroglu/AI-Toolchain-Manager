# Round 3.3: reconciliation of R31-01 (the only open finding)

Written 2026-12-20. This file ADDS to the Round 3, 3.1 and 3.2 handoff. It does not rewrite them.

Scope: R31-01 only. R31-02..R31-05 were not touched; their tests are unchanged and still required.
Code candidate: `5d0ddd19636ef4edc6906d196c25a856012d2523` on `review/mcp60-s1-windows-v3` (path: `e204bc5` the correction -> `2bb5d9c` EGM follow-ups and docs -> `5d0ddd1` one fix, see section 7). Later commits are documentation only.
No pull request, merge, dispatch, release, install, removal or jq allowance change was made. #59, #60, #61 stay OPEN. NEXT-13 stays PAUSED.

## 1. What was wrong (confirmed from source)

1. `install_flow_tests.rs` held a verified application-folder handle but built `mcp_status::Target` from a PATH. `publish` then called `Dir::open_anchor(&target.anchor)`.
2. `atm-mcp/tests/e2e.rs` passed the environment path to `read_under`. `e2e_chain.rs` passed it to `read_file_under`. Neither compared the folders it opened with the pin.
3. The shell created the root before the native guard captured its identity.
4. Also found: the R3.2 guard pinned only the ROOT. A replaced application folder with an unchanged root was adopted (failing-before, section 3).

## 2. Call-path table (every fixture operation)

| Operation | Native object opened or created | Expected identity source | Identity checked | Handle consumed | Later path lookup | Test evidence | Remaining limit |
|---|---|---|---|---|---|---|---|
| 0 Creation (`e2e_bind_disposable_root`, `create_fixture`) | `RUNNER_TEMP` (anchor walk, links refused); root created as owner-only child of that handle; app folder created as owner-only child of the root handle | none (this step is the source); pin v2 written create-only outside the root | the name resolves, through the `RUNNER_TEMP` handle, to the created object; same volume | the created `Dir` handles | pin file by path (create-only, outside root); `temp.child(name)` for comparison only | `r3_3_the_happy_path...`, `r3_3_an_existing_root_is_refused_without_adoption`, `r3_3_creation_refuses_a_used_pin...`, `r3_3_a_root_that_is_not_the_direct_child...`, `r3_3_a_redirected_ancestor_is_refused` | macOS: `mkdirat` then `openat` by name (EGM F1) |
| 1 Export write (`e2e_export_writes_the_snapshot_for_the_mcp_reader`) | `bound_app_or_panic`: root by anchor walk, app as child of the root handle | pin v2 | root identity, then app identity, then owner-only | app `Dir`; `write_file` opens `mcp-evidence` relative to it | none | hosted E2E; `r3_3_the_chain_consumes_verified_handles...` (scan) | pin not attestation |
| 2 MCP checkpoint read (`atm-mcp/tests/e2e.rs`) | `read_file_under_bound`: handle walk from the volume root | pin v2 via `fixture_pin::load_from_env` | root and app identities of the folders the walk opened, BEFORE `mcp-evidence` is opened | the same handles down to the file | none below the root | `r33_a_replaced_application_folder...`, `r33_a_replaced_root...`, `r33_a_valid_checkpoint_in_a_replacement_fixture...`, `r33_a_pin_with_other_identities...`, `r33_both_positive_e2e_readers_use_the_bound_entry_point` | `mcp-evidence` has no pin of its own (opened relative to the verified app handle) |
| 3 Status write (`rt07_e2e_chain_2_desktop`) | `bound_app_or_panic`, then `Target::bound(app)` | pin v2 | before the write (`bound_app_or_panic`) and after it (`assert_fixture_still_bound`) | the same app `Dir` inside `Mutex<Dir>`; `publish` calls `write_file(&anchor, ...)` | none (`publish` has no `open_anchor`; scan test) | `r3_3_the_status_record_goes_through_the_open_handle_and_never_through_the_name`, `r3_3_the_publication_core_opens_no_path`, existing `rt07_*` publish tests | Windows: a held handle blocks the rename, so the substitution test reports `PROTECTED_BY_OS` there |
| 4 MCP status read (`e2e_chain.rs`) | `read_file_under_bound` with `ProposalStatus` | pin v2 | as step 2 | as step 2 | none | `r33_the_status_reader_is_bound_the_same_way`, `r33_a_valid_status_record_in_a_replacement_fixture...` (synthetic-e2e) | as step 2 |
| 5 Read-back in the desktop test | new `bound_app_or_panic`, `child(mcp-evidence)`, `read_file` | pin v2 | root, app | verified app handle | none | hosted E2E | none |
| 6 Final check (`e2e_root_is_still_the_bound_root`) | `check_fixture` | pin v2 | root, app, owner-only | handles for comparison only | re-walks the path to compare; writes nothing | hosted E2E | the runner disposes of the root |

Disposal: no application-directed removal exists (scan test `r3_3_there_is_no_application_directed_removal`).

## 3. Failing-before and passing-after (actual)

* Replaced application folder, root unchanged. The R3.2 guard (`HEAD` file, compiled with the real `managed_fs` in a scratch crate outside the repository) adopted the replacement and stage two landed in it (`OLD_GUARD_R32 adopted_replacement_app=true stage_two_in_original=false`). The new guard refuses it with `E2E_GUARD_APP_IDENTITY_MISMATCH` (test `r3_3_a_replaced_application_folder_is_refused_while_the_root_still_matches`).
* Reader. The unbound reader returns the replacement's valid checkpoint and valid status record, and the tools report `DESKTOP_REPORTED` (asserted as FAILING-BEFORE inside the `r33_*` tests). The bound reader returns `PathRefused`; the tools report `NOT_ASSESSED` with `SNAPSHOT_PATH_REFUSED` or `STATUS_PATH_REFUSED`, and no observation.
* Status writer. Failing-before exists only where the OS lets the substitution run (macOS). On Windows an open handle blocks the rename, so the writer test prints `PROTECTED_BY_OS ... the substitution did NOT run` and still asserts that the record is in the verified folder. The old by-path writer cannot be run on Windows to show a failure there. This is stated, not hidden (EGM F3).
* Honest local gaps: the four link-based tests print `NOT_RUN` on the author machine (no link privilege); `src-tauri` cannot be built here (EL-02), so the desktop-side tests ran locally only for the guard, in a scratch crate with the real `managed_fs`: 37 passed (the two scratch failures are the intentional old-guard copy). `mcp_status_tests` and the chain tests are judged by hosted CI only.
* TDD note: for the reader the implementation was written before its tests; the failing-before is asserted inside the tests against the unbound entry point.

## 4. Local results

`ci_verify.sh mcp`: `MCP_VERIFY_OK feature_sets=4` (248 tests passed in the full feature set, 4 ignored). `cargo fmt --check` clean in `atm-mcp` and `src-tauri`; clippy `-D warnings` clean (part of the stage). Python: 586 tests OK, 58 skipped.

## 5. Five-tool ledger

| Tool | Use |
|---|---|
| Superpowers | TDD, systematic-debugging and verification skills in force (loaded earlier in the session); see the TDD note above |
| EGM | One fresh `egm-codebase-details` reviewer on the filesystem lifecycle with the explicit task to find a pathname reopen after the last verified handle. Result: no P1/P2. Findings F1..F8 in section 6 |
| Fastsh | `rg` and `git` in one batch inside its root |
| Graphify | `graphify update` on an export of `e204bc5` (8013 nodes, 19501 edges); `explain` of `create_fixture` and `read_file_under_bound` |
| Codebase Memory | project `atm-r33-final` (14244 nodes); `trace_path read_file_core` shows the bound entry as one of its callers. The graph found no caller for `mcp_status::publish` (path-qualified call); the one production caller was verified with `rg` (`install_flow.rs`, `report_to_mcp`) |

Graphify and Codebase Memory index `e204bc5`; the follow-up commit changes comments, one assertion and docs only.

## 6. EGM findings and disposition

| # | Sev | Finding | Disposition |
|---|---|---|---|
| F1 | P3 | macOS creation: `mkdirat` then `openat` by name; the pinned identity is of what the name resolved to just after creation | DOCUMENTED (module doc, this file). Same-user microsecond race. Windows returns the created handle |
| F2 | P3 | Local tests build the pin with the reader's own capture; numeric parity of writer and reader is shown only by a source scan and the hosted run | DOCUMENTED: the hosted run on both OS with the two bound positive reads is the executing evidence |
| F3 | P3 | Windows status-writer substitution test cannot run the substitution | DOCUMENTED (section 3) |
| F4 | P3 | `NOT_RUN` returns count as ok in the two synthetic-feature status tests | DOCUMENTED, not changed |
| F5 | P3 | link test only asserted `is_err()` | FIXED (`!= Missing`) |
| F6 | nit | stale "workflow creates the root" text | FIXED |
| F7 | nit | the bound entry points are `doc(hidden)` public in the default build; unreachable (`read_evidence` passes `None`; no env var, no tool argument) | ACCEPTED; no FFI added |
| F8 | nit | ReFS file index is truncated on both sides | ACCEPTED |

## 7. Hosted verification

* Run 50668916798 on `2bb5d9c`: FAILED on both OS. Cause: two crate-wide source-scan tests (`only_the_explicit_export_module_reaches_the_snapshot_module`, `rt07_the_status_write_exists_in_test_builds_only`) found the literals `mcp_snapshot` and `Target { anchor` inside the guard's own source text. 1171 (macOS) and 1173 (Windows) other tests passed, including all new `r3_3_*` tests. Fix in `5d0ddd1`: the literals are no longer in `e2e_guard.rs`. This is a real defect of `2bb5d9c`, found by hosted CI, not by a local run (EL-02).
* Run **50671316500** on `5d0ddd1` (workflow "ATM MCP MVP review-branch verification", exact SHA): SUCCESS. Windows job `156355806187` SUCCESS. macOS job `156355805994` SUCCESS. Artifacts: **0**.
* Desktop suite: Windows 1175 passed, 0 failed, 6 ignored. macOS 1173 passed, 0 failed, 6 ignored. `MCP_VERIFY_OK feature_sets=4` on both. `DESKTOP_CRITICAL_TESTS_OK` lists the four E2E-class ignored tests on both.
* Executed E2E lines on both OS: `E2E_FIXTURE_CREATED created_by=native_test_setup create_only=true root_identity_captured=true app_identity_captured=true identity=native`, `E2E_EXPORT outcome=Created`, `E2E_MCP snapshotStatus=DESKTOP_REPORTED` (bound read), `E2E_CHAIN_STATUS statusState=DESKTOP_REPORTED ... planMatches=true operationMatches=true` (bound read), `E2E_FIXTURE_STILL_BOUND root_identity=unchanged app_identity=unchanged ...`, `E2E_CHAIN_OK ... created_by=native_test_setup identity_captured=true app_identity_captured=true bound_handles=true ... application_directed_recursive_deletion=none`. These lines are the executing evidence that the numeric identities of the desktop writer and of the MCP reader agree on both OS (EGM F2): both bound positive reads succeeded against a pin written by the desktop.
* Reader substitution test after the identity check: macOS `SUBSTITUTION_EXERCISED` (the swap ran, the read stayed in the verified folder); Windows `PROTECTED_BY_OS` (the OS refused the rename; not claimed as run).
* The output of passing desktop tests (the `r3_3_*` status-writer test prints `SUBSTITUTION_EXERCISED` or `PROTECTED_BY_OS`) is captured by the test harness and is not in the log; only the pass is recorded.
* Protected refs after the pushes: `main` `ecf4cea4ad5db97f30b9fa89be787e6579274c55`, `development` `0fa04d8d30b2ce416ff5909f6d27af738c49326e` (unchanged). The 18 CRLF-only files and the owner's untracked files are untouched.

## 8. Next steps (owner)

Independent acceptance of R31-01 only: `CODEX_PROMPT.md` in this folder. Then the separate decisions (pull request, actual `ci.yml` run, merge-tree CI, post-merge development CI, trusted delivery).
