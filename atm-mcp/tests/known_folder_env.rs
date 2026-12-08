//! S2-C2 evidence on Windows: the reader's base comes from `SHGetKnownFolderPath`. Review run 48075510495 REFUTED the first design claim:
//! the process environment (`LOCALAPPDATA` / `USERPROFILE`) DOES move that base (`decoy_seen=true`). So the host that starts the server
//! decides which folder is read, exactly like the desktop's own resolution. This test now pins the property that matters: a redirected
//! base still goes through every check, so a decoy folder that is not owner-only is refused and its file is never returned.
//! Own test binary because it changes the environment.

#[cfg(windows)]
#[test]
fn a_redirected_windows_base_still_passes_every_check() {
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
    assert!(!decoy_read, "the decoy file in a folder that is not owner-only must never be returned");
    if decoy_seen {
        assert_eq!(result, Err(atm_mcp::snapshot_reader::ReadFailure::FolderNotOwnerOnly));
    }
}
