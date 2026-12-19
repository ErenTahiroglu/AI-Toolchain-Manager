# Confirmation policy D0 / D1 / D2 (owner decision A) - T8

Status: author implementation, 2026-12-19. SYNTHETIC ONLY. Not independently reviewed. All real operation gates stay CLOSED.
Engine: `src-tauri/src/confirmation_policy.rs` (std only). Tests: `confirmation_policy_tests.rs`, and wiring tests in `install_flow_tests.rs`.

## Modes
| Mode | Meaning |
|---|---|
| D1 Standard | Every operation needs its own native confirmation by the person (the existing explicit acknowledgement). This is the default. |
| D2 Enhanced | D1 and the platform's user verification. No platform verification exists yet: D2 therefore DENIES every request today (fail closed). |
| D0 No Additional Confirmation | A bounded, revocable grant lets operations inside its scope proceed without a further per-operation confirmation. Outside the grant D0 behaves exactly like D1. |

## Rules that the code enforces (each has a test, and the key ones a mutation check)
- Missing, corrupt, unsupported or revoked policy: every request is denied, even with full confirmation.
- Real operations are denied before the policy is read, in every state, also inside a valid D0 grant.
- Only `Origin::LocalHuman` can onboard, change the mode, create or revoke a grant, or revoke the policy. The MCP agent has no path: the MCP crate
  contains no policy symbol (`atm-mcp/tests/source_scan.rs`), and its tool list has no policy tool.
- Onboarding can choose D1 or D2 only. D0 needs a mode change with BOTH affirmative steps and no pre-checked box, and a grant needs them again.
- A grant is bounded: at most 8 hours, at most 5 operations, at most 8 catalog ids, at least one operation kind. It ends at its expiry second exactly.
- A mode change, or a grant revocation, starts a new epoch. The epoch only grows, also across a revocation of the whole policy and a new onboarding
  (`Revoked` keeps the last epoch). A grant of an older epoch is dead even if it is copied back.
- A clock that went backwards (now before the grant time) denies.
- A denied or out-of-scope request never uses up a grant.
- The stored text is closed and strict (`parse`): a duplicate or unknown key, a bad number, a grant outside its bounds, or a grant in a non-D0 mode is corrupt.

## What is wired
`InstallService::confirm` calls the policy gate right after the offer is consumed and before any other step. The in-memory default is D1, which is
what the flow always did, so existing behaviour is unchanged. A denial gives the refusal code `confirmation_policy_denied`, an audit row and no work.
`Update` counts as `Install` and `Uninstall` as `Remove` in a D0 scope.

## NOT built (stated, not hidden)
- No onboarding screen, no persistence of the policy, no D0 dialog, no grant dialog, no platform user verification. The default is in memory.
- No real authentication prompt. No real install or removal. D0 cannot reach the real machine.
- The gate states `real_operation: false` because it handles the synthetic flow only; real operations are closed by `production_adapter_not_enabled`.

## Cancellation, commit boundaries, rollback and recovery for FUTURE write-capable operations (defined here, not implemented)
Read-only MCP cancellation (CR-01) must not be copied: a cancelled read has no side effect, a cancelled write may.
1. Cancel before the commit boundary: allowed at any time; nothing was changed; the offer stays used; the person previews again.
2. The commit boundary is the single step that makes the first durable change (the first rename into the managed folder, after staging and
   verification). Before it, only staging files exist and the cancel removes them by their own verified identity.
3. After the boundary a cancel does not stop the operation: it completes or rolls back as one unit. The answer to the caller is the outcome,
   never "cancelled".
4. Rollback restores only what the operation itself created or displaced, checked by identity. If a rollback step cannot be verified the state
   is `Uncertain` and nothing is deleted or exchanged again (the CR-03 rule). The person is told, and the audit row says so.
5. Recovery at start-up: unfinished work is found from the journal, never guessed from file names; the same verified-identity rules apply.
6. A policy change (mode change, revocation) while an operation is in flight does not abort the operation after the boundary; it takes effect
   for the next request. A D0 grant is consumed at the decision, not at completion, so a crash cannot reuse it.
7. An MCP cancellation notification can never cancel or authorize a write; it only retires the MCP request that carried it.

## Limits found by the independent-style review (EGM design reviewer, 2026-12-19)
- D0 changes no behaviour today: `ConsentBook::confirm` already requires the acknowledgement, and the gate states `per_operation_native: true`.
  When a real dialog exists, that value MUST come from the dialog, or D0 and D1 collapse. Safe now; a risk for later phases.
- `Origin` and `D0Acknowledgement` are plain values: the two-step guarantee is only as strong as the future UI call sites. Not enforced by type.
- The stored text has no integrity protection; persistence (not built) must add it before a grant may be read from disk.
- A clock set back after the grant time but before its expiry extends the grant, still bounded by the 8-hour and 5-operation caps. A grant is spent at the
  decision, so a later `busy` refusal still uses it (by design: a crash cannot reuse it).
