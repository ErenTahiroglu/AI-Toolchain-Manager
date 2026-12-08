//! RT-07 (owner decision 2026-12-08; review B2/M3): the write guard of the CI end-to-end steps. TEST BUILDS ONLY (`lib.rs`).
//!
//! The two CI-only steps (`e2e_export_writes_the_snapshot_for_the_mcp_reader`, `rt07_e2e_chain_2_desktop`) write ONE new file into the
//! REAL per-user application folder of the account that runs them, because the MCP server reads only that location (RT-02: no override).
//! The owner allowed this only on disposable GitHub-hosted runners, never on the owner's PC, and not with an environment variable as the
//! only boundary. So every condition below must hold, and [`e2e_anchor`] is a PURE function of injected facts (the unit test feeds
//! forged facts without changing this process's environment):
//!
//! 1. Explicit selection: the steps are `#[ignore]` and the workflow names them exactly.
//! 2. CI environment: `GITHUB_ACTIONS=true`, `RUNNER_ENVIRONMENT=github-hosted`, and `ATM_E2E_RUN_ID` equal to a non-empty, numeric
//!    `GITHUB_RUN_ID`. Any same-user program can set these; they only stop an accidental run.
//! 3. OS identity (THE BOUNDARY): the per-user base comes from the process token (Windows) or the user database (macOS), never from the
//!    environment (`evidence_location`), and it must be EXACTLY the hosted runner account's. On another account it refuses whatever the
//!    environment says. On the owner's PC the account is not `runneradmin` / `runner`.
//! 4. A hosted-image marker, checked read-only: the tool cache folder of the runner image. NOT independent of 3 (any Windows user can
//!    create `C:\hostedtoolcache`; on macOS it is inside the guarded home). It only adds a second, cheap refusal.
//!
//! What the caller must still do: write in the create-only slot mode (never replace), require the file to be absent before and `Written` /
//! `Created` after, and delete nothing (the writer removes only its own staging file, by verified identity). The runner is discarded
//! after the job.

use std::path::{Path, PathBuf};

/// The desktop identifier (`tauri.conf.json`); the application folder below the per-user base.
pub const APP_IDENTIFIER: &str = "com.erentahiroglu.aitoolchainmanager";

#[cfg(windows)]
pub const HOSTED_BASE: &str = r"C:\Users\runneradmin\AppData\Local";
#[cfg(windows)]
pub const HOSTED_TOOL_CACHE: &str = r"C:\hostedtoolcache\windows";
#[cfg(not(windows))]
pub const HOSTED_BASE: &str = "/Users/runner/Library/Application Support";
#[cfg(not(windows))]
pub const HOSTED_TOOL_CACHE: &str = "/Users/runner/hostedtoolcache";

/// Everything the guard decides on, injected.
#[derive(Debug, Clone)]
pub struct Facts<'a> {
    pub github_actions: Option<&'a str>,
    pub runner_environment: Option<&'a str>,
    pub github_run_id: Option<&'a str>,
    pub e2e_run_id: Option<&'a str>,
    /// `evidence_location::per_user_local_base()`: from the OS identity, not from the environment.
    pub per_user_base: Option<&'a Path>,
    pub tool_cache_present: bool,
}

fn same_path(a: &Path, b: &str) -> bool {
    if cfg!(windows) {
        a.as_os_str().to_string_lossy().eq_ignore_ascii_case(b)
    } else {
        a.as_os_str() == b
    }
}

/// The application folder to write into, or the fixed reason for refusing. No path is ever part of the reason.
pub fn e2e_anchor(f: &Facts) -> Result<PathBuf, &'static str> {
    if f.github_actions != Some("true") {
        return Err("E2E_GUARD_NOT_GITHUB_ACTIONS");
    }
    if f.runner_environment != Some("github-hosted") {
        return Err("E2E_GUARD_NOT_GITHUB_HOSTED");
    }
    let run = f.github_run_id.filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit())).ok_or("E2E_GUARD_NO_RUN_ID")?;
    if f.e2e_run_id != Some(run) {
        return Err("E2E_GUARD_RUN_ID_MISMATCH");
    }
    let base = f.per_user_base.ok_or("E2E_GUARD_NO_OS_BASE")?;
    if !same_path(base, HOSTED_BASE) {
        return Err("E2E_GUARD_NOT_THE_HOSTED_RUNNER_ACCOUNT");
    }
    if !f.tool_cache_present {
        return Err("E2E_GUARD_NO_HOSTED_IMAGE_MARKER");
    }
    Ok(base.join(APP_IDENTIFIER))
}

