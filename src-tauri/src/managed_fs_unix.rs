//! Unix (macOS) implementation of `managed_fs`: every operation is `openat` / `mkdirat` / `fstatat` / `unlinkat` / `renameat`
//! relative to a held directory descriptor, with `O_NOFOLLOW` so a symbolic link is never traversed.
//!
//! macOS has no "delete exactly this inode" call: `remove_file_verified` confirms `(st_dev, st_ino)` of the name with `fstatat`
//! right before `unlinkat`; that window of microseconds is documented, not hidden.

use super::{hook, FsError, Identity, Kind, MoveFailure, MoveState, Stat};
use std::{
    ffi::CString,
    os::unix::{
        ffi::OsStrExt,
        io::{AsRawFd, FromRawFd},
    },
    path::{Component, Path},
};

/// RT-02: true when the object has an extended ACL with any entry that is not a DENY entry.
#[cfg(target_os = "macos")]
fn has_allow_acl(fd: libc::c_int) -> Result<bool, FsError> {
    extern "C" {
        fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
        fn acl_get_entry(acl: *mut libc::c_void, entry_id: libc::c_int, entry: *mut *mut libc::c_void) -> libc::c_int;
        fn acl_get_tag_type(entry: *mut libc::c_void, tag: *mut libc::c_int) -> libc::c_int;
        fn acl_free(obj: *mut libc::c_void) -> libc::c_int;
    }
    const ACL_TYPE_EXTENDED: libc::c_int = 0x0000_0100;
    const ACL_FIRST_ENTRY: libc::c_int = 0;
    const ACL_NEXT_ENTRY: libc::c_int = -1;
    const ACL_EXTENDED_DENY: libc::c_int = 2;
    // SAFETY: `fd` is a valid open descriptor owned by the caller.
    let acl = unsafe { acl_get_fd_np(fd, ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        return match errno() {
            0 | libc::ENOENT => Ok(false),
            e => Err(map_errno(e)),
        };
    }
    let mut found = false;
    let mut id = ACL_FIRST_ENTRY;
    loop {
        let mut entry: *mut libc::c_void = std::ptr::null_mut();
        // SAFETY: `acl` is a live ACL from acl_get_fd_np; `entry` is a valid out-parameter.
        if unsafe { acl_get_entry(acl, id, &mut entry) } != 0 {
            break;
        }
        id = ACL_NEXT_ENTRY;
        let mut tag: libc::c_int = 0;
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

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn map_errno(code: i32) -> FsError {
    match code {
        libc::ENOENT => FsError::NotFound,
        libc::EEXIST => FsError::Exists,
        libc::ELOOP => FsError::Link,
        libc::ENOTDIR => FsError::NotDir,
        libc::EISDIR => FsError::NotFile,
        libc::EXDEV => FsError::CrossDevice,
        libc::EACCES | libc::EPERM | libc::EROFS => FsError::Denied,
        libc::EBUSY | libc::ETXTBSY => FsError::Locked,
        libc::ENOTEMPTY => FsError::NotEmpty,
        libc::ENAMETOOLONG | libc::EINVAL => FsError::InvalidName,
        _ => FsError::Io,
    }
}

pub fn map_io(e: &std::io::Error) -> FsError {
    e.raw_os_error().map(map_errno).unwrap_or(FsError::Io)
}

fn cname(name: &str) -> Result<CString, FsError> {
    CString::new(name.as_bytes()).map_err(|_| FsError::InvalidName)
}

fn kind_of(mode: libc::mode_t) -> Kind {
    match mode & libc::S_IFMT {
        libc::S_IFREG => Kind::File,
        libc::S_IFDIR => Kind::Dir,
        libc::S_IFLNK => Kind::Link,
        _ => Kind::Other,
    }
}

#[allow(clippy::unnecessary_cast)] // the integer types of `stat` differ between platforms
fn stat_of(st: &libc::stat) -> Stat {
    Stat {
        kind: kind_of(st.st_mode),
        identity: Identity { volume: st.st_dev as u64, object: st.st_ino as u64 },
        links: st.st_nlink as u64,
        size: st.st_size as u64,
    }
}

fn fstat_fd(fd: libc::c_int) -> Result<(libc::stat, Stat), FsError> {
    // SAFETY: zeroed stat is a valid out-parameter; `fd` is a valid descriptor owned by the caller.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        return Err(map_errno(errno()));
    }
    let s = stat_of(&st);
    Ok((st, s))
}

pub fn file_stat(f: &std::fs::File) -> Result<Stat, FsError> {
    fstat_fd(f.as_raw_fd()).map(|(_, s)| s)
}

pub fn sync_file(f: &std::fs::File) -> Result<(), FsError> {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: valid descriptor. F_FULLFSYNC asks the drive to flush its cache; fall back to fsync if unsupported.
        if unsafe { libc::fcntl(f.as_raw_fd(), libc::F_FULLFSYNC) } == 0 {
            return Ok(());
        }
    }
    f.sync_all().map_err(|e| map_io(&e))
}

const DIR_FLAGS: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

/// How a move treats an existing destination.
#[derive(Clone, Copy)]
pub enum Mode {
    /// An existing destination of any kind is refused.
    NoReplace,
    /// Only a plain single-link file with exactly this identity may be replaced.
    Replace { dest: Identity },
}

pub struct DirImp {
    fd: libc::c_int,
    pub identity: Identity,
}

impl Drop for DirImp {
    fn drop(&mut self) {
        // SAFETY: the descriptor is owned by this value and closed exactly once.
        unsafe {
            libc::close(self.fd);
        }
    }
}

#[cfg(target_os = "macos")]
fn check_local_filesystem(fd: libc::c_int) -> Result<(), FsError> {
    // SAFETY: zeroed statfs is a valid out-parameter; `fd` is valid.
    let mut sf: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstatfs(fd, &mut sf) } != 0 {
        return Err(FsError::Network);
    }
    let bytes: Vec<u8> = sf.f_fstypename.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    let name = String::from_utf8_lossy(&bytes).into_owned();
    if crate::discovery::fsx::is_local_fstype(&name) {
        Ok(())
    } else {
        Err(FsError::Network) // network or unrecognised: refused
    }
}

