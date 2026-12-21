# atm-mcp — packaging, verification and manual host registration (Windows first)

Status: AUTHOR DOCUMENT (master order 2026-12-08, Phase 3.3). Not independently reviewed. No step here is performed automatically by ATM.

## 1. What is distributed

One executable, `atm-mcp.exe` (Windows x64 MSVC) or `atm-mcp` (macOS arm64). It is a local **stdio child process**: the MCP host starts
it on demand and stops it when the session ends. There is no installer, no service, no listener, no auto-start and no PATH change.
The desktop GUI does not need to run for the catalog tools. For `atm_checkpoint_summary_v2` a person must first run the CI assessment
in the desktop app and press its export button (section 5).

## 2. Build from source (reproducible path)

```
cd atm-mcp
cargo build --release --locked --target x86_64-pc-windows-msvc
```

`Cargo.lock` is committed and `--locked` refuses any change. The binary is
`atm-mcp/target/x86_64-pc-windows-msvc/release/atm-mcp.exe`. Record its SHA-256 from the SAME folder (`atm-mcp`, where the build ran;
RT-12: an earlier text named the path from the repository root after `cd atm-mcp`):

```
certutil -hashfile target\x86_64-pc-windows-msvc\release\atm-mcp.exe SHA256
```

macOS (Apple silicon), also inside `atm-mcp`:

```
cargo build --release --locked --target aarch64-apple-darwin
shasum -a 256 target/aarch64-apple-darwin/release/atm-mcp
```

## 3. Signing and Smart App Control (honest limitation)

The binary is **not code-signed**. On a Windows computer with Smart App Control (SAC) in enforcement mode, an unsigned locally built or
downloaded executable can be refused (the author machine refuses even the Rust build scripts: os error 4551). ATM does not try to
bypass, disable or weaken SAC or Defender, and this document does not tell you to. Where SAC refuses the binary, the MCP server
cannot run on that computer until a signed build exists. Signing is an owner decision (certificate, cost, release process) and is
listed in `OWNER_ACTIONS_REQUIRED.md`.

## 4. Manual registration (the person runs these; ATM never edits host configuration)

Use an absolute path. Replace `<EXE>` with the full path of the verified binary.

### Claude Code (verified syntax: code.claude.com/docs/en/mcp, CLI 2.1.339 on the author machine)

Persistent, this project only (`local` scope, stored in `~/.claude.json` under the project path):

```
claude mcp add --transport stdio --scope local atm -- <EXE>
claude mcp list
claude mcp remove atm --scope local
```

One session only, no persistent change: create a JSON file, for example `atm-mcp.json`:

```json
{"mcpServers": {"atm": {"command": "<EXE>", "args": []}}}
```

```
claude --strict-mcp-config --mcp-config atm-mcp.json
```

### Codex CLI (verified syntax: learn.chatgpt.com/docs/extend/mcp, `codex --help` of codex-cli 0.174.0)

Persistent (`~/.codex/config.toml`):

```toml
[mcp_servers.atm]
command = '<EXE>'
args = []
startup_timeout_sec = 10
tool_timeout_sec = 30
```

or `codex mcp add atm -- <EXE>`; remove with `codex mcp remove atm`.

One run only: `-c` / `--config key=value` overrides a value from `config.toml` for that invocation (documented by `codex --help`).
The exact TOML-path form for a whole MCP server table was NOT verified by a run; check `codex --help` on your version first.

### Other hosts

Cursor, Cline, Codex desktop: not installed on the author machine; their configuration was not verified. Any host that starts a local
stdio command with no arguments can use the same executable. ChatGPT on the web cannot start a local stdio process; no remote
transport exists in this package and none is authorized.

## 5. What a host can and cannot do with it

| Tool | Needs the desktop GUI? | Notes |
|---|---|---|
| `atm_catalog_search_v1`, `atm_catalog_get_v1` | No | Embedded public catalog; source declarations only. |
| `atm_runtime_status_v2` | No | Static facts. |
| `atm_checkpoint_summary_v1` | No | Always `NOT_ASSESSED` (kept for compatibility). |
| `atm_install_proposal_v1` | No | Always `BLOCKED`; describes what a change would need. Nothing can be approved or executed through MCP. |
| `atm_checkpoint_summary_v2` | Yes, once per hour of validity | A person runs the ECE assessment and presses "Bu sonucu MCP için dışa aktar" in the desktop app. The server only reads the exported, UNATTESTED file. The GUI is needed because the ECE network call stays behind a human click (no MCP-triggered network call is authorized). This is a product limitation, not complete GUI independence. |

## 6. Verification after registration

1. In the host, list tools: exactly six names in the default build (`atm_catalog_search_v1`, `atm_catalog_get_v1`, `atm_runtime_status_v2`,
   `atm_checkpoint_summary_v1`, `atm_checkpoint_summary_v2`, `atm_install_proposal_v1`). `atm_proposal_status_v1` exists only in the CI
   test build (`synthetic-e2e`) and must NOT be listed in a package for a host (CR-05).
2. Call `atm_runtime_status_v2`: `capabilities.tools` is 6, `network` is `NONE_BY_DESIGN`, `fileRead` is `ONE_FIXED_EVIDENCE_FILE_READ_ONLY`
   (R2-06; the test build says 7 tools and `TWO_FIXED_EVIDENCE_FILES_READ_ONLY`).
3. Call `atm_checkpoint_summary_v2` for a commit that was never exported: `snapshotStatus` is `NOT_ASSESSED` with a closed `reason`.
4. End the host session: the `atm-mcp` process ends (stdin closed → exit).
