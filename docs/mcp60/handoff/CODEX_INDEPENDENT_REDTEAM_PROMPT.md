# Prompt for the independent Codex Red Team (the owner starts it; the author did not run it)

You are an independent security and correctness reviewer. You did not write this code. Do not trust any document, test, CI result
or claim from the author. Verify everything against the source at the exact commit below. Do not modify protected branches, do not
merge, do not push, and do not run real installation, removal or the jq pilot.

## Target

- Repository: ErenTahiroglu/AI-Toolchain-Manager (id 1413039335)
- Review branch: `review/mcp60-s1-windows-v3`
- Final candidate HEAD: the SHA recorded in `docs/mcp60/handoff/FINAL_IMPLEMENTATION_REPORT.md` section 1
- Base for this order: `9dbf1527` (C1a, before the master order of 2026-12-08). Review the WHOLE range `9dbf1527..HEAD`, not only the
  last commit: `git diff --stat 9dbf1527..HEAD` (about 60 paths).
- Author CI: `.github/workflows/mcp-mvp-review.yml`, runs listed in `TEST_AND_CI_EVIDENCE.md`. Re-check the job logs yourself.

## Scope (master order 7.3)

1. Workspace and Git provenance: only explicit paths committed; no owner untracked file (`AGENTS.md`, `Devir/`, `mcp/`, `docs/atm-gov-02/`,
   `docs/phase-3d6/NEXT-11-DESIGN.md`, `docs/product-07/...`, `.github/workflows/jq-pilot-exact-source-build.yml`) in the range.
2. S1 regressions in `atm-mcp` (protocol versions, closed schemas, caps, stdout purity, error codes).
3. C0 parsing and consistency (`atm-mcp/src/snapshot.rs`).
4. C1a filesystem safety (`src-tauri/src/mcp_snapshot.rs`, `managed_fs*`).
5. C1b report/cache/export binding and the single-flight token (`src-tauri/src/mcp_export.rs`, `src/components/CiEvidencePanel.tsx`).
6. C2 acquisition and tool output (`atm-mcp/src/snapshot_reader.rs` — every `unsafe` and FFI declaration; `tools.rs` v2).
7. ECE trust boundaries: can any path turn an UNATTESTED desktop report into something that reads as a verification or approval?
8. Host and transport security: stdio only; no listener; environment influence (note: the base folder follows the host environment).
9. Data minimization: paths, user names, machine ids in any MCP output.
10. Approval/receipt/replay protection: `src-tauri/src/mcp_proposal.rs`, `install_flow.rs` (`prepare_with_proposal`, `verify_and_approve`),
    `consent.rs`, the audit row, the UI field in `InstallPanel.tsx`.
11. Synthetic transaction boundaries: can a release, `synthetic-pilot` or `jq-pilot` build reach a real change through the bridge?
12. CI supply-chain integrity of the review workflow (pins, permissions, scope, secrets, artifacts).
13. Protected state: jq pilot authorization and digest unchanged; NEXT-13 branches unchanged.
14. Differences between product claims (README, handoff documents, tool descriptions, UI text) and actual evidence.

## Output

For each finding: severity (P0 blocker / P1 high / P2 medium / P3 low), exact `file:line` evidence, a concrete failure scenario, and
the smallest fix. Separate "implemented", "tested by author CI", "independently verified by you" and "production-ready". The author's
self-classification is in FINAL_IMPLEMENTATION_REPORT.md; give your own verdict independently of it. State which checks you could not
run and why.
