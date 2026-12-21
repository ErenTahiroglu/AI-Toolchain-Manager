//! ATM MCP #60, S2-C1a tests of `mcp_snapshot`: the pure serializer and the atomic writer.
//!
//! The real ECE evaluator (fed by an in-memory `MockGitHubProvider`) produces the successful, failed and provider-failure reports.
//! Two report shapes are built as struct literals, copied from `ece_ci.rs` (`provider_unavailable`, which is private): they are CONSTRUCTED
//! from source, not recorded. Every file operation happens in a temporary folder with made-up names. Nothing touches the real data
//! folder. The expected values are written out, not computed with the code under test.
//!
//! WHAT THESE TESTS DO NOT PROVE (labelled in the report): that C0's `evaluate_snapshot` accepts these bytes (the two crates share no
//! build), that the 60-minute window works (that is C0's), macOS behaviour (this was written on Windows), and the macOS-only
//! `DisplacedKept` path.

use crate::ece_ci::{
    assess_ci_evidence, not_assessed, AuthorizationState, BlockingClass, CiEvidenceReport, CiEvidenceRequest, CiResult, ErrorClass,
    EvidenceAvailability, Freshness, Limitation, Outcome, Provenance, ProviderFailureKind, ReviewState, ECE_REVISION, POLICY_FILE_SHA256,
    POLICY_ID, REPORT_SCHEMA_VERSION, REPOSITORY_FULL_NAME, REPOSITORY_ID, REPOSITORY_NAME, REPOSITORY_OWNER, WORKFLOW_PATH,
};
use crate::managed_fs::{hook, valid_name, Dir, FsError, ReplaceOutcome};
use crate::mcp_snapshot::{
    self as snap, build, fault, outcome_of_replace, BuildError, WriteError, WriteOutcome, MAX_RECORDED_AT_UNIX, MAX_SNAPSHOT_BYTES,
    MIN_RECORDED_AT_UNIX, SNAPSHOT_DIR, SNAPSHOT_FILE, SNAPSHOT_SCHEMA, SOURCE_LABEL,
};
use ece_lib::github::models::{
    GitHubCommit, GitHubCommitDetails, GitHubJob, GitHubRepository, GitHubRunRepo, GitHubUser, GitHubWorkflowRun,
};
use ece_lib::github::{GitHubClientError, MockGitHubProvider};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) const COMMIT: &str = "dd37b04f730569c3a8ad1b929ee6b80052ef22e2";
pub(crate) const RUN_ID: u64 = 41_217_731_446;
/// 2026-11-22T12:00:00Z
pub(crate) const T0: i64 = 1_795_348_800;

// ---------------------------------------------------------------------------------------------------------------------
// Reports: the real ECE evaluator with a mock provider (same helpers as `ece_ci_tests.rs`, which keeps them private)
// ---------------------------------------------------------------------------------------------------------------------

pub(crate) fn request() -> CiEvidenceRequest {
    CiEvidenceRequest::new(COMMIT, RUN_ID, 1).unwrap()
}

fn repo() -> GitHubRepository {
    GitHubRepository {
        id: REPOSITORY_ID,
        name: REPOSITORY_NAME.to_string(),
        full_name: REPOSITORY_FULL_NAME.to_string(),
        owner: GitHubUser { login: REPOSITORY_OWNER.to_string(), id: 149_682_795 },
        default_branch: Some("main".to_string()),
    }
}

fn commit(message: &str) -> GitHubCommit {
    GitHubCommit { sha: COMMIT.to_string(), commit: GitHubCommitDetails { message: Some(message.to_string()), author: None } }
}

fn run() -> GitHubWorkflowRun {
    GitHubWorkflowRun {
        id: RUN_ID,
        name: Some("CI".to_string()),
        head_sha: COMMIT.to_string(),
        path: Some(WORKFLOW_PATH.to_string()),
        run_attempt: 1,
        event: Some("push".to_string()),
        status: "completed".to_string(),
        conclusion: Some("success".to_string()),
        repository: Some(GitHubRunRepo { id: REPOSITORY_ID, full_name: REPOSITORY_FULL_NAME.to_string() }),
    }
}

fn job(id: u64, name: &str, conclusion: &str) -> GitHubJob {
    GitHubJob {
        id,
        name: name.to_string(),
        status: "completed".to_string(),
        conclusion: Some(conclusion.to_string()),
        started_at: None,
        completed_at: None,
    }
}

fn healthy_with(commit_message: &str, jobs: Vec<GitHubJob>) -> MockGitHubProvider {
    let mut p = MockGitHubProvider::new();
    p.repo_result = Some(Ok(repo()));
    p.commit_result = Some(Ok(commit(commit_message)));
    p.run_result = Some(Ok(run()));
    p.jobs_result = Some(Ok(jobs));
    p.artifacts_result = Some(Ok(Vec::new()));
    p
}

fn green_jobs() -> Vec<GitHubJob> {
    vec![job(1, "windows-x64", "success"), job(2, "macos-arm64", "success")]
}

pub(crate) fn passed() -> CiEvidenceReport {
    assess_ci_evidence(&healthy_with("synthetic commit", green_jobs()), &request())
}

/// An extra job: every required job passed, but the job set is not the policy's. ECE's `ci` dimension stays `VERIFIED_PASS`.
pub(crate) fn failed_extra_job() -> CiEvidenceReport {
    let mut jobs = green_jobs();
    jobs.push(job(9, "unreviewed-extra", "success"));
    assess_ci_evidence(&healthy_with("synthetic commit", jobs), &request())
}

pub(crate) fn failed_job() -> CiEvidenceReport {
    assess_ci_evidence(
        &healthy_with("synthetic commit", vec![job(1, "windows-x64", "failure"), job(2, "macos-arm64", "success")]),
        &request(),
    )
}

pub(crate) fn not_assessed_report() -> CiEvidenceReport {
    not_assessed(&request(), ErrorClass::MalformedAssessment)
}

fn provenance() -> Provenance {
    Provenance {
        ece_revision: ECE_REVISION,
        policy_id: POLICY_ID,
        policy_file_sha256: POLICY_FILE_SHA256,
        repository: REPOSITORY_FULL_NAME,
        repository_id: REPOSITORY_ID,
        workflow_path: WORKFLOW_PATH,
        commit_sha: COMMIT.to_string(),
        run_id: RUN_ID,
        run_attempt: 1,
    }
}

/// CONSTRUCTED from `ece_ci.rs` `provider_unavailable`: the provider could not supply the evidence.
pub(crate) fn provider_failure(kind: Option<ProviderFailureKind>) -> CiEvidenceReport {
    CiEvidenceReport {
        schema_version: REPORT_SCHEMA_VERSION,
        provenance: provenance(),
        outcome: Outcome::InsufficientEvidence,
        ci: CiResult::UnverifiedRun,
        availability: EvidenceAvailability::Unreachable,
        review: ReviewState::NotEvaluated,
        authorization: AuthorizationState::AuthorizationPending,
        freshness: Freshness::NotEvaluated,
        limitations: vec![Limitation::NoIndependentReview, Limitation::NoHumanAuthorization, Limitation::NotCurrentHeadAttestation],
        blocking: Vec::new(),
        error: Some(ErrorClass::ProviderFailure),
        provider_failure: kind,
    }
}

fn real_provider_failure() -> CiEvidenceReport {
    let mut p = healthy_with("synthetic commit", green_jobs());
    p.run_result = Some(Err(GitHubClientError::Timeout("t".into())));
    assess_ci_evidence(&p, &request())
}

/// CONSTRUCTED (RT-10): the assessed branch with outcome INSUFFICIENT_EVIDENCE (`ece_ci.rs` accepts it; no mocked case reaches it).
fn insufficient_evidence_assessed() -> CiEvidenceReport {
    let mut r = failed_job();
    r.outcome = Outcome::InsufficientEvidence;
    r.ci = CiResult::UnverifiedRun;
    r.blocking = vec![BlockingClass::RunOrJobsNotCompleted];
    r
}

/// CONSTRUCTED (RT-10): several policy failures at once, in the producer's push order.
fn failed_mixed_policy() -> CiEvidenceReport {
    let mut r = failed_job();
    r.blocking = vec![BlockingClass::CommitNotVerified, BlockingClass::RequiredJobsFailedOrMissing, BlockingClass::WorkflowMismatch];
    r
}

fn all_reports() -> Vec<(&'static str, CiEvidenceReport)> {
    vec![
        ("passed", passed()),
        ("failed extra job", failed_extra_job()),
        ("failed job", failed_job()),
        ("not assessed", not_assessed_report()),
        ("provider failure without kind", provider_failure(None)),
        ("provider failure with kind", provider_failure(Some(ProviderFailureKind::Timeout))),
        ("provider failure from the real evaluator", real_provider_failure()),
    ]
}

fn value_of(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).expect("snapshot bytes are JSON")
}

// ---------------------------------------------------------------------------------------------------------------------
// A temporary anchor
// ---------------------------------------------------------------------------------------------------------------------

struct Bed {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    anchor: Dir,
}

fn bed() -> Bed {
    hook::clear();
    hook::set_unsupported(false);
    fault::clear();
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap().join("anchor");
    fs::create_dir_all(&base).unwrap();
    let anchor = Dir::open_anchor(&base).expect("anchor");
    Bed { _tmp: tmp, base, anchor }
}

fn folder(b: &Bed) -> PathBuf {
    b.base.join(SNAPSHOT_DIR)
}

