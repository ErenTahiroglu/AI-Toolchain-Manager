//! ATM MCP #60, S2-C1b tests of `mcp_export`: the in-memory binding, the refusal order, the time rules and the closed error mapping.
//!
//! Every file operation happens in a temporary folder. Nothing touches the real data folder, except the `#[ignore]`d end-to-end test
//! that the CI workflow runs explicitly; it writes only on the GitHub-hosted runner account (`e2e_guard`, RT-07 review B2).

use crate::ece_ci::CiEvidenceRequest;
use crate::managed_fs::{Dir, FsError};
use crate::mcp_export::{
    result_of, utc_text, valid_assessment_id, write_error, write_prepared, ExportCheckpointRequest, ExportOutcome, ExportService,
    RESULT_SCHEMA, VALIDITY_SECONDS,
};
use crate::mcp_snapshot::{build, Failure, Publication, WriteError, WriteOutcome, Written, SNAPSHOT_DIR, SNAPSHOT_FILE};
use crate::mcp_snapshot_tests::{failed_extra_job, failed_job, not_assessed_report, passed, provider_failure, request, COMMIT, RUN_ID, T0};
use std::{fs, path::PathBuf};

/// A well-formed id that no recorder issued.
const ID0: &str = "00000000000000000000000000000000";

fn ask(id: &str, commit: &str, run_id: u64, run_attempt: u32) -> ExportCheckpointRequest {
    ExportCheckpointRequest { assessment_id: id.to_string(), commit_sha: commit.to_string(), run_id, run_attempt }
}

fn shown(id: &str) -> ExportCheckpointRequest {
    ask(id, COMMIT, RUN_ID, 1)
}

fn service_with_passed_at(t: i64) -> (ExportService, String) {
    let s = ExportService::new(None);
    let id = s.recorder().record(request(), passed(), t);
    (s, id)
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
    assert_eq!(s.prepare(&shown(ID0), T0).unwrap_err().code, "CI_EXPORT_NO_RESULT");
}

#[test]
fn a_new_assessment_clears_the_record_so_an_old_result_is_never_exported_as_the_new_one() {
    let (s, id) = service_with_passed_at(T0);
    assert!(s.prepare(&shown(&id), T0 + 1).is_ok());
    s.begin_assessment();
    assert_eq!(s.prepare(&shown(&id), T0 + 1).unwrap_err().code, "CI_EXPORT_NO_RESULT");
}

#[test]
fn another_commit_run_or_attempt_is_superseded() {
    let (s, id) = service_with_passed_at(T0);
    for other in [ask(&id, &"a".repeat(40), RUN_ID, 1), ask(&id, COMMIT, RUN_ID + 1, 1), ask(&id, COMMIT, RUN_ID, 2)] {
        assert_eq!(s.prepare(&other, T0 + 1).unwrap_err().code, "CI_EXPORT_SUPERSEDED");
    }
}

#[test]
fn a_later_record_replaces_the_earlier_one() {
    let (s, id) = service_with_passed_at(T0);
    let later = CiEvidenceRequest::new(COMMIT, RUN_ID, 2).unwrap();
    let later_id = s.recorder().record(later, failed_job(), T0 + 10);
    assert_eq!(s.prepare(&shown(&id), T0 + 20).unwrap_err().code, "CI_EXPORT_SUPERSEDED");
    assert_eq!(s.prepare(&ask(&id, COMMIT, RUN_ID, 2), T0 + 20).unwrap_err().code, "CI_EXPORT_SUPERSEDED", "old id, new tuple");
    assert!(s.prepare(&ask(&later_id, COMMIT, RUN_ID, 2), T0 + 20).is_ok());
}

