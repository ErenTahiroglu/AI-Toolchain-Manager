//! T8: tests of the confirmation policy engine (`confirmation_policy.rs`). Synthetic only: no operation is performed anywhere here.
use super::confirmation_policy::*;

const T0: i64 = 1_800_000_000;
const NONE: Confirmation = Confirmation { per_operation_native: false, platform_user_verification: false };
const NATIVE: Confirmation = Confirmation { per_operation_native: true, platform_user_verification: false };
const VERIFIED: Confirmation = Confirmation { per_operation_native: true, platform_user_verification: true };
const BOTH_STEPS: D0Acknowledgement = D0Acknowledgement { first_affirmative: true, second_affirmative: true, prechecked: false };

fn req(id: &'static str, op: Op, now: i64, c: Confirmation) -> Request<'static> {
    Request { catalog_id: id, operation: op, now, real_operation: false, confirmation: c }
}

fn scope() -> Scope {
    Scope { catalog_ids: vec!["synthetic-hello".to_string()], operations: vec![Op::Install] }
}

fn onboarded(mode: Mode) -> Record {
    onboard(&Record::Missing, Origin::LocalHuman, mode).unwrap()
}

fn d0_with_grant(seconds: i64, operations: u32) -> Record {
    let d0 = set_mode(&onboarded(Mode::D1Standard), Origin::LocalHuman, Mode::D0NoAdditional, Some(BOTH_STEPS)).unwrap();
    grant(&d0, Origin::LocalHuman, scope(), T0, seconds, operations, BOTH_STEPS).unwrap()
}

fn denied(o: &Outcome) -> Deny {
    match o.decision {
        Decision::Deny(d) => d,
        ref other => panic!("expected a denial, got {other:?}"),
    }
}

#[test]
fn d1_needs_a_native_confirmation_for_every_operation() {
    let rec = onboarded(Mode::D1Standard);
    assert_eq!(denied(&decide(&rec, &req("synthetic-hello", Op::Install, T0, NONE))), Deny::NeedsNativeConfirmation);
    assert_eq!(decide(&rec, &req("synthetic-hello", Op::Install, T0, NATIVE)).decision, Decision::Allow(Via::PerOperationConfirmation));
    // a second operation needs its own confirmation: nothing is remembered
    assert_eq!(denied(&decide(&rec, &req("synthetic-hello", Op::Install, T0 + 1, NONE))), Deny::NeedsNativeConfirmation);
}

#[test]
fn d2_needs_the_platform_user_verification_as_well() {
    let rec = onboarded(Mode::D2Enhanced);
    assert_eq!(denied(&decide(&rec, &req("synthetic-hello", Op::Install, T0, NONE))), Deny::NeedsNativeConfirmation);
    assert_eq!(denied(&decide(&rec, &req("synthetic-hello", Op::Install, T0, NATIVE))), Deny::NeedsUserVerification);
    assert_eq!(
        decide(&rec, &req("synthetic-hello", Op::Install, T0, VERIFIED)).decision,
        Decision::Allow(Via::PerOperationConfirmationAndUserVerification)
    );
}

#[test]
fn a_missing_corrupt_unsupported_or_revoked_policy_denies_everything_even_with_full_confirmation() {
    let cases = [
        (Record::Missing, Deny::NotOnboarded),
        (Record::Corrupt, Deny::PolicyCorrupt),
        (Record::Unsupported { version: 9 }, Deny::PolicyUnsupported),
        (Record::Revoked { last_epoch: 4 }, Deny::PolicyRevoked),
    ];
    for (rec, why) in cases {
        let o = decide(&rec, &req("synthetic-hello", Op::Install, T0, VERIFIED));
        assert_eq!(denied(&o), why, "{rec:?}");
        assert_eq!(o.next, rec, "a denial changes nothing");
    }
}

#[test]
fn real_operations_are_denied_in_every_state_even_inside_a_valid_d0_grant() {
    let states = [Record::Missing, Record::Corrupt, onboarded(Mode::D1Standard), onboarded(Mode::D2Enhanced), d0_with_grant(600, 3)];
    for rec in states {
        let r = Request { real_operation: true, ..req("synthetic-hello", Op::Install, T0 + 1, VERIFIED) };
        assert_eq!(denied(&decide(&rec, &r)), Deny::RealOperationsClosed, "{rec:?}");
    }
}

#[test]
fn only_the_local_human_can_change_the_policy() {
    for origin in [Origin::McpAgent, Origin::Unknown] {
        assert_eq!(onboard(&Record::Missing, origin, Mode::D1Standard), Err(Refusal::NotLocalHuman));
        let rec = onboarded(Mode::D1Standard);
        assert_eq!(set_mode(&rec, origin, Mode::D2Enhanced, None), Err(Refusal::NotLocalHuman));
        assert_eq!(revoke_policy(&rec, origin), Err(Refusal::NotLocalHuman));
        assert_eq!(revoke_grant(&rec, origin), Err(Refusal::NotLocalHuman));
        let d0 = d0_with_grant(600, 1);
        assert_eq!(grant(&d0, origin, scope(), T0, 600, 1, BOTH_STEPS), Err(Refusal::NotLocalHuman));
        assert_eq!(revoke_grant(&d0, origin), Err(Refusal::NotLocalHuman));
    }
}

#[test]
fn d0_needs_two_affirmative_steps_and_a_pre_checked_box_never_counts() {
    let rec = onboarded(Mode::D1Standard);
    assert_eq!(onboard(&Record::Missing, Origin::LocalHuman, Mode::D0NoAdditional), Err(Refusal::ModeNotAllowedHere));
    assert_eq!(set_mode(&rec, Origin::LocalHuman, Mode::D0NoAdditional, None), Err(Refusal::D0NeedsTwoAffirmativeSteps));
    for ack in [
        D0Acknowledgement { first_affirmative: true, second_affirmative: false, prechecked: false },
        D0Acknowledgement { first_affirmative: false, second_affirmative: true, prechecked: false },
        D0Acknowledgement { first_affirmative: true, second_affirmative: true, prechecked: true },
    ] {
        assert_eq!(
            set_mode(&rec, Origin::LocalHuman, Mode::D0NoAdditional, Some(ack)),
            Err(Refusal::D0NeedsTwoAffirmativeSteps),
            "{ack:?}"
        );
    }
    let d0 = set_mode(&rec, Origin::LocalHuman, Mode::D0NoAdditional, Some(BOTH_STEPS)).unwrap();
    let weak = D0Acknowledgement { first_affirmative: true, second_affirmative: true, prechecked: true };
    assert_eq!(grant(&d0, Origin::LocalHuman, scope(), T0, 600, 1, weak), Err(Refusal::D0NeedsTwoAffirmativeSteps));
    // a grant exists only in D0 mode
    assert_eq!(grant(&rec, Origin::LocalHuman, scope(), T0, 600, 1, BOTH_STEPS), Err(Refusal::NotInD0Mode));
}

#[test]
fn a_d0_grant_covers_exactly_its_scope_count_and_time() {
    let rec = d0_with_grant(600, 2);
    // inside the scope: no per-operation confirmation, one use counted
    let first = decide(&rec, &req("synthetic-hello", Op::Install, T0 + 1, NONE));
    assert_eq!(first.decision, Decision::Allow(Via::D0Grant));
    let second = decide(&first.next, &req("synthetic-hello", Op::Install, T0 + 2, NONE));
    assert_eq!(second.decision, Decision::Allow(Via::D0Grant));
    // exhausted: back to D1 behaviour, never silent
    assert_eq!(denied(&decide(&second.next, &req("synthetic-hello", Op::Install, T0 + 3, NONE))), Deny::NeedsNativeConfirmation);
    assert_eq!(
        decide(&second.next, &req("synthetic-hello", Op::Install, T0 + 3, NATIVE)).decision,
        Decision::Allow(Via::PerOperationConfirmation)
    );
    // another catalog id, another kind of operation
    assert_eq!(denied(&decide(&rec, &req("other-tool", Op::Install, T0 + 1, NONE))), Deny::NeedsNativeConfirmation);
    assert_eq!(denied(&decide(&rec, &req("synthetic-hello", Op::Remove, T0 + 1, NONE))), Deny::NeedsNativeConfirmation);
}

#[test]
fn a_denied_or_out_of_scope_request_does_not_use_up_the_grant() {
    let rec = d0_with_grant(600, 1);
    let out = decide(&rec, &req("other-tool", Op::Install, T0 + 1, NATIVE));
    assert_eq!(out.decision, Decision::Allow(Via::PerOperationConfirmation));
    assert_eq!(out.next, rec, "the grant is unchanged");
    let real = Request { real_operation: true, ..req("synthetic-hello", Op::Install, T0 + 1, NONE) };
    assert_eq!(decide(&rec, &real).next, rec);
}

#[test]
fn a_d0_grant_ends_at_its_expiry_time_exactly() {
    let rec = d0_with_grant(600, 3);
    assert_eq!(decide(&rec, &req("synthetic-hello", Op::Install, T0 + 599, NONE)).decision, Decision::Allow(Via::D0Grant));
    assert_eq!(denied(&decide(&rec, &req("synthetic-hello", Op::Install, T0 + 600, NONE))), Deny::NeedsNativeConfirmation);
    assert_eq!(denied(&decide(&rec, &req("synthetic-hello", Op::Install, T0 + 100_000, NONE))), Deny::NeedsNativeConfirmation);
}

#[test]
fn a_clock_that_went_backwards_is_not_trusted() {
    let rec = d0_with_grant(600, 3);
    assert_eq!(denied(&decide(&rec, &req("synthetic-hello", Op::Install, T0 - 1, VERIFIED))), Deny::ClockUnreliable);
}

#[test]
fn a_mode_change_invalidates_every_grant() {
    let rec = d0_with_grant(600, 3);
    let d2 = set_mode(&rec, Origin::LocalHuman, Mode::D2Enhanced, None).unwrap();
    let back = set_mode(&d2, Origin::LocalHuman, Mode::D0NoAdditional, Some(BOTH_STEPS)).unwrap();
    // the old grant does not come back
    assert_eq!(denied(&decide(&back, &req("synthetic-hello", Op::Install, T0 + 1, NONE))), Deny::NeedsNativeConfirmation);
    // even a grant that was copied back with the old epoch is dead
    let (Record::Active(a), Record::Active(old)) = (&back, &rec) else { panic!() };
    let stale = Record::Active(Active { grant: old.grant.clone(), ..a.clone() });
    assert_eq!(denied(&decide(&stale, &req("synthetic-hello", Op::Install, T0 + 1, NONE))), Deny::NeedsNativeConfirmation);
}

#[test]
fn revoking_the_grant_or_the_policy_takes_effect_at_once() {
    let rec = d0_with_grant(600, 3);
    let no_grant = revoke_grant(&rec, Origin::LocalHuman).unwrap();
    assert_eq!(denied(&decide(&no_grant, &req("synthetic-hello", Op::Install, T0 + 1, NONE))), Deny::NeedsNativeConfirmation);
    let gone = revoke_policy(&rec, Origin::LocalHuman).unwrap();
    assert_eq!(denied(&decide(&gone, &req("synthetic-hello", Op::Install, T0 + 1, VERIFIED))), Deny::PolicyRevoked);
    // onboarding again is a person's choice, and starts without any grant
    let again = onboard(&gone, Origin::LocalHuman, Mode::D1Standard).unwrap();
    assert!(matches!(&again, Record::Active(a) if a.grant.is_none() && a.mode == Mode::D1Standard));
    assert_eq!(onboard(&again, Origin::LocalHuman, Mode::D2Enhanced), Err(Refusal::AlreadyOnboarded));
}

#[test]
fn grants_are_bounded() {
    let d0 = set_mode(&onboarded(Mode::D1Standard), Origin::LocalHuman, Mode::D0NoAdditional, Some(BOTH_STEPS)).unwrap();
    let ok = |s: Scope, secs: i64, n: u32| grant(&d0, Origin::LocalHuman, s, T0, secs, n, BOTH_STEPS);
    assert!(ok(scope(), MAX_GRANT_SECONDS, MAX_GRANT_OPERATIONS).is_ok());
    assert_eq!(ok(scope(), MAX_GRANT_SECONDS + 1, 1), Err(Refusal::GrantTooLong));
    assert_eq!(ok(scope(), 0, 1), Err(Refusal::GrantTooLong));
    assert_eq!(ok(scope(), -5, 1), Err(Refusal::GrantTooLong));
    assert_eq!(ok(scope(), 60, 0), Err(Refusal::GrantTooMany));
    assert_eq!(ok(scope(), 60, MAX_GRANT_OPERATIONS + 1), Err(Refusal::GrantTooMany));
    assert_eq!(ok(Scope { catalog_ids: vec![], operations: vec![Op::Install] }, 60, 1), Err(Refusal::ScopeInvalid));
    assert_eq!(ok(Scope { catalog_ids: vec!["a".into()], operations: vec![] }, 60, 1), Err(Refusal::ScopeInvalid));
    assert_eq!(ok(Scope { catalog_ids: vec!["Bad Id".into()], operations: vec![Op::Install] }, 60, 1), Err(Refusal::ScopeInvalid));
    let many: Vec<String> = (0..=MAX_SCOPE_IDS).map(|i| format!("tool-{i}")).collect();
    assert_eq!(ok(Scope { catalog_ids: many, operations: vec![Op::Install] }, 60, 1), Err(Refusal::ScopeInvalid));
    assert_eq!(grant(&d0, Origin::LocalHuman, scope(), i64::MAX, 60, 1, BOTH_STEPS), Err(Refusal::GrantTooLong));
}

#[test]
fn the_stored_text_round_trips_and_every_damage_is_corrupt_or_unsupported() {
    for rec in [onboarded(Mode::D1Standard), onboarded(Mode::D2Enhanced), d0_with_grant(600, 2)] {
        let text = serialize(&rec).unwrap();
        assert_eq!(parse(&text), rec, "{text}");
    }
    assert_eq!(serialize(&Record::Missing), None);
    let good = serialize(&d0_with_grant(600, 2)).unwrap();
    let damaged = [
        String::new(),
        "x".to_string(),
        good.replace("atm.confirmation-policy", "other"),
        format!("{good}mode=D1\n"),
        format!("{good}extra=1\n"),
        good.replace("mode=D0", "mode=D9"),
        good.replace("epoch=2", "epoch=0"),
        good.replace("epoch=2", "epoch=x"),
        good.replace("|1800000600|", "|1809999999|"),
        good.replace("synthetic-hello", "Bad Id"),
        good.replace("install", "frobnicate"),
        good.replace("mode=D0", "mode=D1"),
        "a".repeat(5000),
    ];
    for text in damaged {
        assert_eq!(parse(&text), Record::Corrupt, "{}", text.chars().take(60).collect::<String>());
    }
    assert_eq!(parse(&good.replace("version=1", "version=2")), Record::Unsupported { version: 2 });
}

#[test]
fn an_unusable_policy_cannot_be_changed_in_place() {
    for rec in [Record::Corrupt, Record::Unsupported { version: 3 }] {
        assert_eq!(onboard(&rec, Origin::LocalHuman, Mode::D1Standard), Err(Refusal::PolicyUnusable));
        assert_eq!(set_mode(&rec, Origin::LocalHuman, Mode::D1Standard, None), Err(Refusal::PolicyUnusable));
    }
    assert_eq!(set_mode(&Record::Missing, Origin::LocalHuman, Mode::D1Standard, None), Err(Refusal::NotOnboarded));
    assert_eq!(revoke_policy(&Record::Missing, Origin::LocalHuman), Err(Refusal::NotOnboarded));
}

#[test]
fn a_grant_from_before_a_revocation_never_comes_back_after_onboarding_again() {
    let old = d0_with_grant(600, 3);
    let Record::Active(old_active) = &old else { panic!() };
    let gone = revoke_policy(&old, Origin::LocalHuman).unwrap();
    assert_eq!(gone, Record::Revoked { last_epoch: old_active.epoch });
    let again = onboard(&gone, Origin::LocalHuman, Mode::D1Standard).unwrap();
    let back = set_mode(&again, Origin::LocalHuman, Mode::D0NoAdditional, Some(BOTH_STEPS)).unwrap();
    let (Record::Active(a), Some(g)) = (&back, old_active.grant.clone()) else { panic!() };
    assert!(a.epoch > old_active.epoch, "the epoch only grows");
    // the old grant text, put back into the new record, is dead
    let forged = Record::Active(Active { grant: Some(g), ..a.clone() });
    assert_eq!(denied(&decide(&forged, &req("synthetic-hello", Op::Install, T0 + 1, NONE))), Deny::NeedsNativeConfirmation);
    assert_eq!(revoke_policy(&Record::Corrupt, Origin::LocalHuman), Err(Refusal::PolicyUnusable));
}
