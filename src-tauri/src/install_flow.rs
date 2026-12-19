//! Phase 3D-2: the installation workflow the application offers its user:
//! catalog -> tool details -> installation preview -> confirmation -> result -> installed-tool details.
//!
//! Everything the WebView can ask for goes through [`InstallService`]. The WebView sends **identifiers and one acknowledgement** -- an
//! entry id and an action, an offer id with the preview digest it saw, a cancel -- and never a path, a URL, a command line, a script,
//! bytes or a digest to trust. Rust decides everything else:
//!
//! * **What can be installed at all** comes from the compiled-in supply ([`Sources`]): reviewed recipes, authenticated reference
//!   digests and the artifact provider. In a release build that supply is EMPTY (empty recipe list, empty authenticated-reference set, no
//!   artifact provider), so every tool is "verification incomplete" and nothing can be previewed for installation.
//! * **The preview** is built here, from the recipe, the authenticated references, the catalog, the manager's own state and the fixed
//!   behaviour of the adapter: exact source, version, platform, digest, every filesystem effect, the notices, the rollback contract.
//!   Its digest is what the user's confirmation is bound to ([`crate::consent`]).
//! * **The confirmation** is single-use, short-lived and plan-bound. Before anything is applied the preview is rebuilt from scratch and
//!   must still hash to the digest that was confirmed (freshness), the artifact is checked against the recipe and the authenticated
//!   reference, a Phase 3A approval is derived from the grant, and the adapter takes the tool's lock and consumes the grant.
//! * **Nothing runs.** No process is started, no network is used, no path comes from the interface. The acting adapter exists only in
//!   test builds and in a build made with the `synthetic-pilot` feature, and even there it accepts synthetic recipes only.
//!
//! The in-app confirmation is not authentication; see `docs/phase-3d2/MVP-CONSENT-MODEL.md`.

use crate::{
    adapter::{Adapter, Inspection},
    approval::{self, Action, Actor, ApprovalPolicy, Situation, UserAction},
    attestation::Evidence,
    audit::{self, canonical_json, sha256_hex, EventContext, NewEvent},
    catalog::{self, CatalogEntry},
    consent::{Binding, ConsentBook, ConsentGrant, GRANT_TTL_SECONDS},
    discovery::{
        reference::{ReferenceDigest, ReferenceSet},
        store,
    },
    error::{AppError, AppResult},
    lifecycle::{check_artifact_for, Authority, PilotRecipe, Receipt, RollbackReport, TxnError},
    managed_root::{AppDataAnchor, ManagedRoot, RootError},
    pilot_allowance::{self, OneTimePilot, Status as AllowanceStatus},
    plan::{self, HostFacts, InstallPlan, PlanRequest},
    recipe::{self, RecipeRegistry, ValidatedRecipe},
    settings,
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};

pub const SURFACE: &str = "local-cli";
pub const SCOPE: &str = "user";

// ---------------------------------------------------------------------------------------------------------------------
// The supply: what could ever be installed (empty in a release build)
// ---------------------------------------------------------------------------------------------------------------------

/// Where the bytes of an artifact come from. There is no implementation that reads a file the interface names, downloads anything or
/// starts a program: the only implementations are "nothing" (release) and synthetic in-memory bytes (tests / `synthetic-pilot`).
pub trait ArtifactProvider: Send + Sync {
    fn bytes(&self, tool_id: &str, version: &str, platform: &str) -> Result<Vec<u8>, &'static str>;
}

#[cfg_attr(any(feature = "synthetic-pilot", feature = "jq-pilot"), allow(dead_code))]
struct NoArtifacts;

impl ArtifactProvider for NoArtifacts {
    fn bytes(&self, _: &str, _: &str, _: &str) -> Result<Vec<u8>, &'static str> {
        Err("artifact_not_available")
    }
}

/// Third-party notices that belong to one recipe. A notice bundle is presented by the application and bound into the confirmed preview
/// by its digest; it is never written into a tool's version folder (the adapter owns exactly one file there).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeBundle {
    pub tool_id: String,
    pub version: String,
    pub title: String,
    /// One line per component whose notice is included, e.g. "Oniguruma - BSD-2-Clause".
    pub components: Vec<String>,
    /// Legal facts that are still unresolved. Shown, never hidden.
    pub unresolved: Vec<String>,
    pub text: String,
}

impl NoticeBundle {
    pub fn digest(&self) -> String {
        sha256_hex(&canonical_json(&serde_json::to_value(self).unwrap_or(serde_json::Value::Null)))
    }
}

pub struct Sources {
    pub registry: RecipeRegistry,
    /// Authenticated references that are not compiled into the reference module (synthetic references only; empty in a release build).
    pub extra_authenticated: Vec<ReferenceDigest>,
    pub artifacts: Box<dyn ArtifactProvider>,
    pub notices: Vec<NoticeBundle>,
    /// Reviewed evidence records (source attestations, local-use licence records). EMPTY in a release build.
    pub evidence: Evidence,
    /// The REAL recipes this build may apply. EMPTY in a release build, so only synthetic recipes can ever be applied.
    pub pilot_gate: Vec<PilotRecipe>,
    /// The ONE real recipe this build may install ONCE (Phase 3D-5, Issue #24). `None` in a release build and in the synthetic supplies: then no
    /// one-time rule applies (only synthetic recipes can be applied there). When it is `Some`, EVERY real recipe must be the one it covers.
    pub one_time: Option<OneTimePilot>,
}

impl Sources {
    /// The release supply: nothing.
    #[cfg_attr(any(feature = "synthetic-pilot", feature = "jq-pilot"), allow(dead_code))]
    pub fn production() -> Sources {
        Sources {
            registry: RecipeRegistry::production(),
            extra_authenticated: Vec::new(),
            artifacts: Box::new(NoArtifacts),
            notices: Vec::new(),
            evidence: Evidence::production(),
            pilot_gate: Vec::new(),
            one_time: None,
        }
    }

    fn references(&self, conn: &Connection) -> AppResult<ReferenceSet> {
        let mut refs = ReferenceSet::production(conn)?;
        refs.authenticated.extend(self.extra_authenticated.iter().cloned());
        Ok(refs)
    }

