# Owner-only remaining steps (remediation Phase 9, item 11)

The author did not do any of these. Each step needs the owner's own decision, account, device or authority.

| # | Step | Why only the owner | Where it is described |
|---|---|---|---|
| 1 | Start the independent Codex correction review with `CODEX_CORRECTION_REVIEW_PROMPT.md`. | The order says the author must not start it. | this folder |
| 2 | Decide integration: merge `review/mcp60-s1-windows-v3` into `development` (then `ci.yml` runs the new MCP steps for the first time). | The author never pushes or merges to `development` or `main`. | `CI_EVIDENCE.md` |
| 3 | Windows delivery: open a Microsoft Store individual developer account (storedeveloper.microsoft.com), verify identity (ID + selfie), accept the agreement, reserve a name, upload the MSIX, pass certification. Eligibility for an individual in the owner's country is not stated by Microsoft; the sign-up page decides. | Account, identity and agreement are the owner's. 0 USD. | `docs/mcp60/DELIVERY_ZERO_COST_RESEARCH.md` §5 |
| 4 | macOS M4: build from source and test with a host (procedure in the research document §4). | Physical device. | `DELIVERY_ZERO_COST_RESEARCH.md` §4 |
| 5 | Real host smoke with the new binary (Claude Code / Codex), with a session-only config. | Host account and device; the binary is unsigned and SAC may refuse it on the owner's PC (record, never bypass). | `docs/mcp60/MCP_PACKAGING_AND_HOST_SETUP.md` |
| 6 | Allow a temporary downloadable CI artifact of the release binary, if wanted for step 5. The author prepared nothing for upload. | The order requires an owner request before any artifact publication. | `CI_EVIDENCE.md` (MCP_RELEASE lines give the SHA-256) |
| 7 | RT-08: choose a trusted confirmation surface (D1 native dialog, D2 + Windows Hello/Touch ID, or D3 keep in-app) before any real operation. | Material security decision. | `docs/mcp60/RT08_TRUSTED_CONFIRMATION_RESEARCH.md` §6 |
| 8 | RT-07: decide whether a shipped build may ever write the proposal status record (today: test builds only). | New runtime behaviour in the real profile. | `docs/mcp60/RT07_PROPOSAL_STATUS_DESIGN.md` §2.1 |
| 9 | Keep #59, #60 and #61 open or close them after the review. | Issue state is the owner's. | – |