fn destination(b: &Bed) -> PathBuf {
    folder(b).join(SNAPSHOT_FILE)
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// R2-03: the names that are not staging or moved-aside entries. On Windows the staging file is removed by its handle; on macOS (and other
/// non-Windows builds) staging and displaced entries are KEPT and never deleted by a name check, so only these names are comparable.
fn plain_names(dir: &Path) -> Vec<String> {
    names(dir).into_iter().filter(|n| !n.starts_with("stage-") && !n.starts_with("previous-")).collect()
}

/// R2-03: whether a failure before publication reports its own staging file as left behind. Windows removes it; macOS keeps it.
const STAGE_KEPT: bool = !cfg!(windows);

fn payload_a() -> Vec<u8> {
    build(&passed(), T0).unwrap()
}

fn payload_b() -> Vec<u8> {
    build(&failed_extra_job(), T0 + 60).unwrap()
}

fn make_dir_link(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

fn remove_dir_link(link: &Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("cmd").args(["/C", "rmdir"]).arg(link).output();
    }
    #[cfg(unix)]
    {
        let _ = fs::remove_file(link);
    }
}

fn make_file_link(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Part 1: the pure serializer
// ---------------------------------------------------------------------------------------------------------------------

/// The whole snapshot of the NOT_ASSESSED report at T0, written out byte for byte (906 bytes, compact JSON, declaration order).
const EXPECTED_NOT_ASSESSED: &str = r#"{"schema":"atm.ece-checkpoint-snapshot.v1","source":"DESKTOP_REPORTED_UNATTESTED","recordedAt":"2026-11-22T12:00:00Z","report":{"schemaVersion":"atm.ece-ci-assessment.v1","provenance":{"eceRevision":"9f4e53e0a944a7681fb49957f0d5e30597c3148a","policyId":"atm-ci-two-runner-v1","policyFileSha256":"f523eda2bca9d2512dc372fee476bb9dc094d3cebd29b6be27ce2a38df2e1c1f","repository":"ErenTahiroglu/AI-Toolchain-Manager","repositoryId":1413039335,"workflowPath":".github/workflows/ci.yml","commitSha":"dd37b04f730569c3a8ad1b929ee6b80052ef22e2","runId":41217731446,"runAttempt":1},"outcome":"NOT_ASSESSED","ci":"NOT_EVALUATED","availability":"NOT_EVALUATED","review":"NOT_EVALUATED","authorization":"AUTHORIZATION_PENDING","freshness":"NOT_EVALUATED","limitations":["NO_INDEPENDENT_REVIEW","NO_HUMAN_AUTHORIZATION","NOT_CURRENT_HEAD_ATTESTATION"],"blocking":[],"error":"MALFORMED_ASSESSMENT","providerFailure":null}}"#;

#[test]
fn the_exact_bytes_of_a_not_assessed_snapshot_are_written_out() {
    let bytes = build(&not_assessed_report(), T0).unwrap();
    assert_eq!(std::str::from_utf8(&bytes).unwrap(), EXPECTED_NOT_ASSESSED);
    assert_eq!(bytes.len(), 906);
}

#[test]
fn every_snapshot_has_four_root_keys_and_the_report_is_the_serialized_original() {
    for (name, report) in all_reports() {
        let bytes = build(&report, T0).unwrap();
        assert!(bytes.len() <= MAX_SNAPSHOT_BYTES, "{name}");
        let v = value_of(&bytes);
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["recordedAt", "report", "schema", "source"], "{name}");
        assert_eq!(v["schema"], "atm.ece-checkpoint-snapshot.v1", "{name}");
        assert_eq!(v["source"], "DESKTOP_REPORTED_UNATTESTED", "{name}");
        assert_eq!(v["report"], serde_json::to_value(&report).unwrap(), "{name}");
        // the report has the 12 keys and the provenance the 9 keys that C0 requires
        assert_eq!(v["report"].as_object().unwrap().len(), 12, "{name}");
        assert_eq!(v["report"]["provenance"].as_object().unwrap().len(), 9, "{name}");
    }
}

#[test]
fn a_successful_assessment_keeps_its_own_values_and_gains_no_acceptance() {
    let report = passed();
    assert!(report.machine_ci_verified(), "the evaluator must give a machine pass for the mock evidence");
    let v = value_of(&build(&report, T0).unwrap());
    let r = &v["report"];
    assert_eq!(r["outcome"], "ASSESSED_LIMITATIONS");
    assert_eq!(r["ci"], "VERIFIED_PASS");
    assert_eq!(r["review"], "UNREVIEWED");
    assert_eq!(r["authorization"], "AUTHORIZATION_PENDING");
    assert_eq!(r["freshness"], "HISTORICAL_BASELINE");
    assert_eq!(r["blocking"], json!([]));
    assert_eq!(r["error"], Value::Null);
    assert_eq!(r["providerFailure"], Value::Null);
    assert_eq!(r["provenance"]["commitSha"], COMMIT);
    assert_eq!(r["provenance"]["runId"], RUN_ID);
    assert_eq!(r["provenance"]["runAttempt"], 1);
    assert_eq!(v["source"], "DESKTOP_REPORTED_UNATTESTED");
}

#[test]
fn failed_assessments_keep_their_own_values() {
    let extra = failed_extra_job();
    assert_eq!(extra.outcome, Outcome::AssessedFail);
    assert!(extra.blocking.contains(&BlockingClass::UnexpectedJobSet));
    let v = value_of(&build(&extra, T0).unwrap());
    assert_eq!(v["report"]["outcome"], "ASSESSED_FAIL");
    assert_eq!(v["report"]["ci"], "VERIFIED_PASS", "ECE's own dimension is carried unchanged");
    assert!(v["report"]["blocking"].as_array().unwrap().contains(&json!("UNEXPECTED_JOB_SET")));

    let failed = failed_job();
    assert_eq!(failed.outcome, Outcome::AssessedFail);
    let v = value_of(&build(&failed, T0).unwrap());
    assert_eq!(v["report"]["outcome"], "ASSESSED_FAIL");
    assert_eq!(v["report"]["ci"], "FAILED");
    assert!(!failed.machine_ci_verified());
}

#[test]
fn not_assessed_and_provider_failures_keep_their_own_values() {
    let v = value_of(&build(&not_assessed_report(), T0).unwrap());
    assert_eq!(v["report"]["outcome"], "NOT_ASSESSED");
    assert_eq!(v["report"]["ci"], "NOT_EVALUATED");
    assert_eq!(v["report"]["error"], "MALFORMED_ASSESSMENT");

    let without = value_of(&build(&provider_failure(None), T0).unwrap());
    assert_eq!(without["report"]["outcome"], "INSUFFICIENT_EVIDENCE");
    assert_eq!(without["report"]["error"], "PROVIDER_FAILURE");
    assert_eq!(without["report"]["providerFailure"], Value::Null);

    let with = value_of(&build(&provider_failure(Some(ProviderFailureKind::RateLimited)), T0).unwrap());
    assert_eq!(with["report"]["error"], "PROVIDER_FAILURE");
    assert_eq!(with["report"]["providerFailure"], "RATE_LIMITED");
    assert_eq!(with["report"]["ci"], "UNVERIFIED_RUN");

    let real = real_provider_failure();
    assert_eq!(real.error, Some(ErrorClass::ProviderFailure));
    assert_eq!(real.outcome, Outcome::InsufficientEvidence);
}

#[test]
fn recorded_at_is_the_injected_time_in_exact_utc_seconds() {
    let report = not_assessed_report();
    let table: [(i64, &str); 4] = [
        (MIN_RECORDED_AT_UNIX, "2026-01-01T00:00:00Z"),
        (T0, "2026-11-22T12:00:00Z"),
        (1_835_481_599, "2028-02-29T23:59:59Z"),
        (MAX_RECORDED_AT_UNIX, "2100-12-31T23:59:59Z"),
    ];
    for (unix, text) in table {
        let v = value_of(&build(&report, unix).unwrap());
        assert_eq!(v["recordedAt"], text);
        // the text, read back as RFC 3339, is the same second
        assert_eq!(chrono::DateTime::parse_from_rfc3339(text).unwrap().timestamp(), unix);
    }
    for bad in [MIN_RECORDED_AT_UNIX - 1, MAX_RECORDED_AT_UNIX + 1, 0, -1, i64::MIN, i64::MAX] {
        assert_eq!(build(&report, bad), Err(BuildError::TimestampInvalid), "{bad}");
    }
}

#[test]
fn the_time_range_is_the_one_c0_can_read() {
    // C0 reads years 2026 to 2100 only. The bounds are checked against C0's own source text, which this crate does not build.
    let c0 = c0_source();
    assert!(c0.contains("const MIN_YEAR: i64 = 2026;"));
    assert!(c0.contains("const MAX_YEAR: i64 = 2100;"));
    assert_eq!(chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z").unwrap().timestamp(), MIN_RECORDED_AT_UNIX);
    assert_eq!(chrono::DateTime::parse_from_rfc3339("2100-12-31T23:59:59Z").unwrap().timestamp(), MAX_RECORDED_AT_UNIX);
}

#[test]
fn the_snapshot_carries_the_assessment_time_so_that_c0_ages_it_from_there() {
    // C0 computes the age from `recordedAt` (fresh up to and including 3,600 s). This test shows only that two assessment times 3,600 s
    // apart give two `recordedAt` values exactly 3,600 s apart. That C0 then accepts or refuses them is NOT_TESTED in this crate.
    let report = passed();
    let stamp = |t: i64| {
        let v = value_of(&build(&report, t).unwrap());
        chrono::DateTime::parse_from_rfc3339(v["recordedAt"].as_str().unwrap()).unwrap().timestamp()
    };
    assert_eq!(stamp(T0 + 3600) - stamp(T0), 3600);
    assert_eq!(stamp(T0), T0, "the builder never replaces the injected time with another time");
}

#[test]
fn the_size_limit_is_4096_bytes_and_a_report_with_every_class_fits() {
    // worst case: every limitation, every blocking class, the longest names, the largest numbers
    let mut worst = not_assessed_report();
    worst.outcome = Outcome::InsufficientEvidence;
    worst.ci = CiResult::IncompleteSkipped;
    worst.availability = EvidenceAvailability::PartiallyAvailable;
    worst.limitations = vec![
        Limitation::NoIndependentReview,
        Limitation::NoHumanAuthorization,
        Limitation::NotCurrentHeadAttestation,
        Limitation::StandaloneRunAssessment,
        Limitation::CommitSignatureNotVerified,
        Limitation::HostedRunnersOnly,
    ];
    worst.blocking = vec![
        BlockingClass::RepositoryIdentityMismatch,
        BlockingClass::CommitNotVerified,
        BlockingClass::WorkflowMismatch,
        BlockingClass::RunAttemptMismatch,
        BlockingClass::RequiredJobsFailedOrMissing,
        BlockingClass::RequiredJobsSkippedOrCancelled,
        BlockingClass::RunOrJobsNotCompleted,
        BlockingClass::ArtifactExpired,
        BlockingClass::UnexpectedJobSet,
        BlockingClass::Unclassified,
    ];
    worst.error = Some(ErrorClass::ProviderIdentityInconsistent);
    worst.provider_failure = Some(ProviderFailureKind::IncompleteResponse);
    worst.provenance.run_id = 9_007_199_254_740_991;
    worst.provenance.run_attempt = 1000;
    let len = build(&worst, T0).unwrap().len();
    assert!(len < MAX_SNAPSHOT_BYTES / 2, "the largest closed report is far below the limit: {len}");

    // the exact edge, reached through the only free-length field
    let base = build(&not_assessed_report(), T0).unwrap().len();
    let mut edge = not_assessed_report();
    edge.provenance.commit_sha = "a".repeat(COMMIT.len() + (MAX_SNAPSHOT_BYTES - base));
    assert_eq!(build(&edge, T0).unwrap().len(), MAX_SNAPSHOT_BYTES);
    edge.provenance.commit_sha.push('a');
    assert_eq!(build(&edge, T0), Err(BuildError::TooLarge));
}

#[test]
fn pure_serialization_creates_no_file_and_no_folder() {
    let b = bed();
    for (_, report) in all_reports() {
        build(&report, T0).unwrap();
    }
    assert!(names(&b.base).is_empty());
    assert!(b.anchor.list().unwrap().is_empty());
}

#[test]
fn no_free_text_token_or_local_path_can_reach_a_snapshot() {
    // the provider is fed hostile text; none of it may appear in any result
    let bs = char::from(0x5c_u8);
    let hostile = format!("C:{bs}Users{bs}dummy{bs}x.rs /home/dummy/.ssh token=DUMMYSECRET99 Bearer abcdef password=x checkpoint_accepted");
    let mut reports = all_reports();
    reports.push(("hostile commit message", assess_ci_evidence(&healthy_with(&hostile, green_jobs()), &request())));
    let mut jobs = green_jobs();
    jobs.push(job(9, &hostile, "success"));
    reports.push(("hostile job name", assess_ci_evidence(&healthy_with("synthetic commit", jobs), &request())));
    for error in [
        GitHubClientError::NetworkError(hostile.clone()),
        GitHubClientError::Unauthorized(hostile.clone()),
        GitHubClientError::RateLimited { reset_at: Some(1), message: hostile.clone() },
        GitHubClientError::HttpError { status: 500, message: hostile.clone(), rate_limit_reset: None },
    ] {
        let mut p = healthy_with("synthetic commit", green_jobs());
        p.run_result = Some(Err(error));
        reports.push(("hostile provider error", assess_ci_evidence(&p, &request())));
    }

    let fixed = [SNAPSHOT_SCHEMA, REPORT_SCHEMA_VERSION, ECE_REVISION, POLICY_FILE_SHA256, POLICY_ID, REPOSITORY_FULL_NAME, WORKFLOW_PATH];
    for (name, report) in reports {
        let bytes = build(&report, T0).unwrap();
        // no backslash anywhere (a Windows path cannot be present); '/' is NOT forbidden: the repository and the workflow path contain it
        assert!(!bytes.contains(&0x5c_u8), "{name}");
        let lower = String::from_utf8(bytes.clone()).unwrap().to_ascii_lowercase();
        for word in
            ["token", "bearer", "password", "secret", "dummy", "/users/", "/home/", "appdata", "authorization:", "checkpoint_accepted"]
        {
            assert!(!lower.contains(word), "{name} contains {word}");
        }
        // every string value is a fixed constant, a lower-case hex value, or a closed upper-case token; the time is checked by its shape
        let mut v = value_of(&bytes);
        let stamp = v.as_object_mut().unwrap().remove("recordedAt").unwrap();
        assert!(is_stamp(stamp.as_str().unwrap()), "{name}");
        let mut strings = Vec::new();
        collect_strings(&v, &mut strings);
        for s in strings {
            let ok = s == SOURCE_LABEL || fixed.contains(&s.as_str()) || is_lower_hex(&s) || is_enum_token(&s);
            assert!(ok, "{name}: unexpected string value {s}");
        }
    }
}

fn collect_strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| collect_strings(x, out)),
        Value::Object(m) => m.values().for_each(|x| collect_strings(x, out)),
        _ => {}
    }
}

