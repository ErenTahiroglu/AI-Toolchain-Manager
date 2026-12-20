//! CR-04 / R3.2 / R3.3 (R31-01): guard for the CI end-to-end tests (test builds only).
//!
//! These tests write the synthetic evidence files. They write ONLY below a disposable root that THIS TEST SETUP creates fresh, through the
//! native handle API, below the runner's temporary folder (`ATM_E2E_DISPOSABLE_ROOT`, a path that must not exist yet). They never use the
//! account's real application folder.
//!
//! What binds the lifecycle (R3.3):
//! * NATIVE CREATION. Step 0 (`create_fixture_or_panic`) opens `RUNNER_TEMP` with the anchor walk (handle by handle from the volume root; a
//!   link, junction or other redirection in any ancestor is refused), creates the root as an owner-only child of THAT handle (create-only: an
//!   existing root, file or link is refused, never adopted), and creates the application folder as an owner-only child of the root handle.
//!   The identities are read from the handles of the objects this step created. The shell creates nothing.
//! * THE PIN. Both identities (root and application folder) are recorded create-only in a strict, versioned pin file OUTSIDE the root
//!   (`ATM_E2E_ROOT_PIN`, header `atm-e2e-fixture-pin-v2`). The identity is the NATIVE one (Windows: volume serial + file index of the open
//!   handle; macOS: `st_dev` + `st_ino`), never an inode-only value and never read from a path by text.
//! * EVERY LATER OPERATION consumes a verified handle, not a path:
//!   - `bound_app_or_panic` re-opens `RUNNER_TEMP` and the root with the anchor walk, compares the root identity with the pin, opens the
//!     application folder as a child of THAT root handle, compares its identity with the pin and requires it to be owner-only. The returned
//!     [`Dir`] is the handle the caller writes through: the export step passes it to the C1a snapshot writer (`write_file`), the desktop step puts it into
//!     `mcp_status::Target::bound` (the production status writer then writes through that handle and never opens a path).
//!   - `assert_fixture_still_bound` repeats the check at the end of a step and at the end of the chain.
//!   - The MCP reader side (`atm-mcp/tests/common/fixture_pin.rs`, `snapshot_reader::read_file_under_bound`) compares the same identities with
//!     the folders its own handle walk opened, and continues from those handles.
//! * This module never deletes anything. The hosted runner disposes of the root. No recursive removal exists here (a test scans this file).
//!
//! LIMITS (stated, not hidden): the pin file, the environment variables and the runner markers are accidental-execution and fixture-binding
//! safeguards, not attestation: a program with the runner's rights can edit all of them, and can write into the bound folders. The evidence
//! folder `mcp-evidence` is created by the writer RELATIVE TO the verified application-folder handle and is opened by the reader relative to
//! the verified application-folder handle; it has no pin of its own (it can only be created or replaced by a program that already holds write
//! access to the bound application folder).
//! macOS residual limit (EGM F1): `mkdirat` creates the folder and the writer then opens the NAME with `openat`, so on macOS the identity in the
//! pin is that of what the name resolved to a moment after creation (a same-user program that wins that microsecond race is not detected). On
//! Windows the creation call returns the handle of the created object itself.

use crate::e2e_disposable::{disposable_root_path, parts, Facts};
use crate::managed_fs::{Dir, FsError, Identity};
use std::path::{Path, PathBuf};

/// The desktop identifier (`tauri.conf.json`); the application folder below the disposable root.
pub const APP_IDENTIFIER: &str = "com.erentahiroglu.aitoolchainmanager";

/// The first line of the pin file. A pin of another version (including the R3.2 root-only pin) is refused.
const PIN_HEADER: &str = "atm-e2e-fixture-pin-v2";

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

/// The last component of `root` and proof that its parent is `runner_temp` by path parts (the handle proof comes after).
fn root_name<'a>(root: &'a Path, runner_temp: &Path) -> Result<&'a str, &'static str> {
    if root.parent().map(parts) != Some(parts(runner_temp)) {
        return Err("E2E_GUARD_ROOT_NOT_BELOW_RUNNER_TEMP");
    }
    root.file_name().and_then(|n| n.to_str()).ok_or("E2E_GUARD_ROOT_NAME")
}

/// Opens `runner_temp` with the native anchor walk (a redirected ancestor is refused).
fn open_runner_temp(runner_temp: &Path) -> Result<Dir, &'static str> {
    Dir::open_anchor(runner_temp).map_err(|_| "E2E_GUARD_RUNNER_TEMP_UNAVAILABLE")
}

