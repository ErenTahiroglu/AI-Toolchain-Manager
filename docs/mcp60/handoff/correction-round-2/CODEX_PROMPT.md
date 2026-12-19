# Targeted independent review prompt (do not start without the owner)

You review the exact commit named in `RUN_LOG.md` on `review/mcp60-s1-windows-v3` of the ATM repository. Be independent: do not trust the author's text, the matrix or the logs
without checking the code. You MUST use all five tools and report how you used each: Superpowers (real skills), Elephant Goldfish Model (fresh reviewers at security boundaries),
Fastsh (ordinary dev commands; plain shell for process tests), Graphify and Codebase Memory MCP (refresh both to this exact commit first; do not use stale indexes as evidence).
Constraints: no push to main or development, no real install or removal, no real tool run, no OS security change, no private data sent to outside services, 0 USD.

Check, with file:line evidence, and answer PASS / FAIL / NOT_VERIFIABLE for each:
1. CR-02: writer (`src-tauri/src/managed_fs_windows.rs`) and reader (`atm-mcp/src/snapshot_reader.rs`) apply one token-user-only owner rule; every creation site sets an explicit owner; no group exception; parent-volume and file-owner checks.
2. CR-03: macOS rollback verification (`managed_fs_unix.rs`), Windows empty slot and interruption statements, tests.
3. CR-04: E2E only in a disposable root; `atm-mcp/build.rs` guard; no test touches a real profile.
4. CR-05/T7: `operationRef`, pin, receipt correlation; check the claims in `MCP_PROPOSAL_STATUS_WITHHELD.md` against the code; the tool is absent from the default build.
5. CR-06: `tools/ci_verify.sh` and both workflows: required test names, exact ignored list, derived release line, what is NOT run (`ci.yml`).
6. CR-07: probe predicate and whole-lifecycle cleanup, job-level gate.
7. T8: `confirmation_policy.rs` and its gate in `InstallService::confirm`: fail-closed, origin rule, D0 two steps, epoch, bounds; compare with `D0_D1_D2_POLICY.md`.
8. Vite advisory item: dependency path, resolved version, lock integrity, audit.
9. Regression: CR-01 session bounds and CR-08 location mode still hold.
Report material findings first. Do not claim completion while a material finding remains. Do not merge anything.
