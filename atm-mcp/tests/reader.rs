//! S2-C2 reader tests on real folders. Author fixtures: they run only where cargo runs (CI; local Rust builds are blocked by Smart App
//! Control on the author machine). A case that needs a privilege the runner lacks prints `NOT_RUN <case>` and returns; the CI log is the record.
//! RT-02: `read_under_observed` gives a step callback, so a folder or file replaced between the steps is tested deterministically.
//! NOT_TESTED here (no such volume or privilege on a hosted runner): a remote or non-local volume, and a Windows evidence folder owned by
//! another account.

use atm_mcp::snapshot::MAX_SNAPSHOT_BYTES;
use atm_mcp::snapshot_reader::{
    now_unix, read_snapshot, read_under, read_under_observed, ReadFailure, APP_FOLDER, OWNER_ONLY_SDDL, READ_FAILURES, SNAPSHOT_DIR,
    SNAPSHOT_FILE,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

/// A unique base folder under the canonical temp folder (no link on the way; `\\?\` removed on Windows).
struct Base(PathBuf);

impl Base {
    fn new() -> Base {
        let tmp = std::fs::canonicalize(std::env::temp_dir()).expect("temp dir");
        let text = tmp.to_string_lossy().to_string();
        let tmp = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = tmp.join(format!("atm-reader-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir(&p).expect("base");
        Base(p)
    }
    fn app(&self) -> PathBuf {
        self.0.join(APP_FOLDER)
    }
    fn folder(&self) -> PathBuf {
        self.app().join(SNAPSHOT_DIR)
    }
    fn file(&self) -> PathBuf {
        self.folder().join(SNAPSHOT_FILE)
    }
    /// app folder + owner-only evidence folder, as the desktop creates them.
    fn ready(&self) -> &Base {
        std::fs::create_dir(self.app()).expect("app folder");
        create_owner_only(&self.folder());
        self
    }
    fn with_file(&self, bytes: &[u8]) -> &Base {
        self.ready();
        std::fs::write(self.file(), bytes).expect("snapshot");
        self
    }
    fn read(&self) -> Result<Vec<u8>, ReadFailure> {
        read_under(&self.0)
    }
}

impl Drop for Base {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn create_owner_only(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir(path).expect("folder");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).expect("0700");
}

#[cfg(windows)]
fn create_owner_only(path: &Path) {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    #[repr(C)]
    struct SecurityAttributes {
        length: u32,
        descriptor: *mut c_void,
        inherit: i32,
    }
    #[link(name = "advapi32", kind = "raw-dylib")]
    extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(s: *const u16, rev: u32, sd: *mut *mut c_void, size: *mut u32) -> i32;
    }
    #[link(name = "kernel32", kind = "raw-dylib")]
    extern "system" {
        fn CreateDirectoryW(path: *const u16, sa: *const SecurityAttributes) -> i32;
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }
    let sddl: Vec<u16> = OWNER_ONLY_SDDL.encode_utf16().chain(std::iter::once(0)).collect();
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut sd: *mut c_void = std::ptr::null_mut();
    // SAFETY: NUL-terminated inputs; `sd` receives a LocalAlloc'd descriptor that is freed below.
    unsafe {
        assert_ne!(ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, std::ptr::null_mut()), 0);
        let sa = SecurityAttributes { length: std::mem::size_of::<SecurityAttributes>() as u32, descriptor: sd, inherit: 0 };
        let ok = CreateDirectoryW(wide.as_ptr(), &sa);
        LocalFree(sd);
        assert_ne!(ok, 0, "CreateDirectoryW");
    }
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}
#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_dir(target, link).is_ok()
}
#[cfg(unix)]
fn link_file(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}
#[cfg(windows)]
fn link_file(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, link).is_ok()
}

const GOOD: &[u8] = br#"{"schema":"atm.ece-checkpoint-snapshot.v1"}"#;

#[test]
fn the_names_are_the_desktop_names() {
    assert_eq!(APP_FOLDER, "com.erentahiroglu.aitoolchainmanager");
    assert_eq!(SNAPSHOT_DIR, "mcp-evidence");
    assert_eq!(SNAPSHOT_FILE, "ece-checkpoint.v1.json");
    assert_eq!(OWNER_ONLY_SDDL, "D:P(A;OICI;FA;;;OW)");
}

