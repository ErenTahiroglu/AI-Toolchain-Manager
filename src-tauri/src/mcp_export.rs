//! ATM MCP #60, S2-C1b: the explicit, user-requested export of the LAST displayed ECE assessment as the one MCP snapshot file.
//!
//! Contract: `docs/mcp60/C1B_C2_STORAGE_AND_TRUST_CONTRACT.md`, sections 2 and 3.
//!
//! WHAT THIS IS.
//! * [`ExportService`] keeps, in memory only, the last COMPLETED assessment (its request, its report, the backend UTC time at which
//!   it completed and an opaque random assessment id). `assess_atm_checkpoint` clears it when a new assessment starts, records it when
//!   that assessment ends and returns the id together with the report that the page displays.
//! * [`ExportService::prepare`] decides, without touching the disk, whether the requested assessment id is EXACTLY that record (RT-01:
//!   the commit/run/attempt alone cannot tell two assessments of the same checkpoint apart), whether the commit/run/attempt also match,
//!   whether it is younger than one hour, and builds the snapshot bytes with the C1a serializer. The snapshot time is the assessment
//!   completion time, never the export time. The WebView never sends a report: only the id and the three values.
//! * [`write_prepared`] opens the fixed anchor folder (no link followed) and calls the C1a writer. The names are C1a constants.
//!
//! WHAT THIS IS NOT. Not automatic (only `export_atm_checkpoint_snapshot`, an explicit command, calls it). Not a second verifier (the report
//! is the ECE report, copied). Not a human acceptance, an installation authorization or an attestation: any same-user program can write
//! the same file, so the snapshot stays `DESKTOP_REPORTED_UNATTESTED`. No path, no OS error text and no report text leave this module in an
//! error: every failure is a closed code with fixed Turkish text.
use crate::{
    ece_ci::{CiEvidenceReport, CiEvidenceRequest},
    ece_ci_live::{validate, AssessAtmCheckpointRequest, InputError},
    error::AppError,
    evidence_location::LocationMode,
    managed_fs::Dir,
    mcp_snapshot::{self, Failure, Publication, WriteError, WriteOutcome, Written},
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub const RESULT_SCHEMA: &str = "atm.ci-export.v1";
/// The C0 validity window. A record older than this is not exported (C0 would call it stale anyway).
pub const VALIDITY_SECONDS: i64 = 3600;

/// The last completed assessment. Memory only; never persisted.
#[derive(Debug, Clone)]
pub struct LastAssessment {
    /// Opaque, random, 32 lowercase hexadecimal characters (one UUIDv4, 122 random bits). It names exactly this completed report.
    pub id: String,
    pub request: CiEvidenceRequest,
    pub report: CiEvidenceReport,
    pub completed_at_unix: i64,
}

/// What `assess_atm_checkpoint` returns: the closed ECE report the page displays and the id that names exactly that result.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssessedCheckpoint {
    pub assessment_id: String,
    pub report: CiEvidenceReport,
}

/// The whole input of the export command (RT-01). Unknown fields are refused; no report, path or time can be sent.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExportCheckpointRequest {
    pub assessment_id: String,
    pub commit_sha: String,
    pub run_id: u64,
    pub run_attempt: u32,
}

impl ExportCheckpointRequest {
    pub fn checkpoint(&self) -> AssessAtmCheckpointRequest {
        AssessAtmCheckpointRequest { commit_sha: self.commit_sha.clone(), run_id: self.run_id, run_attempt: self.run_attempt }
    }
}

/// 32 lowercase hexadecimal characters.
pub fn valid_assessment_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Bytes ready to write, plus the times shown to the person.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub bytes: Vec<u8>,
    pub recorded_at_unix: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExportOutcome {
    Created,
    Replaced,
    /// macOS only: the replacement happened, and the displaced old file is still in the folder under a temporary name.
    ReplacedOldKept,
    /// R3.2 (Windows): replaced and verified; the displaced old record could not be removed and its state under the temporary name is NOT confirmed.
    ReplacedOldUnconfirmed,
    /// R3.1: a file with exactly these bytes was already in the evidence folder. Nothing was written, moved or left behind.
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub schema: &'static str,
    pub outcome: ExportOutcome,
    pub directory_flushed: bool,
    pub recorded_at: String,
    pub valid_until: String,
    /// CR-08: where the record was written. `ISOLATED_NOT_VISIBLE_TO_MCP` means the local MCP server cannot see it. `result_of` sets
    /// `NATIVE`; the command overwrites it with the service's mode.
    pub location_mode: LocationMode,
}

