//! T8 (owner decision A): the confirmation policy D0 / D1 / D2. SYNTHETIC ONLY: nothing in this file starts, installs, removes or
//! executes anything. It decides whether ONE request may proceed to the confirmation step that already exists. It uses only `std`.
//!
//! * D1 Standard: every operation needs its own native confirmation of the person.
//! * D2 Enhanced: D1, and the platform's user verification as well.
//! * D0 No Additional Confirmation: a bounded, revocable grant, created locally by the person after two separate affirmative
//!   steps, lets operations INSIDE its scope (catalog ids, operation kinds, count, time) proceed without a further per-operation
//!   confirmation. Anything outside the grant is treated exactly like D1. D0 is NOT a way to run real operations: they stay closed.
//!
//! Fail closed: a missing, corrupt, unsupported or revoked policy denies every request. The MCP agent can never change the policy:
//! every mutation takes an [`Origin`] and refuses anything but [`Origin::LocalHuman`]. A mode change starts a new epoch and drops
//! every grant of the old epoch. Real operations are refused before the policy is even read.
//!
//! Safe cancellation points, commit boundaries and rollback for future write-capable operations are defined in
//! `docs/mcp60/D0_D1_D2_POLICY.md`; this file only decides, it never performs an operation.

// Some items (D0 grants, revocation, the stored text) have no caller in the application yet: onboarding, storage and the dialogs are not
// built in this round. They are exercised by `confirmation_policy_tests.rs` and stay documented in `docs/mcp60/D0_D1_D2_POLICY.md`.
#![allow(dead_code)]

pub const VERSION: u32 = 1;
/// Longest time a D0 grant may live.
pub const MAX_GRANT_SECONDS: i64 = 8 * 3600;
/// Most operations one D0 grant may cover.
pub const MAX_GRANT_OPERATIONS: u32 = 5;
/// Most catalog ids in one scope.
pub const MAX_SCOPE_IDS: usize = 8;
const HEADER: &str = "atm.confirmation-policy";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    D1Standard,
    D2Enhanced,
    D0NoAdditional,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Install,
    Remove,
}

/// Who asks. Only a person at the desktop may change the policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    LocalHuman,
    McpAgent,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub catalog_ids: Vec<String>,
    pub operations: Vec<Op>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub epoch: u64,
    pub granted_at: i64,
    pub expires_at: i64,
    pub remaining: u32,
    pub scope: Scope,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Active {
    pub mode: Mode,
    pub epoch: u64,
    pub grant: Option<Grant>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    /// No policy was ever chosen (onboarding has not happened).
    Missing,
    Corrupt,
    Unsupported {
        version: u32,
    },
    /// The person revoked the whole policy; nothing proceeds until onboarding is done again.
    /// Carries the last epoch, so that a later onboarding continues the count and an old grant can never match again.
    Revoked {
        last_epoch: u64,
    },
    Active(Active),
}

/// What the person did in the confirmation dialog for D0. `prechecked` is true when a box was ticked for the person: that never counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct D0Acknowledgement {
    pub first_affirmative: bool,
    pub second_affirmative: bool,
    pub prechecked: bool,
}

