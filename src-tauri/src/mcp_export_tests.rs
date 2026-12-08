//! ATM MCP #60, S2-C1b tests of `mcp_export`: the in-memory binding, the refusal order, the time rules and the closed error mapping.
//!
//! Every file operation happens in a temporary folder. Nothing touches the real data folder, except the `#[ignore]`d end-to-end test
//! that the CI workflow runs explicitly with `ATM_E2E_SNAPSHOT_ANCHOR` set to the runner's own local application folder.

use crate::ece_ci::CiEvidenceRequest;
use crate::ece_ci_live::AssessAtmCheckpointRequest;
use crate::managed_fs::{Dir, FsError};
use crate::mcp_export::{result_of, utc_text, write_error, write_prepared, ExportOutcome, ExportService, RESULT_SCHEMA, VALIDITY_SECONDS};
use crate::mcp_snapshot::{build, Failure, WriteError, WriteOutcome, Written, SNAPSHOT_DIR, SNAPSHOT_FILE};
use crate::mcp_snapshot_tests::{failed_extra_job, failed_job, not_assessed_report, passed, provider_failure, request, COMMIT, RUN_ID, T0};
use std::{fs, path::PathBuf};

fn ask(commit: &str, run_id: u64, run_attempt: u32) -> AssessAtmCheckpointRequest {
    AssessAtmCheckpointRequest { commit_sha: commit.to_string(), run_id, run_attempt }
}

fn shown() -> AssessAtmCheckpointRequest {
    ask(COMMIT, RUN_ID, 1)
}

fn service_with_passed_at(t: i64) -> ExportService {
    let s = ExportService::new(None);
    s.recorder().record(request(), passed(), t);
    s
}

fn temp_anchor() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap().join("anchor");
    fs::create_dir_all(&base).unwrap();
    (tmp, base)
}

