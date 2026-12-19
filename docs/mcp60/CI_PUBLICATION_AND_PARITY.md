# CI publication policy and workflow parity (round 3: R2-05 and R2-09)

Status of this file: written 2026-12-20 on the review branch. Nothing here is hosted-verified until the exact-SHA run in the handoff says so.

## 1. Publication policy (R2-05)

- SCOPE: `ci.yml` and `mcp-mvp-review.yml` only. For these two files, a pull request, a push to `development`, a push to `main` and a push
  to a review branch run NO step that uploads an artifact, makes a release, deploys, or builds the experimental jq-pilot executable.
  Two other workflows are outside this scope and are listed below as exceptions (EGM finding, owner decision needed).
- `ci.yml` has three upload steps (CONFIG-02C results, headless self-check output, the unsigned device-test binary with its SHA-256 file).
  Each runs only when `github.event_name == 'workflow_dispatch'` AND `inputs.publish_artifacts == true`. The input defaults to `false`.
  A pull request cannot set an input. A dispatch needs write access. The hash calculation and all verification steps run in every event.
- The experimental jq-pilot build and its upload (JQ-PILOT-NEXT-04) are REMOVED from `ci.yml`. Before this change, a push to `development`
  built the executable and uploaded it as an artifact. The jq-pilot feature is still linted and tested on Windows and refused on macOS. The
  owner's separate exact-source workflow is untouched and untracked. The jq allowance and the unlock are untouched.
- Required job names `windows-x64` and `macos-arm64` are unchanged. No ruleset is changed.
- EXCEPTION 1: `atm-gov-02-ci-pilot.yml` (not part of #60) has one upload. It runs for a manual dispatch, or for a push to `development`
  whose head commit message holds `[pilot-opt-in]`. It never runs for a pull request. The marker is text in a commit message, so a person who
  can land a commit on `development` can start it. It was NOT changed here (it is another feature). OWNER DECISION: remove the push trigger, or
  accept it. The matrix shows it as PUBLISHES for the marker event.
- EXCEPTION 2: `jq-pilot-exact-source-build.yml` is the owner's untracked workflow. It uploads on a push to its own branch
  `ci/next13-jqpilot-exact-8abe0e6` only, and is not on this branch. It is not scanned or changed here.
- Evidence: `tests/test_ci_publication_free.py` reads the workflow files, evaluates every `if:` condition for each event, and prints the matrix
  (`python tests/test_ci_publication_free.py --matrix`). It is a source-backed model of the conditions. It is NOT a GitHub run. The first real
  proof is the hosted run of the exact SHA, which has no upload step.

### Prospective side-effect matrix (from the evaluator)

| Event | ci.yml | mcp-mvp-review.yml | atm-gov-02-ci-pilot.yml | license-check.yml |
|---|---|---|---|---|
| pull_request -> development (also a draft PR) | no publishing step | does not run | does not run | does not run |
| push -> development | no publishing step | no publishing step | no publishing step | does not run |
| pull_request -> main | no publishing step | does not run | does not run | does not run |
| push -> main | no publishing step | no publishing step | does not run | no publishing step |
| push -> review/mcp60-s1-windows-v3 | does not run | no publishing step | does not run | does not run |
| push -> development with the marker [pilot-opt-in] | no publishing step | no publishing step | PUBLISHES: 1 step(s) | does not run |
| workflow_dispatch, publish_artifacts=false (default) | no publishing step | does not run | PUBLISHES: 1 step(s) | does not run |
| workflow_dispatch, publish_artifacts=true (manual) | PUBLISHES: 6 step(s) | does not run | PUBLISHES: 1 step(s) | does not run |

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

- CONFIG-02C result gate and its (now manual-only) upload.
- jq-pilot feature lint and test (Windows) and the macOS refusal check.
- B2, B3 and jq review package staging reproductions.
- Headless `--self-check` of the built binary and the cross-language audit contract.
- The device-test binary hash step.

Steps that exist only in `mcp-mvp-review.yml`: the MSIX prototype probe (Windows). The Python contract run and the frontend steps exist in both.
Status of the permanent-only list: NOT hosted-verified on this branch. The permanent `ci.yml` is verified only after a PR or push event reaches
`development` or `main`, which this order forbids. The owner decides whether a later dispatch run of `ci.yml` on the review branch is wanted.
