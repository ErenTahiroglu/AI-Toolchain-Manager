#!/usr/bin/env bash
# CR-06: the ONE verification implementation that the permanent workflow (.github/workflows/ci.yml, job `desktop`) and the review workflow
# (.github/workflows/mcp-mvp-review.yml) both call. A stage prints a marker on success; any failure, and any required marker that is
# missing, ends the stage with a non-zero exit code. No stage uses `|| true` on a required check.
#
# Usage:  tools/ci_verify.sh <stage>      with TARGET (a Rust target triple) and, in CI, GITHUB_SHA / RUNNER_TEMP set.
# Stages: preflight | advisory | desktop | mcp | mcp-release | msrv | integrity
#
# A green stage proves only what its commands did on that machine. It is not an independent review.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LOG="${CI_LOG_DIR:-${RUNNER_TEMP:-${TMPDIR:-/tmp}}}"
mkdir -p "$LOG"
: "${TARGET:?TARGET must name the Rust target triple}"

fail() { echo "CI_VERIFY_FAILED: $*" >&2; exit 1; }
strip_cr() { tr -d '\r'; }

# Features that the MCP crate is verified with. The status surface exists only with `synthetic-e2e` (CR-05), and the process tests with
# delay hooks exist only with `supervised-tests` (CR-01). Every combination is built, linted and tested; none may be skipped.
MCP_FEATURE_SETS=("" "synthetic-e2e" "supervised-tests" "synthetic-e2e,supervised-tests")

