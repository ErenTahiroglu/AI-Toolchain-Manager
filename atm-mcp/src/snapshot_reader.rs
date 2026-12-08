//! S2-C2: the ONE file read of this server — the desktop-exported ECE checkpoint snapshot at a fixed location.
//!
//! Contract: `docs/mcp60/C1B_C2_STORAGE_AND_TRUST_CONTRACT.md`, sections 2 and 4.1. This is the only file in the package that may use a
//! file API, an environment variable or `unsafe` (a source-scan test pins that). It opens exactly one fixed folder and one fixed file name
//! for reading. It never creates, changes, renames, deletes or lists anything, it follows no link, and it returns closed reasons only: no
//! path and no OS error text leaves this module.
//!
//! Location (mirrors the desktop writer `src-tauri/src/mcp_snapshot.rs` + Tauri `app_local_data_dir`):
//! * Windows: `SHGetKnownFolderPath(FOLDERID_LocalAppData)` + `com.erentahiroglu.aitoolchainmanager` + `mcp-evidence` + `ece-checkpoint.v1.json`.
//! * macOS: `$HOME/Library/Application Support` + the same three names. `HOME` must be absolute; there is no other fallback.
//! * Any other OS: `SNAPSHOT_LOCATION_UNAVAILABLE`.
//!
//! On both OSes the host process environment can move the base (Windows: CI evidence shows `SHGetKnownFolderPath` follows
//! `LOCALAPPDATA`/`USERPROFILE`). That is inside the same-user threat model; every check below still applies to a moved base.
//!
//! Trust: a `DesktopReported` result is still an UNATTESTED same-user file. These checks only stop the server from being steered to
//! OTHER files (links, junctions, hard links, swapped files); they do not authenticate the writer.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const APP_FOLDER: &str = "com.erentahiroglu.aitoolchainmanager";
pub const SNAPSHOT_DIR: &str = "mcp-evidence";
pub const SNAPSHOT_FILE: &str = "ece-checkpoint.v1.json";
/// The exact protected DACL the desktop writer sets on `mcp-evidence` (same text as `src-tauri/src/managed_fs_windows.rs`).
pub const OWNER_ONLY_SDDL: &str = "D:P(A;OICI;FA;;;OW)";
/// Read at most this many bytes. One more than the C0 limit, so an oversized file is seen as oversized and not cut.
const READ_LIMIT: u64 = crate::snapshot::MAX_SNAPSHOT_BYTES as u64 + 1;

/// Closed. The first failing step decides the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadFailure {
    LocationUnavailable,
    Missing,
    PathRefused,
    FolderNotOwnerOnly,
    NotRegularFile,
    HardLinked,
    Empty,
    TooLarge,
    ChangedDuringRead,
    ReadFailed,
}

impl ReadFailure {
    pub fn as_str(&self) -> &'static str {
        match *self {
            ReadFailure::LocationUnavailable => "SNAPSHOT_LOCATION_UNAVAILABLE",
            ReadFailure::Missing => "NO_SNAPSHOT",
            ReadFailure::PathRefused => "SNAPSHOT_PATH_REFUSED",
            ReadFailure::FolderNotOwnerOnly => "SNAPSHOT_FOLDER_NOT_OWNER_ONLY",
            ReadFailure::NotRegularFile => "SNAPSHOT_NOT_REGULAR_FILE",
            ReadFailure::HardLinked => "SNAPSHOT_HARD_LINKED",
            ReadFailure::Empty => "SNAPSHOT_EMPTY",
            ReadFailure::TooLarge => "SNAPSHOT_TOO_LARGE",
            ReadFailure::ChangedDuringRead => "SNAPSHOT_CHANGED_DURING_READ",
            ReadFailure::ReadFailed => "SNAPSHOT_READ_FAILED",
        }
    }
}

/// Every reason `read_under` can return, in a fixed order (used by tests and the output schema).
pub const READ_FAILURES: [ReadFailure; 10] = [
    ReadFailure::LocationUnavailable,
    ReadFailure::Missing,
    ReadFailure::PathRefused,
    ReadFailure::FolderNotOwnerOnly,
    ReadFailure::NotRegularFile,
    ReadFailure::HardLinked,
    ReadFailure::Empty,
    ReadFailure::TooLarge,
    ReadFailure::ChangedDuringRead,
    ReadFailure::ReadFailed,
];

/// The wall clock in whole seconds since 1970. `None` for a clock before 1970 or beyond `i64`.
pub fn now_unix() -> Option<i64> {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(d.as_secs()).ok()
}

