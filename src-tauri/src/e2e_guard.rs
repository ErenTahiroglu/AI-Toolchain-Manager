//! CR-04 / R3.2 (R31-01): guard for the CI end-to-end tests (test builds only).
//!
//! These tests write the synthetic evidence files. They write ONLY below a disposable root that the RUNNER creates fresh under the runner's
//! temporary folder (`ATM_E2E_DISPOSABLE_ROOT`). They never use the account's real application folder.
//!
//! What binds the lifecycle (R3.2):
//! * The identity is the NATIVE object identity (volume serial + file index on Windows, device + inode on macOS) read from the folder that
//!   the native anchor walk ACTUALLY OPENED (`Dir::open_anchor`: handle by handle from the volume root, a link, junction or other redirection
//!   in any ancestor is refused). It is not read from a path by text and it is not an inode-only shell `stat`.
//! * (Exception, stated: the production status write of chain step 2 opens the application folder again by path text. The guard checks the
//!   root BEFORE it and again right AFTER it; it cannot check inside that call.)
//! * Step 0 (`bind_root_or_panic`) opens the root, requires it to be EMPTY (measured through the handle), requires it to be the direct child
//!   `<RUNNER_TEMP>/<name>` on the same volume (the same object when opened through the already opened `RUNNER_TEMP` handle), and records the
//!   identity in a PIN file that lives OUTSIDE the root (create-only). Every later step (`reopen_anchor_or_panic`, `ensure_app_folder`,
//!   `assert_root_still_bound`) opens the root again, repeats the ancestor proof and compares the identity with the pin BEFORE it writes
//!   anything. A different plain directory at the same name (the root was replaced) or a changed ancestor is refused with a fixed reason.
//! * The application folder is created RELATIVE TO THE VERIFIED ROOT HANDLE, create-only and owner-only.
//! * This module never deletes anything. The hosted runner disposes of the root. No recursive removal exists here (a test scans this file).
//!
//! LIMITS (stated, not hidden): the pin file, the environment variables and the runner markers are scheduling safeguards, not attestation:
//! a program with the runner's rights can edit all of them. The production writer opens the application folder again by its path text, so the
//! guard brackets that call (check before, `assert_root_still_bound` after) and cannot make the production reopen itself handle-bound.

use crate::e2e_disposable::{disposable_root, parts, Facts};
use crate::managed_fs::{Dir, FsError, Identity};
use std::path::{Path, PathBuf};

/// The desktop identifier (`tauri.conf.json`); the application folder below the disposable root.
pub const APP_IDENTIFIER: &str = "com.erentahiroglu.aitoolchainmanager";

/// The first line of the pin file. A pin of another version is refused.
const PIN_HEADER: &str = "atm-e2e-root-pin-v1";

/// Windows: a reparse point (junction, mount point, symbolic link) is not a plain directory.
#[cfg(all(windows, test))]
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(all(not(windows), test))]
fn is_reparse_point(_meta: &std::fs::Metadata) -> bool {
    false
}

/// True when `p` exists, is a directory, and is neither a symbolic link nor (Windows) a reparse point such as a junction. Used by tests only:
/// the guard itself judges the folder it OPENED, not the path text.
#[cfg(test)]
fn is_plain_dir(p: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(p) else { return false };
    meta.is_dir() && !meta.file_type().is_symlink() && !is_reparse_point(&meta)
}

fn or_panic<T>(r: Result<T, &'static str>) -> T {
    r.unwrap_or_else(|reason| panic!("{reason}"))
}

