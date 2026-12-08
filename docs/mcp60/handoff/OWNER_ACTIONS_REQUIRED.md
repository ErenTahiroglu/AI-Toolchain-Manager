# Owner actions required (MCP MVP, master order 2026-12-08)

Author document. Each item needs a decision or an action that only the owner can take. Nothing here was done automatically.

| # | Action | Why | Blocking for |
|---|---|---|---|
| O-1 | Start the independent Codex Red Team with `docs/mcp60/handoff/CODEX_INDEPENDENT_REDTEAM_PROMPT.md`. | The master order reserves the independent review for the owner, at the end. No author test is an acceptance. | Any acceptance claim |
| O-2 | Run the EGM document review yourself: `/egm:egm-review docs/mcp60/C1B_C2_STORAGE_AND_TRUST_CONTRACT.md` and, if wanted, `/egm:egm-drift-report`. | The EGM skills are owner-invoked only (`disable-model-invocation`). The author used only the native EGM reviewer agents (design, implementation readiness, codebase details). | Document review record |
| O-3 | Decide code signing for `atm-mcp.exe` (certificate, cost, release process). | Smart App Control can refuse the unsigned binary; ATM does not bypass SAC. | Local use on SAC-enforcing computers; local host smoke |
| O-4 | Run the manual host smoke on a computer that can run the binary: `docs/mcp60/MCP_PACKAGING_AND_HOST_SETUP.md` section 6, with Claude Code (`--strict-mcp-config --mcp-config`) and Codex CLI. Record host versions and the binary SHA-256. | The author machine refuses local Rust builds and unsigned binaries (SAC, os error 4551). Host smoke was BLOCKED there. | Actual host compatibility evidence |
| O-5 | Review decision D-C2-01 (status v1 replaced by v2) and the deferred opaque assessment id (contract section 6). | Author-side decisions. | Contract stability |
| O-6 | Decide whether and when a pull request from `review/mcp60-s1-windows-v3` to the protected branch is opened and by whom. | The author never merges or approves its own work. | Integration |
| O-7 | Real installation/removal (#61) stays BLOCKED: it needs a reviewed recipe supply, a separate written authorization, the #14 ownership/cleanup gates and the existing pilot gates. | The MCP proposal tool is always `BLOCKED` by design. | Real MVP C execution |
| O-8 | Decide whether master order 5.1 requires a nonce/expiry on the MCP proposal itself. Today the proposal is a deterministic, replayable label; nonce and expiry live in the desktop consent offer (`docs/mcp60/MVP_C_PROPOSAL_BRIDGE.md` section 2). | A stateless read-only MCP server cannot enforce a nonce; adding one needs MCP state or a desktop-issued value. | 5.1 compliance reading |
