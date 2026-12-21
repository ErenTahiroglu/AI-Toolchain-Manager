# ATM MCP correction round 3: handoff (focused, read-only integration)

Written 2026-12-20. Branch `feat/mcp60-s1-readonly-stdio`. Review remote `review/mcp60-s1-windows-v3`.
Verified candidate: `647af0e725f4302a82e36a1929953df6d8e41564`. Hosted run 50543109070: macOS job 155955202673 and Windows job 155955202851, both SUCCESS.
Protected refs checked unchanged after the push: main `ecf4cea4`, development `0fa04d8d`. Nothing was merged. No pull request was opened. No issue was changed.
A documentation-only commit follows this file. Its own run is recorded in `RUN_LOG.md` only if it finishes green. Do not read it as a change of the candidate.

> UPDATE (Round 3.1 and final verification): read `ROUND_3_1_RECONCILIATION.md` first (section 7 is the final addendum; final code candidate `f0bf5cf50c40403df15bcec298a9d1f4ba0e3063`, run 50612805969). It supersedes the open items below and the candidate SHA above.

## 1. Executive summary

All ten R2 findings have a correction in source with a test. The shared script `tools/ci_verify.sh` and both OS passed on the hosted runners. Fresh EGM
reviewers then found no P1. They found open P2 items; they are listed with a clear disposition in `EGM_FINDINGS_AND_DISPOSITION.md`. They are NOT fixed.
Do not call the round finished without reading that file.

Classification: `ATM_MCP_ROUND3_PARTIAL_WITH_EXPLICIT_BLOCKERS`. The blockers are the open EGM P2 items (section 13) and the owner decisions.

## 2. R2 closure matrix

| R2 | Sev | Mechanism and correction | Failing-before evidence | Passing-after evidence | Limits |
|---|---|---|---|---|---|
| R2-01 | P2 | One decision point `Session::retire_for_write`; writer hook returns bool and withdraws a cancelled line; `reject` also suppresses parked or admitted ids. | Two new unit tests failed before the fix (local, red-green recorded). | Local all four feature sets; hosted both OS MCP_VERIFY_OK. | Open EGM S1..S5 (id reuse after retire gets a rejection; writer start failure swallowed). |
| R2-02 | P2 | `spawn_watchdog` returns `io::Result`; `main` exits 1 with a fixed line and does not serve. | Compile error before (new API), then red-green. | Process test `a_watchdog_that_cannot_start_ends_the_process_without_serving` (supervised build), both OS. | Test sends no input (S4). |
| R2-03 | P2 | macOS: no deletion by name; staging and displaced files kept up to 32; rollback re-checks names. | Not red-green locally (macOS code; hosted only). | Hosted macOS suite green (1154 passed, 4 ignored). | Open N2 (limit reached by normal use), N4 (residual window), N9. |
| R2-04 | P2 | App folder created through `Dir::open_anchor` and `create_owner_only_child`; cleanup removes the root only if device:inode is unchanged. | Tests new; not red-first (desktop not buildable locally). | Hosted both OS: 4 new tests ran, `E2E_CHAIN_OK root=disposable removed=true`. | Link tests print NOT_RUN and pass where links cannot be made. `rm -rf` after the check keeps a small window. Open N6. |
| R2-05 | P2 | No upload on PR or push in `ci.yml`; uploads only for dispatch with `publish_artifacts=true`; jq-pilot build and upload removed. | Old test file pinned the old upload; new evaluator tests. | `tests/test_ci_publication_free.py`; hosted run had no upload step. | Two other workflows are exceptions (section 7). |
| R2-06 | P3 | `FILE_READ` is `ONE_FIXED_EVIDENCE_FILE_READ_ONLY` by default and two-file only with `synthetic-e2e`. | Test for the default value failed against the old constant. | Local four feature sets; MSIX probe PASS on hosted Windows with the new value. | None known. |
| R2-07 | P3 | Recovery text names `ece-checkpoint.v1.json`. | n/a (text). | Doc and constant. | Open N8 (per-OS folder path). |
| R2-08 | P3 | Reader and Windows writer check owner and an accepted owner-only DACL of the final file. | Negative reader tests added. | Reader tests local; hosted Windows suite green. | Open N1 (check is after the old record is deleted), N5, N10. |
| R2-09 | P3 | Desktop stage names required tests and an exact ignored list (E2E class and helper class); `--locked` after `--` for Tauri. | Duplicate-ignored mutation refused against a fake log. | Hosted both OS: `DESKTOP_CRITICAL_TESTS_OK`, `DESKTOP_IGNORED_EXACT count=4`. | `--locked` effect is shown by a green locked build and an unchanged lock, not by a log line. |
| R2-10 | P3 | Fresh owned work folder; refuse a pre-existing package; remove by recorded full name; bounded post-kill wait; NO_SNAPSHOT labelled negative. | Five contract tests failed before. | Hosted Windows: `lifecycle=EXITED_NORMALLY`, `package_full_name_recorded=True`, `cleanup_complete=True`, `result=PASS`. | The `$work` refusal is defensive only. The kill path was proved by a local real-process test, not on the hosted runner. |