/// Opens `root` through the native anchor walk and proves, with handles, that it is the direct child `<runner_temp>/<name>` on the same
/// volume: the child of the OPEN `runner_temp` folder with that name must be the same object as the opened root.
fn open_bound(root: &Path, runner_temp: &Path) -> Result<Dir, &'static str> {
    let dir = Dir::open_anchor(root).map_err(|_| "E2E_GUARD_ROOT_NOT_A_PLAIN_DIRECTORY")?;
    let temp = Dir::open_anchor(runner_temp).map_err(|_| "E2E_GUARD_RUNNER_TEMP_UNAVAILABLE")?;
    let name = root.file_name().and_then(|n| n.to_str()).ok_or("E2E_GUARD_ROOT_NAME")?;
    if root.parent().map(parts) != Some(parts(runner_temp)) {
        return Err("E2E_GUARD_ROOT_NOT_BELOW_RUNNER_TEMP");
    }
    let via_temp = temp.child(name).map_err(|_| "E2E_GUARD_ROOT_ANCESTOR_MISMATCH")?;
    if via_temp.identity() != dir.identity() || dir.identity().volume != temp.identity().volume {
        return Err("E2E_GUARD_ROOT_ANCESTOR_MISMATCH");
    }
    Ok(dir)
}

fn pin_text(id: Identity) -> String {
    format!("{PIN_HEADER} {:016x}:{:016x}\n", id.volume, id.object)
}

fn read_pin(pin: &Path) -> Result<Identity, &'static str> {
    let text = std::fs::read_to_string(pin).map_err(|_| "E2E_GUARD_PIN_MISSING")?;
    let rest = text.strip_prefix(PIN_HEADER).and_then(|r| r.strip_prefix(' ')).ok_or("E2E_GUARD_PIN_INVALID")?;
    let (v, o) = rest.trim_end().split_once(':').ok_or("E2E_GUARD_PIN_INVALID")?;
    let hex = |s: &str| {
        if s.len() == 16 {
            u64::from_str_radix(s, 16).map_err(|_| "E2E_GUARD_PIN_INVALID")
        } else {
            Err("E2E_GUARD_PIN_INVALID")
        }
    };
    Ok(Identity { volume: hex(v)?, object: hex(o)? })
}

/// Step 0. Opens the root, requires it to be empty and bound to `runner_temp`, and records its native identity in `pin` (create-only, outside
/// the root). Nothing is written before every check has passed. Returns the opened root.
pub fn bind_root(root: &Path, runner_temp: &Path, pin: &Path) -> Result<Dir, &'static str> {
    if !pin.is_absolute() || parts(pin).starts_with(&parts(root)) {
        return Err("E2E_GUARD_PIN_INSIDE_ROOT");
    }
    let dir = open_bound(root, runner_temp)?;
    if !dir.list().map_err(|_| "E2E_GUARD_ROOT_NOT_EMPTY")?.is_empty() {
        return Err("E2E_GUARD_ROOT_NOT_EMPTY");
    }
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(pin).map_err(|_| "E2E_GUARD_PIN_NOT_CREATED")?;
    f.write_all(pin_text(dir.identity()).as_bytes()).and_then(|_| f.sync_all()).map_err(|_| "E2E_GUARD_PIN_NOT_CREATED")?;
    Ok(dir)
}

/// Every later step. Opens the root again, repeats the ancestor proof and compares the native identity with the pin. A replaced root (a
/// different plain directory under the same name), a redirected ancestor and an unreadable pin are all refused. Writes nothing.
pub fn check_root(root: &Path, runner_temp: &Path, pin: &Path) -> Result<Dir, &'static str> {
    let recorded = read_pin(pin)?;
    let dir = open_bound(root, runner_temp)?;
    if dir.identity() != recorded {
        return Err("E2E_GUARD_ROOT_IDENTITY_MISMATCH");
    }
    Ok(dir)
}

struct EnvPaths {
    root: PathBuf,
    temp: PathBuf,
    pin: PathBuf,
}