    fn notices_for(&self, tool: &str, version: &str) -> Option<&NoticeBundle> {
        self.notices.iter().find(|n| n.tool_id == tool && n.version == version)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// What the interface sees
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// No reviewed recipe, no authenticated reference, or another unmet condition: the manager cannot vouch for an installation.
    VerificationIncomplete,
    /// Everything else is in order, but the licence has not been accepted by a review.
    LicenseReviewRequired,
    /// Installable: a validated recipe, an authenticated artifact. The user may open the preview.
    Available,
    /// A preview is open and waits for the user's confirmation.
    ReadyForApproval,
    Installing,
    InstalledVerified,
    /// Something is wrong that a person has to look at (drift, an unfinished transaction, an unreadable state).
    FailedNeedsAttention,
    /// It was installed by this manager and has been removed again.
    Removed,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    pub code: String,
    pub text: String,
}

fn reason(code: &str) -> Reason {
    Reason { code: code.to_string(), text: reason_text(code) }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolState {
    pub entry_id: String,
    pub status: Status,
    pub reasons: Vec<Reason>,
    /// The exact version a validated recipe installs.
    pub version: Option<String>,
    pub installed_version: Option<String>,
    /// `install` or `uninstall` while a preview waits for confirmation.
    pub pending_action: Option<Action>,
    pub offer_expires_at: Option<String>,
    pub synthetic: bool,
    pub can_install: bool,
    pub can_remove: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Effect {
    /// Always relative to the manager's own folder, never an absolute path.
    pub place: String,
    /// `create` | `replace` | `remove` | `read`
    pub change: String,
    /// Does it still exist after a successful run?
    pub remains: bool,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceView {
    pub repository: String,
    pub immutable_commit: String,
    pub source_attested: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactView {
    pub file_name: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub format: String,
    /// Always `exact_file`: the digest is of the very file that is installed, not of an archive.
    pub digest_scope: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeView {
    pub title: String,
    pub sha256: String,
    pub components: Vec<String>,
    pub unresolved: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RollbackView {
    pub reliability: String,
    pub undoes: Vec<String>,
    pub does_not_undo: Vec<String>,
    pub text: String,
}

/// Everything the user is shown before confirming, and exactly what the confirmation is bound to (through its digest).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewContent {
    pub action: Action,
    pub entry_id: String,
    pub display_name: String,
    pub version: String,
    pub platform_target: String,
    pub architecture: String,
    pub source: SourceView,
    pub artifact: ArtifactView,
    /// Where the bytes come from, from the reviewed recipe: `local_retained_file` | `synthetic_in_memory` | `undeclared`.
    pub artifact_origin: String,
    /// The same, in words the person reads (also part of what the confirmation is bound to).
    pub origin_text: String,
    pub authentication: String,
    pub license_state: String,
    pub license_spdx: String,
    /// What the licence decision covers and what it does not, in words (part of what the confirmation is bound to).
    pub license_scope_text: String,
    /// How the installed file is stored and what it is NOT (a stored copy; not a command, not on PATH, never run). Part of the confirmation.
    pub installed_as_text: String,
    pub notices: Option<NoticeView>,
    pub effects: Vec<Effect>,
    /// What the manager will NOT do, stated explicitly.
    pub not_done: Vec<String>,
    pub network_used: bool,
    pub rollback: RollbackView,
    pub synthetic: bool,
    pub installed_version: Option<String>,
    /// Does the manager's own folder exist yet? (The first installation creates it.)
    pub manager_folder_exists: bool,
    pub plan_id: String,
    pub recipe_id: String,
    pub recipe_digest: String,
    pub effects_digest: String,
    pub consent_statement: String,
    /// The MCP install proposal this preview was opened from, if any (MVP C bridge, [`crate::mcp_proposal`]). Bound into the preview
    /// digest; omitted when absent, so a preview opened without a proposal keeps exactly its earlier digest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_proposal_digest: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPreview {
    pub offer_id: String,
    pub created_at: String,
    pub expires_at: String,
    pub preview_digest: String,
    pub content: PreviewContent,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptView {
    pub txn_id: String,
    pub action: Action,
    pub version: Option<String>,
    pub completed_at: String,
    pub artifact_sha256: Option<String>,
    pub kept: Vec<String>,
    /// RT-07: the receipt's own digest (`lifecycle::receipt_digest`), the value an MCP status record binds to.
    pub receipt_digest: String,
}

fn receipt_view(r: &Receipt) -> ReceiptView {
    ReceiptView {
        txn_id: r.txn_id.clone(),
        action: r.action,
        version: r.to_version.clone().or_else(|| r.from_version.clone()),
        completed_at: r.completed_at.clone(),
        artifact_sha256: r.artifact_sha256.clone(),
        kept: r.kept.clone(),
        receipt_digest: r.receipt_digest.clone(),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RollbackOutcome {
    /// `not_needed` | `restored` | `partial` | `failed`
    pub status: String,
    pub undone: Vec<String>,
    pub not_undone: Vec<String>,
    pub not_covered: Vec<String>,
}

fn rollback_outcome(r: &RollbackReport) -> RollbackOutcome {
    RollbackOutcome {
        status: r.status.clone(),
        undone: r.undone.clone(),
        not_undone: r.not_undone.iter().map(|n| format!("{}: {}", n.what, n.why)).collect(),
        not_covered: r.not_covered.clone(),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    /// `completed` | `already_applied` | `failed` | `refused` | `needs_attention`
    /// (`needs_attention`: the operation itself happened and is verified, but its audit outcome could not be persisted, or the state after it
    /// could not be verified. The actual state, the journal and the receipt are true; recovery can reconcile the missing audit row.)
    pub outcome: String,
    /// Was the audit row of this answer written? `false` is never hidden: a refusal or failure still stands, a success becomes `needs_attention`.
    pub audit_recorded: bool,
    pub action: Option<Action>,
    pub entry_id: Option<String>,
    pub version: Option<String>,
    pub code: Option<String>,
    pub message: String,
    pub receipt: Option<ReceiptView>,
    pub rollback: Option<RollbackOutcome>,
    pub state: Option<ToolState>,
    /// RT-07: only for a confirmation of a preview that carried an MCP proposal: what happened to the MCP status record. `None` otherwise.
    pub mcp_status: Option<crate::mcp_status::McpStatusView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub text: String,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeFull {
    #[serde(flatten)]
    pub summary: NoticeView,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledDetails {
    pub entry_id: String,
    pub display_name: String,
    pub state: ToolState,
    pub version: Option<String>,
    pub artifact: Option<ArtifactView>,
    /// Relative to the manager's own folder.
    pub location: Option<String>,
    pub receipt: Option<ReceiptView>,
    pub checks: Vec<Check>,
    pub history: Vec<ReceiptView>,
    pub notices: Option<NoticeFull>,
    pub kept: Vec<String>,
    pub never: Vec<String>,
    pub last_result: Option<InstallResult>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoverySummary {
    pub examined: bool,
    /// Audit rows reconstructed from independently checked manager-owned evidence (a committed receipt AND its committed journal).
    pub audit_reconciled: u32,
    /// Committed operations whose audit row is still missing and could not be reconstructed.
    pub audit_unreconciled: u32,
    /// RT-09: confirmations on record (`approve`/`passed`) with NO outcome row and NO committed receipt. The audit trail cannot say
    /// whether anything happened; nothing is fabricated, each one is reported.
    pub approvals_without_outcome: u32,
    pub rolled_back: u32,
    pub rolled_forward: u32,
    pub needs_attention: u32,
    pub notes: Vec<String>,
}

// ---- requests: nothing but identifiers and one acknowledgement ----------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrepareRequest {
    pub entry_id: String,
    pub action: Action,
}

/// What the `prepare_install` command accepts: the prepare request plus, optionally, the digest of an MCP install proposal that the
/// person carried over from an MCP host. It is checked against the desktop's own recomputation; it never opens or confirms anything.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrepareCommandRequest {
    pub entry_id: String,
    pub action: Action,
    #[serde(default)]
    pub mcp_proposal_digest: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfirmRequest {
    pub offer_id: String,
    pub preview_digest: String,
    pub acknowledged: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CancelRequest {
    pub offer_id: String,
}

// ---------------------------------------------------------------------------------------------------------------------
// Texts
// ---------------------------------------------------------------------------------------------------------------------

pub fn reason_text(code: &str) -> String {
    match code {
        "artifact_source_undeclared" | "artifact_origin_conflict" | "artifact_origin_unknown" => "Dosyanın kaynağı tarifte açık ve tutarlı biçimde belirtilmemiş (indirme adresi ya da yerel saklanan dosya, ikisi birden değil).",
        "pilot_not_armed" => "Bu gerçek aracın TEK SEFERLİK kurulum izni bu derlemede henüz etkinleştirilmedi; ayrı bir kullanıcı yetkisi ve ayrı bir değişiklik gerekir.",
        "pilot_wrong_data_directory" => "Bu gerçek aracın tek seferlik kurulum izni başka bir veri klasörü için etkinleştirilmiş; bu klasörde kurulamaz.",
        "pilot_allowance_not_for_this_recipe" => "Bu derlemenin tek seferlik kurulum izni bu tarifi kapsamıyor.",
        "pilot_allowance_consumed" => "Tek seferlik kurulum izni KULLANILDI. Kaldırma izni geri açmaz; yeni bir kurulum için yeni, açık bir kullanıcı yetkisi gerekir.",
        "pilot_allowance_unresolved" => "Bir kurulum başlatılmıştı ama sonuçlanmadı; tek seferlik izin belirsiz. Hiçbir şey otomatik sıfırlanmadı veya silinmedi; bir kişinin bakması gerekiyor.",
        "pilot_allowance_state_invalid" | "pilot_allowance_state_for_another_installation" | "pilot_allowance_state_contradicts_receipts" | "pilot_allowance_record_missing" | "pilot_allowance_unreadable" | "pilot_allowance_witness_unreadable" => "Tek seferlik kurulum izninin kaydı güvenilir değil (bozuk, eksik, başka bir kuruluma ait veya makbuzlarla çelişiyor). Hiçbir şey sıfırlanmadı; bir kişinin bakması gerekiyor.",
        "recipe_not_enabled" => "Bu derlemede bu gerçek araç için kurulum etkinleştirilmedi; ayrı, gözden geçirilmiş bir etkinleştirme gerekir.",
        "notices_missing_or_changed" => "Lisans yalnızca belirli bir bildirim metni için, yerel kullanıma kabul edildi; uygulamadaki bildirim metni o metinle aynı değil.",
        "no_reviewed_recipe" => "Bu araç için incelenmiş ve onaylanmış bir kurulum tarifi yok.",
        "ambiguous_recipes" => "Bu araç için birden fazla tarif var; hiçbiri kullanılmıyor.",
        "host_not_supported" => "Bu bilgisayarın platformu desteklenen platformlardan biri değil.",
        "artifact_not_authenticated" | "authenticated_references_conflict" => {
            "Dosyanın özeti, bağımsız olarak doğrulanmış bir kaynakla eşleşmiyor."
        }
        "license_not_accepted" => "Lisans, kabul edildi sonucuyla bir incelemeden geçmedi.",
        "not_reviewed" | "changed_after_review" | "reviewer" => "Tarif bağımsız bir incelemeden geçmedi (veya incelemeden sonra değişti).",
        "staging_evidence" => "Bağımsız bir deneme (staging) kanıtı yok.",
        "source_not_immutable" | "source_attestation_unverifiable" => "Kaynak, değişmez bir sürüm numarasına bağımsız olarak bağlanmadı.",
        "rollback_contract" => "Geri alma sözleşmesi eksik veya geçersiz.",
        "entry_quarantined" => "Kayıt karantinada veya engelli.",
        "execution_policy_blocked" => "Bu kayıt için kapsamlı yazılı yetki olmadan hiçbir işlem yapılamaz.",
        "entry_removed" => "Bu kayıt katalogdan kaldırılmış.",
        "audit_outcome_missing" => "Son işlem tamamlandı ve doğrulandı, ancak denetim kaydı yazılamadı. \"Kurtarmayı çalıştır\", kaydı yöneticinin klasöründeki makbuz ve günlükten yeniden kurar. Bu sırada yeni işlem başlatılamaz.",
        "audit_unavailable" => "Denetim kaydı okunamıyor veya yazılamıyor. Denetim kaydı olmadan yeni işlem yapılmaz; mevcut dosyalara dokunulmadı.",
        "post_verification_failed" => "İşlem tamamlandı ama sonrasında durum beklendiği gibi doğrulanamadı. Hiçbir şey otomatik düzeltilmedi veya silinmedi.",
        "unfinished_transaction" => "Yarım kalmış bir işlem var. Önce \"Kurtarmayı çalıştır\" ile durumu denetleyin.",
        "installed_artifact_drift"
        | "installed_artifact_missing"
        | "installed_state_pointer_mismatch"
        | "installed_state_receipt_mismatch"
        | "installed_state_has_no_valid_receipt"
        | "installed_identity_unprovable"
        | "installed_folder_has_unexpected_entries"
        | "installed_state_missing"
        | "installed_version_differs_from_recipe"
        | "pointer_unreadable" => "Kurulu dosya, kurulum sırasında kaydedilen durumla uyuşmuyor. Hiçbir şey otomatik düzeltilmedi.",
        "root_creation_unfinished"
        | "root_identity_mismatch"
        | "root_not_owner_only"
        | "root_layout_unexpected"
        | "root_not_registered" => "Yöneticinin kendi klasörü beklenen durumda değil. Hiçbir şey otomatik düzeltilmedi.",
        c if c.starts_with("fs_") => "Dosya sistemi işlemi güvenli biçimde tamamlanamadı.",
        _ => "Bu koşul karşılanmadı.",
    }
    .to_string()
}

fn refusal_text(code: &str) -> String {
    match code {
        "consent_bad_identifier" | "consent_unknown" => "Bu onay isteği tanınmadı. Önizlemeyi yeniden açın.",
        "consent_already_used" => "Bu onay zaten kullanıldı. Aynı onay ikinci kez kabul edilmez; önizlemeyi yeniden açın.",
        "consent_cancelled" => "Bu önizleme iptal edilmişti. Önizlemeyi yeniden açın.",
        "consent_expired" => "Önizlemenin süresi doldu. Önizlemeyi yeniden açın.",
        "consent_superseded" => "Bu araç için daha yeni bir önizleme açıldı; eskisi geçersiz.",
        "consent_preview_changed" => "Onaylanan önizleme, uygulamanın elindeki önizlemeyle aynı değil. Hiçbir şey yapılmadı.",
        "consent_not_acknowledged" => "Açık onay verilmedi. Hiçbir şey yapılmadı.",
        "confirmation_policy_denied" => "Onay ilkesi bu işleme izin vermedi. Hiçbir şey yapılmadı. Önizlemeyi yeniden açın.",
        "mcp_proposal_bad_shape" | "mcp_proposal_unsupported_operation" | "mcp_proposal_mismatch" | "mcp_proposal_not_proposable" => {
            "MCP önerisi bu önizlemeyle eşleşmiyor (başka araç, işlem, katalog verisi veya platform). Hiçbir şey önerilmedi ve yapılmadı."
        }
        "preview_stale" => {
            "Önizlemeden sonra bir şey değişti (tarif, kayıt, kurulu durum veya dosyalar). Hiçbir şey yapılmadı; önizlemeyi yeniden açın."
        }
        "no_reviewed_recipe" | "not_available" => "Bu araç için kurulum yapılamaz: doğrulama tamamlanmadı.",
        "already_installed" => "Bu araç zaten kurulu.",
        "not_installed" => "Bu araç kurulu değil.",
        "needs_attention" => "Bu araç dikkat gerektiriyor; önce durumu denetleyin.",
        "busy" | "Busy" => "Bu araç için başka bir işlem sürüyor. Hiçbir şey yapılmadı.",
        "artifact_not_available" => "Bu sürümün dosyası bu bilgisayarda hazır değil. Hiçbir şey yapılmadı.",
        "artifact_does_not_match_recipe" | "artifact_format_mismatch" | "artifact_not_authenticated_for_this_platform" => {
            "Dosya, tarifteki ve doğrulanmış kaynaktaki özetle eşleşmiyor. Hiçbir şey yapılmadı."
        }
        "audit_unavailable" => "Denetim kaydı yazılamadığı için hiçbir şey yapılmadı. Onay kullanıldı; önizlemeyi yeniden açın.",
        "audit_outcome_not_persisted" => "İşlem YAPILDI ve doğrulandı, ancak denetim kaydı yazılamadı. Gerçek durum ve makbuz doğrudur; \"Kurtarmayı çalıştır\" eksik kaydı yeniden kurar.",
        "post_verification_failed" => "İşlem tamamlandı ama sonrasında durum doğrulanamadı. Hiçbir şey otomatik düzeltilmedi; durumu denetleyin.",
        "artifact_not_a_plain_file" => "Dosya düz, tek bağlantılı bir dosya değil (bağlantı, klasör veya özel girdi). Hiçbir şey yapılmadı.",
        "artifact_size_mismatch" => "Dosyanın boyutu tarifteki boyutla aynı değil. Hiçbir şey yapılmadı.",
        "production_adapter_not_enabled" => "Bu sürümde gerçek kurulum kapalıdır. Hiçbir şey yapılmadı.",
        "pilot_allowance_consumed" => "Tek seferlik kurulum izni kullanıldı; yeni kurulum için yeni, açık bir kullanıcı yetkisi gerekir. Hiçbir şey yapılmadı.",
        "pilot_allowance_unavailable" | "pilot_allowance_unresolved" => "Tek seferlik kurulum izni şu anda kullanılamaz (başka bir istek aldı veya durumu belirsiz). Hiçbir şey yapılmadı.",
        c if c.starts_with("pilot_") => "Tek seferlik kurulum izni bu işlem için açık değil. Hiçbir şey yapılmadı.",
        "real_install_locked" => "Gerçek dosyanın kurulumu bu derlemede KİLİTLİDİR: ayrı, gözden geçirilmiş ve kullanıcı tarafından açıkça yetkilendirilmiş bir değişiklik gerekir. Dosya açılmadı, hiçbir şey yapılmadı.",
        "consent_binding_mismatch" | "consent_actor_mismatch" => "Onay, bu işlemin ayrıntılarına bağlı değil. Hiçbir şey yapılmadı.",
        "approval_expired" => "Onayın süresi dolmuş. Hiçbir şey yapılmadı veya yapılan geri alındı.",
        "injected_failure" => "İşlem sırasında bir hata oluştu ve geri alındı.",
        "fs_access_denied" => "Yöneticinin klasörüne yazma izni verilmedi. İşlem geri alındı.",
        "fs_io" => "Disk yazma hatası (örneğin yer kalmadı). İşlem geri alındı.",
        _ => "İşlem reddedildi veya geri alındı.",
    }
    .to_string()
}

fn upper(code: &str) -> String {
    code.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).take(64).collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------------------------------------------------

/// T8 isolation (round 3): the two facts that `policy_gate` hands to the confirmation policy engine. They are stated ONCE, here, and are not
/// attestations. See `docs/mcp60/T8_ISOLATION_AND_DEFERRED.md` and the doc comment of `policy_gate`.
/// The person's acknowledgement of one offer reached this process. NOT a native OS confirmation; no provenance.
const GATE_PER_OPERATION_ACKNOWLEDGED: bool = true;
/// This gate handles the synthetic flow only. Real operations are closed separately (`production_adapter_not_enabled`).
const GATE_REAL_OPERATION: bool = false;

type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;
#[cfg(test)]
pub(crate) type FaultHook = Arc<dyn Fn(crate::lifecycle::Point) -> Option<crate::lifecycle::Fault> + Send + Sync>;

pub struct InstallService {
    anchor: AppDataAnchor,
    sources: Sources,
    book: ConsentBook,
    clock: Clock,
    /// Tools this process is working on right now (so "installing" is told from "left unfinished by a crash").
    busy: Mutex<HashSet<String>>,
    last: Mutex<HashMap<String, InstallResult>>,
    /// T8: the confirmation policy. Until onboarding and storage exist (not built in this round) it is the in-memory D1 default, which is
    /// what this flow always did: one explicit acknowledgement of the offer for every operation (not a native, attested confirmation).
    policy: Mutex<crate::confirmation_policy::Record>,
    #[cfg(test)]
    pub(crate) fault: Option<FaultHook>,
    /// RT-07 (review B1): where the MCP status record may be written. It exists in TEST builds only; every other build answers
    /// `NOT_WRITTEN_IN_THIS_BUILD` (see [`InstallService::mcp_status_target`]).
    #[cfg(test)]
    pub(crate) mcp_status_target: Option<crate::mcp_status::Target>,
}

struct BusyGuard<'a> {
    set: &'a Mutex<HashSet<String>>,
    tool: String,
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut s) = self.set.lock() {
            s.remove(&self.tool);
        }
    }
}

/// What was learned about one tool's recipe, plan and the catalog entry.
struct Resolved {
    entry: CatalogEntry,
    valid: ValidatedRecipe,
    refs: ReferenceSet,
    plan: InstallPlan,
    platform: String,
}

enum Unavailable {
    Verification(Vec<Reason>),
    License(Vec<Reason>),
}

/// What the manager's own folder says about one tool.
struct Probe {
    root_exists: bool,
    inspection: Option<Inspection>,
    attention: Option<String>,
    /// The one-installation allowance, when this recipe is covered by one (Phase 3D-5).
    allowance: Option<AllowanceStatus>,
}

impl InstallService {
    /// The release service: the empty supply.
    #[cfg_attr(any(feature = "synthetic-pilot", feature = "jq-pilot"), allow(dead_code))]
    pub fn new(data_dir: PathBuf) -> InstallService {
        InstallService::with_sources(data_dir, Sources::production(), Arc::new(Utc::now))
    }

    /// The service the application starts with: the empty release supply, or -- only in a build made with the `synthetic-pilot` feature --
    /// the synthetic one. Nothing in the interface chooses.
    pub fn for_app(data_dir: PathBuf) -> InstallService {
        #[cfg(feature = "synthetic-pilot")]
        {
            let input = data_dir.join(supply::RETAINED_FOLDER);
            InstallService::with_sources(data_dir, supply::sources_for_app(input), Arc::new(Utc::now))
        }
        // Phase 3D-4: the ONE reviewed jq pilot, still LOCKED for the real bytes (see `jq_pilot::B3_UNLOCK`)
        #[cfg(feature = "jq-pilot")]
        {
            let input = data_dir.join(jq_pilot::INPUT_FOLDER);
            InstallService::with_sources(data_dir, jq_pilot::sources_for_app(input), Arc::new(Utc::now))
        }
        #[cfg(not(any(feature = "synthetic-pilot", feature = "jq-pilot")))]
        {
            InstallService::new(data_dir)
        }
    }

    /// Once at start-up, before anything else may use the service: puts the synthetic tools into the catalog of the (isolated) data
    /// directory when the pilot feature is on, and lets the manager finish or undo the unfinished work of its own earlier run.
    pub fn startup(&self, conn: &Connection) {
        #[cfg(feature = "synthetic-pilot")]
        {
            let _ = supply::seed_catalog(conn);
            supply::place_retained_fixture(self.anchor.dir_path());
        }
        // the jq row only: no folder is created and no file is placed (the person puts the retained file there, in B3, by hand)
        #[cfg(feature = "jq-pilot")]
        {
            let _ = jq_pilot::seed_catalog(conn);
        }
        let _ = self.recover(conn);
    }

    pub(crate) fn with_sources(data_dir: PathBuf, sources: Sources, clock: Clock) -> InstallService {
        InstallService {
            anchor: AppDataAnchor::from_resolved_data_dir(data_dir),
            sources,
            book: ConsentBook::new(),
            clock,
            busy: Mutex::new(HashSet::new()),
            last: Mutex::new(HashMap::new()),
            policy: Mutex::new(Self::default_policy()),
            #[cfg(test)]
            fault: None,
            #[cfg(test)]
            mcp_status_target: None,
        }
    }

    #[cfg(test)]
    pub fn sources(&self) -> &Sources {
        &self.sources
    }

    fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    /// T8: the built-in starting policy is D1 Standard. It is NOT a recorded choice of the person: no onboarding dialog, no stored record and
    /// no D0 or D2 selection exist yet (see `docs/mcp60/T8_ISOLATION_AND_DEFERRED.md`). `Origin::LocalHuman` appears here ONLY because the
    /// engine demands an origin to start from `Missing`; the flow never creates a D0 grant and never changes a mode. A failure here is fail-closed.
    fn default_policy() -> crate::confirmation_policy::Record {
        use crate::confirmation_policy::{onboard, Mode, Origin, Record};
        onboard(&Record::Missing, Origin::LocalHuman, Mode::D1Standard).unwrap_or(Record::Corrupt)
    }

    /// T8: the policy decides before anything else is done for a confirmed offer.
    ///
    /// ISOLATION (round 3, owner-approved correction of a misleading classification). The two facts passed to the engine are named constants
    /// ([`GATE_PER_OPERATION_ACKNOWLEDGED`], [`GATE_REAL_OPERATION`]) and are NOT attestations:
    /// * `GATE_PER_OPERATION_ACKNOWLEDGED` means only that the person's explicit acknowledgement of THIS one offer reached this process through
    ///   the confirm command. It is NOT a native OS confirmation and has no provenance (a same-user process could call the same command).
    ///   Native confirmation provenance is deferred work. This gate therefore never grants anything the flow did not already allow.
    /// * `GATE_REAL_OPERATION` is `false` because every real operation is closed elsewhere (`production_adapter_not_enabled`); this gate
    ///   handles the synthetic flow only. It is not a license to run a real operation, and the closure below does not depend on it.
    ///
    /// The platform user verification does not exist yet, so D2 denies. No D0 grant can exist: the flow has no code that creates one.
    fn policy_gate(&self, b: &Binding) -> Result<(), &'static str> {
        use crate::confirmation_policy::{decide, Confirmation, Decision, Op, Request};
        let op = match b.action {
            Action::Install | Action::Update => Op::Install,
            Action::Uninstall => Op::Remove,
        };
        let Ok(mut rec) = self.policy.lock() else { return Err("confirmation_policy_denied") };
        let request = Request {
            catalog_id: &b.tool_id,
            operation: op,
            now: self.now().timestamp(),
            real_operation: GATE_REAL_OPERATION,
            confirmation: Confirmation { per_operation_native: GATE_PER_OPERATION_ACKNOWLEDGED, platform_user_verification: false },
        };
        let outcome = decide(&rec, &request);
        *rec = outcome.next;
        match outcome.decision {
            Decision::Allow(_) => Ok(()),
            Decision::Deny(_) => Err("confirmation_policy_denied"),
        }
    }

    #[cfg(test)]
    pub(crate) fn set_policy_for_test(&self, rec: crate::confirmation_policy::Record) {
        *self.policy.lock().unwrap() = rec;
    }

    // ---- identity and the manager's folder ----------------------------------------------------------------------------

    /// A random identifier of THIS installation of the manager, made once and kept in its own database. Not a hardware identifier.
    fn computer_id(conn: &Connection) -> AppResult<String> {
        if let Some(id) = settings::get_internal(conn, "_computer_id")? {
            return Ok(id);
        }
        let id = format!("computer-{}", uuid::Uuid::new_v4().simple());
        settings::set_internal(conn, "_computer_id", &id)?;
        Ok(id)
    }

    fn root_row(conn: &Connection, computer: &str) -> AppResult<Option<String>> {
        Ok(conn
            .query_row("SELECT state FROM managed_roots WHERE computer_id = ?1 AND state IN ('creating', 'active')", [computer], |r| {
                r.get(0)
            })
            .optional()?)
    }

    fn open_root(&self, conn: &Connection, computer: &str) -> Result<ManagedRoot, RootError> {
        ManagedRoot::open(&self.anchor, conn, computer)
    }

    /// Opens the manager's folder, creating it on the first use.
    fn open_or_establish(&self, conn: &Connection, computer: &str) -> Result<ManagedRoot, RootError> {
        match Self::root_row(conn, computer).map_err(|_| RootError::Db)? {
            None => ManagedRoot::establish(&self.anchor, conn, computer, &self.now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
            Some(_) => self.open_root(conn, computer),
        }
    }

    #[cfg(any(test, feature = "synthetic-pilot", feature = "jq-pilot"))]
    fn adapter<'a>(
        &'a self,
        root: &'a ManagedRoot,
        refs: &'a ReferenceSet,
        platform: &'a str,
        clock: &'a (dyn Fn() -> DateTime<Utc> + Sync),
    ) -> Result<Adapter<'a>, &'static str> {
        #[cfg(test)]
        let fault: Option<crate::lifecycle::FaultFn<'a>> = self.fault.as_deref().map(|f| f as crate::lifecycle::FaultFn<'a>);
        #[cfg(not(test))]
        let fault: Option<crate::lifecycle::FaultFn<'a>> = None;
        Ok(Adapter::mvp_synthetic(root, refs, platform, clock, fault).with_pilot_gate(&self.sources.pilot_gate))
    }

    /// A release build contains no acting adapter at all: there is nothing to construct.
    #[cfg(not(any(test, feature = "synthetic-pilot", feature = "jq-pilot")))]
    fn adapter<'a>(
        &'a self,
        _: &'a ManagedRoot,
        _: &'a ReferenceSet,
        _: &'a str,
        _: &'a (dyn Fn() -> DateTime<Utc> + Sync),
    ) -> Result<Adapter<'a>, &'static str> {
        Err("production_adapter_not_enabled")
    }

    // ---- resolving what a tool is ------------------------------------------------------------------------------------

    fn resolve(&self, conn: &Connection, entry_id: &str) -> AppResult<Result<Resolved, Unavailable>> {
        let entry = catalog::get_entry(conn, entry_id)?;
        let host = HostFacts::detect();
        if !plan::PLATFORMS.contains(&host.platform.as_str()) {
            return Ok(Err(Unavailable::Verification(vec![reason("host_not_supported")])));
        }
        let refs = self.sources.references(conn)?;
        let candidates = self.sources.registry.find(&entry.entry_id, &host.platform, SURFACE, SCOPE);
        let candidate = match candidates.as_slice() {
            [] => return Ok(Err(Unavailable::Verification(vec![reason("no_reviewed_recipe")]))),
            [one] => *one,
            _ => return Ok(Err(Unavailable::Verification(vec![reason("ambiguous_recipes")]))),
        };
        let valid = match recipe::validate_with(candidate, &refs, &self.sources.evidence) {
            Ok(v) => v,
            Err(problems) => {
                let reasons: Vec<Reason> = problems.iter().map(|p| reason(p)).collect();
                return Ok(Err(if problems.iter().all(|p| *p == "license_not_accepted") {
                    Unavailable::License(reasons)
                } else {
                    Unavailable::Verification(reasons)
                }));
            }
        };
        let request = PlanRequest {
            entry_id: entry.entry_id.clone(),
            platform_target: host.platform.clone(),
            agent_surface: SURFACE.to_string(),
            scope: SCOPE.to_string(),
            method_id: None,
            project_alias: None,
        };
        let observations = store::latest_observations_with(conn, &refs)?;
        let plan = plan::build_plan_with_evidence(&entry, &request, &host, &observations, &[candidate], &refs, &self.sources.evidence)?;
        // a REAL recipe is applicable only in a build that was explicitly enabled for exactly this recipe (the list is empty in a release build)
        if !valid.recipe().synthetic && !self.sources.pilot_gate.iter().any(|g| g.allows(&valid)) {
            return Ok(Err(Unavailable::Verification(vec![reason("recipe_not_enabled")])));
        }
        // the one-time rule (Phase 3D-5): when the build carries one, every real recipe must be exactly the one it covers, and it must be ARMED for
        // THIS data directory. Decided here, before the preview, so nothing of the retained file is read while the pilot is inactive.
        if let (Some(ot), false) = (&self.sources.one_time, valid.recipe().synthetic) {
            if !ot.covers(&valid) {
                return Ok(Err(Unavailable::Verification(vec![reason("pilot_allowance_not_for_this_recipe")])));
            }
            match ot.armed_data_dir_sha256.as_deref() {
                None => return Ok(Err(Unavailable::Verification(vec![reason("pilot_not_armed")]))),
                Some(d) if d != self.dir_digest() => return Ok(Err(Unavailable::Verification(vec![reason("pilot_wrong_data_directory")]))),
                Some(_) => {}
            }
        }
        // a local-use licence covers one exact notice text: the application must hold that very text (Phase 3D-3)
        {
            let r = valid.recipe();
            if r.license.state == "accepted_local_use" {
                let covered = self.sources.evidence.local_use_license(&r.license.evidence_id).is_some_and(|l| {
                    self.sources.notices_for(&r.tool_id, &r.version).is_some_and(|n| sha256_hex(&n.text) == l.notice_bundle_sha256)
                });
                if !covered {
                    return Ok(Err(Unavailable::License(vec![reason("notices_missing_or_changed")])));
                }
            }
        }
        let others: Vec<Reason> = plan
            .eligibility
            .blockers
            .iter()
            .filter(|b| b.code != "user_approval_missing")
            .map(|b| Reason { code: b.code.clone(), text: if b.text.is_empty() { reason_text(&b.code) } else { b.text.clone() } })
            .collect();
        if plan.recipe.state != "validated" || !others.is_empty() {
            let mut reasons = others;
            if reasons.is_empty() {
                reasons = plan.recipe.problems.iter().map(|p| reason(p)).collect();
            }
            return Ok(Err(Unavailable::Verification(reasons)));
        }
        Ok(Ok(Resolved { entry, valid, refs, plan, platform: host.platform }))
    }

    /// The digest of THIS data directory, the value a pilot is armed for (Phase 3D-5).
    fn dir_digest(&self) -> String {
        pilot_allowance::data_dir_digest(self.anchor.dir_path())
    }

    fn rfc_now(&self) -> String {
        self.now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    }

    /// The one-installation allowance of a recipe the supply covers (None: this recipe has no one-time rule).
    fn allowance_of(&self, conn: &Connection, r: &Resolved, computer: &str, receipts: Option<&[Receipt]>) -> Option<AllowanceStatus> {
        let pilot = self.sources.one_time.as_ref().filter(|p| p.covers(&r.valid))?;
        Some(pilot_allowance::evaluate(conn, pilot, computer, &self.dir_digest(), receipts))
    }

    fn probe(&self, conn: &Connection, r: &Resolved) -> AppResult<Probe> {
        let computer = Self::computer_id(conn)?;
        let attention_only =
            |attention: Option<String>, root_exists: bool| Probe { root_exists, inspection: None, attention, allowance: None };
        match Self::root_row(conn, &computer)? {
            None => {
                return Ok(Probe {
                    root_exists: false,
                    inspection: Some(Inspection::NotInstalled { removed: false }),
                    attention: None,
                    allowance: self.allowance_of(conn, r, &computer, Some(&[])),
                })
            }
            Some(state) if state != "active" => return Ok(attention_only(Some("root_creation_unfinished".to_string()), true)),
            Some(_) => {}
        }
        let root = match self.open_root(conn, &computer) {
            Ok(root) => root,
            Err(e) => return Ok(attention_only(Some(e.code().to_string()), true)),
        };
        let rec = r.valid.recipe();
        let clock = &*self.clock;
        let adapter = match self.adapter(&root, &r.refs, &r.platform, clock) {
            Ok(a) => a,
            Err(code) => return Ok(attention_only(Some(code.to_string()), true)),
        };
        match adapter.inspect(&rec.tool_id, &rec.version, rec.artifact.size_bytes) {
            Ok(i) => {
                let history = adapter.history(&rec.tool_id);
                // a committed operation whose audit outcome is missing keeps the tool in "needs attention" until it is reconciled
                let attention = if matches!(i, Inspection::Busy { .. }) {
                    None
                } else {
                    match &history {
                        Ok(h) => match Self::audit_gap(conn, h) {
                            Ok(gap) if gap.is_empty() => None,
                            Ok(_) => Some("audit_outcome_missing".to_string()),
                            Err(()) => Some("audit_unavailable".to_string()),
                        },
                        Err(_) => None,
                    }
                };
                let allowance = self.allowance_of(conn, r, &computer, history.as_ref().ok().map(|h| h.as_slice()));
                Ok(Probe { root_exists: true, inspection: Some(i), attention, allowance })
            }
            Err(TxnError::Refused(code)) => Ok(attention_only(Some(code.to_string()), true)),
            Err(_) => Ok(attention_only(Some("unfinished_transaction".to_string()), true)),
        }
    }

    /// Why the one-time rule blocks `action` (None: it does not). `busy_here`: this very process is applying the operation right now.
    fn allowance_block(probe: &Probe, action: Action, busy_here: bool) -> Option<&'static str> {
        match (&probe.allowance, action) {
            (None | Some(AllowanceStatus::Open { .. }), _) => None,
            (Some(AllowanceStatus::Consumed), Action::Install) => Some("pilot_allowance_consumed"),
            (Some(AllowanceStatus::Consumed), _) => None,
            (Some(AllowanceStatus::Reserved { .. }), _) if busy_here => None,
            (Some(AllowanceStatus::Reserved { .. }), _) => Some("pilot_allowance_unresolved"),
            (Some(AllowanceStatus::Invalid(code)), _) => Some(code),
            (Some(AllowanceStatus::NotArmed), _) => Some("pilot_not_armed"),
            (Some(AllowanceStatus::WrongDirectory), _) => Some("pilot_wrong_data_directory"),
        }
    }

    /// Committed operations (install, removal) that have NO `passed` outcome row in the audit trail, matched by the approval reference the receipt
    /// carries. `Err` = the audit trail itself cannot be read.
    fn audit_gap(conn: &Connection, receipts: &[Receipt]) -> Result<Vec<Receipt>, ()> {
        let mut gap = Vec::new();
        for r in receipts {
            let kind = match r.action {
                Action::Install => "install",
                Action::Uninstall => "uninstall",
                Action::Update => continue,
            };
            let n: i64 = conn
                .query_row(
                    "SELECT count(*) FROM audit_events WHERE json_extract(record_json, '$.eventType') = ?1
                       AND json_extract(record_json, '$.outcome') = 'passed' AND json_extract(record_json, '$.approvalReference') = ?2",
                    rusqlite::params![kind, r.approval_id],
                    |row| row.get(0),
                )
                .map_err(|_| ())?;
            if n == 0 {
                gap.push(r.clone());
            }
        }
        Ok(gap)
    }

    /// RT-09: `(approval reference, tool)` of every recorded confirmation that has no `install`/`uninstall` row with the same approval
    /// reference. `Err` = the audit trail itself cannot be read.
    fn approvals_without_outcome(conn: &Connection) -> Result<Vec<(String, String)>, ()> {
        let mut stmt = conn
            .prepare(
                "SELECT json_extract(a.record_json, '$.approvalReference'), json_extract(a.record_json, '$.toolId') FROM audit_events a
                  WHERE json_extract(a.record_json, '$.eventType') = 'approve' AND json_extract(a.record_json, '$.outcome') = 'passed'
                    AND json_extract(a.record_json, '$.checkId') IN ('install-confirmation', 'install-confirmation-mcp-proposal')
                    AND json_extract(a.record_json, '$.approvalReference') IS NOT NULL
                    AND NOT EXISTS (SELECT 1 FROM audit_events o
                          WHERE json_extract(o.record_json, '$.eventType') IN ('install', 'uninstall')
                            AND json_extract(o.record_json, '$.approvalReference') = json_extract(a.record_json, '$.approvalReference'))
                  ORDER BY a.rowid",
            )
            .map_err(|_| ())?;
        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?.unwrap_or_default())))
            .map_err(|_| ())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|_| ())
    }

    /// RT-09: reports each confirmation without an outcome row. One with a committed receipt is left to the receipt-based reconciliation;
    /// `with_receipt == None` means the receipts could not be read, so every one is reported. A tool that this process is working on now
    /// is skipped (its outcome row is not written yet).
    fn note_approvals_without_outcome(
        &self,
        pending: &Result<Vec<(String, String)>, ()>,
        with_receipt: Option<&HashSet<String>>,
        s: &mut RecoverySummary,
    ) {
        match pending {
            Err(()) => s.notes.push(reason_text("audit_unavailable")),
            Ok(list) => {
                for (approval, tool) in list {
                    if with_receipt.is_some_and(|set| set.contains(approval)) || self.is_busy_here(tool) {
                        continue;
                    }
                    s.approvals_without_outcome += 1;
                    s.notes.push(format!(
                        "{tool}: bir onay kayıtlı, ancak sonucu kaydedilmemiş. İşlemin yapılıp yapılmadığı denetim kaydından bilinemez; yeni kayıt uydurulmadı."
                    ));
                }
            }
        }
    }

    fn is_busy_here(&self, tool: &str) -> bool {
        self.busy.lock().map(|s| s.contains(tool)).unwrap_or(false)
    }

    fn state_of(&self, conn: &Connection, entry_id: &str) -> AppResult<ToolState> {
        let blank = |status: Status, reasons: Vec<Reason>| ToolState {
            entry_id: entry_id.to_string(),
            status,
            reasons,
            version: None,
            installed_version: None,
            pending_action: None,
            offer_expires_at: None,
            synthetic: false,
            can_install: false,
            can_remove: false,
        };
        let r = match self.resolve(conn, entry_id)? {
            Err(Unavailable::Verification(reasons)) => return Ok(blank(Status::VerificationIncomplete, reasons)),
            Err(Unavailable::License(reasons)) => return Ok(blank(Status::LicenseReviewRequired, reasons)),
            Ok(r) => r,
        };
        let rec = r.valid.recipe();
        let mut st = blank(Status::Available, vec![]);
        st.version = Some(rec.version.clone());
        st.synthetic = rec.synthetic;
        let probe = self.probe(conn, &r)?;
        if let Some(code) = &probe.attention {
            st.status = Status::FailedNeedsAttention;
            st.reasons = vec![reason(code)];
            if let Some(Inspection::Installed { version, .. }) = &probe.inspection {
                st.installed_version = Some(version.clone());
            }
            return Ok(st);
        }
        // the one-time rule (Phase 3D-5): an unresolved or untrustworthy allowance is "needs attention", never a silent reset
        if let Some(code) = Self::allowance_block(&probe, Action::Uninstall, self.is_busy_here(&rec.tool_id)) {
            st.status = Status::FailedNeedsAttention;
            st.reasons = vec![reason(code)];
            if let Some(Inspection::Installed { version, .. }) = &probe.inspection {
                st.installed_version = Some(version.clone());
            }
            return Ok(st);
        }
        match probe.inspection {
            Some(Inspection::Busy { .. }) => {
                if self.is_busy_here(&rec.tool_id) {
                    st.status = Status::Installing;
                } else {
                    st.status = Status::FailedNeedsAttention;
                    st.reasons = vec![reason("unfinished_transaction")];
                }
            }
            Some(Inspection::Attention { code }) => {
                st.status = Status::FailedNeedsAttention;
                st.reasons = vec![reason(code)];
            }
            Some(Inspection::Installed { version, .. }) => {
                st.status = Status::InstalledVerified;
                st.installed_version = Some(version);
                st.can_remove = true;
            }
            Some(Inspection::NotInstalled { removed }) => {
                st.status = if removed { Status::Removed } else { Status::Available };
                st.can_install = true;
                // the ONE installation was spent: a removal (or a vanished file) never reopens it
                if matches!(probe.allowance, Some(AllowanceStatus::Consumed)) {
                    st.can_install = false;
                    st.reasons = vec![reason("pilot_allowance_consumed")];
                    if !removed {
                        st.status = Status::FailedNeedsAttention;
                    }
                }
            }
            None => {
                st.status = Status::FailedNeedsAttention;
                st.reasons = vec![reason("unfinished_transaction")];
            }
        }
        if matches!(st.status, Status::Available | Status::Removed | Status::InstalledVerified) {
            if let Some((action, until)) = self.book.live_for(&rec.tool_id, self.now()) {
                st.pending_action = Some(action);
                st.offer_expires_at = Some(until.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
                st.status = Status::ReadyForApproval;
            }
        }
        Ok(st)
    }

    /// The state of every live catalog entry.
    pub fn list_states(&self, conn: &Connection) -> AppResult<Vec<ToolState>> {
        catalog::list_catalog(conn)?.into_iter().filter(|e| e.removed_at.is_none()).map(|e| self.state_of(conn, &e.entry_id)).collect()
    }

    #[cfg(test)]
    pub fn state(&self, conn: &Connection, entry_id: &str) -> AppResult<ToolState> {
        self.state_of(conn, entry_id)
    }

    // ---- the preview ---------------------------------------------------------------------------------------------------

    fn effects(action: Action, tool: &str, version: &str, root_exists: bool) -> Vec<Effect> {
        let e = |place: String, change: &str, remains: bool, text: &str| Effect {
            place,
            change: change.to_string(),
            remains,
            text: text.to_string(),
        };
        let mut out = Vec::new();
        if !root_exists {
            out.push(e(
                "(yöneticinin kendi klasörü, uygulama veri klasörünün içinde)".to_string(),
                "create",
                true,
                "İlk kullanımda yöneticinin kendi klasörü ve sabit alt klasörleri oluşturulur; yalnızca bu hesap erişebilir.",
            ));
        }
        out.push(e(format!("locks/{tool}.lock"), "create", false, "İşlem süresince başka bir işlemi engelleyen kilit; bitince silinir."));
        out.push(e(
            "journal/<işlem-kimliği>.json".to_string(),
            "create",
            true,
            "İşlem günlüğü: her adım yapılmadan önce yazılır; çökme sonrası kurtarma buna dayanır.",
        ));
        out.push(e(
            "journal/<işlem-kimliği>.*.tmp".to_string(),
            "create",
            false,
            "Günlüğün her güncellemesi önce geçici bir dosyaya yazılır ve tek adımda yerine konur.",
        ));
        out.push(e(
            "snapshots/<işlem-kimliği>/".to_string(),
            "create",
            false,
            "Geri alma için geçici anlık görüntü klasörü; işlem bitince silinir.",
        ));
        match action {
            Action::Install | Action::Update => {
                out.push(e("staging/<işlem-kimliği>/".to_string(), "create", false, "Dosyanın özel hazırlık kopyası (önce .part adıyla yazılır); doğrulanır ve sürüm klasörüne taşınır; klasör sonunda silinir."));
                out.push(e(
                    format!("versions/{tool}/{version}/artifact.bin"),
                    "create",
                    true,
                    "Kurulan dosyanın kendisi: bu klasörde başka hiçbir dosya olmaz.",
                ));
                out.push(e(
                    format!("state/{tool}.json.new"),
                    "create",
                    false,
                    "Etkin sürüm işaretinin geçici hazırlık dosyası; tek adımda asıl adına taşınır.",
                ));
                out.push(e(
                    format!("state/{tool}.json"),
                    "create",
                    true,
                    "Hangi sürümün etkin olduğunu gösteren küçük işaret dosyası (tek adımda değiştirilir).",
                ));
                out.push(e(
                    "receipts/<işlem-kimliği>.json".to_string(),
                    "create",
                    true,
                    "Kurulum makbuzu: ne zaman, hangi sürüm, hangi özet.",
                ));
            }
            Action::Uninstall => {
                out.push(e(format!("state/{tool}.json"), "remove", false, "Etkin sürüm işareti kaldırılır."));
                out.push(e(
                    format!("versions/{tool}/{version}/"),
                    "remove",
                    false,
                    "Yöneticinin kurduğu sürüm klasörü ve içindeki dosya kaldırılır.",
                ));
                out.push(e("receipts/<işlem-kimliği>.json".to_string(), "create", true, "Kaldırma makbuzu."));
            }
        }
        out.push(e(format!("data/{tool}/"), "read", true, "Aracın kendi kullanıcı verisi: bu işlemde okunmaz, değiştirilmez, silinmez."));
        out
    }

    fn not_done() -> Vec<String> {
        [
            "Hiçbir program çalıştırılmaz; kurulan dosya da çalıştırılmaz.",
            "Ağa bağlanılmaz, hiçbir şey indirilmez.",
            "PATH (program arama yolu) değiştirilmez.",
            "Hiçbir ajanın ayar dosyası değiştirilmez.",
            "Yönetici yetkisi istenmez; tüm bilgisayara kurulum yapılmaz.",
            "Yöneticinin kendi klasörü dışında hiçbir dosya oluşturulmaz, değiştirilmez veya silinmez.",
            "Aracın kendi kullanıcı verisine dokunulmaz.",
            "Windows güvenlik ayarları (Akıllı Uygulama Denetimi, Defender) değiştirilmez.",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    fn license_scope_text(state: &str) -> String {
        match state {
            "accepted_local_use" => concat!(
                "Lisans YALNIZCA bu bilgisayardaki tek, yerel, yeniden dağıtımsız kullanım için kabul edildi (LICENSE_PASS_LOCAL_USE). ",
                "Yeniden dağıtım, paketleme veya barındırma izni DEĞİLDİR; çözülmemiş noktalar aşağıdaki bildirimlerde listelenir."
            )
            .to_string(),
            "accepted" => "Lisans, yazılı bir incelemeyle kabul edildi.".to_string(),
            _ => "Lisans kabul edilmedi.".to_string(),
        }
    }

    fn installed_as_text(file_name: &str) -> String {
        format!(
            "Dosya yöneticinin kendi klasöründe sabit adıyla (artifact.bin) SAKLANIR; \"{file_name}\" adıyla bir komut olmaz, PATH'te yer almaz, \
             çalıştırılabilir bir kısayol oluşturulmaz ve hiçbir zaman çalıştırılmaz. Bu pilot yalnızca kopyalama (kurulum) ve kaldırma yapar."
        )
    }

    fn consent_statement(action: Action) -> String {
        let what = match action {
            Action::Install => "kurulumu",
            Action::Uninstall => "kaldırmayı",
            Action::Update => "güncellemeyi",
        };
        format!(
            "\"Onaylıyorum\" düğmesi, yukarıda gösterilen tam {what} bu uygulamaya yaptırır. Bu uygulama içi bir onaydır: \
             parmak izi, PIN veya donanım anahtarı gibi bir kimlik kanıtı DEĞİLDİR ve aynı Windows hesabında çalışan başka bir \
             programın bu pencereyi kullanmasına karşı koruma sağlamaz. Onay tek kullanımlıktır ve kısa süre sonra geçersiz olur."
        )
    }

    fn assemble(&self, conn: &Connection, r: &Resolved, action: Action, probe: &Probe) -> AppResult<PreviewContent> {
        let rec = r.valid.recipe();
        let (arch, _) = match r.platform.as_str() {
            "windows-x64" => ("x64", "Windows"),
            _ => ("arm64", "macOS"),
        };
        let notice = self.sources.notices_for(&rec.tool_id, &rec.version);
        let installed_version = match &probe.inspection {
            Some(Inspection::Installed { version, .. }) => Some(version.clone()),
            _ => None,
        };
        let effects = Self::effects(action, &rec.tool_id, &rec.version, probe.root_exists);
        let designed = rec.rollback.state == "designed";
        let rollback = RollbackView {
            reliability: rec.rollback.state.clone(),
            undoes: rec.rollback.undoes.clone(),
            does_not_undo: rec.rollback.does_not_undo.clone(),
            text: format!(
                "Geri alma sözleşmesi {}. Bir adım başarısız olursa yalnızca bu işlemin oluşturduğu dosyalar, kayıtla eşleşiyorlarsa geri alınır; \
                 eşleşmeyen veya yabancı dosyalara dokunulmaz ve bu açıkça bildirilir.",
                if designed { "yalnızca TASARLANMIŞ" } else { "yalnızca SENTETİK denemelerle sınandı" }
            ),
        };
        let (artifact_origin, origin_text) = match rec.artifact.origin.as_deref() {
            Some(crate::recipe::ORIGIN_LOCAL_RETAINED_FILE) => (
                "local_retained_file",
                "Dosya, bu bilgisayarda daha önce edinilip doğrulanmış YEREL bir dosyadan okunur (uygulamanın sabit giriş klasöründeki tek dosya; yalnızca okunur, değiştirilmez). Hiçbir şey indirilmez; ağ kullanılmaz. Okunan baytların boyutu, biçimi ve SHA-256 özeti yüklemeden hemen önce yeniden doğrulanır.",
            ),
            None if rec.synthetic => (
                "synthetic_in_memory",
                "Dosya, uygulamanın içindeki SENTETİK deneme verisinden alınır; hiçbir şey indirilmez, gerçek bir kaynak yoktur.",
            ),
            _ => ("undeclared", "Dosyanın nereden alınacağı tarifte belirtilmemiş; bu önizleme onaylanamaz."),
        };
        let mut content = PreviewContent {
            action,
            entry_id: r.entry.entry_id.clone(),
            display_name: r.entry.display_name.clone(),
            version: rec.version.clone(),
            platform_target: r.platform.clone(),
            architecture: arch.to_string(),
            source: SourceView {
                repository: rec.source.repository.clone(),
                immutable_commit: rec.source.immutable_commit.clone(),
                source_attested: rec.source.source_attested,
            },
            artifact: ArtifactView {
                file_name: rec.artifact.file_name.clone(),
                size_bytes: rec.artifact.size_bytes,
                sha256: rec.artifact.sha256.clone(),
                format: rec.artifact.format.clone(),
                digest_scope: "exact_file".to_string(),
            },
            artifact_origin: artifact_origin.to_string(),
            origin_text: origin_text.to_string(),
            authentication: "authenticated_reference".to_string(),
            license_state: rec.license.state.clone(),
            license_spdx: rec.license.spdx_id.clone(),
            license_scope_text: Self::license_scope_text(&rec.license.state),
            installed_as_text: Self::installed_as_text(&rec.artifact.file_name),
            notices: notice.map(|n| NoticeView {
                title: n.title.clone(),
                sha256: n.digest(),
                components: n.components.clone(),
                unresolved: n.unresolved.clone(),
            }),
            effects,
            not_done: Self::not_done(),
            network_used: !rec.network.is_empty(),
            rollback,
            synthetic: rec.synthetic,
            installed_version,
            manager_folder_exists: probe.root_exists,
            plan_id: r.plan.plan_id.clone(),
            recipe_id: rec.recipe_id.clone(),
            recipe_digest: r.valid.digest().to_string(),
            effects_digest: r.valid.permissions_digest(),
            consent_statement: Self::consent_statement(action),
            mcp_proposal_digest: None,
        };
        // the connection is only needed for the computer identity, which is part of what is bound
        let _ = conn;
        content.consent_statement = Self::consent_statement(action);
        Ok(content)
    }

    fn preview_digest(content: &PreviewContent) -> String {
        sha256_hex(&canonical_json(&serde_json::to_value(content).unwrap_or(serde_json::Value::Null)))
    }

    /// RT-09: sets `audit_recorded` to what really happened to the answer's own audit row, and says it in plain words when the row
    /// could not be written (the answer itself stands).
    fn with_row(mut r: InstallResult, recorded: bool) -> InstallResult {
        r.audit_recorded = recorded;
        if !recorded {
            r.message.push_str(" Bu cevabın denetim kaydı YAZILAMADI.");
        }
        r
    }

    /// A refusal. RT-09: it claims NO audit row (`audit_recorded: false`); a caller that writes the row says so through [`Self::with_row`].
    fn refuse(code: &str, action: Option<Action>, entry: Option<&str>) -> InstallResult {
        InstallResult {
            outcome: "refused".to_string(),
            audit_recorded: false,
            action,
            entry_id: entry.map(str::to_string),
            version: None,
            code: Some(code.to_string()),
            message: refusal_text(code),
            receipt: None,
            rollback: None,
            state: None,
            mcp_status: None,
        }
    }

    /// Writes one audit row and SAYS whether it was written. Nothing in the workflow ignores the answer: a mandatory row that cannot be written
    /// stops the operation, and a missing outcome row is reported (`needs_attention`) and later reconciled from manager-owned evidence.
    #[must_use = "an audit row that was not written must be handled"]
    fn audit(conn: &Connection, event: NewEvent) -> bool {
        audit::append(conn, &event).is_ok()
    }

    /// Opens an installation (or removal) preview and the offer its confirmation is bound to. It changes nothing.
    /// [`Self::prepare_with_proposal`] without a proposal (the tests' entry point; the command always goes through the other one).
    #[cfg(test)]
    pub fn prepare(&self, conn: &Connection, req: &PrepareRequest) -> AppResult<InstallPreview> {
        self.prepare_with_proposal(conn, req, None)
    }

    /// [`Self::prepare`], optionally bound to a carried MCP proposal digest (MVP C bridge). A digest that is not the desktop's own
    /// recomputation for the resolved entry, action, catalog data and platform refuses the preview; a matching one becomes part of the
    /// preview content and of the consent binding.
    pub fn prepare_with_proposal(&self, conn: &Connection, req: &PrepareRequest, mcp: Option<&str>) -> AppResult<InstallPreview> {
        if !matches!(req.action, Action::Install | Action::Uninstall) {
            return Err(AppError::new("INSTALL_ACTION_UNSUPPORTED", "Bu sürümde yalnızca kurulum ve kaldırma desteklenir."));
        }
        let r = match self.resolve(conn, &req.entry_id)? {
            Ok(r) => r,
            Err(Unavailable::Verification(reasons) | Unavailable::License(reasons)) => {
                let first = reasons.first().map(|r| r.code.clone()).unwrap_or_else(|| "not_available".to_string());
                return Err(AppError::new("INSTALL_NOT_AVAILABLE", format!("{} ({first})", refusal_text("not_available"))));
            }
        };
        if let Some(d) = mcp {
            crate::mcp_proposal::check(d, &r.entry.entry_id, &r.entry.kind, &r.platform, req.action)
                .map_err(|m| AppError::new("INSTALL_MCP_PROPOSAL_MISMATCH", refusal_text(m.code())))?;
        }
        let rec = r.valid.recipe();
        let probe = self.probe(conn, &r)?;
        if let Some(code) = &probe.attention {
            return Err(AppError::new("INSTALL_NEEDS_ATTENTION", format!("{} ({code})", refusal_text("needs_attention"))));
        }
        match (&probe.inspection, req.action) {
            (Some(Inspection::NotInstalled { .. }), Action::Install) => {}
            (Some(Inspection::Installed { .. }), Action::Uninstall) => {}
            (Some(Inspection::Installed { .. }), Action::Install) => {
                return Err(AppError::new("INSTALL_ALREADY_INSTALLED", refusal_text("already_installed")))
            }
            (Some(Inspection::NotInstalled { .. }), Action::Uninstall) => {
                return Err(AppError::new("INSTALL_NOT_INSTALLED", refusal_text("not_installed")))
            }
            _ => return Err(AppError::new("INSTALL_NEEDS_ATTENTION", refusal_text("needs_attention"))),
        }
        // the one-time rule (Phase 3D-5): decided BEFORE any byte of the retained file is read
        if let Some(code) = Self::allowance_block(&probe, req.action, self.is_busy_here(&rec.tool_id)) {
            return Err(if code == "pilot_allowance_consumed" {
                AppError::new("INSTALL_PILOT_ALLOWANCE_CONSUMED", refusal_text(code))
            } else {
                AppError::new("INSTALL_NEEDS_ATTENTION", format!("{} ({code})", refusal_text("needs_attention")))
            });
        }
        if req.action == Action::Install {
            // the file must be the exact file the recipe names AND the authenticated reference vouches for, before anything is offered
            let bytes = self
                .sources
                .artifacts
                .bytes(&rec.tool_id, &rec.version, &r.platform)
                .map_err(|c| AppError::new("INSTALL_ARTIFACT_UNAVAILABLE", refusal_text(c)))?;
            check_artifact_for(&r.refs, &r.platform, &r.valid, &bytes)
                .map_err(|e| AppError::new("INSTALL_ARTIFACT_REJECTED", refusal_text(txn_code(&e))))?;
        }
        let mut content = self.assemble(conn, &r, req.action, &probe)?;
        content.mcp_proposal_digest = mcp.map(str::to_string);
        let digest = Self::preview_digest(&content);
        let computer = Self::computer_id(conn)?;
        let ticket = self.book.open(
            Binding {
                action: req.action,
                tool_id: rec.tool_id.clone(),
                version: rec.version.clone(),
                platform_target: r.platform.clone(),
                computer_id: computer,
                recipe_digest: r.valid.digest().to_string(),
                artifact_sha256: rec.artifact.sha256.clone(),
                effects_digest: r.valid.permissions_digest(),
                plan_id: r.plan.plan_id.clone(),
                preview_digest: digest.clone(),
                // a removal names the version it removes (the adapter records it as the version being replaced)
                from_version: if req.action == Action::Uninstall { content.installed_version.clone() } else { None },
                mcp_proposal_digest: content.mcp_proposal_digest.clone(),
            },
            self.now(),
        );
        Ok(InstallPreview {
            offer_id: ticket.offer_id,
            created_at: ticket.created_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            expires_at: ticket.expires_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            preview_digest: digest,
            content,
        })
    }

    pub fn cancel(&self, conn: &Connection, req: &CancelRequest) -> AppResult<()> {
        match self.book.cancel(&req.offer_id, self.now()) {
            Ok(b) => {
                // withdrawing an offer changes nothing, so its audit row is informational: it is attempted and its failure does not turn a
                // harmless withdrawal into an error (every row that CONFIRMS or APPLIES something is mandatory or reported, see `confirm`)
                let _recorded = Self::audit(
                    conn,
                    NewEvent::plain("reject", "passed", "install-preview-cancelled", None, "human-review", "user")
                        .for_tool(&b.tool_id, EventContext { tool_version: Some(b.version.clone()), ..Default::default() }),
                );
                Ok(())
            }
            Err(e) => Err(AppError::new("INSTALL_OFFER_UNKNOWN", refusal_text(e.code()))),
        }
    }

    // ---- confirm and apply ---------------------------------------------------------------------------------------------

    fn with_conn<T>(db: &Mutex<Option<Connection>>, f: impl FnOnce(&Connection) -> T) -> Option<T> {
        let guard = db.lock().ok()?;
        guard.as_ref().map(f)
    }

    /// The explicit affirmative action. Returns what happened; a refusal is a normal answer (`outcome == "refused"`), never a partial one.
    pub fn confirm(&self, db: &Mutex<Option<Connection>>, req: &ConfirmRequest) -> InstallResult {
        // 1. the confirmation itself: single use, bound to the preview
        let grant = match self.book.confirm(&req.offer_id, &req.preview_digest, req.acknowledged, self.now()) {
            Ok(g) => g,
            Err(e) => {
                let code = e.code();
                let recorded = Self::with_conn(db, |c| {
                    Self::audit(
                        c,
                        NewEvent::plain("approve", "blocked", "install-confirmation", Some(leak(upper(code))), "human-review", "user"),
                    )
                })
                .unwrap_or(false);
                return Self::with_row(Self::refuse(code, None, None), recorded);
            }
        };
        let b = grant.binding().clone();
        // T8: the confirmation policy decides first. The offer is already used, so a denial needs a new preview.
        if let Err(code) = self.policy_gate(&b) {
            let recorded = Self::with_conn(db, |c| {
                Self::audit(
                    c,
                    NewEvent::plain("approve", "blocked", "install-confirmation", Some(leak(upper(code))), "human-review", "user"),
                )
            })
            .unwrap_or(false);
            return Self::with_row(Self::refuse(code, Some(b.action), Some(&b.tool_id)), recorded);
        }
        let result = self.confirm_granted(db, grant, &b);
        // RT-07: after the answer is final (and remembered), the MCP status record; it never changes the answer's outcome or audit flag
        self.report_to_mcp(&b, result)
    }

    /// Steps 2 to 4 of [`Self::confirm`], for a consumed grant.
    fn confirm_granted(&self, db: &Mutex<Option<Connection>>, grant: ConsentGrant, b: &Binding) -> InstallResult {
        let tool = b.tool_id.clone();
        // 2. one working request per tool in this process; a second one is refused before it touches anything
        let busy_refusal = || {
            // RT-09: the offer is already consumed; the refusal is on record when the database is available
            let recorded = Self::with_conn(db, |c| {
                Self::audit(c, NewEvent::plain("approve", "blocked", "install-confirmation", Some("BUSY"), "not-applicable", "adapter"))
            });
            match recorded {
                Some(recorded) => Self::with_row(Self::refuse("busy", Some(b.action), Some(&tool)), recorded),
                None => Self::refuse("busy", Some(b.action), Some(&tool)),
            }
        };
        let _busy = {
            let Ok(mut set) = self.busy.lock() else { return busy_refusal() };
            if !set.insert(tool.clone()) {
                drop(set);
                return busy_refusal();
            }
            BusyGuard { set: &self.busy, tool: tool.clone() }
        };
        // 3. freshness and the Phase 3A approval, with the database (the grant is consumed here whatever the answer)
        let prepared = Self::with_conn(db, |c| match self.verify_and_approve(c, grant, b) {
            Ok(p) => Ok(p),
            Err(code) => {
                let recorded = Self::audit(
                    c,
                    NewEvent::plain("approve", "blocked", "install-freshness", Some(leak(upper(code))), "not-applicable", "adapter"),
                );
                Err((code, recorded))
            }
        });
        let p = match prepared {
            Some(Ok(p)) => p,
            Some(Err((code, recorded))) => return Self::with_row(Self::refuse(code, Some(b.action), Some(&tool)), recorded),
            None => return Self::refuse("database_unavailable", Some(b.action), Some(&tool)),
        };
        // 4. apply (no database lock is held while the adapter works)
        let result = self.apply(db, p, b);
        self.remember(&result);
        result
    }

    /// RT-07: the MCP status record of an MCP-bound confirmation (no selector: the answer is returned unchanged).
    fn report_to_mcp(&self, b: &Binding, mut result: InstallResult) -> InstallResult {
        if b.mcp_proposal_digest.is_none() {
            return result;
        }
        let operation_id = uuid::Uuid::new_v4().simple().to_string();
        let write = match self.mcp_status_target() {
            None => crate::mcp_status::StatusWrite::NotWrittenInThisBuild,
            Some(target) => match crate::mcp_status::input_for(b, &result, &operation_id)
                .and_then(|input| crate::mcp_status::build(&input, self.now().timestamp()).ok())
            {
                Some(bytes) => crate::mcp_status::publish(Some(target), &bytes),
                None => crate::mcp_status::StatusWrite::NotWritten,
            },
        };
        result.mcp_status = Some(crate::mcp_status::McpStatusView { write, operation_id });
        result
    }

    /// Test builds only can name a target; every other build has none.
    fn mcp_status_target(&self) -> Option<&crate::mcp_status::Target> {
        #[cfg(test)]
        {
            self.mcp_status_target.as_ref()
        }
        #[cfg(not(test))]
        {
            None
        }
    }

    fn remember(&self, r: &InstallResult) {
        if let (Some(id), Ok(mut m)) = (&r.entry_id, self.last.lock()) {
            m.insert(id.clone(), r.clone());
        }
    }

    fn verify_and_approve(&self, conn: &Connection, grant: ConsentGrant, b: &Binding) -> Result<Prepared, &'static str> {
        let fail = |code: &'static str| Err(code);
        let r = match self.resolve(conn, &b.tool_id) {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => return fail("preview_stale"),
            Err(_) => return fail("database_unavailable"),
        };
        let computer = match Self::computer_id(conn) {
            Ok(c) => c,
            Err(_) => return fail("database_unavailable"),
        };
        let probe = match self.probe(conn, &r) {
            Ok(p) => p,
            Err(_) => return fail("database_unavailable"),
        };
        if probe.attention.is_some() || matches!(probe.inspection, Some(Inspection::Attention { .. } | Inspection::Busy { .. }) | None) {
            return fail("needs_attention");
        }
        // the one-time rule (Phase 3D-5), judged again from scratch at the moment of confirmation, before the file is read
        if let Some(code) = Self::allowance_block(&probe, b.action, false) {
            return fail(code);
        }
        let mut content = match self.assemble(conn, &r, b.action, &probe) {
            Ok(c) => c,
            Err(_) => return fail("preview_stale"),
        };
        // the carried MCP proposal (if any) is recomputed from scratch too: another entry, kind, platform or catalog data is refused
        if let Some(d) = &b.mcp_proposal_digest {
            if crate::mcp_proposal::check(d, &r.entry.entry_id, &r.entry.kind, &r.platform, b.action).is_err() {
                return fail("mcp_proposal_mismatch");
            }
        }
        content.mcp_proposal_digest = b.mcp_proposal_digest.clone();
        // freshness: what would be previewed NOW must be what was confirmed
        if Self::preview_digest(&content) != b.preview_digest
            || r.plan.plan_id != b.plan_id
            || r.valid.digest() != b.recipe_digest
            || computer != b.computer_id
            || b.from_version != if b.action == Action::Uninstall { content.installed_version.clone() } else { None }
        {
            return fail("preview_stale");
        }
        let rec = r.valid.recipe();
        let bytes = if b.action == Action::Install {
            let bytes = match self.sources.artifacts.bytes(&rec.tool_id, &rec.version, &r.platform) {
                Ok(b) => b,
                Err(c) => return fail(c),
            };
            if let Err(e) = check_artifact_for(&r.refs, &r.platform, &r.valid, &bytes) {
                return fail(txn_code(&e));
            }
            Some(bytes)
        } else {
            None
        };
        let now = self.now();
        let situation = Situation {
            plan: &r.plan,
            recipe: &r.valid,
            action: b.action,
            from_version: None,
            computer_id: &computer,
            host_platform: &r.platform,
            now,
            conn,
        };
        let actor: Actor = grant.actor();
        let confirmed = UserAction {
            confirmed_text: approval::expected_confirmation(b.action, &rec.tool_id, &rec.version, &rec.target.platform_target),
        };
        let policy = ApprovalPolicy::in_app_confirmation();
        let approved = approval::approve(&situation, None, actor, &confirmed, policy, GRANT_TTL_SECONDS);
        let verified = approved.and_then(|a| approval::verify_approval(&a, &situation, policy));
        let verified = match verified {
            Ok(v) => v,
            Err(e) => return Err(e.code()),
        };
        // MANDATORY: the affirmative confirmation is on record BEFORE the first filesystem change. If it cannot be written, nothing is applied
        // (the grant is spent: the person previews again once the audit trail works).
        // MVP C bridge: a confirmation bound to an MCP proposal is recorded under its own check id, with the proposal digest in the
        // (otherwise empty) evidence digest slot of this row, so the binding stays visible after the offer is gone. The closed Phase 0
        // audit schema is unchanged.
        let (check_id, evidence_digest) = match &b.mcp_proposal_digest {
            Some(d) => ("install-confirmation-mcp-proposal", Some(d.clone())),
            None => ("install-confirmation", None),
        };
        let recorded = Self::audit(
            conn,
            NewEvent::plain("approve", "passed", check_id, None, "human-review", "user").for_tool(
                &rec.tool_id,
                EventContext {
                    recipe_id: Some(rec.recipe_id.clone()),
                    tool_version: Some(rec.version.clone()),
                    approval_reference: Some(verified.approval().approval_id.clone()),
                    approved_recipe_digest: Some(r.valid.digest().to_string()),
                    artifact_digest: Some(rec.artifact.sha256.clone()),
                    evidence_digest,
                },
            ),
        );
        if !recorded {
            return Err("audit_unavailable");
        }
        Ok(Prepared { resolved: r, verified, bytes, grant, computer })
    }

    /// RT-09: an exit AFTER the approval row was committed and BEFORE the transaction ran. Writes the terminal `blocked` outcome row
    /// tied to that approval (when the database is available) and reports exactly whether it was written.
    fn refuse_after_approval(
        db: &Mutex<Option<Connection>>,
        code: &str,
        action: Action,
        rec: &recipe::Recipe,
        approval_id: &str,
    ) -> InstallResult {
        let event_type = if action == Action::Install { "install" } else { "uninstall" };
        let ctx = EventContext {
            recipe_id: Some(rec.recipe_id.clone()),
            tool_version: Some(rec.version.clone()),
            approval_reference: Some(approval_id.to_string()),
            approved_recipe_digest: None,
            artifact_digest: Some(rec.artifact.sha256.clone()),
            evidence_digest: None,
        };
        let recorded = Self::with_conn(db, |conn| {
            Self::audit(
                conn,
                NewEvent::plain(event_type, "blocked", "install-apply", Some(leak(upper(code))), "not-applicable", "adapter")
                    .for_tool(&rec.tool_id, ctx),
            )
        })
        .unwrap_or(false);
        let mut r = Self::with_row(Self::refuse(code, Some(action), Some(&rec.tool_id)), recorded);
        if !recorded {
            r.message
                .push_str(" Onay kaydı yazılmıştı; bu sonucun kaydı eksik. Kurtarma bunu 'sonucu kaydedilmemiş onay' olarak gösterir.");
        }
        r
    }

    fn apply(&self, db: &Mutex<Option<Connection>>, p: Prepared, b: &Binding) -> InstallResult {
        let Prepared { resolved: r, verified, bytes, grant, computer } = p;
        let rec = r.valid.recipe().clone();
        let action = b.action;
        let approved = verified.approval().approval_id.clone();
        // the manager's folder (created on the first installation)
        let opened = Self::with_conn(db, |conn| {
            if action == Action::Install {
                self.open_or_establish(conn, &computer)
            } else {
                self.open_root(conn, &computer)
            }
        });
        let root = match opened {
            Some(Ok(root)) => root,
            Some(Err(e)) => return Self::refuse_after_approval(db, e.code(), action, &rec, &approved),
            None => return Self::refuse_after_approval(db, "database_unavailable", action, &rec, &approved),
        };
        let clock = &*self.clock;
        let adapter = match self.adapter(&root, &r.refs, &r.platform, clock) {
            Ok(a) => a,
            Err(code) => return Self::refuse_after_approval(db, code, action, &rec, &approved),
        };
        // the one-time rule (Phase 3D-5): the ONE installation is reserved, durably and atomically, right before the transaction starts (after the
        // mandatory approval row, after the folder is open): exactly one caller can win, and anything that does not end in a verified result keeps it
        let one_time = if action == Action::Install { self.sources.one_time.as_ref().filter(|p| p.covers(&r.valid)) } else { None };
        let (dir_sha, now_text) = (self.dir_digest(), self.rfc_now());
        let mut reserved = false;
        if let Some(pilot) = one_time {
            let receipts = adapter.history(&rec.tool_id).ok();
            let won = Self::with_conn(db, |conn| {
                let sc = pilot_allowance::Scope { pilot, computer: &computer, dir_sha: &dir_sha, now: &now_text };
                matches!(pilot_allowance::evaluate(conn, pilot, &computer, &dir_sha, receipts.as_deref()), AllowanceStatus::Open { .. })
                    && pilot_allowance::reserve(conn, &sc, &verified.approval().approval_id).is_ok()
            });
            if won != Some(true) {
                return Self::refuse_after_approval(db, "pilot_allowance_unavailable", action, &rec, &approved);
            }
            reserved = true;
        }
        let authority = Authority { recipe: &r.valid, approval: &verified };
        let outcome = match action {
            Action::Install => adapter.install_with_consent(&authority, grant, bytes.as_deref().unwrap_or(&[])),
            Action::Uninstall => adapter.uninstall_with_consent(&authority, grant),
            Action::Update => return Self::refuse_after_approval(db, "not_available", action, &rec, &approved),
        };
        let notices = self.sources.notices_for(&rec.tool_id, &rec.version).map(|n| n.digest());
        let ctx = |approval: &str| EventContext {
            recipe_id: Some(rec.recipe_id.clone()),
            tool_version: Some(rec.version.clone()),
            approval_reference: Some(approval.to_string()),
            approved_recipe_digest: None,
            artifact_digest: Some(rec.artifact.sha256.clone()),
            evidence_digest: notices.clone(),
        };
        let event_type = if action == Action::Install { "install" } else { "uninstall" };
        let approval_id = verified.approval().approval_id.clone();
        let hint = match &outcome {
            Ok(o) if !o.already_applied => {
                SettleHint::Completed { txn: o.receipt.txn_id.clone(), digest: o.receipt.receipt_digest.clone() }
            }
            Err(TxnError::Failed { rollback, .. }) if matches!(rollback.status.as_str(), "restored" | "not_needed") => {
                SettleHint::MaybeClean
            }
            Err(TxnError::Refused(_)) => SettleHint::MaybeClean,
            _ => SettleHint::Keep,
        };
        let mut result = match outcome {
            Ok(o) => InstallResult {
                audit_recorded: true,
                outcome: if o.already_applied { "already_applied" } else { "completed" }.to_string(),
                action: Some(action),
                entry_id: Some(rec.tool_id.clone()),
                version: Some(rec.version.clone()),
                code: None,
                message: match (action, o.already_applied) {
                    (_, true) => "İstenen durum zaten geçerliydi; hiçbir şey değiştirilmedi.".to_string(),
                    (Action::Install, _) => "Kurulum tamamlandı ve doğrulandı. Hiçbir program çalıştırılmadı.".to_string(),
                    _ => "Kaldırma tamamlandı. Aracın kendi kullanıcı verisine dokunulmadı.".to_string(),
                },
                receipt: Some(receipt_view(&o.receipt)),
                rollback: None,
                state: None,
                mcp_status: None,
            },
            Err(TxnError::Failed { code, rollback }) => InstallResult {
                audit_recorded: true,
                outcome: "failed".to_string(),
                action: Some(action),
                entry_id: Some(rec.tool_id.clone()),
                version: Some(rec.version.clone()),
                code: Some(code.to_string()),
                message: format!(
                    "{} Geri alma durumu: {}.",
                    refusal_text(code),
                    match rollback.status.as_str() {
                        "restored" | "not_needed" => "önceki durum eksiksiz geri getirildi",
                        "partial" => "KISMEN geri alındı; bir kişinin bakması gerekiyor",
                        _ => "geri alma TAMAMLANAMADI; bir kişinin bakması gerekiyor",
                    }
                ),
                receipt: None,
                rollback: Some(rollback_outcome(&rollback)),
                state: None,
                mcp_status: None,
            },
            Err(TxnError::Refused(code)) => {
                InstallResult { code: Some(code.to_string()), ..Self::refuse(code, Some(action), Some(&rec.tool_id)) }
            }
            Err(TxnError::Busy) => Self::refuse("busy", Some(action), Some(&rec.tool_id)),
            Err(TxnError::Pending(_)) => Self::refuse("needs_attention", Some(action), Some(&rec.tool_id)),
            Err(TxnError::Interrupted(_)) => Self::refuse("needs_attention", Some(action), Some(&rec.tool_id)),
        };
        // The pointer-replacement race is not closed by the platform: so after a completed operation the state is READ BACK, independently of the
        // transaction's own bookkeeping. Anything but the expected, verified state is reported as needing attention, never as a success.
        let mut post_verified = true;
        if result.outcome == "completed" {
            post_verified = match (action, adapter.inspect(&rec.tool_id, &rec.version, rec.artifact.size_bytes)) {
                (Action::Install, Ok(Inspection::Installed { artifact_sha256, version, .. })) => {
                    artifact_sha256 == rec.artifact.sha256 && version == rec.version
                }
                (Action::Uninstall, Ok(Inspection::NotInstalled { removed: true })) => true,
                _ => false,
            };
            if !post_verified {
                result.outcome = "needs_attention".to_string();
                result.code = Some("post_verification_failed".to_string());
                result.message = refusal_text("post_verification_failed");
            }
        }
        // what becomes of the reservation: consumed ONLY by a completed, read-back installation; released ONLY when the attempt provably changed nothing
        // (rolled back AND read back as "not installed"); every other result keeps it reserved = needs attention
        let settle = if !reserved {
            None
        } else {
            Some(match hint {
                SettleHint::Completed { txn, digest } if post_verified && result.outcome == "completed" => Settle::Consume { txn, digest },
                SettleHint::MaybeClean => match adapter.inspect(&rec.tool_id, &rec.version, rec.artifact.size_bytes) {
                    Ok(Inspection::NotInstalled { removed: false }) => Settle::Release,
                    _ => Settle::Keep,
                },
                _ => Settle::Keep,
            })
        };
        drop(root);
        let state = Self::with_conn(db, |conn| {
            let mut allowance_note: Option<&'static str> = None;
            if let (Some(settle), Some(pilot)) = (&settle, one_time) {
                let sc = pilot_allowance::Scope { pilot, computer: &computer, dir_sha: &dir_sha, now: &now_text };
                let ctx = EventContext {
                    recipe_id: Some(rec.recipe_id.clone()),
                    tool_version: Some(rec.version.clone()),
                    approval_reference: Some(approval_id.clone()),
                    approved_recipe_digest: None,
                    artifact_digest: Some(rec.artifact.sha256.clone()),
                    evidence_digest: None,
                };
                match settle {
                    Settle::Consume { txn, digest } => {
                        if pilot_allowance::consume(conn, &sc, &approval_id, txn, digest).is_ok() {
                            // informational: the record, the receipt and the install row already say it
                            let _ = Self::audit(
                                conn,
                                NewEvent::plain("verify", "passed", "pilot-allowance-consumed", None, "not-applicable", "adapter")
                                    .for_tool(&rec.tool_id, ctx),
                            );
                        } else {
                            allowance_note = Some("pilot_allowance_not_recorded");
                        }
                    }
                    Settle::Release => {
                        // the release is on record BEFORE the allowance reopens; without that row it stays reserved
                        let audited = Self::audit(
                            conn,
                            NewEvent::plain("rollback", "passed", "pilot-allowance-released", None, "not-applicable", "adapter")
                                .for_tool(&rec.tool_id, ctx),
                        );
                        if !(audited && pilot_allowance::release(conn, &sc, &approval_id).is_ok()) {
                            allowance_note = Some("pilot_allowance_unresolved");
                        }
                    }
                    Settle::Keep => allowance_note = Some("pilot_allowance_unresolved"),
                }
            }
            let (outcome_tag, code) = match (result.outcome.as_str(), post_verified) {
                ("completed" | "already_applied", true) => ("passed", None),
                ("needs_attention", _) | (_, false) => ("unknown", Some("POST_VERIFICATION_FAILED")),
                ("failed", _) => ("failed", result.code.as_deref().map(|c| leak(upper(c)))),
                _ => ("blocked", result.code.as_deref().map(|c| leak(upper(c)))),
            };
            let recorded = Self::audit(
                conn,
                NewEvent::plain(event_type, outcome_tag, "install-apply", code, "not-applicable", "adapter")
                    .for_tool(&rec.tool_id, ctx(&approval_id)),
            );
            (recorded, self.state_of(conn, &rec.tool_id).ok(), allowance_note)
        });
        let (recorded, state, allowance_note) = state.unwrap_or((false, None, None));
        match allowance_note {
            Some("pilot_allowance_not_recorded") if result.outcome == "completed" => {
                // the installation HAPPENED and is verified; only the allowance's own bookkeeping failed: it stays reserved (nothing more can start)
                result.outcome = "needs_attention".to_string();
                result.code = Some("pilot_allowance_not_recorded".to_string());
                result.message = "Kurulum YAPILDI ve doğrulandı, ancak tek seferlik iznin kullanıldığı kaydedilemedi; izin 'belirsiz' olarak kaldı ve yeni kurulum başlatılamaz. Hiçbir şey sıfırlanmadı.".to_string();
            }
            Some(_) if result.outcome != "completed" => {
                result.message.push_str(" Tek seferlik izin SERBEST BIRAKILMADI (sonuç belirsiz); yeni bir kurulum başlatılamaz, bir kişinin bakması gerekiyor.");
            }
            _ => {}
        }
        // RT-09: the flag says what happened to THIS answer's outcome row, for successes and refusals alike
        result.audit_recorded = recorded;
        if !recorded {
            if result.outcome == "completed" {
                // the operation HAPPENED and is verified; only its audit outcome is missing: say exactly that, never "fully audited"
                result.outcome = "needs_attention".to_string();
                result.code = Some("audit_outcome_not_persisted".to_string());
                result.message = refusal_text("audit_outcome_not_persisted");
            } else {
                result.message.push_str(" Bu cevabın denetim kaydı YAZILAMADI.");
            }
        }
        result.state = state;
        result
    }

    // ---- details and recovery ------------------------------------------------------------------------------------------

    pub fn details(&self, conn: &Connection, entry_id: &str) -> AppResult<InstalledDetails> {
        let entry = catalog::get_entry(conn, entry_id)?;
        let state = self.state_of(conn, entry_id)?;
        let last = self.last.lock().ok().and_then(|m| m.get(entry_id).cloned());
        let mut d = InstalledDetails {
            entry_id: entry.entry_id.clone(),
            display_name: entry.display_name.clone(),
            state: state.clone(),
            version: None,
            artifact: None,
            location: None,
            receipt: None,
            checks: Vec::new(),
            history: Vec::new(),
            notices: None,
            kept: Vec::new(),
            never: Self::not_done(),
            last_result: last,
        };
        let Ok(Ok(r)) = self.resolve(conn, entry_id) else { return Ok(d) };
        let rec = r.valid.recipe();
        d.notices = self.sources.notices_for(&rec.tool_id, &rec.version).map(|n| NoticeFull {
            summary: NoticeView {
                title: n.title.clone(),
                sha256: n.digest(),
                components: n.components.clone(),
                unresolved: n.unresolved.clone(),
            },
            text: n.text.clone(),
        });
        let probe = self.probe(conn, &r)?;
        if !probe.root_exists {
            return Ok(d);
        }
        let computer = Self::computer_id(conn)?;
        let Ok(root) = self.open_root(conn, &computer) else { return Ok(d) };
        let clock = &*self.clock;
        let Ok(adapter) = self.adapter(&root, &r.refs, &r.platform, clock) else { return Ok(d) };
        if let Ok(h) = adapter.history(&rec.tool_id) {
            d.history = h.iter().map(receipt_view).collect();
        }
        if let Some(Inspection::Installed { version, artifact_sha256, receipt }) = &probe.inspection {
            d.version = Some(version.clone());
            d.location = Some(format!("versions/{}/{}/artifact.bin", rec.tool_id, version));
            d.artifact = Some(ArtifactView {
                file_name: rec.artifact.file_name.clone(),
                size_bytes: rec.artifact.size_bytes,
                sha256: artifact_sha256.clone(),
                format: rec.artifact.format.clone(),
                digest_scope: "exact_file".to_string(),
            });
            d.receipt = Some(receipt_view(receipt));
            d.kept = receipt.kept.clone();
            d.checks = [
                "Etkin sürüm işareti bu araç, sürüm ve dosya özetiyle eşleşiyor.",
                "Kurulum makbuzu geçerli ve bu bilgisayara, bu platforma bağlı.",
                "Kurulu dosya düz, tek bağlantılı bir dosya ve özeti kayıtlı özetle aynı.",
                "Sürüm klasöründe başka hiçbir dosya yok.",
                "Dosya, kurulum günlüğünde kaydedilen dosyanın ta kendisi.",
            ]
            .iter()
            .map(|t| Check { text: t.to_string(), passed: true })
            .collect();
        } else if let Some(Inspection::Attention { code }) = &probe.inspection {
            d.checks = vec![Check { text: format!("Doğrulama başarısız: {}", reason_text(code)), passed: false }];
        }
        Ok(d)
    }

    /// Writes the missing outcome rows of operations that DID commit, from independently checked manager-owned evidence: the receipt (own digest
    /// holds) AND the journal (committed, same transaction, tool and approval). The row says what it is (`install-audit-reconciled`); it is never
    /// presented as the original, and nothing is invented: without the recipe the receipt was made under, no row is written. Only the audit table
    /// is touched -- never a file of the manager folder, a foreign file or user data.
    /// Phase 3D-5: a reservation of the one-time allowance whose installation COMMITTED (a receipt of that very approval, vouched for by its own
    /// committed journal) is settled as consumed. Nothing else is: a reservation without such evidence stays reserved ("needs attention"), because an
    /// interrupted or rolled-back attempt is not proof that nothing was installed, and the allowance is never reset by guessing.
    fn reconcile_allowance(&self, conn: &Connection, adapter: &Adapter, computer: &str, s: &mut RecoverySummary) {
        let Some(pilot) = self.sources.one_time.as_ref() else { return };
        let dir_sha = self.dir_digest();
        let Ok(receipts) = adapter.committed_receipts() else { return };
        let plain: Vec<Receipt> = receipts.iter().map(|(r, _)| r.clone()).collect();
        let AllowanceStatus::Reserved { approval_id } = pilot_allowance::evaluate(conn, pilot, computer, &dir_sha, Some(&plain)) else {
            return;
        };
        let Some((rc, _)) = receipts.iter().find(|(r, confirmed)| {
            *confirmed
                && r.action == Action::Install
                && !r.synthetic
                && r.approval_id == approval_id
                && r.tool_id == pilot.tool_id
                && r.recipe_digest == pilot.recipe_digest
                && r.artifact_sha256.as_deref() == Some(pilot.artifact_sha256.as_str())
        }) else {
            s.notes.push(reason_text("pilot_allowance_unresolved"));
            return;
        };
        let now = self.rfc_now();
        let sc = pilot_allowance::Scope { pilot, computer, dir_sha: &dir_sha, now: &now };
        let audited = Self::audit(
            conn,
            NewEvent::plain("verify", "passed", "pilot-allowance-reconciled", None, "not-applicable", "adapter").for_tool(
                &pilot.tool_id,
                EventContext {
                    recipe_id: None,
                    tool_version: Some(pilot.version.clone()),
                    approval_reference: Some(approval_id.clone()),
                    approved_recipe_digest: None,
                    artifact_digest: Some(pilot.artifact_sha256.clone()),
                    evidence_digest: None,
                },
            ),
        );
        if audited && pilot_allowance::consume(conn, &sc, &approval_id, &rc.txn_id, &rc.receipt_digest).is_ok() {
            s.notes.push("Tek seferlik izin, tamamlanmış kurulumun makbuzundan 'kullanıldı' olarak işlendi.".to_string());
        } else {
            s.needs_attention += 1;
            s.notes.push(reason_text("pilot_allowance_unresolved"));
        }
    }

    fn reconcile_audit(&self, conn: &Connection, adapter: &Adapter, s: &mut RecoverySummary) {
        let Ok(receipts) = adapter.committed_receipts() else { return };
        let plain: Vec<Receipt> = receipts.iter().map(|(r, _)| r.clone()).collect();
        let Ok(gap) = Self::audit_gap(conn, &plain) else {
            s.notes.push(reason_text("audit_unavailable"));
            return;
        };
        for rc in gap {
            if !receipts.iter().any(|(r, confirmed)| *confirmed && r.txn_id == rc.txn_id) {
                s.audit_unreconciled += 1;
                s.notes.push(format!("{}: denetim kaydı yeniden kurulamadı (günlük bu işlemi bağımsız olarak doğrulamıyor).", rc.txn_id));
                continue;
            }
            let resolved = self.resolve(conn, &rc.tool_id);
            let Ok(Ok(res)) = resolved else {
                s.audit_unreconciled += 1;
                s.notes.push(format!("{}: denetim kaydı yeniden kurulamadı (tarif artık geçerli değil).", rc.txn_id));
                continue;
            };
            let rec = res.valid.recipe();
            if res.valid.digest() != rc.recipe_digest {
                s.audit_unreconciled += 1;
                s.notes.push(format!("{}: denetim kaydı yeniden kurulamadı (makbuz başka bir tarif sürümüyle yapılmış).", rc.txn_id));
                continue;
            }
            let (event_type, version) = match rc.action {
                Action::Install => ("install", rc.to_version.clone()),
                _ => ("uninstall", rc.from_version.clone()),
            };
            let ctx = EventContext {
                recipe_id: Some(rec.recipe_id.clone()),
                tool_version: version,
                approval_reference: Some(rc.approval_id.clone()),
                approved_recipe_digest: None,
                artifact_digest: rc.artifact_sha256.clone(),
                evidence_digest: self.sources.notices_for(&rec.tool_id, &rec.version).map(|n| n.digest()),
            };
            let ok = Self::audit(
                conn,
                NewEvent::plain(event_type, "passed", "install-audit-reconciled", None, "not-applicable", "adapter")
                    .for_tool(&rec.tool_id, ctx),
            );
            if ok {
                s.audit_reconciled += 1;
            } else {
                s.audit_unreconciled += 1;
                s.notes.push(format!("{}: denetim kaydı yazılamadı.", rc.txn_id));
            }
        }
    }

    /// Explicit recovery of the manager's own unfinished transactions (also run once when the application starts). It only undoes or
    /// finishes work this manager started itself, and reports anything it cannot prove to be its own instead of touching it.
    pub fn recover(&self, conn: &Connection) -> AppResult<RecoverySummary> {
        let computer = Self::computer_id(conn)?;
        let mut s = RecoverySummary {
            examined: false,
            audit_reconciled: 0,
            audit_unreconciled: 0,
            approvals_without_outcome: 0,
            rolled_back: 0,
            rolled_forward: 0,
            needs_attention: 0,
            notes: vec![],
        };
        let pending = Self::approvals_without_outcome(conn);
        if Self::root_row(conn, &computer)?.is_none() {
            self.note_approvals_without_outcome(&pending, None, &mut s);
            return Ok(s);
        }
        let root = match self.open_root(conn, &computer) {
            Ok(r) => r,
            Err(e) => {
                s.notes.push(reason_text(e.code()));
                s.needs_attention += 1;
                self.note_approvals_without_outcome(&pending, None, &mut s);
                return Ok(s);
            }
        };
        let refs = self.sources.references(conn)?;
        let platform = HostFacts::detect().platform;
        let clock = &*self.clock;
        let adapter = match self.adapter(&root, &refs, &platform, clock) {
            Ok(a) => a,
            Err(_) => {
                self.note_approvals_without_outcome(&pending, None, &mut s);
                return Ok(s);
            }
        };
        s.examined = true;
        match adapter.recover() {
            Ok(list) => {
                use crate::lifecycle::Recovered;
                for item in list {
                    match item {
                        Recovered::RolledBack(_) => s.rolled_back += 1,
                        Recovered::RolledForward(_) => s.rolled_forward += 1,
                        Recovered::NeedsAttention(..) | Recovered::CorruptJournal(_) => s.needs_attention += 1,
                        Recovered::LeftoversRetained(_, why) => s.notes.push(format!("Dokunulmadan bırakıldı: {why}")),
                        _ => {}
                    }
                }
            }
            Err(_) => {
                s.needs_attention += 1;
                s.notes.push("Kurtarma çalıştırılamadı.".to_string());
            }
        }
        self.reconcile_audit(conn, &adapter, &mut s);
        let with_receipt: Option<HashSet<String>> =
            adapter.committed_receipts().ok().map(|list| list.iter().map(|(r, _)| r.approval_id.clone()).collect());
        self.note_approvals_without_outcome(&pending, with_receipt.as_ref(), &mut s);
        self.reconcile_allowance(conn, &adapter, &computer, &mut s);
        // only something that actually happened is a rollback event: an examination that found nothing is not recorded
        if s.rolled_back + s.rolled_forward + s.needs_attention > 0 {
            let recorded = Self::audit(
                conn,
                NewEvent::plain(
                    "rollback",
                    if s.needs_attention == 0 { "passed" } else { "failed" },
                    "install-recovery",
                    if s.needs_attention == 0 { None } else { Some("NEEDS_ATTENTION") },
                    "not-applicable",
                    "adapter",
                ),
            );
            if !recorded {
                s.notes.push("Kurtarmanın kendi denetim kaydı yazılamadı; yapılan işlem doğrudur.".to_string());
            }
        }
        Ok(s)
    }
}

/// What the transaction's own result says about the reservation (before it is checked independently).
enum SettleHint {
    Completed { txn: String, digest: String },
    MaybeClean,
    Keep,
}

/// What is done with the reservation.
enum Settle {
    Consume { txn: String, digest: String },
    Release,
    Keep,
}

struct Prepared {
    resolved: Resolved,
    verified: crate::approval::VerifiedApproval,
    bytes: Option<Vec<u8>>,
    grant: ConsentGrant,
    computer: String,
}

fn txn_code(e: &TxnError) -> &'static str {
    match e {
        TxnError::Refused(c) => c,
        TxnError::Busy => "busy",
        TxnError::Pending(_) => "needs_attention",
        TxnError::Failed { code, .. } => code,
        TxnError::Interrupted(_) => "needs_attention",
    }
}

/// Audit codes are `'static`; the set of possible codes is closed and small, so interning them is bounded.
fn leak(s: String) -> &'static str {
    static SEEN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = g.iter().find(|x| **x == s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.into_boxed_str());
    g.push(leaked);
    leaked
}

/// What the application as BUILT can install, read from the very service it starts with (nothing is created, read from disk or executed): the
/// headless self-check reports it so CI can show that a release build holds no recipe, no reference, no enablement entry and can install or remove
/// nothing, whatever the catalog holds.
pub fn supply_probe(conn: &Connection, data_dir: PathBuf) -> AppResult<serde_json::Value> {
    let svc = InstallService::for_app(data_dir);
    let states = svc.list_states(conn)?;
    Ok(serde_json::json!({
        "pilotFeatures": { "jqPilot": cfg!(feature = "jq-pilot"), "syntheticPilot": cfg!(feature = "synthetic-pilot") },
        "realRecipes": svc.sources.registry.len(),
        "authenticatedReferences": svc.sources.extra_authenticated.len(),
        "enablementEntries": svc.sources.pilot_gate.len(),
        "oneTimeAllowances": usize::from(svc.sources.one_time.is_some()),
        "oneTimeAllowanceArmed": svc.sources.one_time.as_ref().is_some_and(|p| p.armed_data_dir_sha256.is_some()),
        "evidenceRecords": svc.sources.evidence.attestations.len() + svc.sources.evidence.local_use_licenses.len(),
        "noticeBundles": svc.sources.notices.len(),
        "catalogEntries": states.len(),
        "entriesThatCanBeInstalledOrRemoved": states.iter().filter(|s| s.can_install || s.can_remove).count(),
        "everyEntryVerificationIncomplete": states.iter().all(|s| s.status == Status::VerificationIncomplete),
    }))
}

#[cfg(any(test, feature = "synthetic-pilot"))]
#[path = "pilot_supply.rs"]
pub mod supply;

/// Phase 3D-4 (B2): the supply of the one reviewed jq 1.8.2 / Windows x64 pilot. Compiled for tests and for the `jq-pilot` build only.
#[cfg(any(test, feature = "jq-pilot"))]
#[path = "jq_pilot.rs"]
pub mod jq_pilot;

#[cfg(test)]
#[path = "install_flow_tests.rs"]
mod tests;