/// Opens `root` through the native anchor walk and proves, with handles, that it is the direct child `<runner_temp>/<name>` on the same
/// volume: the child of the OPEN `runner_temp` folder with that name must be the same object as the opened root.
fn open_bound(root: &Path, runner_temp: &Path) -> Result<Dir, &'static str> {
    let dir = Dir::open_anchor(root).map_err(|_| "E2E_GUARD_ROOT_NOT_A_PLAIN_DIRECTORY")?;
    let temp = open_runner_temp(runner_temp)?;
    let name = root_name(root, runner_temp)?;
    let via_temp = temp.child(name).map_err(|_| "E2E_GUARD_ROOT_ANCESTOR_MISMATCH")?;
    if via_temp.identity() != dir.identity() || dir.identity().volume != temp.identity().volume {
        return Err("E2E_GUARD_ROOT_ANCESTOR_MISMATCH");
    }
    Ok(dir)
}

fn pin_text(root: Identity, app: Identity) -> String {
    format!("{PIN_HEADER}\nroot={:016x}:{:016x}\napp={:016x}:{:016x}\n", root.volume, root.object, app.volume, app.object)
}

fn parse_id(text: &str) -> Result<Identity, &'static str> {
    let (v, o) = text.split_once(':').ok_or("E2E_GUARD_PIN_INVALID")?;
    let hex = |s: &str| {
        if s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            u64::from_str_radix(s, 16).map_err(|_| "E2E_GUARD_PIN_INVALID")
        } else {
            Err("E2E_GUARD_PIN_INVALID")
        }
    };
    Ok(Identity { volume: hex(v)?, object: hex(o)? })
}

/// Strict: exactly three lines (header, `root=`, `app=`), lowercase hex, one final line feed. Returns (root, application folder).
fn parse_pin(text: &str) -> Result<(Identity, Identity), &'static str> {
    let body = text.strip_suffix('\n').ok_or("E2E_GUARD_PIN_INVALID")?;
    let lines: Vec<&str> = body.split('\n').collect();
    if lines.len() != 3 || lines[0] != PIN_HEADER {
        return Err("E2E_GUARD_PIN_INVALID");
    }
    let root = lines[1].strip_prefix("root=").ok_or("E2E_GUARD_PIN_INVALID")?;
    let app = lines[2].strip_prefix("app=").ok_or("E2E_GUARD_PIN_INVALID")?;
    Ok((parse_id(root)?, parse_id(app)?))
}

fn read_pin(pin: &Path) -> Result<(Identity, Identity), &'static str> {
    let text = std::fs::read_to_string(pin).map_err(|_| "E2E_GUARD_PIN_MISSING")?;
    parse_pin(&text)
}

/// Step 0. CREATES the disposable root and its application folder through native handles and records both identities.
///
/// Order: (1) the pin path must be absolute, outside the root and not yet present; (2) `runner_temp` is opened with the anchor walk; (3) the
/// root is created as an owner-only child of that handle (an existing entry of that name, whatever it is, is refused and left alone); (4) the
/// application folder is created as an owner-only child of the root handle; (5) the name must resolve, through the `runner_temp` handle, to the
/// very object that was created; (6) the pin is written create-only. Returns the root and the application folder handles.
pub fn create_fixture(root: &Path, runner_temp: &Path, pin: &Path) -> Result<(Dir, Dir), &'static str> {
    if !pin.is_absolute() || parts(pin).starts_with(&parts(root)) {
        return Err("E2E_GUARD_PIN_INSIDE_ROOT");
    }
    let name = root_name(root, runner_temp)?;
    if std::fs::symlink_metadata(pin).is_ok() {
        return Err("E2E_GUARD_PIN_ALREADY_EXISTS");
    }
    let temp = open_runner_temp(runner_temp)?;
    let root_dir = temp.create_owner_only_child(name).map_err(|e| match e {
        FsError::Exists => "E2E_GUARD_ROOT_ALREADY_EXISTS",
        _ => "E2E_GUARD_ROOT_NOT_CREATED",
    })?;
    let app = root_dir.create_owner_only_child(APP_IDENTIFIER).map_err(|_| "E2E_GUARD_APP_FOLDER_NOT_CREATED")?;
    let via_temp = temp.child(name).map_err(|_| "E2E_GUARD_ROOT_ANCESTOR_MISMATCH")?;
    if via_temp.identity() != root_dir.identity()
        || root_dir.identity().volume != temp.identity().volume
        || app.identity().volume != root_dir.identity().volume
    {
        return Err("E2E_GUARD_ROOT_ANCESTOR_MISMATCH");
    }
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(pin).map_err(|_| "E2E_GUARD_PIN_NOT_CREATED")?;
    f.write_all(pin_text(root_dir.identity(), app.identity()).as_bytes())
        .and_then(|_| f.sync_all())
        .map_err(|_| "E2E_GUARD_PIN_NOT_CREATED")?;
    Ok((root_dir, app))
}

