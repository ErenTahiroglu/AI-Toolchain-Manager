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
