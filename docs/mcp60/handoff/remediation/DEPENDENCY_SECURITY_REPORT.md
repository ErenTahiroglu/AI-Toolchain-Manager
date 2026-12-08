# Dependency security report (RT-06 remediation)

Author document. It records an advisory triage, not a complete dependency audit. The review CI repeats the advisory check at the
final candidate (see `TEST_AND_CI_EVIDENCE.md` in this folder).

## 1. Sources

| Source | Use |
|---|---|
| RustSec pages RUSTSEC-2026-0649 and RUSTSEC-2026-0650 (read 2026-12-08) | Both: package `serde_json`, patched `>=1.0.157`. 0649: `RawValue` deserialized from a `Map<String, Value>` can hold text that is not one JSON value. 0650: parsing `Value` from crafted `"$serde_json::private::RawValue"` input can exceed the depth limit and overflow the stack. |
| RustSec advisory database (`rustsec/advisory-db`, `main` branch archive, 2026-12-08, 1609 crate advisories) | Matched against every registry package in both `Cargo.lock` files by name and version range (author script). |
| crates.io API | Version list, checksums, `rust-version` and dependency lists of the candidate versions. |
| `npm audit --package-lock-only` (npm 11.19.1) | Frontend lock. Result: 0 vulnerabilities (5 prod, 156 dev, 58 optional, 11 peer packages). |

## 2. Changes

| Graph | Package | Before | After | Advisories closed | Reason for the exact version |
|---|---|---|---|---|---|
| `atm-mcp` | `serde_json` | 1.0.154 | 1.0.157 | RUSTSEC-2026-0649, -0650, -0659 | First patched release. Normal dependencies equal those of 1.0.154. |
| `src-tauri` | `serde_json` | 1.0.154 | 1.0.157 | RUSTSEC-2026-0649, -0650, -0659 | Same. |
| `src-tauri` | `rusqlite` / `libsqlite3-sys` | 0.40.2 / 0.38.2 | 0.41.1 / 0.39.1 | RUSTSEC-2026-0459 (bundled SQLite before 3.54.0, CVE-2026-119375) | `libsqlite3-sys` 0.39 is the first fixed line; it needs `rusqlite` 0.41. 0.41.1 is the latest patch of that line. Declared Rust 1.89 (below the crate MSRV 1.90). The 0.41 release notes also fix a leak on error in `deserialize_read_exact`, which `backups.rs` uses. |
| `src-tauri` | `url` (+ `form_urlencoded` 1.2.2 -> 1.2.3) | 2.5.8 | 2.5.9 | RUSTSEC-2026-0592 (stack overflow in `Url::origin()` on nested `blob:` URLs) | Patch release. |
| `src-tauri` | `cookie` | 0.18.2 | 0.18.3 | RUSTSEC-2026-0594 (private-cookie nonce reuse after `fork`) | Patch release. |

Each update used `cargo update -p <name> --precise <version>`. Cargo also re-selected `syn` for `cssparser-macros` during the update;
the author restored the previous selection (`syn 3.0.9`, allowed by its `>=2, <4` requirement) so that no unrelated entry changed.
`cargo metadata --locked` accepts both locks.

**The affected `serde_json` cannot be selected again.** Both `Cargo.toml` files now require `serde_json = "1.0.157"`. A semver-compatible
graph has one `serde_json` 1.x, so every crate in it uses 1.0.157 or later. CI builds with `--locked`.
`src-tauri/Cargo.toml` requires `rusqlite = "0.41.1"` for the same reason.

## 3. Reachability before the change

| Advisory | Desktop (`src-tauri`) | MCP server (`atm-mcp`) |
|---|---|---|
| 0650 (stack overflow) | **Reachable.** Tauri 2.12.4 parses IPC request bodies with `serde_json::from_slice::<serde_json::Value>` (`tauri/src/ipc/protocol.rs:526`). The input comes from the WebView. Not executed by the author. | Not found. The guard checks frame size and nesting depth before the SDK parses the frame. |
| 0649 (`RawValue` from `Map`) | `raw_value` is enabled (by `tauri` and `serialize-to-javascript`). No ATM source uses `RawValue`. No path that deserializes `RawValue` from an untrusted `Map` was found. | `raw_value` is not enabled. |
| 0659 (`bool` map key) | No `HashMap<bool, _>` deserialization in ATM source. | Same. |
| 0459 (SQLite WAL) | The desktop opens its own databases in WAL mode in its data folder. Exposure needs a crafted `-wal` file in that folder, which needs the same user's write access. Backup checks open backup files in memory (`deserialize_read_exact`), with no `-wal` file. | Not in the graph. |
| 0592 (`url`) | `url` is used by `tauri`, `tao` and `reqwest`. Whether a page can make the runtime call `Url::origin()` on a nested `blob:` URL was not traced. Impact is a crash (denial of service). | Not in the graph. |
| 0594 (`cookie`) | Only `PrivateJar::add` after `fork()` is affected. Windows is not affected. No ATM source uses private cookies. | Not in the graph. |

## 4. Resolved `serde_json` features after the change

| Graph | Runtime target (Windows x64, macOS ARM64) | Build host only |
|---|---|---|
| `atm-mcp` | `alloc`, `default`, `std` | — |
| `src-tauri` | `alloc`, `default`, `float_roundtrip`, `raw_value`, `std` | `unbounded_depth` (through `cargo_metadata`, used by `tauri-utils` inside the `tauri-macros` proc-macro at compile time; not in the runtime binary) |

Command: `cargo tree --locked -e normal,features,no-proc-macro --target <triple> -i serde_json`.

## 5. Remaining advisory matches (after the change)

| Advisory | Package | In the Windows x64 / macOS ARM64 runtime graph? | Disposition |
|---|---|---|---|
| RUSTSEC-2026-0543 (unmaintained) | `chrono` 0.4.45 (both graphs; direct and via ECE and rmcp) | Yes | ACCEPTED_LIMITATION. Informational, no patched version. Replacing it changes the pinned ECE revision and rmcp; out of scope. |
| RUSTSEC-2024-0429 (unsound) | `glib` 0.18.5 | No (Linux WebKitGTK only) | Not applicable to the supported targets. |
| RUSTSEC-2026-0486 (unsound) | `rustix` 1.1.5 | No | Not applicable to the supported targets. |
| RUSTSEC-2024-0370 (unmaintained) | `proc-macro-error` 1.0.4 | No (build-time, Linux path) | Not applicable. |
| RUSTSEC-2026-0370/-0371/-0372 (unmaintained) | `zvariant`, `zbus_names`, `zvariant_derive` | No (Linux D-Bus) | Not applicable. |

The rmcp advisories that the author knows concern Streamable HTTP and OAuth code. The `atm-mcp` feature set (`server`,
`transport-io`) does not compile that code.

## 6. Residual risk

- The scan is a name-and-version match. It does not prove that no other defect exists.
- The ECE revision (`9f4e53e0`) is unchanged. No advisory required a change to it.
- Rust tool versions, runner images and Python packages in CI come from outside the locks (see RT-11).
