//! S2-C2 / RT-07: the only file reads of this server — two fixed files in one fixed folder: the desktop-exported ECE checkpoint
//! snapshot and (RT-07) the desktop's latest proposal status record. The caller chooses one of the closed `EvidenceFile` values.
//!
//! Contract: `docs/mcp60/C1B_C2_STORAGE_AND_TRUST_CONTRACT.md`, sections 2 and 4.1. This is the only file in the package that may use a
//! file API or `unsafe` (a source-scan test pins that). It opens exactly one fixed folder and one of two fixed file names for reading. It never
//! creates, changes, renames, deletes or lists anything, it follows no link, and it returns closed reasons only: no path and no OS error
//! text leaves this module.
//!
//! LOCATION (RT-02: one per-user contract with the desktop writer, `src-tauri/src/evidence_location.rs`; no environment variable):
//! * Windows: `SHGetKnownFolderPath(FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, <this process's token>)`. The result must lie below
//!   `GetUserProfileDirectoryW(<the same token>)`, must be a drive-letter path (never UNC), and its drive must be a local drive type (removable, fixed or RAM disk: the SAME set as
//!   the writer, `managed_fs_windows.rs`) before anything on it is opened.
//! * macOS: the home folder of the effective user from the user database (`getpwuid_r(geteuid())`), never `HOME`, +
//!   `Library/Application Support`.
//! * Then `com.erentahiroglu.aitoolchainmanager` + `mcp-evidence` + `ece-checkpoint.v1.json`. Any other OS: `SNAPSHOT_LOCATION_UNAVAILABLE`.
//!
//! CONFINEMENT (RT-02). The root of the volume is opened once; every folder below it, and finally the file, is opened RELATIVE TO THE
//! HANDLE OF ITS CHECKED PARENT, without following a link (Windows `NtCreateFile` with a root handle and `FILE_OPEN_REPARSE_POINT`;
//! macOS `openat` with `O_NOFOLLOW`). A folder that is renamed or replaced at the same name after it was checked therefore cannot
//! redirect the read. Every opened folder and the file must be on a LOCAL volume (Windows: no `FILE_REMOTE_DEVICE`; macOS: `MNT_LOCAL`),
//! and the file must be on the same volume as the evidence folder. The evidence folder must be owner-only: Windows: owner SID = the
//! user of this process's token AND the DACL is exactly `OWNER_ONLY_SDDL`; macOS: owned by the effective user,
//! no group/other mode bit and no ALLOW entry in its extended ACL. File identity is the 128-bit `FILE_ID_INFO` on Windows.
//!
//! Test seam: `read_under` takes the base explicitly (a disposable root in tests); `read_under_observed` adds a step callback so that a
//! test can replace folders between the steps. Production code calls neither with anything but the native base.
//!
//! Trust: a `DesktopReported` result is still an UNATTESTED same-user file. These checks only stop the server from being steered to
//! OTHER files (links, junctions, hard links, swapped folders or files, remote volumes); they do not authenticate the writer.

use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const APP_FOLDER: &str = "com.erentahiroglu.aitoolchainmanager";
pub const SNAPSHOT_DIR: &str = "mcp-evidence";
pub const SNAPSHOT_FILE: &str = "ece-checkpoint.v1.json";
/// RT-07: the second fixed file in the same folder (the desktop's latest MCP proposal status record).
#[cfg(feature = "synthetic-e2e")]
pub const STATUS_FILE: &str = "proposal-status.v1.json";

/// RT-07: the closed set of files this reader may open. There is no name input: a caller can only choose one of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceFile {
    CheckpointSnapshot,
    #[cfg(feature = "synthetic-e2e")]
    ProposalStatus,
}

impl EvidenceFile {
    pub fn name(self) -> &'static str {
        match self {
            EvidenceFile::CheckpointSnapshot => SNAPSHOT_FILE,
            #[cfg(feature = "synthetic-e2e")]
            EvidenceFile::ProposalStatus => STATUS_FILE,
        }
    }
}
/// The exact protected DACL the desktop writer sets on `mcp-evidence` (same text as `src-tauri/src/managed_fs_windows.rs`).
pub const OWNER_ONLY_SDDL: &str = "D:P(A;OICI;FA;;;OW)";
/// R2-08 (Windows): the DACL that a file created in that folder has: ONE inherited owner-rights ACE (`ID`), nothing else. The same ACL is
/// rendered with or without the `AI` (auto-inherited) flag, depending on how the file was created, so both texts are accepted and nothing
/// else is (same pair as the desktop writer's `OWNER_ONLY_FILE_SDDLS`; a parity test compares them). Measured: a file that is created
/// with an explicit owner descriptor in a folder with `OWNER_ONLY_SDDL` reads back as the first text.
pub const OWNER_ONLY_FILE_SDDLS: [&str; 2] = ["D:(A;ID;FA;;;OW)", "D:AI(A;ID;FA;;;OW)"];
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
    read_evidence(EvidenceFile::CheckpointSnapshot)
}

/// RT-07: the production read of the proposal status record (keeps the file selector inside this, the only file-API module).
#[cfg(feature = "synthetic-e2e")]
pub fn read_proposal_status() -> Result<Vec<u8>, ReadFailure> {
    read_evidence(EvidenceFile::ProposalStatus)
}

/// RT-07: the production read of one of the closed evidence files.
pub fn read_evidence(which: EvidenceFile) -> Result<Vec<u8>, ReadFailure> {
    let base = os::base().ok_or(ReadFailure::LocationUnavailable)?;
    read_file_under(&base, which, &mut |_| {})
}

