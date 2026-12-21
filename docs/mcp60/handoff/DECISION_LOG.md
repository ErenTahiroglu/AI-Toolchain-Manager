# Decision log (MCP MVP, master order 2026-12-08)

Author-side decisions made inside the authorized scope. "Owner" marks decisions that need or got an owner answer.

| Id | Decision | Reason | Status |
|---|---|---|---|
| D-P0-01 | Consolidate into the canonical folder. Back up first, keep a local-only WIP branch, remove the MCP worktree with plain `git worktree remove`. | Master order Phase 0 | Done (WORKSPACE_MIGRATION_RECEIPT.md) |
| D-P1-01 | Assessment and export share one single-flight token; the record is made inside the worker. | EGM readiness B1–B3: an assessment/export race could bind a stale result | Done |
| D-P1-02 | Rust evidence only from the review-branch CI; no local workaround for SAC. | Do not weaken SAC | Done |
| D-C2-01 | `atm_runtime_status_v2` replaces v1 (the facts changed: one file read). | A v1 answer would now be false | Done; owner review O-5 |
| D-C2-02 | Reader uses `raw-dylib` OS declarations; no new crate. | No unreviewed dependencies | Done |
| D-C2-03 | Known-folder claim corrected after CI refuted it. The test now pins the safety property, not the false claim. | Evidence over design text | Done |
| D-C2-04 | Opaque assessment id deferred. | Scope; contract section 6 | Owner review O-5 |
| D-CI-01 | `cargo test --no-fail-fast` in the review workflow. | One run shows every failing binary | Done |
| D-P3-01 | Host registration only as manual instructions; one-session forms first. | No persistent host setting change by ATM | Done |
| D-C-01 | `atm_install_proposal_v1` is always `BLOCKED`, with closed blockers and `canExecuteFromMcp: false`. | No recipe supply; no authorization | Done |
| D-C-02 | Bridge by a person-carried digest into the existing `prepare_install` (optional field). No new command, permission, listener or deep link. | Smallest surface; reuse the consent book and install flow | Done |
| D-C-03 | MCP origin is audited through the existing `evidenceDigest` slot with its own check id. | The closed Phase 0 audit schema stays unchanged | Done |
| D-C-04 | Proposals only for ids in the embedded public catalog (synthetic ids only in test/synthetic-pilot builds). | Keeps the jq pilot and user entries out of reach | Done |
| D-C-05 | No nonce/expiry on the MCP proposal itself; nonce/expiry stay in the desktop offer. | A stateless read-only server cannot enforce them | Owner decision O-8 |
| D-H-01 | No Codex Red Team started by the author. | Master order Phase 7 | Holds |
