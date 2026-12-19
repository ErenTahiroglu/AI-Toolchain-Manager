# RT-07: proposal selector, plan reference and the MCP status loop

Status: IMPLEMENTED on `review/mcp60-s1-windows-v3` (owner decision 2026-12-08: option A with conditions; EGM design review applied,
section 8). Scope: SYNTHETIC operations only. No real installation or removal authority is added. Same-user forgery stays possible
(section 6). Rust evidence comes from CI only (Smart App Control blocks local Rust builds).

## 1. Terms

| Term | Meaning |
|---|---|
| Selector | `proposalDigest` from `atm_install_proposal_v1`. Deterministic SHA-256 over catalog id, kind, embedded catalog data digest, coarse platform and operation. Anybody can compute it. It NAMES what is proposed. It does not authorize, is not single-use and does not bind a recipe, artifact, effects or version. |
| Plan reference | `planReference` = the desktop `preview_digest`: SHA-256 over the preview content the person saw (action, entry, version, platform target, architecture, source, artifact digest and origin, licence and notices, effects, rollback text, manager-folder existence as a boolean, plan id, recipe id and digest, effects digest, consent statement, and the carried selector). It is content-addressed: the same plan content gives the same reference again (install → remove → install). It does NOT contain the computer identity (that is bound separately in the consent `Binding`), the approval policy or the one-time allowance state. |
| Operation id | `operationId`: 32 random hex characters made for each MCP-bound confirmation. It is shown in the desktop answer and written in the record, so the person can match an MCP answer to one confirmation. It is derived from nothing local. |
| Single-use state | The desktop consent offer (`offer_id`, memory only, expiring, consumed by the first confirmation). The offer id never leaves the desktop. |
| Status record | `mcp-evidence/proposal-status.v1.json`, the desktop's LATEST record of an MCP-bound confirmation. |

The selector stays stateless (5.1): it cannot open, confirm or execute anything. The audit row of such a confirmation keeps its own check
id `install-confirmation-mcp-proposal`; it states that a selector matched the previewed plan, not who produced the selector.

## 2. Flow

1. MCP client: `atm_install_proposal_v1 {id, operation}` → `proposalDigest` (unchanged; always `BLOCKED`, `canExecuteFromMcp: false`).
2. Person, in the desktop app: opens the preview with that selector. The desktop recomputes it (`mcp_proposal::check`) and builds the
   immutable preview. The person confirms (in-app confirmation model, RT-08).
3. Desktop (`InstallService::confirm`): runs the existing transaction. After the answer is final (and remembered), `report_to_mcp`
   builds the record and writes it, one write at a time in the process. The answer's `outcome` and `auditRecorded` never change because
   of the record. The answer carries `mcpStatus {write, operationId}`; `write` is `WRITTEN`, `NOT_WRITTEN`, `STATE_UNCERTAIN`,
   `PREVIOUS_DISPLACED` or `NOT_WRITTEN_IN_THIS_BUILD` (the C1a publication states, never folded into "written").
4. MCP client: `atm_proposal_status_v1 {proposalDigest}` → the record, validated, bound to the asked selector, or `NOT_ASSESSED` with one
   closed reason.

A refusal after the grant (for example `preview_stale`, `busy`) is recorded as `REFUSED`. A refusal at the consent step (unknown,
used or expired offer) has no binding and writes nothing. Only the LATEST record exists (one fixed file).

### 2.1 Where the desktop writes (review B1)

Only to a target that TEST code supplies (`InstallService::mcp_status_target`, a `#[cfg(test)]` field; the getter is `None` in every
other build). A release, `synthetic-pilot` or `jq-pilot` build answers `NOT_WRITTEN_IN_THIS_BUILD` and writes nothing, so no automatic
write can reach the owner's real profile. In this build only synthetic operations exist, and the record is written only in the CI
end-to-end test (section 5) and in unit tests (temporary folders). A source test (`rt07_the_status_write_exists_in_test_builds_only`)
pins this. Enabling the write in a shipped build is a later change that needs its own review and owner approval.

## 3. Status record (desktop → MCP), at most 4096 bytes, compact JSON, fixed key order

```json
{"schema":"atm.mcp.proposal-status.v1","source":"DESKTOP_REPORTED_UNATTESTED","recordedAt":"2026-12-08T20:00:00Z",
 "proposal":{"proposalDigest":"<64 hex>","catalogId":"<catalog id>","operation":"INSTALL|REMOVE"},
 "plan":{"planReference":"<64 hex>","toolVersion":"<version>","recipeDigest":"<64 hex>","artifactDigest":"<64 hex>",
         "effectsDigest":"<64 hex>"},
 "result":{"operationId":"<32 hex>","outcome":"COMPLETED|ALREADY_APPLIED|FAILED|REFUSED|NEEDS_ATTENTION","code":null,
           "rollbackStatus":null,"receiptDigest":null,"auditRecorded":true}}
```