/// Test evidence only (RT-02): the native per-user base (LocalAppData / Application Support), so that a test can show that the process
/// environment does not move it. Never used by a tool; no path is ever part of a tool answer.
#[doc(hidden)]
pub fn base_location() -> Option<PathBuf> {
    os::base()
}

/// The testable core: `base` plays the role of LocalAppData / Application Support. It must be absolute and free of links.
pub fn read_under(base: &Path) -> Result<Vec<u8>, ReadFailure> {
    read_file_under(base, EvidenceFile::CheckpointSnapshot, &mut |_| {})
}

/// `read_under` with a callback at fixed steps: `"folder-checked"` (the evidence folder is open and checked, the file is not yet open)
/// and `"file-opened"` (the file is open, nothing read). Tests use it to replace folders or files between the steps.
#[doc(hidden)]
pub fn read_under_observed(base: &Path, observe: &mut dyn FnMut(&'static str)) -> Result<Vec<u8>, ReadFailure> {
    read_file_under(base, EvidenceFile::CheckpointSnapshot, observe)
}

/// R3.3 (R31-01): the NATIVE identity of an opened folder, in the two-number form the desktop test setup records in its fixture pin
/// (Windows: volume serial + 64-bit file index of `BY_HANDLE_FILE_INFORMATION`; macOS: `st_dev` + `st_ino`). Never a path, never a name.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderId {
    pub volume: u64,
    pub object: u64,
}

/// R3.3 (R31-01): what a disposable fixture expects: the identity of its root folder (`base`) and of its application folder. The values come
/// from the fixture pin, which the CI test setup writes OUTSIDE the root. Test seam only: no tool, no environment variable and no argument
/// of the server can supply it.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundFixture {
    pub root: FolderId,
    pub app: FolderId,
}