## 3. CR-01..CR-08 reconciliation

No accepted mechanism was reopened. CR-01 (session bounds), CR-02 (no group exception), CR-03 (publication), CR-04 (disposable root), CR-05 (withheld status
surface), CR-06 (one shared script), CR-07 (MSIX) and CR-08 (isolation, `ATM_DATA_DIR`) keep their earlier evidence (run 50526362290 and docs run 50530410827).
Round 3 changed: CR-01 interaction with cancel (R2-01/02), CR-03 on macOS (R2-03), CR-04 creation and cleanup (R2-04), CR-06 gate lists (R2-09), CR-07 lifecycle (R2-10).
Default MCP surface stays exactly six tools (`REQUIRED_DEFAULT` tests, hosted both OS).

## 4. RT-01..RT-13 reconciliation

Not re-derived. RT-07 (the status record) stays test-build only. RT-02 (location from the token or user database) is untouched. RT-08 (trusted
confirmation) stays research only: see section 12 for the T8 gate wording, which no longer claims native confirmation.

## 5. Session and watchdog evidence

Local: `cargo test --locked --all-targets` in four feature sets; hosted: MCP_SUITE_TOTAL default 189/190, supervised 197/198, synthetic 209/210,
full 217/218 passed (macOS/Windows), 0 failed. Required names `a_rejection_for_a_parked_id_is_suppressed`,
`cancel_while_the_answer_waits_in_the_writer_queue_suppresses_it`, `cancel_after_the_write_started_does_not_stop_that_answer`,
`a_watchdog_that_cannot_start_is_reported` are enforced by the script.

## 6. Native publication and disposable-root evidence

Hosted macOS and Windows: desktop suite 1154 and 1145 passed, 0 failed, 4 ignored (exact list). `E2E_CHAIN_OK` on both. The R2-08 Windows tests ran on Windows only.
Evidence classes are kept apart: real child process (MCP binary), injected reader (test entry point), pure decisions.

## 7. CI event and side-effect matrix

See `docs/mcp60/CI_PUBLICATION_AND_PARITY.md` (matrix from `python tests/test_ci_publication_free.py --matrix`). It is a source model, not a GitHub run.
Real evidence: this run had no upload step. Exceptions: `atm-gov-02-ci-pilot.yml` uploads for a push to development with a commit-message marker; the
owner's untracked `jq-pilot-exact-source-build.yml` uploads on its own branch. Permanent-only steps (CONFIG-02C, jq-pilot lint, staging, self-check, device hash)
are NOT hosted-verified on this branch. `ci.yml` has not run on this commit (it triggers on main and development only).

## 8. Runtime capability contract

Default build: `tools=6`, `fileRead=ONE_FIXED_EVIDENCE_FILE_READ_ONLY`. Test build (`synthetic-e2e`): 7 and `TWO_FIXED_EVIDENCE_FILES_READ_ONLY`. Schema name unchanged
(`atm.mcp.runtime_status.v2`). See `docs/mcp60/MCP_STATUS_V1_TO_V2_MIGRATION.md`.

## 9. MSIX evidence and limits

Hosted Windows: install count 1, full name recorded, `lifecycle=EXITED_NORMALLY`, `snapshotStatus=NOT_ASSESSED reason=NO_SNAPSHOT evidence_class=NEGATIVE_BEHAVIOUR`,
`cleanup_complete=True`, `result=PASS`. This is a throw-away self-signed prototype. It proves nothing about a real host, the Store, or a positive snapshot read.

