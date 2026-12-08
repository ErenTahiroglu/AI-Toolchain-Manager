//! RT-02: the ONE per-user location contract of the MCP evidence folder, shared by this desktop writer and the MCP reader
//! (`atm-mcp/src/snapshot_reader.rs`, `os::base`; a parity test pins that both use the same calls). No environment variable is read here:
//! the process environment (`LOCALAPPDATA`, `USERPROFILE`, `HOME`) cannot move the base.
//!
//! * Windows: `SHGetKnownFolderPath(FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, <this process's token>)`; the result must lie strictly
//!   below `GetUserProfileDirectoryW(<the same token>)`.
//! * macOS: the effective user's home folder from the user database (`getpwuid_r(geteuid())`) + `Library/Application Support`.
//! * Any other OS: no location (the export then reports `CI_EXPORT_FOLDER_UNAVAILABLE`).
//!
//! The caller adds the bundle identifier. The existing `ATM_DATA_DIR` isolation of the desktop (tests, pilots) is applied by the caller
//! BEFORE this contract and is never seen by the MCP reader.

use std::path::PathBuf;

/// The per-user local application-data base, or `None`.
pub fn per_user_local_base() -> Option<PathBuf> {
    imp::base()
}

#[cfg(windows)]
mod imp {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::{Path, PathBuf};
    use std::ptr::null_mut;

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
        fn GetCurrentProcess() -> Handle;
    }
    #[link(name = "advapi32", kind = "raw-dylib")]
    extern "system" {
        fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    }

    /// FOLDERID_LocalAppData {F1B32785-6FBA-4FCF-9D55-7B8E7F157091}.
    const FOLDERID_LOCAL_APP_DATA: Guid =
        Guid { data1: 0xF1B3_2785, data2: 0x6FBA, data3: 0x4FCF, data4: [0x9D, 0x55, 0x7B, 0x8E, 0x7F, 0x15, 0x70, 0x91] };
    const KF_FLAG_DONT_VERIFY: u32 = 0x0000_4000;
    const TOKEN_DUPLICATE: u32 = 0x2;
    const TOKEN_IMPERSONATE: u32 = 0x4;
    const TOKEN_QUERY: u32 = 0x8;
    const MAX_WIDE: usize = 32_767;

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
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    pub fn base() -> Option<PathBuf> {
        // SAFETY: an all-zero `struct passwd` (null pointers, zero numbers) is a valid out-parameter value.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buf: Vec<libc::c_char> = vec![0; 16 * 1024];
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: every pointer refers to a live local; `buf.len()` is the real buffer size.
        let rc = unsafe { libc::getpwuid_r(libc::geteuid(), &mut pwd, buf.as_mut_ptr(), buf.len(), &mut result) };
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
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    pub fn base() -> Option<std::path::PathBuf> {
        None
    }
}