/// The accidental-execution check (hosted runner, root name, no overlap with the native folder) on the real facts, with the root measured
/// through an opened handle. Panics with a fixed reason (no path).
fn env_paths(measure_empty: bool) -> EnvPaths {
    let env = |k: &str| std::env::var(k).ok();
    let (ga, re) = (env("GITHUB_ACTIONS"), env("RUNNER_ENVIRONMENT"));
    let root_env = std::env::var_os("ATM_E2E_DISPOSABLE_ROOT").map(PathBuf::from);
    let temp_env = std::env::var_os("RUNNER_TEMP").map(PathBuf::from);
    let pin = std::env::var_os("ATM_E2E_ROOT_PIN").map(PathBuf::from).unwrap_or_else(|| panic!("E2E_GUARD_NO_PIN_ENV"));
    let native = crate::evidence_location::per_user_local_base();
    let opened = root_env.as_deref().and_then(|r| Dir::open_anchor(r).ok());
    let empty = !measure_empty || opened.as_ref().and_then(|d| d.list().ok()).is_some_and(|l| l.is_empty());
    let facts = Facts {
        github_actions: ga.as_deref(),
        runner_environment: re.as_deref(),
        root: root_env.as_deref(),
        runner_temp: temp_env.as_deref(),
        native_base: native.as_deref(),
        root_is_plain_dir: opened.is_some(),
        root_is_empty: empty,
    };
    let root = or_panic(disposable_root(&facts));
    EnvPaths { root, temp: temp_env.unwrap_or_default(), pin }
}

/// Step 0 on the real facts: binds the runner-created root and records its identity. Returns the application folder path inside it (not
/// created yet). Panics with a fixed reason when any condition fails.
pub fn bind_root_or_panic() -> PathBuf {
    let p = env_paths(true);
    let _bound: Dir = or_panic(bind_root(&p.root, &p.temp, &p.pin));
    p.root.join(APP_IDENTIFIER)
}

/// Every later step on the real facts: the root must still be the bound object. Returns the verified root and its application folder path.
fn verified_root() -> (Dir, PathBuf) {
    let p = env_paths(false);
    let dir = or_panic(check_root(&p.root, &p.temp, &p.pin));
    (dir, p.root.join(APP_IDENTIFIER))
}

/// The disposable root the chain shares between its steps, after the bind step. Panics (before anything is written) unless the root is still
/// the object that step 0 recorded.
pub fn reopen_anchor_or_panic() -> PathBuf {
    verified_root().1
}

/// Final / bracketing check: the root is STILL the bound object. Used after a write by the production code and at the end of the chain.
pub fn assert_root_still_bound() {
    let _ = verified_root();
}

/// Creates (or adopts) the application folder RELATIVE TO THE GIVEN VERIFIED ROOT HANDLE, create-only and owner-only, then reads it back.
/// A folder that already exists (an earlier step of the same chain) is accepted only when it opens without following a link and is
/// owner-only for this user; it is never replaced or deleted.
fn adopt_or_create_app_folder(root: &Dir) -> Dir {
    match root.create_owner_only_child(APP_IDENTIFIER) {
        Ok(d) => d,
        Err(FsError::Exists) => {
            let existing = root.child(APP_IDENTIFIER).unwrap_or_else(|_| panic!("E2E_GUARD_APP_FOLDER_UNAVAILABLE"));
            assert!(existing.is_owner_only(), "E2E_GUARD_APP_FOLDER_NOT_OURS");
            existing
        }
        Err(_) => panic!("E2E_GUARD_APP_FOLDER_UNAVAILABLE"),
    }
}