fn listing(dir: &std::path::Path) -> Vec<String> {
    let mut out: Vec<String> =
        fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    out.sort();
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// Binding and refusal order (no disk)
// ---------------------------------------------------------------------------------------------------------------------

#[test]
fn without_a_completed_assessment_nothing_is_exported() {
    let s = ExportService::new(None);
    assert_eq!(s.prepare(&shown(), T0).unwrap_err().code, "CI_EXPORT_NO_RESULT");
}

#[test]
fn a_new_assessment_clears_the_record_so_an_old_result_is_never_exported_as_the_new_one() {
    let s = service_with_passed_at(T0);
    assert!(s.prepare(&shown(), T0 + 1).is_ok());
    s.begin_assessment();
    assert_eq!(s.prepare(&shown(), T0 + 1).unwrap_err().code, "CI_EXPORT_NO_RESULT");
}

#[test]
fn another_commit_run_or_attempt_is_superseded() {
    let s = service_with_passed_at(T0);
    for other in [ask(&"a".repeat(40), RUN_ID, 1), ask(COMMIT, RUN_ID + 1, 1), ask(COMMIT, RUN_ID, 2)] {
        assert_eq!(s.prepare(&other, T0 + 1).unwrap_err().code, "CI_EXPORT_SUPERSEDED");
    }
}

#[test]
fn a_later_record_replaces_the_earlier_one() {
    let s = service_with_passed_at(T0);
    let later = CiEvidenceRequest::new(COMMIT, RUN_ID, 2).unwrap();
    s.recorder().record(later, failed_job(), T0 + 10);
    assert_eq!(s.prepare(&shown(), T0 + 20).unwrap_err().code, "CI_EXPORT_SUPERSEDED");
    assert!(s.prepare(&ask(COMMIT, RUN_ID, 2), T0 + 20).is_ok());
}

#[test]
fn invalid_input_is_refused_with_export_codes_before_anything_else() {
    let s = ExportService::new(None); // no record: an invalid input must still be reported as invalid input first
    assert_eq!(s.prepare(&ask("ABC", RUN_ID, 1), T0).unwrap_err().code, "CI_EXPORT_INVALID_COMMIT");
    assert_eq!(s.prepare(&ask(COMMIT, 0, 1), T0).unwrap_err().code, "CI_EXPORT_INVALID_RUN_ID");
    assert_eq!(s.prepare(&ask(COMMIT, 9_007_199_254_740_992, 1), T0).unwrap_err().code, "CI_EXPORT_INVALID_RUN_ID");
    assert_eq!(s.prepare(&ask(COMMIT, RUN_ID, 0), T0).unwrap_err().code, "CI_EXPORT_INVALID_ATTEMPT");
    assert_eq!(s.prepare(&ask(COMMIT, RUN_ID, 1001), T0).unwrap_err().code, "CI_EXPORT_INVALID_ATTEMPT");
    assert_eq!(crate::mcp_export::check_input(&ask("ABC", RUN_ID, 1)).unwrap_err().code, "CI_EXPORT_INVALID_COMMIT");
    assert!(crate::mcp_export::check_input(&shown()).is_ok());
}

#[test]
fn the_validity_window_is_one_hour_from_assessment_completion_and_a_backwards_clock_is_refused() {
    let s = service_with_passed_at(T0);
    assert!(s.prepare(&shown(), T0).is_ok());
    assert!(s.prepare(&shown(), T0 + VALIDITY_SECONDS).is_ok());
    assert_eq!(s.prepare(&shown(), T0 + VALIDITY_SECONDS + 1).unwrap_err().code, "CI_EXPORT_EXPIRED");
    assert_eq!(s.prepare(&shown(), T0 - 1).unwrap_err().code, "CI_EXPORT_EXPIRED");
    assert_eq!(s.prepare(&shown(), i64::MIN).unwrap_err().code, "CI_EXPORT_EXPIRED");
}

#[test]
fn the_snapshot_time_is_the_assessment_completion_time_not_the_export_time() {
    let s = service_with_passed_at(T0);
    let p = s.prepare(&shown(), T0 + 1800).unwrap();
    assert_eq!(p.recorded_at_unix, T0);
    assert_eq!(p.bytes, build(&passed(), T0).unwrap());
    let v: serde_json::Value = serde_json::from_slice(&p.bytes).unwrap();
    assert_eq!(v["recordedAt"], "2026-11-22T12:00:00Z");
}

#[test]
fn every_report_class_is_exported_with_its_own_values() {
    for report in [passed(), failed_extra_job(), failed_job(), not_assessed_report(), provider_failure(None)] {
        let s = ExportService::new(None);
        s.recorder().record(request(), report.clone(), T0);
        assert_eq!(s.prepare(&shown(), T0 + 5).unwrap().bytes, build(&report, T0).unwrap());
    }
}

#[test]
fn a_completion_time_before_2026_cannot_be_exported() {
    let s = service_with_passed_at(1_700_000_000);
    assert_eq!(s.prepare(&shown(), 1_700_000_010).unwrap_err().code, "CI_EXPORT_INTERNAL");
}

#[test]
fn recording_and_preparing_write_nothing() {
    let (_tmp, base) = temp_anchor();
    let s = ExportService::new(Some(base.clone()));
    s.recorder().record(request(), passed(), T0);
    s.prepare(&shown(), T0 + 1).unwrap();
    assert!(listing(&base).is_empty(), "no automatic disk write");
}

// ---------------------------------------------------------------------------------------------------------------------
// Writing through the C1a writer
// ---------------------------------------------------------------------------------------------------------------------

#[test]
fn the_first_export_creates_the_snapshot_and_the_second_replaces_it() {
    let (_tmp, base) = temp_anchor();
    let s = ExportService::new(Some(base.clone()));
    s.recorder().record(request(), passed(), T0);
    let p = s.prepare(&shown(), T0 + 1).unwrap();
    let r = write_prepared(s.anchor(), &p).unwrap();
    assert_eq!(r.schema, RESULT_SCHEMA);
    assert_eq!(r.outcome, ExportOutcome::Created);
    assert_eq!(r.recorded_at, "2026-11-22T12:00:00Z");
    assert_eq!(r.valid_until, "2026-11-22T13:00:00Z");
    let file = base.join(SNAPSHOT_DIR).join(SNAPSHOT_FILE);
    assert_eq!(fs::read(&file).unwrap(), p.bytes);

    s.recorder().record(request(), failed_job(), T0 + 60);
    let p2 = s.prepare(&shown(), T0 + 61).unwrap();
    let r2 = write_prepared(s.anchor(), &p2).unwrap();
    assert!(matches!(r2.outcome, ExportOutcome::Replaced | ExportOutcome::ReplacedOldKept));
    assert_eq!(fs::read(&file).unwrap(), p2.bytes);
    assert_eq!(listing(&base), [SNAPSHOT_DIR]);
}

#[test]
fn no_anchor_or_a_missing_anchor_fails_closed_and_creates_nothing() {
    let s = service_with_passed_at(T0);
    let p = s.prepare(&shown(), T0 + 1).unwrap();
    assert_eq!(write_prepared(None, &p).unwrap_err().code, "CI_EXPORT_FOLDER_UNAVAILABLE");
    let (_tmp, base) = temp_anchor();
    let missing = base.join("not-there");
    assert_eq!(write_prepared(Some(missing.as_path()), &p).unwrap_err().code, "CI_EXPORT_FOLDER_UNAVAILABLE");
    assert!(!missing.exists());
    assert!(listing(&base).is_empty());
}

#[test]
fn a_destination_that_is_a_folder_is_refused_and_untouched() {
    let (_tmp, base) = temp_anchor();
    let s = ExportService::new(Some(base.clone()));
    s.recorder().record(request(), passed(), T0);
    let p = s.prepare(&shown(), T0 + 1).unwrap();
    write_prepared(s.anchor(), &p).unwrap();
    let file = base.join(SNAPSHOT_DIR).join(SNAPSHOT_FILE);
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    fs::write(file.join("keep.txt"), b"keep").unwrap();
    let e = write_prepared(s.anchor(), &p).unwrap_err();
    assert_eq!(e.code, "CI_EXPORT_DESTINATION_REFUSED");
    assert_eq!(fs::read(file.join("keep.txt")).unwrap(), b"keep");
}

#[test]
fn the_export_anchor_is_opened_without_following_links() {
    // The C1a tests cover link refusal below the anchor; this checks that the export path uses the no-follow anchor walk itself.
    let (_tmp, base) = temp_anchor();
    let real = base.join("real");
    fs::create_dir_all(&real).unwrap();
    let link = base.join("link");
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&real, &link).is_ok();
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_dir(&real, &link).is_ok();
    if !made {
        println!("NOT_RUN: symbolic link creation is not permitted here; this test made no assertion");
        return;
    }
    let s = service_with_passed_at(T0);
    let p = s.prepare(&shown(), T0 + 1).unwrap();
    assert_eq!(write_prepared(Some(link.as_path()), &p).unwrap_err().code, "CI_EXPORT_FOLDER_UNAVAILABLE");
    assert!(listing(&real).is_empty(), "nothing written through the link");
    assert!(Dir::open_anchor(&link).is_err());
}