#[test]
fn invalid_input_is_refused_with_export_codes_before_anything_else() {
    let s = ExportService::new(None); // no record: an invalid input must still be reported as invalid input first
    assert_eq!(s.prepare(&ask(ID0, "ABC", RUN_ID, 1), T0).unwrap_err().code, "CI_EXPORT_INVALID_COMMIT");
    assert_eq!(s.prepare(&ask(ID0, COMMIT, 0, 1), T0).unwrap_err().code, "CI_EXPORT_INVALID_RUN_ID");
    assert_eq!(s.prepare(&ask(ID0, COMMIT, 9_007_199_254_740_992, 1), T0).unwrap_err().code, "CI_EXPORT_INVALID_RUN_ID");
    assert_eq!(s.prepare(&ask(ID0, COMMIT, RUN_ID, 0), T0).unwrap_err().code, "CI_EXPORT_INVALID_ATTEMPT");
    assert_eq!(s.prepare(&ask(ID0, COMMIT, RUN_ID, 1001), T0).unwrap_err().code, "CI_EXPORT_INVALID_ATTEMPT");
    let bads =
        [String::new(), "0".to_string(), "0".repeat(31), "0".repeat(33), "A".repeat(32), "g".repeat(32), format!("{}\n", "0".repeat(31))];
    for bad in bads {
        assert_eq!(s.prepare(&shown(&bad), T0).unwrap_err().code, "CI_EXPORT_INVALID_ASSESSMENT_ID", "{bad:?}");
    }
    assert_eq!(crate::mcp_export::check_input(&ask(ID0, "ABC", RUN_ID, 1)).unwrap_err().code, "CI_EXPORT_INVALID_COMMIT");
    assert!(crate::mcp_export::check_input(&shown(ID0)).is_ok());
}

#[test]
fn the_validity_window_is_one_hour_from_assessment_completion_and_a_backwards_clock_is_refused() {
    let (s, id) = service_with_passed_at(T0);
    assert!(s.prepare(&shown(&id), T0).is_ok());
    assert!(s.prepare(&shown(&id), T0 + VALIDITY_SECONDS).is_ok());
    assert_eq!(s.prepare(&shown(&id), T0 + VALIDITY_SECONDS + 1).unwrap_err().code, "CI_EXPORT_EXPIRED");
    assert_eq!(s.prepare(&shown(&id), T0 - 1).unwrap_err().code, "CI_EXPORT_EXPIRED");
    assert_eq!(s.prepare(&shown(&id), i64::MIN).unwrap_err().code, "CI_EXPORT_EXPIRED");
}

#[test]
fn the_snapshot_time_is_the_assessment_completion_time_not_the_export_time() {
    let (s, id) = service_with_passed_at(T0);
    let p = s.prepare(&shown(&id), T0 + 1800).unwrap();
    assert_eq!(p.recorded_at_unix, T0);
    assert_eq!(p.bytes, build(&passed(), T0).unwrap());
    let v: serde_json::Value = serde_json::from_slice(&p.bytes).unwrap();
    assert_eq!(v["recordedAt"], "2026-11-22T12:00:00Z");
}

#[test]
fn every_report_class_is_exported_with_its_own_values() {
    for report in [passed(), failed_extra_job(), failed_job(), not_assessed_report(), provider_failure(None)] {
        let s = ExportService::new(None);
        let id = s.recorder().record(request(), report.clone(), T0);
        assert_eq!(s.prepare(&shown(&id), T0 + 5).unwrap().bytes, build(&report, T0).unwrap());
    }
}

#[test]
fn a_completion_time_before_2026_cannot_be_exported() {
    let (s, id) = service_with_passed_at(1_700_000_000);
    assert_eq!(s.prepare(&shown(&id), 1_700_000_010).unwrap_err().code, "CI_EXPORT_INTERNAL");
}

#[test]
fn recording_and_preparing_write_nothing() {
    let (_tmp, base) = temp_anchor();
    let s = ExportService::new(Some(base.clone()));
    let id = s.recorder().record(request(), passed(), T0);
    s.prepare(&shown(&id), T0 + 1).unwrap();
    assert!(listing(&base).is_empty(), "no automatic disk write");
}

// ---------------------------------------------------------------------------------------------------------------------
// Writing through the C1a writer
// ---------------------------------------------------------------------------------------------------------------------