/// Every later step. Opens the root again (anchor walk + ancestor proof), compares its native identity with the pin, opens the application
/// folder as a child of THAT root handle, compares its identity with the pin and requires it to be owner-only. Writes nothing. Both
/// returned handles are the verified objects: a caller writes through them and never opens a path again.
pub fn check_fixture(root: &Path, runner_temp: &Path, pin: &Path) -> Result<(Dir, Dir), &'static str> {
    let (want_root, want_app) = read_pin(pin)?;
    let dir = open_bound(root, runner_temp)?;
    if dir.identity() != want_root {
        return Err("E2E_GUARD_ROOT_IDENTITY_MISMATCH");
    }
    let app = dir.child(APP_IDENTIFIER).map_err(|_| "E2E_GUARD_APP_FOLDER_UNAVAILABLE")?;
    if app.identity() != want_app || app.identity().volume != dir.identity().volume {
        return Err("E2E_GUARD_APP_IDENTITY_MISMATCH");
    }
    if !app.is_owner_only() {
        return Err("E2E_GUARD_APP_FOLDER_NOT_OWNER_ONLY");
    }
    Ok((dir, app))
}

struct EnvPaths {
    root: PathBuf,
    temp: PathBuf,
    pin: PathBuf,
}

/// The accidental-execution check (hosted runner, root name, no overlap with the native folder) on the real facts. The root folder itself is
/// NOT judged here: step 0 creates it, and every later step proves it with handles. Panics with a fixed reason (no path).
fn env_paths() -> EnvPaths {
    let env = |k: &str| std::env::var(k).ok();
    let (ga, re) = (env("GITHUB_ACTIONS"), env("RUNNER_ENVIRONMENT"));
    let root_env = std::env::var_os("ATM_E2E_DISPOSABLE_ROOT").map(PathBuf::from);
    let temp_env = std::env::var_os("RUNNER_TEMP").map(PathBuf::from);
    let pin = std::env::var_os("ATM_E2E_ROOT_PIN").map(PathBuf::from).unwrap_or_else(|| panic!("E2E_GUARD_NO_PIN_ENV"));
    let native = crate::evidence_location::per_user_local_base();
    let facts = Facts {
        github_actions: ga.as_deref(),
        runner_environment: re.as_deref(),
        root: root_env.as_deref(),
        runner_temp: temp_env.as_deref(),
        native_base: native.as_deref(),
        root_is_plain_dir: true, // not used by `disposable_root_path`
        root_is_empty: true,     // not used by `disposable_root_path`
    };
    let root = or_panic(disposable_root_path(&facts));
    EnvPaths { root, temp: temp_env.unwrap_or_default(), pin }
}

/// Step 0 on the real facts: CREATES the runner-temp child root and its application folder through native handles and records both
/// identities. Panics with a fixed reason when any condition fails (an existing root included). Holds no handle after it returns.
pub fn create_fixture_or_panic() {
    let p = env_paths();
    let (_root, _app): (Dir, Dir) = or_panic(create_fixture(&p.root, &p.temp, &p.pin));
}

/// Every later step on the real facts: the root and the application folder must still be the objects that step 0 recorded.
fn verified_fixture() -> (Dir, Dir) {
    let p = env_paths();
    or_panic(check_fixture(&p.root, &p.temp, &p.pin))
}

/// The VERIFIED application-folder handle of the bound fixture. Panics (before anything is written) unless the root and the application folder
/// are still the objects that step 0 created. The caller writes through the returned handle; it must not turn it back into a path.
pub fn bound_app_or_panic() -> Dir {
    verified_fixture().1
}