#[cfg(not(target_os = "macos"))]
fn check_local_filesystem(_fd: libc::c_int) -> Result<(), FsError> {
    Ok(())
}

fn dir_from_fd(fd: libc::c_int) -> Result<DirImp, FsError> {
    match fstat_fd(fd) {
        Ok((_, s)) if s.kind == Kind::Dir => Ok(DirImp { fd, identity: s.identity }),
        Ok(_) => {
            // SAFETY: owned descriptor, closed once on this path.
            unsafe { libc::close(fd) };
            Err(FsError::NotDir)
        }
        Err(e) => {
            // SAFETY: as above.
            unsafe { libc::close(fd) };
            Err(e)
        }
    }
}

fn open_dir_at(parent: libc::c_int, name: &CString) -> Result<DirImp, FsError> {
    // SAFETY: `parent` is a valid directory descriptor, `name` a valid NUL-terminated string.
    let fd = unsafe { libc::openat(parent, name.as_ptr(), DIR_FLAGS) };
    if fd < 0 {
        let code = errno();
        if code == libc::ENOTDIR || code == libc::ELOOP {
            // tell a symbolic link apart from a plain file where a folder was expected
            // SAFETY: zeroed stat is a valid out-parameter.
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe { libc::fstatat(parent, name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } == 0 && kind_of(st.st_mode) == Kind::Link
            {
                return Err(FsError::Link);
            }
        }
        return Err(map_errno(code));
    }
    dir_from_fd(fd)
}

pub fn open_anchor(path: &Path) -> Result<DirImp, FsError> {
    if !path.is_absolute() {
        return Err(FsError::InvalidName);
    }
    let slash = CString::new("/").expect("static");
    // SAFETY: valid NUL-terminated path.
    let fd = unsafe { libc::open(slash.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(map_errno(errno()));
    }
    let mut dir = dir_from_fd(fd)?;
    for comp in path.components() {
        match comp {
            Component::RootDir => {}
            Component::Normal(name) => {
                hook::fire("between-components");
                let c = CString::new(name.as_bytes()).map_err(|_| FsError::InvalidName)?;
                // no device comparison along the anchor's own chain (macOS firmlinks); only symbolic links are refused
                dir = open_dir_at(dir.fd, &c)?;
            }
            _ => return Err(FsError::InvalidName),
        }
    }
    check_local_filesystem(dir.fd)?;
    Ok(dir)
}

/// CONFIG-02C: the read-only root open. On Unix `open_anchor` already opens every directory `O_RDONLY | O_DIRECTORY | O_NOFOLLOW`, which asks
/// for no write permission, so the two are the same walk; the separate name keeps the read path from depending on that coincidence.
pub fn open_anchor_readonly(path: &Path) -> Result<DirImp, FsError> {
    open_anchor(path)
}

impl DirImp {
    pub fn open_child_dir(&self, name: &str) -> Result<DirImp, FsError> {
        hook::fire("before-open");
        let d = open_dir_at(self.fd, &cname(name)?)?;
        if hook::volume_of(d.identity) != hook::volume_of(self.identity) {
            return Err(FsError::CrossDevice);
        }
        Ok(d)
    }

    pub fn create_child_dir(&self, name: &str, _owner_only: bool) -> Result<DirImp, FsError> {
        let c = cname(name)?;
        // SAFETY: valid directory descriptor and name. Mode 0700 for every managed folder; the umask can only remove bits.
        if unsafe { libc::mkdirat(self.fd, c.as_ptr(), 0o700) } != 0 {
            return Err(map_errno(errno()));
        }
        let d = open_dir_at(self.fd, &c)?;
        if hook::volume_of(d.identity) != hook::volume_of(self.identity) {
            return Err(FsError::CrossDevice);
        }
        Ok(d)
    }

    /// Owner-only: owned by the effective user, no permission bits for group or others, and (macOS, RT-02) no ALLOW entry in an
    /// extended ACL, which could widen access beyond the mode bits. The MCP reader applies the same rule.
    pub fn verify_owner_only(&self) -> Result<(), FsError> {
        let (st, _) = fstat_fd(self.fd)?;
        // SAFETY: geteuid has no preconditions.
        if st.st_uid != unsafe { libc::geteuid() } || (st.st_mode & 0o077) != 0 {
            return Err(FsError::Denied);
        }
        #[cfg(target_os = "macos")]
        {
            if has_allow_acl(self.fd)? {
                return Err(FsError::Denied);
            }
        }
        Ok(())
    }

    pub fn create_file(&self, name: &str) -> Result<std::fs::File, FsError> {
        let c = cname(name)?;
        // SAFETY: valid directory descriptor and name; O_EXCL|O_CREAT never adopts an existing file; O_NOFOLLOW refuses a link.
        let fd = unsafe {
            libc::openat(
                self.fd,
                c.as_ptr(),
                libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        if fd < 0 {
            return Err(map_errno(errno()));
        }
        // SAFETY: freshly opened descriptor owned by no one else.
        Ok(unsafe { std::fs::File::from_raw_fd(fd) })
    }

    pub fn open_file(&self, name: &str) -> Result<std::fs::File, FsError> {
        hook::fire("before-open");
        let c = cname(name)?;
        // O_NONBLOCK: a FIFO cannot hang the open. O_NOFOLLOW: a link in the last position fails with ELOOP.
        // SAFETY: valid descriptor and name.
        let fd = unsafe { libc::openat(self.fd, c.as_ptr(), libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK) };
        if fd < 0 {
            return Err(map_errno(errno()));
        }
        // SAFETY: as above.
        let file = unsafe { std::fs::File::from_raw_fd(fd) };
        match file_stat(&file)? {
            s if s.kind == Kind::File => Ok(file),
            s if s.kind == Kind::Link => Err(FsError::Link),
            _ => Err(FsError::NotFile),
        }
    }

    pub fn stat_name(&self, name: &str) -> Result<Option<Stat>, FsError> {
        let c = cname(name)?;
        // SAFETY: zeroed stat is a valid out-parameter; valid descriptor and name.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstatat(self.fd, c.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            return match errno() {
                libc::ENOENT => Ok(None),
                code => Err(map_errno(code)),
            };
        }
        Ok(Some(stat_of(&st)))
    }

    pub fn list(&self, max: usize) -> Result<Vec<String>, FsError> {
        // SAFETY: duplicate the descriptor so closedir does not close ours; fdopendir takes ownership of the duplicate.
        let dup = unsafe { libc::dup(self.fd) };
        if dup < 0 {
            return Err(map_errno(errno()));
        }
        let dirp = unsafe { libc::fdopendir(dup) };
        if dirp.is_null() {
            let code = errno();
            unsafe { libc::close(dup) };
            return Err(map_errno(code));
        }
        unsafe { libc::rewinddir(dirp) };
        let mut out = Vec::new();
        let mut result = Ok(());
        loop {
            // SAFETY: `dirp` is a valid DIR*; readdir returns null at the end.
            let ent = unsafe { libc::readdir(dirp) };
            if ent.is_null() {
                break;
            }
            // SAFETY: d_name is a NUL-terminated array inside the returned entry.
            let name = unsafe { std::ffi::CStr::from_ptr((*ent).d_name.as_ptr()) }.to_string_lossy().into_owned();
            if name == "." || name == ".." {
                continue;
            }
            out.push(name);
            if out.len() > max {
                result = Err(FsError::TooLarge);
                break;
            }
        }
        // SAFETY: closes the DIR* and the duplicate descriptor.
        unsafe { libc::closedir(dirp) };
        result.map(|()| out)
    }

    pub fn remove_file_verified(&self, name: &str, check: &dyn Fn(&std::fs::File, &Stat) -> Result<(), FsError>) -> Result<(), FsError> {
        let c = cname(name)?;
        // SAFETY: valid descriptor and name; no write access is needed to verify.
        let fd = unsafe { libc::openat(self.fd, c.as_ptr(), libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK) };
        if fd < 0 {
            return Err(map_errno(errno()));
        }
        // SAFETY: freshly opened descriptor.
        let file = unsafe { std::fs::File::from_raw_fd(fd) };
        let stat = file_stat(&file)?;
        if stat.kind == Kind::Link {
            return Err(FsError::Link);
        }
        check(&file, &stat)?;
        hook::fire("before-delete");
        // confirm the NAME still designates the object that was verified, immediately before the unlink
        // SAFETY: zeroed stat is a valid out-parameter.
        let mut now: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstatat(self.fd, c.as_ptr(), &mut now, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            return Err(map_errno(errno()));
        }
        if stat_of(&now).identity != stat.identity || kind_of(now.st_mode) != Kind::File {
            return Err(FsError::Changed);
        }
        // SAFETY: valid descriptor and name; flags 0 = unlink a non-directory.
        if unsafe { libc::unlinkat(self.fd, c.as_ptr(), 0) } != 0 {
            return Err(map_errno(errno()));
        }
        Ok(())
    }

    pub fn remove_empty_dir(&self, name: &str) -> Result<(), FsError> {
        self.remove_empty_dir_checked(name, None)
    }

    /// NEXT-11: with `expect: Some(identity)` the folder must be exactly that folder. There is no inode-based `rmdir` on macOS, so the
    /// identity of the NAME is read with `fstatat(AT_SYMLINK_NOFOLLOW)` and confirmed a second time immediately before
    /// `unlinkat(AT_REMOVEDIR)`; a window of microseconds remains (documented, the same limit as the verified file deletion).
    /// `AT_REMOVEDIR` removes only an empty directory, so this is never recursive.
    pub fn remove_empty_dir_checked(&self, name: &str, expect: Option<Identity>) -> Result<(), FsError> {
        hook::fire("before-dir-remove");
        let c = cname(name)?;
        // a link is refused, not followed: unlinkat(AT_REMOVEDIR) on a symlink fails with ENOTDIR, but check explicitly first
        match self.stat_name(name)? {
            None => return Err(FsError::NotFound),
            Some(s) if s.kind == Kind::Link => return Err(FsError::Link),
            Some(s) if s.kind != Kind::Dir => return Err(FsError::NotDir),
            Some(s) if expect.is_some_and(|i| i != s.identity) => return Err(FsError::Changed),
            Some(_) => {}
        }
        if let Some(want) = expect {
            // confirm the NAME still designates the verified folder, immediately before the removal
            // SAFETY: zeroed stat is a valid out-parameter.
            let mut now: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe { libc::fstatat(self.fd, c.as_ptr(), &mut now, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
                return Err(map_errno(errno()));
            }
            if stat_of(&now).identity != want || kind_of(now.st_mode) != Kind::Dir {
                return Err(FsError::Changed);
            }
        }
        // SAFETY: valid descriptor and name; AT_REMOVEDIR removes only an empty directory.
        if unsafe { libc::unlinkat(self.fd, c.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
            return Err(map_errno(errno()));
        }
        Ok(())
    }

    /// `renameatx_np(RENAME_EXCL)`: fails with EEXIST, atomically with the move, if ANYTHING exists at the destination. No fallback to
    /// an ordinary `renameat`: where the primitive or the file system does not support it, the result is `Unsupported`.
    #[cfg(target_os = "macos")]
    fn exchange(&self, from: &CString, to_dir: &DirImp, to: &CString, flags: libc::c_uint) -> Result<(), FsError> {
        // SAFETY: valid directory descriptors and NUL-terminated names; the flags select exclusive-create or swap semantics.
        if unsafe { libc::renameatx_np(self.fd, from.as_ptr(), to_dir.fd, to.as_ptr(), flags) } == 0 {
            return Ok(());
        }
        Err(match errno() {
            libc::EEXIST => FsError::Exists,
            // the file system (or system) does not offer the primitive: refuse, never fall back
            libc::ENOTSUP | libc::ENOSYS | libc::EINVAL => FsError::Unsupported,
            code => map_errno(code),
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn exchange(&self, _from: &CString, _to_dir: &DirImp, _to: &CString, _flags: libc::c_uint) -> Result<(), FsError> {
        Err(FsError::Unsupported)
    }

    /// Returns whether the displaced destination still exists under the source name (after a swap it does).
    pub fn rename_file(&self, from: &str, to_dir: &DirImp, to: &str, mode: Mode, expect: Option<Identity>) -> Result<bool, FsError> {
        self.rename_file_tracked(from, to_dir, to, mode, expect).map_err(|f| f.error)
    }

    /// The rename with an honest failure state (RT-03). Every check BEFORE the rename and a refused rename are `NotMoved`. After a
    /// successful rename the result is verified by name; a wrong result is moved back. A failed check after the rename, or a failed
    /// move back, is `Uncertain`: this function then does not know which file is under which name.
    pub fn rename_file_tracked(
        &self,
        from: &str,
        to_dir: &DirImp,
        to: &str,
        mode: Mode,
        expect: Option<Identity>,
    ) -> Result<bool, MoveFailure> {
        let nm = MoveFailure::not_moved;
        let uncertain = |error: FsError| MoveFailure { error, state: MoveState::Uncertain };
        let (cf, ct) = (cname(from).map_err(nm)?, cname(to).map_err(nm)?);
        let src = match self.stat_name(from).map_err(nm)? {
            None => return Err(nm(FsError::NotFound)),
            Some(s) if s.kind == Kind::Link => return Err(nm(FsError::Link)),
            Some(s) if s.kind != Kind::File => return Err(nm(FsError::NotFile)),
            Some(s) if expect.is_some_and(|i| i != s.identity) => return Err(nm(FsError::Changed)),
            Some(s) => s,
        };
        #[cfg(target_os = "macos")]
        let (excl, swap) = (libc::RENAME_EXCL, libc::RENAME_SWAP);
        #[cfg(not(target_os = "macos"))]
        let (excl, swap) = (0, 0);
        // test-only fault points (`hook::fails` is always false in a release build)
        fn post_stat(dir: &DirImp, name: &str) -> Result<Option<Stat>, FsError> {
            if hook::fails("post-move-stat") {
                Err(FsError::Io)
            } else {
                dir.stat_name(name)
            }
        }
        fn move_back(a: &DirImp, fa: &CString, b: &DirImp, fb: &CString, flags: libc::c_uint) -> Result<(), FsError> {
            if hook::fails("move-back") {
                Err(FsError::Io)
            } else {
                a.exchange(fa, b, fb, flags)
            }
        }
        // CR-03: after a rollback exchange succeeds, the two names must hold exactly what they held before the wrong exchange. A second change
        // between the check and the rollback makes the exchange act on something else; then the state is uncertain, and nothing is exchanged
        // or deleted again to "fix" it.
        fn restored(a: &DirImp, fa: &str, want_a: Option<Identity>, b: &DirImp, fb: &str, want_b: Option<Identity>) -> bool {
            let now_a = a.stat_name(fa).ok().map(|s| s.map(|x| x.identity));
            let now_b = b.stat_name(fb).ok().map(|s| s.map(|x| x.identity));
            now_a == Some(want_a) && now_b == Some(want_b)
        }
        match mode {
            Mode::NoReplace => {
                // an early, cheap refusal; the atomic authority is the exclusive rename below
                if to_dir.stat_name(to).map_err(nm)?.is_some() {
                    return Err(nm(FsError::Exists));
                }
                hook::fire("before-rename");
                self.exchange(&cf, to_dir, &ct, excl).map_err(nm)?;
                // the source was verified by name before the move; verify what actually moved, and put it back if it was wrong
                match post_stat(to_dir, to).map_err(uncertain)? {
                    Some(m) if m.identity == src.identity => Ok(false),
                    other => {
                        hook::fire("before-move-back");
                        // R2-03: the rollback acts on whatever is under the two names NOW. If they no longer hold what was observed after the
                        // wrong move (`to` holds `other`, `from` is free), they are not exchanged again: the state is uncertain.
                        if !restored(self, from, None, to_dir, to, other.map(|m| m.identity)) {
                            return Err(uncertain(FsError::Changed));
                        }
                        // after the rollback the name `from` must hold what had moved (`other`) and `to` must be empty again
                        match move_back(to_dir, &ct, self, &cf, excl) {
                            Ok(()) if restored(self, from, other.map(|m| m.identity), to_dir, to, None) => Err(nm(FsError::Changed)),
                            Ok(()) | Err(_) => Err(uncertain(FsError::Changed)),
                        }
                    }
                }
            }
            Mode::Replace { dest } => {
                match to_dir.stat_name(to).map_err(nm)? {
                    None => return Err(nm(FsError::NotFound)),
                    Some(d) if d.kind == Kind::Link => return Err(nm(FsError::Link)),
                    Some(d) if d.kind != Kind::File || d.links != 1 || d.identity != dest => return Err(nm(FsError::Changed)),
                    Some(_) => {}
                }
                hook::fire("before-rename");
                // atomic exchange of the two names; then verify what was displaced and what moved in, and swap back otherwise
                self.exchange(&cf, to_dir, &ct, swap).map_err(nm)?;
                let displaced = post_stat(self, from).map_err(uncertain)?;
                let moved_in = to_dir.stat_name(to).map_err(uncertain)?;
                let ok = displaced.is_some_and(|d| d.identity == dest && d.kind == Kind::File)
                    && moved_in.is_some_and(|m| m.identity == src.identity);
                if !ok {
                    hook::fire("before-move-back");
                    // after the rollback `from` must hold what had moved in, and `to` must hold what had been displaced
                    let (want_from, want_to) = (moved_in.map(|m| m.identity), displaced.map(|d| d.identity));
                    // R2-03: the two names must STILL hold what was observed after the wrong exchange (`from` the displaced entry, `to` the one
                    // that moved in). If they do not, a second change happened: nothing is exchanged again, and the state is uncertain.
                    if !restored(self, from, want_to, to_dir, to, want_from) {
                        return Err(uncertain(FsError::Changed));
                    }
                    return match move_back(self, &cf, to_dir, &ct, swap) {
                        Ok(()) if restored(self, from, want_from, to_dir, to, want_to) => Err(nm(FsError::Changed)),
                        Ok(()) | Err(_) => Err(uncertain(FsError::Changed)),
                    };
                }
                Ok(true)
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub fn filesystem_name(&self) -> Option<String> {
        // SAFETY: zeroed statfs is a valid out-parameter; `self.fd` is a valid descriptor.
        let mut sf: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstatfs(self.fd, &mut sf) } != 0 {
            return None;
        }
        let bytes: Vec<u8> = sf.f_fstypename.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    #[cfg(not(target_os = "macos"))]
    pub fn filesystem_name(&self) -> Option<String> {
        None
    }

    pub fn sync(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            // SAFETY: valid descriptor.
            if unsafe { libc::fcntl(self.fd, libc::F_FULLFSYNC) } == 0 {
                return true;
            }
        }
        // SAFETY: valid descriptor.
        unsafe { libc::fsync(self.fd) == 0 }
    }
}

#[cfg(test)]
impl DirImp {
    /// Test only: the access mode (`O_ACCMODE` bits of `F_GETFL`) the directory descriptor was opened with.
    pub(crate) fn access_mode(&self) -> libc::c_int {
        // SAFETY: `self.fd` is a valid open descriptor; F_GETFL has no further arguments.
        let flags = unsafe { libc::fcntl(self.fd, libc::F_GETFL) };
        assert!(flags >= 0, "fcntl(F_GETFL) failed");
        flags & libc::O_ACCMODE
    }
}
