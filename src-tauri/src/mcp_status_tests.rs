//! RT-07: the pure status record builder, its closed codes, and the boundaries of the write (review B1).

use crate::managed_fs::Dir;
use crate::mcp_snapshot::{EvidenceFile, Slot, SNAPSHOT_FILE, STATUS_FILE};
use crate::mcp_status::{build, closed_code, publish, BuildError, StatusInput, StatusWrite, Target, STATUS_CODES};
use std::{fs, path::Path};

/// 2026-12-08T20:00:00Z, the time in the pinned fixtures.
const RECORDED: i64 = 1_796_760_000;

fn input(outcome: &'static str) -> StatusInput {
    StatusInput {
        proposal_digest: "a".repeat(64),
        catalog_id: "synthetic-hello".to_string(),
        operation: "INSTALL",
        plan_reference: "b".repeat(64),
        tool_version: "1.0.0".to_string(),
        recipe_digest: "d".repeat(64),
        artifact_digest: "e".repeat(64),
        effects_digest: "f".repeat(64),
        operation_id: "0123456789abcdef".repeat(2),
        outcome,
        code: None,
        rollback_status: None,
        receipt_digest: None,
        audit_recorded: true,
    }
}

fn completed() -> StatusInput {
    StatusInput { receipt_digest: Some("0123456789abcdef".repeat(4)), ..input("COMPLETED") }
}

fn refused() -> StatusInput {
    StatusInput { code: Some("preview_stale"), ..input("REFUSED") }
}

fn failed() -> StatusInput {
    StatusInput { operation: "REMOVE", code: Some("fs_io"), rollback_status: Some("restored"), audit_recorded: false, ..input("FAILED") }
}

#[test]
fn rt07_status_bytes_equal_the_pinned_fixtures() {
    // the MCP validator (`atm-mcp/tests/status.rs`) is tested with exactly these bytes
    let pinned: [(&str, StatusInput, &[u8]); 3] = [
        ("completed", completed(), include_bytes!("../../atm-mcp/tests/fixtures/proposal-status/completed.json")),
        ("refused", refused(), include_bytes!("../../atm-mcp/tests/fixtures/proposal-status/refused.json")),
        ("failed", failed(), include_bytes!("../../atm-mcp/tests/fixtures/proposal-status/failed.json")),
    ];
    for (name, i, bytes) in pinned {
        let built = build(&i, RECORDED).unwrap();
        assert_eq!(built, bytes, "{name}: {}", String::from_utf8_lossy(&built));
    }
}

#[test]
fn rt07_the_builder_refuses_every_field_that_the_validator_would_refuse() {
    let bad: Vec<(&str, StatusInput)> = vec![
        ("upper-case hex", StatusInput { plan_reference: "B".repeat(64), ..completed() }),
        ("short selector", StatusInput { proposal_digest: "a".repeat(63), ..completed() }),
        ("catalog id", StatusInput { catalog_id: "../x".to_string(), ..completed() }),
        ("version text", StatusInput { tool_version: "1.0 beta".to_string(), ..completed() }),
        ("operation", StatusInput { operation: "UPDATE", ..completed() }),
        ("outcome", StatusInput { outcome: "APPROVED", ..completed() }),
        ("open code", StatusInput { code: Some("see_c_users"), ..refused() }),
        ("rollback", StatusInput { rollback_status: Some("maybe"), ..failed() }),
        ("receipt on refusal", StatusInput { receipt_digest: Some("0".repeat(64)), ..refused() }),
        ("no receipt on completion", StatusInput { receipt_digest: None, ..completed() }),
        ("operation id", StatusInput { operation_id: "0".repeat(31), ..completed() }),
    ];
    for (what, i) in bad {
        assert_eq!(build(&i, RECORDED), Err(BuildError::FieldInvalid), "{what}");
    }
    assert_eq!(build(&completed(), 0), Err(BuildError::TimeOutOfRange));
    assert_eq!(build(&completed(), i64::MAX), Err(BuildError::TimeOutOfRange));
}

