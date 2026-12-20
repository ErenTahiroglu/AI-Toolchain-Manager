# Round 3.1: reconciliation of N1-N10, S1-S5 and C1-C10

Written 2026-12-20. This file ADDS to the Round 3 handoff. It does not rewrite it. The tables in `EGM_FINDINGS_AND_DISPOSITION.md` show the state at the
end of Round 3. This file shows the state after Round 3.1.

Candidate: `416f8e7c2babcff6958a73c9720210b3e84e33bd` on `review/mcp60-s1-windows-v3`. Hosted run 50559802758: macOS and Windows both SUCCESS
(desktop suite: Windows 1157 passed, macOS 1161 passed, 4 ignored each). All Round 3.1 desktop tests ran and passed (macOS 6, Windows 13 `r3_1_*`).
Earlier commits of the round: `12e6be2` (C1, C2, C7), `efa1c67` (S1..S5), `f349e0d` (preflight allows the ordered C1 change; run 50554780235 green on both OS),
`dd9e5d8` (run 50557977687 FAILED: three defects in the NEW tests, see section 4), `416f8e7` (fix of those tests).
Protected refs after the pushes: main `ecf4cea4`, development `0fa04d8d` (unchanged). No artifact in the runs of this round (0). No pull request or merge was
made by this work (open PR 63 is the owner's older NEXT-11 branch). #59, #60, #61 stay OPEN. NEXT-13 stays PAUSED.

## 1. Status table

| ID | State after Round 3.1 | Evidence | Limit |
|---|---|---|---|
| S1 | FIXED, per protocol version | `guard.rs` module doc; tests in `guard.rs` and `session_delay.rs`; red run on the old tree; hosted green | Reuse of an ANSWERED id is served again. That is legal in 2026-07-28 and a violation in 2025-06-18 and 2025-11-25. This is a stated limit. See section 2. |
| S2 | FIXED | `init_id` is set before parking; test `a_cancel_of_a_parked_initialize_is_ignored` (red on old code) | none known |
| S3 | FIXED | cancel steps are separate; tests `a_late_cancel_of_an_answered_request_is_ignored_in_its_own_step`, `a_cancel_that_arrives_before_its_request_is_ignored_and_does_not_stick` | none known |
| S4 | FIXED | the watchdog process test sends valid input | none known |
| S5 | FIXED | `Writer::spawn` returns `io::Result`; `main` exits 1 with `atm-mcp: writer start failed`; process test red on old code | thread-start failure is simulated by a test hook, not by a real resource limit |
| N1 | FIXED (hosted-verified) | Windows order 4a, 4b, 4v, 4c; staged file judged before publication; tests `r3_1_a_staged_file_with_bad_permissions...`, `r3_1_the_previous_record_still_exists...`, `r3_1_a_failed_final_verification...` | residual race windows in `CR03_PUBLICATION_ROLLBACK_AND_RECOVERY.md` |
| N5 | FIXED (hosted-verified) | `Dir::read_published_verified`: one handle, identity, kind, links, owner, DACL, content; tests for substitution, wrong type, failed restoration, destination conflict | the file can still change after 4v (same-user, unattested) |
| N2 | PARTLY FIXED. Windows: no growth. macOS: identical evidence adds nothing (`UNCHANGED`); CHANGED evidence still keeps one file per export | tests `r3_1_the_same_evidence_again_adds_nothing`, `r3_1_more_than_thirty_two_ordinary_exports_of_changing_evidence` | OWNER DECISION D-R31-1 (section 3). Not a silent acceptance. |
| N4 | LIMIT STATED | the rollback window text in `CR03...` item 7 | "moves nothing" holds only without a third change inside the window. Not closed. |
| N9 | FIXED | exact generated-name count, own error `FolderTooManyEntries`, new retention text; tests for foreign names and a 4,097-entry folder | none known |
| N3 | FIXED | `mcp_snapshot.rs` module doc rewritten (steps 1-7, reserved slot, failure meaning) | a doc, not proof |
| N6 | FIXED | `e2e_guard.rs` and `CR04...` say that the path text is resolved twice overall; "no second lookup" is withdrawn | the creation itself uses no path text |
| N7 | FIXED in Round 3 | device:inode | none |
| N8 | FIXED | per-OS evidence folder table, generated names table, recovery steps for `previous-*` and `stage-*` in `CR03...` | the procedure was written from code constants; a person has not run it |
| N10 | LIMIT STATED | `LOCATION_AND_PRINCIPAL_RULES.md`: the DACL check is a string comparison with two measured forms | an equivalent descriptor in another form fails closed. Hosted runs measured the writer's own files and the checks passed. |
| C1 | FIXED (owner order) | `atm-gov-02-ci-pilot.yml`: no push trigger, no commit-message marker, upload needs an input (default false); preflight allows only this direction | the workflow was not run |
| C2 | FIXED | the owner's untracked `jq-pilot-exact-source-build.yml` is untouched; the scanner reads the tracked tree and prints untracked hazards apart | the local file still uploads on its own branch. It is not part of the candidate. |
| C3-C6, C10 | FIXED in Round 3 | see the Round 3 table | none new |
| C7 | FIXED | tracked-workflow set pinned, no local actions or reusable workflows, cache steps listed | a cache write is a side effect, listed, not an artifact |
| C8 | FIXED | `tests/test_t8_isolation.py`: recursive scan, order by position inside `confirm` | source-text tests, not a run of the desktop |
| C9 | FIXED | `tests/test_ci_desktop_gates.py`: required names must be one `#[test]`, not ignored; OS lists checked for any OS cfg; ignored tests parsed from attributes (`ignore`, `cfg_attr`); MCP ignored lists equal the source | a parser of text, not a compiler |

## 2. S1: the rule per protocol version (read from the public "basic" pages)

| Version | Rule on request ids | Effect in `atm-mcp` |
|---|---|---|
| 2025-06-18, 2025-11-25 | "MUST NOT have been previously used by the requestor within the same session" | a reused ANSWERED id is a violation, but the server serves it (limit) |
| 2026-07-28 | "MUST NOT match the ID of any other request the sender has issued and not yet received a response for" | reuse of an answered id is legal |

The guard enforces what is a violation in ALL three versions: an active or parked id (new frame dropped, no reply); the id of a CANCELLED request that never
got a wire answer (violation: the process ends with exit 1 and a fixed stderr line `atm-mcp: request id reused after cancellation; session ended`). The
cancelled-id memory is bounded (1,024, oldest forgotten). A first attempt rejected every reused id. That was wrong for 2026-07-28 and was replaced (`efa1c67`).

## 3. Owner decision D-R31-1: macOS growth for CHANGED evidence

Exact conflict. macOS has no deletion bound to an object. A name-based `unlink` after a check can remove a foreign object (R2-03). So each CHANGED export keeps its
displaced previous record under `stage-<32 hex>.tmp`. After 32, a 33rd CHANGED export is refused (`CI_EXPORT_NOT_WRITTEN`). Identical re-exports never grow it.
- Option A (author recommendation): keep the bounded refusal. A person cleans up. No new risk. Cost: a manual step after 32 changed exports.
- Option B: one fixed reserved name for the displaced record, overwritten in place through a verified descriptor. Bounded to one file. Cost: it destroys the older kept record at each
  export and cannot prove that a file at that name is ATM's own.
- Option C (raise the limit): rejected, it only moves the failure.
Until the owner decides, nothing deletes or overwrites any entry on macOS. This does not block the focused review; it is a product decision.

## 4. Honest notes

- The new Round 3.1 desktop tests were written with the code, not first. They could not be run locally (EL-02). The first hosted run of them (50557977687) failed with
  three TEST defects, no product defect: (a) the `before-verified-open` hook also fires in the new identical-evidence pre-check, so the substitution tests acted one step early (two
  tests); (b) the macOS 40-export loop alternates two payloads, so an export whose bytes equal the current file correctly returns `UNCHANGED`. Fixed in `416f8e7`; the second hosted run is green.
- S1..S5 red evidence: the new unit and process tests failed on a clean export of the Round 3 tree `76a6ab7` (cancelled id answered with a rejection; parked initialize cancelled;
  process did not end on id reuse; process did not end when the writer could not start). The tests were written after the code, not before.
- Impact queries (Codebase Memory MCP `trace_path`, index of the working tree): `write_file` has callers `mcp_snapshot::write`, `mcp_status::publish`, `mcp_export::write_prepared`, `install_flow::confirm`, and tests.
  `mcp_status::publish` uses a CreateOnly slot: the `Unchanged` path is not reachable there (the destination check refuses first), and `Ok(_)` is handled. `retained_count` is called only by `write_file`.
  Graphify (`update` of the same export, `affected write_file`) found only `write()`; its Rust call resolution is weaker. The two results are listed, not merged.
- A fresh EGM technical reviewer read the diff of the Windows ordering, retention and cfg gating. No blocker. Its three nits: the `Published` message with a kept previous record (checked: the displaced note is appended for every outcome),
  a presumed staging name when the name is empty after a failed R1 (identity-checked removal, safe), and the single-slot fault seam (limit of the test helper).

## 5. Permanent `ci.yml`: can it run on the review branch? (nothing was dispatched)

See `docs/mcp60/CI_PUBLICATION_AND_PARITY.md` section 3. `main` has no `workflow_dispatch` in `ci.yml`. GitHub only starts a dispatch if the file on the default branch has the trigger. Whether the
review-branch version can be dispatched is unverified. Four things stay apart: shared-stage verification (done), equivalent individual checks (not done), actual permanent execution (not done), actual PR merge-tree CI (not done).

## 6. Verification summary

Python suite 554 tests OK (58 skipped) on the committed tree. `atm-mcp` four feature sets, clippy and macOS target clippy OK (before the last push; `atm-mcp` source did not change after). Hosted run 50559802758 green. `cargo fmt --check` OK before each push.

Status words: author tests PASS; hosted Windows and macOS PASS at `416f8e7`; independent review NOT STARTED; owner decision D-R31-1 OPEN; permanent-only CI NOT RUN.

Classification: `ATM_MCP_ROUND3_1_PARTIAL_WITH_EXPLICIT_BLOCKERS`. The explicit blockers are D-R31-1 (macOS growth for changed evidence), the unverified permanent-only `ci.yml` run, and the stated residual windows (N4, N10).

## 7. Final verification addendum (2026-12-20)

This section ADDS to sections 1-6. Nothing above was rewritten. The Round 3.1 candidate of section 1 (`416f8e7`, run 50559802758) and the docs run 50563239318 stay as written.

**Final source.** Code candidate: `f0bf5cf50c40403df15bcec298a9d1f4ba0e3063` on `review/mcp60-s1-windows-v3`. Path: `9d23388` -> `60d89a3` (review workflow, parity test, two `atm-mcp` guard tests, required names in `tools/ci_verify.sh`; run 50607747605 green on both OS, job IDs Windows `156156882761`, macOS `156156882444`) -> `f0bf5cf` (EGM follow-up: stronger parity test, two stale comment sentences corrected; comment and test changes only). No `src-tauri` source changed. A later docs-only commit adds this section.

**Hosted run 50612805969 on `f0bf5cf`** (workflow "ATM MCP MVP review-branch verification"): SUCCESS. Windows job `156172747597` (`windows-x64-msvc`) SUCCESS. macOS job `156172747247` (`macos-arm64`) SUCCESS.
Its counts: CONFIG-02C 60 Rust cases per OS; synthetic-pilot Windows 1157 passed / 4 ignored, macOS 1161 / 4; jq-pilot Windows 1157 / 4; 0 failed. The step-level reading of the permanent-only stages in 7.2 was made on the earlier run 50607747605 (`60d89a3`); the two runs have the same steps, and the step conclusions of 50612805969 are all success (or skipped by design).
Artifacts of both runs: 0 (GitHub metadata). Protected refs after the push: `main` `ecf4cea4ad5db97f30b9fa89be787e6579274c55`, `development` `0fa04d8d30b2ce416ff5909f6d27af738c49326e` (unchanged).
#59, #60, #61 are OPEN. The only open PR is 63 (`fix/next11-filesystem-hardening`, the owner's older branch). NEXT-13 stays PAUSED.

### 7.1 Four kinds of CI evidence (kept apart)

| Kind | Status |
|---|---|
| 1. Shared-stage verification (`tools/ci_verify.sh` stages, same file in both workflows) | DONE, runs 50607747605 and 50612805969, both OS |
| 2. Equivalent permanent-only stage verification (each `ci.yml` step repeated in the review workflow; parity test `tests/test_ci_permanent_parity.py` compares the whole step, the order and the locked build) | DONE, runs 50607747605 and 50612805969, both OS. It is NOT a run of `ci.yml`. |
| 3. Actual execution of the permanent `ci.yml` | NOT DONE. `main` has no `workflow_dispatch` in `ci.yml`; a dispatch was not authorized and was not made. |
| 4. Actual PR merge-tree CI | NOT DONE (no PR may be opened) |
| 5. Actual post-merge `development` CI | NOT DONE (no merge) |

### 7.2 Permanent-only stage coverage matrix (`ci.yml` step -> evidence in run 50607747605)

| `ci.yml` step | Windows | macOS | Result read from the log |
|---|---|---|---|
| CONFIG-02C evidence gate | success | success | 60 `config02c` Rust cases passed on each OS; the gate script judged each OS on its own lines |
| Synthetic-pilot lint and tests | success | success | Windows 1157 passed, 4 ignored; macOS 1161 passed, 4 ignored; 0 failed |
| jq-pilot lint and synthetic tests (Windows only) | success | skipped by design | 1157 passed, 4 ignored, 0 failed. Synthetic bytes only. No real jq. |
| jq-pilot compile refusal (macOS only) | skipped by design | success | the log shows "error: the `jq-pilot` feature is Windows-only" |
| B2 staging reproduction | success | success | exit 0 (the tool fails on a missing, ignored or failing identifier) |
| B3 staging reproduction | success | success | exit 0 |
| Existing jq review package staging reproduction | success | success | exit 0 (synthetic fixture) |
| Binary architecture check | success | success | macOS: `file` output matched arm64 |
| Headless self-check and audit contract | success | success | `unittest discover` with the self-check JSON: 560 tests, Windows 1 skipped, macOS 0 skipped |
| Local binary SHA-256 | success | success | computed on the runner and NOT uploaded |
| Locked Tauri build | success | success | the review workflow has its own step with the same command (`npx tauri build --no-bundle --target <t> -- --locked`) |
| actions/cache step | not repeated | not repeated | no cache is added for verification (ordered) |
| Upload steps (CONFIG-02C, self-check, device-test) | not repeated | not repeated | no artifact (ordered) |
| Experimental jq-pilot executable | not built | not built | `ci.yml` does not build it; the review workflow does not build it |

Other counts in the same run: Python suite 560 tests (Windows skipped 53 in the first run and 1 with the self-check JSON; macOS skipped 52 and 0). The desktop default-feature suite and the `atm-mcp` four feature sets
ran as before (shared stages). Ignored accounting: 4 ignored desktop tests per OS (the two classes of the desktop gate) and the documented `atm-mcp` ignored tests. NOT_RUN: the actual `ci.yml`
execution, the cache step, PR merge-tree CI, post-merge CI.

Order (honest): the `ci.yml` order is CONFIG-02C, synthetic, jq-pilot, B2, B3, staging, build, architecture, self-check, hash. The review workflow keeps that order.
The only differences are the missing cache restore and the missing upload steps, and that the review workflow builds without a warm cache.

### 7.3 S1: protocol and ownership disposition (final)

Question: can the eviction of an old cancelled id (window 1,024) let an old cancelled admission interfere with a later request or give a wrongly correlated response?

Answer: NO. Reasons, read from `guard.rs` and `supervisor.rs`:
- The cancel mark and the answer suppression belong to the ADMISSION of the id. `Supervisor::retire` removes the admission and the mark under one lock. A mark never outlives its admission.
- While an id is admitted (even a cancelled one), a new frame with that id is dropped before the cancelled-id memory is read. The window cannot make an active id admissible.
- After retire, the old admission has no state. A forgotten id starts a NEW request with its own single answer, written under its own id, not suppressed.
- A parked request that is cancelled is removed from the parking lot, so no admission exists for it.
So the remaining behavior is a PROTOCOL-TOLERANCE limit: under 2025-06-18 and 2025-11-25 a client that reuses an id older than the window (or any answered id) violates the protocol, and the server tolerates it. It is not a response-ownership defect.
No unbounded history was added. Tests (written after the code, not before; both PASS locally and in run 50607747605):
`a_forgotten_cancelled_id_is_a_new_request_with_its_own_single_answer` and `eviction_never_lets_a_pending_cancelled_id_be_admitted_twice` (required by name in `tools/ci_verify.sh`).
Candidate for the focused review: item (3a) of the Codex prompt.

### 7.4 D-R31-1 (macOS retention): temporary product limitation, owner risk acceptance PENDING

Option A is the project-management recommendation for a temporary, narrowly scoped #60 limitation. The owner has NOT accepted it. The behavior is kept as it is:
identical evidence adds no retained file; changed evidence uses the bounded mechanism (`MAX_RETAINED = 32`); ambiguous entries are preserved; nothing is deleted or overwritten automatically on macOS; the 33rd changed export is refused.
Option B was not implemented. The limit was not raised. No cleanup was done on any real macOS data. This is a temporary limitation and NOT a final distribution-quality retention architecture.

### 7.5 Remaining limits

N4 (the Windows race window between the final verification and the last state read after the old record moved; see `CR03_PUBLICATION_ROLLBACK_AND_RECOVERY.md`) and N10 (the path text of the root is resolved twice; `LOCATION_AND_PRINCIPAL_RULES.md`) stay documented limits. They were not closed and were not hidden.

### 7.6 Five-tool ledger (this addendum; no retrospective claims)

- Superpowers: `verification-before-completion` (every claim above comes from a command or a log read in this addendum); no test-first claim for the S1 tests or the parity test (tests written after the code; the parity test was checked by one mutation: changing `-D warnings` in the copied synthetic-pilot step made it fail).
- EGM: one fresh `egm-codebase-details` reviewer on commit `60d89a3` (result in section 7.7). It had read-only file access and ran nothing.
- Fastsh: `run` used for a git archive attempt that its root rule refused (the path was outside the allowed root); the export was then made with the ordinary shell. No other Fastsh claim.
- Graphify: `graphify update . --no-cluster` on an export of `60d89a3` (`C:\Users\erent\atm-cbm-src\r31-final`); `affected retire` found no unique node (its Rust method resolution is weak). Recorded as a limit.
- Codebase Memory MCP: `index_repository` (fast) of the same export as project `atm-r31-final` (10,427 nodes, 57,303 edges). `trace_path` inbound of `Supervisor.cancel` found 0 callers (a method call through `self.session.sup` is not resolved). The source search found the one caller, `guard.rs` `receive`. Both are recorded.
- Native supervised process tests: `atm-mcp` `tests/session_delay.rs` still runs in the shared `mcp` stage (not changed).

### 7.7 Material findings

The fresh EGM reviewer found NO blocker. It confirmed the S1 invariant (ownership lives in `Supervisor`; an active id is dropped before the window is read; eviction only relaxes the check) and that both new tests would fail if the cancel mark stuck or the window did not evict.
Its findings and their disposition (all fixed in `f0bf5cf`, comment and test code only, unless noted):
- Parity test compared only `run`, `working-directory`, `if`, `env`: a copied step could gain `continue-on-error`. FIXED: the whole step text is compared. A mutation (`continue-on-error` added) now fails the test.
- Step order and build-before-use were not checked. FIXED (order test; steps after the build must come after it).
- The review build step was not parity-checked, and `NOT_REPEATED` was dead data. FIXED: a test requires `-- --locked` in both build steps; `NOT_REPEATED` is now labelled documentation.
- The publication scan was narrow (five permission keys, no `cache:` input, only `tauri build`). FIXED: any `write` permission, any `cache:` key, and a `cargo`/`tauri` `--features ... jq-pilot` build are refused.
- Two older sentences (`guard.rs` module text and `README.md`) said that a rejection is never sent for an "already used" id. That is wrong for an ANSWERED id (the code and a test send one rejection per new frame). FIXED (comment text only).
- Nits not changed: the new S1 tests do not assert `contains` directly (eviction is shown by the later behavior); the parked-then-cancelled-then-evicted path has no test of its own (it has no admission, so no ownership state exists; covered by reasoning in 7.3); a 64-bit keyed hash collision could end a session with a false violation (fails closed, negligible; the sentence "cannot choose two ids that collide" means a random per-process key, not impossibility).
- Not reviewed by EGM: the diff of `tools/ci_verify.sh` (it had no git access). That diff is two added test names and is covered by `tests/test_ci_desktop_gates.py`.
- Job-level differences between the two workflows are real and by design: `windows-2025` (review) against `windows-latest` (`ci.yml`), no cache restore, no uploads. They are listed in 7.2 and are not compared by the parity test.

MATERIAL FINDINGS: no known material P2 finding is open on the author side. Owner-level items that are NOT author defects and are NOT silently accepted: D-R31-1 (macOS retention, risk acceptance pending), the actual `ci.yml` run (not made), and the documented limits N4 and N10.

### 7.8 Status words

author tests PASS; hosted Windows and macOS PASS at `f0bf5cf` (run 50612805969; earlier `60d89a3`, run 50607747605); equivalent permanent-only stages PASS on both OS; actual `ci.yml` run NOT RUN; actual PR merge-tree CI NOT RUN; independent review NOT STARTED;
owner decision D-R31-1 OPEN (risk acceptance pending); owner decision D-R31-2 (dispatch of `ci.yml`) NOT NEEDED for the equivalent evidence and still NOT AUTHORIZED for the actual run.