/// R2-04 / R3.2: the application folder inside the BOUND root. The root is verified first (identity, ancestors); nothing is created when the
/// check fails. The creation uses no path text: its parent is the verified handle and its name is one constant component.
pub fn ensure_app_folder(anchor: &Path) -> Dir {
    assert_eq!(anchor.file_name().and_then(|n| n.to_str()), Some(APP_IDENTIFIER), "E2E_GUARD_APP_FOLDER_NAME");
    let (root, expected) = verified_root();
    assert_eq!(parts(anchor), parts(&expected), "E2E_GUARD_APP_FOLDER_NOT_IN_ROOT");
    adopt_or_create_app_folder(&root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rt07_the_identifier_is_the_desktop_identifier() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        assert_eq!(conf["identifier"].as_str(), Some(APP_IDENTIFIER));
    }

    #[test]
    fn cr04_this_host_refuses_without_a_disposable_root() {
        // On any ordinary machine the environment has no disposable root and no GitHub facts: every guard entry must refuse.
        if std::env::var_os("ATM_E2E_DISPOSABLE_ROOT").is_none() {
            assert!(std::panic::catch_unwind(bind_root_or_panic).is_err(), "bind refuses without a disposable root");
            assert!(std::panic::catch_unwind(reopen_anchor_or_panic).is_err(), "reopen refuses without a disposable root");
            assert!(std::panic::catch_unwind(assert_root_still_bound).is_err(), "the final check refuses without a disposable root");
        }
    }

    /// A disposable fixture that imitates the hosted layout: `temp` (the "runner temp"), `temp/atm-e2e-77` (the runner-created root), and a
    /// pin file in a SEPARATE folder outside the root. Test fixtures only; nothing outside them is touched.
    struct Fixture {
        temp: PathBuf,
        root: PathBuf,
        pin: PathBuf,
        pin_dir: PathBuf,
    }

    fn fresh(label: &str) -> PathBuf {
        // canonical: on macOS the temporary folder is below a symbolic link (`/var`), which the native anchor walk refuses by design
        let base = std::env::temp_dir().canonicalize().unwrap();
        let dir = base.join(format!("atm-r32-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fixture(label: &str) -> Fixture {
        let temp = fresh(label);
        let root = temp.join("atm-e2e-77");
        fs::create_dir(&root).unwrap();
        let pin_dir = fresh(&format!("{label}-pin"));
        let pin = pin_dir.join("root.pin");
        Fixture { temp, root, pin, pin_dir }
    }

    impl Fixture {
        fn bind(&self) -> Result<Dir, &'static str> {
            bind_root(&self.root, &self.temp, &self.pin)
        }
        fn check(&self) -> Result<Dir, &'static str> {
            check_root(&self.root, &self.temp, &self.pin)
        }
        /// What the "other program" does: moves the real root away and puts a DIFFERENT plain directory under the same name.
        fn replace_root(&self) {
            fs::rename(&self.root, self.temp.join("moved-away")).unwrap();
            fs::create_dir(&self.root).unwrap();
        }
        fn dispose(self) {
            let _ = fs::remove_dir_all(&self.temp);
            let _ = fs::remove_dir_all(&self.pin_dir);
        }
    }

    fn entries(p: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(p).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[cfg(unix)]
    fn dir_link(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    fn dir_link(target: &Path, link: &Path) -> bool {
        std::os::windows::fs::symlink_dir(target, link).is_ok()
    }

    /// R31-01 happy path: bind records the NATIVE identity of the opened root (not a shell inode); every later check returns the same object;
    /// the application folder is created through the verified handle, owner-only, and a second call adopts it.
    #[test]
    fn r3_2_the_happy_path_binds_checks_and_creates_through_the_verified_handle() {
        let f = fixture("happy");
        let bound = f.bind().expect("bind");
        let id = bound.identity();
        assert_eq!(read_pin(&f.pin), Ok(id), "the pin holds the identity of the object that was opened");
        assert!(fs::read_to_string(&f.pin).unwrap().starts_with(PIN_HEADER));
        let again = f.check().expect("the same root is accepted at every later step");
        assert_eq!(again.identity(), id);
        let app = adopt_or_create_app_folder(&again);
        assert!(app.is_owner_only());
        let second = adopt_or_create_app_folder(&f.check().unwrap());
        assert_eq!(second.identity(), app.identity(), "the second step adopts the folder of the first");
        assert_eq!(entries(&f.root), [APP_IDENTIFIER]);
        f.dispose();
    }

    /// R31-01: the root was REPLACED by a different plain directory between bind and the desktop write. The check refuses with a fixed reason
    /// and nothing is created in the replacement.
    #[test]
    fn r3_2_a_replaced_root_is_refused_before_any_write() {
        let f = fixture("replaced");
        f.bind().unwrap();
        f.replace_root();
        assert_eq!(f.check().err(), Some("E2E_GUARD_ROOT_IDENTITY_MISMATCH"));
        assert!(entries(&f.root).is_empty(), "no application folder was created in the replacement");
        f.dispose();
    }

    /// R31-01: identity mismatch BEFORE the desktop write. The pin names another object than the root that is opened now (a wrong pin). The
    /// refusal comes before the application folder exists.
    #[test]
    fn r3_2_an_identity_mismatch_before_the_desktop_write_creates_nothing() {
        let f = fixture("mismatch");
        let bound = f.bind().unwrap();
        let other = Identity { volume: bound.identity().volume, object: bound.identity().object.wrapping_add(1) };
        fs::write(&f.pin, pin_text(other)).unwrap();
        assert_eq!(f.check().err(), Some("E2E_GUARD_ROOT_IDENTITY_MISMATCH"));
        assert!(entries(&f.root).is_empty());
        f.dispose();
    }

    /// R31-01: mismatch BETWEEN stages. Stage 1 (export) wrote its snapshot; then the root is replaced; stage 2 (desktop write) is refused and
    /// the later final check refuses too. The files of the first stage stay where they are (in the moved-away folder), the replacement stays empty.
    #[test]
    fn r3_2_a_mismatch_between_stages_is_refused_and_earlier_files_are_preserved() {
        let f = fixture("between");
        f.bind().unwrap();
        {
            // stage 1 writes through the verified handle; every handle is closed before the "other program" moves the root (Windows refuses
            // to rename a folder that has open handles)
            let app = adopt_or_create_app_folder(&f.check().unwrap());
            let mut file = app.create_file("stage-one.json").unwrap();
            file.write_all(b"first stage").unwrap();
        }
        f.replace_root();
        assert_eq!(f.check().err(), Some("E2E_GUARD_ROOT_IDENTITY_MISMATCH"), "stage 2 refuses");
        assert!(entries(&f.root).is_empty(), "stage 2 wrote nothing into the replacement");
        assert_eq!(fs::read(f.temp.join("moved-away").join(APP_IDENTIFIER).join("stage-one.json")).unwrap(), b"first stage");
        f.dispose();
    }

    /// R31-01: a redirected ANCESTOR. The "runner temp" is a link to the real folder, so the root is reached through a link. The native walk
    /// refuses it, for bind and for every later check, and nothing is created through the link.
    #[test]
    fn r3_2_a_redirected_ancestor_is_refused() {
        let real = fresh("redir-real");
        let holder = fresh("redir-holder");
        let link = holder.join("runner-temp-link");
        if !dir_link(&real, &link) {
            eprintln!("NOT_RUN: this account may not create directory links here");
            let _ = fs::remove_dir_all(&real);
            let _ = fs::remove_dir_all(&holder);
            return;
        }
        let root_in_real = real.join("atm-e2e-77");
        fs::create_dir(&root_in_real).unwrap();
        let pin_dir = fresh("redir-pin");
        let pin = pin_dir.join("root.pin");
        let through = link.join("atm-e2e-77");
        assert!(bind_root(&through, &link, &pin).is_err(), "a root reached through a link is refused at bind");
        assert!(!pin.exists(), "no pin was recorded");
        // a pin recorded for the real root does not make the redirected path acceptable
        bind_root(&root_in_real, &real, &pin).unwrap();
        assert!(check_root(&through, &link, &pin).is_err(), "a root reached through a link is refused at every later check");
        assert!(entries(&root_in_real).is_empty(), "nothing was created through the link");
        let _ = fs::remove_dir(&link).or_else(|_| fs::remove_file(&link));
        for d in [&real, &holder, &pin_dir] {
            let _ = fs::remove_dir_all(d);
        }
    }

    /// R31-01: the root must be the DIRECT child of the runner temp folder (ancestor constraint). A root deeper down, or in another folder, is
    /// refused at bind and no pin is written.
    #[test]
    fn r3_2_a_root_that_is_not_the_direct_child_of_the_runner_temp_is_refused() {
        let f = fixture("ancestor");
        let deeper = f.root.join("deeper");
        fs::create_dir(&deeper).unwrap();
        assert_eq!(bind_root(&deeper, &f.temp, &f.pin).err(), Some("E2E_GUARD_ROOT_NOT_BELOW_RUNNER_TEMP"));
        let elsewhere = fresh("ancestor-elsewhere");
        assert_eq!(bind_root(&elsewhere, &f.temp, &f.pin).err(), Some("E2E_GUARD_ROOT_NOT_BELOW_RUNNER_TEMP"));
        assert!(!f.pin.exists());
        let _ = fs::remove_dir_all(&elsewhere);
        f.dispose();
    }

    /// R31-01: a root that already holds something is not adopted (the runner creates it fresh), a pin that already exists is not overwritten,
    /// a pin inside the root is refused, and a missing or damaged pin refuses every later step.
    #[test]
    fn r3_2_bind_refuses_a_used_root_an_existing_pin_and_a_pin_inside_the_root() {
        let f = fixture("bind-refusals");
        fs::write(f.root.join("foreign.txt"), b"x").unwrap();
        assert_eq!(f.bind().err(), Some("E2E_GUARD_ROOT_NOT_EMPTY"));
        assert!(!f.pin.exists(), "nothing was recorded for a used root");
        fs::remove_file(f.root.join("foreign.txt")).unwrap();
        assert_eq!(bind_root(&f.root, &f.temp, &f.root.join("root.pin")).err(), Some("E2E_GUARD_PIN_INSIDE_ROOT"));
        assert!(entries(&f.root).is_empty(), "no pin was written into the root");
        f.bind().unwrap();
        assert_eq!(f.bind().err(), Some("E2E_GUARD_PIN_NOT_CREATED"), "the pin is create-only");
        fs::write(&f.pin, "damaged").unwrap();
        assert_eq!(f.check().err(), Some("E2E_GUARD_PIN_INVALID"));
        fs::remove_file(&f.pin).unwrap();
        assert_eq!(f.check().err(), Some("E2E_GUARD_PIN_MISSING"));
        f.dispose();
    }

    /// R31-01: unrelated descendants are preserved. Foreign entries in the root (and in the application folder) are never touched, listed or
    /// removed by any guard step, including the refusals.
    #[test]
    fn r3_2_unrelated_descendants_are_preserved() {
        let f = fixture("descendants");
        f.bind().unwrap();
        fs::write(f.root.join("foreign.txt"), b"keep me").unwrap();
        fs::create_dir(f.root.join("foreign-dir")).unwrap();
        fs::write(f.root.join("foreign-dir").join("inner.txt"), b"keep me too").unwrap();
        let _app = adopt_or_create_app_folder(&f.check().unwrap());
        let _ = f.check().unwrap();
        // a refusal also leaves everything as it is
        fs::write(&f.pin, pin_text(Identity { volume: 1, object: 2 })).unwrap();
        assert!(f.check().is_err());
        assert_eq!(fs::read(f.root.join("foreign.txt")).unwrap(), b"keep me");
        assert_eq!(fs::read(f.root.join("foreign-dir").join("inner.txt")).unwrap(), b"keep me too");
        assert_eq!(entries(&f.root), [APP_IDENTIFIER, "foreign-dir", "foreign.txt"]);
        f.dispose();
    }

    /// R2-04: an existing application folder that is not owner-only is not adopted (no later step may use it), and it is left alone.
    #[cfg(unix)]
    #[test]
    fn r2_04_an_existing_folder_that_is_not_owner_only_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let f = fixture("open");
        f.bind().unwrap();
        let anchor = f.root.join(APP_IDENTIFIER);
        fs::create_dir(&anchor).unwrap();
        fs::set_permissions(&anchor, fs::Permissions::from_mode(0o755)).unwrap();
        let root = f.check().unwrap();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| adopt_or_create_app_folder(&root)));
        assert!(r.is_err(), "a folder that others can use is refused");
        assert!(anchor.is_dir(), "and it is left alone");
        f.dispose();
    }

    /// R2-04: a link at the application folder name is refused, and what it points to is not touched.
    #[test]
    fn r2_04_a_link_at_the_app_folder_name_is_refused_and_its_target_is_untouched() {
        let f = fixture("namelink");
        let outside = fresh("namelink-outside");
        f.bind().unwrap();
        if !dir_link(&outside, &f.root.join(APP_IDENTIFIER)) {
            eprintln!("NOT_RUN: this account may not create directory links here");
            let _ = fs::remove_dir_all(&outside);
            f.dispose();
            return;
        }
        let root = f.check().unwrap();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| adopt_or_create_app_folder(&root)));
        assert!(r.is_err(), "a link at the name is refused");
        assert_eq!(entries(&outside).len(), 0, "nothing was created through the link");
        let _ = fs::remove_dir(f.root.join(APP_IDENTIFIER)).or_else(|_| fs::remove_file(f.root.join(APP_IDENTIFIER)));
        let _ = fs::remove_dir_all(&outside);
        f.dispose();
    }

    /// R3.2: the guard never deletes. The production part of this file (everything before the test module) has no removal call at all, and the
    /// shared CI stage has no recursive removal of the root. The runner disposes of the root.
    #[test]
    fn r3_2_there_is_no_application_directed_removal() {
        let src = include_str!("e2e_guard.rs");
        let production = src.split("#[cfg(test)]\nmod tests {").next().unwrap();
        for call in ["remove_dir_all", "remove_dir(", "remove_file(", ".remove_file_verified", "rm -rf", "fs::remove"] {
            assert!(!production.contains(call), "the guard must not contain `{call}`");
        }
        let script = include_str!("../../tools/ci_verify.sh");
        let stage = script.split("stage_e2e() {").nth(1).unwrap().split("\n}\n").next().unwrap();
        for call in ["rm -rf", "rm -r ", "removed=true", "Remove-Item"] {
            assert!(!stage.contains(call), "the e2e stage must not contain `{call}`");
        }
    }

    /// R3.2: the creation of the application folder is bound to the root handle. No path-text `create_dir` exists in the production part.
    #[test]
    fn r2_04_the_creation_is_bound_to_the_root_handle() {
        let src = include_str!("e2e_guard.rs");
        let production = src.split("#[cfg(test)]\nmod tests {").next().unwrap();
        let body = production.split("fn adopt_or_create_app_folder").nth(1).expect("the function").split("\n}\n").next().unwrap();
        assert!(body.contains("create_owner_only_child("));
        assert!(!production.contains("create_dir("), "no absolute-path creation after a separate check");
        let ensure = production.split("pub fn ensure_app_folder").nth(1).unwrap().split("\n}\n").next().unwrap();
        assert!(ensure.contains("verified_root()"), "the root is verified before anything is created");
        assert!(ensure.find("verified_root()").unwrap() < ensure.find("adopt_or_create_app_folder(").unwrap());
    }

    #[test]
    fn cr04_a_plain_directory_is_recognised_and_a_missing_one_is_not() {
        let dir = fresh("plain");
        assert!(is_plain_dir(&dir));
        assert!(!is_plain_dir(&dir.join("missing")));
        let _ = fs::remove_dir_all(&dir);
    }
}