fn is_enum_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
}

fn is_lower_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_stamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 20
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        && b[13] == b':'
        && b[16] == b':'
        && b[19] == b'Z'
        && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18].iter().all(|i| b[*i].is_ascii_digit())
}

// ---------------------------------------------------------------------------------------------------------------------
// Compatibility with the accepted C0 contract, without copying its logic
// ---------------------------------------------------------------------------------------------------------------------

fn c0_source() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("atm-mcp").join("src").join("snapshot.rs");
    fs::read_to_string(path).expect("the accepted C0 source (atm-mcp/src/snapshot.rs) must be present in this checkout")
}

/// The variant names C0 declares for `pub enum <name>`, as written there (CamelCase), read from its source text.
fn c0_variants(source: &str, name: &str) -> Vec<String> {
    let head = format!("pub enum {name} {{");
    let start = source.find(&head).unwrap_or_else(|| panic!("C0 has no enum {name}")) + head.len();
    let body = &source[start..];
    let end = body.find("\n}").expect("enum end");
    body[..end]
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("//") && !l.starts_with("#["))
        .map(|l| l.trim_end_matches(',').to_string())
        .collect()
}

fn screaming(camel: &str) -> String {
    let mut out = String::new();
    for (i, c) in camel.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}

/// All variants of an enum, listed through an exhaustive `match`: a new variant breaks compilation here until it is listed.
macro_rules! variants {
    ($ty:ident: $($v:ident),+) => {{
        fn exhaustive(x: $ty) {
            match x {
                $($ty::$v => {}),+
            }
        }
        let _ = exhaustive;
        vec![$($ty::$v),+]
    }};
}

fn serialized<T: serde::Serialize>(all: Vec<T>) -> Vec<String> {
    all.iter().map(|v| serde_json::to_value(v).unwrap().as_str().unwrap().to_string()).collect()
}

#[test]
fn c0_constants_and_every_closed_value_set_match_what_this_writer_produces() {
    let c0 = c0_source();
    assert!(c0.contains(&format!("pub const SNAPSHOT_SCHEMA: &str = \"{SNAPSHOT_SCHEMA}\";")));
    assert!(c0.contains(&format!("pub const SOURCE_LABEL: &str = \"{SOURCE_LABEL}\";")));
    assert!(c0.contains(&format!("pub const REPORT_SCHEMA_VERSION: &str = \"{REPORT_SCHEMA_VERSION}\";")));
    assert!(c0.contains(&format!("pub const MAX_SNAPSHOT_BYTES: usize = {MAX_SNAPSHOT_BYTES};")));

    // (C0 enum name, the values ECE serializes for its own enum)
    let pairs: Vec<(&str, Vec<String>)> = vec![
        ("Outcome", serialized(variants!(Outcome: AssessedLimitations, AssessedFail, InsufficientEvidence, NotAssessed))),
        ("Ci", serialized(variants!(CiResult: VerifiedPass, Failed, IncompleteSkipped, AttemptMismatch, UnverifiedRun, NotEvaluated))),
        (
            "Availability",
            serialized(variants!(EvidenceAvailability: NotProvided, Available, PartiallyAvailable, Expired, Unreachable, NotEvaluated)),
        ),
        ("Review", serialized(variants!(ReviewState: Unreviewed, NotEvaluated))),
        ("Authorization", serialized(variants!(AuthorizationState: AuthorizationPending))),
        ("Freshness", serialized(variants!(Freshness: HistoricalBaseline, NotEvaluated))),
        (
            "Limitation",
            serialized(variants!(
                Limitation: NoIndependentReview,
                NoHumanAuthorization,
                NotCurrentHeadAttestation,
                StandaloneRunAssessment,
                CommitSignatureNotVerified,
                HostedRunnersOnly
            )),
        ),
        (
            "Blocking",
            serialized(variants!(
                BlockingClass: RepositoryIdentityMismatch,
                CommitNotVerified,
                WorkflowMismatch,
                RunAttemptMismatch,
                RequiredJobsFailedOrMissing,
                RequiredJobsSkippedOrCancelled,
                RunOrJobsNotCompleted,
                ArtifactExpired,
                UnexpectedJobSet,
                Unclassified
            )),
        ),
        (
            "ErrorClass",
            serialized(variants!(
                ErrorClass: PolicyIntegrity,
                SchemaUnavailable,
                OutputSchemaViolation,
                EvaluatorFailure,
                ProviderFailure,
                UnsupportedSchemaVersion,
                MalformedAssessment,
                BindingMismatch,
                AttemptNotLatest,
                ProviderIdentityInconsistent,
                ClientInitFailure
            )),
        ),
        (
            "ProviderFailureKind",
            serialized(variants!(
                ProviderFailureKind: RateLimited,
                NetworkUnavailable,
                Timeout,
                Forbidden,
                NotFound,
                HttpError,
                InvalidResponse,
                ResponseTooLarge,
                IncompleteResponse
            )),
        ),
    ];
    for (c0_name, mut ece_values) in pairs {
        let mut c0_values: Vec<String> = c0_variants(&c0, c0_name).iter().map(|v| screaming(v)).collect();
        c0_values.sort();
        ece_values.sort();
        assert_eq!(c0_values, ece_values, "C0 enum {c0_name} and the ECE enum it mirrors must have the same values");
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Part 2: the atomic writer
// ---------------------------------------------------------------------------------------------------------------------

#[test]
fn the_fixed_names_are_valid_names() {
    assert!(valid_name(SNAPSHOT_DIR));
    assert!(valid_name(SNAPSHOT_FILE));
    assert!(valid_name(&format!("stage-{}.tmp", uuid::Uuid::new_v4().simple())));
}

#[test]
fn input_outside_one_to_4096_bytes_is_refused_before_anything_is_created() {
    let b = bed();
    for bad in [Vec::new(), vec![b'x'; MAX_SNAPSHOT_BYTES + 1], vec![b'x'; 100_000]] {
        let f = snap::write(&b.anchor, &bad).unwrap_err();
        assert_eq!(f.error, WriteError::InvalidInput);
        assert!(!f.staging_left_behind);
    }
    assert!(names(&b.base).is_empty(), "not even the folder is created");
    // the upper edge itself is accepted by the writer
    let edge = vec![b'x'; MAX_SNAPSHOT_BYTES];
    assert_eq!(snap::write(&b.anchor, &edge).unwrap().outcome, WriteOutcome::Created);
    assert_eq!(fs::read(destination(&b)).unwrap(), edge);
}

#[test]
fn the_first_write_creates_an_owner_only_folder_and_exactly_one_file() {
    let b = bed();
    let bytes = payload_a();
    let written = snap::write(&b.anchor, &bytes).unwrap();
    assert_eq!(written.outcome, WriteOutcome::Created);
    assert_eq!(names(&b.base), [SNAPSHOT_DIR]);
    assert_eq!(names(&folder(&b)), [SNAPSHOT_FILE], "no staging file remains");
    assert_eq!(fs::read(destination(&b)).unwrap(), bytes);
    assert!(b.anchor.child(SNAPSHOT_DIR).unwrap().is_owner_only());
}

#[test]
fn a_second_write_replaces_the_snapshot_and_leaves_one_file() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let written = snap::write(&b.anchor, &payload_b()).unwrap();
    #[cfg(windows)]
    assert_eq!(written.outcome, WriteOutcome::Replaced, "a replaced file is gone on Windows");
    #[cfg(unix)]
    assert!(matches!(written.outcome, WriteOutcome::Replaced | WriteOutcome::ReplacedOldKept));
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_b());
    if written.outcome == WriteOutcome::Replaced {
        assert_eq!(names(&folder(&b)), [SNAPSHOT_FILE]);
    }
}