#[test]
fn the_first_export_creates_the_snapshot_and_the_second_replaces_it() {
    let (_tmp, base) = temp_anchor();
    let s = ExportService::new(Some(base.clone()));
    let id = s.recorder().record(request(), passed(), T0);
    let p = s.prepare(&shown(&id), T0 + 1).unwrap();
    let r = write_prepared(s.anchor(), &p).unwrap();
    assert_eq!(r.schema, RESULT_SCHEMA);
    assert_eq!(r.outcome, ExportOutcome::Created);
    assert_eq!(r.recorded_at, "2026-11-22T12:00:00Z");
    assert_eq!(r.valid_until, "2026-11-22T13:00:00Z");
    let file = base.join(SNAPSHOT_DIR).join(SNAPSHOT_FILE);
    assert_eq!(fs::read(&file).unwrap(), p.bytes);

    let id = s.recorder().record(request(), failed_job(), T0 + 60);
    let p2 = s.prepare(&shown(&id), T0 + 61).unwrap();
    let r2 = write_prepared(s.anchor(), &p2).unwrap();
    assert!(matches!(r2.outcome, ExportOutcome::Replaced | ExportOutcome::ReplacedOldKept));
    assert_eq!(fs::read(&file).unwrap(), p2.bytes);
    assert_eq!(listing(&base), [SNAPSHOT_DIR]);
}

#[test]
fn no_anchor_or_a_missing_anchor_fails_closed_and_creates_nothing() {
    let (s, id) = service_with_passed_at(T0);
    let p = s.prepare(&shown(&id), T0 + 1).unwrap();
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
    let id = s.recorder().record(request(), passed(), T0);
    let p = s.prepare(&shown(&id), T0 + 1).unwrap();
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
    let (s, id) = service_with_passed_at(T0);
    let p = s.prepare(&shown(&id), T0 + 1).unwrap();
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
        (WriteError::StageNotOwnerOnly, "CI_EXPORT_NOT_WRITTEN"),
        (WriteError::Publish(FsError::Exists), "CI_EXPORT_NOT_WRITTEN"),
        (WriteError::DestinationRefused(FsError::NotFile), "CI_EXPORT_DESTINATION_REFUSED"),
        (WriteError::PublishedUnreadable(FsError::Io), "CI_EXPORT_PUBLISHED_UNVERIFIED"),
        (WriteError::PublishedMismatch, "CI_EXPORT_PUBLISHED_UNVERIFIED"),
        (WriteError::PublishedFileNotOwnerOnly, "CI_EXPORT_PUBLISHED_UNVERIFIED"),
        (WriteError::InvalidInput, "CI_EXPORT_INTERNAL"),
        (WriteError::RetainedLimit, "CI_EXPORT_NOT_WRITTEN"),
        (WriteError::FolderTooManyEntries, "CI_EXPORT_FOLDER_REFUSED"),
    ];
    for (error, code) in cases {
        // a published-after failure is never reported with the before-publication codes, and vice versa
        let publication = if code == "CI_EXPORT_PUBLISHED_UNVERIFIED" { Publication::Published } else { Publication::NotPublished };
        for staging_left_behind in [false, true] {
            let e = write_error(Failure { error, staging_left_behind, publication, displaced_kept: false });
            assert_eq!(e.code, code);
            assert_eq!(e.message.contains("geçici bir dosya"), staging_left_behind, "{code}");
            assert!(!e.message.contains('\\') && !e.message.contains('/') && !e.message.contains("os error"), "{code}: {}", e.message);
        }
    }
    let unverified = write_error(Failure {
        error: WriteError::PublishedMismatch,
        staging_left_behind: false,
        publication: Publication::Published,
        displaced_kept: false,
    });
    assert!(unverified.message.contains("Geri alma yapılmadı"), "never a rollback claim after publication");
}