/// The one algorithm for every evidence file (RT-02 steps 1 to 5). `which` only selects the fixed file name in the checked folder.
#[doc(hidden)]
pub fn read_file_under(base: &Path, which: EvidenceFile, observe: &mut dyn FnMut(&'static str)) -> Result<Vec<u8>, ReadFailure> {
    read_file_core(base, which, None, observe)
}

/// R3.3 (R31-01): the same algorithm, bound to a disposable fixture. The root folder and the application folder are opened by the normal
/// handle walk; their NATIVE identities are read from THOSE open handles and compared with `bound` BEFORE anything below them is opened. The
/// walk then goes on from the same handles (no second open by name), so a root or an application folder that was replaced by another plain
/// folder cannot satisfy the read, even when the replacement holds a valid-looking file. A mismatch is `PathRefused`, and `observe` is told
/// `"fixture-root-mismatch"` or `"fixture-app-mismatch"` first, so a test can tell it from every other refusal. After the checks `observe`
/// receives `"fixture-identity-verified"`.
#[doc(hidden)]
pub fn read_file_under_bound(
    base: &Path,
    which: EvidenceFile,
    bound: &BoundFixture,
    observe: &mut dyn FnMut(&'static str),
) -> Result<Vec<u8>, ReadFailure> {
    read_file_core(base, which, Some(bound), observe)
}

/// R3.3 (R31-01) TEST SEAM: the identities a fixture pin would hold for `base`, captured with the SAME handle walk (no link followed). It lets
/// the reader's own tests build a pin without a second, path-based identity API. The server never calls it.
#[doc(hidden)]
pub fn capture_fixture_ids(base: &Path) -> Result<BoundFixture, ReadFailure> {
    if !base.is_absolute() {
        return Err(ReadFailure::LocationUnavailable);
    }
    let (root, mut names) = os::split(base)?;
    if names.is_empty() {
        return Err(ReadFailure::PathRefused);
    }
    names.push(OsString::from(APP_FOLDER));
    let mut dir = os::open_root(&root)?;
    let mut ids = Vec::new();
    for (i, name) in names.iter().enumerate() {
        dir = os::open_child_dir(&dir, name, false)?;
        if i + 2 >= names.len() {
            ids.push(os::folder_id(&dir)?);
        }
    }
    Ok(BoundFixture { root: ids[0], app: ids[1] })
}

fn read_file_core(
    base: &Path,
    which: EvidenceFile,
    bound: Option<&BoundFixture>,
    observe: &mut dyn FnMut(&'static str),
) -> Result<Vec<u8>, ReadFailure> {
    let file_name = which.name();
    if !base.is_absolute() {
        return Err(ReadFailure::LocationUnavailable);
    }
    // Step 1: the base as a local root and plain names (no `..`, no UNC, no device path).
    let (root, mut names) = os::split(base)?;
    if bound.is_some() && names.is_empty() {
        return Err(ReadFailure::PathRefused); // a fixture root is a folder BELOW the volume root
    }
    names.push(OsString::from(APP_FOLDER));
    names.push(OsString::from(SNAPSHOT_DIR));

    // Step 2: from the root down, each folder relative to the handle of its checked parent; no link is followed.
    let mut dir = os::open_root(&root)?;
    let last = names.len() - 1;
    let mut parent_volume = None;
    for (i, name) in names.iter().enumerate() {
        if i == last {
            // CR-02: the evidence folder must be on the same volume as its application parent, as the writer requires (no mount at the folder).
            parent_volume = Some(os::handle_identity(&dir)?.volume);
        }
        dir = os::open_child_dir(&dir, name, i == last)?;
        if let Some(b) = bound {
            // R3.3: `names` ends with `<root>`, the application folder and the evidence folder (the last two were pushed above).
            let (root_at, app_at) = (names.len() - 3, names.len() - 2);
            if i == root_at || i == app_at {
                let (want, event) = if i == root_at { (b.root, "fixture-root-mismatch") } else { (b.app, "fixture-app-mismatch") };
                if os::folder_id(&dir)? != want {
                    observe(event);
                    return Err(ReadFailure::PathRefused);
                }
                if i == app_at {
                    observe("fixture-identity-verified");
                }
            }
        }
    }

    // Step 3: the evidence folder's owner-only protection.
    if !os::is_owner_only(&dir)? {
        return Err(ReadFailure::FolderNotOwnerOnly);
    }
    if Some(os::handle_identity(&dir)?.volume) != parent_volume {
        return Err(ReadFailure::PathRefused);
    }
    observe("folder-checked");

    // Step 4: the file, relative to the checked folder handle; checks through its own handle.
    let mut file = os::open_child_file(&dir, file_name)?;
    observe("file-opened");
    let first = os::handle_identity(&file)?;
    if !first.plain_file {
        return Err(ReadFailure::NotRegularFile);
    }
    if first.links != 1 {
        return Err(ReadFailure::HardLinked);
    }
    // CR-02: the final file must belong to the same principal rule as its folder (a foreign owner is refused like any refused path).
    if !os::is_owner_only_file(&file)? {
        return Err(ReadFailure::PathRefused);
    }
    if first.volume != os::handle_identity(&dir)?.volume || !os::is_local(&file)? {
        return Err(ReadFailure::PathRefused);
    }
    if first.size == 0 {
        return Err(ReadFailure::Empty);
    }
    if first.size >= READ_LIMIT {
        return Err(ReadFailure::TooLarge);
    }

    // Step 5: bounded read, re-check, second read, final check of the name (relative to the same folder handle).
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
    match os::child_identity(&dir, file_name) {
        Ok(now) if now == first => Ok(bytes),
        _ => Err(ReadFailure::ChangedDuringRead),
    }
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
    index: u128,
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
    use super::{FolderId, Identity, ReadFailure, OWNER_ONLY_SDDL};
    use std::ffi::{c_void, OsStr, OsString};
    use std::fs::File;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::{Component, Path, PathBuf, Prefix};
    use std::ptr::{null, null_mut};

    type Handle = *mut c_void;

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

    /// FILE_ID_INFO: 64-bit volume serial number + 128-bit file id.
    #[repr(C)]
    #[derive(Default)]
    struct FileIdInfo {
        volume_serial: u64,
        file_id: [u8; 16],
    }

    /// FILE_FS_DEVICE_INFORMATION.
    #[repr(C)]
    #[derive(Default)]
    struct DeviceInfo {
        _device_type: u32,
        characteristics: u32,
    }

    #[repr(C)]
    #[allow(dead_code)] // read by the OS
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *const u16,
    }

    #[repr(C)]
    #[allow(dead_code)] // read by the OS
    struct ObjectAttributes {
        length: u32,
        root: Handle,
        name: *const UnicodeString,
        attributes: u32,
        security_descriptor: *const c_void,
        qos: *const c_void,
    }

    #[repr(C)]
    #[allow(dead_code)] // read by the OS
    struct Iosb {
        status: isize,
        information: usize,
    }

    #[link(name = "shell32", kind = "raw-dylib")]
    extern "system" {
        fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: Handle, path: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32", kind = "raw-dylib")]
    extern "system" {
        fn CoTaskMemFree(mem: *mut c_void);
    }
    #[link(name = "userenv", kind = "raw-dylib")]
    extern "system" {
        fn GetUserProfileDirectoryW(token: Handle, dir: *mut u16, size: *mut u32) -> i32;
    }
    #[link(name = "kernel32", kind = "raw-dylib")]
    extern "system" {
        fn GetFileInformationByHandle(file: Handle, info: *mut ByHandleInfo) -> i32;
        fn GetFileInformationByHandleEx(file: Handle, class: i32, info: *mut c_void, size: u32) -> i32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetCurrentProcess() -> Handle;
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }
    #[link(name = "advapi32", kind = "raw-dylib")]
    extern "system" {
        fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        fn GetTokenInformation(token: Handle, class: i32, info: *mut c_void, length: u32, needed: *mut u32) -> i32;
        fn EqualSid(a: *mut c_void, b: *mut c_void) -> i32;
        fn GetSecurityInfo(
            handle: Handle,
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
    #[link(name = "ntdll", kind = "raw-dylib")]
    extern "system" {
        fn NtCreateFile(
            file: *mut Handle,
            access: u32,
            attributes: *const ObjectAttributes,
            iosb: *mut Iosb,
            allocation: *const i64,
            file_attributes: u32,
            share: u32,
            disposition: u32,
            options: u32,
            ea: *const c_void,
            ea_length: u32,
        ) -> i32;
        fn NtQueryVolumeInformationFile(file: Handle, iosb: *mut Iosb, info: *mut c_void, length: u32, class: i32) -> i32;
    }

    /// FOLDERID_LocalAppData {F1B32785-6FBA-4FCF-9D55-7B8E7F157091}.
    const FOLDERID_LOCAL_APP_DATA: Guid =
        Guid { data1: 0xF1B3_2785, data2: 0x6FBA, data3: 0x4FCF, data4: [0x9D, 0x55, 0x7B, 0x8E, 0x7F, 0x15, 0x70, 0x91] };
    /// Do not touch the folder while resolving it (no verification access before the checks below).
    const KF_FLAG_DONT_VERIFY: u32 = 0x0000_4000;
    const TOKEN_DUPLICATE: u32 = 0x2;
    const TOKEN_IMPERSONATE: u32 = 0x4;
    const TOKEN_QUERY: u32 = 0x8;
    const TOKEN_USER_CLASS: i32 = 1;
    /// The writer's set (`managed_fs_windows.rs`): DRIVE_REMOVABLE, DRIVE_FIXED, DRIVE_RAMDISK. Network, CD-ROM, unknown: refused.
    const LOCAL_DRIVE_TYPES: [u32; 3] = [2, 3, 6];
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const FILE_READ_DATA: u32 = 0x1;
    const FILE_TRAVERSE: u32 = 0x20;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const READ_CONTROL: u32 = 0x2_0000;
    const SYNCHRONIZE: u32 = 0x10_0000;
    /// FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE: a concurrent export can still replace the file. No DELETE access is asked.
    const SHARE_ALL: u32 = 0x7;
    /// The only disposition this module uses: open an existing object, never create one.
    const FILE_OPEN: u32 = 1;
    const FILE_DIRECTORY_FILE: u32 = 0x1;
    const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x20;
    const FILE_NON_DIRECTORY_FILE: u32 = 0x40;
    const FILE_OPEN_REPARSE_POINT: u32 = 0x20_0000;
    const OBJ_CASE_INSENSITIVE: u32 = 0x40;
    const FILE_ID_INFO_CLASS: i32 = 18;
    const FILE_FS_DEVICE_INFORMATION: i32 = 4;
    const FILE_REMOTE_DEVICE: u32 = 0x10;
    const SE_FILE_OBJECT: u32 = 1;
    const OWNER_SECURITY_INFORMATION: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 4;
    const STATUS_OBJECT_NAME_NOT_FOUND: i32 = 0xC000_0034_u32 as i32;
    const STATUS_OBJECT_PATH_NOT_FOUND: i32 = 0xC000_003A_u32 as i32;
    const STATUS_FILE_IS_A_DIRECTORY: i32 = 0xC000_00BA_u32 as i32;
    const STATUS_NOT_A_DIRECTORY: i32 = 0xC000_0103_u32 as i32;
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
                return Some(PathBuf::from(OsString::from_wide(&units)));
            }
            units.push(u);
        }
        None
    }

    fn process_token(access: u32) -> Option<OwnedHandle> {
        let mut t: Handle = null_mut();
        // SAFETY: GetCurrentProcess returns a pseudo-handle that is never closed; `t` is a valid out-parameter.
        if unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut t) } == 0 || t.is_null() {
            return None;
        }
        // SAFETY: `t` is a new token handle owned only here; OwnedHandle closes it exactly once.
        Some(unsafe { OwnedHandle::from_raw_handle(t) })
    }

    fn profile_dir(token: &OwnedHandle) -> Option<PathBuf> {
        let mut size: u32 = 0;
        // SAFETY: a null buffer asks for the needed size (in UTF-16 units, NUL included); `size` is a valid out-parameter.
        unsafe { GetUserProfileDirectoryW(token.as_raw_handle(), null_mut(), &mut size) };
        if size == 0 || size as usize > MAX_WIDE {
            return None;
        }
        let mut buf = vec![0u16; size as usize];
        let mut len = size;
        // SAFETY: `buf` has `len` writable units.
        if unsafe { GetUserProfileDirectoryW(token.as_raw_handle(), buf.as_mut_ptr(), &mut len) } == 0 {
            return None;
        }
        let n = buf.iter().position(|u| *u == 0)?;
        Some(PathBuf::from(OsString::from_wide(&buf[..n])))
    }

    /// True when `inner` is strictly below `outer` (component by component, letters compared case-insensitively).
    fn strictly_below(outer: &Path, inner: &Path) -> bool {
        let fold = |p: &Path| -> Vec<String> { p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect() };
        let (o, i) = (fold(outer), fold(inner));
        i.len() > o.len() && i[..o.len()] == o[..]
    }

    pub fn base() -> Option<PathBuf> {
        let token = process_token(TOKEN_QUERY | TOKEN_IMPERSONATE | TOKEN_DUPLICATE)?;
        let mut out: *mut u16 = null_mut();
        // SAFETY: the GUID is a valid constant, the token is open with the documented rights, `out` is a valid out-parameter.
        let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_LOCAL_APP_DATA, KF_FLAG_DONT_VERIFY, token.as_raw_handle(), &mut out) };
        let local = if hr == 0 && !out.is_null() { wide_to_path(out) } else { None };
        if !out.is_null() {
            // SAFETY: the documented release function for the SHGetKnownFolderPath buffer; called once, also on failure.
            unsafe { CoTaskMemFree(out as *mut c_void) };
        }
        let local = local?;
        let profile = profile_dir(&token)?;
        strictly_below(&profile, &local).then_some(local)
    }

    /// A drive letter and the plain names below its root. Anything else (UNC, device, `..`) is unavailable.
    pub struct Root(u8);

    pub fn split(base: &Path) -> Result<(Root, Vec<OsString>), ReadFailure> {
        let mut parts = base.components();
        let letter = match parts.next() {
            Some(Component::Prefix(p)) => match p.kind() {
                Prefix::Disk(l) | Prefix::VerbatimDisk(l) if l.is_ascii_alphabetic() => l.to_ascii_uppercase(),
                _ => return Err(ReadFailure::LocationUnavailable),
            },
            _ => return Err(ReadFailure::LocationUnavailable),
        };
        if !matches!(parts.next(), Some(Component::RootDir)) {
            return Err(ReadFailure::LocationUnavailable);
        }
        let mut names = Vec::new();
        for c in parts {
            match c {
                Component::Normal(n) => names.push(n.to_os_string()),
                _ => return Err(ReadFailure::LocationUnavailable),
            }
        }
        Ok((Root(letter), names))
    }

    /// One `NtCreateFile` with `FILE_OPEN` (never creates). `root` is the parent handle (null for an absolute NT path).
    fn nt_open(root: Handle, name: &[u16], access: u32, options: u32) -> Result<File, i32> {
        if name.is_empty() || name.len() > 4096 {
            return Err(STATUS_OBJECT_NAME_NOT_FOUND);
        }
        let bytes = (name.len() * 2) as u16;
        let us = UnicodeString { length: bytes, maximum_length: bytes, buffer: name.as_ptr() };
        let oa = ObjectAttributes {
            length: std::mem::size_of::<ObjectAttributes>() as u32,
            root,
            name: &us,
            attributes: OBJ_CASE_INSENSITIVE,
            security_descriptor: null(),
            qos: null(),
        };
        let mut h: Handle = null_mut();
        let mut iosb = Iosb { status: 0, information: 0 };
        // SAFETY: all pointers refer to live locals; `root` is null or a handle the caller keeps open for the whole call.
        let st = unsafe { NtCreateFile(&mut h, access, &oa, &mut iosb, null(), 0, SHARE_ALL, FILE_OPEN, options, null(), 0) };
        if st < 0 || h.is_null() {
            return Err(st);
        }
        // SAFETY: `h` is a new handle owned only here; File closes it exactly once.
        Ok(unsafe { File::from_raw_handle(h) })
    }

    fn by_handle(f: &File) -> Result<ByHandleInfo, ReadFailure> {
        let mut info = ByHandleInfo::default();
        // SAFETY: `f` owns a valid handle; `info` is a correctly sized, writable BY_HANDLE_FILE_INFORMATION.
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
            return Err(ReadFailure::ReadFailed);
        }
        Ok(info)
    }

    /// R3.3: the identity of an OPEN folder in the desktop's two-number form (BY_HANDLE_FILE_INFORMATION; same call the writer uses).
    pub fn folder_id(f: &File) -> Result<FolderId, ReadFailure> {
        let i = by_handle(f)?;
        if i.attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(ReadFailure::PathRefused);
        }
        Ok(FolderId { volume: u64::from(i.volume_serial), object: (u64::from(i.index_high) << 32) | u64::from(i.index_low) })
    }

    pub fn is_local(f: &File) -> Result<bool, ReadFailure> {
        let mut info = DeviceInfo::default();
        let mut iosb = Iosb { status: 0, information: 0 };
        // SAFETY: `f` owns a valid handle; `info` is a writable FILE_FS_DEVICE_INFORMATION of the given size.
        let st = unsafe {
            NtQueryVolumeInformationFile(
                f.as_raw_handle(),
                &mut iosb,
                &mut info as *mut DeviceInfo as *mut c_void,
                std::mem::size_of::<DeviceInfo>() as u32,
                FILE_FS_DEVICE_INFORMATION,
            )
        };
        if st < 0 {
            return Err(ReadFailure::ReadFailed);
        }
        Ok(info.characteristics & FILE_REMOTE_DEVICE == 0)
    }

    pub fn open_root(root: &Root) -> Result<File, ReadFailure> {
        let dos: [u16; 4] = [u16::from(root.0), u16::from(b':'), u16::from(b'\\'), 0];
        // SAFETY: `dos` is a NUL-terminated "X:\" string. The call asks the mount manager only; it opens nothing on the volume.
        if !LOCAL_DRIVE_TYPES.contains(&unsafe { GetDriveTypeW(dos.as_ptr()) }) {
            return Err(ReadFailure::LocationUnavailable);
        }
        let nt: Vec<u16> = format!(r"\??\{}:\", root.0 as char).encode_utf16().collect();
        let d = nt_open(
            null_mut(),
            &nt,
            FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT,
        )
        .map_err(|_| ReadFailure::LocationUnavailable)?;
        if !is_local(&d)? {
            return Err(ReadFailure::LocationUnavailable);
        }
        Ok(d)
    }

    pub fn open_child_dir(parent: &File, name: &OsStr, evidence_folder: bool) -> Result<File, ReadFailure> {
        let w: Vec<u16> = name.encode_wide().collect();
        // the same rights as the desktop's chain walk, without listing; READ_CONTROL only for the evidence folder (owner + DACL)
        let access = FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE | if evidence_folder { READ_CONTROL } else { 0 };
        let options = FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT;
        let d = nt_open(parent.as_raw_handle(), &w, access, options).map_err(|st| match st {
            STATUS_OBJECT_NAME_NOT_FOUND | STATUS_OBJECT_PATH_NOT_FOUND => ReadFailure::Missing,
            STATUS_NOT_A_DIRECTORY => ReadFailure::PathRefused,
            _ => ReadFailure::ReadFailed,
        })?;
        let info = by_handle(&d)?;
        if info.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || info.attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(ReadFailure::PathRefused);
        }
        if !is_local(&d)? {
            return Err(ReadFailure::PathRefused);
        }
        Ok(d)
    }

    pub fn open_child_file(dir: &File, name: &str) -> Result<File, ReadFailure> {
        let w: Vec<u16> = name.encode_utf16().collect();
        let options = FILE_NON_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT;
        let f = nt_open(dir.as_raw_handle(), &w, FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE | READ_CONTROL, options).map_err(
            |st| match st {
                STATUS_OBJECT_NAME_NOT_FOUND | STATUS_OBJECT_PATH_NOT_FOUND => ReadFailure::Missing,
                STATUS_FILE_IS_A_DIRECTORY => ReadFailure::NotRegularFile,
                _ => ReadFailure::ReadFailed,
            },
        )?;
        if by_handle(&f)?.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(ReadFailure::PathRefused);
        }
        Ok(f)
    }

    /// The identity of what the name in `dir` is now (a fresh relative no-follow open with attribute access only).
    pub fn child_identity(dir: &File, name: &str) -> Result<Identity, ReadFailure> {
        let w: Vec<u16> = name.encode_utf16().collect();
        let options = FILE_NON_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT;
        let f =
            nt_open(dir.as_raw_handle(), &w, FILE_READ_ATTRIBUTES | SYNCHRONIZE, options).map_err(|_| ReadFailure::ChangedDuringRead)?;
        handle_identity(&f)
    }

    pub fn handle_identity(f: &File) -> Result<Identity, ReadFailure> {
        let i = by_handle(f)?;
        let mut id = FileIdInfo::default();
        // SAFETY: `f` owns a valid handle; `id` is a writable FILE_ID_INFO of the given size.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                f.as_raw_handle(),
                FILE_ID_INFO_CLASS,
                &mut id as *mut FileIdInfo as *mut c_void,
                std::mem::size_of::<FileIdInfo>() as u32,
            )
        };
        if ok == 0 {
            return Err(ReadFailure::ReadFailed);
        }
        Ok(Identity {
            volume: id.volume_serial,
            index: u128::from_le_bytes(id.file_id),
            size: (u64::from(i.size_high) << 32) | u64::from(i.size_low),
            modified: i128::from((u64::from(i.written.high) << 32) | u64::from(i.written.low)),
            links: u64::from(i.links),
            plain_file: i.attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) == 0,
        })
    }

    /// True when the token's SID of `class` (TokenUser or TokenOwner; both structures start with the SID pointer) equals `sid`.
    fn token_sid_is(token: &OwnedHandle, class: i32, sid: *mut c_void) -> Result<bool, ReadFailure> {
        let mut need = 0u32;
        // SAFETY: a null buffer of length 0 asks for the needed size; `need` is a valid out-parameter.
        unsafe { GetTokenInformation(token.as_raw_handle(), class, null_mut(), 0, &mut need) };
        if need == 0 || need > 4096 {
            return Err(ReadFailure::ReadFailed);
        }
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        // SAFETY: `buf` is 8-byte aligned and has at least `need` writable bytes.
        if unsafe { GetTokenInformation(token.as_raw_handle(), class, buf.as_mut_ptr() as *mut c_void, need, &mut need) } == 0 {
            return Err(ReadFailure::ReadFailed);
        }
        // SAFETY: TOKEN_USER and TOKEN_OWNER both begin with a SID pointer, which points into `buf` (alive for this scope).
        let token_sid = unsafe { *(buf.as_ptr() as *const *mut c_void) };
        // SAFETY: both SIDs are valid for this scope (one inside `buf`, one inside the caller's security descriptor).
        Ok(!token_sid.is_null() && unsafe { EqualSid(token_sid, sid) } != 0)
    }

    /// CR-02 and R2-08: the final file has the same owner rule as the evidence folder (this process's user) AND exactly the owner-only file
    /// DACL (`OWNER_ONLY_FILE_SDDLS`), read from the open handle now.
    pub fn is_owner_only_file(f: &File) -> Result<bool, ReadFailure> {
        owner_and_dacl_are(f, &super::OWNER_ONLY_FILE_SDDLS)
    }

    /// Exact rule: the owner is this process's user AND the DACL rendered as SDDL equals `OWNER_ONLY_SDDL`.
    pub fn is_owner_only(dir: &File) -> Result<bool, ReadFailure> {
        owner_and_dacl_are(dir, &[OWNER_ONLY_SDDL])
    }

    fn owner_and_dacl_are(dir: &File, accepted: &[&str]) -> Result<bool, ReadFailure> {
        let mut owner: *mut c_void = null_mut();
        let mut dacl: *mut c_void = null_mut();
        let mut sd: *mut c_void = null_mut();
        // SAFETY: valid handle opened with READ_CONTROL; every out-parameter is a valid local or null where optional.
        let rc = unsafe {
            GetSecurityInfo(
                dir.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut sd,
            )
        };
        let _sd = LocalBuf(sd);
        if rc != 0 || sd.is_null() || owner.is_null() {
            return Err(ReadFailure::ReadFailed);
        }
        let token = process_token(TOKEN_QUERY).ok_or(ReadFailure::ReadFailed)?;
        if !super::owner_principal_accepted(token_sid_is(&token, TOKEN_USER_CLASS, owner)?) {
            return Ok(false);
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
        Ok(accepted.contains(&String::from_utf16_lossy(units).as_str()))
    }
}