impl D0Acknowledgement {
    fn complete(self) -> bool {
        self.first_affirmative && self.second_affirmative && !self.prechecked
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotLocalHuman,
    AlreadyOnboarded,
    NotOnboarded,
    PolicyUnusable,
    D0NeedsTwoAffirmativeSteps,
    NotInD0Mode,
    ScopeInvalid,
    GrantTooLong,
    GrantTooMany,
    ModeNotAllowedHere,
}

fn human(origin: Origin) -> Result<(), Refusal> {
    if origin == Origin::LocalHuman {
        Ok(())
    } else {
        Err(Refusal::NotLocalHuman)
    }
}

fn active(rec: &Record) -> Result<&Active, Refusal> {
    match rec {
        Record::Active(a) => Ok(a),
        Record::Missing | Record::Revoked { .. } => Err(Refusal::NotOnboarded),
        Record::Corrupt | Record::Unsupported { .. } => Err(Refusal::PolicyUnusable),
    }
}

/// First choice of a mode. Only D1 or D2 can be chosen here: D0 needs its own two steps and a grant.
pub fn onboard(rec: &Record, origin: Origin, mode: Mode) -> Result<Record, Refusal> {
    human(origin)?;
    match rec {
        Record::Missing | Record::Revoked { .. } => {}
        Record::Active(_) => return Err(Refusal::AlreadyOnboarded),
        Record::Corrupt | Record::Unsupported { .. } => return Err(Refusal::PolicyUnusable),
    }
    if mode == Mode::D0NoAdditional {
        return Err(Refusal::ModeNotAllowedHere);
    }
    // the epoch never goes back: after a revocation it continues from the last one
    let epoch = match rec {
        Record::Revoked { last_epoch } => last_epoch.saturating_add(1),
        _ => 1,
    };
    Ok(Record::Active(Active { mode, epoch, grant: None }))
}

/// A change of mode starts a new epoch and drops every grant. D0 needs both affirmative steps and no pre-checked box.
pub fn set_mode(rec: &Record, origin: Origin, mode: Mode, ack: Option<D0Acknowledgement>) -> Result<Record, Refusal> {
    human(origin)?;
    let a = active(rec)?;
    if mode == Mode::D0NoAdditional && !ack.is_some_and(|k| k.complete()) {
        return Err(Refusal::D0NeedsTwoAffirmativeSteps);
    }
    Ok(Record::Active(Active { mode, epoch: a.epoch.saturating_add(1), grant: None }))
}

/// Creates one bounded grant. Only in D0 mode, only by the person, only with a complete acknowledgement.
pub fn grant(
    rec: &Record,
    origin: Origin,
    scope: Scope,
    now: i64,
    seconds: i64,
    operations: u32,
    ack: D0Acknowledgement,
) -> Result<Record, Refusal> {
    human(origin)?;
    let a = active(rec)?;
    if a.mode != Mode::D0NoAdditional {
        return Err(Refusal::NotInD0Mode);
    }
    if !ack.complete() {
        return Err(Refusal::D0NeedsTwoAffirmativeSteps);
    }
    let ids_ok = !scope.catalog_ids.is_empty()
        && scope.catalog_ids.len() <= MAX_SCOPE_IDS
        && scope.catalog_ids.iter().all(|i| is_catalog_id(i))
        && !scope.operations.is_empty();
    if !ids_ok {
        return Err(Refusal::ScopeInvalid);
    }
    if seconds <= 0 || seconds > MAX_GRANT_SECONDS {
        return Err(Refusal::GrantTooLong);
    }
    if operations == 0 || operations > MAX_GRANT_OPERATIONS {
        return Err(Refusal::GrantTooMany);
    }
    let expires_at = now.checked_add(seconds).ok_or(Refusal::GrantTooLong)?;
    Ok(Record::Active(Active {
        mode: a.mode,
        epoch: a.epoch,
        grant: Some(Grant { epoch: a.epoch, granted_at: now, expires_at, remaining: operations, scope }),
    }))
}

/// Ends the grant only (the mode stays).
pub fn revoke_grant(rec: &Record, origin: Origin) -> Result<Record, Refusal> {
    human(origin)?;
    let a = active(rec)?;
    Ok(Record::Active(Active { mode: a.mode, epoch: a.epoch.saturating_add(1), grant: None }))
}

/// Ends the whole policy. Nothing proceeds until the person onboards again.
pub fn revoke_policy(rec: &Record, origin: Origin) -> Result<Record, Refusal> {
    human(origin)?;
    match rec {
        Record::Missing | Record::Revoked { .. } => Err(Refusal::NotOnboarded),
        Record::Corrupt | Record::Unsupported { .. } => Err(Refusal::PolicyUnusable),
        Record::Active(a) => Ok(Record::Revoked { last_epoch: a.epoch }),
    }
}

fn is_catalog_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// What the person already did for THIS operation, as the native layer reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Confirmation {
    pub per_operation_native: bool,
    pub platform_user_verification: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request<'a> {
    pub catalog_id: &'a str,
    pub operation: Op,
    pub now: i64,
    /// True for anything that would touch the real machine. Always refused in this round.
    pub real_operation: bool,
    pub confirmation: Confirmation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    PerOperationConfirmation,
    PerOperationConfirmationAndUserVerification,
    D0Grant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deny {
    RealOperationsClosed,
    NotOnboarded,
    PolicyCorrupt,
    PolicyUnsupported,
    PolicyRevoked,
    NeedsNativeConfirmation,
    NeedsUserVerification,
    ClockUnreliable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow(Via),
    Deny(Deny),
}

/// The decision and the record that follows it (a D0 grant counts the operation it allowed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub decision: Decision,
    pub next: Record,
}

