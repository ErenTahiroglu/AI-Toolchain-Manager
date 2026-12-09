# Remediation summary (Red Team RT-01..RT-13; package items 1 and 3)

## 1. Candidate

- Branch: `review/mcp60-s1-windows-v3`.
- Code candidate: `82affafeae82495a87251c7f6d4a87c18dc180d5`; CI run 48197285155 green on Windows x64 and macOS arm64.
- Two commits follow `82affaf`: the handoff documents (`docs/mcp60/handoff/remediation/` only), then the EGM handoff-review
  corrections (documents, plus a `finally` cleanup in the review workflow's MSIX prototype step). No product source changes. Check with
  `git diff --stat 82affaf..HEAD`. The CI run for branch HEAD is recorded in `CI_EVIDENCE.md` only after it ends (local ledger).
- Base: `863463447a0c` (Red Team verdict ATM_MCP_MVP_INDEPENDENT_CHANGES_REQUIRED).
- Author classification: `ATM_MCP_REMEDIATION_COMPLETE_WITH_EXPLICIT_DELIVERY_BLOCKERS` (not an independent verdict).

## 2. Result in short

- FIXED (author claim): RT-01, RT-02, RT-03, RT-04, RT-05, RT-06, RT-07 (synthetic scope), RT-09, RT-10, RT-12, RT-13.
- PARTIAL: RT-11 (ci.yml steps not run until integration; no artifact; binary unsigned).
- OPEN by order: RT-08 (research only; no change to the approval boundary).
- Delivery blockers: Windows Store route needs owner account actions; macOS M4 and real host smoke need the owner's devices.
- Details per finding: `CLOSURE_MATRIX.md`. Evidence: `CI_EVIDENCE.md`, `SESSION_AND_WIRE_BOUNDS.md`,
  `NATIVE_FS_SECURITY_EVIDENCE.md`, `PROPOSAL_AND_RECEIPT_EVIDENCE.md`, `DEPENDENCY_SECURITY_REPORT.md`, `DELIVERY_DECISION.md`,
  `HOST_COMPATIBILITY_EVIDENCE.md`. Owner steps: `OWNER_ONLY_STEPS.md`. Review prompt: `CODEX_CORRECTION_REVIEW_PROMPT.md`.

## 3. Source and git range

`git log --oneline 863463447a0c..82affaf`:

| Commit | Phase | Content |
|---|---|---|
| f540263 | 1 | RT-06 serde_json 1.0.157 in both graphs; scoped advisory updates |
| 0b5f8f2 | 2 | RT-01 opaque assessment id, visible export outcome; RT-03 honest publication state |
| 79efc1d | 3–4 | RT-02 handle-relative reader, one location contract; RT-04 session bounds; RT-05 derived wire bounds |
| 77571e5 | 4 | RT-04 boxed send future (E0700) |
| 290efb9 | 5 | RT-09 audit_recorded states the truth |
| 6d1fafa | 5 | RT-07 proposal status loop (synthetic, CI-only E2E); RT-08 research |
| ac60010 | 5 | RT-07 CI fixes (reader module, 7 tools) |
| 2c96a5d | 6 | RT-10 inverse rules, two constructed fixtures |
| acc436e | 6 | RT-10/RT-12 closed v2 output schema |
| 5d6ed35 | 6 | RT-12 docs, v1→v2 migration, version 0.2.0 |
| e583f8c | 5/8 | RT-07 EGM review fixes; also deletes the two historical one-run workflows (see section 4) |
| 82affaf | 7–8 | MSIX prototype step; ci.yml MCP steps, MSRV 1.90, release identification |

`git diff --stat 863463447a0c..82affaf`: 68 files, +5813 −1152. No owner untracked file is in the range (checked against the RT-13
list). No change to `main` or `development`; no force-push; no tag or branch deleted.

## 4. Provenance note

The deletion of `.github/workflows/mcp60-s1-windows-once.yml` and `.github/workflows/mcp60-c1a-dual-os-once.yml` was staged before the
EGM fix commit and so entered `e583f8c`, whose message does not name it. History is not rewritten. The deletion is intended (Phase 8);
the files and their run evidence stay in git history.

## 5. Not done by the author

No independent review started. No Store account, upload, artifact, real install or removal, jq run, NEXT-13 action, #62 config write
or issue change. Private evidence stays untracked in `_local-evidence/`.