#[test]
fn rt07_desktop_codes_become_closed_codes() {
    assert_eq!(closed_code("preview_stale"), "preview_stale");
    assert_eq!(closed_code("Busy"), "busy");
    assert_eq!(closed_code("installed_identity_unprovable"), "installed_state_mismatch");
    assert_eq!(closed_code("pointer_unreadable"), "installed_state_mismatch");
    assert_eq!(closed_code("root_not_owner_only"), "root_state_unexpected");
    assert_eq!(closed_code("fs_cross_device"), "fs_other");
    assert_eq!(closed_code("pilot_window_closed"), "pilot_other");
    assert_eq!(closed_code("C:/Users/someone"), "other");
    for c in STATUS_CODES {
        assert_eq!(closed_code(c), c);
        assert!(!c.is_empty() && c.len() <= 64 && c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'));
    }
    let mut sorted = STATUS_CODES.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), STATUS_CODES.len(), "no duplicates");
}

#[test]
fn rt07_without_a_target_nothing_is_written() {
    assert_eq!(publish(None, b"{}"), StatusWrite::NotWrittenInThisBuild);
}

#[test]
fn rt07_the_status_file_is_the_second_closed_name_in_the_same_folder() {
    assert_eq!(EvidenceFile::CheckpointSnapshot.name(), SNAPSHOT_FILE);
    assert_eq!(EvidenceFile::ProposalStatus.name(), STATUS_FILE);
    assert!(crate::managed_fs::valid_name(STATUS_FILE));
    assert_ne!(SNAPSHOT_FILE, STATUS_FILE);
}

#[test]
fn rt07_create_only_never_replaces_or_deletes() {
    let tmp = tempfile::tempdir().unwrap();
    let anchor = tmp.path().canonicalize().unwrap();
    let target = Target::bound(Dir::open_anchor(&anchor).unwrap(), Slot::CreateOnly);
    let first = build(&completed(), RECORDED).unwrap();
    assert_eq!(publish(Some(&target), &first), StatusWrite::Written);
    let file = anchor.join("mcp-evidence").join(STATUS_FILE);
    assert_eq!(fs::read(&file).unwrap(), first);
    // a second create-only write is refused and changes nothing
    let second = build(&refused(), RECORDED).unwrap();
    assert_eq!(publish(Some(&target), &second), StatusWrite::NotWritten);
    assert_eq!(fs::read(&file).unwrap(), first, "the existing file is unchanged");
    let names: Vec<String> =
        fs::read_dir(anchor.join("mcp-evidence")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, [STATUS_FILE], "no staging or moved-aside file remains");
    // the ordinary slot replaces exactly the checked file
    let replace = Target::bound(Dir::open_anchor(&anchor).unwrap(), Slot::ReplaceOwn);
    assert_eq!(publish(Some(&replace), &second), StatusWrite::Written);
    assert_eq!(fs::read(&file).unwrap(), second);
}

/// R3.3 (R31-01), cases 3 and 4 at the production write boundary: the target holds the OPEN application folder. The folder is moved away and
/// a decoy takes its name (a substitution), then the original is put back (a restoration). The record must land in the folder that was
/// verified, never in the decoy. On Windows the OS refuses to rename a folder that has an open handle: that outcome is reported as
/// `PROTECTED_BY_OS` and the substitution is NOT claimed to have run (the same write still has to land in the verified folder).
#[test]
fn r3_3_the_status_record_goes_through_the_open_handle_and_never_through_the_name() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let app = base.join("app");
    let aside = base.join("app-original");
    fs::create_dir(&app).unwrap();
    let target = Target::bound(Dir::open_anchor(&app).unwrap(), Slot::CreateOnly);
    let substituted = fs::rename(&app, &aside).is_ok() && fs::create_dir(&app).is_ok();
    let bytes = build(&completed(), RECORDED).unwrap();
    assert_eq!(publish(Some(&target), &bytes), StatusWrite::Written);
    let original = if substituted { &aside } else { &app };
    assert_eq!(fs::read(original.join("mcp-evidence").join(STATUS_FILE)).unwrap(), bytes, "the record is in the verified folder");
    if substituted {
        assert!(!app.join("mcp-evidence").exists(), "the decoy at the name received nothing");
        // restoration: the decoy leaves, the original comes back; the record is exactly where it was written
        fs::rename(&app, base.join("decoy")).unwrap();
        fs::rename(&aside, &app).unwrap();
        assert_eq!(fs::read(app.join("mcp-evidence").join(STATUS_FILE)).unwrap(), bytes);
        assert!(!base.join("decoy").join("mcp-evidence").exists());
        println!("SUBSTITUTION_EXERCISED r3_3_the_status_record_goes_through_the_open_handle");
    } else {
        println!(
            "PROTECTED_BY_OS r3_3_the_status_record_goes_through_the_open_handle (the OS refused the rename; the substitution did NOT run)"
        );
    }
}

