//! S2-C2 evidence for one design claim (contract section 2): on Windows the reader's base comes from `SHGetKnownFolderPath`, and the
//! process environment (`LOCALAPPDATA`, `USERPROFILE`) does not move it. This is its own test binary because it changes the environment.
//! The result is printed as `KNOWN_FOLDER_ENV ...` either way; the assertion records the claim.

#[cfg(windows)]
#[test]
fn the_environment_does_not_move_the_windows_base() {
    use atm_mcp::snapshot_reader::{read_snapshot, APP_FOLDER, SNAPSHOT_DIR, SNAPSHOT_FILE};
    let tmp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    let text = tmp.to_string_lossy().to_string();
    let root = std::path::PathBuf::from(text.strip_prefix(r"\?\").unwrap_or(&text)).join(format!("atm-kf-{}", std::process::id()));
    let local = root.join("AppData").join("Local");
    let folder = local.join(APP_FOLDER).join(SNAPSHOT_DIR);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(SNAPSHOT_FILE), b"{\"decoy\":true}").unwrap();
    std::env::set_var("LOCALAPPDATA", &local);
    std::env::set_var("USERPROFILE", &root);
    let result = read_snapshot();
    let _ = std::fs::remove_dir_all(&root);
    let decoy_read = matches!(&result, Ok(b) if b.as_slice() == b"{\"decoy\":true}");
    let decoy_seen = decoy_read || matches!(result, Err(atm_mcp::snapshot_reader::ReadFailure::FolderNotOwnerOnly));
    println!("KNOWN_FOLDER_ENV decoy_seen={decoy_seen} result={:?}", result.as_ref().map(|b| b.len()));
    assert!(!decoy_seen, "the process environment moved the known-folder base");
}
