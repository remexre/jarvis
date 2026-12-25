//! The few calls that the standard library lacks. All the unsafe code is here.

use std::ffi::{c_char, c_int, c_ulong, CString};
use std::io::{Error, Result};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
compile_error!("the structures below are those of 64-bit Linux, and the server needs /proc");

#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}
/// As in glibc and musl, up to the spare fields.
#[repr(C)]
#[derive(Default)]
pub struct Statvfs {
    pub bsize: c_ulong,
    pub frsize: c_ulong,
    pub blocks: u64,
    pub bfree: u64,
    pub bavail: u64,
    pub files: u64,
    pub ffree: u64,
    pub favail: u64,
    pub fsid: c_ulong,
    pub flag: c_ulong,
    pub namemax: c_ulong,
    spare: [c_int; 16],
}
#[repr(C)]
struct Rlimit {
    now: u64,
    max: u64,
}

extern "C" {
    fn utimensat(dir: c_int, path: *const c_char, times: *const Timespec, flags: c_int) -> c_int;
    fn statvfs(path: *const c_char, out: *mut Statvfs) -> c_int;
    fn mknod(path: *const c_char, mode: u32, dev: u64) -> c_int;
    fn getrlimit(what: c_int, out: *mut Rlimit) -> c_int;
    fn setrlimit(what: c_int, new: *const Rlimit) -> c_int;
}
const RLIMIT_NOFILE: c_int = 7;

fn check(r: c_int) -> Result<()> {
    if r == 0 { Ok(()) } else { Err(Error::last_os_error()) }
}
fn c(path: &Path) -> Result<CString> {
    Ok(CString::new(path.as_os_str().as_bytes())?)
}

/// What to set a time to.
#[derive(Clone, Copy)]
pub enum Time {
    Keep,
    Now,
    At(i64, i64),
}

/// Sets the access and modification times.
pub fn set_times(path: &Path, times: [Time; 2]) -> Result<()> {
    let times = times.map(|t| match t {
        Time::Keep => Timespec { sec: 0, nsec: (1 << 30) - 2 },
        Time::Now => Timespec { sec: 0, nsec: (1 << 30) - 1 },
        Time::At(sec, nsec) => Timespec { sec, nsec },
    });
    let path = c(path)?;
    // SAFETY: both pointers are good for the call. The path is absolute, so the
    // directory is not used.
    check(unsafe { utimensat(-1, path.as_ptr(), times.as_ptr(), 0) })
}

pub fn stat_fs(path: &Path) -> Result<Statvfs> {
    let (path, mut out) = (c(path)?, Statvfs::default());
    // SAFETY: both pointers are good for the call, and `out` is no smaller than
    // the C library's structure.
    check(unsafe { statvfs(path.as_ptr(), &mut out) })?;
    Ok(out)
}

/// Makes a named pipe or a socket.
pub fn make_node(path: &Path, mode: u32) -> Result<()> {
    let path = c(path)?;
    // SAFETY: the pointer is good for the call.
    check(unsafe { mknod(path.as_ptr(), mode, 0) })
}

/// Lets this process have as many files open as it may. A client can hold a lot.
pub fn raise_file_limit() {
    let mut l = Rlimit { now: 0, max: 0 };
    // SAFETY: the pointers are good for the calls.
    unsafe {
        if getrlimit(RLIMIT_NOFILE, &mut l) == 0 {
            l.now = l.max;
            setrlimit(RLIMIT_NOFILE, &l);
        }
    }
}