# Test names that MUST appear as `... ok` in the named run. A renamed, filtered-out or feature-skipped test is a failure, not a pass.
REQUIRED_DEFAULT=(
  the_default_tool_list_has_six_tools_and_no_status_tool
  the_withheld_tool_is_answered_like_any_unknown_tool
  the_default_binary_contains_no_trace_of_the_withheld_surface
)
# R2: tests of the round-3 boundaries that exist in EVERY feature set (answer ownership, watchdog start, truthful capability value).
REQUIRED_EVERY=(
  a_rejection_for_a_parked_id_is_suppressed
  cancel_while_the_answer_waits_in_the_writer_queue_suppresses_it
  cancel_after_the_write_started_does_not_stop_that_answer
  an_id_stays_reserved_while_its_answer_is_being_written
  a_malformed_frame_with_an_id_that_is_being_written_gets_no_reply
  a_cancel_during_an_active_write_changes_nothing
  a_complete_write_retires_the_admission_and_a_failed_write_ends_the_session
  the_id_stays_reserved_while_the_line_is_written_and_is_freed_after_the_complete_write
  on_done_runs_after_the_write_for_written_and_withdrawn_lines
  a_watchdog_that_cannot_start_is_reported
  status_v2_states_the_one_file_read_and_nothing_else
  a_malformed_frame_with_a_cancelled_and_retired_id_gets_no_reply_and_ends_the_session
  a_malformed_frame_with_an_answered_id_is_rejected_once_as_a_new_frame
  a_valid_request_with_a_cancelled_id_is_not_admitted
  a_cancel_of_a_finished_id_is_not_remembered
  a_parked_then_cancelled_id_is_a_violation_when_reused
  the_cancelled_id_memory_is_bounded_and_forgets_the_oldest
  a_forgotten_cancelled_id_is_a_new_request_with_its_own_single_answer
  eviction_never_lets_a_pending_cancelled_id_be_admitted_twice
  a_cancel_of_a_parked_initialize_is_ignored
  a_late_cancel_of_an_answered_request_is_ignored_in_its_own_step
  a_cancel_that_arrives_before_its_request_is_ignored_and_does_not_stick
  a_writer_thread_that_cannot_start_is_an_error
  r33_the_genuine_bound_fixture_is_read_after_both_identities_are_verified
  r33_a_replaced_application_folder_with_a_valid_looking_file_is_refused
  r33_a_replaced_root_is_refused_before_anything_below_it_is_opened
  r33_a_pin_with_other_identities_is_refused
  r33_the_pin_text_is_strict
  r33_a_redirected_root_is_refused
  r33_a_swap_after_the_identity_check_cannot_redirect_the_read
  r33_unrelated_descendants_are_preserved
  r33_a_valid_checkpoint_in_a_replacement_fixture_cannot_satisfy_the_positive_assertion
  r33_both_positive_e2e_readers_use_the_bound_entry_point
)
REQUIRED_WINDOWS=(
  r2_08_a_final_file_with_another_dacl_is_refused
  r2_08_a_final_file_with_the_inherited_owner_only_dacl_is_read
)
REQUIRED_SYNTH=(
  rt07_a_completed_record_is_reported_with_its_closed_fields_only
  rt07_another_selector_is_a_mismatch_and_never_shows_the_record
  rt07_corrupt_records_are_refused_with_a_closed_reason
  rt07_status_on_the_built_process_gives_a_closed_answer_and_leaks_no_path
  rt07_the_status_record_contract_matches_the_desktop_writer
  rt07_the_feature_changes_only_the_proposal_of_one_synthetic_id
  r33_the_status_reader_is_bound_the_same_way
  r33_a_valid_status_record_in_a_replacement_fixture_cannot_satisfy_the_positive_assertion
)
REQUIRED_SUP=(
  a_watchdog_that_cannot_start_ends_the_process_without_serving
  a_writer_that_cannot_start_ends_the_process_without_serving
  a_duplicate_active_id_gets_one_answer_and_the_id_is_reusable_afterwards
  reusing_a_cancelled_request_id_ends_the_process_explicitly
  a_cancelled_native_read_keeps_its_worker_until_it_retires
  a_stuck_native_read_does_not_block_catalog_answers_and_is_answered_at_its_deadline
  a_worker_that_passes_its_deadline_ends_the_process
  cancellation_stuck_native_reads_a_full_table_and_eof_together_end_in_bounded_time
  cancellation_while_admission_is_full_is_honored_without_wire_responses
  native_workers_are_bounded_by_the_permit_count
)
# The ONLY tests that may be ignored, per feature set (exact names WITH multiplicity). Any other ignored test, a repeated one, or a missing one, is a failure.
IGNORED_DEFAULT="e2e_v2_reports_the_desktop_export t25_repository_boundary_is_checked_outside_cargo"
IGNORED_SYNTH="e2e_chain_1_propose e2e_chain_3_status e2e_v2_reports_the_desktop_export t25_repository_boundary_is_checked_outside_cargo"
REQUIRED_FULL=(
  pipelining_below_at_and_above_the_admission_limit_answers_every_request_once
  a_stopped_stdout_consumer_ends_the_child_in_bounded_time
  eof_under_backpressure_ends_the_child_in_bounded_time
  a_host_that_closes_stdout_mid_answer_ends_the_child
  notification_pressure_creates_no_work_and_no_output
  a_worker_that_passes_its_deadline_ends_the_process
  cancellation_while_admission_is_full_is_honored_without_wire_responses
  a_cancelled_native_read_keeps_its_worker_until_it_retires
  native_workers_are_bounded_by_the_permit_count
  a_stuck_native_read_does_not_block_catalog_answers_and_is_answered_at_its_deadline
  cancellation_stuck_native_reads_a_full_table_and_eof_together_end_in_bounded_time
  a_child_that_outlives_the_limit_is_recorded_as_killed_and_confirmed_gone
  parked_requests_stay_bounded_and_nothing_is_lost_or_reordered
  a_cancel_of_the_initialize_request_is_ignored
)