/// CR-02: the one Windows owner rule, written as data so it can be tested without a token. The evidence folder and its files must be owned
/// by this process's user. There is NO group exception: the desktop writer creates every folder and file with the token's user SID as its
/// explicit owner, so an elevated token does not produce an Administrators-owned object. Any other owner is refused.
#[cfg(any(windows, test))]
pub(crate) fn owner_principal_accepted(owner_is_token_user: bool) -> bool {
    owner_is_token_user
}

#[cfg(test)]
mod owner_rule_tests {
    use super::owner_principal_accepted as accepted;

    #[test]
    fn the_token_user_is_accepted() {
        assert!(accepted(true));
    }

    #[test]
    fn any_other_owner_including_a_group_is_refused() {
        assert!(!accepted(false));
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// macOS
// ---------------------------------------------------------------------------------------------------------------------
#[cfg(target_os = "macos")]
mod os {
    use super::{FolderId, Identity, ReadFailure};
    use std::ffi::{c_char, c_int, c_void, CStr, CString, OsStr, OsString};
    use std::fs::File;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::io::{AsRawFd, FromRawFd};
    use std::path::{Component, Path, PathBuf};
    use std::ptr::null_mut;

    /// `struct passwd` of macOS (`<pwd.h>`).
    #[repr(C)]
    #[allow(dead_code)] // read by the OS
    struct Passwd {
        pw_name: *mut c_char,
        pw_passwd: *mut c_char,
        pw_uid: u32,
        pw_gid: u32,
        pw_change: i64,
        pw_class: *mut c_char,
        pw_gecos: *mut c_char,
        pw_dir: *mut c_char,
        pw_shell: *mut c_char,
        pw_expire: i64,
    }

    extern "C" {
        fn geteuid() -> u32;
        fn getpwuid_r(uid: u32, pwd: *mut Passwd, buf: *mut c_char, buflen: usize, result: *mut *mut Passwd) -> c_int;
        fn openat(fd: c_int, path: *const c_char, flags: c_int, ...) -> c_int;
        #[cfg_attr(target_arch = "x86_64", link_name = "fstatfs$INODE64")]
        fn fstatfs(fd: c_int, buf: *mut c_void) -> c_int;
        fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
        fn acl_get_entry(acl: *mut c_void, entry_id: c_int, entry: *mut *mut c_void) -> c_int;
        fn acl_get_tag_type(entry: *mut c_void, tag: *mut c_int) -> c_int;
        fn acl_free(obj: *mut c_void) -> c_int;
        fn __error() -> *mut c_int;
    }

    const O_NONBLOCK: c_int = 0x0004;
    const O_NOFOLLOW: c_int = 0x0100;
    const O_CLOEXEC: c_int = 0x0100_0000;
    const O_DIRECTORY: c_int = 0x0010_0000;
    const ENOENT: c_int = 2;
    const ENOTDIR: c_int = 20;
    const ELOOP: c_int = 62;
    /// `f_flags` of the 64-bit-inode `struct statfs` is the `u32` at byte offset 64; MNT_LOCAL marks a local file system.
    const STATFS_FLAGS_OFFSET: usize = 64;
    const MNT_LOCAL: u32 = 0x0000_1000;
    const ACL_TYPE_EXTENDED: c_int = 0x0000_0100;
    const ACL_FIRST_ENTRY: c_int = 0;
    const ACL_NEXT_ENTRY: c_int = -1;
    const ACL_EXTENDED_DENY: c_int = 2;

    fn errno() -> c_int {
        // SAFETY: __error returns the calling thread's errno location, valid for the thread's lifetime.
        unsafe { *__error() }
    }

    /// The effective user's home folder from the user database (not `HOME`) + `Library/Application Support`.
    pub fn base() -> Option<PathBuf> {
        // SAFETY: an all-zero `struct passwd` (null pointers, zero numbers) is a valid out-parameter value.
        let mut pwd: Passwd = unsafe { std::mem::zeroed() };
        let mut buf: Vec<c_char> = vec![0; 16 * 1024];
        let mut result: *mut Passwd = null_mut();
        // SAFETY: every pointer refers to a live local; `buf.len()` is the real buffer size.
        let rc = unsafe { getpwuid_r(geteuid(), &mut pwd, buf.as_mut_ptr(), buf.len(), &mut result) };
        if rc != 0 || result.is_null() || pwd.pw_dir.is_null() {
            return None;
        }
        // SAFETY: on success `pw_dir` points to a NUL-terminated string inside `buf`, which is still alive.
        let dir = unsafe { CStr::from_ptr(pwd.pw_dir) };
        let home = PathBuf::from(OsStr::from_bytes(dir.to_bytes()));
        if !home.is_absolute() {
            return None;
        }
        Some(home.join("Library").join("Application Support"))
    }

    pub struct Root;

    pub fn split(base: &Path) -> Result<(Root, Vec<OsString>), ReadFailure> {
        let mut parts = base.components();
        if !matches!(parts.next(), Some(Component::RootDir)) {
            return Err(ReadFailure::LocationUnavailable);
        }
        let mut names = Vec::new();
        for c in parts {
            match c {
                Component::Normal(n) => names.push(n.to_os_string()),
                _ => return Err(ReadFailure::LocationUnavailable),
            }
        }
        Ok((Root, names))
    }

    fn open_at(parent: c_int, name: &OsStr, flags: c_int) -> Result<File, c_int> {
        let c = CString::new(name.as_bytes()).map_err(|_| ENOENT)?;
        // SAFETY: `parent` is an open descriptor (or a valid descriptor for "/"), `c` is NUL-terminated; no mode is passed (no O_CREAT).
        let fd = unsafe { openat(parent, c.as_ptr(), flags | O_CLOEXEC) };
        if fd < 0 {
            return Err(errno());
        }
        // SAFETY: `fd` is a new descriptor owned only here; File closes it exactly once.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    /// R3.3: the identity of an OPEN folder in the desktop's two-number form (`st_dev`, `st_ino`).
    pub fn folder_id(f: &File) -> Result<FolderId, ReadFailure> {
        let m = f.metadata().map_err(|_| ReadFailure::ReadFailed)?;
        if !m.file_type().is_dir() {
            return Err(ReadFailure::PathRefused);
        }
        Ok(FolderId { volume: m.dev(), object: m.ino() })
    }

    pub fn is_local(f: &File) -> Result<bool, ReadFailure> {
        // 4096 bytes, 8-byte aligned: larger than the 2168-byte `struct statfs`.
        let mut buf = [0u64; 512];
        // SAFETY: `f` owns a valid descriptor; `buf` is writable and larger than the structure the call fills in.
        if unsafe { fstatfs(f.as_raw_fd(), buf.as_mut_ptr() as *mut c_void) } != 0 {
            return Err(ReadFailure::ReadFailed);
        }
        let word = buf[STATFS_FLAGS_OFFSET / 8].to_le_bytes();
        let flags = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
        Ok(flags & MNT_LOCAL != 0)
    }

    pub fn open_root(_: &Root) -> Result<File, ReadFailure> {
        // -2 is AT_FDCWD on macOS; "/" is absolute, so openat ignores the descriptor anyway.
        let d = open_at(-2, OsStr::new("/"), O_DIRECTORY | O_NONBLOCK).map_err(|_| ReadFailure::LocationUnavailable)?;
        if !is_local(&d)? {
            return Err(ReadFailure::LocationUnavailable);
        }
        Ok(d)
    }

    pub fn open_child_dir(parent: &File, name: &OsStr, _evidence_folder: bool) -> Result<File, ReadFailure> {
        let d = open_at(parent.as_raw_fd(), name, O_DIRECTORY | O_NOFOLLOW | O_NONBLOCK).map_err(|e| match e {
            ENOENT => ReadFailure::Missing,
            ELOOP | ENOTDIR => ReadFailure::PathRefused,
            _ => ReadFailure::ReadFailed,
        })?;
        if !d.metadata().map_err(|_| ReadFailure::ReadFailed)?.is_dir() || !is_local(&d)? {
            return Err(ReadFailure::PathRefused);
        }
        Ok(d)
    }

    /// `O_NONBLOCK`: a FIFO at the name cannot block the server; it is then refused as not a plain file.
    pub fn open_child_file(dir: &File, name: &str) -> Result<File, ReadFailure> {
        open_at(dir.as_raw_fd(), OsStr::new(name), O_NOFOLLOW | O_NONBLOCK).map_err(|e| match e {
            ENOENT => ReadFailure::Missing,
            ELOOP => ReadFailure::PathRefused,
            _ => ReadFailure::ReadFailed,
        })
    }

    pub fn child_identity(dir: &File, name: &str) -> Result<Identity, ReadFailure> {
        let f = open_at(dir.as_raw_fd(), OsStr::new(name), O_NOFOLLOW | O_NONBLOCK).map_err(|_| ReadFailure::ChangedDuringRead)?;
        handle_identity(&f)
    }

    pub fn handle_identity(f: &File) -> Result<Identity, ReadFailure> {
        let m = f.metadata().map_err(|_| ReadFailure::ReadFailed)?;
        Ok(Identity {
            volume: m.dev(),
            index: u128::from(m.ino()),
            size: m.size(),
            modified: i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec()),
            links: m.nlink(),
            plain_file: m.file_type().is_file(),
        })
    }

    /// True when the folder has an extended ACL with any entry that is not a DENY entry (an ALLOW can widen access beyond the mode bits).
    fn has_allow_acl(dir: &File) -> Result<bool, ReadFailure> {
        // SAFETY: `dir` owns a valid descriptor.
        let acl = unsafe { acl_get_fd_np(dir.as_raw_fd(), ACL_TYPE_EXTENDED) };
        if acl.is_null() {
            return match errno() {
                0 | ENOENT => Ok(false),
                _ => Err(ReadFailure::ReadFailed),
            };
        }
        let mut found = false;
        let mut id = ACL_FIRST_ENTRY;
        loop {
            let mut entry: *mut c_void = null_mut();
            // SAFETY: `acl` is a live ACL from acl_get_fd_np; `entry` is a valid out-parameter.
            if unsafe { acl_get_entry(acl, id, &mut entry) } != 0 {
                break;
            }
            id = ACL_NEXT_ENTRY;
            let mut tag: c_int = 0;
            // SAFETY: `entry` was returned for the live `acl`; `tag` is a valid out-parameter.
            if unsafe { acl_get_tag_type(entry, &mut tag) } != 0 || tag != ACL_EXTENDED_DENY {
                found = true;
                break;
            }
        }
        // SAFETY: `acl` came from acl_get_fd_np and is freed exactly once.
        unsafe { acl_free(acl) };
        Ok(found)
    }

    /// CR-02: the file is owned by the effective user (the folder rule requires the same owner). No stricter file contract is claimed on
    /// macOS: the evidence folder is owner-only, and a file mode or ACL check of the final file is not part of this contract.
    pub fn is_owner_only_file(f: &File) -> Result<bool, ReadFailure> {
        let m = f.metadata().map_err(|_| ReadFailure::ReadFailed)?;
        // SAFETY: geteuid has no preconditions and cannot fail.
        Ok(m.uid() == unsafe { geteuid() })
    }

    /// Exact rule: owned by the effective user, no group/other permission bit, and no ALLOW entry in an extended ACL.
    pub fn is_owner_only(dir: &File) -> Result<bool, ReadFailure> {
        let m = dir.metadata().map_err(|_| ReadFailure::ReadFailed)?;
        // SAFETY: geteuid has no preconditions and cannot fail.
        let euid = unsafe { geteuid() };
        Ok(m.uid() == euid && m.mode() & 0o077 == 0 && !has_allow_acl(dir)?)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Other systems: no supported location.
// ---------------------------------------------------------------------------------------------------------------------
#[cfg(not(any(windows, target_os = "macos")))]
mod os {
    use super::{FolderId, Identity, ReadFailure};
    use std::ffi::{OsStr, OsString};
    use std::fs::File;
    use std::path::{Path, PathBuf};

    pub struct Root;

    pub fn base() -> Option<PathBuf> {
        None
    }
    pub fn split(_: &Path) -> Result<(Root, Vec<OsString>), ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn open_root(_: &Root) -> Result<File, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn open_child_dir(_: &File, _: &OsStr, _: bool) -> Result<File, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn open_child_file(_: &File, _: &str) -> Result<File, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn child_identity(_: &File, _: &str) -> Result<Identity, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn handle_identity(_: &File) -> Result<Identity, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn folder_id(_: &File) -> Result<FolderId, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn is_local(_: &File) -> Result<bool, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn is_owner_only_file(_: &File) -> Result<bool, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
    pub fn is_owner_only(_: &File) -> Result<bool, ReadFailure> {
        Err(ReadFailure::LocationUnavailable)
    }
}