/// R3.3: the publication core has no path to open. A target can only be built from a handle, and the production function never calls the
/// anchor walk (a source check on the production part of `mcp_status.rs`).
#[test]
fn r3_3_the_publication_core_opens_no_path() {
    let src = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/mcp_status.rs")).unwrap();
    let publish_fn = src.split("pub fn publish(").nth(1).unwrap().split("\n}\n").next().unwrap();
    assert!(!publish_fn.contains("open_anchor") && !publish_fn.contains("PathBuf") && !publish_fn.contains("Path::"), "{publish_fn}");
    let target = src.split("pub struct Target {").nth(1).unwrap().split("\n}\n").next().unwrap();
    assert!(target.contains("Mutex<Dir>") && !target.contains("PathBuf"), "{target}");
    assert_eq!(src.matches("Target { anchor").count(), 1, "the one constructor `Target::bound` is the only place that builds a target");
}

#[test]
fn rt07_the_status_write_exists_in_test_builds_only() {
    // review B1: the only way to name a target is a test-only field; every other build compiles the target to `None`
    let source = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/install_flow.rs")).unwrap();
    let field = "    #[cfg(test)]\n    pub(crate) mcp_status_target: Option<crate::mcp_status::Target>,";
    assert_eq!(source.matches(field).count(), 1, "the target field is test-only");
    assert_eq!(source.matches("mcp_status_target:").count(), 2, "declared once, initialized once (to None)");
    assert!(source.contains("            mcp_status_target: None,"));
    let getter = source.split("fn mcp_status_target(&self)").nth(1).unwrap();
    let getter = &getter[..getter.find("\n    }\n").unwrap()];
    assert!(getter.contains("#[cfg(not(test))]\n        {\n            None\n        }"), "{getter}");
    // nothing else in the crate builds a target or calls the writer of the second file
    for entry in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap() {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.extension().is_none_or(|e| e != "rs") || file.ends_with("_tests.rs") || file == "mcp_status.rs" {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("Target { anchor"), "{file} builds a status target");
        // mcp_snapshot.rs is the writer itself: it defines the slot and the file selector
        if file != "mcp_snapshot.rs" {
            assert!(!text.contains("Slot::CreateOnly"), "{file} names the create-only slot");
            assert!(!text.contains("EvidenceFile::ProposalStatus"), "{file} names the status file");
        }
    }
}

#[test]
fn t7_the_writer_refuses_a_completed_record_that_reports_a_rollback_that_ran() {
    for outcome in ["COMPLETED", "ALREADY_APPLIED"] {
        // only COMPLETED carries a receipt digest (the writer requires it there and refuses it elsewhere)
        let receipt = if outcome == "COMPLETED" { completed().receipt_digest } else { None };
        for bad in ["restored", "partial", "failed"] {
            let i = StatusInput { rollback_status: Some(bad), receipt_digest: receipt.clone(), ..input(outcome) };
            assert!(build(&i, RECORDED).is_err(), "{outcome} with rollback {bad} must be refused");
        }
        let i = StatusInput { rollback_status: Some("not_needed"), receipt_digest: receipt.clone(), ..input(outcome) };
        assert!(build(&i, RECORDED).is_ok(), "{outcome} with not_needed is consistent");
    }
    assert!(build(&failed(), RECORDED).is_ok(), "a FAILED record may report a restored rollback");
}