# R2-09: the desktop crate (src-tauri) is checked the same way. Its tests that cover the CR/R2 boundaries must appear as `... ok` (a rename,
# a filter or a cfg that removes one is a failure), and the ignored tests are an EXACT list with multiplicity. The ignored tests are of two
# classes and are kept apart: E2E tests (run only by the `e2e` stage, on a hosted runner, in a disposable root) and helper tests that a
# parent test starts as a child process or a person starts by hand. A regular suite never ignores anything else.
DESK_REQUIRED_ALL=(
  cr04_this_host_refuses_without_a_disposable_root
  a_fresh_root_below_the_runner_temp_passes
  r3_3_the_happy_path_creates_binds_and_returns_the_verified_handles
  r3_3_an_existing_root_is_refused_without_adoption
  r3_3_a_replaced_root_is_refused_before_any_write
  r3_3_a_replaced_application_folder_is_refused_while_the_root_still_matches
  r3_3_substitution_and_restoration_are_distinguished_by_identity
  r3_3_missing_malformed_and_mismatched_pins_are_refused
  r3_3_creation_refuses_a_used_pin_and_a_pin_inside_the_root
  r3_3_a_redirected_ancestor_is_refused
  r3_3_a_root_that_is_not_the_direct_child_of_the_runner_temp_is_refused
  r3_3_unrelated_descendants_are_preserved
  r3_3_there_is_no_application_directed_removal
  r3_3_the_creation_is_native_and_the_shell_creates_nothing
  r3_3_the_chain_consumes_verified_handles_and_no_path_bridge_remains
  r3_3_the_status_record_goes_through_the_open_handle_and_never_through_the_name
  r3_3_the_publication_core_opens_no_path
  r2_04_a_link_at_the_app_folder_name_is_refused_and_its_target_is_untouched
  r2_03_at_the_retained_limit_a_new_export_is_refused_and_nothing_is_deleted
  r2_03_below_the_retained_limit_an_export_works
  cr03_the_state_after_an_interrupted_move_aside_is_recoverable_and_deletes_nothing
  rt07_the_record_binds_the_selector_the_plan_reference_and_the_receipt
  rt07_a_failed_record_write_never_changes_the_answer
)
DESK_REQUIRED_WINDOWS=(
  r2_08_a_published_file_that_fails_the_owner_dacl_check_is_not_a_success
  r2_08_the_final_file_of_a_normal_export_has_the_owner_only_dacl
  r3_2_a_successful_restoration_move_is_not_reported_as_restored_when_the_name_changed
  r3_2_a_missing_aside_file_is_uncertain_not_kept
  r3_2_a_taken_name_at_step_4b_keeps_the_previous_record_aside_and_says_so_after_checking
  r3_2_step_4b_failure_with_a_missing_aside_file_is_uncertain
  r3_2_step_4b_failure_says_not_published_only_when_the_old_file_is_back
  r3_2_a_failed_removal_is_described_by_what_the_aside_name_holds
)
DESK_REQUIRED_NOT_WINDOWS=(
  r2_03_a_replacement_keeps_the_displaced_record_and_deletes_nothing
)
DESK_REQUIRED_MACOS=(
  r2_04_an_application_folder_that_is_not_owner_only_is_refused
  r2_03_a_second_change_before_the_rollback_of_a_create_is_uncertain_and_moves_nothing
  cr03_a_second_substitution_before_the_rollback_is_uncertain_and_deletes_nothing
)
DESK_IGNORED_E2E="e2e_bind_disposable_root e2e_export_writes_the_snapshot_for_the_mcp_reader e2e_root_is_still_the_bound_root rt07_e2e_chain_2_desktop"
DESK_IGNORED_HELPER="child_abort_during_consume generate_synthetic_v4_fixture"

require_ok() { # <log> <name>...
  local log="$1"; shift
  local name
  for name in "$@"; do
    # No `grep -q` in a pipeline: it exits at the first match, the upstream `tr` then dies of SIGPIPE, and `pipefail` reports a failure.
    strip_cr < "$log" | grep -E "^test ([A-Za-z0-9_]+::)*${name} \.\.\. ok$" >/dev/null || fail "required test did not run and pass: $name ($log)"
  done
}

