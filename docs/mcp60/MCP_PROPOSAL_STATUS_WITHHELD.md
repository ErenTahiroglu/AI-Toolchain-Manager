# `atm_proposal_status_v1` is withheld from the default build (CR-05)

Status: author decision, 2026-12-19. Not independently reviewed.

## Reason
The status record that the desktop writes is selected by a proposal selector (`proposalDigest`). A selector is not an operation id.
The tool therefore cannot prove that a result belongs to one exact confirmed operation. A default build must not offer an answer that
looks like operation evidence but is not. The exact operation reference and receipt correlation are a later phase.

## What changed (atm-mcp 0.2.0 -> 0.3.0)
- The default build lists six tools. `atm_proposal_status_v1` is not listed.
- A call to that name gets the same protocol error as any unknown tool.
- The status record reader (second fixed file), the record validator (`status` module), the tool schema and the limit constants
  exist only with the CI-only feature `synthetic-e2e`. That feature is a compile error in release builds.
- The default binary contains no trace of the tool name or the record file name. `tests/default_surface.rs` checks the bytes.
- `tests/source_scan.rs` pins every `synthetic-e2e` site and requires each site to be an attribute line.
- Tests of the status surface run only with `--features synthetic-e2e`. Every verification run must include that feature set.

## Migration
A host that called `atm_proposal_status_v1` now receives an unknown-tool error. No replacement exists in the default build.
The desktop side is unchanged in this step. Do not rely on the desktop status record as evidence of any operation.
