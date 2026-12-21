# Prompt for the independent Codex correction review (the owner starts it; the author did not run it)

You are an independent security and correctness reviewer. You did not write this code. Do not trust any document, test, CI result or
claim from the author. Verify everything against the source at the exact commit below. Do not modify protected branches, do not merge,
do not push, and do not run real installation, removal or the jq pilot.

## Target

- Repository: ErenTahiroglu/AI-Toolchain-Manager (id 1413039335), branch `review/mcp60-s1-windows-v3`.
- Code candidate: the SHA in `REMEDIATION_SUMMARY.md` section 1 (same folder). Branch HEAD adds only handoff documents and the MSIX
  step cleanup; check with `git diff --stat <code candidate>..HEAD`.
- Your earlier verdict: `ATM_MCP_MVP_INDEPENDENT_CHANGES_REQUIRED` on `863463447a0c` (findings RT-01..RT-13).
- Review the WHOLE range `863463447a0c..HEAD`: `git log --oneline 863463447a0c..HEAD`, `git diff --stat 863463447a0c..HEAD`.
- Author CI: `.github/workflows/mcp-mvp-review.yml`; runs listed in `CI_EVIDENCE.md`. Read the job logs yourself.

## What to check

1. For EACH of RT-01..RT-13: read the author's row in `CLOSURE_MATRIX.md`, then decide yourself whether the finding is FIXED, PARTIAL,
   OPEN, an ACCEPTED_LIMITATION, BLOCKED or UNVERIFIABLE. A passing test is not enough: check that the test can fail for the bug.
2. RT-07 (owner decision: option A with conditions; `docs/mcp60/RT07_PROPOSAL_STATUS_DESIGN.md`):
   - can a shipped (non-test) desktop build write `proposal-status.v1.json`?
   - can the E2E guard (`src-tauri/src/e2e_guard.rs`) accept any host other than a GitHub-hosted runner account?
   - can any step overwrite an existing file or delete a file it did not create?
   - does `atm_proposal_status_v1` return only closed, bounded fields; is it in the session-bound and full-wire tests?
   - is the record bound to the selector, the plan reference (preview digest) and the operation id; is a mismatch refused?
   - can the `synthetic-e2e` feature reach a release binary?
3. RT-10: are the four inverse C0 rules justified by single producer sites in `src-tauri/src/ece_ci.rs`? Is
   `REQUIRED_JOBS_FAILED_OR_MISSING` correctly left without one? Does the v2 output schema now pair status, reason and observation?
4. RT-02 / RT-04 / RT-05: re-run your earlier attacks (directory substitution, drive type, duplicate active ids, stalled stdout,
   long escaped ids) against the new code.
5. RT-11 / Phase 8: `ci.yml` got steps inside the existing `desktop` job only (ECE `allow_extra_jobs=false`). These steps have NOT run
   (ci.yml runs on development/main only). The historical one-run workflows were deleted from the tree (commit e583f8c; the commit
   message does not name them, see `REMEDIATION_SUMMARY.md` section 4).
6. Phase 7: is the zero-cost delivery decision (`docs/mcp60/DELIVERY_ZERO_COST_RESEARCH.md`) supported by the cited sources? Is the MSIX
   prototype step limited to the hosted runner and free of published artifacts and secrets?
7. RT-08: is the research (`docs/mcp60/RT08_TRUSTED_CONFIRMATION_RESEARCH.md`) honest that nothing changed in the approval boundary?
8. RT-13: no owner untracked file in the range (`AGENTS.md`, `Devir/`, `mcp/`, `docs/atm-gov-02/`, `docs/phase-3d6/NEXT-11-DESIGN.md`,
   `docs/product-07/...`, `.github/workflows/jq-pilot-exact-source-build.yml`).
9. Claims: README files, tool descriptions and UI text against the evidence (no production, real-install, signed-distribution or
   host-compatibility claim without evidence).

## Output

Per finding: severity (P0 / P1 / P2 / P3), exact `file:line`, a concrete failure scenario, the smallest fix. Separate "implemented",
"tested by author CI", "independently verified by you" and "production-ready". Give your own final verdict independently of the author's
classification. State each check you could not run and why.
