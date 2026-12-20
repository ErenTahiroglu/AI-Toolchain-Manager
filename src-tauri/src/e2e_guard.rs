//! CR-04: guard for the CI end-to-end tests (test builds only).
//!
//! These tests write the synthetic evidence files. They write ONLY below a disposable root that the workflow creates fresh under the
//! runner's temporary folder (`ATM_E2E_DISPOSABLE_ROOT`). They never use the account's real application folder. The decision is the pure
//! function `e2e_disposable::disposable_root`; this file only gathers the real facts. The hosted-runner facts are an accidental-execution
//! check: the boundary is the workflow condition (GitHub-hosted runner only) plus the rule that every path is inside the disposable root.

use crate::e2e_disposable::{disposable_root, Facts};
use crate::managed_fs::{Dir, FsError};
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

/// Creates the application folder inside the (already checked) disposable root (R2-04). The same native boundary as the production
/// writer is used: the root is opened as an anchor (the walk from the volume root, handle by handle, refuses a link, junction or other
/// redirection in ANY ancestor), and the application folder is created RELATIVE TO THAT OPEN HANDLE, create-only and owner-only, then
/// read back. The CREATION uses no path text: its parent is a handle and its name is one constant component.
///
/// LIMIT (R3.1, N6): the path text of the root IS resolved more than once overall. `disposable_anchor_or_panic` judges it lexically (pure
/// text rules; its `root_is_plain_dir` and `root_is_empty` facts are supplied as `true` by this caller, they are not measured there), and
/// `Dir::open_anchor` then walks the same text again. A plain directory that another program put at that path BETWEEN the two is not
/// detected; a link is. The root is a fresh folder of an ephemeral hosted job, and nothing outside it is touched.
///
/// A folder that already exists (an earlier step of the same chain) is accepted only when it opens without following a link and is
/// owner-only for this user; it is never replaced or deleted.
pub fn ensure_app_folder(anchor: &Path) {
    let parent = anchor.parent().expect("E2E_GUARD_APP_FOLDER_NO_PARENT");
    assert_eq!(anchor.file_name().and_then(|n| n.to_str()), Some(APP_IDENTIFIER), "E2E_GUARD_APP_FOLDER_NAME");
    let root = Dir::open_anchor(parent).unwrap_or_else(|_| panic!("E2E_GUARD_ROOT_NOT_A_PLAIN_DIRECTORY"));
    match root.create_owner_only_child(APP_IDENTIFIER) {
        Ok(_) => {}
        Err(FsError::Exists) => {
            let existing = root.child(APP_IDENTIFIER).unwrap_or_else(|_| panic!("E2E_GUARD_APP_FOLDER_UNAVAILABLE"));
            assert!(existing.is_owner_only(), "E2E_GUARD_APP_FOLDER_NOT_OURS");
        }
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

    fn fresh_root(label: &str) -> PathBuf {
        // canonical: on macOS the temporary folder is below a symbolic link (`/var`), which the native anchor walk refuses by design
        let base = std::env::temp_dir().canonicalize().unwrap();
        let root = base.join(format!("atm-r204-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[cfg(unix)]
    fn dir_link(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    fn dir_link(target: &Path, link: &Path) -> bool {
        std::os::windows::fs::symlink_dir(target, link).is_ok()
    }

    /// R2-04: the application folder is created through the root's handle, create-only and owner-only; a second call accepts it.
    #[test]
    fn r2_04_the_app_folder_is_created_owner_only_and_a_second_call_accepts_it() {
        let root = fresh_root("create");
        let anchor = root.join(APP_IDENTIFIER);
        ensure_app_folder(&anchor);
        assert!(is_plain_dir(&anchor));
        assert!(Dir::open_anchor(&root).unwrap().child(APP_IDENTIFIER).unwrap().is_owner_only());
        ensure_app_folder(&anchor); // an earlier step of the same chain created it
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// R2-04: an existing application folder that is not owner-only is not adopted (no later step may use it).
    #[cfg(unix)]
    #[test]
    fn r2_04_an_existing_folder_that_is_not_owner_only_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let root = fresh_root("open");
        let anchor = root.join(APP_IDENTIFIER);
        std::fs::create_dir(&anchor).unwrap();
        std::fs::set_permissions(&anchor, std::fs::Permissions::from_mode(0o755)).unwrap();
        let r = std::panic::catch_unwind(|| ensure_app_folder(&anchor));
        assert!(r.is_err(), "a folder that others can use is refused");
        assert!(anchor.is_dir(), "and it is left alone");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// R2-04: a link at the application folder name is refused, and what it points to is not touched.
    #[test]
    fn r2_04_a_link_at_the_app_folder_name_is_refused_and_its_target_is_untouched() {
        let root = fresh_root("namelink");
        let outside = fresh_root("namelink-outside");
        let anchor = root.join(APP_IDENTIFIER);
        if !dir_link(&outside, &anchor) {
            eprintln!("NOT_RUN: this account may not create directory links here");
            std::fs::remove_dir_all(&root).unwrap();
            std::fs::remove_dir_all(&outside).unwrap();
            return;
        }
        let r = std::panic::catch_unwind(|| ensure_app_folder(&anchor));
        assert!(r.is_err(), "a link at the name is refused");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "nothing was created through the link");
        let _ = std::fs::remove_dir(&anchor).or_else(|_| std::fs::remove_file(&anchor));
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    /// R2-04: a root that is itself a link (a redirected ancestor of the application folder) is refused, and its target is not touched.
    #[test]
    fn r2_04_a_redirected_root_is_refused_and_its_target_is_untouched() {
        let outside = fresh_root("rootlink-outside");
        let holder = fresh_root("rootlink-holder");
        let redirected = holder.join("atm-e2e-redirected");
        if !dir_link(&outside, &redirected) {
            eprintln!("NOT_RUN: this account may not create directory links here");
            std::fs::remove_dir_all(&holder).unwrap();
            std::fs::remove_dir_all(&outside).unwrap();
            return;
        }
        let anchor = redirected.join(APP_IDENTIFIER);
        let r = std::panic::catch_unwind(|| ensure_app_folder(&anchor));
        assert!(r.is_err(), "a redirected root is refused");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "nothing was created through the redirection");
        let _ = std::fs::remove_dir(&redirected).or_else(|_| std::fs::remove_file(&redirected));
        std::fs::remove_dir_all(&holder).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    /// R2-04: the creation goes through the open root handle. The source of `ensure_app_folder` has no path-text `create_dir`.
    #[test]
    fn r2_04_the_creation_is_bound_to_the_root_handle() {
        let src = include_str!("e2e_guard.rs");
        let body = src.split("pub fn ensure_app_folder").nth(1).expect("the function").split("\n}\n").next().unwrap();
        assert!(body.contains("Dir::open_anchor(") && body.contains("create_owner_only_child("));
        assert!(!body.contains("create_dir("), "no absolute-path creation after a separate check");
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