Rules: every digest is 64 lower-case hex; `operationId` is 32 lower-case hex; `catalogId` uses the catalog id rule; `toolVersion` is
`^[A-Za-z0-9._-]{1,64}$`; `code` is `null` or one of the 45 closed `STATUS_CODES` (a desktop code outside the list is written as its
family `installed_state_mismatch`, `root_state_unexpected`, `fs_other`, `pilot_other`, or as `other`); `rollbackStatus` is `null` or
`not_needed|restored|partial|failed`; `receiptDigest` is the receipt's own digest, only for `COMPLETED`, else `null`. No path, no user
name, no plan id (review N1: it is a content digest over local state), no receipt file name, no audit row, no message text. The builder
(`src-tauri/src/mcp_status.rs`) refuses every field that the validator would refuse. Pinned bytes: `atm-mcp/tests/fixtures/proposal-status/`
(the desktop test `rt07_status_bytes_equal_the_pinned_fixtures` builds exactly these bytes; `tests/parity.rs` compares the constants).

## 4. MCP tool `atm_proposal_status_v1`

- Input: `{"proposalDigest": "<64 lower-case hex>"}`, closed (any other key is `ATM_INPUT_INVALID`, field `proposalDigest`).
- Read: the SAME RT-02 reader (`snapshot_reader`, handle-relative, local volume, owner-only folder, identity re-check), with a closed
  file selector (`EvidenceFile::ProposalStatus`). No new FFI, no path input, no environment read. Nothing is read without a clock or
  with invalid input.
- Validation (first failure decides): reader failure (closed names: `STATUS_LOCATION_UNAVAILABLE`, `STATUS_PATH_REFUSED`,
  `STATUS_FOLDER_NOT_OWNER_ONLY`, `STATUS_NOT_REGULAR_FILE`, `STATUS_HARD_LINKED`, `STATUS_EMPTY`, `STATUS_CHANGED_DURING_READ`,
  `STATUS_READ_FAILED`, `NO_STATUS`); `CLOCK_UNAVAILABLE`; size; strict JSON with duplicate keys refused; nesting; closed shape; schema;
  source; field rules (`STATUS_FIELD_INVALID`); time (`STATUS_TIME_INVALID`, `STATUS_FUTURE` for any time after now, `STATUS_STALE` after
  24 h); the record's `proposalDigest` must equal the asked one (`STATUS_PROPOSAL_MISMATCH`, and nothing of the record is shown).
- Output: `statusState` `DESKTOP_REPORTED` with `observation` {source, recordedAt, ageSeconds, proposal, plan, result} or `NOT_ASSESSED`
  with `reason`; always `binding` {proposalDigest}, `humanPath`, `layers` (`humanDecision` is always `NOT_RECORDED`) and the fixed
  `limitations`: `SAME_USER_FORGERY_POSSIBLE`, `VISIBLE_TO_ANY_LOCAL_MCP_CLIENT`, `NOT_CRYPTOGRAPHIC_EVIDENCE`, `NOT_HUMAN_AUTHORIZATION`,
  `LATEST_RECORD_ONLY`, `SYNTHETIC_OPERATIONS_ONLY_IN_THIS_BUILD`.
- Structured cap 2 KiB (the largest valid record is measured). The tool is in the RT-04 session tests (the bounds are global to the
  session) and in the RT-05 wire bounds (`tests/wire_bounds.rs`: reported and not-assessed classes; `tests/process.rs`: the real process).
  `tools/list` grew past 24 KiB, so `CAP_TOOLS_LIST` is 32 KiB; the worst line is still the search answer (65,836 bytes).
- `atm_runtime_status_v2` states `tools: 7` and `fileRead: TWO_FIXED_EVIDENCE_FILES_READ_ONLY` in the `synthetic-e2e` test build ONLY. The
  default build states `tools: 6` and `fileRead: ONE_FIXED_EVIDENCE_FILE_READ_ONLY` (R2-06).

## 5. Synthetic end-to-end chain (CI only)

The embedded catalog cannot propose a synthetic tool, and the desktop never lets a real catalog entry use a synthetic recipe (that guard
is not weakened). So the chain uses the cargo feature `synthetic-e2e` of `atm-mcp` (review M2):

- `[features] default = []`, `synthetic-e2e = []`; a release build with it is a `compile_error!`; the source scan pins the features
  section and the three `feature = "…"` sites (the release guard in `lib.rs`, the synthetic function and its empty twin in `tools.rs`).
- It adds exactly one proposable id, `synthetic-hello` (kind `executable_tool`), to `atm_install_proposal_v1`. The catalog data digest,
  search and get are unchanged (`rt07_the_feature_changes_only_the_proposal_of_one_synthetic_id`).
- The workflow builds the release `atm-mcp` WITHOUT the feature and fails if the binary contains `synthetic-hello`.

Steps (`.github/workflows/mcp-mvp-review.yml`, step "RT-07 end-to-end chain", hosted Windows and macOS runners only):
1. `atm-mcp` `e2e_chain_1_propose` (ignored by default) drives the REAL binary (built with the feature) over stdio and prints the selector.
2. `src-tauri` `rt07_e2e_chain_2_desktop` (ignored) opens the preview with that selector, confirms it, runs the synthetic transaction in a
   temporary data folder, and CREATES the status record in the runner's real application folder.