/// R3.1 (N1/N5): a verified Windows rollback reports "not written"; the same error with an unconfirmed state is NEVER reported that way.
#[test]
fn a_confirmed_rollback_is_not_written_and_an_unconfirmed_one_never_is() {
    for error in [WriteError::PublishedUnreadable(FsError::Io), WriteError::PublishedMismatch, WriteError::PublishedFileNotOwnerOnly] {
        let f = |publication, displaced_kept| write_error(Failure { error, staging_left_behind: false, publication, displaced_kept });
        let ok = f(Publication::NotPublished, false);
        assert_eq!(ok.code, "CI_EXPORT_NOT_WRITTEN");
        assert!(ok.message.contains("yeniden okunarak doğrulandı"), "{}", ok.message);
        assert!(!ok.message.contains("Geri alma yapılmadı"));
        assert_eq!(f(Publication::Published, true).code, "CI_EXPORT_PUBLISHED_UNVERIFIED");
        assert_eq!(f(Publication::PreviousDisplaced, true).code, "CI_EXPORT_PREVIOUS_DISPLACED");
        assert_eq!(f(Publication::Uncertain, true).code, "CI_EXPORT_STATE_UNCERTAIN");
    }
}

#[test]
fn written_outcomes_map_one_to_one_and_times_are_exact_utc() {
    for (w, o) in [
        (WriteOutcome::Created, ExportOutcome::Created),
        (WriteOutcome::Replaced, ExportOutcome::Replaced),
        (WriteOutcome::ReplacedOldKept, ExportOutcome::ReplacedOldKept),
        (WriteOutcome::ReplacedOldUnconfirmed, ExportOutcome::ReplacedOldUnconfirmed),
        (WriteOutcome::Unchanged, ExportOutcome::Unchanged),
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
            "recordedAt": "2026-11-22T12:00:00Z", "validUntil": "2026-11-22T13:00:00Z", "locationMode": "NATIVE"})
    );
    assert_eq!(utc_text(T0).as_deref(), Some("2026-11-22T12:00:00Z"));
    assert_eq!(utc_text(1_700_000_000), None);
}

// ---------------------------------------------------------------------------------------------------------------------
// RT-01: the export names exactly the displayed assessment
// ---------------------------------------------------------------------------------------------------------------------

#[test]
fn rt01_two_reports_for_the_same_checkpoint_have_different_ids_and_only_the_named_one_is_exported() {
    let s = ExportService::new(None);
    // the page displays A (a pass) ...
    let id_a = s.recorder().record(request(), passed(), T0);
    // ... then another assessment of the SAME commit, run and attempt completes with B (a provider failure)
    let id_b = s.recorder().record(request(), provider_failure(None), T0 + 5);
    assert_ne!(id_a, id_b);
    assert!(valid_assessment_id(&id_a) && valid_assessment_id(&id_b));
    // exporting what the page shows (A) is refused: B is never written in A's name
    assert_eq!(s.prepare(&shown(&id_a), T0 + 6).unwrap_err().code, "CI_EXPORT_SUPERSEDED");
    // only B's own id exports B, with B's bytes
    assert_eq!(s.prepare(&shown(&id_b), T0 + 6).unwrap().bytes, build(&provider_failure(None), T0 + 5).unwrap());
    // a new assessment clears the record: even the latest id is then refused
    s.begin_assessment();
    assert_eq!(s.prepare(&shown(&id_b), T0 + 7).unwrap_err().code, "CI_EXPORT_NO_RESULT");
}

#[test]
fn rt01_ids_are_opaque_and_unique_and_an_unknown_well_formed_id_is_superseded() {
    let s = ExportService::new(None);
    let ids: std::collections::HashSet<String> = (0..64).map(|i| s.recorder().record(request(), passed(), T0 + i)).collect();
    assert_eq!(ids.len(), 64);
    assert!(ids.iter().all(|id| valid_assessment_id(id)));
    assert_eq!(s.prepare(&shown(ID0), T0 + 64).unwrap_err().code, "CI_EXPORT_SUPERSEDED");
}

