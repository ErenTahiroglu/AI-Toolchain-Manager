# MVP C (#61) — MCP proposal bridge into the existing desktop install flow

Status: AUTHOR DOCUMENT (master order 2026-12-08, Phase 5). Not independently reviewed. Real installation and removal stay BLOCKED.

## 1. Chain

```
MCP host ── atm_install_proposal_v1 {id, operation} ──► atm-mcp (read-only)
            ◄── {schema, operation, target{catalogId,kind,catalogDataSha256,platform}, proposalDigest, status: BLOCKED, blockers[],
                 reviewedRecipe: null, artifact: null, canExecuteFromMcp: false, humanPath, layers}
person copies proposalDigest ──► ATM desktop, tool panel, "MCP öneri özeti (isteğe bağlı)"
desktop prepare_install {entryId, action, mcpProposalDigest}
   1. resolve entry + reviewed recipe + authenticated reference + plan (release supply: EMPTY -> INSTALL_NOT_AVAILABLE)
   2. mcp_proposal::check: the id must be in the embedded public catalog data (else NOT_PROPOSABLE: user entries, the jq pilot
      entry; synthetic-* ids only in test / synthetic-pilot builds), the database kind must equal the embedded kind, and the
      digest is recomputed from the desktop's OWN catalog data, entry id, kind, platform, operation
      any failure -> INSTALL_MCP_PROPOSAL_MISMATCH, no offer
   3. existing probe, one-time pilot rule, artifact check (install)
   4. preview content (+ mcpProposalDigest) -> preview digest; consent offer (256-bit id, 120 s, memory only) binds
      action, tool, version, platform, computer, recipe digest, artifact SHA-256, effects digest, plan id, preview digest,
      from_version (removal), MCP digest. A preview without a proposal keeps its earlier digest (field omitted when absent).
person confirms in the desktop (explicit acknowledgement + echoed preview digest) -> single-use grant (120 s)
   5. confirm (order in code): consent book -> per-tool busy guard -> resolve/probe -> one-time allowance re-check -> rebuild ->
      MCP re-check (untested defence in depth: its inputs are fixed for an offer's lifetime) -> freshness -> artifact re-read ->
      Phase 3A approval -> MANDATORY audit row (records the MCP digest) -> root/adapter/pilot reservation and adapter lock
   6. existing transaction -> receipt -> read-back -> state. The acting adapter exists in test, synthetic-pilot and jq-pilot
      builds; a jq-pilot build cannot carry a proposal for jq (NOT_PROPOSABLE).
```

The MCP side never sees the result: no result file exists and no additional read is authorized (limitation L-C-1).

## 2. What each side binds (master order 5.1)

| Field | Where bound |
|---|---|
| Exact catalog identity, kind | MCP proposal digest; desktop recomputation |
| Catalog data | `catalogDataSha256` in the digest = the desktop BUILD's embedded seven `data/catalog-*.json` files (LF). The id and kind are read from the desktop database row; the hash does not prove that row equals the embedded data (EGM P2-5). |
| Platform | digest (`x86_64-pc-windows-msvc` / `other`) and consent binding (`windows-x64` / `macos-arm64`) |
| Operation | digest (`INSTALL` / `REMOVE`); `update` has no proposal (fails closed) |
| Version, reviewed recipe, artifact identity and digest, effects, plan id | desktop preview + consent binding (existing) |
| Manager-owned root | not a bound field: the computer id is bound and checked against the root's computer id by the adapter; the preview shows whether the folder exists |
| Nonce, expiry | consent offer id (64 hex characters = two UUIDv4, 244 random bits) + 120 s offer TTL + 120 s grant TTL (existing) |
| MCP origin, after the fact | mandatory `approve`/`passed` audit row before the first change: `checkId = install-confirmation-mcp-proposal`, `evidenceDigest` = proposal digest (closed Phase 0 audit schema unchanged) |