# R31-05: the ONE ignored-test gate, for the desktop crate and for every atm-mcp feature set. It keeps MULTIPLICITY (no `sort -u`): a name that is
# ignored twice, a duplicate hidden by uniqueness, a missing expected name and a different name are all failures. The expected list is
# sorted here with the same `sort` as the observed list, so the order of the list in this file does not matter.
expect_ignored_exact() { # <log> <label> <space separated exact names (a name that is expected twice is written twice)>
  local got want n
  got=$(strip_cr < "$1" | { grep -aE '^test .* \.\.\. ignored' || true; } | sed -E 's/^test (([A-Za-z0-9_]+::)*)//; s/ \.\.\. ignored.*$//' | sort | tr '\n' ' ' | sed 's/ $//')
  want=$(printf '%s\n' $3 | sort | tr '\n' ' ' | sed 's/ $//')
  strip_cr < "$1" | { grep -aE '^test .* \.\.\. ignored' || true; }
  [ "$got" = "$want" ] || fail "ignored tests ($2): expected [$want] but found [$got]"
  n=$(printf '%s\n' $3 | wc -w | tr -d ' ')
  echo "IGNORED_EXACT label=$2 count=$n"
}

suite_total() { # <log> <label>
  strip_cr < "$1" | { grep -E '^test result:' || true; } | awk -v l="$2" '{p+=$4; f+=$6; i+=$8; x+=$12; n+=1} END {printf "%s binaries=%d passed=%d failed=%d ignored=%d filtered=%d\n", l, n, p, f, i, x}'
  local failed
  failed=$(strip_cr < "$1" | { grep -E '^test result:' || true; } | awk '{f+=$6} END {print f+0}')
  [ "$failed" -eq 0 ] || fail "$2: $failed failed test(s)"
  local passed
  passed=$(strip_cr < "$1" | { grep -E '^test result:' || true; } | awk '{p+=$4} END {print p+0}')
  [ "$passed" -gt 0 ] || fail "$2: no test passed (no result line, or nothing ran)"
}

stage_preflight() {
  cd "$ROOT"
  if [ -n "${GITHUB_SHA:-}" ]; then
    [ "$(git rev-parse HEAD)" = "$GITHUB_SHA" ] || fail "HEAD is not GITHUB_SHA"
  fi
  [ -z "$(git status --porcelain=v1 --untracked-files=all)" ] || fail "the checkout is not clean before the build"
  echo "CI_PREFLIGHT_OK head=$(git rev-parse HEAD) target=$TARGET"
}

stage_advisory() {
  cd "$ROOT"
  # Vulnerability advisories fail the stage. Informational advisories (unmaintained, unsound) are printed as warnings.
  cargo install cargo-audit --locked --version 0.23.0
  cargo audit --version
  cargo audit --file src-tauri/Cargo.lock 2>&1 | tee "$LOG/audit-desktop.log"
  cargo audit --file atm-mcp/Cargo.lock 2>&1 | tee "$LOG/audit-mcp.log"
  npm audit --package-lock-only --audit-level=low
  echo "ADVISORY_CHECK_OK"
}

stage_desktop() {
  cd "$ROOT/src-tauri"
  cargo fmt --check
  cargo clippy --locked --target "$TARGET" --all-targets -- -D warnings
  cargo test --locked --no-fail-fast --target "$TARGET" 2>&1 | tee "$LOG/desktop-tests.log"
  [ "${PIPESTATUS[0]}" -eq 0 ] || fail "desktop tests"
  suite_total "$LOG/desktop-tests.log" DESKTOP_SUITE_TOTAL
  if strip_cr < "$LOG/desktop-tests.log" | grep 'NOT_RUN' >/dev/null; then strip_cr < "$LOG/desktop-tests.log" | grep -B2 'NOT_RUN'; fail "NOT_RUN markers present: not a pass"; fi
  require_ok "$LOG/desktop-tests.log" "${DESK_REQUIRED_ALL[@]}"
  case "$TARGET" in
    *windows*) require_ok "$LOG/desktop-tests.log" "${DESK_REQUIRED_WINDOWS[@]}" ;;
    *) require_ok "$LOG/desktop-tests.log" "${DESK_REQUIRED_NOT_WINDOWS[@]}" ;;
  esac
  case "$TARGET" in
    *apple*) require_ok "$LOG/desktop-tests.log" "${DESK_REQUIRED_MACOS[@]}" ;;
  esac
  # the union of the two classes, sorted by name (the order `sort` gives), with multiplicity
  expect_ignored_exact "$LOG/desktop-tests.log" "desktop" "$(printf '%s\n' $DESK_IGNORED_E2E $DESK_IGNORED_HELPER | sort | tr '\n' ' ' | sed 's/ $//')"
  echo "DESKTOP_CRITICAL_TESTS_OK target=$TARGET e2e_class=[$DESK_IGNORED_E2E] helper_class=[$DESK_IGNORED_HELPER]"
}

