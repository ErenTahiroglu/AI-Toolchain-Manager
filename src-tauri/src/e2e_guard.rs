//! CR-04: guard for the CI end-to-end tests (test builds only).
//!
//! These tests write the synthetic evidence files. They write ONLY below a disposable root that the workflow creates fresh under the
//! runner's temporary folder (`ATM_E2E_DISPOSABLE_ROOT`). They never use the account's real application folder. The decision is the pure
//! function `e2e_disposable::disposable_root`; this file only gathers the real facts. The hosted-runner facts are an accidental-execution
//! check: the boundary is the workflow condition (GitHub-hosted runner only) plus the rule that every path is inside the disposable root.

use crate::e2e_disposable::{disposable_root, Facts};
use std::path::{Path, PathBuf};

/// The desktop identifier (`tauri.conf.json`); the application folder below the disposable root.
pub const APP_IDENTIFIER: &str = "com.erentahiroglu.aitoolchainmanager";

/// Windows: a reparse point (junction, mount point, symbolic link) is not a plain directory.
#[cfg(windows)]
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_meta: &std::fs::Metadata) -> bool {
    false
}

/// True when `p` exists, is a directory, and is neither a symbolic link nor (Windows) a reparse point such as a junction.
fn is_plain_dir(p: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(p) else { return false };
    meta.is_dir() && !meta.file_type().is_symlink() && !is_reparse_point(&meta)
}

/// The guard on the real facts of this process. Panics with the fixed reason (no path) when any condition fails. The anchor returned is the
/// application folder INSIDE the disposable root (not yet created: see `ensure_app_folder`).
pub fn disposable_anchor_or_panic() -> PathBuf {
    let env = |k: &str| std::env::var(k).ok();
    let (ga, re) = (env("GITHUB_ACTIONS"), env("RUNNER_ENVIRONMENT"));
    let root_env = std::env::var_os("ATM_E2E_DISPOSABLE_ROOT").map(PathBuf::from);
    let temp_env = std::env::var_os("RUNNER_TEMP").map(PathBuf::from);
    let native = crate::evidence_location::per_user_local_base();
    let plain = root_env.as_deref().is_some_and(is_plain_dir);
    let empty = plain && root_env.as_deref().and_then(|r| std::fs::read_dir(r).ok()).is_some_and(|mut d| d.next().is_none());
    let facts = Facts {
        github_actions: ga.as_deref(),
        runner_environment: re.as_deref(),
        root: root_env.as_deref(),
        runner_temp: temp_env.as_deref(),
        native_base: native.as_deref(),
        root_is_plain_dir: plain,
        root_is_empty: empty,
    };
    match disposable_root(&facts) {
        Ok(root) => root.join(APP_IDENTIFIER),
        Err(reason) => panic!("{reason}"),
    }
}

/// The disposable root the chain shares between its steps. Step 1 creates the application folder; later steps find it already present and
/// the root non-empty, so they use `reopen_anchor_or_panic`.
pub fn reopen_anchor_or_panic() -> PathBuf {
    let root = std::env::var_os("ATM_E2E_DISPOSABLE_ROOT").map(PathBuf::from).unwrap_or_default();
    assert!(is_plain_dir(&root), "E2E_GUARD_ROOT_NOT_A_PLAIN_DIRECTORY");
    let env = |k: &str| std::env::var(k).ok();
    let (ga, re) = (env("GITHUB_ACTIONS"), env("RUNNER_ENVIRONMENT"));
    let temp_env = std::env::var_os("RUNNER_TEMP").map(PathBuf::from);
    let native = crate::evidence_location::per_user_local_base();
    let facts = Facts {
        github_actions: ga.as_deref(),
        runner_environment: re.as_deref(),
        root: Some(&root),
        runner_temp: temp_env.as_deref(),
        native_base: native.as_deref(),
        root_is_plain_dir: true,
        root_is_empty: true, // a later step is allowed to find the files of the earlier steps
    };
    match disposable_root(&facts) {
        Ok(r) => r.join(APP_IDENTIFIER),
        Err(reason) => panic!("{reason}"),
    }
}

/// Creates the application folder inside the (already checked) disposable root. The parent must be a plain directory at this moment;
/// the folder is created, never replaced. Nothing outside the disposable root is touched.
pub fn ensure_app_folder(anchor: &Path) {
    let parent = anchor.parent().expect("E2E_GUARD_APP_FOLDER_NO_PARENT");
    assert!(is_plain_dir(parent), "E2E_GUARD_ROOT_NOT_A_PLAIN_DIRECTORY");
    match std::fs::create_dir(anchor) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && is_plain_dir(anchor) => {}
        Err(_) => panic!("E2E_GUARD_APP_FOLDER_UNAVAILABLE"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rt07_the_identifier_is_the_desktop_identifier() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        assert_eq!(conf["identifier"].as_str(), Some(APP_IDENTIFIER));
    }

    #[test]
    fn cr04_this_host_refuses_without_a_disposable_root() {
        // On any ordinary machine the environment has no disposable root and no GitHub facts: the guard must refuse.
        if std::env::var_os("ATM_E2E_DISPOSABLE_ROOT").is_none() {
            let r = std::panic::catch_unwind(disposable_anchor_or_panic);
            assert!(r.is_err(), "the guard must refuse when no disposable root is configured");
        }
    }

    #[test]
    fn cr04_a_plain_directory_is_recognised_and_a_missing_one_is_not() {
        let dir = std::env::temp_dir().join(format!("atm-guard-plain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(is_plain_dir(&dir));
        assert!(!is_plain_dir(&dir.join("missing")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