fn deny(rec: &Record, why: Deny) -> Outcome {
    Outcome { decision: Decision::Deny(why), next: rec.clone() }
}

fn with_confirmation(rec: &Record, c: Confirmation, needs_verification: bool) -> Outcome {
    if !c.per_operation_native {
        return deny(rec, Deny::NeedsNativeConfirmation);
    }
    if needs_verification {
        if !c.platform_user_verification {
            return deny(rec, Deny::NeedsUserVerification);
        }
        return Outcome { decision: Decision::Allow(Via::PerOperationConfirmationAndUserVerification), next: rec.clone() };
    }
    Outcome { decision: Decision::Allow(Via::PerOperationConfirmation), next: rec.clone() }
}

pub fn decide(rec: &Record, req: &Request<'_>) -> Outcome {
    // 1. real operations are closed whatever the policy says
    if req.real_operation {
        return deny(rec, Deny::RealOperationsClosed);
    }
    // 2. fail closed on every state that is not an active policy
    let a = match rec {
        Record::Missing => return deny(rec, Deny::NotOnboarded),
        Record::Corrupt => return deny(rec, Deny::PolicyCorrupt),
        Record::Unsupported { .. } => return deny(rec, Deny::PolicyUnsupported),
        Record::Revoked { .. } => return deny(rec, Deny::PolicyRevoked),
        Record::Active(a) => a,
    };
    match a.mode {
        Mode::D1Standard => with_confirmation(rec, req.confirmation, false),
        Mode::D2Enhanced => with_confirmation(rec, req.confirmation, true),
        Mode::D0NoAdditional => {
            let Some(g) = a.grant.as_ref() else { return with_confirmation(rec, req.confirmation, false) };
            // a grant of an older epoch is dead; a clock that went backwards cannot be trusted
            if g.epoch != a.epoch {
                return with_confirmation(rec, req.confirmation, false);
            }
            if req.now < g.granted_at {
                return deny(rec, Deny::ClockUnreliable);
            }
            let inside = req.now < g.expires_at
                && g.remaining > 0
                && g.scope.catalog_ids.iter().any(|i| i == req.catalog_id)
                && g.scope.operations.contains(&req.operation);
            if !inside {
                // outside the grant: exactly D1, never silent
                return with_confirmation(rec, req.confirmation, false);
            }
            let mut next = a.clone();
            if let Some(ng) = next.grant.as_mut() {
                ng.remaining -= 1;
                if ng.remaining == 0 {
                    next.grant = None;
                }
            }
            Outcome { decision: Decision::Allow(Via::D0Grant), next: Record::Active(next) }
        }
    }
}

// ---- the stored text (a closed, strict format; anything else is corrupt) --------------------------------------------------------