// ---------------------------------------------------------------------------------------------------------------------
// Closed mapping
// ---------------------------------------------------------------------------------------------------------------------

#[test]
fn every_write_failure_maps_to_a_closed_code_without_paths_or_os_text() {
    let cases = [
        (WriteError::Folder(FsError::Link), "CI_EXPORT_FOLDER_REFUSED"),
        (WriteError::FolderNotOwnerOnly, "CI_EXPORT_FOLDER_REFUSED"),
        (WriteError::Stage(FsError::Io), "CI_EXPORT_NOT_WRITTEN"),
        (WriteError::StageMismatch, "CI_EXPORT_NOT_WRITTEN"),
        (WriteError::Publish(FsError::Exists), "CI_EXPORT_NOT_WRITTEN"),
        (WriteError::DestinationRefused(FsError::NotFile), "CI_EXPORT_DESTINATION_REFUSED"),
        (WriteError::PublishedUnreadable(FsError::Io), "CI_EXPORT_PUBLISHED_UNVERIFIED"),
        (WriteError::PublishedMismatch, "CI_EXPORT_PUBLISHED_UNVERIFIED"),
        (WriteError::InvalidInput, "CI_EXPORT_INTERNAL"),
    ];
    for (error, code) in cases {
        for staging_left_behind in [false, true] {
            let e = write_error(Failure { error, staging_left_behind });
            assert_eq!(e.code, code);
            assert_eq!(e.message.contains("geçici bir dosya"), staging_left_behind, "{code}");
            assert!(!e.message.contains('\\') && !e.message.contains('/') && !e.message.contains("os error"), "{code}: {}", e.message);
        }
    }
    let unverified = write_error(Failure { error: WriteError::PublishedMismatch, staging_left_behind: false });
    assert!(unverified.message.contains("Geri alma yapılmadı"), "never a rollback claim after publication");
}

