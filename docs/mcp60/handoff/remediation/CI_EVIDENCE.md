# Exact-SHA CI evidence (remediation; author side, supporting evidence only)

Workflow: `.github/workflows/mcp-mvp-review.yml` (review branch only; no artifact, no secret, no cache, no write token).
Runners: GitHub-hosted `windows-x64-msvc` (windows-2025) and `macos-arm64`. Each run checks out the exact pushed SHA and runs the
preflight (`PREFLIGHT_OK`).

## Runs per phase

| Phase / commit | Run | Result |
|---|---|---|
| 1 RT-06 `f540263` | 48134084499 | green, both OS |
| 2 RT-01/03 `0b5f8f2` | 48139444403 | green, both OS |
| 3–4 RT-02/04/05 `79efc1d` | 48147420904 | failed (E0700 in guard.rs), fixed by `77571e5` |
| 3–4 `77571e5` | 48149154309 | green, both OS |
| 5 RT-07 `6d1fafa` | 48154051230 | failed (protocol test still 6 tools; source scan matched `File::`), fixed by `ac60010` |
| `2c96a5d` | 48195457183 | macOS failed (two source pins also found by the EGM review), fixed by `e583f8c`; Windows job cancelled |
| **Candidate code `82affaf`** | **48197285155** | **green, both OS** |

## Candidate run 48197285155 (`82affafeae82495a87251c7f6d4a87c18dc180d5`)

| Marker | Windows x64 | macOS arm64 |
|---|---|---|
| `MCP_SUITE_TOTAL` | 16 binaries, 151 passed, 0 failed, 2 ignored | 16 binaries, 152 passed, 0 failed, 2 ignored |
| `DESKTOP_SUITE_TOTAL` | 3 binaries, 1102 passed, 0 failed, 4 ignored | 3 binaries, 1110 passed, 0 failed, 4 ignored |
| `ADVISORY_CHECK_OK` (cargo-audit 0.23.0 both Rust locks; npm audit) | yes | yes |
| `MSRV_1_90` (step is `continue-on-error`: the marker is the result) | atm-mcp=PASS src-tauri=PASS | atm-mcp=PASS src-tauri=PASS |
| `MCP_RELEASE` (rustc 1.100.1, release, no features, locked) | sha256 `8177c7e51eb6bd3893fe74587b16d09ede3083ff70b281a6539dfe2b6e43d352`, 1,434,624 bytes | sha256 `40e9ad60acbc0cbfb42d47b620f1349729e1818889da5c5f563ffd778e839928`, 1,430,128 bytes |
| `RT07_RELEASE_BINARY_WITHOUT_SYNTHETIC_ID` | yes | yes |
| `E2E_EXPORT` | `Created` | `Created` |
| `E2E_MCP` | `DESKTOP_REPORTED`, `REPORTED_PASS` | same |
| `E2E_CHAIN_STATUS` | `statusState=DESKTOP_REPORTED outcome=COMPLETED planMatches=true operationMatches=true mismatchReason=STATUS_PROPOSAL_MISMATCH` (`mismatchReason` comes from a second, deliberate call with a wrong selector; it is the expected refusal) | same |
| `MSIX_PROTOTYPE` (step is `continue-on-error`: the marker is the result) | `result=PASS` (`DELIVERY_DECISION.md`) | not applicable |
| `PROTECTED_BY_OS` | `rt02_an_ancestor_replaced_after_the_walk_cannot_redirect_the_read` (Windows refused the rename; the case could not be staged) | – |

Ignored tests (explicit, by name): MCP `e2e_v2_reports_the_desktop_export` (run by its own step) and the T25 placeholder; desktop
`approval_store::tests::child_abort_during_consume`, `discovery::...::generate_synthetic_v4_fixture` (fixture generator),
`rt07_e2e_chain_2_desktop` and `e2e_export_writes_the_snapshot_for_the_mcp_reader` (run by their own steps). The `synthetic-e2e`
feature tests (`e2e_chain.rs`) run in the RT-07 step: 1 test by default, steps 1 and 3 by name.

The release binary SHA-256 values identify what CI built. Nothing was uploaded. A local build gives a different hash (paths are embedded).

## NOT_RUN

- `ci.yml` MCP, release and MSRV steps: `ci.yml` runs only on `development`/`main`, which the author never pushes. They contain the same
  commands that passed above.
- No real MCP host, no owner PC, no Store, no SAC client PC.
