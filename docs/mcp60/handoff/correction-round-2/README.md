# Correction round 2: handoff (author record)

Branch `review/mcp60-s1-windows-v3`. The exact candidate SHA and its hosted run are in `RUN_LOG.md`. This is NOT independent acceptance.
Read `CORRECTION_MATRIX.md` first, then `docs/mcp60/` (LOCATION_AND_PRINCIPAL_RULES, CR03_PUBLICATION_ROLLBACK_AND_RECOVERY, CR04_DISPOSABLE_ROOT_E2E,
MCP_PROPOSAL_STATUS_WITHHELD, D0_D1_D2_POLICY, SESSION_BOUNDS).

## Boundaries (kept separate)
Author implementation, local tests, hosted dual-OS tests, independent acceptance, source integration, real host compatibility, distribution readiness and real
operation authorization are different things. This round reaches hosted dual-OS tests at most. All real operation gates are CLOSED. #59, #60 and #61 stay OPEN. NEXT-13 stays PAUSED.

## Known limits (EL-02 and others)
- `src-tauri` cannot be built on the author machine (EL-02). Hosted CI is the only judge of that crate. `atm-mcp` was built, linted and tested locally on Windows and type-checked for macOS.
- The permanent `ci.yml` was NOT run on a hosted runner (it triggers only on main and development). Its checks are the shared script `tools/ci_verify.sh`, which the review workflow runs.
- NOT_RUN: foreign file owner, mapped or remote volume, real mount, real macOS volume, real MCP host client, real MSIX distribution, any real install or removal.
- Not built: D0/D1/D2 onboarding, persistence, dialogs, platform user verification (see D0_D1_D2_POLICY.md).

## Owner-only steps (nothing here was done for the owner)
1. Decide whether to accept the residual limits in `CORRECTION_MATRIX.md` (right-hand column). No limit is accepted on the owner's behalf.
2. Start the targeted independent review (Codex) with `CODEX_PROMPT.md`. The author did not start it.
3. Decide when to merge to main. The author did not touch main or development.

## Five-tool use (real usage; details in the private ledger)
Superpowers skills (debugging, TDD, verification), Elephant Goldfish Model reviewers (CR-06 and the T7/T8/CR-02 design review; findings applied), Fastsh (one use, refused outside its root, correct),
Codebase Memory (re-indexed per commit, caller trace of the policy gate), Graphify (NOT refreshed this round: stated limit).
