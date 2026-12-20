# CI publication policy and workflow parity (round 3: R2-05 and R2-09)

Status of this file: written 2026-12-20 on the review branch. Nothing here is hosted-verified until the exact-SHA run in the handoff says so.

## 1. Publication policy (R2-05)

- SCOPE: every TRACKED workflow (four files). For `ci.yml` and `mcp-mvp-review.yml`, a pull request, a push to `development`, a push to `main` and a push
  to a review branch run NO step that uploads an artifact, makes a release, deploys, or builds the experimental jq-pilot executable.
  Two other workflows are outside this scope and are listed below as exceptions (EGM finding, owner decision needed).
- `ci.yml` has three upload steps (CONFIG-02C results, headless self-check output, the unsigned device-test binary with its SHA-256 file).
  Each runs only when `github.event_name == 'workflow_dispatch'` AND `inputs.publish_artifacts == true`. The input defaults to `false`.
  A pull request cannot set an input. A dispatch needs write access. The hash calculation and all verification steps run in every event.
- The experimental jq-pilot build and its upload (JQ-PILOT-NEXT-04) are REMOVED from `ci.yml`. Before this change, a push to `development`
  built the executable and uploaded it as an artifact. The jq-pilot feature is still linted and tested on Windows and refused on macOS. The
  owner's separate exact-source workflow is untouched and untracked. The jq allowance and the unlock are untouched.