#[test]
fn every_missing_part_is_no_snapshot() {
    let b = Base::new();
    assert_eq!(b.read(), Err(ReadFailure::Missing), "no app folder");
    std::fs::create_dir(b.app()).unwrap();
    assert_eq!(b.read(), Err(ReadFailure::Missing), "no evidence folder");
    create_owner_only(&b.folder());
    assert_eq!(b.read(), Err(ReadFailure::Missing), "no file");
    let gone = Base::new();
    let missing_base = gone.0.join("not-there");
    assert_eq!(read_under(&missing_base), Err(ReadFailure::Missing), "no base");
}

#[test]
fn a_good_file_is_read_exactly_and_nothing_is_changed() {
    let b = Base::new();
    b.with_file(GOOD);
    assert_eq!(b.read().as_deref(), Ok(GOOD));
    assert_eq!(b.read().as_deref(), Ok(GOOD), "a second read gives the same bytes");
    assert_eq!(std::fs::read(b.file()).unwrap(), GOOD, "the file is unchanged");
    let names: Vec<_> = std::fs::read_dir(b.folder()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 1, "no file was created next to it");
}

#[test]
fn the_size_limit_is_exact() {
    let b = Base::new();
    b.with_file(&vec![b'x'; MAX_SNAPSHOT_BYTES]);
    assert_eq!(b.read().map(|v| v.len()), Ok(MAX_SNAPSHOT_BYTES));
    std::fs::write(b.file(), vec![b'x'; MAX_SNAPSHOT_BYTES + 1]).unwrap();
    assert_eq!(b.read(), Err(ReadFailure::TooLarge));
    std::fs::write(b.file(), vec![b'x'; 1 << 20]).unwrap();
    assert_eq!(b.read(), Err(ReadFailure::TooLarge));
    std::fs::write(b.file(), b"").unwrap();
    assert_eq!(b.read(), Err(ReadFailure::Empty));
}

#[test]
fn a_folder_at_the_file_name_is_not_a_regular_file() {
    let b = Base::new();
    b.ready();
    std::fs::create_dir(b.file()).unwrap();
    assert_eq!(b.read(), Err(ReadFailure::NotRegularFile));
}

#[test]
fn a_hard_linked_file_is_refused() {
    let b = Base::new();
    b.with_file(GOOD);
    if std::fs::hard_link(b.file(), b.0.join("second-name")).is_err() {
        println!("NOT_RUN a_hard_linked_file_is_refused (hard link not possible here)");
        return;
    }
    assert_eq!(b.read(), Err(ReadFailure::HardLinked));
}

#[test]
fn an_evidence_folder_that_is_not_owner_only_is_refused() {
    let b = Base::new();
    std::fs::create_dir(b.app()).unwrap();
    std::fs::create_dir(b.folder()).unwrap(); // inherited ACL / umask mode: not owner-only
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(b.folder(), std::fs::Permissions::from_mode(0o750)).unwrap();
    }
    std::fs::write(b.file(), GOOD).unwrap();
    assert_eq!(b.read(), Err(ReadFailure::FolderNotOwnerOnly));
}

#[test]
fn a_linked_component_is_refused() {
    // 1. the evidence folder is a link to a real owner-only folder elsewhere
    let b = Base::new();
    let elsewhere = Base::new();
    elsewhere.with_file(GOOD);
    std::fs::create_dir(b.app()).unwrap();
    if !link_dir(&elsewhere.folder(), &b.folder()) {
        println!("NOT_RUN a_linked_component_is_refused (symbolic links not permitted here)");
        return;
    }
    assert_eq!(b.read(), Err(ReadFailure::PathRefused), "linked evidence folder");

    // 2. the application folder is a link
    let c = Base::new();
    assert!(link_dir(&elsewhere.app(), &c.app()));
    assert_eq!(c.read(), Err(ReadFailure::PathRefused), "linked application folder");

    // 3. the file is a link to a good file
    let d = Base::new();
    d.ready();
    assert!(link_file(&elsewhere.file(), &d.file()));
    assert_eq!(d.read(), Err(ReadFailure::PathRefused), "linked file");

    // 4. a dangling link at the file name
    let e = Base::new();
    e.ready();
    assert!(link_file(&e.0.join("nowhere.json"), &e.file()));
    assert_eq!(e.read(), Err(ReadFailure::PathRefused), "dangling link");
}