/// Held by the application state. `anchor` is resolved once at start-up by the application (never by a command argument).
///
/// SERIALIZATION. Assessment and export share ONE single-flight token (`AppState::ci_assess_in_flight`): while an export runs no
/// assessment can start, and while an assessment runs no export can start. The assessment records its result through a [`Recorder`]
/// INSIDE its blocking work, before the token is released, so a later assessment can never be overtaken by an older record.
pub struct ExportService {
    last: Arc<Mutex<Option<LastAssessment>>>,
    anchor: Option<PathBuf>,
    mode: LocationMode,
}

/// The write handle for the record, moved into the assessment's blocking work.
pub struct Recorder(Arc<Mutex<Option<LastAssessment>>>);

impl Recorder {
    /// The assessment ended with a report at `completed_at_unix` (backend UTC clock, `chrono::Utc::now`). Returns the new opaque id.
    pub fn record(&self, request: CiEvidenceRequest, report: CiEvidenceReport, completed_at_unix: i64) -> String {
        let id = uuid::Uuid::new_v4().simple().to_string();
        if let Ok(mut g) = self.0.lock() {
            *g = Some(LastAssessment { id: id.clone(), request, report, completed_at_unix });
        }
        id
    }
}

fn err(code: &'static str, message: &'static str) -> AppError {
    AppError::new(code, message)
}

fn input_error(e: InputError) -> AppError {
    match e {
        InputError::CommitSha => err("CI_EXPORT_INVALID_COMMIT", "Tam, küçük harfli, 40 karakterlik bir commit SHA gerekli."),
        InputError::RunId => err("CI_EXPORT_INVALID_RUN_ID", "Çalıştırma kimliği pozitif ve güvenli bir tam sayı olmalı."),
        InputError::RunAttempt => err("CI_EXPORT_INVALID_ATTEMPT", "Deneme numarası 1 ile 1000 arasında olmalı."),
    }
}

/// Step 1 of the contract: the same input rules as the assessment, with export error codes, and a well-formed assessment id.
pub fn check_input(request: &ExportCheckpointRequest) -> Result<(), AppError> {
    validate(&request.checkpoint()).map_err(input_error)?;
    if !valid_assessment_id(&request.assessment_id) {
        return Err(err("CI_EXPORT_INVALID_ASSESSMENT_ID", "Denetim kimliği geçersiz; gösterilen sonucu yeniden denetleyin."));
    }
    Ok(())
}

