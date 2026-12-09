# Zero-cost delivery decision (Phase 7; package item 9)

Full research, sources and route table: `docs/mcp60/DELIVERY_ZERO_COST_RESEARCH.md`.

| Platform | Selected route | Cost | Evidence | Status |
|---|---|---|---|---|
| Windows x64 | R1: Microsoft Store MSIX, signed by the Store | 0 USD | Prototype on the hosted Windows runner (run 48197285155): self-signed MSIX installed, execution alias found, stdio session through the alias gave 4 JSON lines, 7 tools, `network=NONE_BY_DESIGN`, `stderr_bytes=0`, `exit_code=0`, `MSIX_PROTOTYPE result=PASS`. Package removed and the certificate deleted in the same step. | BLOCKED on owner actions (Store account, identity verification, agreement, upload, certification). Not authorized by this order. |
| macOS arm64 | R6: unsigned build from source on the owner's Mac | 0 USD | Release build passes on the hosted macOS runner (`MCP_RELEASE ... aarch64-apple-darwin`). | NOT_RUN on the owner's M4 (physical device). Gatekeeper is not changed. |

Rejected: OV/EV certificate (cost), Azure Artifact Signing (cost; USA/Canada individuals only), SignPath Foundation (needs an OSI
licence; the licence stays PolyForm-Noncommercial), self-signed MSIX for users (private root trust is not acceptable), WSL/container
workarounds (never used to bypass an OS refusal).

What the prototype does NOT show: Store certification result, SAC behaviour on a client edition for a Store-installed package,
behaviour on Windows 11 client (the runner is Windows Server 2025).
