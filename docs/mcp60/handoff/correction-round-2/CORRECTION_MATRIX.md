# Correction round 2: matrix CR-01..CR-08 (author record, 2026-12-19)

Status of every row: AUTHOR IMPLEMENTATION plus hosted CI evidence where stated. NOT independently accepted.
Separate levels: (A) author implementation, (B) local tests, (C) hosted dual-OS tests, (D) independent acceptance, (E) source integration,
(F) real host compatibility, (G) distribution readiness, (H) real operation authorization. This round reaches at most (C). D to H are NOT reached.

| ID | Finding | Change | Evidence (hosted run) | Not closed / NOT_RUN |
|---|---|---|---|---|
| CR-01 | stdio session bounds, cancellation | one writer thread, byte budget, 4 watchdog bounds, spec-based cancellation, harness records kill result | runs 3-9 green: process tests on both OS | real host client behaviour (F); write-capable cancellation rules only defined (D0_D1_D2_POLICY.md) |
| CR-02 | owner, principal, volume | explicit owner SID at both Windows creation sites; one user-only rule both sides (group exception removed); file owner and parent volume checked in reader; parity pin | run 5 Windows green on an elevated runner | foreign owner, mapped/remote volume, real mount, real macOS volume: NOT_RUN |
| CR-03 | publication, rollback, recovery | macOS rollback verified; second change gives Uncertain; Windows empty slot and interruption documented with a state test | run 8 macOS green | Windows replacement primitive of other callers not re-reviewed; macOS check-to-unlink window |
| CR-04 | E2E touched a real profile | disposable root below RUNNER_TEMP with strict guard; build.rs refuses synthetic-e2e when optimized; shared `e2e` stage | run 5 Windows, run 8 macOS green | none of the old real-profile tests run on the owner's PC |
| CR-05 | status names a selector, not an operation | tool WITHHELD in default build; synthetic surface: operationRef, pin, receipt correlation, rollback consistency | run 8 green both OS (E2E_CHAIN_CORRELATION line) | selector recomputation; receipt authenticity; no human path for the reference |
| CR-06 | shared CI script, eight findings incl. eighth | shared `tools/ci_verify.sh`; per-set required tests; exact ignored list; derived release line; e2e parity | runs 3-9 | real permanent `ci.yml` is NOT_RUN on a hosted runner (triggers only on main/development) |
| CR-07 | MSIX pass and cleanup | exact probe predicate; whole-lifecycle cleanup; failed cleanup fails step and job | run 8: probe PASS, cleanup problem found; run 9: see RUN_LOG | Windows delivery stays BLOCKED (real client test not done) |
| CR-08 | location mode | closed LocationMode, pure choose_anchor | hosted logs name the tests | none known |
| Dep | vite advisory GHSA-p4f5-76q4-ffq7 | lock-only bump to 8.4.4 within ^8.3.4 | audit 0, 1102 tests, run 4 green | none |
| T8 | D0/D1/D2 (decision A) | engine + gate in confirm, default D1, new code confirmation_policy_denied | run 8 green both OS | onboarding UI, persistence, dialogs, platform verification NOT built |
