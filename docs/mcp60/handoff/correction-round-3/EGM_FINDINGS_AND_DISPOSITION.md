# Round 3: findings of the fresh EGM reviewers, with their disposition

Three fresh EGM reviewers read the corrected boundaries on 2026-12-20 (read only, no tests run by them). No P1. This table says what was
fixed in this round and what stays OPEN. An OPEN item is a real limit, not a hidden one.

| # | Boundary | Sev | Finding (short) | Disposition |
|---|---|---|---|---|
| S1 | session `reject` | P2 | A malformed frame that reuses a retired or cancelled id can still get a rejection. | OPEN. A new frame with a retired id is a new request in JSON-RPC. Not pinned by a test yet. |
| S2 | `init_id` | P3 | `init_id` is set at admission only. | OPEN (deferred). |
| S3 | cancel test | P3 | The unknown-or-finished cancel test sends cancel and reuse in one burst. | OPEN (test gap). |
| S4 | watchdog test | P3 | The R2-02 process test sends no input. | OPEN (test gap). |
| S5 | writer start | P3 | Writer thread start failure is swallowed (`let _ =`). Every answer then fails closed. | OPEN. Same class as R2-02, not fixed. |
| N1 | Windows publish | P2 | The owner/DACL check of the final file runs after the old record was deleted. A failed check leaves no good record. | OPEN. Fix: check the staged file before publish. Needs a hosted compile cycle. |
| N2 | macOS retention | P2 | Normal re-exports keep one file each. After 32 the export is refused until a person cleans up. | OPEN by design (no deletion by name); needs a person-run cleanup or a handle-bound cleaner. |
| N3 | module doc | P2 | `mcp_snapshot.rs` module text still describes the old flow. | OPEN (doc). |
| N4 | rollback window | P3 | Check and rollback exchange are two steps. `Replace` rollback has a residual window. | OPEN. "moves nothing" holds only without a third change in that window. |
| N5 | Windows verify | P3 | `verify_file_owner_only` does not compare identity or kind. | OPEN. |
| N6 | e2e guard claim | P3 | "no second lookup" is stronger than the code. | OPEN (reword). |
| N7 | e2e identity | P3 | Inode only, no device. | FIXED: `stat` device:inode with fallbacks. |
| N8 | recovery doc | P3 | Per-OS folder path missing; macOS `stage-*` not named. | OPEN (doc). |
| N9 | retained count | P3 | `TooLarge` maps to a misleading message; foreign names count. | OPEN. |
| N10 | DACL form | P3 | The accepted file-DACL text is a measured form. A different hosted ACL layout fails closed. | OPEN. The hosted `E2E_EXPORT` step is the only evidence. |
| C1 | other upload | P2 | `atm-gov-02-ci-pilot.yml` uploads on a push to `development` with a commit-message marker. | OPEN, OWNER DECISION. Documented as an exception. |
| C2 | owner workflow | P2 | `jq-pilot-exact-source-build.yml` is untracked and skipped by the scan. | OPEN. Documented. |
| C3 | doc scope | P2 | The doc claimed too much. | FIXED (scoped to two files). |
| C4 | T8 claim | P2 | "removes the false claim" was too strong. | FIXED (reworded; engine unchanged). |
| C5 | parity lists | P3 | Two list errors. | FIXED. |
| C6 | evaluator | P3 | Boolean versus string comparison differs from Actions. | FIXED (refuses to guess). |
| C7 | patterns | P3 | Pattern list too narrow; `actions/cache` saves on every PR. | PARTLY FIXED (patterns widened). The cache is NOT changed. |
| C8 | T8 tests | P3 | Imported names, ordering and sub-folders not scanned. | OPEN. |
| C9 | gate tests | P3 | Required names proven as `fn name(` only. | OPEN. |
| C10 | MSIX | P3 | `makeappx` search throws; exit check uses pipes; `kill_attempted`. | FIXED (SilentlyContinue, `poll()`, honest kill flag). The `$work` refusal is defensive only (the name has a fresh GUID). |
