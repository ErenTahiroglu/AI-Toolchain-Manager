# atm-mcp (S1 prototype): read-only stdio MCP server

**Status (RT-12 correction, 2026-12-09): PROTOTYPE, CI-verified on the review branch only.** The package is built and its full test
suite runs on GitHub-hosted Windows x64 and macOS arm64 runners (`.github/workflows/mcp-mvp-review.yml`). The author builds and tests it
locally on Windows x64 (the desktop crate `src-tauri` cannot be built on that machine: a build script is refused with os error 5, cause
undetermined, so desktop tests run only on the hosted runners), it is not independently accepted, no real MCP host was
used with it, and it is not a release: the binary is unsigned and no artifact is published. Version `0.3.0` (CR-05: the default build offers six tools; `atm_proposal_status_v1` is withheld,
`docs/mcp60/MCP_PROPOSAL_STATUS_WITHHELD.md`; earlier: the status tool v1 → v2 break, `docs/mcp60/MCP_STATUS_V1_TO_V2_MIGRATION.md`). This is a standalone package: not a workspace member, no `src-tauri` dependency, no GUI.

What needs the desktop GUI: the catalog tools, the runtime status and the proposal tool work without it. `atm_checkpoint_summary_v2` needs
a person to run the CI assessment in the desktop app and press its export button. `atm_proposal_status_v1` is NOT part of the default build (CR-05): it exists only in the CI-only
feature `synthetic-e2e`, which is a compile error in release builds. Local install state is never observed
by MCP (`NOT_OBSERVED`); the 24 catalog records are embedded source declarations.

It is an interface proof only. It does **not** provide real ATM install state, a database, or a real ECE verification, and it does not close #60.

**S2-C2 (2026-12-08, author side, CI-verified only on the review branch; not independently reviewed).** The server now reads exactly ONE
fixed local file: the checkpoint snapshot that the ATM desktop app writes when a person presses its explicit export button
(`docs/mcp60/C1B_C2_STORAGE_AND_TRUST_CONTRACT.md`). `src/snapshot_reader.rs` is the only file with a file API or `unsafe`; it never writes,
lists, renames or deletes. RT-02: it reads no environment variable (the location comes from the process token on Windows and the user
database on macOS), and it opens every folder and the file relative to the handle of the checked parent, so a replaced folder cannot
redirect it. The snapshot is an UNATTESTED same-user file: any program of the same
user can write it. In the CI-only feature `synthetic-e2e` (never default, a compile error in release builds) RT-07 adds ONE more fixed file in the same
folder: the desktop's latest proposal status record (`atm_proposal_status_v1`). A default build reads exactly ONE fixed file, read only.

## What it does
A locally spawned stdio child. One JSON-RPC message per stdout line. It embeds the public catalog (`data/catalog-*.json`, 24 entries) with
`include_str!` and exposes six closed, versioned, read-only tools in the default build (a seventh, `atm_proposal_status_v1`, exists only in the CI test build, see below):