stage_mcp() {
  cd "$ROOT/atm-mcp"
  cargo fmt --check
  local fs flag label log ignored_list
  for fs in "${MCP_FEATURE_SETS[@]}"; do
    flag=(); label=default
    if [ -n "$fs" ]; then flag=(--features "$fs"); label="$fs"; fi
    cargo clippy --locked --target "$TARGET" --all-targets ${flag[@]+"${flag[@]}"} -- -D warnings
    log="$LOG/mcp-tests-${label//,/_}.log"
    # The process tests measure a real child over real pipes: they are run directly (no wrapper), and their exit code is checked.
    cargo test --locked --no-fail-fast --target "$TARGET" ${flag[@]+"${flag[@]}"} 2>&1 | tee "$log"
    [ "${PIPESTATUS[0]}" -eq 0 ] || fail "atm-mcp tests ($label)"
    suite_total "$log" "MCP_SUITE_TOTAL[$label]"
    require_ok "$log" "${REQUIRED_EVERY[@]}"
    case "$TARGET" in
      *windows*) require_ok "$log" "${REQUIRED_WINDOWS[@]}" ;;
    esac
    # (a `case` inside `$( )` breaks bash 3.2 on the macOS runner, so the list is chosen with a plain statement)
    case "$label" in
      default | supervised-tests) ignored_list="$IGNORED_DEFAULT" ;;
      *) ignored_list="$IGNORED_SYNTH" ;;
    esac
    expect_ignored_exact "$log" "mcp:$label" "$ignored_list"
    # the "six tools, no status tool" tests exist only where the status surface is absent (no synthetic-e2e)
    case "$label" in
      default) require_ok "$log" "${REQUIRED_DEFAULT[@]}" ;;
      synthetic-e2e) require_ok "$log" "${REQUIRED_SYNTH[@]}" ;;
      supervised-tests) require_ok "$log" "${REQUIRED_DEFAULT[@]}" "${REQUIRED_SUP[@]}" ;;
      synthetic-e2e,supervised-tests) require_ok "$log" "${REQUIRED_SYNTH[@]}" "${REQUIRED_SUP[@]}" "${REQUIRED_FULL[@]}" ;;
    esac
  done
  echo "MCP_VERIFY_OK feature_sets=${#MCP_FEATURE_SETS[@]} target=$TARGET"
}

stage_mcp_evidence() {
  # Measured evidence markers, shared by both workflows. A missing marker is a failure, not an echo.
  cd "$ROOT/atm-mcp"
  local out="$LOG/mcp-evidence"; mkdir -p "$out"
  cargo test --locked --target "$TARGET" --test reader --test known_folder_env -- --show-output 2>&1 | tee "$out/reader.log"
  [ "${PIPESTATUS[0]}" -eq 0 ] || fail "reader / known_folder_env tests"
  cargo test --locked --target "$TARGET" --test process p2_01 -- --show-output 2>&1 | tee "$out/p2_01.log"
  [ "${PIPESTATUS[0]}" -eq 0 ] || fail "p2_01 test"
  cargo test --locked --target "$TARGET" --test wire_bounds -- --show-output 2>&1 | tee "$out/wire.log"
  [ "${PIPESTATUS[0]}" -eq 0 ] || fail "wire_bounds tests"
  strip_cr < "$out/p2_01.log" | grep -E '^WIRE_BYTES ' || fail "no WIRE_BYTES marker"
  strip_cr < "$out/wire.log" | grep -E '^WIRE_BYTES_DERIVED ' || fail "no WIRE_BYTES_DERIVED marker"
  case "$TARGET" in
    *windows*)
      strip_cr < "$out/reader.log" | grep -E '^PROTECTED_BY_OS ' || fail "no PROTECTED_BY_OS marker on Windows"
      strip_cr < "$out/reader.log" | grep -E 'KNOWN_FOLDER_ENV' || fail "no KNOWN_FOLDER_ENV marker on Windows" ;;
  esac
  if strip_cr < "$out/reader.log" | grep 'NOT_RUN'; then fail "NOT_RUN marker present: not a pass"; fi
  echo "MCP_EVIDENCE_OK target=$TARGET"
}

