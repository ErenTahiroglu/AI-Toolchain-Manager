# MVP C (#61) — MCP proposal bridge into the existing desktop install flow

Status: AUTHOR DOCUMENT (master order 2026-12-08, Phase 5). Not independently reviewed. Real installation and removal stay BLOCKED.

## 1. Chain

```
MCP host ── atm_install_proposal_v1 {id, operation} ──► atm-mcp (read-only)
            ◄── {target{catalogId,kind,catalogDataSha256,platform}, proposalDigest, status: BLOCKED, blockers[], canExecuteFromMcp:false}
person copies proposalDigest ──► ATM desktop, tool panel, "MCP öneri özeti (isteğe bağlı)"
desktop prepare_install {entryId, action, mcpProposalDigest}
   1. resolve entry + reviewed recipe + authenticated reference + plan (release supply: EMPTY -> INSTALL_NOT_AVAILABLE)
   2. mcp_proposal::check: recompute digest from the desktop's OWN catalog data, entry id, kind, platform, operation
      mismatch -> INSTALL_MCP_PROPOSAL_MISMATCH, no offer
   3. existing probe, one-time pilot rule, artifact check (install)
   4. preview content (+ mcpProposalDigest) -> preview digest; consent offer (256-bit id, 120 s, memory only) binds
      action, tool, version, platform, computer, recipe digest, artifact SHA-256, effects digest, plan id, preview digest, MCP digest
person confirms in the desktop (explicit acknowledgement + echoed preview digest) -> single-use grant (120 s)
   5. confirm: rebuild preview from scratch, re-check the MCP digest, freshness, Phase 3A approval, adapter lock, audit before effects
   6. existing transaction (synthetic recipes only in test / synthetic-pilot builds) -> receipt -> read-back -> state
```

The MCP side never sees the result: no result file exists and no additional read is authorized (limitation L-C-1).

## 2. What each side binds (master order 5.1)

| Field | Where bound |
|---|---|
| Exact catalog identity, kind | MCP proposal digest; desktop recomputation |
| Catalog data (provenance of the identity) | `catalogDataSha256` in the digest (seven `data/catalog-*.json` files, LF) |
| Platform | digest (`x86_64-pc-windows-msvc` / `other`) and consent binding (`windows-x64` / `macos-arm64`) |
| Operation | digest (`INSTALL` / `REMOVE`); `update` has no proposal (fails closed) |
| Version, reviewed recipe, artifact identity and digest, effects, manager-owned root, plan id | desktop preview + consent binding (existing) |
| Nonce, expiry | consent offer id (256 bits) + 120 s offer TTL + 120 s grant TTL (existing) |

The MCP proposal has no recipe, version or artifact because the MCP server has no supply. It cannot be "approved": it is always
`BLOCKED`, and `canExecuteFromMcp` is always false.

## 3. Threats and the tests that pin them

| Threat (master order 5.2 / 5.6) | Mechanism | Test |
|---|---|---|
| AI-generated confirmation | Confirmation exists only as an in-app action on a live offer; MCP has no command | `consent_tests`, no MCP write tool (source scan) |
| Replay | Offer removed on first use | `mcp_bridge_the_full_synthetic_chain_from_proposal_to_receipt_and_back` |
| Wrong target / version / platform / kind / catalog substitution | Digest recomputation at prepare AND confirm | `mcp_bridge_hostile_or_substituted_proposals_are_refused_before_any_offer` |
| Install approval reused for removal | Operation is in the digest and in the binding | same two tests |
| Expiry, cancellation, changed echo, no acknowledgement, restart | Existing consent book | `mcp_bridge_expiry_cancellation_changed_echo_and_restart_are_refused` |
| Release build | Empty supply refuses every real entry before the proposal matters | `mcp_bridge_the_release_supply_refuses_every_real_entry_even_with_a_matching_proposal` |
| Cross-crate drift | Shared vectors `atm-mcp/tests/fixtures/proposal/VECTORS.json` | `proposal_digest_matches_the_shared_vectors`, `the_desktop_digest_equals_the_shared_mcp_vectors` |
| Forged artifact, filesystem substitution, crash/recovery, audit failure, concurrency | Existing install flow and lifecycle (unchanged) | existing `install_flow_tests`, `install_flow_b2_tests`, `install_flow_b3_tests`, `lifecycle_tests` |

## 4. Removal boundary (5.4)

The bridge adds no removal capability. Removal goes through the existing adapter only for synthetic recipes in test builds. Real removal
stays blocked: the MCP proposal for `remove` always carries `REMOVAL_OWNERSHIP_GATES_UNRESOLVED` (#14).

## 5. Protected functionality (5.5)

Not touched: the jq pilot allowance and its digest, NEXT-13, the production adapter switch, WebView2 restrictions, package managers,
agent/project configuration. The supply in a release build is still empty.

## 6. What real installation acceptance still needs

1. A reviewed recipe supply and authenticated references (none in a release build).
2. A separate, written owner authorization for real execution.
3. Resolution of the #14 ownership/cleanup gates for removal.
4. Independent review of this bridge (Codex Red Team).
5. A decision on whether MCP should ever see the result (would need a new, separately reviewed read surface).