#[test]
fn a_relative_or_network_base_is_unavailable() {
    assert_eq!(read_under(Path::new("relative/base")), Err(ReadFailure::LocationUnavailable));
    #[cfg(windows)]
    assert_eq!(read_under(Path::new(r"\\server\share\base")), Err(ReadFailure::LocationUnavailable));
}

#[cfg(target_os = "macos")]
#[test]
fn a_fifo_is_refused_without_blocking() {
    use std::os::unix::ffi::OsStrExt;
    extern "C" {
        fn mkfifo(path: *const std::ffi::c_char, mode: u16) -> i32;
    }
    let b = Base::new();
    b.ready();
    let c = std::ffi::CString::new(b.file().as_os_str().as_bytes()).unwrap();
    // SAFETY: a valid NUL-terminated path.
    assert_eq!(unsafe { mkfifo(c.as_ptr(), 0o600) }, 0);
    let started = std::time::Instant::now();
    assert_eq!(b.read(), Err(ReadFailure::NotRegularFile));
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
}

#[test]
fn reasons_are_closed_distinct_and_named() {
    let names: Vec<&str> = READ_FAILURES.iter().map(|r| r.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len());
    for n in names {
        assert!(n == "NO_SNAPSHOT" || n.starts_with("SNAPSHOT_"), "{n}");
    }
}

#[test]
fn the_clock_is_after_2026() {
    assert!(now_unix().expect("clock") > 1_767_225_600);
}

/// The production location on this machine: any result is allowed, but it must be closed and must not panic.
#[test]
fn the_production_read_returns_a_closed_result() {
    match read_snapshot() {
        Ok(bytes) => assert!(!bytes.is_empty() && bytes.len() <= MAX_SNAPSHOT_BYTES),
        Err(r) => assert!(READ_FAILURES.contains(&r)),
    }
}

// ---- RT-02: confinement to the checked handles ------------------------------------------------------------------------------------