#[test]
fn ten_writes_in_a_row_keep_one_file_with_the_last_content() {
    let b = bed();
    let mut last = Vec::new();
    for i in 0..10_i64 {
        last = build(&passed(), T0 + i).unwrap();
        snap::write(&b.anchor, &last).unwrap();
    }
    assert_eq!(fs::read(destination(&b)).unwrap(), last);
    assert_eq!(plain_names(&folder(&b)), [SNAPSHOT_FILE]);
    // each replacement keeps its displaced previous record on macOS (9 replacements); Windows removes them
    assert_eq!(names(&folder(&b)).len(), if cfg!(windows) { 1 } else { 10 });
}

#[test]
fn a_write_flush_or_read_back_failure_before_the_move_leaves_the_old_snapshot_and_no_staging_file() {
    for (fault_point, expected) in [
        (fault::Fault::Write, WriteError::Stage(FsError::Io)),
        (fault::Fault::Sync, WriteError::Stage(FsError::Io)),
        (fault::Fault::StageMismatch, WriteError::StageMismatch),
    ] {
        let b = bed();
        snap::write(&b.anchor, &payload_a()).unwrap();
        fault::arm(fault_point);
        let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
        fault::clear();
        assert_eq!(f.error, expected, "{fault_point:?}");
        assert_eq!(f.staging_left_behind, STAGE_KEPT, "{fault_point:?}");
        // the failure happened before any move, so the destination is the old file, byte for byte
        assert_eq!(fs::read(destination(&b)).unwrap(), payload_a(), "{fault_point:?}");
        assert_eq!(plain_names(&folder(&b)), [SNAPSHOT_FILE], "{fault_point:?}");
    }
}

#[test]
fn a_failed_first_write_leaves_no_snapshot_and_no_staging_file() {
    let b = bed();
    fault::arm(fault::Fault::Sync);
    let f = snap::write(&b.anchor, &payload_a()).unwrap_err();
    fault::clear();
    assert_eq!(f.error, WriteError::Stage(FsError::Io));
    assert!(plain_names(&folder(&b)).is_empty());
}

#[test]
fn a_volume_without_the_atomic_primitives_is_refused_and_the_old_snapshot_stays() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    hook::set_unsupported(true);
    let replace = snap::write(&b.anchor, &payload_b()).unwrap_err();
    assert_eq!(replace.error, WriteError::Publish(FsError::Unsupported));
    assert_eq!(replace.staging_left_behind, STAGE_KEPT);
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_a(), "the platform refused before any move");
    assert_eq!(plain_names(&folder(&b)), [SNAPSHOT_FILE]);

    // and a first write on such a volume leaves nothing but the empty folder
    let b2 = bed();
    hook::set_unsupported(true);
    let create = snap::write(&b2.anchor, &payload_a()).unwrap_err();
    hook::set_unsupported(false);
    hook::clear();
    assert_eq!(create.error, WriteError::Publish(FsError::Unsupported));
    assert!(plain_names(&folder(&b2)).is_empty());
}

#[test]
fn a_destination_that_appears_during_the_move_is_never_overwritten_by_a_first_write() {
    let b = bed();
    // the folder exists before the write that will lose the race
    b.anchor.create_owner_only_child(SNAPSHOT_DIR).unwrap();
    let dest = destination(&b);
    hook::set(move |stage| {
        if stage == "before-rename" {
            let _ = fs::write(&dest, b"intruder");
        }
    });
    let f = snap::write(&b.anchor, &payload_a()).unwrap_err();
    hook::clear();
    assert_eq!(f.error, WriteError::Publish(FsError::Exists));
    assert_eq!(f.staging_left_behind, STAGE_KEPT);
    assert_eq!(fs::read(destination(&b)).unwrap(), b"intruder", "the other file was not touched");
    assert_eq!(plain_names(&folder(&b)), [SNAPSHOT_FILE]);
}

/// macOS: after the move there is no rollback. (Windows has one since R3.1: see `r3_1_*`.)
#[cfg(not(windows))]
#[test]
fn a_read_back_mismatch_after_the_move_is_reported_without_a_rollback_claim() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    fault::arm(fault::Fault::PublishedMismatch);
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    fault::clear();
    assert_eq!(f.error, WriteError::PublishedMismatch);
    assert!(!f.staging_left_behind);
    // the new file IS in place: this module does not undo a move, and says so
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_b());
}

#[test]
fn displaced_kept_is_a_replacement_and_never_a_failure_or_a_rollback() {
    assert_eq!(outcome_of_replace(ReplaceOutcome::Done), WriteOutcome::Replaced);
    assert_eq!(outcome_of_replace(ReplaceOutcome::DisplacedKept), WriteOutcome::ReplacedOldKept);
    // Both platforms can produce it since RT-03; see `rt03_a_kept_displaced_file_is_reported_and_survives_a_later_failure`.
}

// ---- RT-03: honest publication state -------------------------------------------------------------------------------------------

/// Every byte string of every regular file in the folder (names are random; contents are what matters).
fn contents(dir: &Path) -> Vec<Vec<u8>> {
    let mut v: Vec<Vec<u8>> = fs::read_dir(dir).unwrap().map(|e| fs::read(e.unwrap().path()).unwrap()).collect();
    v.sort();
    v
}

/// Like [`contents`], but skips folders (a test puts a folder at the evidence name).
#[cfg(windows)]
fn contents_of_files(dir: &Path) -> Vec<Vec<u8>> {
    let mut v: Vec<Vec<u8>> = fs::read_dir(dir).unwrap().filter_map(|e| fs::read(e.unwrap().path()).ok()).collect();
    v.sort();
    v
}

#[test]
fn rt03_a_failed_first_stat_of_the_staging_file_reports_it_as_left_behind() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    fault::arm(fault::Fault::StageStat);
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    fault::clear();
    assert_eq!(f.error, WriteError::Stage(FsError::Io));
    assert_eq!(f.publication, snap::Publication::NotPublished);
    assert!(f.staging_left_behind, "its identity is unknown, so it is not removed and it is reported");
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_a(), "nothing was moved");
    let left: Vec<String> = names(&folder(&b)).into_iter().filter(|n| n != SNAPSHOT_FILE).collect();
    assert_eq!(left.len(), 1);
    assert!(left[0].starts_with("stage-"));
}

/// macOS: after the move there is no rollback. (Windows has one since R3.1: see `r3_1_*`.)
#[cfg(not(windows))]
#[test]
fn rt03_a_read_back_failure_after_publication_is_reported_as_published_and_unverified() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    fault::arm(fault::Fault::ReadBack);
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    fault::clear();
    assert_eq!(f.error, WriteError::PublishedUnreadable(FsError::Io));
    assert_eq!(f.publication, snap::Publication::Published);
    assert!(!f.staging_left_behind);
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_b(), "the new file IS in place");
}

