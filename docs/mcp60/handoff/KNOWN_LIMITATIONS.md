# Known limitations (MCP MVP, master order 2026-12-08)

Author document. "Implemented" and "tested by the author's CI" are NOT "independently accepted" and NOT "production-ready".

## Trust and evidence

| # | Limitation | Consequence |
|---|---|---|
| L-1 | The checkpoint snapshot is UNATTESTED (`DESKTOP_REPORTED_UNATTESTED`). Any process of the same user can write a well-formed file in the owner-only folder. | `atm_checkpoint_summary_v2` is a report of what the desktop said, never a verification, acceptance or authorization. |
| L-2 | A later desktop result does not withdraw an earlier exported snapshot (`NOT_WITHDRAWN_BY_LATER_DESKTOP_RESULTS`) until it expires (3600 s). | An MCP client can see a pass that the person has since re-assessed. |
| L-3 | The host process environment chooses the snapshot base on BOTH OSes (Windows: CI showed `SHGetKnownFolderPath` follows `LOCALAPPDATA`/`USERPROFILE`; macOS: `HOME`). | Inside the same-user threat model; every reader check still applies to a moved base. The first design claim was wrong and was corrected. |
| L-4 | The ECE assessment needs the desktop GUI and a person's click; MCP cannot start it (no MCP network call is authorized). | Not full GUI independence. |
| L-5 | Reader identity checks are Windows (DACL `D:P(A;OICI;FA;;;OW)`, final-path, hard-link) and macOS (uid, mode, `F_GETPATH`). Other OSes: `SNAPSHOT_LOCATION_UNAVAILABLE`. | Linux is unsupported. |

## Installation (MVP C, #61)

| # | Limitation | Consequence |
|---|---|---|
| L-C-1 | MCP never sees the result of a desktop installation/removal (no result file, no new read surface). | The chain ends at the desktop receipt; the MCP proposal answer stays `BLOCKED`. |
| L-C-2 | Real installation and removal are BLOCKED: empty release recipe supply, no written authorization for real execution, #14 ownership/cleanup gates unresolved. | Only synthetic recipes in test builds complete the chain. |
| L-C-3 | The in-app confirmation is not authentication and not proof of presence (`docs/phase-3d2/MVP-CONSENT-MODEL.md`). | A same-user program that drives the desktop UI could confirm. Hardware/OS approval is a separate future gate. |
| L-C-4 | The person copies the proposal digest by hand. | No automatic hand-off from the MCP host to the desktop (by design: no listener, no IPC). |

## Platform, packaging and verification

| # | Limitation | Consequence |
|---|---|---|
| L-P-1 | The `atm-mcp` binary is not code-signed. | Smart App Control can refuse it; no bypass is offered. Owner decision O-3. |
| L-P-2 | No local Rust build/test on the author machine (SAC os error 4551). | All Rust evidence is from the review-branch CI on GitHub-hosted runners. |
| L-P-3 | No real host smoke (Claude Code, Codex, Cursor) was run against the built binary. | Host compatibility is documented from official docs and protocol tests only (see HOST_COMPATIBILITY_MATRIX.md). BLOCKED / NOT_RUN. |
| L-P-4 | Only `x86_64-pc-windows-msvc` is reported as a supported build target by the MCP status tool; macOS arm64 is tested in CI but reported as `other`. | Intentional Windows-first scope. |
| L-P-6 | The declared MSRV (`rust-version = "1.90"`) was not built; CI uses stable 1.100.1 only. | A compiler between 1.90 and 1.100 may fail. |
| L-P-5 | The proposal digest is bound to the catalog data bytes. Any catalog data change changes every digest (shared vectors must be regenerated in the same commit). | Intentional tripwire. |

## Not in scope (unsupported operations)

Remote transport (HTTP/SSE), ChatGPT web, configuration writes (#62), arbitrary tool execution, package managers, update operations
through MCP, removal through MCP, automatic issue publishing, any MCP write or network call.