stage_e2e() {
  # CR-04 / CR-06: the desktop-to-MCP chain in a DISPOSABLE ROOT below the runner's temporary folder. The account's real application folder
  # is never read or written. Hosted runners only: the workflow condition and this check both say so.
  [ "${RUNNER_ENVIRONMENT:-}" = "github-hosted" ] || fail "the end-to-end chain runs only on a GitHub-hosted runner"
  [ -n "${RUNNER_TEMP:-}" ] && [ -n "${GITHUB_RUN_ID:-}" ] || fail "RUNNER_TEMP and GITHUB_RUN_ID are required"
  local root="$RUNNER_TEMP/atm-e2e-$GITHUB_RUN_ID"
  case "$root" in "$RUNNER_TEMP"/atm-e2e-[0-9]*) ;; *) fail "unexpected disposable root name" ;; esac
  [ ! -e "$root" ] || fail "the disposable root already exists"
  # R3.3 (R31-01): the shell does NOT create the root. The first test below creates it through the native handle API (create-only, below
  # the opened RUNNER_TEMP handle) and records the identities of the root and the application folder it created. The runner disposes of it.
  local out="$LOG/e2e"; mkdir -p "$out"
  local pin="$out/root.pin"
  if command -v cygpath >/dev/null 2>&1; then
    ATM_E2E_DISPOSABLE_ROOT="$(cygpath -w "$root")"; ATM_E2E_ROOT_PIN="$(cygpath -w "$pin")"
  else
    ATM_E2E_DISPOSABLE_ROOT="$root"; ATM_E2E_ROOT_PIN="$pin"
  fi
  export ATM_E2E_DISPOSABLE_ROOT ATM_E2E_ROOT_PIN
  [ ! -e "$pin" ] || fail "the root pin already exists"
  # R3.3 (R31-01), step 0: the test setup CREATES the root and the application folder through native handles (an existing root is refused, never
  # adopted) and writes the NATIVE identities of both objects to a pin OUTSIDE the root. Every later operation consumes a handle that was compared
  # with that pin: the export and status writers write through the verified application-folder handle, and both positive MCP readers compare
  # the identities of the folders THEIR handle walk opened with the pin (`read_file_under_bound`). A shell `stat` inode is NOT used.
  (cd "$ROOT/src-tauri" && cargo test --locked --target "$TARGET" --lib e2e_bind_disposable_root -- --ignored --show-output) 2>&1 | tee "$out/bind.log"
  [ "${PIPESTATUS[0]}" -eq 0 ] || fail "the disposable fixture could not be created and bound"
  strip_cr < "$out/bind.log" | grep -E '^E2E_FIXTURE_CREATED created_by=native_test_setup create_only=true root_identity_captured=true app_identity_captured=true identity=native$' || fail "no fixture-created marker"
  [ -s "$pin" ] || fail "the fixture identities were not recorded"
  local rc=0
  e2e_chain "$out" || rc=$?
  # The root is judged again after the chain. It is NEVER removed here: the application does no recursive cleanup, the hosted runner disposes of the
  # root. Nothing is reported as removed.
  local rc2=0
  (cd "$ROOT/src-tauri" && cargo test --locked --target "$TARGET" --lib e2e_root_is_still_the_bound_root -- --ignored --show-output) 2>&1 | tee "$out/still-bound.log" || rc2=$?
  strip_cr < "$out/still-bound.log" | grep -E '^E2E_FIXTURE_STILL_BOUND root_identity=unchanged app_identity=unchanged retained_for_runner_disposal=true application_directed_deletion=none$' || rc2=1
  if [ "$rc2" -ne 0 ]; then
    echo "E2E_ROOT_NOT_STILL_BOUND root=retained"
    fail "the disposable root is not the object that was bound; nothing was removed"
  fi
  [ "$rc" -eq 0 ] || fail "the end-to-end chain failed (status $rc)"
  echo "E2E_CHAIN_OK target=$TARGET root=disposable created_by=native_test_setup identity_captured=true app_identity_captured=true bound_handles=true writes_completed=true retained_for_runner_disposal=true application_directed_recursive_deletion=none"
}