## 10. Exact-SHA CI and release identities (run 50543109070, SHA 647af0e)

| Target | Bytes | SHA-256 |
|---|---|---|
| Windows x64 (MCP release, unsigned) | 1402880 | `fd9450bc78a1cb157e02beb5c554df0238d3d4f05127a8ea12fa7f6e942ff3b3` |
| macOS arm64 (MCP release, unsigned) | 1397280 | `efb5642d422364ffa66c6fbc0800336e12cfe5b212c5fa9a926a0c13e62bca68` |

Earlier identities (candidate `4150a40`): Windows 1402368 bytes `5949eae8...`, macOS 1397280 bytes `4fa84fd2...`. Both changed because the source changed. Nothing was uploaded.
A first push (`bdd707c`, run 50541171270) FAILED on a clippy doc-list lint in `install_flow.rs`. It was fixed in `647af0e`. This is kept on record.

## 11. Five-tool ledger (no retroactive claims)

- Superpowers: systematic-debugging, TDD (red before green for R2-01, R2-02, R2-06, R2-10; mutation check for the duplicate-ignored gate), verification-before-completion.
- EGM: three fresh reviewers after the code commits (egm-design, egm-codebase-details, egm-implementation-readiness). Reports read-only; no tests run by them.
- Fastsh: NOT used for the round-3 commands. Plain Bash was used. This is a gap against the "five tools" rule and is stated here.
- Graphify 0.9.74: `graphify update` (AST, no LLM) on a `git archive` of HEAD `bdd707c` (atm-mcp, src-tauri/src) under `ATM-tools/graphify/bdd707c`. The graph was built; no query result was used for a finding.
- Codebase Memory: project `C-Users-erent-atm-cbm-src-bdd707c` (fast, 11260 nodes). `trace_path` showed one caller each for `policy_gate` and `retire_for_write`.
  Index was of `bdd707c`; the final fix `647af0e` changed one doc comment only.

## 12. T8 isolation and deferred work

See `docs/mcp60/T8_ISOLATION_AND_DEFERRED.md`. The gate no longer claims native confirmation in comments; behaviour is unchanged; the engine still uses the old names.
Deferred: checked epoch arithmetic, grant replacement, persistent rollback protection, checked timestamp arithmetic, clock rollback, durable atomic consumption, native
provenance, immutable binding, audit, onboarding/persistence/flows. Limits 8 h, 5 operations, 8 ids are provisional author choices.

## 13. Owner-only decisions and open blockers

1. `atm-gov-02-ci-pilot.yml` push upload with a commit-message marker: remove or accept?
2. Open EGM P2 items: N1 (Windows file check after the old record is deleted), N2 (macOS retention limit by normal use), N3 (module doc), S1 (rejection for a reused id), C1, C2.
3. Whether a later manual dispatch of `ci.yml` on the review branch is wanted to verify permanent-only steps.
4. Shipped-build receipt write (unchanged from RT-07 decision). Distribution and Store identity (unchanged).

Status words:
- #60 source integration readiness: READY ONLY AFTER the open P2 items are accepted or fixed.
- native evidence publication: IMPLEMENTED, hosted green, OPEN P2 N1/N2.
- transport lifetime: IMPLEMENTED, hosted green, OPEN S1/S5.
- synthetic E2E isolation: IMPLEMENTED, hosted green.
- default MCP surface: SIX TOOLS, truthful capability value, hosted green.
- publication-free permanent CI readiness: `ci.yml` and review workflow free of PR/push uploads by source; exceptions listed; not run on `ci.yml`.
- MSIX prototype: hosted PASS, prototype only.
- real host compatibility: NOT TESTED.
- distribution: NOT STARTED.
- #61 production receipts: NOT STARTED.
- D0/D1/D2 policy completeness: NOT COMPLETE.
- real operation authority: NONE.

## 14. Focused independent-review prompt

See `CODEX_PROMPT.md` in this folder.

## 15. Round 3.2

See `ROUND_3_2_RECONCILIATION.md` (R31-01..R31-05, candidate `738d1ed`, run 50631736433). The prompt above is the Round 3.2 prompt.

## 16. Round 3.3

See `ROUND_3_3_RECONCILIATION.md` (R31-01 only; call-path table for every fixture operation). `CODEX_PROMPT.md` is now the short R31-01 prompt.