#[test]
fn rt03_a_kept_displaced_file_is_reported_and_survives_a_later_failure() {
    // success path: the displaced old file could not be deleted
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    hook::fail_once("remove-displaced");
    let w = snap::write(&b.anchor, &payload_b()).unwrap();
    hook::clear_failures();
    assert_eq!(w.outcome, WriteOutcome::ReplacedOldKept);
    assert_eq!(contents(&folder(&b)), {
        let mut v = vec![payload_a(), payload_b()];
        v.sort();
        v
    });
    // failure path (macOS): the same, followed by a read-back failure: the warning is NOT lost. On Windows the read-back runs BEFORE the
    // displaced file is deleted (R3.1), so this combination cannot happen there.
    #[cfg(not(windows))]
    {
        let b = bed();
        snap::write(&b.anchor, &payload_a()).unwrap();
        hook::fail_once("remove-displaced");
        fault::arm(fault::Fault::ReadBack);
        let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
        fault::clear();
        hook::clear_failures();
        assert_eq!(f.error, WriteError::PublishedUnreadable(FsError::Io));
        assert_eq!(f.publication, snap::Publication::Published);
        assert!(f.displaced_kept, "the kept old file is still reported");
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn rt03_a_file_substituted_at_the_name_during_a_replacement_is_never_displaced_or_deleted() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let dest = destination(&b);
    let moved_away = folder(&b).join("moved-away.json");
    let mut fired = false;
    hook::set(move |stage| {
        if stage == "before-rename" && !fired {
            fired = true;
            // another same-user process swaps the file at the name after ATM's identity check
            fs::rename(&dest, &moved_away).unwrap();
            fs::write(&dest, b"another program's file").unwrap();
        }
    });
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    hook::clear();
    // the other program's file is untouched at the name, and nothing was deleted
    assert_eq!(fs::read(destination(&b)).unwrap(), b"another program's file");
    let all = contents(&folder(&b));
    assert!(all.contains(&payload_a()), "the previous record still exists in the folder");
    // Windows removes its own staging file by handle; macOS keeps it (R2-03), so the new bytes are still in the folder there
    assert_eq!(all.contains(&payload_b()), STAGE_KEPT, "the new record was not published; its staging file is removed only on Windows");
    #[cfg(windows)]
    {
        // 4a moved exactly the checked old file (bound to its handle) aside; 4b was refused; moving it back was refused too
        assert_eq!(f.publication, snap::Publication::PreviousDisplaced);
        assert!(f.displaced_kept);
        assert!(!f.staging_left_behind);
    }
    #[cfg(target_os = "macos")]
    {
        // the swap took the other file; the check saw it and swapped back
        assert_eq!(f.publication, snap::Publication::NotPublished);
        assert_eq!(f.error, WriteError::Publish(FsError::Changed));
        assert!(f.staging_left_behind, "the staging file is kept, not deleted by a name check");
    }
    let e = crate::mcp_export::write_error(f);
    assert_ne!(e.code, "CI_EXPORT_PUBLISHED_UNVERIFIED");
}

/// Windows has no step after a rename: each rename is ONE system call bound to the verified handle (see `managed_fs_windows.rs`).
/// Only macOS has the atomic exchange (`RENAME_SWAP`) this check follows.
#[cfg(target_os = "macos")]
#[test]
fn rt03_a_metadata_failure_after_the_move_is_uncertain_never_not_written() {
    for replace in [false, true] {
        let b = bed();
        if replace {
            snap::write(&b.anchor, &payload_a()).unwrap();
        }
        hook::fail_once("post-move-stat");
        let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
        hook::clear_failures();
        assert_eq!(f.publication, snap::Publication::Uncertain, "replace={replace}");
        assert!(f.staging_left_behind, "a file whose place is unknown is never removed by guess");
        assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_STATE_UNCERTAIN");
        // what really happened: the rename did take place
        assert_eq!(fs::read(destination(&b)).unwrap(), payload_b(), "replace={replace}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn rt03_a_failed_rollback_after_a_substitution_is_uncertain_and_deletes_nothing() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let dest = destination(&b);
    let moved_away = folder(&b).join("moved-away.json");
    let mut fired = false;
    hook::set(move |stage| {
        if stage == "before-rename" && !fired {
            fired = true;
            fs::rename(&dest, &moved_away).unwrap();
            fs::write(&dest, b"another program's file").unwrap();
        }
    });
    hook::fail_once("move-back");
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    hook::clear();
    hook::clear_failures();
    assert_eq!(f.publication, snap::Publication::Uncertain);
    assert!(f.staging_left_behind);
    assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_STATE_UNCERTAIN");
    let all = contents(&folder(&b));
    assert!(all.contains(&b"another program's file".to_vec()), "the other file still exists (under the staging name)");
    assert!(all.contains(&payload_a()) && all.contains(&payload_b()), "nothing was deleted");
}

/// CR-03: a SECOND change between the check and the rollback exchange. The rollback then acts on something else, so the names do not hold
/// what they held before; the result must be uncertain (never `NotWritten`), and nothing may be exchanged or deleted again.
#[cfg(target_os = "macos")]
#[test]
fn cr03_a_second_substitution_before_the_rollback_is_uncertain_and_deletes_nothing() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let dest = destination(&b);
    let first_aside = folder(&b).join("moved-away.json");
    let second_aside = folder(&b).join("second-aside.json");
    let mut first = false;
    let mut second = false;
    hook::set(move |stage| {
        if stage == "before-rename" && !first {
            first = true;
            fs::rename(&dest, &first_aside).unwrap();
            fs::write(&dest, b"another program's file").unwrap();
        } else if stage == "before-move-back" && !second {
            second = true;
            fs::rename(&dest, &second_aside).unwrap();
            fs::write(&dest, b"a second program's file").unwrap();
        }
    });
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    hook::clear();
    assert_eq!(f.publication, snap::Publication::Uncertain, "a rollback that cannot be verified is not NotPublished");
    assert!(f.staging_left_behind, "no file is removed by guess");
    assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_STATE_UNCERTAIN");
    let all = contents(&folder(&b));
    assert!(all.contains(&b"another program's file".to_vec()), "the first foreign file still exists");
    assert!(all.contains(&b"a second program's file".to_vec()), "the second foreign file still exists");
    assert!(all.contains(&payload_a()) && all.contains(&payload_b()), "nothing was deleted");
}

/// CR-03 (Windows replacement, between steps 4a and 4b): the old record has been moved aside and the new one was never published, because
/// the process ended there. This models that exact state (a real kill cannot be staged in a unit test). What must hold: the next export
/// creates the file with the no-clobber rename; the aside file is NEVER removed by guess; the old bytes stay recoverable by a person.
#[test]
fn cr03_the_state_after_an_interrupted_move_aside_is_recoverable_and_deletes_nothing() {
    let b = bed();
    b.anchor.create_owner_only_child(SNAPSHOT_DIR).unwrap();
    let aside = folder(&b).join("previous-0123456789abcdef0123456789abcdef.tmp");
    fs::write(&aside, payload_a()).unwrap();
    assert!(!destination(&b).exists(), "the empty slot: no file at the evidence name");
    let w = snap::write(&b.anchor, &payload_b()).expect("the next export publishes into the free name");
    assert_eq!(w.outcome, snap::WriteOutcome::Created);
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_b());
    assert_eq!(fs::read(&aside).unwrap(), payload_a(), "the moved-aside previous record is untouched and kept for recovery");
}

/// R2-03 (macOS, create path): the staging name is replaced by another program's file before the no-clobber rename, so the wrong object
/// lands on the evidence name. A SECOND change then happens before the rollback. The rollback must not move anything again: the state is
/// uncertain, and every file is still there.
#[cfg(target_os = "macos")]
#[test]
fn r2_03_a_second_change_before_the_rollback_of_a_create_is_uncertain_and_moves_nothing() {
    let b = bed();
    b.anchor.create_owner_only_child(SNAPSHOT_DIR).unwrap();
    let dest = destination(&b);
    let dir = folder(&b);
    let mut first = false;
    let mut second = false;
    hook::set(move |stage| {
        if stage == "before-rename" && !first {
            first = true;
            let stage_path = fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.file_name().unwrap().to_string_lossy().starts_with("stage-"))
                .unwrap();
            fs::rename(&stage_path, dir.join("our-stage-moved.json")).unwrap();
            fs::write(&stage_path, b"another program's file").unwrap();
        } else if stage == "before-move-back" && !second {
            second = true;
            fs::rename(&dest, dir.join("second-aside.json")).unwrap();
            fs::write(&dest, b"a second program's file").unwrap();
        }
    });
    let f = snap::write(&b.anchor, &payload_a()).unwrap_err();
    hook::clear();
    assert_eq!(f.publication, snap::Publication::Uncertain, "an unverifiable rollback is not NotPublished");
    let all = contents(&folder(&b));
    assert!(all.contains(&b"another program's file".to_vec()), "the first foreign file still exists");
    assert!(all.contains(&b"a second program's file".to_vec()), "the second foreign file still exists");
    assert!(all.contains(&payload_a()), "our staged bytes still exist");
}

/// R2-03 (macOS): a replacement keeps the displaced previous record under the staging name. It is not deleted by a name check.
#[cfg(not(windows))]
#[test]
fn r2_03_a_replacement_keeps_the_displaced_record_and_deletes_nothing() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let w = snap::write(&b.anchor, &payload_b()).unwrap();
    assert_eq!(w.outcome, snap::WriteOutcome::ReplacedOldKept, "the displaced previous record stays");
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_b());
    let all = contents(&folder(&b));
    assert!(all.contains(&payload_a()), "the previous record is still in the folder");
}

/// R2-03: leftovers that this module keeps are counted. At the limit a new export is refused before anything is created, and no leftover is
/// deleted.
#[test]
fn r2_03_at_the_retained_limit_a_new_export_is_refused_and_nothing_is_deleted() {
    let b = bed();
    let dir = b.anchor.create_owner_only_child(SNAPSHOT_DIR).unwrap();
    drop(dir);
    for i in 0..snap::MAX_RETAINED {
        fs::write(folder(&b).join(format!("stage-{i:032x}.tmp")), format!("left {i}")).unwrap();
    }
    let before = names(&folder(&b));
    let f = snap::write(&b.anchor, &payload_a()).unwrap_err();
    assert_eq!(f.error, WriteError::RetainedLimit);
    assert_eq!(f.publication, snap::Publication::NotPublished);
    assert!(!f.staging_left_behind);
    assert_eq!(names(&folder(&b)), before, "nothing was created and nothing was deleted");
    assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_NOT_WRITTEN");
}

/// R2-03: below the limit a new export still works (one fewer leftover than the limit).
#[test]
fn r2_03_below_the_retained_limit_an_export_works() {
    let b = bed();
    b.anchor.create_owner_only_child(SNAPSHOT_DIR).unwrap();
    for i in 0..snap::MAX_RETAINED - 1 {
        fs::write(folder(&b).join(format!("previous-{i:032x}.tmp")), format!("left {i}")).unwrap();
    }
    assert_eq!(snap::write(&b.anchor, &payload_a()).unwrap().outcome, snap::WriteOutcome::Created);
}

/// R2-08 (Windows): the writer reads the owner and the DACL of the published file. A file that fails that check is never a success. Since
/// R3.1 it is also rolled back (here: the create path, so there is nothing to restore and the name must be read as empty).
#[cfg(windows)]
#[test]
fn r2_08_a_published_file_that_fails_the_owner_dacl_check_is_not_a_success() {
    let b = bed();
    fault::arm(fault::Fault::FileNotOwnerOnly);
    let f = snap::write(&b.anchor, &payload_a()).unwrap_err();
    fault::clear();
    assert_eq!(f.error, WriteError::PublishedFileNotOwnerOnly);
    assert_eq!(f.publication, snap::Publication::NotPublished, "the rollback was confirmed: the name was read as empty");
    assert!(!destination(&b).exists());
    assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_NOT_WRITTEN");
}

/// R2-08 (Windows): every ordinary export passes the real owner and DACL check of its final file (the check itself, not a fault).
#[cfg(windows)]
#[test]
fn r2_08_the_final_file_of_a_normal_export_has_the_owner_only_dacl() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    snap::write(&b.anchor, &payload_b()).unwrap(); // a replacement, too
    let folder = b.anchor.child(SNAPSHOT_DIR).unwrap();
    assert_eq!(folder.verify_file_owner_only(SNAPSHOT_FILE), Ok(()));
    assert!(folder.verify_file_owner_only("not-there.json").is_err());
}

// ---- R3.1 (N1/N5): Windows publication ordering, final-object verification and rollback ---------------------------------------------
//
// These tests run on Windows only (hosted CI is the judge). Each one checks the REAL state of the folder, not only the returned value.

#[cfg(windows)]
fn name_identity(b: &Bed) -> Option<crate::managed_fs::Identity> {
    let dir = b.anchor.child(SNAPSHOT_DIR).unwrap();
    dir.stat(SNAPSHOT_FILE).unwrap().map(|s| s.identity)
}

/// N1: a staged file whose owner or DACL is wrong is never published. The previous record stays where it is, untouched.
#[cfg(windows)]
#[test]
fn r3_1_a_staged_file_with_bad_permissions_is_never_published() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let old = name_identity(&b);
    fault::arm(fault::Fault::StageNotOwnerOnly);
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    fault::clear();
    assert_eq!(f.error, WriteError::StageNotOwnerOnly);
    assert_eq!(f.publication, snap::Publication::NotPublished);
    assert!(!f.displaced_kept && !f.staging_left_behind);
    assert_eq!(name_identity(&b), old, "the previous record is the same object");
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_a());
    assert_eq!(names(&folder(&b)), [SNAPSHOT_FILE], "the rejected staging file was removed by its identity");
    assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_NOT_WRITTEN");
}