#[test]
fn rt02_a_folder_replaced_after_its_check_cannot_redirect_the_read() {
    let b = Base::new();
    b.with_file(GOOD);
    let decoy = Base::new();
    decoy.with_file(br#"{"decoy":true}"#);
    let (folder, moved, decoy_folder) = (b.folder(), b.app().join("moved-away"), decoy.folder());
    let mut swapped = false;
    let result = read_under_observed(&b.0, &mut |step| {
        if step == "folder-checked" {
            // the checked evidence folder leaves its name, and another owner-only folder with another file takes the name
            swapped = std::fs::rename(&folder, &moved).is_ok() && std::fs::rename(&decoy_folder, &folder).is_ok();
        }
    });
    if !swapped {
        println!("NOT_RUN rt02_a_folder_replaced_after_its_check_cannot_redirect_the_read (the OS refused the rename)");
        return;
    }
    assert_eq!(result, Ok(GOOD.to_vec()), "the read stays in the folder that was checked");
}

#[test]
fn rt02_an_ancestor_replaced_after_the_walk_cannot_redirect_the_read() {
    let b = Base::new();
    b.with_file(GOOD);
    let decoy = Base::new();
    decoy.with_file(br#"{"decoy":true}"#);
    let (app, moved, decoy_app) = (b.app(), b.0.join("moved-app"), decoy.app());
    let mut swapped = false;
    let result = read_under_observed(&b.0, &mut |step| {
        if step == "folder-checked" {
            swapped = std::fs::rename(&app, &moved).is_ok() && std::fs::rename(&decoy_app, &app).is_ok();
        }
    });
    if !swapped && cfg!(windows) {
        // NTFS refuses to rename a folder while a handle below it is open (the reader holds `mcp-evidence`): the OS itself prevents
        // the substitution. The read must still be the checked file.
        assert!(!moved.exists(), "nothing was moved");
        assert_eq!(result, Ok(GOOD.to_vec()));
        println!("PROTECTED_BY_OS rt02_an_ancestor_replaced_after_the_walk_cannot_redirect_the_read (Windows refused the rename)");
        return;
    }
    if !swapped {
        println!("NOT_RUN rt02_an_ancestor_replaced_after_the_walk_cannot_redirect_the_read (the OS refused the rename)");
        return;
    }
    assert_eq!(result, Ok(GOOD.to_vec()));
}

#[test]
fn rt02_a_file_replaced_after_it_was_opened_is_changed_during_read() {
    let b = Base::new();
    b.with_file(GOOD);
    let (file, aside) = (b.file(), b.folder().join("aside.json"));
    let mut swapped = false;
    let result = read_under_observed(&b.0, &mut |step| {
        if step == "file-opened" {
            // same bytes, another file: only the identity differs
            swapped = std::fs::rename(&file, &aside).is_ok() && std::fs::write(&file, GOOD).is_ok();
        }
    });
    if !swapped {
        println!("NOT_RUN rt02_a_file_replaced_after_it_was_opened_is_changed_during_read (the OS refused the rename)");
        return;
    }
    assert_eq!(result, Err(ReadFailure::ChangedDuringRead));
}

#[test]
fn rt02_a_base_with_a_parent_component_is_unavailable() {
    let b = Base::new();
    b.with_file(GOOD);
    let dotted = b.0.join("..").join(b.0.file_name().unwrap());
    assert_eq!(read_under(&dotted), Err(ReadFailure::LocationUnavailable));
}

#[cfg(target_os = "macos")]
#[test]
fn rt02_an_allow_entry_in_the_folder_acl_is_refused_and_a_deny_entry_is_not() {
    let chmod = |rule: &str, path: &Path| {
        std::process::Command::new("/bin/chmod").arg("+a").arg(rule).arg(path).status().map(|s| s.success()).unwrap_or(false)
    };
    let b = Base::new();
    b.with_file(GOOD);
    if !chmod("everyone allow list,search", &b.folder()) {
        println!("NOT_RUN rt02_an_allow_entry_in_the_folder_acl_is_refused_and_a_deny_entry_is_not (chmod +a refused)");
        return;
    }
    assert_eq!(b.read(), Err(ReadFailure::FolderNotOwnerOnly), "mode 0700 with an ALLOW entry is not owner-only");
    let c = Base::new();
    c.with_file(GOOD);
    assert!(chmod("everyone deny delete", &c.folder()));
    assert_eq!(c.read(), Ok(GOOD.to_vec()), "a DENY entry does not widen access");
}

#[cfg(windows)]
#[test]
fn rt02_a_drive_root_that_is_not_a_fixed_local_drive_is_unavailable() {
    // a drive letter that no hosted runner maps: GetDriveTypeW answers no local drive type, and nothing is opened
    assert_eq!(read_under(Path::new(r"Q:\atm-no-such-drive\base")), Err(ReadFailure::LocationUnavailable));
    assert_eq!(read_under(Path::new(r"\\?\UNC\server\share\base")), Err(ReadFailure::LocationUnavailable));
}

/// RT-07 (review MINOR 5): the second fixed file goes through the SAME confined reader. Each file is read only under its own name.
#[cfg(feature = "synthetic-e2e")]
#[test]
fn rt07_the_status_file_is_read_by_the_same_reader_and_only_under_its_own_name() {
    use atm_mcp::snapshot_reader::{read_file_under, EvidenceFile, STATUS_FILE};
    let read = |b: &Base| read_file_under(&b.0, EvidenceFile::ProposalStatus, &mut |_| {});
    let b = Base::new();
    assert_eq!(read(&b), Err(ReadFailure::Missing), "no app folder");
    b.with_file(GOOD);
    assert_eq!(read(&b), Err(ReadFailure::Missing), "the snapshot is not the status file");
    let status = b.folder().join(STATUS_FILE);
    std::fs::write(&status, b"{\"status\":1}").unwrap();
    assert_eq!(read(&b).as_deref(), Ok(&b"{\"status\":1}"[..]));
    assert_eq!(b.read().as_deref(), Ok(GOOD), "the snapshot read still gives the snapshot");
    std::fs::write(&status, b"").unwrap();
    assert_eq!(read(&b), Err(ReadFailure::Empty));
    std::fs::write(&status, b"{}").unwrap();
    if std::fs::hard_link(&status, b.0.join("status-second-name")).is_err() {
        println!("NOT_RUN rt07_status_hard_link (hard link not possible here)");
        return;
    }
    assert_eq!(read(&b), Err(ReadFailure::HardLinked));
}
