//! RT-02 evidence: the per-user base of the reader does NOT follow the process environment. History: review run 48075510495 showed
//! that `SHGetKnownFolderPath` with no token DID follow `LOCALAPPDATA`/`USERPROFILE`; the reader now asks with this process's token and
//! requires the result to lie below the token's profile folder (Windows), and uses the user database instead of `HOME` (macOS).
//! This test changes the environment of its own process and checks that the base stays the same. Own test binary for that reason.
//! It prints only booleans (no path).

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn the_per_user_base_does_not_follow_the_process_environment() {
    use atm_mcp::snapshot_reader::base_location;
    let before = base_location();
    println!("KNOWN_FOLDER_ENV base_resolved={}", before.is_some());
    assert!(before.is_some(), "the runner's own per-user base resolves");
    let decoy = std::env::temp_dir().join(format!("atm-kf-{}", std::process::id()));
    #[cfg(windows)]
    {
        std::env::set_var("LOCALAPPDATA", decoy.join("AppData").join("Local"));
        std::env::set_var("USERPROFILE", decoy.as_os_str());
        std::env::set_var("HOMEDRIVE", "Z:");
        std::env::set_var("HOMEPATH", r"\decoy");
    }
    #[cfg(target_os = "macos")]
    {
        std::env::set_var("HOME", decoy.as_os_str());
    }
    let after = base_location();
    println!("KNOWN_FOLDER_ENV same_after_env_change={}", before == after);
    assert_eq!(before, after, "the process environment moved the base");
    #[cfg(target_os = "macos")]
    assert!(after.unwrap().ends_with("Library/Application Support"));
}
