# atm-mcp: `atm_runtime_status_v1` → `atm_runtime_status_v2` (intentional prototype change)

Status: AUTHOR DOCUMENT (remediation Phase 6.2, RT-12). Not independently reviewed.

## What changed

- `atm_runtime_status_v1` is REMOVED. A call to it gets the SDK's closed "unknown tool" error. It is not answered with old facts.
- `atm_runtime_status_v2` replaces it (decision D-C2-01). The v1 facts `tools: 4`, `fileRead: NONE_BY_DESIGN` and
  `eceCheckpoint: OFFLINE_NOT_ASSESSED` became false when the server started to read the desktop export file. A "no file read"
  statement is never restored.
- Current v2 facts: `tools: 7`, `fileRead: TWO_FIXED_EVIDENCE_FILES_READ_ONLY`, `network: NONE_BY_DESIGN`.
- The package version is now `0.2.0` (was `0.1.0`), so `serverInfo.version` shows the break.

## Who is affected

The repository has no host configuration, script or test that pins `atm_runtime_status_v1` (searched 2026-12-09: only design and
contract documents name it). The server was never released and was never registered in a supported host by this project. So no known
client needs v1, and the order allows the explicit break instead of a deprecated answer.

## What a client does

1. Call `tools/list` and use the names it returns. Do not hard-code tool names.
2. Replace `atm_runtime_status_v1` with `atm_runtime_status_v2`. Its input is the same empty object.
3. Read `capabilities.fileRead`. Do not assume that the server reads no file.
4. For the checkpoint, use `atm_checkpoint_summary_v2`. `atm_checkpoint_summary_v1` stays and always answers `NOT_ASSESSED`.

## Other tool versions

`atm_catalog_search_v1`, `atm_catalog_get_v1`, `atm_checkpoint_summary_v1` and `atm_install_proposal_v1` are unchanged.
`atm_checkpoint_summary_v2` (S2-C2) and `atm_proposal_status_v1` (RT-07) are new. A later change to the meaning of a tool gets a new
tool name, not a silent change.
