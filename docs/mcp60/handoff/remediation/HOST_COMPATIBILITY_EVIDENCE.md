# Windows / macOS host compatibility evidence (package item 10)

Base matrix: `docs/mcp60/handoff/HOST_COMPATIBILITY_MATRIX.md` (master order). Changes after remediation:

- Tool count on the wire is now **7** (the base matrix says 6): `atm_proposal_status_v1` was added for RT-07.
- `atm_runtime_status_v2` and `atm_checkpoint_summary_v2` replace v1 status; see `docs/mcp60/MCP_STATUS_V1_TO_V2_MIGRATION.md`
  (intentional break; version 0.2.0).

| Evidence | Windows x64 (hosted runner) | macOS arm64 (hosted runner) | Owner PC / Mac |
|---|---|---|---|
| PROTOCOL (2026-07-28, 2025-11-25, 2025-06-18) | PASS (`tests/protocol.rs`) | PASS | NOT_RUN |
| Built process, session bounds, wire bounds | PASS | PASS | NOT_RUN |
| Packaged (MSIX alias) stdio session, protocol 2025-06-18 | PASS (`MSIX_PROTOTYPE result=PASS`) | n/a | NOT_RUN |
| Real MCP → Desktop → MCP synthetic chain (RT-07) | PASS | PASS | NOT_RUN (by owner condition: CI only) |
| SMOKE with a real host (Claude Code, Codex) | NOT_RUN | NOT_RUN | NOT_RUN: unsigned binary; SAC refuses local Rust builds on the owner PC (recorded, not bypassed) |

No claim of host compatibility is made beyond PROTOCOL and the MSIX alias prototype. A real host smoke is owner step 5 in
`OWNER_ONLY_STEPS.md`.