/// Final / bracketing check: the root and the application folder are STILL the bound objects. Used after a write and at the end of the chain.
pub fn assert_fixture_still_bound() {
    let _ = verified_fixture();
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
            assert!(std::panic::catch_unwind(create_fixture_or_panic).is_err(), "creation refuses without a disposable root");
            assert!(std::panic::catch_unwind(bound_app_or_panic).is_err(), "the bound handle is refused without a disposable root");
            assert!(std::panic::catch_unwind(assert_fixture_still_bound).is_err(), "the final check refuses without a disposable root");
        }
    }

    /// A disposable layout that imitates the hosted one: `temp` (the "runner temp"), the root PATH `temp/atm-e2e-77` (NOT created: the guard
    /// creates it), and a pin file in a SEPARATE folder outside the root. Test fixtures only; nothing outside them is touched.
    struct Fixture {
        temp: PathBuf,
        root: PathBuf,
        pin: PathBuf,
        pin_dir: PathBuf,
    }

    fn fresh(label: &str) -> PathBuf {
        // canonical: on macOS the temporary folder is below a symbolic link (`/var`), which the native anchor walk refuses by design
        let base = std::env::temp_dir().canonicalize().unwrap();
        let dir = base.join(format!("atm-r33-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fixture(label: &str) -> Fixture {
        let temp = fresh(label);
        let root = temp.join("atm-e2e-77");
        let pin_dir = fresh(&format!("{label}-pin"));
        let pin = pin_dir.join("root.pin");
        Fixture { temp, root, pin, pin_dir }
    }

    impl Fixture {
        fn create(&self) -> Result<(Dir, Dir), &'static str> {
            create_fixture(&self.root, &self.temp, &self.pin)
        }
        fn check(&self) -> Result<(Dir, Dir), &'static str> {
            check_fixture(&self.root, &self.temp, &self.pin)
        }
        fn app_path(&self) -> PathBuf {
            self.root.join(APP_IDENTIFIER)
        }
        /// What the "other program" does to the ROOT: moves the real root away and puts a DIFFERENT plain directory (with its own application
        /// folder) under the same name. No handle may be open (Windows refuses to rename a folder that has open handles).
        fn replace_root(&self) {
            fs::rename(&self.root, self.temp.join("moved-away")).unwrap();
            fs::create_dir(&self.root).unwrap();
            fs::create_dir(self.app_path()).unwrap();
        }
        /// What the "other program" does to the APPLICATION FOLDER while the root keeps its identity.
        fn replace_app(&self) {
            fs::rename(self.app_path(), self.root.join("moved-app")).unwrap();
            fs::create_dir(self.app_path()).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(self.app_path(), fs::Permissions::from_mode(0o700)).unwrap();
            }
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

    /// Case 9, the genuine bound fixture: the root and the application folder are CREATED by the guard (the path did not exist), the pin holds
    /// the identities of the objects created, every later check returns the same two objects, and nothing else is in the root.
    #[test]
    fn r3_3_the_happy_path_creates_binds_and_returns_the_verified_handles() {
        let f = fixture("happy");
        assert!(!f.root.exists(), "the root does not exist before the guard creates it");
        let (root, app) = f.create().expect("create");
        let (rid, aid) = (root.identity(), app.identity());
        assert_ne!(rid, aid);
        assert_eq!(read_pin(&f.pin), Ok((rid, aid)), "the pin holds the identities of the objects that were created");
        assert!(fs::read_to_string(&f.pin).unwrap().starts_with(PIN_HEADER));
        assert!(app.is_owner_only());
        drop((root, app)); // Windows: no open handle may remain when the checks below open the folders again (they only read)
        let (root2, app2) = f.check().expect("the same objects are accepted at every later step");
        assert_eq!((root2.identity(), app2.identity()), (rid, aid));
        assert_eq!(entries(&f.root), [APP_IDENTIFIER]);
        assert!(is_plain_dir(&f.root) && is_plain_dir(&f.app_path()));
        f.dispose();
    }

    /// Case 1: an existing root is NOT adopted, whatever it is: an empty folder, a folder with content, a file, a link. Nothing is written,
    /// no pin is recorded and the existing thing is left exactly as it was.
    #[test]
    fn r3_3_an_existing_root_is_refused_without_adoption() {
        let f = fixture("existing");
        fs::create_dir(&f.root).unwrap();
        assert_eq!(f.create().err(), Some("E2E_GUARD_ROOT_ALREADY_EXISTS"), "an empty existing root");
        assert!(entries(&f.root).is_empty(), "no application folder was created in it");
        fs::write(f.root.join("foreign.txt"), b"keep").unwrap();
        assert_eq!(f.create().err(), Some("E2E_GUARD_ROOT_ALREADY_EXISTS"), "a root with content");
        assert_eq!(entries(&f.root), ["foreign.txt"]);
        fs::remove_dir_all(&f.root).unwrap();
        fs::write(&f.root, b"a file").unwrap();
        assert_eq!(f.create().err(), Some("E2E_GUARD_ROOT_ALREADY_EXISTS"), "a file at the root name");
        assert_eq!(fs::read(&f.root).unwrap(), b"a file");
        fs::remove_file(&f.root).unwrap();
        let outside = fresh("existing-outside");
        if dir_link(&outside, &f.root) {
            assert_eq!(f.create().err(), Some("E2E_GUARD_ROOT_ALREADY_EXISTS"), "a link at the root name");
            assert!(entries(&outside).is_empty(), "nothing was created through the link");
            let _ = fs::remove_dir(&f.root).or_else(|_| fs::remove_file(&f.root));
        } else {
            eprintln!("NOT_RUN: this account may not create directory links here");
        }
        assert!(!f.pin.exists(), "no pin was recorded for any refused root");
        let _ = fs::remove_dir_all(&outside);
        f.dispose();
    }

    /// Case 2: the root was REPLACED by a different plain directory (with an application folder of its own) between creation and the status
    /// publication. The check refuses with the ROOT reason; nothing is created in the replacement; the original files stay in the moved folder.
    #[test]
    fn r3_3_a_replaced_root_is_refused_before_any_write() {
        let f = fixture("replaced-root");
        {
            let (_r, app) = f.create().unwrap();
            let mut file = app.create_file("stage-one.json").unwrap();
            file.write_all(b"first stage").unwrap();
        }
        f.replace_root();
        assert_eq!(f.check().err(), Some("E2E_GUARD_ROOT_IDENTITY_MISMATCH"));
        assert!(entries(&f.app_path()).is_empty(), "nothing was written into the replacement");
        assert_eq!(fs::read(f.temp.join("moved-away").join(APP_IDENTIFIER).join("stage-one.json")).unwrap(), b"first stage");
        f.dispose();
    }

    /// Case 3: the APPLICATION FOLDER was replaced while the ROOT keeps its identity. The root check alone (the R3.2 guard) accepts this;
    /// the app identity in the pin refuses it with its own reason, and the replacement receives nothing.
    #[test]
    fn r3_3_a_replaced_application_folder_is_refused_while_the_root_still_matches() {
        let f = fixture("replaced-app");
        let root_identity = {
            let (r, app) = f.create().unwrap();
            let mut file = app.create_file("stage-one.json").unwrap();
            file.write_all(b"first stage").unwrap();
            r.identity()
        };
        f.replace_app();
        assert_eq!(
            open_bound(&f.root, &f.temp).unwrap().identity(),
            root_identity,
            "the root is the same object: a root-only check accepts it"
        );
        assert_eq!(f.check().err(), Some("E2E_GUARD_APP_IDENTITY_MISMATCH"));
        assert!(entries(&f.app_path()).is_empty(), "the replacement received nothing");
        assert_eq!(fs::read(f.root.join("moved-app").join("stage-one.json")).unwrap(), b"first stage", "the original is untouched");
        f.dispose();
    }

    /// Case 4 (guard level): substitution AND restoration around the old write boundary. The application folder is swapped for a decoy, the
    /// guard refuses while the decoy is in place, the original is moved back, and the original is accepted again as the SAME object. A guard
    /// that only compared names after the restoration could not tell the two apart.
    #[test]
    fn r3_3_substitution_and_restoration_are_distinguished_by_identity() {
        let f = fixture("swap-restore");
        let original = {
            let (_r, app) = f.create().unwrap();
            app.identity()
        };
        f.replace_app();
        assert_eq!(f.check().err(), Some("E2E_GUARD_APP_IDENTITY_MISMATCH"), "while the decoy is in place");
        fs::rename(f.app_path(), f.root.join("decoy-app")).unwrap();
        fs::rename(f.root.join("moved-app"), f.app_path()).unwrap();
        let (_r, app) = f.check().expect("restored: the original is accepted again");
        assert_eq!(app.identity(), original, "the same object, not a look-alike");
        assert!(entries(&f.root.join("decoy-app")).is_empty());
        f.dispose();
    }

    /// Case 7: missing, malformed and mismatched pins. Every refusal happens before anything is written.
    #[test]
    fn r3_3_missing_malformed_and_mismatched_pins_are_refused() {
        let f = fixture("pins");
        let (root, app) = f.create().unwrap();
        let (rid, aid) = (root.identity(), app.identity());
        drop((root, app));
        // missing
        let good = fs::read_to_string(&f.pin).unwrap();
        fs::remove_file(&f.pin).unwrap();
        assert_eq!(f.check().err(), Some("E2E_GUARD_PIN_MISSING"));
        // malformed: every damage is refused with the same fixed reason
        for (what, text) in [
            ("empty", String::new()),
            ("damaged", "damaged".to_string()),
            ("the R3.2 root-only pin", format!("atm-e2e-root-pin-v1 {:016x}:{:016x}\n", rid.volume, rid.object)),
            ("old header", good.replace("pin-v2", "pin-v1")),
            ("no final line feed", good.trim_end().to_string()),
            ("crlf", good.replace('\n', "\r\n")),
            ("extra line", format!("{good}extra=1\n")),
            ("missing app line", good.lines().take(2).collect::<Vec<_>>().join("\n") + "\n"),
            (
                "swapped lines",
                good.lines().take(1).chain(good.lines().skip(2)).chain(good.lines().skip(1).take(1)).collect::<Vec<_>>().join("\n") + "\n",
            ),
            (
                "upper case hex",
                good.to_uppercase().replace("ATM-E2E-FIXTURE-PIN-V2", PIN_HEADER).replace("ROOT=", "root=").replace("APP=", "app="),
            ),
            ("short hex", good.replacen(&format!("{:016x}", rid.volume), "01", 1)),
            ("blank line", good.replacen("\nroot", "\n\nroot", 1)),
        ] {
            fs::write(&f.pin, &text).unwrap();
            assert_eq!(f.check().err(), Some("E2E_GUARD_PIN_INVALID"), "{what}");
            fs::remove_file(&f.pin).unwrap();
        }
        // mismatched: a well-formed pin that names other objects
        let flip = |i: Identity| Identity { volume: i.volume, object: i.object ^ 1 };
        fs::write(&f.pin, pin_text(flip(rid), aid)).unwrap();
        assert_eq!(f.check().err(), Some("E2E_GUARD_ROOT_IDENTITY_MISMATCH"));
        fs::remove_file(&f.pin).unwrap();
        fs::write(&f.pin, pin_text(rid, flip(aid))).unwrap();
        assert_eq!(f.check().err(), Some("E2E_GUARD_APP_IDENTITY_MISMATCH"));
        fs::remove_file(&f.pin).unwrap();
        fs::write(&f.pin, pin_text(aid, rid)).unwrap();
        assert_eq!(f.check().err(), Some("E2E_GUARD_ROOT_IDENTITY_MISMATCH"), "swapped identities are not accepted");
        fs::remove_file(&f.pin).unwrap();
        fs::write(&f.pin, &good).unwrap();
        assert!(f.check().is_ok(), "the genuine pin is accepted again");
        assert_eq!(entries(&f.root), [APP_IDENTIFIER]);
        assert!(entries(&f.app_path()).is_empty());
        f.dispose();
    }

    /// Creation refuses a pin that exists or lies inside the root, and writes nothing when it does.
    #[test]
    fn r3_3_creation_refuses_a_used_pin_and_a_pin_inside_the_root() {
        let f = fixture("pin-refusals");
        assert_eq!(create_fixture(&f.root, &f.temp, &f.root.join("root.pin")).err(), Some("E2E_GUARD_PIN_INSIDE_ROOT"));
        assert!(!f.root.exists(), "nothing was created for a pin inside the root");
        fs::write(&f.pin, "something").unwrap();
        assert_eq!(f.create().err(), Some("E2E_GUARD_PIN_ALREADY_EXISTS"));
        assert!(!f.root.exists(), "no root was created when the pin already exists");
        assert_eq!(fs::read_to_string(&f.pin).unwrap(), "something", "the existing pin is untouched");
        f.dispose();
    }

    /// Case 8: a redirected ANCESTOR. The "runner temp" is a link to the real folder. The native walk refuses it at creation and at every later
    /// check, and nothing is created through the link.
    #[test]
    fn r3_3_a_redirected_ancestor_is_refused() {
        let real = fresh("redir-real");
        let holder = fresh("redir-holder");
        let link = holder.join("runner-temp-link");
        if !dir_link(&real, &link) {
            eprintln!("NOT_RUN: this account may not create directory links here");
            let _ = fs::remove_dir_all(&real);
            let _ = fs::remove_dir_all(&holder);
            return;
        }
        let pin_dir = fresh("redir-pin");
        let pin = pin_dir.join("root.pin");
        assert!(create_fixture(&link.join("atm-e2e-77"), &link, &pin).is_err(), "a root reached through a link is refused at creation");
        assert!(entries(&real).is_empty(), "nothing was created through the link");
        assert!(!pin.exists(), "no pin was recorded");
        // a pin recorded for the real root does not make the redirected path acceptable
        create_fixture(&real.join("atm-e2e-77"), &real, &pin).unwrap();
        assert!(
            check_fixture(&link.join("atm-e2e-77"), &link, &pin).is_err(),
            "a root reached through a link is refused at every later check"
        );
        assert_eq!(entries(&real.join("atm-e2e-77")), [APP_IDENTIFIER]);
        let _ = fs::remove_dir(&link).or_else(|_| fs::remove_file(&link));
        for d in [&real, &holder, &pin_dir] {
            let _ = fs::remove_dir_all(d);
        }
    }

    /// The root must be the DIRECT child of the runner temp folder. A root deeper down, or in another folder, is refused and nothing is created.
    #[test]
    fn r3_3_a_root_that_is_not_the_direct_child_of_the_runner_temp_is_refused() {
        let f = fixture("ancestor");
        let deeper = f.temp.join("middle").join("atm-e2e-77");
        assert_eq!(create_fixture(&deeper, &f.temp, &f.pin).err(), Some("E2E_GUARD_ROOT_NOT_BELOW_RUNNER_TEMP"));
        let elsewhere = fresh("ancestor-elsewhere");
        assert_eq!(create_fixture(&elsewhere.join("atm-e2e-77"), &f.temp, &f.pin).err(), Some("E2E_GUARD_ROOT_NOT_BELOW_RUNNER_TEMP"));
        assert!(entries(&f.temp).is_empty() && entries(&elsewhere).is_empty(), "nothing was created");
        assert!(!f.pin.exists());
        let _ = fs::remove_dir_all(&elsewhere);
        f.dispose();
    }

    /// Case 10: unrelated descendants are preserved. Foreign entries in the root and in the application folder are never touched, listed or
    /// removed by any guard step, including the refusals.
    #[test]
    fn r3_3_unrelated_descendants_are_preserved() {
        let f = fixture("descendants");
        drop(f.create().unwrap());
        fs::write(f.root.join("foreign.txt"), b"keep me").unwrap();
        fs::create_dir(f.root.join("foreign-dir")).unwrap();
        fs::write(f.root.join("foreign-dir").join("inner.txt"), b"keep me too").unwrap();
        fs::write(f.app_path().join("foreign-in-app.txt"), b"keep me as well").unwrap();
        let _ = f.check().unwrap();
        // a refusal also leaves everything as it is
        let good = fs::read_to_string(&f.pin).unwrap();
        fs::write(&f.pin, pin_text(Identity { volume: 1, object: 2 }, Identity { volume: 3, object: 4 })).unwrap();
        assert!(f.check().is_err());
        fs::write(&f.pin, good).unwrap();
        assert_eq!(fs::read(f.root.join("foreign.txt")).unwrap(), b"keep me");
        assert_eq!(fs::read(f.root.join("foreign-dir").join("inner.txt")).unwrap(), b"keep me too");
        assert_eq!(fs::read(f.app_path().join("foreign-in-app.txt")).unwrap(), b"keep me as well");
        assert_eq!(entries(&f.root), [APP_IDENTIFIER, "foreign-dir", "foreign.txt"]);
        f.dispose();
    }

    /// R2-04 (kept): an application folder that is not owner-only is refused even when its identity matches the pin.
    #[cfg(target_os = "macos")]
    #[test]
    fn r2_04_an_application_folder_that_is_not_owner_only_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let f = fixture("open");
        drop(f.create().unwrap());
        fs::set_permissions(f.app_path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(f.check().err(), Some("E2E_GUARD_APP_FOLDER_NOT_OWNER_ONLY"), "a folder that others can use is refused");
        assert!(f.app_path().is_dir(), "and it is left alone");
        f.dispose();
    }

    /// R2-04 (kept): a link at the application folder name is refused, and what it points to is not touched.
    #[test]
    fn r2_04_a_link_at_the_app_folder_name_is_refused_and_its_target_is_untouched() {
        let f = fixture("namelink");
        let outside = fresh("namelink-outside");
        drop(f.create().unwrap());
        fs::rename(f.app_path(), f.root.join("moved-app")).unwrap();
        if !dir_link(&outside, &f.app_path()) {
            eprintln!("NOT_RUN: this account may not create directory links here");
            let _ = fs::remove_dir_all(&outside);
            f.dispose();
            return;
        }
        assert!(f.check().is_err(), "a link at the name is refused");
        assert_eq!(entries(&outside).len(), 0, "nothing was created through the link");
        let _ = fs::remove_dir(f.app_path()).or_else(|_| fs::remove_file(f.app_path()));
        let _ = fs::remove_dir_all(&outside);
        f.dispose();
    }

    /// R3.2: the guard never deletes. The production part of this file (everything before the test module) has no removal call at all, and the
    /// shared CI stage has no recursive removal of the root. The runner disposes of the root.
    #[test]
    fn r3_3_there_is_no_application_directed_removal() {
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

    /// R3.3: the creation is native. No path-text creation exists in the production part, and the shared CI stage does not create the root.
    #[test]
    fn r3_3_the_creation_is_native_and_the_shell_creates_nothing() {
        let src = include_str!("e2e_guard.rs");
        let production = src.split("#[cfg(test)]\nmod tests {").next().unwrap();
        assert!(!production.contains("create_dir("), "no absolute-path creation");
        assert!(!production.contains("create_dir_all("), "no absolute-path creation");
        let create = production.split("pub fn create_fixture(").nth(1).unwrap().split("\n}\n").next().unwrap();
        assert!(create.matches("create_owner_only_child(").count() == 2, "the root and the application folder, both relative to a handle");
        assert!(create.find("open_runner_temp(").unwrap() < create.find("create_owner_only_child(").unwrap());
        let script = include_str!("../../tools/ci_verify.sh");
        let stage = script.split("stage_e2e() {").nth(1).unwrap().split("\n}\n").next().unwrap();
        for call in ["mkdir \"$root\"", "mkdir -p \"$root\"", "mkdir \"$ATM_E2E_DISPOSABLE_ROOT\""] {
            assert!(!stage.contains(call), "the e2e stage must not create the root: `{call}`");
        }
        assert!(stage.contains("[ ! -e \"$root\" ]"), "the stage still refuses an existing root before the test creates it");
    }

    /// R3.3: the chain consumes VERIFIED HANDLES. The two desktop tests take the application folder from `bound_app_or_panic`, the status
    /// publication gets that very handle through `Target::bound`, and no pathname bridge remains on those paths.
    #[test]
    fn r3_3_the_chain_consumes_verified_handles_and_no_path_bridge_remains() {
        let flow = include_str!("install_flow_tests.rs");
        let sig2 = ["fn ", "rt07_e2e_chain_2_desktop()"].concat(); // built, so that the CI gate scanner does not see a second definition here
        let step2 = flow.split(sig2.as_str()).nth(1).unwrap().split("\n}\n").next().unwrap();
        assert!(step2.contains("crate::e2e_guard::bound_app_or_panic()"));
        assert!(step2.contains("crate::mcp_status::Target::bound(app"), "the status record is published through the verified handle");
        let literal_target = ["Target", " { anchor"].concat(); // built, so that the crate-wide source scans do not see a target literal here
        assert!(!step2.contains(literal_target.as_str()), "no pathname target");
        assert!(!step2.contains("ensure_app_folder") && !step2.contains("reopen_anchor_or_panic"));
        assert!(!step2.contains("Dir::open_anchor"), "the application folder is never opened again by path");
        let export = include_str!("mcp_export_tests.rs");
        let sig1 = ["fn ", "e2e_export_writes_the_snapshot_for_the_mcp_reader()"].concat();
        let step1 = export.split(sig1.as_str()).nth(1).unwrap().split("\n}\n").next().unwrap();
        assert!(step1.contains("crate::e2e_guard::bound_app_or_panic()"));
        assert!(
            step1.contains("write_file(\n        &app,") || step1.contains("write_file(&app,"),
            "the snapshot is written through the verified handle"
        );
        assert!(!step1.contains("ensure_app_folder") && !step1.contains("reopen_anchor_or_panic") && !step1.contains("Dir::open_anchor"));
        let status = include_str!("mcp_status.rs");
        let publish = status.split("pub fn publish(").nth(1).unwrap().split("\n}\n").next().unwrap();
        assert!(!publish.contains("open_anchor"), "the production publication core opens no path");
    }

    #[test]
    fn cr04_a_plain_directory_is_recognised_and_a_missing_one_is_not() {
        let dir = fresh("plain");
        assert!(is_plain_dir(&dir));
        assert!(!is_plain_dir(&dir.join("missing")));
        let _ = fs::remove_dir_all(&dir);
    }
}
