//! CR-04: the disposable-root rule for the CI end-to-end chain. Standard library only (no `crate::` items), so it is testable by itself.
//!
//! The chain (desktop export, MCP read, proposal, desktop confirmation, status read) writes ONLY below a root that the native test setup creates
//! fresh under the runner's temporary folder. It never writes to the runner's real application folder. The facts are injected so the
//! decision is a pure function. The hosted-runner facts here are an accidental-execution check, not the security boundary: the boundary is
//! that the workflow runs the step only on a GitHub-hosted runner and that every path below is inside the disposable root.
use std::path::{Component, Path, PathBuf};

/// The disposable root's final name must start with this text (the workflow creates `atm-e2e-<run id>`).
pub const ROOT_PREFIX: &str = "atm-e2e-";

#[derive(Debug, Clone)]
pub struct Facts<'a> {
    pub github_actions: Option<&'a str>,
    pub runner_environment: Option<&'a str>,
    /// `ATM_E2E_DISPOSABLE_ROOT`.
    pub root: Option<&'a Path>,
    /// `RUNNER_TEMP`.
    pub runner_temp: Option<&'a Path>,
    /// The real per-user base of this account (`evidence_location::per_user_local_base`). The root must not overlap it.
    pub native_base: Option<&'a Path>,
    /// The root exists, is a directory, and is neither a symbolic link nor a reparse point.
    pub root_is_plain_dir: bool,
    pub root_is_empty: bool,
}

/// Component list with a case fold on Windows, so `starts_with` is a component test and not a text prefix test.
pub(crate) fn parts(p: &Path) -> Vec<String> {
    p.components()
        .map(|c| {
            let s = c.as_os_str().to_string_lossy().into_owned();
            if cfg!(windows) {
                s.to_lowercase()
            } else {
                s
            }
        })
        .collect()
}

fn is_below(child: &[String], parent: &[String]) -> bool {
    child.len() > parent.len() && child[..parent.len()] == parent[..]
}

/// R3.3 (R31-01): the checks of [`disposable_root`] that need no existing folder: hosted-runner facts, absolute plain path, below the runner's
/// temporary folder, name, no overlap with the native folder. The CREATION step uses this alone (the root does not exist yet); every later
/// step proves the folder itself with handles (`e2e_guard::check_fixture`), so the facts `root_is_plain_dir` and `root_is_empty` are ignored.
pub fn disposable_root_path(f: &Facts) -> Result<PathBuf, &'static str> {
    if f.github_actions != Some("true") {
        return Err("E2E_GUARD_NOT_GITHUB_ACTIONS");
    }
    if f.runner_environment != Some("github-hosted") {
        return Err("E2E_GUARD_NOT_GITHUB_HOSTED");
    }
    let root = f.root.ok_or("E2E_GUARD_NO_DISPOSABLE_ROOT")?;
    if !root.is_absolute() {
        return Err("E2E_GUARD_ROOT_NOT_ABSOLUTE");
    }
    if root.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return Err("E2E_GUARD_ROOT_NOT_PLAIN");
    }
    let temp = f.runner_temp.filter(|t| t.is_absolute()).ok_or("E2E_GUARD_NO_RUNNER_TEMP")?;
    let (r, t) = (parts(root), parts(temp));
    if !is_below(&r, &t) {
        return Err("E2E_GUARD_ROOT_NOT_BELOW_RUNNER_TEMP");
    }
    let name_ok = root.file_name().map(|n| n.to_string_lossy().starts_with(ROOT_PREFIX)).unwrap_or(false);
    if !name_ok {
        return Err("E2E_GUARD_ROOT_NAME");
    }
    if let Some(native) = f.native_base {
        let n = parts(native);
        if r == n || is_below(&r, &n) || is_below(&n, &r) {
            return Err("E2E_GUARD_ROOT_OVERLAPS_THE_NATIVE_FOLDER");
        }
    }
    Ok(root.to_path_buf())
}

