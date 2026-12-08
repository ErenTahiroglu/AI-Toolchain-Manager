# Host compatibility matrix (MCP MVP, master order 2026-12-08)

Author document. Evidence levels: **PROTOCOL** = the built server passed the protocol/process tests on the CI runner for that
protocol version; **DOCS** = configuration syntax checked against the official documentation on 2026-12-08; **SMOKE** = a real host
was started against the built binary. No host has SMOKE evidence (BLOCKED: see KNOWN_LIMITATIONS.md L-P-2, L-P-3).

| Host | Version seen on author machine | Transport | Config path / command | Evidence | Status |
|---|---|---|---|---|---|
| Claude Code CLI | 2.1.339 | stdio | `claude mcp add --transport stdio --scope local atm -- <EXE>`; one session: `claude --strict-mcp-config --mcp-config <file>` | DOCS (code.claude.com/docs/en/mcp, cli-reference) + PROTOCOL | SMOKE NOT_RUN (SAC) |
| Codex CLI | codex-cli 0.174.0 | stdio | `~/.codex/config.toml` `[mcp_servers.atm] command = '<EXE>'`; `codex mcp add atm -- <EXE>`; `codex mcp remove atm` | DOCS (learn.chatgpt.com/docs/extend/mcp, `codex --help`) + PROTOCOL (legacy 2025-06-18 is the Codex default per Phase 0 decision) | SMOKE NOT_RUN (SAC) |
| Codex desktop / IDE extension | not installed | stdio | shares `config.toml` (per Codex docs) | DOCS only | NOT_RUN |
| Cursor | not installed | stdio | not verified | none | NOT_RUN |
| Cline | not installed | stdio | not verified | none | NOT_RUN |
| ChatGPT (web) | n/a | remote only | no remote transport exists | n/a | UNSUPPORTED |

## Protocol versions (PROTOCOL evidence, both CI runners)

| Version | Handshake | Test |
|---|---|---|
| 2026-07-28 (modern, per-request metadata, `server/discover`) | stateless | `tests/protocol.rs` t01, t02 |
| 2025-11-25 (legacy `initialize`) | session | t04 |
| 2025-06-18 (legacy `initialize`, Codex default) | session | t03 |

`resultType` is not sent to legacy peers (SDK strips it). Tool count on the wire: 6.

## Reproduction for the owner (O-4)

Follow `docs/mcp60/MCP_PACKAGING_AND_HOST_SETUP.md` sections 2, 4 and 6 on a computer that can run the binary. Record: host name and
version, binary SHA-256, the five checks of section 6, and the time. Use the one-session forms so no persistent host setting changes.
