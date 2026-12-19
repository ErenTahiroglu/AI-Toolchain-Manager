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
        create_dir_mine(self.app()).expect("app folder");
        create_owner_only(&self.folder());
        self
    }
    fn with_file(&self, bytes: &[u8]) -> &Base {
        self.ready();
        write_mine(self.file(), bytes).expect("snapshot");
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

/// CR-02: fixtures are created with the user's SID as EXPLICIT owner, exactly as the desktop writer now creates its objects. On an elevated
/// hosted runner the default owner of a new object is the Administrators group, which the reader (token user only) refuses by design.
#[cfg(windows)]
mod owned {
    use super::{Path, OWNER_ONLY_SDDL};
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
        fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
        fn GetTokenInformation(token: *mut c_void, class: i32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
        fn ConvertSidToStringSidW(sid: *mut c_void, out: *mut *mut u16) -> i32;
    }
    #[link(name = "kernel32", kind = "raw-dylib")]
    extern "system" {
        fn CreateDirectoryW(path: *const u16, sa: *const SecurityAttributes) -> i32;
        fn CreateFileW(
            path: *const u16,
            access: u32,
            share: u32,
            sa: *const SecurityAttributes,
            disp: u32,
            flags: u32,
            template: *mut c_void,
        ) -> *mut c_void;
        fn WriteFile(h: *mut c_void, buf: *const u8, len: u32, written: *mut u32, overlapped: *mut c_void) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }

    fn user_sid_text() -> String {
        // SAFETY: standard token query; every out-parameter is a valid local and every buffer is large enough for the reported size.
        unsafe {
            let mut t: *mut c_void = std::ptr::null_mut();
            assert_ne!(OpenProcessToken(GetCurrentProcess(), 0x8, &mut t), 0, "OpenProcessToken");
            let mut need = 0u32;
            GetTokenInformation(t, 1, std::ptr::null_mut(), 0, &mut need);
            let mut buf = vec![0u64; (need as usize).div_ceil(8)];
            assert_ne!(GetTokenInformation(t, 1, buf.as_mut_ptr() as *mut c_void, need, &mut need), 0, "GetTokenInformation");
            let sid = *(buf.as_ptr() as *const *mut c_void);
            let mut out: *mut u16 = std::ptr::null_mut();
            assert_ne!(ConvertSidToStringSidW(sid, &mut out), 0, "ConvertSidToStringSidW");
            let mut len = 0usize;
            while *out.add(len) != 0 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(out, len));
            LocalFree(out as *mut c_void);
            CloseHandle(t);
            text
        }
    }

    fn with_descriptor<R>(dacl: &str, f: impl FnOnce(*const SecurityAttributes) -> R) -> R {
        let sddl: Vec<u16> = format!("O:{}{dacl}", user_sid_text()).encode_utf16().chain(std::iter::once(0)).collect();
        let mut sd: *mut c_void = std::ptr::null_mut();
        // SAFETY: NUL-terminated input; `sd` receives a LocalAlloc'd descriptor that is freed after `f`.
        unsafe {
            assert_ne!(ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, std::ptr::null_mut()), 0);
            let sa = SecurityAttributes { length: std::mem::size_of::<SecurityAttributes>() as u32, descriptor: sd, inherit: 0 };
            let r = f(&sa);
            LocalFree(sd);
            r
        }
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn create_dir(path: &Path, dacl: &str) {
        let w = wide(path);
        // SAFETY: `w` is NUL-terminated; the attributes outlive the call.
        let ok = with_descriptor(dacl, |sa| unsafe { CreateDirectoryW(w.as_ptr(), sa) });
        assert_ne!(ok, 0, "CreateDirectoryW");
    }

    pub fn owner_only_dir(path: &Path) {
        create_dir(path, OWNER_ONLY_SDDL);
    }

    pub fn write(path: &Path, bytes: &[u8]) {
        write_with_dacl(path, bytes, "");
    }

    /// A file whose DACL is given explicitly (R2-08 negative cases). An empty text inherits the folder's DACL.
    pub fn write_with_dacl(path: &Path, bytes: &[u8], dacl: &str) {
        let w = wide(path);
        // SAFETY: `w` is NUL-terminated; CREATE_ALWAYS (2) with GENERIC_WRITE (0x4000_0000); the handle is closed once.
        with_descriptor(dacl, |sa| unsafe {
            let h = CreateFileW(w.as_ptr(), 0x4000_0000, 0, sa, 2, 0x80, std::ptr::null_mut());
            assert!(h as isize != -1, "CreateFileW");
            let mut done = 0u32;
            assert_ne!(WriteFile(h, bytes.as_ptr(), bytes.len() as u32, &mut done, std::ptr::null_mut()), 0, "WriteFile");
            assert_eq!(done as usize, bytes.len());
            CloseHandle(h);
        });
    }
}