3. `atm-mcp` `e2e_chain_3_status` (ignored) drives the real binary again and requires `DESKTOP_REPORTED`, `COMPLETED`, the same plan
   reference and the same operation id; a different selector gives `STATUS_PROPOSAL_MISMATCH`.

### 5.1 Write guards (review B2, M3)

The guard is `src-tauri/src/e2e_guard.rs` (test builds only). `e2e_anchor` is a PURE function of injected facts, so the unit test
`rt07_e2e_guard_refuses_this_host_and_forged_environments` feeds forged facts without changing the process environment. All must hold:

1. Explicit selection: `#[ignore]`, run by name in the workflow; the workflow step runs only when `runner.environment == 'github-hosted'`.
2. CI environment: `GITHUB_ACTIONS=true`, `RUNNER_ENVIRONMENT=github-hosted`, `ATM_E2E_RUN_ID` equal to a non-empty numeric
   `GITHUB_RUN_ID`. Any same-user program can set these; they stop an accidental run only.
3. OS identity, THE BOUNDARY: the per-user base comes from the process token (Windows) or the user database (macOS), never from the
   environment, and must be EXACTLY the hosted runner account's (`C:\Users\runneradmin\AppData\Local`,
   `/Users/runner/Library/Application Support`). On the owner's PC the account is different, so it refuses whatever the environment says.
4. Hosted-image marker (`C:\hostedtoolcache\windows`, `/Users/runner/hostedtoolcache`), read-only. NOT independent of guard 3 (any
   Windows user can create the folder; on macOS it is inside the guarded home). It is only a second, cheap refusal.
5. No overwrite: the status file must be absent before the write; the writer runs with `Slot::CreateOnly` (an existing entry of any kind
   is refused and left untouched); the step requires `WRITTEN`.
6. No deletion of anything it did not create: the writer removes only its own staging file, by verified identity. The runner is
   discarded after the job.

The anchor is exactly the value the guard returned (base + identifier); no environment value supplies a path. The older C2 export step
(`e2e_export_writes_the_snapshot_for_the_mcp_reader`) now uses the same guard instead of `ATM_E2E_SNAPSHOT_ANCHOR`, requires the
snapshot to be absent, and requires `Created`.

## 6. Limits

- Same-user forgery: any program of the same user can write the status file. The record is `DESKTOP_REPORTED_UNATTESTED`: not
  cryptographic evidence, not a human authorization, not proof that a person confirmed.
- Visible to any local MCP client: selectors are public, so a client can try catalog ids and learn which one the latest record is for.
- Latest record only; no history, no per-selector store. If a later write fails, an older record stays (the desktop answer says
  `NOT_WRITTEN`); the `operationId` and `recordedAt` tell records apart.
- Synthetic operations only: the record is written only in test builds; a release build has an empty supply; `jq` is not proposable
  (`mcp_proposal_tests`), so a `jq-pilot` build can never produce a record either.
- The record says what the desktop answered; it is not an independent observation of the managed folder.

## 7. Files

Desktop: `src-tauri/src/mcp_status.rs` (builder, closed codes, publish), `mcp_snapshot.rs` (`EvidenceFile`, `Slot`, `write_file`),
`install_flow.rs` (`report_to_mcp`, `ReceiptView.receiptDigest`, `InstallResult.mcpStatus`), `e2e_guard.rs`, tests in
`mcp_status_tests.rs` and `install_flow_tests.rs` (`rt07_*`). Frontend: `src/types.ts`, `InstallPanel.tsx` (one plain line). MCP:
`atm-mcp/src/status.rs`, `tools.rs`, `snapshot_reader.rs` (`EvidenceFile`), tests `status.rs`, `e2e_chain.rs`, `parity.rs`,
`source_scan.rs`, `tools.rs`, `process.rs`, `wire_bounds.rs`.

## 8. EGM design review (2026-12-08) and what changed

| Finding | Change |
|---|---|
| B1 automatic write could reach the real profile | Test-only target; `NOT_WRITTEN_IN_THIS_BUILD`; contract non-goal amended; source pin. |
| B2 guard 5/6 conflicts | File-absent check, `Slot::CreateOnly`, `Created`/`WRITTEN` required; anchor from the guard only; export E2E hardened the same way. |
| M1 plan reference text; repeats | Section 1 corrected; random `operationId`; `rollbackStatus` added. No `IN_PROGRESS` record (kept simple; limit stated in section 6). |
| M2 feature pins | `default = []`, release `compile_error!`, source-scan pins, unchanged-catalog test, release-binary grep. |
| M3 guard 4 not independent | Stated; guard is a pure function with injected facts; it passes on the hosted runner. |
| M4 concurrency, failure reporting | Process-wide write lock; write after `remember()`; publication states mapped to `mcpStatus.write`. |
| N1 `planId` oracle, open code, visibility, reason names | `planId` dropped; closed `STATUS_CODES`; `VISIBLE_TO_ANY_LOCAL_MCP_CLIENT`; closed `STATUS_*` reader names. |
| N2 writer file selector | `EvidenceFile` + `write_file`; parity test with the reader's selector. |