- Required job names `windows-x64` and `macos-arm64` are unchanged. No ruleset is changed.
- C1 (round 3.1, was EXCEPTION 1): `atm-gov-02-ci-pilot.yml` (not part of #60; the owner ordered this change) no longer has a push trigger
  and no longer treats the text `[pilot-opt-in]` in a commit message as authority to run or to publish. Its only trigger is a manual
  `workflow_dispatch`, and its one upload additionally needs the dispatch input `publish_assessment_artifact` set to `true` (default `false`).
  The ECE assessment, the negative controls, the policy integrity checks and the pinned source verification are unchanged. The workflow was
  not run. The review-branch preflight (`mcp-mvp-review.yml`) used to refuse ANY change to this file; it now allows only this direction
  (must keep `workflow_dispatch`, must not regain `push`, `pull_request`, `pull_request_target`, `schedule` or `workflow_run`, must not use
  the marker outside comments).
- C2 (round 3.1, was EXCEPTION 2): `jq-pilot-exact-source-build.yml` is the owner's untracked workflow. It was not edited, renamed, moved,
  deleted, staged, committed or run. It is absent from the index and from `HEAD` (`CommittedTreeTests`), so it is absent from the candidate
  tree and from any tree that merges this branch. The scanner evaluates only the files that `git ls-files` lists (the committed tree) and
  prints the untracked workflow on a separate `LOCAL WORKSPACE HAZARD` line. That is a local workspace fact. It is NOT a defect of the
  product source, and this document does NOT call the workspace publication-free: the file uploads on a push to its own branch
  `ci/next13-jqpilot-exact-8abe0e6` only, and a person who runs a workflow from the workspace must keep that in mind.
- C7: besides `if:` conditions the scanner pins the tracked set of workflows (exactly four), forbids local actions and reusable workflows
  (`uses: ./...`), and pins the cache side effects: `ci.yml` has one cache step, `atm-gov-02-ci-pilot.yml` one, the review workflow none, and
  no cache permission is broadened. A cache write is a side effect that is NOT an artifact publication; it is listed, not hidden.
- Evidence: `tests/test_ci_publication_free.py` reads the workflow files, evaluates every `if:` condition for each event, and prints the matrix
  (`python tests/test_ci_publication_free.py --matrix`). It is a source-backed model of the conditions. It is NOT a GitHub run. The first real
  proof is the hosted run of the exact SHA, which has no upload step.

### Prospective side-effect matrix (from the evaluator, round 3.1)

| Event | ci.yml | mcp-mvp-review.yml | atm-gov-02-ci-pilot.yml | license-check.yml |
|---|---|---|---|---|
| pull_request -> development (also a draft PR) | no publishing step | does not run | does not run | does not run |
| push -> development | no publishing step | no publishing step | does not run | does not run |
| pull_request -> main | no publishing step | does not run | does not run | does not run |
| push -> main | no publishing step | no publishing step | does not run | no publishing step |
| push -> review/mcp60-s1-windows-v3 | does not run | no publishing step | does not run | does not run |
| push -> development with the old marker [pilot-opt-in] in the message | no publishing step | no publishing step | does not run | does not run |
| workflow_dispatch, publish_artifacts=false (default) | no publishing step | does not run | no publishing step | does not run |
| workflow_dispatch, every publish input set to true (manual) | PUBLISHES: 6 step(s) | does not run | PUBLISHES: 1 step(s) | does not run |

"does not run" means the workflow has no trigger for that event. "no publishing step" means that no upload, release, deploy or
jq-pilot build step has a true condition.

## 2. Desktop gates (R2-09)

- `tools/ci_verify.sh desktop` now demands named tests as `... ok` (`DESK_REQUIRED_ALL`, plus Windows, non-Windows and macOS lists) and an
  EXACT list of ignored tests, with multiplicity (`expect_ignored_exact`, no `sort -u`).
- The four ignored desktop tests are two classes. E2E class (run only by the `e2e` stage, hosted runner, disposable root):
  `e2e_export_writes_the_snapshot_for_the_mcp_reader`, `rt07_e2e_chain_2_desktop`. Helper class (started as a child process by a parent test, or
  by hand): `child_abort_during_consume`, `generate_synthetic_v4_fixture`. Any other ignored test, a missing one or a duplicate fails the stage.
- The MCP stage also demands the round-3 test names (`REQUIRED_EVERY`, `REQUIRED_WINDOWS`, and the new process test in `REQUIRED_SUP`).
- Evidence: `tests/test_ci_desktop_gates.py` proves that every required name exists in the source, that OS-specific names sit behind the
  matching `cfg`, that the ignored tests of the crate equal the two listed classes, and that the e2e stage runs the E2E class. The MCP names were
  also checked against real local test logs (default and `synthetic-e2e,supervised-tests`). The desktop gate was exercised only against a fake log
  (a duplicate ignored test was refused). The real desktop suite cannot be built on this computer (EL-02), so the desktop gate is NOT run until the hosted run.
- `--locked` and Tauri: `tauri build` has its own argument list. Its `--help` says that arguments after `--` go to the runner (`cargo` by
  default). The earlier build step had no `--locked`. Both workflows now run `npx tauri build --no-bundle --target <target> -- --locked`.
  This is based on the CLI help text. Whether the hosted run honours it is confirmed only by that run (a lock change would fail the build).

## 3. Permanent workflow versus review workflow

Both call the same `tools/ci_verify.sh` stages: preflight, advisory, desktop, mcp, mcp-evidence, e2e,
mcp-release, msrv, integrity. Steps that exist ONLY in `ci.yml` and are NOT verified by the review-branch run, because `ci.yml` triggers
only for `development` and `main`:

Round 3.1 final verification: these `ci.yml`-only steps are now REPEATED, with unchanged `run:` text, in `mcp-mvp-review.yml` (no upload, no cache, no new
permission; `tests/test_ci_permanent_parity.py` compares the text). They passed on both OS in runs 50607747605 (`60d89a3`) and 50612805969 (`f0bf5cf`). That is EQUIVALENT-STAGE evidence. It is NOT
an actual run of `ci.yml`:

- CONFIG-02C result gate (without its manual-only upload).
- Synthetic-pilot lint and test; jq-pilot lint and synthetic test (Windows); the macOS jq-pilot refusal check.
- B2, B3 and jq review package staging reproductions.
- Architecture check, headless `--self-check` with the cross-language audit contract, and the local SHA-256 (without upload).

Still NOT run: the `actions/cache` step, the upload steps, the actual `ci.yml` (workflow_dispatch not authorized), PR merge-tree CI, post-merge CI.

Steps that exist only in `mcp-mvp-review.yml`: the MSIX prototype probe (Windows). The Python contract run and the frontend steps exist in both.
Status of the permanent-only list: equivalent stages hosted-verified (run 50607747605); the permanent `ci.yml` itself is NOT. The permanent `ci.yml` is verified only after a PR or push event reaches
`development` or `main`, which the order forbids.

### Can the exact permanent `ci.yml` be run on the review branch without a PR? (round 3.1 research, nothing was dispatched)

Sources (GitHub Docs, "Events that trigger workflows", `workflow_dispatch`): "This event will only trigger a workflow run if the workflow
file exists on the default branch." and "Once a workflow has run at least once, you can dispatch it against any branch or tag via the GitHub
API or GitHub CLI."

Facts from this repository (read with `git show`): `ci.yml` on `main` has NO `workflow_dispatch` trigger (its `on:` is `push` and
`pull_request` only). `ci.yml` on the review branch declares `workflow_dispatch` (R2-05). The workflow `CI` was already run by earlier push
and PR events on other branches, so GitHub knows it. Whether GitHub then accepts a dispatch of the review-branch version while the default
branch version lacks the trigger is NOT verified (it needs a real dispatch, which is the only test). A dispatch would run the whole permanent
workflow on the review branch: both hosted OS jobs, the one cache step, and no upload (`publish_artifacts` defaults to false). That is a new
kind of action, a manual workflow run, and it was not authorized for this round. REQUEST FOR SEPARATE AUTHORIZATION: dispatch `ci.yml` on the
review-branch SHA with `publish_artifacts=false`, then read the run. Until the owner says yes, the distinction stays as follows:

- shared-stage verification: DONE on every push (`tools/ci_verify.sh` stages, identical text for both workflows);
- equivalent individual checks: DONE in runs 50607747605 and 50612805969 (copied steps, parity test). They are copies and do not prove that `ci.yml` itself runs;
- actual permanent workflow execution: NOT done;
- actual PR merge-tree CI: NOT done (no PR may be opened).