/// The production read: the native location only. There is no override.
pub fn read_snapshot() -> Result<Vec<u8>, ReadFailure> {
    let base = os::base().ok_or(ReadFailure::LocationUnavailable)?;
    read_under(&base)
}

/// The testable core: `base` plays the role of LocalAppData / Application Support. It must be absolute and free of links.
pub fn read_under(base: &Path) -> Result<Vec<u8>, ReadFailure> {
    if !base.is_absolute() || os::is_network(base) {
        return Err(ReadFailure::LocationUnavailable);
    }
    let folder = base.join(APP_FOLDER).join(SNAPSHOT_DIR);
    let file_path = folder.join(SNAPSHOT_FILE);

    // Step 2: every component from the root to the folder, without following links.
    let mut chain: Vec<&Path> = folder.ancestors().filter(|p| p.parent().is_some()).collect();
    chain.reverse();
    for component in chain {
        match std::fs::symlink_metadata(component) {
            Ok(m) if os::is_link(&m) || !m.is_dir() => return Err(ReadFailure::PathRefused),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ReadFailure::Missing),
            Err(_) => return Err(ReadFailure::ReadFailed),
        }
    }

    // Step 3: the folder, opened as itself; its real path and its owner-only protection.
    let dir = os::open_dir(&folder)?;
    if !os::final_path_is(&dir, &folder)? {
        return Err(ReadFailure::PathRefused);
    }
    if !os::is_owner_only(&dir)? {
        return Err(ReadFailure::FolderNotOwnerOnly);
    }

    // Step 4: the name, without following a link.
    let by_name = match std::fs::symlink_metadata(&file_path) {
        Ok(m) if os::is_link(&m) => return Err(ReadFailure::PathRefused),
        Ok(m) if !m.is_file() => return Err(ReadFailure::NotRegularFile),
        Ok(_) => os::name_identity(&file_path)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ReadFailure::Missing),
        Err(_) => return Err(ReadFailure::ReadFailed),
    };

    // Step 5: the file, opened as itself; checks through the handle.
    let mut file = os::open_file(&file_path)?;
    let first = os::handle_identity(&file)?;
    if !first.plain_file {
        return Err(ReadFailure::NotRegularFile);
    }
    if first.links != 1 {
        return Err(ReadFailure::HardLinked);
    }
    if first.size == 0 {
        return Err(ReadFailure::Empty);
    }
    if first.size >= READ_LIMIT {
        return Err(ReadFailure::TooLarge);
    }
    if !os::final_path_is(&file, &file_path)? {
        return Err(ReadFailure::PathRefused);
    }
    if first != by_name {
        return Err(ReadFailure::ChangedDuringRead);
    }

    // Step 6: bounded read, re-check, second read, final name check.
    let bytes = read_bounded(&mut file)?;
    if bytes.len() as u64 != first.size {
        return Err(ReadFailure::ChangedDuringRead);
    }
    if os::handle_identity(&file)? != first {
        return Err(ReadFailure::ChangedDuringRead);
    }
    file.seek(SeekFrom::Start(0)).map_err(|_| ReadFailure::ReadFailed)?;
    if read_bounded(&mut file)? != bytes {
        return Err(ReadFailure::ChangedDuringRead);
    }
    match std::fs::symlink_metadata(&file_path) {
        Ok(m) if !os::is_link(&m) && m.is_file() => {}
        _ => return Err(ReadFailure::ChangedDuringRead),
    }
    if os::name_identity(&file_path).map_err(|_| ReadFailure::ChangedDuringRead)? != first {
        return Err(ReadFailure::ChangedDuringRead);
    }
    Ok(bytes)
}

fn read_bounded(file: &mut std::fs::File) -> Result<Vec<u8>, ReadFailure> {
    let mut out = Vec::with_capacity(READ_LIMIT as usize);
    file.by_ref().take(READ_LIMIT).read_to_end(&mut out).map_err(|_| ReadFailure::ReadFailed)?;
    Ok(out)
}

/// What the reader compares. Equal values mean "the same file, unchanged" as far as the OS reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Identity {
    volume: u64,
    index: u64,
    size: u64,
    modified: i128,
    links: u64,
    plain_file: bool,
}