e2e_chain() { # <log dir>; runs in a subshell-free function so that `return 1` reaches the caller, which then fails the stage
  local out="$1" SEL PLAN OPID RCPT LINE
  (cd "$ROOT/src-tauri" && cargo test --locked --target "$TARGET" --lib e2e_export_writes_the_snapshot_for_the_mcp_reader -- --ignored --show-output) 2>&1 | tee "$out/export.log"
  [ "${PIPESTATUS[0]}" -eq 0 ] || return 1
  strip_cr < "$out/export.log" | grep -E '^E2E_EXPORT outcome=Created ' || { echo "E2E export did not create the snapshot"; return 1; }
  (cd "$ROOT/atm-mcp" && cargo test --locked --target "$TARGET" --test e2e -- --ignored --show-output) 2>&1 | tee "$out/mcp.log"
  [ "${PIPESTATUS[0]}" -eq 0 ] || return 1
  strip_cr < "$out/mcp.log" | grep -E '^E2E_MCP snapshotStatus=DESKTOP_REPORTED ' || { echo "the reader did not report the exported snapshot"; return 1; }
  cd "$ROOT/atm-mcp"
  cargo test --locked --target "$TARGET" --features synthetic-e2e --test e2e_chain e2e_chain_1_propose -- --ignored --exact --show-output 2>&1 | tee "$out/chain1.log"
  [ "${PIPESTATUS[0]}" -eq 0 ] || return 1
  SEL="$(strip_cr < "$out/chain1.log" | sed -n 's/^E2E_CHAIN_SELECTOR=\([0-9a-f]\{64\}\)$/\1/p' | head -n 1)"
  [ "${#SEL}" -eq 64 ] || { echo "no selector from step 1"; return 1; }
  (cd "$ROOT/src-tauri" && ATM_E2E_SELECTOR="$SEL" cargo test --locked --target "$TARGET" --lib rt07_e2e_chain_2_desktop -- --ignored --show-output) 2>&1 | tee "$out/chain2.log"
  [ "${PIPESTATUS[0]}" -eq 0 ] || return 1
  LINE="$(strip_cr < "$out/chain2.log" | grep -E '^E2E_CHAIN_DESKTOP write=WRITTEN outcome=COMPLETED ' | head -n 1 || true)"
  [ -n "$LINE" ] || { echo "the desktop step did not write the record"; return 1; }
  PLAN="$(echo "$LINE" | sed -n 's/.* planReference=\([0-9a-f]\{64\}\) .*/\1/p')"
  OPID="$(echo "$LINE" | sed -n 's/.* operationId=\([0-9a-f]\{32\}\) .*/\1/p')"
  RCPT="$(echo "$LINE" | sed -n 's/.* receiptDigest=\([0-9a-f]\{64\}\)\( .*\)\{0,1\}$/\1/p')"
  [ "${#PLAN}" -eq 64 ] && [ "${#OPID}" -eq 32 ] && [ "${#RCPT}" -eq 64 ] || { echo "plan reference, operation id or receipt digest missing"; return 1; }
  ATM_E2E_SELECTOR="$SEL" ATM_E2E_PLAN_REFERENCE="$PLAN" ATM_E2E_OPERATION_ID="$OPID" ATM_E2E_RECEIPT_DIGEST="$RCPT" cargo test --locked --target "$TARGET" --features synthetic-e2e --test e2e_chain e2e_chain_3_status -- --ignored --exact --show-output 2>&1 | tee "$out/chain3.log"
  [ "${PIPESTATUS[0]}" -eq 0 ] || return 1
  strip_cr < "$out/chain3.log" | grep -E '^E2E_CHAIN_STATUS statusState=DESKTOP_REPORTED outcome=COMPLETED planMatches=true operationMatches=true mismatchReason=STATUS_PROPOSAL_MISMATCH$' || { echo "the reader did not report the bound record"; return 1; }
  strip_cr < "$out/chain3.log" | grep -E '^E2E_CHAIN_CORRELATION operationRefIndependent=true receiptMatches=true pinned=OPERATION_PINNED_AND_RECEIPT_MATCHED wrongPin=STATUS_OPERATION_MISMATCH wrongReceipt=STATUS_RECEIPT_MISMATCH$' || { echo "the operation reference or receipt correlation was not verified"; return 1; }
}

