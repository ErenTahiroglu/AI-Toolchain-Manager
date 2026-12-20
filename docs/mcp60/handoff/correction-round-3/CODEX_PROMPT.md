# Prompt for the focused independent review (do not start it before the owner says so)

Scope: branch `feat/mcp60-s1-readonly-stdio`, review remote `review/mcp60-s1-windows-v3`, candidate `f0bf5cf50c40403df15bcec298a9d1f4ba0e3063` (plus a later docs-only commit), hosted run 50612805969 (earlier `60d89a3`, run 50607747605) (final verification; earlier Round 3.1 candidate `416f8e7c`, run 50559802758; the Round 3 candidate was `647af0e7`, run 50543109070).
Read first: `docs/mcp60/handoff/correction-round-3/ROUND_3_1_RECONCILIATION.md`, then `README.md` and `EGM_FINDINGS_AND_DISPOSITION.md`.

You MUST use all five tools and keep an honest ledger of what you used: Superpowers, EGM, Fastsh, Graphify, Codebase Memory MCP. Refresh Graphify and Codebase Memory against the exact commit. Do not claim a tool you did not use.

Task: check ONLY R2-01..R2-10 and the T8 isolation. Do not restart the architecture. Do not reopen accepted mechanisms without a regression.
For each R2 item, decide: closed, closed with limit, or open. Re-check N1, N2, N3, N5, N9, S1..S5, C1, C2 as reconciled in `ROUND_3_1_RECONCILIATION.md` and say if each blocks integration. N2 on macOS (changed evidence) is an open OWNER decision, not a defect to hide.
Check these especially: (1) a cancelled id can never get a late answer or a rejection; (2) no PR or push can upload or build the jq-pilot executable, including other workflows; (3) the macOS retention limit and the Windows order 4a, 4b, 4v, 4c with its rollback claims; (3a) the S1 rule per protocol version and the cancelled-id window (1,024): the author claims a protocol-tolerance limit, NOT a response-ownership defect (section 7.3 of the reconciliation file); try to break that with a forgotten or pending cancelled id; (3b) the permanent-only stages are EQUIVALENT copies (`tests/test_ci_permanent_parity.py`), not a run of `ci.yml`: say if the copy can drift or hide a gap; (4) the disposable-root cleanup; (5) the capability value; (6) the MSIX removal by full name; (7) the gate wording of T8.
Forbidden: merge, push to main or development, open a pull request, publish artifacts, real install or removal, change any OS security setting, send private data to an outside service.
Verdict words: `ATM_MCP_ROUND3_INDEPENDENT_ACCEPTED`, `..._ACCEPTED_WITH_LIMITS`, or `..._CHANGES_REQUIRED`. Give separate statuses as in section 13 of the handoff.