/// N1/N5: the final file fails its check (owner/DACL, read-back, content) AFTER the move. The new file is moved out again and the previous
/// record is moved back by identity. The result says `NotPublished` only because the name was read again and holds the same object.
#[cfg(windows)]
#[test]
fn r3_1_a_failed_final_verification_restores_the_previous_record_and_says_so_only_when_confirmed() {
    for (point, error) in [
        (fault::Fault::FileNotOwnerOnly, WriteError::PublishedFileNotOwnerOnly),
        (fault::Fault::ReadBack, WriteError::PublishedUnreadable(FsError::Io)),
        (fault::Fault::PublishedMismatch, WriteError::PublishedMismatch),
    ] {
        // replacement: the previous record must come back as the SAME object
        let b = bed();
        snap::write(&b.anchor, &payload_a()).unwrap();
        let old = name_identity(&b);
        fault::arm(point);
        let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
        fault::clear();
        assert_eq!(f.error, error, "{point:?}");
        assert_eq!(f.publication, snap::Publication::NotPublished, "{point:?}");
        assert!(!f.displaced_kept && !f.staging_left_behind, "{point:?}");
        assert_eq!(name_identity(&b), old, "{point:?}: same object back at the name");
        assert_eq!(fs::read(destination(&b)).unwrap(), payload_a(), "{point:?}");
        assert_eq!(names(&folder(&b)), [SNAPSHOT_FILE], "{point:?}: no leftover");
        assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_NOT_WRITTEN", "{point:?}");
        // create: nothing existed, so the name must be empty again
        let b = bed();
        fault::arm(point);
        let f = snap::write(&b.anchor, &payload_a()).unwrap_err();
        fault::clear();
        assert_eq!(f.publication, snap::Publication::NotPublished, "{point:?} (create)");
        assert!(names(&folder(&b)).is_empty(), "{point:?} (create): {:?}", names(&folder(&b)));
    }
}

/// N1: the previous record is deleted only AFTER the final verification. At the moment the final file is opened the previous record is still
/// in the folder; after a good export it is gone.
#[cfg(windows)]
#[test]
fn r3_1_the_previous_record_still_exists_when_the_final_file_is_verified() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let seen = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen_in_hook = std::rc::Rc::clone(&seen);
    let dir = folder(&b);
    hook::set(move |stage| {
        if stage == "before-verified-open" {
            seen_in_hook.set(contents(&dir).contains(&payload_a()));
        }
    });
    let w = snap::write(&b.anchor, &payload_b()).unwrap();
    hook::clear();
    assert!(seen.get(), "the previous record was still in the folder when the final file was judged");
    assert_eq!(w.outcome, WriteOutcome::Replaced);
    assert_eq!(names(&folder(&b)), [SNAPSHOT_FILE]);
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_b());
}

/// N5: the object at the name is not the file that was published (a program swapped it after the move). The final check refuses it by
/// identity. The rollback cannot move a foreign object, so it leaves everything in place, keeps the previous record aside, and says so.
#[cfg(windows)]
#[test]
fn r3_1_a_substituted_final_object_is_refused_and_the_state_is_reported_truthfully() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let dest = destination(&b);
    let moved_away = folder(&b).join("moved-away.json");
    // the hook also fires once in the "identical evidence?" pre-check of this call; the final check (4v) is the SECOND firing
    let mut opens = 0;
    hook::set(move |stage| {
        if stage == "before-verified-open" {
            opens += 1;
        }
        if stage == "before-verified-open" && opens == 2 {
            fs::rename(&dest, &moved_away).unwrap(); // the NEW file leaves the name
            fs::write(&dest, b"another program's file").unwrap();
        }
    });
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    hook::clear();
    assert_eq!(f.error, WriteError::PublishedUnreadable(FsError::Changed), "the identity check refused the foreign object");
    assert_eq!(f.publication, snap::Publication::PreviousDisplaced);
    assert!(f.displaced_kept);
    assert_eq!(fs::read(destination(&b)).unwrap(), b"another program's file", "the foreign object is untouched");
    let all = contents(&folder(&b));
    assert!(all.contains(&payload_a()), "the previous record is kept under its temporary name");
    assert!(all.contains(&payload_b()), "the new file was not deleted");
    assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_PREVIOUS_DISPLACED");
}

/// N5: the object at the name is a FOLDER by the time of the final check. Refused; nothing is deleted; the state is `PreviousDisplaced`.
#[cfg(windows)]
#[test]
fn r3_1_a_final_object_of_the_wrong_type_is_refused() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let dest = destination(&b);
    let moved_away = folder(&b).join("moved-away.json");
    let mut opens = 0; // the first firing is the "identical evidence?" pre-check; the second is the final check (4v)
    hook::set(move |stage| {
        if stage == "before-verified-open" {
            opens += 1;
        }
        if stage == "before-verified-open" && opens == 2 {
            fs::rename(&dest, &moved_away).unwrap();
            fs::create_dir(&dest).unwrap();
        }
    });
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    hook::clear();
    assert!(matches!(f.error, WriteError::PublishedUnreadable(_)), "{:?}", f.error);
    assert_eq!(f.publication, snap::Publication::PreviousDisplaced);
    assert!(destination(&b).is_dir(), "the folder is untouched");
    assert!(contents_of_files(&folder(&b)).contains(&payload_a()), "the previous record still exists");
}

/// N1: the restoration of the previous record fails. The previous record stays under its temporary name and the failure says exactly that.
#[cfg(windows)]
#[test]
fn r3_1_a_failed_restoration_keeps_the_previous_record_and_reports_it() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    fault::arm(fault::Fault::FileNotOwnerOnly);
    hook::fail_once("restore-previous");
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    fault::clear();
    hook::clear_failures();
    assert_eq!(f.publication, snap::Publication::PreviousDisplaced);
    assert!(f.displaced_kept);
    assert!(!destination(&b).exists(), "the name is empty: the new file was taken out");
    let left = names(&folder(&b));
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].starts_with("previous-"), "{left:?}");
    assert_eq!(fs::read(folder(&b).join(&left[0])).unwrap(), payload_a(), "the previous record is intact");
    assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_PREVIOUS_DISPLACED");
}

/// N1: another program puts a file at the name between taking the new file out and restoring the previous record. The restoration refuses to
/// replace it. The foreign file is untouched and the previous record is kept aside.
#[cfg(windows)]
#[test]
fn r3_1_a_destination_conflict_during_restoration_is_refused_and_nothing_is_overwritten() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let dest = destination(&b);
    hook::set(move |stage| {
        if stage == "before-restore" {
            fs::write(&dest, b"another program's file").unwrap();
        }
    });
    fault::arm(fault::Fault::FileNotOwnerOnly);
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    fault::clear();
    hook::clear();
    assert_eq!(f.publication, snap::Publication::PreviousDisplaced);
    assert!(f.displaced_kept);
    assert_eq!(fs::read(destination(&b)).unwrap(), b"another program's file");
    assert!(contents(&folder(&b)).contains(&payload_a()), "the previous record is kept under its temporary name");
}

// ---- R3.2 (R31-03): a recovery result is said only after the final state was read again (Windows; disposable folders only) --------------

/// The path of the one moved-aside previous record in the evidence folder of `b` (test helper).
#[cfg(windows)]
fn aside_path(b: &Bed) -> PathBuf {
    let found: Vec<_> = names(&folder(b)).into_iter().filter(|n| n.starts_with("previous-")).collect();
    assert_eq!(found.len(), 1, "{found:?}");
    folder(b).join(&found[0])
}

/// R31-03: the restoration MOVE succeeded, but the name is read again and no longer holds the previous record (another program swapped it right
/// after). The result is `Uncertain`, not "restored". Nothing is deleted, and the foreign object is not touched.
#[cfg(windows)]
#[test]
fn r3_2_a_successful_restoration_move_is_not_reported_as_restored_when_the_name_changed() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let dest = destination(&b);
    let moved_away = folder(&b).join("moved-away.json");
    hook::set(move |stage| {
        if stage == "after-restore" {
            fs::rename(&dest, &moved_away).unwrap(); // the restored previous record leaves the name
            fs::write(&dest, b"another program's file").unwrap();
        }
    });
    fault::arm(fault::Fault::FileNotOwnerOnly);
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    fault::clear();
    hook::clear();
    assert_eq!(f.publication, snap::Publication::Uncertain, "the name was read again and does not hold the previous record");
    assert!(!f.displaced_kept, "nothing is claimed to be kept aside: the aside name is empty");
    assert_eq!(fs::read(destination(&b)).unwrap(), b"another program's file", "the foreign object is untouched");
    let all = contents(&folder(&b));
    assert!(all.contains(&payload_a()) && all.contains(&payload_b()), "nothing was deleted");
    assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_STATE_UNCERTAIN");
}

/// R31-03: the restoration fails and the aside file is gone too (moved away by another program). "The previous record is kept" would be false.
#[cfg(windows)]
#[test]
fn r3_2_a_missing_aside_file_is_uncertain_not_kept() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let dir = folder(&b);
    hook::set(move |stage| {
        if stage == "before-restore" {
            let aside = fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.file_name().unwrap().to_string_lossy().starts_with("previous-"))
                .unwrap();
            fs::rename(&aside, dir.join("elsewhere.json")).unwrap();
        }
    });
    fault::arm(fault::Fault::FileNotOwnerOnly);
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    fault::clear();
    hook::clear();
    assert_eq!(f.publication, snap::Publication::Uncertain);
    assert!(!f.displaced_kept);
    assert!(contents(&folder(&b)).contains(&payload_a()), "the previous record still exists (under the name the other program gave it)");
    assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_STATE_UNCERTAIN");
}

/// R31-03, step 4b fails because another program took the name: the old file cannot go back (no clobber). It is "kept aside" only because the
/// aside name was read again and holds exactly that file.
#[cfg(windows)]
#[test]
fn r3_2_a_taken_name_at_step_4b_keeps_the_previous_record_aside_and_says_so_after_checking() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let dest = destination(&b);
    hook::set(move |stage| {
        if stage == "before-publish-move" {
            fs::write(&dest, b"another program's file").unwrap();
        }
    });
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    hook::clear();
    assert_eq!(f.publication, snap::Publication::PreviousDisplaced);
    assert!(f.displaced_kept);
    assert_eq!(fs::read(destination(&b)).unwrap(), b"another program's file");
    assert_eq!(fs::read(aside_path(&b)).unwrap(), payload_a());
}

