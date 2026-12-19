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

## T7 update (2026-12-19): exact operation reference and receipt correlation (synthetic-e2e surface only)
The tool stays WITHHELD from the default build. In the CI-only `synthetic-e2e` surface the reader now has these checks:

- `operationRef`: a SHA-256 over the selector, the plan reference and the operation id of the record (domain-separated, field boundaries
  included). Every reported observation carries it. A caller may pass it back: a record of another operation under the same selector then gets
  `STATUS_OPERATION_MISMATCH` and is NOT reported. The selector alone could not tell two operations apart.
- `expectedReceiptDigest`: the digest must equal the recorded receipt digest. A record without a receipt (FAILED, REFUSED, ...) never matches
  (`STATUS_RECEIPT_MISMATCH`). The answer states what was compared (`correlation`: NOT_REQUESTED, OPERATION_PINNED, RECEIPT_MATCHED, both).
- Consistency: `COMPLETED` and `ALREADY_APPLIED` cannot report a rollback that ran. The desktop writer enforces the same rule; `parity.rs` pins
  one rule text.
- The chain test computes the reference itself from the desktop step's values and compares the receipt digest that the desktop printed.

Outcome matrix (tool answer by caller input and record): no pin / no receipt -> reported; matching pin -> reported; other operation -> OPERATION_MISMATCH;
matching receipt -> reported; other or missing receipt -> RECEIPT_MISMATCH; malformed value -> input error.

NOT closed, stated:
- The reader does not recompute the selector from the record's catalog id and operation; it compares the stored selector to the query.
- A receipt digest is compared as a value. This server does not verify that it belongs to a real, verified receipt.
- The record is same-user writable and unattested. A client must pin the reference after the first observation; nothing forces it to.
- No real operation exists. CR-05 stays open for the default build until the desktop exposes the reference through a human path.