/// Returns the checked disposable root, or a fixed reason (no path in the text).
pub fn disposable_root(f: &Facts) -> Result<PathBuf, &'static str> {
    let root = disposable_root_path(f)?;
    if !f.root_is_plain_dir {
        return Err("E2E_GUARD_ROOT_NOT_A_PLAIN_DIRECTORY");
    }
    if !f.root_is_empty {
        return Err("E2E_GUARD_ROOT_NOT_EMPTY");
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\a\_temp")
        } else {
            PathBuf::from("/tmp/runner_temp")
        }
    }
    fn native() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\Users\runneradmin\AppData\Local")
        } else {
            PathBuf::from("/Users/runner/Library/Application Support")
        }
    }

    struct Case {
        root: PathBuf,
        temp: PathBuf,
        native: PathBuf,
    }
    fn case() -> Case {
        Case { root: temp().join("atm-e2e-123"), temp: temp(), native: native() }
    }
    fn facts(c: &Case) -> Facts<'_> {
        Facts {
            github_actions: Some("true"),
            runner_environment: Some("github-hosted"),
            root: Some(&c.root),
            runner_temp: Some(&c.temp),
            native_base: Some(&c.native),
            root_is_plain_dir: true,
            root_is_empty: true,
        }
    }

    #[test]
    fn a_fresh_root_below_the_runner_temp_passes() {
        let c = case();
        assert_eq!(disposable_root(&facts(&c)), Ok(c.root.clone()));
    }

    #[test]
    fn every_missing_or_wrong_fact_is_refused_with_its_own_reason() {
        let c = case();
        let f = || facts(&c);
        assert_eq!(disposable_root(&Facts { github_actions: None, ..f() }), Err("E2E_GUARD_NOT_GITHUB_ACTIONS"));
        assert_eq!(disposable_root(&Facts { github_actions: Some("1"), ..f() }), Err("E2E_GUARD_NOT_GITHUB_ACTIONS"));
        assert_eq!(disposable_root(&Facts { runner_environment: Some("self-hosted"), ..f() }), Err("E2E_GUARD_NOT_GITHUB_HOSTED"));
        assert_eq!(disposable_root(&Facts { root: None, ..f() }), Err("E2E_GUARD_NO_DISPOSABLE_ROOT"));
        assert_eq!(disposable_root(&Facts { runner_temp: None, ..f() }), Err("E2E_GUARD_NO_RUNNER_TEMP"));
        assert_eq!(disposable_root(&Facts { root_is_plain_dir: false, ..f() }), Err("E2E_GUARD_ROOT_NOT_A_PLAIN_DIRECTORY"));
        assert_eq!(disposable_root(&Facts { root_is_empty: false, ..f() }), Err("E2E_GUARD_ROOT_NOT_EMPTY"));
    }

    #[test]
    fn a_relative_or_dotted_root_is_refused() {
        let c = case();
        let rel = PathBuf::from("atm-e2e-1");
        assert_eq!(disposable_root(&Facts { root: Some(&rel), ..facts(&c) }), Err("E2E_GUARD_ROOT_NOT_ABSOLUTE"));
        let dotted = c.temp.join("x").join("..").join("atm-e2e-1");
        assert_eq!(disposable_root(&Facts { root: Some(&dotted), ..facts(&c) }), Err("E2E_GUARD_ROOT_NOT_PLAIN"));
    }

    #[test]
    fn the_runner_temp_itself_and_a_sibling_with_the_same_prefix_text_are_refused() {
        let c = case();
        assert_eq!(disposable_root(&Facts { root: Some(&c.temp), ..facts(&c) }), Err("E2E_GUARD_ROOT_NOT_BELOW_RUNNER_TEMP"));
        // `<temp>-evil/atm-e2e-1` starts with the same TEXT as the temp folder but is not below it
        let mut sibling = c.temp.clone().into_os_string();
        sibling.push("-evil");
        let evil = PathBuf::from(sibling).join("atm-e2e-1");
        assert_eq!(disposable_root(&Facts { root: Some(&evil), ..facts(&c) }), Err("E2E_GUARD_ROOT_NOT_BELOW_RUNNER_TEMP"));
        let elsewhere = native().join("atm-e2e-1");
        assert_eq!(disposable_root(&Facts { root: Some(&elsewhere), ..facts(&c) }), Err("E2E_GUARD_ROOT_NOT_BELOW_RUNNER_TEMP"));
    }

    #[test]
    fn the_root_name_must_carry_the_prefix() {
        let c = case();
        let bad = c.temp.join("scratch");
        assert_eq!(disposable_root(&Facts { root: Some(&bad), ..facts(&c) }), Err("E2E_GUARD_ROOT_NAME"));
    }

    #[test]
    fn a_root_that_overlaps_the_native_folder_is_refused_in_both_directions() {
        // the native base inside the temp area (a runner whose profile lives below its temp folder)
        let c = case();
        let inside = c.root.join("home");
        let n1 = Case { native: inside.clone(), ..case() };
        assert_eq!(disposable_root(&facts(&n1)), Err("E2E_GUARD_ROOT_OVERLAPS_THE_NATIVE_FOLDER"));
        // the root inside the native base
        let n2 = Case { native: c.temp.clone(), ..case() };
        assert_eq!(disposable_root(&facts(&n2)), Err("E2E_GUARD_ROOT_OVERLAPS_THE_NATIVE_FOLDER"));
        // equal
        let n3 = Case { native: c.root.clone(), ..case() };
        assert_eq!(disposable_root(&facts(&n3)), Err("E2E_GUARD_ROOT_OVERLAPS_THE_NATIVE_FOLDER"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_compares_folder_names_without_regard_to_case() {
        let c = case();
        let upper = PathBuf::from(r"C:\A\_TEMP\atm-e2e-9");
        assert_eq!(disposable_root(&Facts { root: Some(&upper), ..facts(&c) }), Ok(upper.clone()));
    }
}