/// `YYYY-MM-DDTHH:MM:SSZ`; `None` outside the range C0 can read.
pub fn utc_text(unix: i64) -> Option<String> {
    if !(mcp_snapshot::MIN_RECORDED_AT_UNIX..=mcp_snapshot::MAX_RECORDED_AT_UNIX).contains(&unix) {
        return None;
    }
    chrono::DateTime::from_timestamp(unix, 0).map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

impl ExportService {
    /// Test-only: production always starts with a chosen location (`with_location`), so this has no non-test caller.
    #[cfg(test)]
    pub fn new(anchor: Option<PathBuf>) -> ExportService {
        ExportService { last: Arc::new(Mutex::new(None)), anchor, mode: LocationMode::Native }
    }

    /// CR-08: the start-up anchor with its mode (`evidence_location::choose_anchor`).
    pub fn with_location(location: (Option<PathBuf>, LocationMode)) -> ExportService {
        ExportService { last: Arc::new(Mutex::new(None)), anchor: location.0, mode: location.1 }
    }

    pub fn location_mode(&self) -> LocationMode {
        self.mode
    }

    pub fn anchor(&self) -> Option<&Path> {
        self.anchor.as_deref()
    }

    /// A new assessment starts: the old record is gone, so it can never be exported as if it were the new result.
    pub fn begin_assessment(&self) {
        if let Ok(mut g) = self.last.lock() {
            *g = None;
        }
    }

    pub fn recorder(&self) -> Recorder {
        Recorder(Arc::clone(&self.last))
    }

    /// Steps 1 and 3 to 6 of the contract (the caller holds the shared single-flight token, step 2). No disk access.
    pub fn prepare(&self, request: &ExportCheckpointRequest, now_unix: i64) -> Result<Prepared, AppError> {
        check_input(request)?;
        let wanted = validate(&request.checkpoint()).map_err(input_error)?;
        let last = self
            .last
            .lock()
            .map_err(|_| err("CI_EXPORT_INTERNAL", "Uygulama içi durum okunamadı; hiçbir şey yazılmadı."))?
            .clone()
            .ok_or_else(|| err("CI_EXPORT_NO_RESULT", "Dışa aktarılacak tamamlanmış bir denetim sonucu yok; önce denetimi çalıştırın."))?;
        // RT-01: the id names exactly the displayed result; a newer result of the same checkpoint has another id.
        if last.id != request.assessment_id || last.request != wanted {
            return Err(err(
                "CI_EXPORT_SUPERSEDED",
                "Gösterilen sonuç, son tamamlanan denetim değil; eski ya da başka bir sonuç dışa aktarılmaz. Yeniden denetleyin.",
            ));
        }
        let age = now_unix.checked_sub(last.completed_at_unix);
        if !matches!(age, Some(a) if (0..=VALIDITY_SECONDS).contains(&a)) {
            return Err(err(
                "CI_EXPORT_EXPIRED",
                "Bu denetim sonucu bir saatlik geçerlilik süresinin dışında; yeniden denetleyin. Eski bir sonuç yeni zamanla kaydedilmez.",
            ));
        }
        let bytes = mcp_snapshot::build(&last.report, last.completed_at_unix)
            .map_err(|_| err("CI_EXPORT_INTERNAL", "Kayıt oluşturulamadı; hiçbir şey yazılmadı."))?;
        Ok(Prepared { bytes, recorded_at_unix: last.completed_at_unix })
    }
}

/// Steps 8 and 9: open the anchor without following links and write with the C1a writer. Runs on a blocking worker.
pub fn write_prepared(anchor: Option<&Path>, prepared: &Prepared) -> Result<ExportResult, AppError> {
    let folder_unavailable = || err("CI_EXPORT_FOLDER_UNAVAILABLE", "Uygulamanın yerel veri klasörü kullanılamıyor; hiçbir şey yazılmadı.");
    let path = anchor.ok_or_else(folder_unavailable)?;
    let dir = Dir::open_anchor(path).map_err(|_| folder_unavailable())?;
    let written = mcp_snapshot::write(&dir, &prepared.bytes).map_err(write_error)?;
    result_of(written, prepared.recorded_at_unix)
}

pub fn result_of(written: Written, recorded_at_unix: i64) -> Result<ExportResult, AppError> {
    let internal = || err("CI_EXPORT_INTERNAL", "Kayıt zamanı gösterilemedi.");
    let recorded_at = utc_text(recorded_at_unix).ok_or_else(internal)?;
    let valid_until = chrono::DateTime::from_timestamp(recorded_at_unix + VALIDITY_SECONDS, 0)
        .map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .ok_or_else(internal)?;
    let outcome = match written.outcome {
        WriteOutcome::Created => ExportOutcome::Created,
        WriteOutcome::Replaced => ExportOutcome::Replaced,
        WriteOutcome::ReplacedOldKept => ExportOutcome::ReplacedOldKept,
        WriteOutcome::ReplacedOldUnconfirmed => ExportOutcome::ReplacedOldUnconfirmed,
        WriteOutcome::Unchanged => ExportOutcome::Unchanged,
    };
    Ok(ExportResult {
        schema: RESULT_SCHEMA,
        outcome,
        directory_flushed: written.directory_flushed,
        recorded_at,
        valid_until,
        location_mode: LocationMode::Native,
    })
}

const STAGING_NOTE: &str = " Kanıt klasöründe geçici bir dosya kalmış olabilir; ATM onu silmez.";
const DISPLACED_NOTE: &str = " Önceki kayıt kanıt klasöründe geçici bir adla duruyor; ATM onu silmez.";

/// Closed mapping of every C1a failure. No OS text, no path. RT-03: "nothing changed" is said ONLY when the writer knows that the
/// snapshot name was not changed ([`Publication::NotPublished`]).
pub fn write_error(f: Failure) -> AppError {
    let (code, base): (&'static str, &'static str) = match (f.publication, f.error) {
        (Publication::Uncertain, _) => (
            "CI_EXPORT_STATE_UNCERTAIN",
            "Kaydın yerine konup konmadığı doğrulanamadı; son durum bilinmiyor. Kanıt klasöründeki kayda güvenmeyin ve yeniden dışa aktarın.",
        ),
        (Publication::PreviousDisplaced, _) => (
            "CI_EXPORT_PREVIOUS_DISPLACED",
            "Yeni kayıt yerine konamadı ve önceki kayıt eski yerine geri konamadı. Kayıt yerinde değil ya da orada başka bir öğe var; yeniden dışa aktarın.",
        ),
        // R3.1: after a Windows rollback that was CONFIRMED (the name was read again), the failure is a plain "not written".
        (Publication::NotPublished, WriteError::PublishedUnreadable(_) | WriteError::PublishedMismatch | WriteError::PublishedFileNotOwnerOnly) => (
            "CI_EXPORT_NOT_WRITTEN",
            "Yeni kayıt yerine konduktan sonra doğrulanamadı ve yerinden alındı; varsa önceki kayıt aynı kimlikle yerine geri konduğu yeniden okunarak doğrulandı.",
        ),
        (_, WriteError::PublishedUnreadable(_) | WriteError::PublishedMismatch | WriteError::PublishedFileNotOwnerOnly) => (
            "CI_EXPORT_PUBLISHED_UNVERIFIED",
            "Yeni kayıt yerine kondu ancak geri okunarak doğrulanamadı. Geri alma yapılmadı ya da tamamlanamadı; bu kayda güvenmeyin ve yeniden dışa aktarın.",
        ),
        (Publication::Published, _) => (
            "CI_EXPORT_PUBLISHED_UNVERIFIED",
            "Yeni kayıt yerine kondu ancak sonraki bir adım başarısız oldu. Geri alma yapılmadı ya da tamamlanamadı; bu kayda güvenmeyin ve yeniden dışa aktarın.",
        ),
        (Publication::NotPublished, WriteError::Folder(_) | WriteError::FolderNotOwnerOnly) => (
            "CI_EXPORT_FOLDER_REFUSED",
            "Kanıt klasörü güvenli biçimde kullanılamıyor (bağlantı ya da yalnızca size ait olmayan izinler); hiçbir şey yazılmadı.",
        ),
        (Publication::NotPublished, WriteError::Stage(_) | WriteError::StageMismatch | WriteError::StageNotOwnerOnly | WriteError::Publish(_)) => {
            ("CI_EXPORT_NOT_WRITTEN", "Kayıt yazılamadı; varsa önceki kayıt değiştirilmedi.")
        }
        (Publication::NotPublished, WriteError::RetainedLimit) => (
            "CI_EXPORT_NOT_WRITTEN",
            "Kanıt klasöründe ATM'nin ürettiği adlara sahip, silinmeden saklanan çok sayıda eski geçici dosya var (önceki kayıtlar ya da reddedilmiş yeni kayıtlar olabilir); hiçbir şey yazılmadı. Aynı kayıt yeniden dışa aktarılırsa dosya eklenmez. Dosyaları kontrol edip kendiniz silin; yeri ve adımlar belgelerde yazılıdır.",
        ),
        (Publication::NotPublished, WriteError::FolderTooManyEntries) => (
            "CI_EXPORT_FOLDER_REFUSED",
            "Kanıt klasöründe ATM'nin güvenle listeleyebileceğinden çok öğe var; hiçbir şey yazılmadı ve hiçbir şey silinmedi. Klasörde başka öğelerin ne olduğuna bir kişi bakmalıdır.",
        ),
        (Publication::NotPublished, WriteError::DestinationRefused(_)) => {
            ("CI_EXPORT_DESTINATION_REFUSED", "Hedefteki öğe tek bağlantılı düz bir dosya değil; dokunulmadı ve hiçbir şey yazılmadı.")
        }
        (Publication::NotPublished, WriteError::InvalidInput) => ("CI_EXPORT_INTERNAL", "Kayıt boyutu geçersiz; hiçbir şey yazılmadı."),
    };
    let mut message = base.to_string();
    if f.displaced_kept {
        message.push_str(DISPLACED_NOTE);
    }
    if f.staging_left_behind {
        message.push_str(STAGING_NOTE);
    }
    AppError::new(code, message)
}