| Tool | Result |
|---|---|
| `atm_catalog_search_v1` | `query` (1–64 chars: letters, digits, space, `.`, `-`, `_`), optional `kind`, `limit` 1–10. Sorted by id, at most 10. |
| `atm_catalog_get_v1` | Exact id (`^[a-z0-9][a-z0-9-]{0,63}$`). Allowlisted metadata only. |
| `atm_runtime_status_v2` | Static capability facts (replaces v1, decision D-C2-01). No path, user, environment value, process or live ATM state. The `fileRead` fact is true for the build that states it (R2-06): `ONE_FIXED_EVIDENCE_FILE_READ_ONLY` in the default build (six tools), `TWO_FIXED_EVIDENCE_FILES_READ_ONLY` only in the `synthetic-e2e` test build (seven tools). |
| `atm_checkpoint_summary_v1` | Unchanged: validates commit/run/attempt; always `NOT_ASSESSED` + `LIVE_VERIFICATION_NOT_AVAILABLE_IN_MCP_V1`. |
| `atm_checkpoint_summary_v2` | Reads the one desktop-exported snapshot and validates it with the C0 rules (`src/snapshot.rs`): `DESKTOP_REPORTED` with the ECE report copied unchanged, or `NOT_ASSESSED` with one closed reason. No ECE call, no network. |
| `atm_install_proposal_v1` | MVP C (#61) safe part: `id` + `operation` (`install`/`remove`). A typed, digest-bound proposal; always `BLOCKED` with closed blockers, `canExecuteFromMcp: false`, no recipe/artifact/path/command. It cannot approve or execute anything. |
| `atm_proposal_status_v1` (feature `synthetic-e2e` ONLY; absent from the default build, CR-05) | RT-07: `proposalDigest` (64 lower-case hex). Reads the desktop's LATEST proposal status record (second fixed file in the same owner-only folder, same reader) and reports it as `DESKTOP_REPORTED` (closed fields: selector, plan reference, operation id, outcome, closed code, rollback status, receipt digest) or `NOT_ASSESSED` with one closed reason. Same-user forgeable; not evidence and not an authorization. In this build the desktop writes the record in test builds only. See `docs/mcp60/RT07_PROPOSAL_STATUS_DESIGN.md`. |

Every result has three separate layers: `sourceDeclaration: PRESENT`, `machineObservation: NOT_OBSERVED` (v2 checkpoint: `DESKTOP_REPORTED_UNATTESTED`
when it reports), `humanDecision: NOT_RECORDED`. No top-level value means accepted, installed, verified, reviewed or authorized; a v2 report may
carry ECE's own values (for example `VERIFIED_PASS`) inside `observation.report`; only `machineCiSummary: REPORTED_PASS` is a reported pass,
and it is still an unattested same-user file that can describe a historical run and is not withdrawn by a later assessment. Free caller
text is never echoed. Echoed values (RT-12 correction of "never echoed"): the JSON-RPC request id (bounded by the 16 KiB frame cap); the
accepted, validated `binding` (`commitSha`, `runId`, `runAttempt` in checkpoint v1/v2; `proposalDigest` in the proposal status tool);
and an accepted catalog id inside get and proposal results.
Output caps: 16 / 8 / 2 / 2 / 4 / 2 / 2 KiB.
Arguments are limited to 1 KiB. `readOnlyHint` etc. are advisory host hints, not operating-system protection.

Protocols: 2026-07-28, 2025-11-25, 2025-06-18 (via `rmcp =3.9.0`, features `server` + `transport-io` only). Handshake, `server/discover`,
era selection and dispatch are rmcp's. See `GUARD_AUDIT.md` for the wire guard that adds duplicate-key rejection and a 16 KiB frame cap.

## Not in this package
No listener, HTTP, SSE, auto-start, GUI, database, file write, child process, ambient credential, ECE call, `.mcp.json` reader,
install/remove, host configuration write. File read: only the two fixed-file reads described above. Environment read: none.

## Files outside `atm-mcp/` that it reads (compile-time inputs; never edited)
`data/catalog-seed.json`, `data/catalog-candidates-{1b,c01,c02,c03,c04,c05}.json` (embedded), and for parity tests only:
`src-tauri/src/catalog.rs`, `src-tauri/src/ece_ci.rs`, `src-tauri/src/ece_ci_live.rs`, `.github/ece/atm-ci-two-runner-v1.json`,
`src-tauri/tauri.conf.json`, `src-tauri/src/mcp_snapshot.rs`, `src-tauri/src/managed_fs_windows.rs`, `src-tauri/src/lib.rs` (S2-C2 location parity).
Relative paths must stay exactly as in the repository (`include_str!("../../...")`).

## Test-to-case map (T01–T25 of the Phase 0 report)
| Case | Test(s) | Where |
|---|---|---|
| T01 modern discover | `t01_modern_discover` | tests/protocol.rs |
| T02 modern list/call, no discover | `t02_modern_list_and_call_without_discover` | protocol.rs |
| T03 legacy 2025-06-18 (Codex default) | `t03_legacy_initialize_2025_06_18_codex_default` | protocol.rs |
| T04 legacy 2025-11-25 | `t04_legacy_initialize_2025_11_25` | protocol.rs |
| T05 legacy 2024-11-05 (expects 2025-11-25) | `t05_legacy_initialize_2024_11_05_is_answered_with_2025_11_25` | protocol.rs |
| T06 `-32022` | `t06_modern_unsupported_version_gets_minus_32022` | protocol.rs |
| T07 `-32602` missing/partial `_meta` | `t07_modern_request_with_missing_or_partial_meta_is_invalid_params` | protocol.rs |
| T08 era mixing | `t08a_...`, `t08b_modern_request_then_initialize_then_requests`, `t08c_initialize_then_modern_request_with_complete_and_partial_meta` (expected outcomes cited from rmcp source) | protocol.rs |
| T09 malformed/odd frames | `t09_malformed_and_odd_frames_do_not_disturb_the_process` | protocol.rs |
| T10 duplicate keys at the wire | `t10_duplicate_keys_at_envelope_and_nested_arguments` (raw bytes, escapes built at run time), `t10b_rejected_frames_in_a_burst_with_eof_are_answered_exactly_once`; unit tests in `src/guard.rs` (escaped/plain/PASS, cancellation, short write, EOF, oversized) | protocol.rs, guard.rs |
| T11 huge / deep frames | `t11_oversized_deep_and_huge_frames` | protocol.rs |
| T12 unknown tool / case / extra keys | `t12_unknown_tool_case_variant_and_extra_argument_keys` | protocol.rs |
| T13 invalid types and ranges | `t13_invalid_types_and_ranges` | tests/tools.rs |
| T14 unknown id | `t14_unknown_catalog_id` | protocol.rs |
| T15 poisoned text | `t15_poisoned_text_is_cleaned_capped_and_labeled` | tools.rs |
| T16 fake PASS | `t16_fake_pass_fields_are_refused_and_never_echoed` (wire), `t13` (unit) | protocol.rs |
| T17 checkpoint NOT_ASSESSED | `t17_checkpoint_is_always_not_assessed` | protocol.rs |
| T18 no positive trust | `t18_no_positive_trust_value_in_any_output` | tools.rs |
| T19 secret/path redaction | `t19_environment_secret_and_working_paths_never_appear_in_output` | tests/process.rs |
| T20 stdout purity | `t20_stdout_is_only_json_rpc_and_stderr_is_quiet`, `t20b_stdout_discipline...` (static) | process.rs, source_scan.rs |
| T21 EOF/repeat/cancel | `t21a`, `t21b1`–`t21b3` (unfinished frame via `send_raw_no_newline`, valid frame without newline, finished malformed line), `t21c`–`t21e` | process.rs |
| T22 no writes | `t22_server_writes_nothing...`, `t22b_...`, `t22c_no_forbidden_apis...` (static) | process.rs, source_scan.rs |
| T23 parity | four `t23_*` tests | tests/parity.rs |
| T24 deterministic + caps | `t24_deterministic_and_within_size_caps` | tools.rs |
| T25 repository boundary | `#[ignore]` placeholder; checked with `git status`/`cargo metadata` in the worktree | source_scan.rs |

Additional (P3 output schemas; run in CI since S2): `output_schema_accepts_every_real_success_output`, `output_schema_accepts_every_real_error_output_and_every_closed_error_shape`, `output_schema_rejects_representative_wrong_shapes`, `output_schemas_are_closed_object_schemas_with_a_success_and_an_error_alternative`, `output_schema_bounds_hold_for_the_embedded_catalog`, `input_schemas_are_unchanged_by_the_output_schema_work` (all in tests/tools.rs). Also: `status_build_target_requires_windows_x64_msvc`, `build_target_cfg_requires_target_env_msvc`, `deprecated_rmcp_server_info_alias_is_not_used`, `turkish_queries_work...`, `utf8_turkish_query_travels...` (Unicode/Windows encoding), manifest/lock checks, guard structure checks.

## Output schemas (P3, source-only): declarations, not proof
- Each tool declares a closed `outputSchema`: the root is an object schema with exactly two alternatives (`oneOf`: the success shape, or the
  closed error shape `atm.mcp.error.v1`), and every nested object has `additionalProperties: false`. Types, constants, enums, patterns,
  `maxLength`, `maxItems` and nullable fields were written from the constructors in `src/tools.rs` (`search`, `get`, `status`, `checkpoint`,
  `error_value`), not from the earlier schema. `humanPath` (checkpoint), `repository` and `sourceSnapshot` (get) are now listed as required
  because the handlers always emit them. No field is declared that a handler does not emit.
- A schema is a **declaration for the host**. `rmcp` does not validate server output against it, and this server does not validate its own
  output at run time. Input arguments are still checked explicitly in `src/tools.rs` (`check_args`, `parse_query`, ...) because the pinned
  SDK's default tool lookup can bypass input-schema validation. The four tool names, input schemas and result meanings are unchanged.
- Two bounds are not enforced by the runtime and hold only for the embedded data: `compatibility.maxItems = 8` (platforms x surfaces; the data
  has at most 6 rows per entry and no duplicate pair) and `limitations.maxItems = 7`. A test asserts both against all 24 entries.
- Tests (`output_schema_*` in `tests/tools.rs`): real outputs of all four tools, and every error code with every fixed field name, are checked
  against the declared schemas with a small in-test validator (no new dependency; it panics on any keyword or pattern it does not implement),
  and the listed wrong shapes must be rejected. These tests run in the review CI on both runners.
- RT-10: the v2 success shape is itself a pair of closed objects. `DESKTOP_REPORTED` has `reason: null`, an `observation` and
  `machineObservation: DESKTOP_REPORTED_UNATTESTED`; `NOT_ASSESSED` has one closed `reason`, `observation: null` and `NOT_OBSERVED`. Every
  report value is one of the closed C0 values. The relations inside a report (outcome, error, provider failure, blocking classes) are
  checked at run time by C0 only, not in the schema.
- Location (RT-12): the desktop writes the export, and the server reads it, in the per-user local folder of the desktop identifier. If the
  desktop runs with `ATM_DATA_DIR` (a test and CI isolation setting), its export goes to that folder instead and this server never sees it
  (`NOT_ASSESSED`, `NO_SNAPSHOT`). The server has no override.
- Not claimed: that any host validates or uses these schemas, or that a schema match shows the output is true.

## Output size and session bounds (RT-04, RT-05)
- `dispatch` measures the compact serialized **structured JSON** of a result and refuses it above its cap `S`: 16 / 8 / 2 / 2 / 4 / 2 / 2 KiB
  (search / get / status / checkpoint v1 / checkpoint v2 / proposal / proposal status).
- The SDK also copies the same JSON as text into `content[0].text`. Compact JSON has no raw control characters, so the escaped copy is at
  most `2*S` (only `"` and a backslash grow). The echoed request id is never longer than it was in the request frame (16 KiB cap).
- RT-05 derived bounds per answer class (`src/tools.rs`): tool answer `3*S + 300 + id`; `tools/list` `32 KiB + 300 + id` (RT-07: the seventh tool took the list past 24 KiB); protocol
  error `300 + id + method` (the SDK puts the name of an unknown method into the message; id and name share one frame). `id` and `method`
  are their encoded JSON lengths.

  | Answer class | S | Worst line with a 16 KiB id (bytes) |
  |---|---|---|
  | `atm_catalog_search_v1` | 16384 | 65836 |
  | `atm_catalog_get_v1` | 8192 | 41260 |
  | `atm_runtime_status_v2` | 2048 | 22828 |
  | `atm_checkpoint_summary_v1` | 2048 | 22828 |
  | `atm_checkpoint_summary_v2` | 4096 | 28972 |
  | `atm_install_proposal_v1` | 2048 | 22828 |
  | `atm_proposal_status_v1` (feature `synthetic-e2e` only) | 2048 | 22828 |
  | `tools/list` | 32768 (result) | 49452 |
  | protocol error | - | 16684 |

- Tests: `tests/wire_bounds.rs` serializes EVERY answer class with the SDK's own encoding (rmcp writes `serde_json` + one newline), with
  the longest plain, quote-escaped and control-character ids a frame can carry: largest search, every get, every proposal, status, v1,
  successful v2 for every pinned desktop report class, v2 refusal, the largest valid proposal status record and a status refusal, tool errors, `tools/list`, fixed protocol errors and the unknown-method
  echo. `tests/process.rs::p2_01_complete_wire_output_is_measured_and_within_the_documented_bound` measures the real process stdout for
  the classes it can produce without a desktop export (a successful v2 answer needs a real export in the per-user folder, which no test
  writes), including `tools/list` and an unknown method with long escaped ids, and prints `WIRE_BYTES ...`.
- Not enforced at run time: no supported host states a whole-line limit, so the bounds are derived and tested, not cut. If a host contract
  needs a hard cap later, that is a functional change.
- Session bounds (RT-04, rewritten for CR-01; `src/guard.rs`, `src/writer.rs`, `src/supervisor.rs`, `src/main.rs`):
  - **Admission.** At most 8 requests are handed to the SDK at a time (stdin is not read while all 8 are open, so the pipe pushes back on
    the client). A request stays charged until ITS OWN answer is completely written (R31-02; before that, a cancel can still withdraw the answer, and a cancel after the first byte is ignored). There is no time-based release. The id stays reserved
    until the write is complete or has failed. A request that reuses an id whose answer is being written is held in the parking lot and admitted after the write (not lost, not admitted early). A request whose id is otherwise still open is dropped without
    an answer, and no guard reply is sent for an open id (each admitted request gets exactly one answer).
  - **Notifications and cancellation.** `notifications/initialized` is forwarded once. `notifications/cancelled` is honored by the guard
    (MCP 2025-06-18, 2025-11-25 and 2026-07-28: a receiver SHOULD NOT answer a cancelled request and MAY ignore a cancel for an unknown,
    finished or non-cancellable request): a request that still waits for a slot is removed silently, and an admitted request has its answer
    withdrawn without a wire response. There is one decision point: the writer thread, when it takes the answer, learns whether the id was cancelled (the
    answer is then withdrawn and the id retired); otherwise the id stays reserved until the complete write is over. A cancel that arrives while the answer waits in the writer queue therefore still withdraws it.
    A cancel that arrives after the writer took the answer is ignored (that write has started). The admission slot is charged until the SDK
    answer reaches that point, and a native worker keeps its permit until its read really returns (a native read cannot be interrupted), so
    accounting is never released early. A guard rejection is never sent for an id that is admitted, parked, or cancelled and unanswered (S1). A new malformed frame that reuses an already ANSWERED id is rejected once, as the answer of that frame. A cancel for an unknown or finished id is ignored and never sticks to
    anything.
  - **Request identity (round 3.1, S1).** The id rule differs by version (public "basic" page of each): 2025-06-18 and 2025-11-25 say the id MUST NOT
    have been previously used in the session; 2026-07-28 says it MUST NOT match another request that has not yet received a response. The guard
    enforces only what is a violation under all three. A frame with an id that is admitted or parked is dropped (the first request keeps its one
    answer). A frame, valid or malformed, that reuses the id of a request the client CANCELLED (its answer is suppressed, so the client never got a
    response) is not admitted and gets no reply: the process ends with the fixed stderr line `atm-mcp: request id reused after cancellation; session
    ended` and exit code 1, and work still in flight is dropped without an answer. The cancelled ids are kept in a bounded set of exactly 1024 keyed
    64-bit hashes (`CANCELLED_IDS_MAX`, allocated once, oldest forgotten first); a cancelled id older than that window is served as a new request. That is a protocol-tolerance limit and not a response-ownership defect: the cancel mark and the
    suppression live and die with the ADMISSION of that id (`Supervisor::retire` removes both under one lock), and an id that is still admitted is never admitted again,
    whatever the window holds. A forgotten id therefore starts a new request with its own single, unsuppressed answer (two unit tests).
    An id that was answered is served again if it is sent again (under the two older versions that is a client violation that the guard does not
    police; each admission still gets one answer). `initialize` is marked when it is read, so a cancel of a parked `initialize` is ignored. All other notifications (progress, roots, unknown) and duplicate `initialized` are dropped. The guard keeps reading while
    the table is full (up to 8 requests wait), so cancels and EOF stay visible.
  - **Writer.** One writer thread owns stdout. `send` completes when the line is written and flushed. A failed, partial or late (5 s) write
    ends the session and nothing is written after it. The 5 s counts from the START of that write, not from queueing, so a host that reads slowly but steadily keeps its session. Queued bytes are capped at 8 x 65,836 + 16 KiB. `close` waits for the queue, at most 2 s.
  - **Native reads.** `atm_checkpoint_summary_v2` (and, only with `synthetic-e2e`, `atm_proposal_status_v1`) read a file on the blocking pool (2 permits; the pool has 3 threads,
    one is the stdin read). Arguments are checked inline first. With no free permit, or after 10 s, the request is answered `ATM_INTERNAL`;
    catalog tools keep answering meanwhile. A blocked OS call is NOT cancelled; the worker keeps its permit until the call returns.
  - **Watchdog.** A plain OS thread (not the runtime) ends the process with exit code 3 and the fixed stderr line `atm-mcp: session bound passed`
    when: the oldest admitted request is older than 20 s, a native worker ran longer than 30 s, one stdout write ran longer than 6 s, or
    the session ended and the process is still alive after 8 s (rmcp drain 5 s + close 2 s + 1 s). Honest limit: on Windows the process
    teardown itself can stall behind a thread in an uninterruptible call; the supervising host must also be able to terminate the child.
  - **Unanswered requests.** An admitted request that never gets an answer (an SDK handler that panics or drops its reply) keeps its slot,
    and after 20 s the watchdog ends the process with exit code 3. That is deliberate: there is no silent slot release.
  - **Accepted limit.** While all 8 slots are open the guard does not read stdin, so it also does not notice EOF; the 8 s shutdown clock
    starts when EOF is read, and the 20 s admission bound covers the time before that. Time that an answer waits in the writer queue counts
    against its admission bound, and so does the write itself (the id stays admitted until the complete write is over and is retired then),
    while the 5 s write bound counts only from the start of one write. The watchdog is started before the first request is read. If its thread cannot start, the process prints one fixed line
    (`atm-mcp: watchdog start failed`), exits with code 1 and serves nothing.
  - **Exit codes.** 0 clean end, 1 error or a failed write, 2 invalid embedded catalog, 3 watchdog.
  - **Tests.** Unit: `src/guard.rs`, `src/writer.rs`, `src/supervisor.rs`. Process (real child, real pipes, independent supervisor in
    `tests/supervised/`): `tests/session_process.rs` (production binary) and `tests/session_delay.rs` (feature `supervised-tests`, which adds
    the `ATM_TEST_*` delay hooks of `src/test_hooks.rs`; a default release build contains none of them). Measurements print as `MEASURE ...`.

## Escape notation: three different things (P3, source-only)
An earlier author note said that no escaped Unicode literal exists in the package. That was **false** and is withdrawn. Three levels must stay apart:
1. **Source literal.** `tests/process.rs` contains the six characters `\u00fc` twice: in a comment and inside the raw string
   `r#"..."#` that holds `G\u00fcvenlik`. In a Rust raw string the backslash is kept as written. This is intended.
2. **Decoded JSON.** The server's JSON parser turns that escape into the single character U+00FC. The test (`utf8_turkish_query_...`) expects the
   result to equal the result of the query typed as the real character.
3. **Wire bytes.** The pipe carries the six ASCII bytes of the escape (the harness writes the source string unchanged), not the UTF-8 pair `C3 BC`.

The narrower, correct claim: the **T10 and guard-unit-test fixtures** (`tests/protocol.rs`, `src/guard.rs`) do not write a Unicode escape as a source literal.
They build the backslash at run time (`char::from(92u8)`) and assert at byte level that the escaped and the plain fixture differ, because a writing
tool once turned such literals into plain letters (so two "different" fixtures became identical). Other files may legitimately contain a source literal.

## Alternate-host run (ONLY on an isolated, disposable Windows x64 host whose policy allows temporary build scripts)
The source ZIP contains **no crate archives and no vendor directory**. `--offline --locked` therefore needs a crate cache that already
exists on that host. There is no network assumption anywhere in this procedure.

1. Verify the ZIP against `ARCHIVE.sha256` and the extracted files against `MANIFEST.sha256` BEFORE any build.
2. Prepare the dependency source. Exactly one of these, decided by the owner before the run:
   - a pre-existing Cargo registry cache that already holds the 64 crates the lock needs for `x86_64-pc-windows-msvc`, whose archive
     checksums were verified against `Cargo.lock` (the 87 checksums are in `DEPENDENCY_PROVENANCE.md`); or
   - a separately approved offline cache/vendor transfer, verified the same way. That transfer is a new owner decision; it is not part of S1.
   If neither exists, STOP and report BLOCKED. Do not retry online, do not fetch "just the missing crate", do not edit Cargo config.
3. In a fresh directory with no profile, token or private mount, record `rustc -V` and `cargo -V`. 1.99.1 does not test the 1.90 MSRV.
4. `cd atm-mcp`, then, all with `--offline --locked`. The metadata and tree commands MUST name the target, because 23 of the 87 packages
   are target-specific (7 are not in any cache that was filled for Windows x64 only) and an unfiltered command fails offline:
   - `cargo metadata --offline --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc`
   - `cargo tree --offline --locked --target x86_64-pc-windows-msvc -e features`
   - `cargo fmt --check`
   - `cargo clippy --offline --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings`
   - `cargo test --offline --locked --target x86_64-pc-windows-msvc`
   A different target needs crates this cache may not hold (see `DEPENDENCY_PROVENANCE.md`): STOP, do not fetch.
5. Record each test by name as PASS / FAIL / BLOCKED / SKIP / NOT_RUN. A count is not a result. `t25_...` is `#[ignore]` and must be reported as
   NOT_RUN by cargo; T25 is proven separately in the real worktree (`git status`, `git diff --name-only HEAD`, `cargo metadata --no-deps` of
   `src-tauri`), never as a cargo PASS.
6. Optional OS observation (not done by the tests): process, TCP and file-write monitoring of `atm-mcp.exe` during `cargo test`.

## Observation limits (stated so they are not mistaken for proof)
- The process tests observe stdout, stderr, exit code and the probe directories. They do **not** observe sockets, child processes,
  registry access or the Windows App Control behavior of the final executable.
- The source scan is a supportive check, not a guarantee. `tokio` is built with `net` (via rmcp `transport-io`), which pulls `mio` and
  `socket2`; being compiled in does not show it is ever invoked.
- Cancellation test `t21d` is weak: handlers finish instantly, so a real in-flight cancel cannot be staged from outside.
- Tests assert SDK behavior that was read from `rmcp 3.9.0` source (T05, T08a-c cite the exact source lines in comments). They now pass in
  CI against the built binary; that shows this SDK version behaves so, not that a host does.
- No actual Claude Code or Codex host was used. Host behavior is UNKNOWN.
