# Proposal and receipt evidence (RT-07, RT-09; run 48197285155)

Design: `docs/mcp60/RT07_PROPOSAL_STATUS_DESIGN.md`. Owner conditions (2026-12-08, option A) and where each is met:

| Condition | Evidence |
|---|---|
| Real MCP → Desktop → MCP synthetic chain | Workflow step "RT-07 end-to-end chain": the built MCP binary (feature `synthetic-e2e`) gives the selector; the desktop confirms and writes; the built binary reads it back. Both runners: `E2E_CHAIN_STATUS statusState=DESKTOP_REPORTED outcome=COMPLETED planMatches=true operationMatches=true mismatchReason=STATUS_PROPOSAL_MISMATCH`. |
| Only on temporary GitHub-hosted Windows and macOS runners | Step condition `runner.environment == 'github-hosted'`; `e2e_guard` requires the hosted runner account from the OS identity. |
| CI variable alone is not the boundary | `e2e_guard`: the OS-identity base must equal the hosted account path; CI variables and the tool-cache marker are extra checks. Unit test with forged facts: `rt07_e2e_guard_refuses_this_host_and_forged_environments`. |
| No write to the owner's real profile | Status write exists only in test builds (`rt07_the_status_write_exists_in_test_builds_only`); shipped builds answer `NOT_WRITTEN_IN_THIS_BUILD`. |
| No overwrite; no deletion of unauthenticated files | Absent-file check + `Slot::CreateOnly` + required `WRITTEN`/`Created`; only the writer's own stage file is removed. |
| Reuse RT-02 native confinement | Same reader, closed file selector; `rt07_the_status_file_is_read_by_the_same_reader_and_only_under_its_own_name`. |
| Closed, bounded, non-sensitive fields | `tests/status.rs`, `tests/tools.rs` schema + wrong shapes; process test `rt07_status_on_the_built_process_gives_a_closed_answer_and_leaks_no_path`. |
| Bound to the immutable plan reference | `rt07_the_record_binds_the_selector_the_plan_reference_and_the_receipt`; chain markers `planMatches=true operationMatches=true`. |
| Same-user forgery documented; not crypto evidence, not human authorization | Fixed limitations in every `DESKTOP_REPORTED` and `NOT_ASSESSED` answer (an invalid-input tool error carries none): `SAME_USER_FORGERY_POSSIBLE`, `NOT_CRYPTOGRAPHIC_EVIDENCE`, `NOT_HUMAN_AUTHORIZATION`, `VISIBLE_TO_ANY_LOCAL_MCP_CLIENT`, `LATEST_RECORD_ONLY`, `SYNTHETIC_OPERATIONS_ONLY_IN_THIS_BUILD`; `humanDecision: NOT_RECORDED`. |
| Success, failure, mismatch, missing, corrupt tested | `tests/status.rs`: completed, refused/failed, mismatch, every reader failure, corrupt (open code, rollback, operation id, planId, shape), stale, future. Desktop: refusal after the grant recorded as `REFUSED`; failed record write never changes the answer. |
| New tool in session-bound and full-wire tests | `SESSION_AND_WIRE_BOUNDS.md`. |
| No real install/remove authority | Unchanged: synthetic supply only; jq is not proposable; release binary has no synthetic id (`RT07_RELEASE_BINARY_WITHOUT_SYNTHETIC_ID`). |

RT-09: `rt09_a_refusal_claims_no_audit_row_by_default`, `rt09_a_managed_root_refusal_after_the_recorded_approval_writes_its_terminal_row`,
`rt09_a_database_lost_after_the_offer_was_consumed_reports_no_audit_row`, `rt09_a_normal_install_and_removal_leave_no_approval_without_outcome`.

Independent review inside the author session: one EGM design review (B1, B2, M1–M4, N1, N2 applied) and one EGM code review (2 blockers,
3 minors; all fixed in `e583f8c`/`82affaf`). Neither is an independent acceptance.
