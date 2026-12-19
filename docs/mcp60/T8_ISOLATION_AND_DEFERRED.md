# T8 isolation and deferred work (round 3)

Status: written 2026-12-20. This file records what the confirmation policy engine (`src-tauri/src/confirmation_policy.rs`, owner decision A)
is NOT, so that no later reader takes it for an authority. Owner decision A stays as given: D0 is an explicitly selected, bounded, unattended
policy. All real operations stay blocked today. Nothing in this correction adds authority.

## What the gate asserts, and what it does not (the misleading classification, corrected)

Before this correction, `InstallService::policy_gate` passed the literals `per_operation_native: true` and `real_operation: false`, and its
comment said "this call IS the per-operation native confirmation". That sentence claimed more than the code can show. The facts are now two
named constants in `install_flow.rs` with their own comments:

| Constant | Value | What it means | What it does NOT mean |
|---|---|---|---|
| `GATE_PER_OPERATION_ACKNOWLEDGED` | `true` | The person's explicit acknowledgement of ONE offer reached this process through the confirm command. | A native OS confirmation. Provenance. A defence against a same-user process that calls the same command. |
| `GATE_REAL_OPERATION` | `false` | This gate handles the synthetic flow only. | A permission to run a real operation. Real operations are closed by `production_adapter_not_enabled` and by `Mode::Production` in `adapter.rs`, with no dependence on this value. |

Behaviour is unchanged: the same values reach the engine as before. The correction removes the false CLAIM in the gate's comments and makes
the two values easy to audit. It does NOT change the engine: the engine still names the field `per_operation_native`, still returns
`Via::PerOperationConfirmation`, and its `NeedsNativeConfirmation` denial cannot fire from this gate. Renaming the engine's field and variants
is part of deferred item 7 (native confirmation provenance). The engine's first rule (a real operation is denied before the policy is read) is unchanged and pinned by `tests/test_t8_isolation.py`.

Also corrected: `default_policy` said the D1 Standard start was "chosen by the person at the desktop". It is a built-in in-memory default. No
onboarding dialog, no stored record and no D0 or D2 selection exist. `Origin::LocalHuman` is there only because the engine requires an origin.

## What the flow cannot do (pinned by source-backed tests)

- It never creates a D0 grant, never changes a mode, never revokes, never touches a stored policy. The only call into the mutation API is
  `onboard(Record::Missing, ..., Mode::D1Standard)`.
- The policy is consulted once per confirmed offer, before anything else is done for it.
- No other production file uses the engine. The MCP server has no path to it (`atm-mcp` has no dependency on the desktop crate).

## Deferred work (recorded, NOT done in this round)

1. checked epoch and generation arithmetic. `epoch` and the revoked `last_epoch` use `saturating_add(1)` (three sites). At the type limit an
   epoch would stop changing and an old grant could look current. Needs checked arithmetic and a fail-closed refusal.
2. grant replacement. Creating a grant while one exists, and the effect on the used-operation count, is not specified beyond the current tests.
3. persistent rollback protection. The record is in memory. A stored record could be replaced by an older copy. A monotonic, protected
   counter is needed before any storage.
4. checked timestamp arithmetic. The grant expiry is computed with plain arithmetic near `confirmation_policy.rs:430`. Overflow must be refused.
5. clock rollback within an interval. A clock moved back inside the grant window extends the grant. No monotonic time source is used.
6. durable atomic grant consumption. The operation count is decremented in memory. A crash between the decision and the operation, or two
   processes, can disagree about the count.
7. native confirmation provenance. See the table above. Needed for D1 and D2 to mean what their names say.
8. immutable operation and artifact binding. A grant scopes catalog ids and operation kinds. It does not bind an artifact digest or a plan.
9. audit of assurance and result. The audit does not record which assurance level allowed an operation, nor its result.
10. onboarding, persistence and D0/D1/D2 flows. No dialog, no storage, no mode selection, no D0 two-step acknowledgement in the application.

## Provisional limits

The grant limits are provisional author choices, not measured or owner-approved values: 8 h of life, 5 operations, 8 catalog ids. They are
constants (`MAX_GRANT_SECONDS`, `MAX_GRANT_OPERATIONS`, `MAX_SCOPE_IDS`). Any change needs the owner.

## Status words for the handoff

D0/D1/D2 policy completeness: NOT COMPLETE (engine and tests only, synthetic only). Real operation authority: NONE (all real operations closed).
