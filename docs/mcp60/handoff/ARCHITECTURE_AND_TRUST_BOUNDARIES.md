# Architecture and trust boundaries (MCP MVP, master order 2026-12-08)

Author document. Detailed contracts: `docs/mcp60/C1B_C2_STORAGE_AND_TRUST_CONTRACT.md` (C1b/C2) and
`docs/mcp60/MVP_C_PROPOSAL_BRIDGE.md` (MVP C).

## 1. Components

```
 MCP host (Claude Code / Codex)                        Person
   │ stdio JSON-RPC (child process, no listener)         │ clicks
   ▼                                                     ▼
 atm-mcp (separate crate, read-only)              ATM desktop (Tauri 2, src-tauri)
  6 tools:                                         • ECE CI assessment (network, human click)
  • catalog_search_v1 / catalog_get_v1  ◄─ embedded   • "Bu sonucu MCP için dışa aktar" (C1b)
  • runtime_status_v2                      catalog        └─► writes ONE file (owner-only folder, atomic)
  • checkpoint_summary_v1 (NOT_ASSESSED)                        <app-data>/mcp-evidence/ece-checkpoint.v1.json
  • checkpoint_summary_v2 ── reads that ONE file ◄──────────────┘  (UNATTESTED, ≤ 4096 bytes, TTL 3600 s)
  • install_proposal_v1 (always BLOCKED) ── digest ──► person copies ──► install preview (optional field)
                                                         └─► consent offer → in-app confirmation → existing
                                                             synthetic transaction → receipt (desktop only)
```

## 2. Trust boundaries

| Boundary | Rule | Where enforced |
|---|---|---|
| MCP host → atm-mcp | Untrusted input. Closed schemas, 16 KiB frames, per-tool output caps, closed error codes. Text fields are data. | `atm-mcp/src/server.rs`, `tools.rs`, `guard.rs` |
| atm-mcp → OS | No network, no write, no process, no environment read except `HOME` on macOS, exactly one fixed file read. | `tests/source_scan.rs` (token and unsafe/SAFETY scan of `snapshot_reader.rs`) |
| Snapshot file → atm-mcp | Untrusted bytes. Walk without following links, owner-only folder (Windows DACL `D:P(A;OICI;FA;;;OW)`, macOS uid + mode 0700), final path equal, one link, regular file, ≤ 4096 bytes, stable during read, then the C0 validator (exact schema, binding to commit/run/attempt, 3600 s expiry, future refusal). | `snapshot_reader.rs`, `snapshot.rs` |
| Host environment → base folder | The host chooses the base on both OSes (CI evidence on Windows). Accepted inside the same-user model; every check still applies. | KNOWN_LIMITATIONS L-3 |
| Desktop export | Only after a person's click, and only for the assessment result now on screen. Shared single-flight token with the assessment. The record is made in the worker. | `mcp_export.rs` |
| MCP proposal → desktop | A label only. The desktop recomputes it from its own embedded catalog and entry. Ids outside the embedded catalog are refused (jq pilot, user entries). It is bound into the preview and consent and recorded in the audit row. It never opens or confirms anything. | `mcp_proposal.rs`, `install_flow.rs` |
| Person → desktop consent | Single use, 120 s offer + 120 s grant, memory only, echo of the preview digest, explicit acknowledgement. Not authentication. | `consent.rs` |
| Desktop → filesystem (install) | Existing managed root, adapter lock, audit before effects, receipt, read-back, recovery. Release supply is empty. | `install_flow.rs`, `lifecycle.rs`, `managed_fs*` |

## 3. Data minimization

The MCP answers carry public catalog fields, closed codes, hashes, the commit/run/attempt the client asked for, and the closed desktop
report copied without change. They carry no paths, user names, machine ids, tokens or free text from the machine (`tests/process.rs`
t19 checks the user name and home path on the built process).

## 4. What no component does

No MCP write, network, process start, configuration edit, PATH change, listener, daemon or auto-start. No real installation or removal.
The jq pilot authorization and NEXT-13 were not touched. No remote transport.
