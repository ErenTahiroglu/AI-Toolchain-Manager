# Test and CI evidence (MCP MVP, master order 2026-12-08)

Author document. CI on GitHub-hosted runners is author-side evidence. It is not an independent acceptance.

## 1. Where the evidence comes from

- Workflow: `.github/workflows/mcp-mvp-review.yml`. It runs only for pushes to `review/mcp60-s1-windows-v3`, with pinned actions
  (`tools/check_action_pins.py`: `ACTION_PINS_RESULT PASS files=7 uses=26`), `contents: read`, and no secrets, artifacts or deployment.
- Runners (run 48077385589): `macos-15-arm64` image 20261130.0572.1 and `windows-2025-vs2026` image 20261129.326.1.
- Toolchain: rustc 1.100.1 (20ddd0171 2026-11-25), cargo 1.100.1, stable, `--locked` everywhere. The declared MSRV `rust-version = "1.90"` was
  NOT tested (see KNOWN_LIMITATIONS L-P-6).
- Local (author machine, Windows): Python contract tests, `tsc`, vitest and `rustfmt --check` ran here. No Rust compile or test can run here,
  because Smart App Control refuses build scripts (os error 4551). This is recorded as BLOCKED and was not bypassed.

## 2. Runs on the review branch (in order)

| Run | Head | Result | What it showed |
|---|---|---|---|
| 48031246189 | 9dbf1527 | green | C1a baseline (before this order) |
| 48071336684 | dff8138 | fail | rustfmt never checked atm-mcp before; fixed by a formatting-only commit (c22703a) |
| 48072253991 | b577903 | fail | src-tauri clippy PASS with C1b. 1 needle in my own new test was too broad. The macOS t19 user-name check gave a false positive ("runner" in public catalog text). Both fixed. |
| 48075036228 | 2253e6b | fail | protocol pins (INSTRUCTIONS ≤ 512, tool count). Fixed; `--no-fail-fast` added. |
| 48075510495 | 2ac5c24 | fail (expected parts) | Windows: **design claim refuted**: the known-folder base follows the environment. Corrected. macOS desktop: the fixture test printed the 14 real serializer byte strings, which were then pinned. |
| **48077385589** | **42c701a** | **green, both OS** | C1b + C2 + proposal tool + P2-01 + e2e (see section 3) |
| 48081730394 | f25715f | fail | atm-mcp step green on both OS (with the MVP C proposal changes and WIRE_BYTES). src-tauri clippy `dead_code`: `InstallService::prepare` became test-only after the command moved to `prepare_with_proposal`. Fixed with `#[cfg(test)]`. |
| (final) | handoff commit | see FINAL_IMPLEMENTATION_REPORT.md section 1 | MVP C bridge + review fixes + handoff |

## 3. Run 48077385589 (42c701a): counts

| Item | macOS arm64 (job 147515852132) | Windows x64 (job 147515852521) |
|---|---|---|
| atm-mcp clippy `-D warnings` + full suite | 13 binaries, 119 passed, 0 failed, 2 ignored | 13 binaries, 119 passed, 0 failed, 2 ignored |
| atm-mcp ignored tests (by design) | `e2e` (runs in its own step) and `t25_repository_boundary_is_checked_outside_cargo` (a git-status check, not a cargo test) | same |
| Desktop lib tests | 1075 passed, 0 failed, 3 ignored | 1069 passed, 0 failed, 3 ignored |
| E2E export (desktop test, real app folder of the runner) | `E2E_EXPORT outcome=Created ... bytes=980` | same |
| E2E read (built MCP server, real home folders, no override) | `E2E_MCP snapshotStatus=DESKTOP_REPORTED ageSeconds=1 machineCiSummary="REPORTED_PASS"` | same |
| Known-folder environment | not applicable | `KNOWN_FOLDER_ENV decoy_seen=true result=Err(FolderNotOwnerOnly)` |
| Frontend tsc / vitest / build, Python contracts, rustfmt, src-tauri clippy, release build | pass | pass |

The ignored desktop tests are the opt-in e2e export test (run in its own step) and pre-existing opt-in tests. Ignored tests are NOT
counted as passed.

### P2-01 measured complete wire output (run 48081730394, macOS job 147531307629)

| Answer | Bytes on the wire (one stdout line) | Bound `3*cap + 300 + 8` (id `+ len` for the long id) |
|---|---|---|
| `tools/list` | 20813 | 65536 regression ceiling (no structured cap) |
| `atm_catalog_search_v1` (largest of 5 queries) | 9858 | 49460 |
| `atm_catalog_get_v1` (largest of all entries) | 3742 | 24884 |
| `atm_checkpoint_summary_v1` | 1870 | 6452 |
| `atm_checkpoint_summary_v2` (NOT_ASSESSED case) | 2004 | 12596 |
| `atm_runtime_status_v2` | 1778 | 6452 |
| status with a 15000-byte request id | 16777 | 21444 |

## 4. Coverage map (master order 6.3)

| Area | Evidence |
|---|---|
| S1 regression | atm-mcp `protocol`, `process`, `tools`, `source_scan`, `parity` suites (all pass) |
| C0 validator | `tests/snapshot.rs` (30 tests) |
| Writer/reader cross-version | `c1a_fixtures.rs` (14 pinned desktop byte strings) + desktop `c1a_fixtures_equal_the_real_serializer_output` + e2e |
| v2 evidence tool | `snapshot.rs` v2 tests, `tools.rs` v2 tests, `process.rs` v2 test, e2e |
| Reader filesystem safety | `tests/reader.rs` (12), `known_folder_env.rs` |
| Bounded output | `tools.rs` caps, P2-01 `p2_01_complete_wire_output_is_measured_and_within_the_documented_bound` |
| Proposal tool | `proposals_are_always_blocked_bound_and_never_executable`, `proposal_input_is_closed_and_hostile_input_is_refused`, `proposal_digest_matches_the_shared_vectors` |
| Human approval + synthetic transaction | desktop `mcp_bridge_*` (4), `mcp_proposal_tests` (2), existing `consent_tests`, `install_flow_*tests`, `lifecycle_tests` |
| C1b export binding / single flight | desktop `mcp_export_tests`, `CiEvidencePanel.test.tsx` (9 export tests) |

## 5. NOT_RUN / BLOCKED

| Check | Status | Why |
|---|---|---|
| Real host smoke (Claude Code, Codex, Cursor) | NOT_RUN | No runnable binary on the author machine (SAC); owner action O-4 |
| Real GUI click-through of export and install preview | NOT_RUN | Same; component tests only |
| Smart App Control behaviour for the unsigned binary | BLOCKED | Not tested; no bypass |
| MSRV 1.90 build | NOT_RUN | Only stable 1.100.1 in CI |
| Real installation/removal | BLOCKED by design | Empty release supply; no authorization |
| Session/resource limits under hostile load (P2-02) | partial | Existing S1 frame/time limits; no new stress test |