The proposal itself has NO nonce and NO expiry, on purpose: a read-only, stateless MCP server cannot enforce either, and the digest
is a deterministic label over public inputs (anyone, including the person, can compute it). It proves nothing about who asked. It is
safe to replay because every use still needs a fresh, single-use, 120 s in-app confirmation of a desktop-built preview. If the owner
reads master order 5.1 as requiring a nonce/expiry ON the proposal, that is an open owner decision (OWNER_ACTIONS_REQUIRED O-8).
Platform: the MCP side reports only `x86_64-pc-windows-msvc` or `other`; every other build target collapses to `other` (EGM P3-4).
The exact desktop platform is bound separately in the consent binding.

The MCP proposal has no recipe, version or artifact because the MCP server has no supply. It cannot be "approved": it is always
`BLOCKED`, and `canExecuteFromMcp` is always false.

## 3. Threats and the tests that pin them

| Threat (master order 5.2 / 5.6) | Mechanism | Test |
|---|---|---|
| AI-generated confirmation | Confirmation exists only as an in-app action on a live offer; MCP has no command | `consent_tests`, no MCP write tool (source scan) |
| Replay | Offer removed on first use | `mcp_bridge_the_full_synthetic_chain_from_proposal_to_receipt_and_back` |
| Wrong target / platform / kind / catalog-data substitution | Digest recomputation at prepare (confirm re-check is defence in depth: the inputs cannot change inside one process except `kind`) | `mcp_bridge_hostile_or_substituted_proposals_are_refused_before_any_offer` |
| Wrong version / recipe / artifact | NOT the digest (it has none): the existing preview digest and consent binding | existing `install_flow_tests` freshness tests |
| Install approval reused for removal | Operation is in the digest and in the binding | INSTALL-for-removal: full-chain test; REMOVE-for-install: hostile test |
| Proposal for an id no MCP server can name (jq pilot, user entry) | NOT_PROPOSABLE | `mcp_proposal_tests::the_check_is_closed` |
| Expiry, cancellation, changed echo, no acknowledgement, restart | Existing consent book | `mcp_bridge_expiry_cancellation_changed_echo_and_restart_are_refused` |
| Release build | Empty supply refuses every real entry before the proposal matters | `mcp_bridge_the_release_supply_refuses_every_real_entry_even_with_a_matching_proposal` |
| Cross-crate drift | Shared vectors `atm-mcp/tests/fixtures/proposal/VECTORS.json` (one entry, `graphify`; a kind drift for another entry would fail SAFE as a false refusal, EGM P3-3) | `proposal_digest_matches_the_shared_vectors`, `the_desktop_digest_equals_the_shared_mcp_vectors` |
| Forged artifact, filesystem substitution, crash/recovery, audit failure, concurrency | Existing install flow and lifecycle (same functions; the existing suites use the no-proposal path) | existing `install_flow_tests`, `install_flow_b2_tests`, `install_flow_b3_tests`, `lifecycle_tests` |

### Evidence level (EGM P2-4)

The success chain test uses a digest that the DESKTOP computes for the synthetic tool `synthetic-hello`. That id is not in the public
catalog, so `atm_install_proposal_v1` would answer `ATM_UNKNOWN_CATALOG_ID` for it; for every real id the release supply refuses the
preview first. No real MCP output has ever reached a confirmable offer, in any build. The cross-process equality of the two digest
functions rests on the shared vectors, not on a round trip.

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
6. Optionally: a check that the resolved database row equals the embedded catalog entry, and vectors for every catalog id.

## 7. Review record

EGM native design reviewer (fresh context), 2026-12-08: no P0/P1. Applied: P2-1 (version row), P2-2 (audit row), P2-3 (no proposal
nonce/expiry stated + owner decision), P2-4 (evidence level), P2-5 (catalog claim), P3-1 (UI note decodes the proposal and says it
is not a safety check), P3-2 (field cleared after each use; trim before length), P3-4 (platform collapse stated). Recorded, not
applied: P3-3 (vectors for every id). EGM native accuracy reviewer: no P0/P1; code questions (byte equality, file order, re-check
order, test APIs and codes) confirmed. Applied: F1 (version row, re-check marked untested), F2 (NOT_PROPOSABLE for ids outside the
embedded data incl. the jq pilot entry; database kind must equal embedded kind), F3 (244 random bits), F4 (confirm order), F5
(from_version, root), F6 (response shape), F8 (wording). This is an author-side review, not the independent Red Team.