#[test]
fn written_outcomes_map_one_to_one_and_times_are_exact_utc() {
    for (w, o) in [
        (WriteOutcome::Created, ExportOutcome::Created),
        (WriteOutcome::Replaced, ExportOutcome::Replaced),
        (WriteOutcome::ReplacedOldKept, ExportOutcome::ReplacedOldKept),
    ] {
        let r = result_of(Written { outcome: w, directory_flushed: false }, T0).unwrap();
        assert_eq!(r.outcome, o);
        assert!(!r.directory_flushed);
    }
    let json =
        serde_json::to_value(result_of(Written { outcome: WriteOutcome::ReplacedOldKept, directory_flushed: true }, T0).unwrap()).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"schema": "atm.ci-export.v1", "outcome": "REPLACED_OLD_KEPT", "directoryFlushed": true,
            "recordedAt": "2026-11-22T12:00:00Z", "validUntil": "2026-11-22T13:00:00Z"})
    );
    assert_eq!(utc_text(T0).as_deref(), Some("2026-11-22T12:00:00Z"));
    assert_eq!(utc_text(1_700_000_000), None);
}

#[test]
fn the_assessment_and_the_export_share_one_single_flight_token() {
    let commands = include_str!("commands.rs");
    let export = commands.split("pub async fn export_atm_checkpoint_snapshot").nth(1).unwrap();
    assert!(export.contains("crate::ece_ci_live::InFlight::try_acquire(&state.ci_assess_in_flight)"));
    assert!(export.find("try_acquire").unwrap() < export.find(".prepare(").unwrap(), "the token is held before the record is read");
    let assess = commands
        .split("pub async fn assess_atm_checkpoint")
        .nth(1)
        .unwrap()
        .split("pub async fn export_atm_checkpoint_snapshot")
        .next()
        .unwrap();
    let held = assess.find("let _held = token;").unwrap();
    let recorded = assess.find("recorder.record(").unwrap();
    assert!(held < recorded, "the record is made inside the worker while the token is held");
    assert!(assess.find("begin_assessment()").unwrap() > assess.find("try_acquire").unwrap(), "cleared only after the token is taken");
}

// ---------------------------------------------------------------------------------------------------------------------
// CI-only end-to-end step (master order Phase 2.4). Run explicitly: `cargo test -- --ignored e2e_` with ATM_E2E_SNAPSHOT_ANCHOR set.
// ---------------------------------------------------------------------------------------------------------------------

#[test]
#[ignore = "CI end-to-end step only: needs ATM_E2E_SNAPSHOT_ANCHOR"]
fn e2e_export_writes_the_snapshot_for_the_mcp_reader() {
    let anchor = PathBuf::from(std::env::var_os("ATM_E2E_SNAPSHOT_ANCHOR").expect("ATM_E2E_SNAPSHOT_ANCHOR must be set for this step"));
    let now = chrono::Utc::now().timestamp();
    let s = ExportService::new(Some(anchor));
    s.recorder().record(request(), passed(), now);
    let p = s.prepare(&shown(), now).unwrap();
    let r = write_prepared(s.anchor(), &p).expect("export into the runner's local application folder");
    println!(
        "E2E_EXPORT outcome={:?} recordedAt={} commit={COMMIT} run={RUN_ID} attempt=1 bytes={}",
        r.outcome,
        r.recorded_at,
        p.bytes.len()
    );
}
