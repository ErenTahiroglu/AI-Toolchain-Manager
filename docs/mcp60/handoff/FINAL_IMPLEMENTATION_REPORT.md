# Final implementation report (MCP MVP, master order 2026-12-08)

Author self-classification: **`ATM_MCP_MVP_IMPLEMENTED_WITH_EXPLICIT_BLOCKERS_READY_FOR_REDTEAM`**

This is not an acceptance. No independent review has happened. Nothing here is production-ready. The owner starts the Codex Red Team
(`CODEX_INDEPENDENT_REDTEAM_PROMPT.md`).

## 1. Final candidate

- Repository id 1413039335, branch `review/mcp60-s1-windows-v3`.
- Final candidate = the review-branch HEAD whose commit adds this file (a file cannot hold its own SHA). The author's message to the
  owner gives that SHA and its CI run id. The last code change before it is the `#[cfg(test)]` fix for `InstallService::prepare`.
- Range to review: `9dbf1527..HEAD` (base = C1a green, run 48031246189).
- Last fully green run before the final commit: 48077385589 at `42c701a` (C1b + C2 + proposal tool + e2e, both OS).

## 2. What was implemented

| Area | State | Evidence |
|---|---|---|
| C1b desktop export (button, single flight, owner-only atomic write) | Implemented, author CI green | TEST_AND_CI_EVIDENCE §3 |
| C2 reader + `atm_checkpoint_summary_v2` + `atm_runtime_status_v2` | Implemented, author CI green, e2e `DESKTOP_REPORTED` on both OS | §3 |
| Cross-crate fixtures (14 real serializer byte strings) | Implemented, green | `c1a_fixtures.rs` |
| P2-01 complete wire output | Implemented, measured (largest answer 20813 bytes: `tools/list`) | §3 P2-01 table |
| Packaging and manual host registration (Windows first) | Documented | `docs/mcp60/MCP_PACKAGING_AND_HOST_SETUP.md` |
| MVP C proposal tool (`atm_install_proposal_v1`, always BLOCKED) | Implemented, green | atm-mcp proposal tests |
| MVP C desktop bridge (digest → preview → consent → synthetic transaction → receipt; audit row) | Implemented; desktop tests pending in the final run | `docs/mcp60/MVP_C_PROPOSAL_BRIDGE.md` |
| Author-side reviews | EGM native agents at C1b/C2 and at the bridge; findings applied or recorded | contract §7, bridge §7 |

## 3. Explicit blockers (why not "READY_FOR_FINAL")

1. Real host smoke not run (Smart App Control on the author machine; unsigned binary) — O-3, O-4.
2. Real installation/removal BLOCKED by design (empty release supply, no written authorization, #14 gates) — O-7.
3. Open owner decisions: D-C2-01 status v1→v2, deferred opaque assessment id (O-5); nonce/expiry on the proposal (O-8).
4. MSRV 1.90 not built; GUI click-through not run.

## 4. Remaining findings known to the author

| Severity | Finding | Source |
|---|---|---|
| P3 | Shared proposal vectors cover one catalog id only (a kind drift elsewhere fails safe) | EGM design P3-3 |
| P3 | Confirm-time MCP re-check is untested defence in depth (inputs fixed per offer) | EGM accuracy F1 |
| P3 | No new session/resource stress test (P2-02); existing S1 frame/time limits only | Phase 4 |
| Info | Snapshot base follows the host environment on both OSes (accepted; checks still apply) | KNOWN_LIMITATIONS L-3 |

No known P0/P1/P2 remains open on the author side. This statement is not independent.

## 5. Protected state

No push to main or development. No merge, approval, force push or history rewrite. No branch, tag or unique commit deleted. The jq
pilot authorization, its digest and its folder were not touched, and jq never ran. NEXT-13 was not touched. Real installation and removal
were not enabled. No #62 configuration writes. No issue was published, and #60/#61 were not closed. No host configuration, PATH,
registry, firewall, SAC or Defender change. No new third-party dependency. Owner untracked files were never staged.

## 6. Owner actions

See `OWNER_ACTIONS_REQUIRED.md`. EGM skills are owner-invoked: `/egm:egm-review <path>`, `/egm:egm-drift-report`
(also `/egm:egm-brainstorm`, `/egm:egm-draft`, `/egm:egm-review-loop`, `/egm:egm-resolve`).

## 7. Package index

MASTER_EXECUTION_PLAN.md · ARCHITECTURE_AND_TRUST_BOUNDARIES.md · WORKSPACE_MIGRATION_RECEIPT.md (sanitized) · DECISION_LOG.md ·
TEST_AND_CI_EVIDENCE.md · HOST_COMPATIBILITY_MATRIX.md · KNOWN_LIMITATIONS.md · CODEX_INDEPENDENT_REDTEAM_PROMPT.md ·
OWNER_ACTIONS_REQUIRED.md. The private phase ledger stays local (git-ignored).
