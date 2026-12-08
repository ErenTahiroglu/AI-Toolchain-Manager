# Workspace migration receipt (Phase 0, 2026-12-08) — sanitized

Public version. The full receipt with local paths and file hashes stays in the owner's local evidence folder (git-ignored).

| Item | Result |
|---|---|
| Repository | id 1413039335 (one Git common directory) |
| Pre-state | origin/main `ecf4cea4`, origin/development `0fa04d8d`, origin/review/mcp60-s1-windows-v3 `9dbf1527` |
| Rulesets | ATM-MAIN-REQUIRED-CI and ATM-TIER-0-HISTORY-PROTECTION active; not changed |
| Backup | All-refs bundle, tracked-change patch and copies of untracked files, with a manifest and SHA-256 list. Recovery test: PASS. |
| Local WIP | Local-only branch `wip/dev-checkout-2026-12-08` = `235bff4` (parent `0fa04d8`). Its diff equals the backup patch. Never pushed. |
| MCP worktree | Clean (only ignored build output), no running process, no host config reference → removed with plain `git worktree remove` (no force). Its branch is kept. |
| Canonical folder | On `feat/mcp60-s1-readonly-stdio`, tracking `origin/review/mcp60-s1-windows-v3`. Pushes are fast-forward only. |
| Owner untracked files | Left in place, unchanged, never staged (explicit-path staging only) |
| NEXT-13 worktrees R4/R5/R6 | Untouched (`759ab977` / `4653a3a3` / `79bf8272`) |
| jq-pilot folder | Untouched (empty) |
| Protected branches | No push to main or development; no merge; no force push; no history rewrite |
| Exceptions | None |