fn mode_text(m: Mode) -> &'static str {
    match m {
        Mode::D1Standard => "D1",
        Mode::D2Enhanced => "D2",
        Mode::D0NoAdditional => "D0",
    }
}

/// The stored text of an active policy. Other states have no stored text.
pub fn serialize(rec: &Record) -> Option<String> {
    let Record::Active(a) = rec else { return None };
    let mut s = format!("{HEADER}\nversion={VERSION}\nmode={}\nepoch={}\n", mode_text(a.mode), a.epoch);
    if let Some(g) = &a.grant {
        let ops: Vec<&str> = g.scope.operations.iter().map(|o| if *o == Op::Install { "install" } else { "remove" }).collect();
        s.push_str(&format!(
            "grant={}|{}|{}|{}|{}|{}\n",
            g.epoch,
            g.granted_at,
            g.expires_at,
            g.remaining,
            g.scope.catalog_ids.join(","),
            ops.join(",")
        ));
    }
    Some(s)
}

/// Parses the stored text. An empty or unknown shape is `Corrupt`; a version other than [`VERSION`] is `Unsupported`.
pub fn parse(text: &str) -> Record {
    if text.len() > 2048 {
        return Record::Corrupt;
    }
    let mut lines = text.split('\n');
    if lines.next() != Some(HEADER) {
        return Record::Corrupt;
    }
    let (mut version, mut mode, mut epoch, mut grant_line) = (None, None, None, None::<&str>);
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { return Record::Corrupt };
        let slot_taken = match k {
            "version" => version.replace(v).is_some(),
            "mode" => mode.replace(v).is_some(),
            "epoch" => epoch.replace(v).is_some(),
            "grant" => grant_line.replace(v).is_some(),
            _ => return Record::Corrupt,
        };
        if slot_taken {
            return Record::Corrupt;
        }
    }
    let Some(version) = version.and_then(|v| v.parse::<u32>().ok()) else { return Record::Corrupt };
    if version != VERSION {
        return Record::Unsupported { version };
    }
    let mode = match mode {
        Some("D1") => Mode::D1Standard,
        Some("D2") => Mode::D2Enhanced,
        Some("D0") => Mode::D0NoAdditional,
        _ => return Record::Corrupt,
    };
    let Some(epoch) = epoch.and_then(|v| v.parse::<u64>().ok()).filter(|e| *e >= 1) else { return Record::Corrupt };
    let grant = match grant_line {
        None => None,
        Some(l) => match parse_grant(l) {
            Some(g) if mode == Mode::D0NoAdditional => Some(g),
            _ => return Record::Corrupt,
        },
    };
    Record::Active(Active { mode, epoch, grant })
}

fn parse_grant(l: &str) -> Option<Grant> {
    let p: Vec<&str> = l.split('|').collect();
    if p.len() != 6 {
        return None;
    }
    let (epoch, granted_at, expires_at, remaining) =
        (p[0].parse::<u64>().ok()?, p[1].parse::<i64>().ok()?, p[2].parse::<i64>().ok()?, p[3].parse::<u32>().ok()?);
    let ids: Vec<String> = p[4].split(',').map(str::to_string).collect();
    let ops: Option<Vec<Op>> = p[5]
        .split(',')
        .map(|o| match o {
            "install" => Some(Op::Install),
            "remove" => Some(Op::Remove),
            _ => None,
        })
        .collect();
    let ops = ops?;
    let bounded = expires_at > granted_at
        && expires_at - granted_at <= MAX_GRANT_SECONDS
        && (1..=MAX_GRANT_OPERATIONS).contains(&remaining)
        && !ids.is_empty()
        && ids.len() <= MAX_SCOPE_IDS
        && ids.iter().all(|i| is_catalog_id(i))
        && !ops.is_empty();
    bounded.then_some(Grant { epoch, granted_at, expires_at, remaining, scope: Scope { catalog_ids: ids, operations: ops } })
}