#[cfg(windows)]
fn create_owner_only(path: &Path) {
    owned::owner_only_dir(path);
}

#[cfg(windows)]
fn write_mine(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    owned::write(path.as_ref(), bytes.as_ref());
    Ok(())
}
#[cfg(not(windows))]
fn write_mine(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}

#[cfg(windows)]
fn create_dir_mine(path: impl AsRef<Path>) -> std::io::Result<()> {
    owned::create_dir(path.as_ref(), "");
    Ok(())
}
#[cfg(not(windows))]
fn create_dir_mine(path: impl AsRef<Path>) -> std::io::Result<()> {
    std::fs::create_dir(path)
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
    create_dir_mine(b.app()).unwrap();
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
    write_mine(b.file(), vec![b'x'; MAX_SNAPSHOT_BYTES + 1]).unwrap();
    assert_eq!(b.read(), Err(ReadFailure::TooLarge));
    write_mine(b.file(), vec![b'x'; 1 << 20]).unwrap();
    assert_eq!(b.read(), Err(ReadFailure::TooLarge));
    write_mine(b.file(), b"").unwrap();
    assert_eq!(b.read(), Err(ReadFailure::Empty));
}

#[test]
fn a_folder_at_the_file_name_is_not_a_regular_file() {
    let b = Base::new();
    b.ready();
    create_dir_mine(b.file()).unwrap();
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
    create_dir_mine(b.app()).unwrap();
    create_dir_mine(b.folder()).unwrap(); // inherited ACL / umask mode: not owner-only
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(b.folder(), std::fs::Permissions::from_mode(0o750)).unwrap();
    }
    write_mine(b.file(), GOOD).unwrap();
    assert_eq!(b.read(), Err(ReadFailure::FolderNotOwnerOnly));
}

#[test]
fn a_linked_component_is_refused() {
    // 1. the evidence folder is a link to a real owner-only folder elsewhere
    let b = Base::new();
    let elsewhere = Base::new();
    elsewhere.with_file(GOOD);
    create_dir_mine(b.app()).unwrap();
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
            swapped = std::fs::rename(&file, &aside).is_ok() && write_mine(&file, GOOD).is_ok();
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
    write_mine(&status, b"{\"status\":1}").unwrap();
    assert_eq!(read(&b).as_deref(), Ok(&b"{\"status\":1}"[..]));
    assert_eq!(b.read().as_deref(), Ok(GOOD), "the snapshot read still gives the snapshot");
    write_mine(&status, b"").unwrap();
    assert_eq!(read(&b), Err(ReadFailure::Empty));
    write_mine(&status, b"{}").unwrap();
    if std::fs::hard_link(&status, b.0.join("status-second-name")).is_err() {
        println!("NOT_RUN rt07_status_hard_link (hard link not possible here)");
        return;
    }
    assert_eq!(read(&b), Err(ReadFailure::HardLinked));
}

/// R2-08 (Windows): the final file must have the owner-only file DACL, not only the right owner. A file with a DACL of its own that is not
/// the inherited owner-rights ACE is refused, even though it is owned by this user and sits in a correct folder.
#[cfg(windows)]
#[test]
fn r2_08_a_final_file_with_another_dacl_is_refused() {
    for (label, dacl) in [
        ("protected, explicit owner ACE (not the inherited ACE)", "D:P(A;;FA;;;OW)"),
        ("protected, with an extra reader (Everyone)", "D:P(A;;FA;;;OW)(A;;FR;;;WD)"),
        ("protected, empty DACL (nobody)", "D:P"),
    ] {
        let b = Base::new();
        b.ready();
        owned::write_with_dacl(&b.file(), GOOD, dacl);
        // an empty DACL may not even be openable (a closed ReadFailed); every case is a refusal and no byte is returned
        assert!(matches!(b.read(), Err(ReadFailure::PathRefused | ReadFailure::ReadFailed)), "{label}: {:?}", b.read());
    }
}

/// R2-08 (Windows): the inherited owner-only DACL is accepted (the same case as every good fixture, named here as the positive pair).
#[cfg(windows)]
#[test]
fn r2_08_a_final_file_with_the_inherited_owner_only_dacl_is_read() {
    let b = Base::new();
    b.with_file(GOOD);
    assert_eq!(b.read().as_deref(), Ok(GOOD));
}