/// R31-03, step 4b fails and the aside file is gone before the move back: the result is `Uncertain`, with no claim that anything is kept.
#[cfg(windows)]
#[test]
fn r3_2_step_4b_failure_with_a_missing_aside_file_is_uncertain() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    let dest = destination(&b);
    let dir = folder(&b);
    hook::set(move |stage| {
        if stage == "before-publish-move" {
            fs::write(&dest, b"another program's file").unwrap();
        }
        if stage == "after-publish-failed" {
            let aside = fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.file_name().unwrap().to_string_lossy().starts_with("previous-"))
                .unwrap();
            fs::rename(&aside, dir.join("elsewhere.json")).unwrap();
        }
    });
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    hook::clear();
    assert_eq!(f.publication, snap::Publication::Uncertain);
    assert!(!f.displaced_kept);
    assert_eq!(fs::read(destination(&b)).unwrap(), b"another program's file");
}

/// R31-03, step 4b fails, the name is free again and the old file moves back, but the name then holds a different object: `Uncertain`, not
/// "not published". When the name really holds the old file, the answer is `NotPublished`.
#[cfg(windows)]
#[test]
fn r3_2_step_4b_failure_says_not_published_only_when_the_old_file_is_back() {
    for swap_after_restore in [false, true] {
        let b = bed();
        snap::write(&b.anchor, &payload_a()).unwrap();
        let dest = destination(&b);
        let moved_away = folder(&b).join("moved-away.json");
        hook::set(move |stage| {
            if stage == "before-publish-move" {
                fs::write(&dest, b"another program's file").unwrap();
            }
            if stage == "after-publish-failed" {
                fs::remove_file(&dest).unwrap(); // the foreign file leaves again: the old file can go back
            }
            if stage == "after-restore" && swap_after_restore {
                fs::rename(&dest, &moved_away).unwrap();
                fs::write(&dest, b"a second foreign file").unwrap();
            }
        });
        let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
        hook::clear();
        if swap_after_restore {
            assert_eq!(f.publication, snap::Publication::Uncertain);
            assert_eq!(fs::read(destination(&b)).unwrap(), b"a second foreign file");
        } else {
            assert_eq!(f.publication, snap::Publication::NotPublished);
            assert_eq!(fs::read(destination(&b)).unwrap(), payload_a(), "the old file is back at the name");
        }
        assert!(!f.displaced_kept);
    }
}

/// R31-03, step 4c: the old file cannot be removed. The three states of the aside name are told apart by reading it again:
/// still the old file -> `ReplacedOldKept`; empty -> `Replaced`; a different object -> `ReplacedOldUnconfirmed` (nothing deleted, nothing claimed).
#[cfg(windows)]
#[test]
fn r3_2_a_failed_removal_is_described_by_what_the_aside_name_holds() {
    for case in ["old", "gone", "other"] {
        let b = bed();
        snap::write(&b.anchor, &payload_a()).unwrap();
        let dir = folder(&b);
        hook::set(move |stage| {
            if stage == "after-remove-failed" && case != "old" {
                let aside = fs::read_dir(&dir)
                    .unwrap()
                    .map(|e| e.unwrap().path())
                    .find(|p| p.file_name().unwrap().to_string_lossy().starts_with("previous-"))
                    .unwrap();
                fs::rename(&aside, dir.join("elsewhere.json")).unwrap();
                if case == "other" {
                    fs::write(&aside, b"another program's file").unwrap();
                }
            }
        });
        hook::fail_once("remove-displaced");
        let w = snap::write(&b.anchor, &payload_b()).unwrap();
        hook::clear();
        hook::clear_failures();
        let expected = match case {
            "old" => WriteOutcome::ReplacedOldKept,
            "gone" => WriteOutcome::Replaced,
            _ => WriteOutcome::ReplacedOldUnconfirmed,
        };
        assert_eq!(w.outcome, expected, "{case}");
        assert_eq!(fs::read(destination(&b)).unwrap(), payload_b(), "{case}: the new record is in place");
        assert!(contents(&folder(&b)).contains(&payload_a()), "{case}: nothing was deleted");
    }
}

// ---- R3.1 (N2/N9): retention, identical evidence and foreign entries (both platforms; disposable folders only) ---------------------

/// N2: the same evidence again is not a new record. A hundred identical exports add no file, and the file at the name stays the same object.
#[test]
fn r3_1_the_same_evidence_again_adds_nothing() {
    let b = bed();
    assert_eq!(snap::write(&b.anchor, &payload_a()).unwrap().outcome, WriteOutcome::Created);
    let dir = b.anchor.child(SNAPSHOT_DIR).unwrap();
    let object = dir.stat(SNAPSHOT_FILE).unwrap().map(|s| s.identity);
    for i in 0..100 {
        assert_eq!(snap::write(&b.anchor, &payload_a()).unwrap().outcome, WriteOutcome::Unchanged, "export {i}");
    }
    assert_eq!(names(&folder(&b)), [SNAPSHOT_FILE], "no staging or moved-aside file of any kind");
    assert_eq!(dir.stat(SNAPSHOT_FILE).unwrap().map(|s| s.identity), object, "the very same file");
}

/// N2: changed evidence is still a replacement, and the next export of the OLD bytes is a replacement again (not skipped).
#[test]
fn r3_1_changed_evidence_is_replaced_and_unchanged_is_decided_by_the_bytes_at_the_name() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    assert!(matches!(snap::write(&b.anchor, &payload_b()).unwrap().outcome, WriteOutcome::Replaced | WriteOutcome::ReplacedOldKept));
    assert_eq!(snap::write(&b.anchor, &payload_b()).unwrap().outcome, WriteOutcome::Unchanged);
    assert!(matches!(snap::write(&b.anchor, &payload_a()).unwrap().outcome, WriteOutcome::Replaced | WriteOutcome::ReplacedOldKept));
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_a());
}

/// N2: at the retention limit identical evidence still succeeds (it needs no new file), and changed evidence is refused. Nothing is deleted.
#[test]
fn r3_1_at_the_retention_limit_identical_evidence_succeeds_and_changed_evidence_is_refused() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    for i in 0..snap::MAX_RETAINED {
        fs::write(folder(&b).join(format!("stage-{i:032x}.tmp")), format!("left {i}")).unwrap();
    }
    let before = names(&folder(&b));
    assert_eq!(snap::write(&b.anchor, &payload_a()).unwrap().outcome, WriteOutcome::Unchanged);
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    assert_eq!(f.error, WriteError::RetainedLimit);
    assert_eq!(f.publication, snap::Publication::NotPublished);
    assert_eq!(names(&folder(&b)), before, "nothing was created and nothing was deleted");
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_a());
}

/// N2: more than 32 ORDINARY exports of changing evidence. Windows deletes each displaced previous record by its verified identity, so the
/// folder never grows. macOS keeps each displaced record (no object-bound deletion exists there), so the 34th changing export is refused
/// with the retention error, and the 33 files are all still there. That limit is the documented macOS trade-off (see the recovery document).
#[test]
fn r3_1_more_than_thirty_two_ordinary_exports_of_changing_evidence() {
    let b = bed();
    let mut results = Vec::new();
    for i in 0..40 {
        let bytes = if i % 2 == 0 { payload_a() } else { payload_b() };
        results.push(snap::write(&b.anchor, &bytes));
    }
    #[cfg(windows)]
    {
        assert!(results.iter().all(|r| r.is_ok()), "every export works on Windows");
        assert_eq!(names(&folder(&b)), [SNAPSHOT_FILE], "and nothing accumulates");
    }
    #[cfg(not(windows))]
    {
        assert!(results[..33].iter().all(|r| r.is_ok()), "the first 33 exports work");
        // export 33 changes the evidence and is refused. The later ones alternate: a changed one is refused again, and the one whose bytes
        // equal the file at the name is UNCHANGED (it needs no new file), so it works even at the limit.
        assert_eq!(results[33].as_ref().unwrap_err().error, WriteError::RetainedLimit);
        for r in &results[33..] {
            match r {
                Ok(w) => assert_eq!(w.outcome, WriteOutcome::Unchanged),
                Err(f) => assert_eq!(f.error, WriteError::RetainedLimit),
            }
        }
        assert_eq!(names(&folder(&b)).len(), 1 + snap::MAX_RETAINED, "the snapshot and 32 kept records; none was deleted");
    }
}

/// N9: names that merely START like a leftover, folders and links with generated-looking names, and unrelated files are not counted against
/// the retention budget, and they are never touched.
#[test]
fn r3_1_foreign_and_ambiguous_entries_are_not_counted_and_never_touched() {
    let b = bed();
    b.anchor.create_owner_only_child(SNAPSHOT_DIR).unwrap();
    for i in 0..40 {
        fs::write(folder(&b).join(format!("stage-other-{i}.tmp")), b"foreign").unwrap(); // wrong shape
        fs::write(folder(&b).join(format!("previous-{i:031x}.tmp")), b"foreign").unwrap(); // 31 digits, not 32
        fs::create_dir(folder(&b).join(format!("previous-{i:032x}.tmp"))).unwrap();
        // right shape, but a folder
    }
    fs::write(folder(&b).join("notes.txt"), b"keep").unwrap();
    let before = names(&folder(&b));
    assert_eq!(snap::write(&b.anchor, &payload_a()).unwrap().outcome, WriteOutcome::Created);
    let after = names(&folder(&b));
    for n in &before {
        assert!(after.contains(n), "{n} is still there");
    }
    assert_eq!(after.len(), before.len() + 1, "only the snapshot was added");
    assert_eq!(fs::read(folder(&b).join("notes.txt")).unwrap(), b"keep");
    assert_eq!(fs::read(folder(&b).join("stage-other-0.tmp")).unwrap(), b"foreign");
}

/// N9: a folder with more entries than the adapter lists is its OWN refusal, not a "staging" failure and not the retention error. Nothing is
/// created or deleted.
#[test]
fn r3_1_a_folder_with_too_many_entries_has_its_own_error() {
    let b = bed();
    b.anchor.create_owner_only_child(SNAPSHOT_DIR).unwrap();
    for i in 0..=crate::managed_fs::MAX_LIST_ENTRIES {
        fs::write(folder(&b).join(format!("f{i}.bin")), b"x").unwrap();
    }
    let f = snap::write(&b.anchor, &payload_a()).unwrap_err();
    assert_eq!(f.error, WriteError::FolderTooManyEntries);
    assert_eq!(f.publication, snap::Publication::NotPublished);
    assert!(!f.staging_left_behind);
    assert_eq!(fs::read_dir(folder(&b)).unwrap().count(), crate::managed_fs::MAX_LIST_ENTRIES + 1, "nothing was created or deleted");
    assert_eq!(crate::mcp_export::write_error(f).code, "CI_EXPORT_FOLDER_REFUSED");
}

// ---- refusals: links, hard links, folders, permissions --------------------------------------------------------------------------