#[test]
fn rt01_the_export_request_is_closed_and_carries_no_report() {
    let ok = format!(r#"{{"assessmentId":"{ID0}","commitSha":"{COMMIT}","runId":{RUN_ID},"runAttempt":1}}"#);
    assert!(serde_json::from_str::<ExportCheckpointRequest>(&ok).is_ok());
    let with_report = format!(r#"{{"assessmentId":"{ID0}","commitSha":"{COMMIT}","runId":{RUN_ID},"runAttempt":1,"report":{{}}}}"#);
    assert!(serde_json::from_str::<ExportCheckpointRequest>(&with_report).is_err(), "a report from the WebView is refused");
    let without_id = format!(r#"{{"commitSha":"{COMMIT}","runId":{RUN_ID},"runAttempt":1}}"#);
    assert!(serde_json::from_str::<ExportCheckpointRequest>(&without_id).is_err(), "the id is required");
}

#[test]
fn rt01_the_assessment_answer_carries_the_id_with_the_report() {
    let commands = include_str!("commands.rs");
    let assess = commands
        .split("pub async fn assess_atm_checkpoint")
        .nth(1)
        .unwrap()
        .split("pub async fn export_atm_checkpoint_snapshot")
        .next()
        .unwrap();
    assert!(assess.contains("AppResult<crate::mcp_export::AssessedCheckpoint>"));
    assert!(assess.contains("let assessment_id = recorder.record("));
    let export = commands.split("pub async fn export_atm_checkpoint_snapshot").nth(1).unwrap();
    assert!(export.contains("request: crate::mcp_export::ExportCheckpointRequest"));
}

// ---------------------------------------------------------------------------------------------------------------------
// RT-03: the message never says "unchanged" when the slot may have changed
// ---------------------------------------------------------------------------------------------------------------------

#[test]
fn rt03_uncertain_and_displaced_states_have_their_own_codes() {
    let f = |error, publication, displaced_kept, staging_left_behind| {
        write_error(Failure { error, staging_left_behind, publication, displaced_kept })
    };
    for error in [WriteError::Publish(FsError::Io), WriteError::Publish(FsError::Changed), WriteError::Stage(FsError::Io)] {
        let e = f(error, Publication::Uncertain, false, true);
        assert_eq!(e.code, "CI_EXPORT_STATE_UNCERTAIN");
        assert!(!e.message.contains("değiştirilmedi") && !e.message.contains("hiçbir şey yazılmadı"), "{}", e.message);
        assert!(e.message.contains("geçici bir dosya"));
    }
    let d = f(WriteError::Publish(FsError::Exists), Publication::PreviousDisplaced, true, false);
    assert_eq!(d.code, "CI_EXPORT_PREVIOUS_DISPLACED");
    assert!(d.message.contains("Önceki kayıt kanıt klasöründe geçici bir adla duruyor"));
    assert!(!d.message.contains("değiştirilmedi"));
    // a read-back failure after a replacement that kept the displaced old file keeps that warning
    let r = f(WriteError::PublishedUnreadable(FsError::Io), Publication::Published, true, false);
    assert_eq!(r.code, "CI_EXPORT_PUBLISHED_UNVERIFIED");
    assert!(r.message.contains("Önceki kayıt kanıt klasöründe geçici bir adla duruyor"));
    // only NotPublished may say that the previous record did not change
    let n = f(WriteError::Publish(FsError::Exists), Publication::NotPublished, false, false);
    assert_eq!(n.code, "CI_EXPORT_NOT_WRITTEN");
    assert!(n.message.contains("değiştirilmedi"));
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
// CI-only end-to-end step (master order Phase 2.4). Run explicitly by exact name on a GitHub-hosted runner with ATM_E2E_RUN_ID set.
// CR-04: the chain writes only inside a disposable root that the native test setup creates under the runner's temporary folder
// (`ATM_E2E_DISPOSABLE_ROOT`, checked by `e2e_guard`). It never touches the account's real application folder. The snapshot must be
// absent before and created (never replaced) by this step.
// ---------------------------------------------------------------------------------------------------------------------

/// R3.3 (R31-01), step 0 of the chain: THIS test setup creates the disposable root below the runner temp folder (native create-only calls
/// through the opened `RUNNER_TEMP` handle; an existing root is refused, never adopted) and the application folder inside it, and records both
/// NATIVE identities in the pin file (outside the root). Every later step compares against these identities before it writes, and writes
/// through the verified handles. The shell creates nothing.
#[test]
#[ignore = "CI end-to-end step only: disposable root on a GitHub-hosted runner, see e2e_guard"]
fn e2e_bind_disposable_root() {
    crate::e2e_guard::create_fixture_or_panic();
    println!("E2E_FIXTURE_CREATED created_by=native_test_setup create_only=true root_identity_captured=true app_identity_captured=true identity=native");
}

/// R3.3 (R31-01), the last step of the chain: the root AND the application folder are still the objects that step 0 recorded. The application
/// never removes the root; the hosted runner disposes of it.
#[test]
#[ignore = "CI end-to-end step only: disposable root on a GitHub-hosted runner, see e2e_guard"]
fn e2e_root_is_still_the_bound_root() {
    crate::e2e_guard::assert_fixture_still_bound();
    println!("E2E_FIXTURE_STILL_BOUND root_identity=unchanged app_identity=unchanged retained_for_runner_disposal=true application_directed_deletion=none");
}

#[test]
#[ignore = "CI end-to-end step only: disposable root on a GitHub-hosted runner, see e2e_guard"]
fn e2e_export_writes_the_snapshot_for_the_mcp_reader() {
    // R3.3 (R31-01): the VERIFIED application-folder handle (root and application identities compared with the pin BEFORE anything is
    // written). The snapshot is written through that handle; no path is opened again.
    let app = crate::e2e_guard::bound_app_or_panic();
    assert!(app.child(SNAPSHOT_DIR).is_err(), "E2E_GUARD_SNAPSHOT_ALREADY_PRESENT (the evidence folder must not exist yet)");
    let now = chrono::Utc::now().timestamp();
    let s = ExportService::new(None);
    let id = s.recorder().record(request(), passed(), now);
    let p = s.prepare(&shown(&id), now).unwrap();
    // review MINOR 3: the real serializer output, written CREATE-ONLY (an entry that appears after the check is refused, never replaced)
    let written = crate::mcp_snapshot::write_file(
        &app,
        crate::mcp_snapshot::EvidenceFile::CheckpointSnapshot,
        crate::mcp_snapshot::Slot::CreateOnly,
        &p.bytes,
    )
    .expect("export into the disposable root");
    drop(app); // the bracketing check opens the folders again
    crate::e2e_guard::assert_fixture_still_bound();
    let r = result_of(written, p.recorded_at_unix).unwrap();
    assert_eq!(r.outcome, ExportOutcome::Created, "the step creates the snapshot; it never replaces one");
    println!(
        "E2E_EXPORT outcome={:?} recordedAt={} commit={COMMIT} run={RUN_ID} attempt=1 bytes={}",
        r.outcome,
        r.recorded_at,
        p.bytes.len()
    );
}

/// CR-08: the service reports the mode of its start-up anchor; `new` (tests, no isolation) is native; an isolation anchor is marked as
/// invisible to MCP and never changes the anchor path.
#[test]
fn the_service_reports_the_location_mode_of_its_anchor() {
    use crate::evidence_location::{choose_anchor, LocationMode};
    use std::ffi::OsString;
    assert_eq!(ExportService::new(None).location_mode(), LocationMode::Native);
    let native = Some(std::path::PathBuf::from("native-base"));
    let isolated = ExportService::with_location(choose_anchor(Some(OsString::from("iso")), native.clone()));
    assert_eq!(isolated.location_mode(), LocationMode::Isolated);
    assert_eq!(isolated.anchor(), Some(std::path::Path::new("iso")));
    let normal = ExportService::with_location(choose_anchor(None, native));
    assert_eq!(normal.location_mode(), LocationMode::Native);
    assert_eq!(normal.anchor(), Some(std::path::Path::new("native-base")));
}