// ---------------------------------------------------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------------------------------------------------
#[cfg(windows)]
mod os {
    use super::{Identity, ReadFailure, OWNER_ONLY_SDDL};
    use std::ffi::c_void;
    use std::fs::{File, Metadata, OpenOptions};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};
    use std::ptr::null_mut;

    /// Read by the OS only (passed by pointer).
    #[repr(C)]
    #[allow(dead_code)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ByHandleInfo {
        attributes: u32,
        _created: FileTime,
        _accessed: FileTime,
        written: FileTime,
        volume_serial: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }

    #[link(name = "shell32", kind = "raw-dylib")]
    extern "system" {
        fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: *mut c_void, path: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32", kind = "raw-dylib")]
    extern "system" {
        fn CoTaskMemFree(mem: *mut c_void);
    }
    #[link(name = "kernel32", kind = "raw-dylib")]
    extern "system" {
        fn GetFileInformationByHandle(file: *mut c_void, info: *mut ByHandleInfo) -> i32;
        fn GetFinalPathNameByHandleW(file: *mut c_void, buf: *mut u16, len: u32, flags: u32) -> u32;
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }
    #[link(name = "advapi32", kind = "raw-dylib")]
    extern "system" {
        fn GetSecurityInfo(
            handle: *mut c_void,
            object_type: u32,
            info: u32,
            owner: *mut *mut c_void,
            group: *mut *mut c_void,
            dacl: *mut *mut c_void,
            sacl: *mut *mut c_void,
            sd: *mut *mut c_void,
        ) -> u32;
        fn ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd: *mut c_void,
            revision: u32,
            info: u32,
            out: *mut *mut u16,
            len: *mut u32,
        ) -> i32;
    }

    /// FOLDERID_LocalAppData {F1B32785-6FBA-4FCF-9D55-7B8E7F157091}.
    const FOLDERID_LOCAL_APP_DATA: Guid =
        Guid { data1: 0xF1B3_2785, data2: 0x6FBA, data3: 0x4FCF, data4: [0x9D, 0x55, 0x7B, 0x8E, 0x7F, 0x15, 0x70, 0x91] };
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const FILE_READ_DATA: u32 = 0x1;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const READ_CONTROL: u32 = 0x2_0000;
    const SYNCHRONIZE: u32 = 0x10_0000;
    /// FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE: a concurrent export can still replace the file. No DELETE access is asked.
    const SHARE_ALL: u32 = 0x7;
    const SE_FILE_OBJECT: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 4;
    const MAX_WIDE: usize = 32_767;

    /// Frees a buffer that the OS allocated with LocalAlloc.
    struct LocalBuf(*mut c_void);
    impl Drop for LocalBuf {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the pointer came from an OS call that documents LocalFree as its release function; it is freed once.
                unsafe { LocalFree(self.0) };
            }
        }
    }

    /// Reads a NUL-terminated wide string of at most `MAX_WIDE` units.
    fn wide_to_path(p: *const u16) -> Option<PathBuf> {
        let mut units = Vec::new();
        for i in 0..MAX_WIDE {
            // SAFETY: `p` is a NUL-terminated string from SHGetKnownFolderPath; the loop stops at the NUL or the bound.
            let u = unsafe { *p.add(i) };
            if u == 0 {
                return Some(PathBuf::from(std::ffi::OsString::from_wide(&units)));
            }
            units.push(u);
        }
        None
    }

    pub fn base() -> Option<PathBuf> {
        let mut out: *mut u16 = null_mut();
        // SAFETY: the GUID is a valid constant, flags 0 (KF_FLAG_DEFAULT), no token, `out` is a valid out-parameter.
        let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_LOCAL_APP_DATA, 0, null_mut(), &mut out) };
        let path = if hr == 0 && !out.is_null() { wide_to_path(out) } else { None };
        if !out.is_null() {
            // SAFETY: the documented release function for the SHGetKnownFolderPath buffer; called once, also on failure.
            unsafe { CoTaskMemFree(out as *mut c_void) };
        }
        path
    }

    pub fn is_network(p: &Path) -> bool {
        let s: Vec<u16> = p.as_os_str().encode_wide().take(2).collect();
        s.len() == 2 && (s[0] == u16::from(b'\\') || s[0] == u16::from(b'/')) && (s[1] == u16::from(b'\\') || s[1] == u16::from(b'/'))
    }

    pub fn is_link(m: &Metadata) -> bool {
        m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || m.file_type().is_symlink()
    }

    fn open(path: &Path, access: u32, flags: u32) -> Result<File, ReadFailure> {
        OpenOptions::new().access_mode(access).share_mode(SHARE_ALL).custom_flags(flags).open(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ReadFailure::Missing,
            _ => ReadFailure::ReadFailed,
        })
    }

    pub fn open_dir(path: &Path) -> Result<File, ReadFailure> {
        let dir = open(path, READ_CONTROL | FILE_READ_ATTRIBUTES | SYNCHRONIZE, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)?;
        let info = by_handle(&dir)?;
        if info.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || info.attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(ReadFailure::PathRefused);
        }
        Ok(dir)
    }

    pub fn open_file(path: &Path) -> Result<File, ReadFailure> {
        let file = open(path, FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE, FILE_FLAG_OPEN_REPARSE_POINT)?;
        if by_handle(&file)?.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(ReadFailure::PathRefused);
        }
        Ok(file)
    }

    fn by_handle(f: &File) -> Result<ByHandleInfo, ReadFailure> {
        let mut info = ByHandleInfo::default();
        // SAFETY: `f` owns a valid handle; `info` is a correctly sized, writable BY_HANDLE_FILE_INFORMATION.
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
            return Err(ReadFailure::ReadFailed);
        }
        Ok(info)
    }

    pub fn handle_identity(f: &File) -> Result<Identity, ReadFailure> {
        let i = by_handle(f)?;
        Ok(Identity {
            volume: u64::from(i.volume_serial),
            index: (u64::from(i.index_high) << 32) | u64::from(i.index_low),
            size: (u64::from(i.size_high) << 32) | u64::from(i.size_low),
            modified: i128::from((u64::from(i.written.high) << 32) | u64::from(i.written.low)),
            links: u64::from(i.links),
            plain_file: i.attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) == 0,
        })
    }

    /// The identity of what the NAME points to now (a fresh no-follow open with attribute access only).
    pub fn name_identity(path: &Path) -> Result<Identity, ReadFailure> {
        let f = open(path, FILE_READ_ATTRIBUTES | SYNCHRONIZE, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)?;
        handle_identity(&f)
    }

    /// The OS-reported path of the open handle must be the expected path (case-insensitive, `\\?\` removed). UNC is refused.
    pub fn final_path_is(f: &File, expected: &Path) -> Result<bool, ReadFailure> {
        let mut buf = vec![0u16; MAX_WIDE + 1];
        // SAFETY: `f` owns a valid handle; `buf` has `buf.len()` writable units; flags 0 = normalized DOS path.
        let n = unsafe { GetFinalPathNameByHandleW(f.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
        if n == 0 || n >= buf.len() {
            return Err(ReadFailure::ReadFailed);
        }
        let got = String::from_utf16_lossy(&buf[..n]);
        if got.to_ascii_uppercase().starts_with(r"\\?\UNC\") {
            return Ok(false);
        }
        let got = got.strip_prefix(r"\\?\").unwrap_or(&got);
        let want = expected.to_string_lossy();
        Ok(got.to_lowercase() == want.to_lowercase())
    }

    /// Exact rule: the DACL rendered as SDDL equals `OWNER_ONLY_SDDL`.
    pub fn is_owner_only(dir: &File) -> Result<bool, ReadFailure> {
        let mut dacl: *mut c_void = null_mut();
        let mut sd: *mut c_void = null_mut();
        // SAFETY: valid handle opened with READ_CONTROL; every out-parameter is a valid local or null where optional.
        let rc = unsafe {
            GetSecurityInfo(
                dir.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut sd,
            )
        };
        let _sd = LocalBuf(sd);
        if rc != 0 || sd.is_null() {
            return Err(ReadFailure::ReadFailed);
        }
        let mut text: *mut u16 = null_mut();
        let mut len = 0u32;
        // SAFETY: `sd` came from GetSecurityInfo; `text` receives a LocalAlloc'd string of `len` units including the NUL.
        let ok = unsafe { ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, 1, DACL_SECURITY_INFORMATION, &mut text, &mut len) };
        let _text = LocalBuf(text as *mut c_void);
        if ok == 0 || text.is_null() || len as usize > MAX_WIDE {
            return Err(ReadFailure::ReadFailed);
        }
        // SAFETY: `text` points to `len` initialized units written by the call above; the trailing NUL is excluded.
        let units = unsafe { std::slice::from_raw_parts(text, (len as usize).saturating_sub(1)) };
        Ok(String::from_utf16_lossy(units) == OWNER_ONLY_SDDL)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// macOS
// ---------------------------------------------------------------------------------------------------------------------
#[cfg(target_os = "macos")]
mod os {
    use super::{Identity, ReadFailure};
    use std::ffi::{c_char, c_int};
    use std::fs::{File, Metadata, OpenOptions};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::os::unix::io::AsRawFd;
    use std::path::{Path, PathBuf};

    extern "C" {
        fn geteuid() -> u32;
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    }

    const O_NONBLOCK: i32 = 0x0004;
    const O_NOFOLLOW: i32 = 0x0100;
    const O_DIRECTORY: i32 = 0x0010_0000;
    const F_GETPATH: c_int = 50;
    const MAXPATHLEN: usize = 1024;

    /// `$HOME/Library/Application Support`, exactly as the desktop (Tauri/dirs) resolves it. `HOME` must be absolute.
    pub fn base() -> Option<PathBuf> {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        if !home.is_absolute() {
            return None;
        }
        Some(home.join("Library").join("Application Support"))
    }

    pub fn is_network(_: &Path) -> bool {
        false
    }

    pub fn is_link(m: &Metadata) -> bool {
        m.file_type().is_symlink()
    }

    fn open(path: &Path, flags: i32) -> Result<File, ReadFailure> {
        OpenOptions::new().read(true).custom_flags(flags).open(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ReadFailure::Missing,
            _ if e.raw_os_error() == Some(62) => ReadFailure::PathRefused,
            _ => ReadFailure::ReadFailed,
        })
    }

    pub fn open_dir(path: &Path) -> Result<File, ReadFailure> {
        let dir = open(path, O_NOFOLLOW | O_DIRECTORY | O_NONBLOCK)?;
        if !dir.metadata().map_err(|_| ReadFailure::ReadFailed)?.is_dir() {
            return Err(ReadFailure::PathRefused);
        }
        Ok(dir)
    }

    /// `O_NONBLOCK`: a FIFO at the name cannot block the server; it is then refused as not a plain file.
    pub fn open_file(path: &Path) -> Result<File, ReadFailure> {
        open(path, O_NOFOLLOW | O_NONBLOCK)
    }

    fn identity(m: &Metadata) -> Identity {
        Identity {
            volume: m.dev(),
            index: m.ino(),
            size: m.size(),
            modified: i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec()),
            links: m.nlink(),
            plain_file: m.file_type().is_file(),
        }
    }

    pub fn handle_identity(f: &File) -> Result<Identity, ReadFailure> {
        f.metadata().map(|m| identity(&m)).map_err(|_| ReadFailure::ReadFailed)
    }

    pub fn name_identity(path: &Path) -> Result<Identity, ReadFailure> {
        std::fs::symlink_metadata(path).map(|m| identity(&m)).map_err(|_| ReadFailure::ReadFailed)
    }

    pub fn final_path_is(f: &File, expected: &Path) -> Result<bool, ReadFailure> {
        let mut buf = [0u8; MAXPATHLEN];
        // SAFETY: `f` owns a valid descriptor; F_GETPATH writes at most MAXPATHLEN bytes (a NUL-terminated path) into `buf`.
        if unsafe { fcntl(f.as_raw_fd(), F_GETPATH, buf.as_mut_ptr() as *mut c_char) } == -1 {
            return Err(ReadFailure::ReadFailed);
        }
        let n = buf.iter().position(|b| *b == 0).ok_or(ReadFailure::ReadFailed)?;
        Ok(&buf[..n] == expected.as_os_str().as_bytes())
    }

    /// Exact rule: owned by the effective user and no group/other permission bit.
    pub fn is_owner_only(dir: &File) -> Result<bool, ReadFailure> {
        let m = dir.metadata().map_err(|_| ReadFailure::ReadFailed)?;
        // SAFETY: geteuid has no preconditions and cannot fail.
        let euid = unsafe { geteuid() };
        Ok(m.uid() == euid && m.mode() & 0o077 == 0)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Other systems: no supported location.
// ---------------------------------------------------------------------------------------------------------------------
#[cfg(not(any(windows, target_os = "macos")))]
mod os {
    use super::{Identity, ReadFailure};
    use std::fs::{File, Metadata};
    use std::path::{Path, PathBuf};

    pub fn base() -> Option<PathBuf> {
        None
    }
    pub fn is_network(_: &Path) -> bool {
        true
    }
    pub fn is_link(m: &Metadata) -> bool {
        m.file_type().is_symlink()
    }
    pub fn open_dir(_: &Path) -> Result<File, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn open_file(_: &Path) -> Result<File, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn handle_identity(_: &File) -> Result<Identity, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn name_identity(_: &Path) -> Result<Identity, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn final_path_is(_: &File, _: &Path) -> Result<bool, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn is_owner_only(_: &File) -> Result<bool, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
}
