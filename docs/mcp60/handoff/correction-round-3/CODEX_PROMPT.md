# Prompt for the focused independent review (do not start it before the owner says so)

Scope: branch `feat/mcp60-s1-readonly-stdio`, review remote `review/mcp60-s1-windows-v3`, candidate `647af0e725f4302a82e36a1929953df6d8e41564`, hosted run 50543109070.
Read first: `docs/mcp60/handoff/correction-round-3/README.md` and `EGM_FINDINGS_AND_DISPOSITION.md`.

You MUST use all five tools and keep an honest ledger of what you used: Superpowers, EGM, Fastsh, Graphify, Codebase Memory MCP. Refresh Graphify and Codebase Memory against the exact commit. Do not claim a tool you did not use.

Task: check ONLY R2-01..R2-10 and the T8 isolation. Do not restart the architecture. Do not reopen accepted mechanisms without a regression.
For each R2 item, decide: closed, closed with limit, or open. Re-check the open EGM P2 items N1, N2, N3, S1, C1, C2 and say if each blocks integration.
Check these especially: (1) a cancelled id can never get a late answer or a rejection; (2) no PR or push can upload or build the jq-pilot executable, including other workflows; (3) the macOS retention limit and the Windows publish-then-verify order; (4) the disposable-root cleanup; (5) the capability value; (6) the MSIX removal by full name; (7) the gate wording of T8.
Forbidden: merge, push to main or development, open a pull request, publish artifacts, real install or removal, change any OS security setting, send private data to an outside service.
Verdict words: `ATM_MCP_ROUND3_INDEPENDENT_ACCEPTED`, `..._ACCEPTED_WITH_LIMITS`, or `..._CHANGES_REQUIRED`. Give separate statuses as in section 13 of the handoff.
