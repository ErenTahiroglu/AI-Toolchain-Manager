# Prompt for the targeted independent review of Round 3.2 (do not start it before the owner says so)

Scope: branch `feat/mcp60-s1-readonly-stdio`, review remote `review/mcp60-s1-windows-v3`, candidate `738d1ed7287bba5b3543666b54c2d955682828c3` (plus a later docs-only commit), hosted run 50631736433 (Windows job 156231834946, macOS job 156231835147, 0 artifacts).
Read first: `docs/mcp60/handoff/correction-round-3/ROUND_3_2_RECONCILIATION.md`, then `ROUND_3_1_RECONCILIATION.md`, `README.md`, `EGM_FINDINGS_AND_DISPOSITION.md`.

You MUST use all five tools and keep an honest ledger: Superpowers, EGM, Fastsh, Graphify, Codebase Memory MCP. Refresh Graphify and Codebase Memory against the exact commit. Do not claim a tool you did not use.

Task: check ONLY R31-01..R31-05 and the directly affected regression. Do not restart the architecture. Do not reopen accepted mechanisms without a regression.
* R31-01 (P2): `src-tauri/src/e2e_guard.rs`, `tools/ci_verify.sh` `stage_e2e`, `mcp_export_tests.rs` E2E tests. Is the whole fixture lifecycle bound to the native identity of the runner-created root? Can a replaced root, a redirected ancestor or an identity mismatch (before the desktop write or between stages) still get a write? Is any application-directed recursive removal left? Is anything reported as removed?
* R31-02 (P3): `atm-mcp/src/guard.rs`, `supervisor.rs`, `writer.rs`. Id reservation through the active write, parked requests, wakeups, cancellation around the boundary, completed-write retirement, transport failure, all bounds kept.
* R31-03 (P3): `src-tauri/src/mcp_snapshot.rs` (Windows). Is every "restored" and "kept" claim preceded by a fresh read of the name? Is the order 4a->4b->4v->4c intact? Is `ReplacedOldUnconfirmed` handled in all consumers?
* R31-04 (P3): `.github/workflows/mcp-mvp-review.yml` MSIX step and `.github/msix-prototype/ownership.py`. Ownership from the generated package and the pre-install state only; no late name-and-publisher ownership; an ambiguous package is never removed; no Store, SAC or positive-snapshot claim.
* R31-05 (P3): `expect_ignored_exact` and the four feature sets. Multiplicity, negative controls, scoped parity claim.
Check the limits in section 6 of the reconciliation and say if any of them blocks integration. Parity stays equivalent-stage evidence, not an actual `ci.yml` run.
Forbidden: merge, push to main or development, open a pull request, dispatch a workflow, publish artifacts, real install or removal, change any OS security setting, send private data to an outside service.
Verdict words: `ATM_MCP_ROUND3_2_INDEPENDENT_ACCEPTED`, `..._ACCEPTED_WITH_LIMITS`, or `..._CHANGES_REQUIRED`. Give a status for each of R31-01..R31-05.