#[test]
fn a_destination_with_a_second_hard_link_is_refused_and_untouched() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    fs::hard_link(destination(&b), folder(&b).join("alias.bin")).unwrap();
    let f = snap::write(&b.anchor, &payload_b()).unwrap_err();
    assert_eq!(f.error, WriteError::DestinationRefused(FsError::Changed));
    assert!(!f.staging_left_behind);
    assert_eq!(fs::read(destination(&b)).unwrap(), payload_a());
    assert_eq!(names(&folder(&b)), ["alias.bin", SNAPSHOT_FILE]);
}

#[test]
fn a_destination_that_is_a_folder_is_refused_and_untouched() {
    let b = bed();
    b.anchor.create_owner_only_child(SNAPSHOT_DIR).unwrap();
    fs::create_dir(destination(&b)).unwrap();
    let f = snap::write(&b.anchor, &payload_a()).unwrap_err();
    assert_eq!(f.error, WriteError::DestinationRefused(FsError::NotFile));
    assert!(destination(&b).is_dir());
    assert_eq!(names(&folder(&b)), [SNAPSHOT_FILE]);
}

#[test]
fn a_destination_that_is_a_symbolic_link_is_refused_and_its_target_is_untouched() {
    let b = bed();
    b.anchor.create_owner_only_child(SNAPSHOT_DIR).unwrap();
    let outside = b.base.join("outside.txt");
    fs::write(&outside, b"outside").unwrap();
    if !make_file_link(&destination(&b), &outside) {
        eprintln!("NOT_RUN: this account may not create file symbolic links here");
        return;
    }
    let f = snap::write(&b.anchor, &payload_a()).unwrap_err();
    assert_eq!(f.error, WriteError::DestinationRefused(FsError::Link));
    assert_eq!(fs::read(&outside).unwrap(), b"outside");
    assert_eq!(names(&folder(&b)), [SNAPSHOT_FILE]);
}

#[test]
fn a_snapshot_folder_that_is_a_junction_or_symbolic_link_is_refused_and_its_target_is_untouched() {
    let b = bed();
    let outside = b.base.join("outside");
    fs::create_dir(&outside).unwrap();
    if !make_dir_link(&folder(&b), &outside) {
        eprintln!("NOT_RUN: could not create a junction or a folder symbolic link here");
        return;
    }
    let f = snap::write(&b.anchor, &payload_a()).unwrap_err();
    remove_dir_link(&folder(&b));
    assert_eq!(f.error, WriteError::Folder(FsError::Link));
    assert!(names(&outside).is_empty(), "nothing was written through the link");
}

#[test]
fn an_existing_folder_that_is_not_owner_only_is_not_used() {
    let b = bed();
    fs::create_dir(folder(&b)).unwrap(); // an inherited default permission is not the owner-only form
    let f = snap::write(&b.anchor, &payload_a()).unwrap_err();
    assert_eq!(f.error, WriteError::FolderNotOwnerOnly);
    assert!(names(&folder(&b)).is_empty());
}

#[test]
fn other_files_in_the_folder_are_never_deleted_not_even_old_staging_files() {
    let b = bed();
    snap::write(&b.anchor, &payload_a()).unwrap();
    // two names that look exactly like leftovers of an earlier crash, and one unrelated file
    for (name, content) in
        [("stage-0123456789abcdef.tmp", &b"old one"[..]), ("stage-deadbeef.tmp", &b"old two"[..]), ("notes.txt", &b"keep"[..])]
    {
        fs::write(folder(&b).join(name), content).unwrap();
    }
    snap::write(&b.anchor, &payload_b()).unwrap(); // success path
    fault::arm(fault::Fault::Write);
    snap::write(&b.anchor, &payload_a()).unwrap_err(); // failure path, with its own cleanup
    fault::clear();
    for (name, content) in
        [("stage-0123456789abcdef.tmp", &b"old one"[..]), ("stage-deadbeef.tmp", &b"old two"[..]), ("notes.txt", &b"keep"[..])]
    {
        assert_eq!(fs::read(folder(&b).join(name)).unwrap(), content, "{name}");
    }
    // Windows: the snapshot, the three other files, and no staging file of this call. macOS keeps the displaced record of the success path
    // and the staging file of the failed write (R2-03): two more entries.
    assert_eq!(names(&folder(&b)).len(), if cfg!(windows) { 4 } else { 6 });
}

// ---------------------------------------------------------------------------------------------------------------------
// Boundaries: the module is not reachable, and the pure part is pure
// ---------------------------------------------------------------------------------------------------------------------

fn manifest_file(relative: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)).unwrap_or_else(|_| panic!("cannot read {relative}"))
}

#[test]
fn only_the_explicit_export_module_reaches_the_snapshot_module() {
    // S2-C1b replaced the C1a invariant "nothing reaches the module" with this allowlist: lib.rs declares the module and its tests, and the
    // ONLY other production file that names it is `mcp_export.rs`, which only the explicit export command reaches.
    let lib = manifest_file("src/lib.rs");
    let lines: Vec<&str> = lib.lines().filter(|l| l.contains("mcp_snapshot")).map(str::trim).collect();
    assert_eq!(lines, ["mod mcp_snapshot;", "mod mcp_snapshot_tests;"]);

    // RT-07 adds the status module (the second closed file; it writes only to a test-supplied target) and its tests.
    let own = [
        "mcp_snapshot.rs",
        "mcp_snapshot_tests.rs",
        "lib.rs",
        "mcp_export.rs",
        "mcp_export_tests.rs",
        "mcp_status.rs",
        "mcp_status_tests.rs",
        // RT-07 test-only: the status target, the E2E chain step and the fixed names
        "install_flow_tests.rs",
    ];
    for entry in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap() {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.extension().is_none_or(|e| e != "rs") || own.contains(&file.as_str()) {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("mcp_snapshot"), "{file} names the snapshot module");
    }
    // the export module is named by lib.rs (declaration + start-up anchor), state.rs (one field) and commands.rs (one command) only
    let commands = manifest_file("src/commands.rs");
    assert_eq!(commands.matches("pub async fn export_atm_checkpoint_snapshot").count(), 1);
    assert_eq!(commands.matches("crate::mcp_export::write_prepared").count(), 1);
    assert_eq!(commands.matches("#[tauri::command]").count(), 39);
    assert_eq!(manifest_file("src/state.rs").matches("mcp_export").count(), 1);
    // build.rs and the capability name the one export command once; the configuration names nothing of it
    assert_eq!(manifest_file("build.rs").matches("snapshot").count(), 1);
    assert!(manifest_file("build.rs").contains("\"export_atm_checkpoint_snapshot\","));
    let caps = manifest_file("capabilities/default.json");
    assert_eq!(caps.matches("snapshot").count(), 1);
    assert!(caps.contains("\"allow-export-atm-checkpoint-snapshot\""));
    assert!(!manifest_file("tauri.conf.json").contains("snapshot"));
    // the start-up code builds the service with the resolved anchor and never writes, assesses or exports
    let setup = lib.split("fn setup").nth(1).unwrap().split("pub fn run").next().unwrap();
    // method-call forms: `health::run_and_record(` in the same function is not the export recorder (CI run 48072253991)
    for needle in ["write_prepared(", ".prepare(", ".begin_assessment(", ".recorder(", ".record(", "export_atm"] {
        assert!(!setup.contains(needle), "startup reaches {needle}");
    }
}

#[test]
fn the_module_reads_no_clock_environment_network_or_process_and_uses_only_the_managed_file_layer() {
    let source = manifest_file("src/mcp_snapshot.rs");
    let production = source.split("// Test seam.").next().unwrap();
    for needle in [
        "std::fs",
        "std::env",
        "std::net",
        "std::process",
        "SystemTime",
        "Instant",
        "::now(",
        "unsafe",
        "tauri",
        "reqwest",
        "OpenOptions",
        "File::create",
        "remove_dir_all",
        "read_dir",
        "println!",
    ] {
        assert!(!production.contains(needle), "mcp_snapshot.rs mentions {needle}");
    }
    assert!(production.contains("managed_fs::"));
}

// ---- S2-C2 cross-crate fixtures ------------------------------------------------------------------------------------------------------
/// The bytes the MCP server's C0 validator is tested with (`atm-mcp/tests/c1a_fixtures.rs`) are exactly what this serializer produces.
/// On any difference the test prints every real output, so the manifest can be re-pinned from the CI log.
#[test]
fn c1a_fixtures_equal_the_real_serializer_output() {
    let manifest: Value = serde_json::from_str(include_str!("../../atm-mcp/tests/fixtures/c1a/MANIFEST.json")).expect("manifest");
    assert_eq!(manifest["commitSha"], COMMIT);
    assert_eq!(manifest["runId"], RUN_ID);
    assert_eq!(manifest["runAttempt"], 1);
    assert_eq!(manifest["recordedAtUnix"], T0);
    let mut cases: Vec<(String, CiEvidenceReport)> = vec![
        ("passed".into(), passed()),
        ("failed_extra_job".into(), failed_extra_job()),
        ("failed_job".into(), failed_job()),
        ("not_assessed".into(), not_assessed_report()),
        ("provider_failure_no_kind".into(), provider_failure(None)),
    ];
    for kind in [
        ProviderFailureKind::RateLimited,
        ProviderFailureKind::NetworkUnavailable,
        ProviderFailureKind::Timeout,
        ProviderFailureKind::Forbidden,
        ProviderFailureKind::NotFound,
        ProviderFailureKind::HttpError,
        ProviderFailureKind::InvalidResponse,
        ProviderFailureKind::ResponseTooLarge,
        ProviderFailureKind::IncompleteResponse,
    ] {
        let name = serde_json::to_value(kind).unwrap().as_str().unwrap().to_ascii_lowercase();
        cases.push((format!("provider_failure_{name}"), provider_failure(Some(kind))));
    }
    // RT-10: two CONSTRUCTED shapes that the C0 rules accept but the mocked evaluator does not reach.
    cases.push(("insufficient_evidence_assessed".into(), insufficient_evidence_assessed()));
    cases.push(("failed_mixed_policy".into(), failed_mixed_policy()));
    let pinned = manifest["cases"].as_array().expect("cases");
    assert_eq!(pinned.len(), cases.len(), "one pinned fixture per case");
    let mut actual = String::new();
    let mut differ = Vec::new();
    for (i, (name, report)) in cases.iter().enumerate() {
        let text = String::from_utf8(build(report, T0).expect("build")).expect("utf-8");
        actual.push_str(&format!("FIXTURE {name} {text}\n"));
        if pinned[i]["name"] != name.as_str() || pinned[i]["bytes"] != text.as_str() {
            differ.push(name.clone());
        }
    }
    assert!(differ.is_empty(), "fixtures differ for {differ:?}; real serializer output:\n{actual}");
}