stage_mcp_release() {
  cd "$ROOT/atm-mcp"
  # The command is one array: the line below reports what this array really contains, not literals.
  local build=(cargo build --locked --release --target "$TARGET") feat=none locked=false a prev=""
  "${build[@]}"
  for a in "${build[@]}"; do
    [ "$a" = "--locked" ] && locked=true
    [ "$prev" = "--features" ] && feat="$a"
    prev="$a"
  done
  local bin="target/$TARGET/release/atm-mcp"
  case "$TARGET" in *windows*) bin="$bin.exe" ;; esac
  [ -f "$bin" ] || fail "release binary missing: $bin"
  # Excluded by construction, checked on the artifact itself: none of these may appear in the shipped bytes.
  local needle rc
  for needle in synthetic-hello atm_proposal_status_v1 proposal-status.v1.json atm.mcp.proposal-status ATM_TEST_; do
    # grep exit codes: 0 found, 1 not found, 2 error. Only 1 is a pass: an unreadable binary must not pass.
    rc=0; grep -a -q -- "$needle" "$bin" || rc=$?
    [ "$rc" -eq 1 ] || fail "the release binary check for $needle gave grep status $rc (0 = found, 2 = unreadable)"
  done
  local h
  if command -v sha256sum >/dev/null; then h=$(sha256sum "$bin" | cut -d' ' -f1); else h=$(shasum -a 256 "$bin" | cut -d' ' -f1); fi
  echo "MCP_RELEASE commit=${GITHUB_SHA:-$(git -C "$ROOT" rev-parse HEAD)} target=$TARGET rustc=$(rustc -V | cut -d' ' -f2) profile=release features=$feat locked=$locked sha256=$h bytes=$(wc -c < "$bin" | tr -d ' ')"
}

stage_msrv() {
  rustup toolchain install 1.90.0 --profile minimal --target "$TARGET"
  (cd "$ROOT/atm-mcp" && cargo +1.90.0 check --locked --target "$TARGET" --all-targets) || fail "MSRV atm-mcp"
  (cd "$ROOT/atm-mcp" && cargo +1.90.0 check --locked --target "$TARGET" --all-targets --features synthetic-e2e,supervised-tests) || fail "MSRV atm-mcp (features)"
  (cd "$ROOT/src-tauri" && cargo +1.90.0 check --locked --target "$TARGET" --all-targets) || fail "MSRV src-tauri"
  echo "MSRV_1_90 atm-mcp=PASS src-tauri=PASS"
}

stage_integrity() {
  cd "$ROOT"
  # Whole tree, not selected paths: nothing tracked changed and nothing untracked appeared (ignored build output is not counted).
  git diff --quiet HEAD -- || { git status --short | head -20; fail "a tracked file changed during the run"; }
  [ -z "$(git status --porcelain=v1 --untracked-files=all)" ] || { git status --short | head -20; fail "the tree is not clean after the run"; }
  echo "TREE_INTEGRITY_OK head=$(git rev-parse HEAD)"
}

case "${1:-}" in
  preflight) stage_preflight ;;
  advisory) stage_advisory ;;
  desktop) stage_desktop ;;
  mcp) stage_mcp ;;
  mcp-evidence) stage_mcp_evidence ;;
  e2e) stage_e2e ;;
  mcp-release) stage_mcp_release ;;
  msrv) stage_msrv ;;
  integrity) stage_integrity ;;
  *) echo "usage: $0 preflight|advisory|desktop|mcp|mcp-evidence|e2e|mcp-release|msrv|integrity" >&2; exit 2 ;;
esac