/// The guard on the real facts of this process. Panics with the fixed reason (no path) when any condition fails.
pub fn real_anchor_or_panic() -> PathBuf {
    let env = |k: &str| std::env::var(k).ok();
    let (ga, re, run, e2e) = (env("GITHUB_ACTIONS"), env("RUNNER_ENVIRONMENT"), env("GITHUB_RUN_ID"), env("ATM_E2E_RUN_ID"));
    let base = crate::evidence_location::per_user_local_base();
    let facts = Facts {
        github_actions: ga.as_deref(),
        runner_environment: re.as_deref(),
        github_run_id: run.as_deref(),
        e2e_run_id: e2e.as_deref(),
        per_user_base: base.as_deref(),
        tool_cache_present: Path::new(HOSTED_TOOL_CACHE).is_dir(),
    };
    match e2e_anchor(&facts) {
        Ok(anchor) => anchor,
        Err(reason) => panic!("{reason}"),
    }
}

/// Creates the application folder if it is missing (create, never replace). The base itself must already exist.
pub fn ensure_app_folder(anchor: &Path) {
    match std::fs::create_dir(anchor) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && anchor.is_dir() => {}
        Err(_) => panic!("E2E_GUARD_APP_FOLDER_UNAVAILABLE"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good(base: &Path) -> Facts<'_> {
        Facts {
            github_actions: Some("true"),
            runner_environment: Some("github-hosted"),
            github_run_id: Some("48149154309"),
            e2e_run_id: Some("48149154309"),
            per_user_base: Some(base),
            tool_cache_present: true,
        }
    }

    #[test]
    fn rt07_e2e_guard_refuses_this_host_and_forged_environments() {
        let hosted = PathBuf::from(HOSTED_BASE);
        assert_eq!(e2e_anchor(&good(&hosted)), Ok(hosted.join(APP_IDENTIFIER)), "the hosted runner facts pass");
        // a forged environment never passes on another account
        let other = if cfg!(windows) {
            PathBuf::from(r"C:\Users\someone\AppData\Local")
        } else {
            PathBuf::from("/Users/someone/Library/Application Support")
        };
        assert_eq!(e2e_anchor(&good(&other)), Err("E2E_GUARD_NOT_THE_HOSTED_RUNNER_ACCOUNT"));
        let cases: Vec<(Facts, &str)> = vec![
            (Facts { github_actions: None, ..good(&hosted) }, "E2E_GUARD_NOT_GITHUB_ACTIONS"),
            (Facts { github_actions: Some("1"), ..good(&hosted) }, "E2E_GUARD_NOT_GITHUB_ACTIONS"),
            (Facts { runner_environment: Some("self-hosted"), ..good(&hosted) }, "E2E_GUARD_NOT_GITHUB_HOSTED"),
            (Facts { github_run_id: Some(""), e2e_run_id: Some(""), ..good(&hosted) }, "E2E_GUARD_NO_RUN_ID"),
            (Facts { github_run_id: Some("12x"), e2e_run_id: Some("12x"), ..good(&hosted) }, "E2E_GUARD_NO_RUN_ID"),
            (Facts { e2e_run_id: Some("1"), ..good(&hosted) }, "E2E_GUARD_RUN_ID_MISMATCH"),
            (Facts { e2e_run_id: None, ..good(&hosted) }, "E2E_GUARD_RUN_ID_MISMATCH"),
            (Facts { per_user_base: None, ..good(&hosted) }, "E2E_GUARD_NO_OS_BASE"),
            (Facts { tool_cache_present: false, ..good(&hosted) }, "E2E_GUARD_NO_HOSTED_IMAGE_MARKER"),
        ];
        for (facts, reason) in cases {
            assert_eq!(e2e_anchor(&facts), Err(reason), "{facts:?}");
        }
        // THIS host: with a fully forged environment, only the hosted runner account itself can pass (on the owner's PC it refuses)
        let real = crate::evidence_location::per_user_local_base();
        let forged = Facts { per_user_base: real.as_deref(), ..good(&hosted) };
        let passes = e2e_anchor(&forged).is_ok();
        assert_eq!(passes, real.as_deref().is_some_and(|b| same_path(b, HOSTED_BASE)));
        println!("E2E_GUARD this_host_is_hosted_runner_account={passes}");
    }

    #[test]
    fn rt07_the_identifier_is_the_desktop_identifier() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        assert_eq!(conf["identifier"].as_str(), Some(APP_IDENTIFIER));
    }
}
