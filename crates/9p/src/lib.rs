//! A 9P2000.L server for one directory of the host, made for Linux's 9p client.
//! docs/host-files.md says what the guest sees.
//!
//! How a client is kept inside the directory: every file it knows is held open
//! here, as a handle that can do nothing but name the file (`O_PATH`). The only
//! step from one to another is a single name, never `..` and never through a
//! symbolic link. The guest follows links itself, with names of its own.
//! `/proc/self/fd/N/NAME` is that one step, so neither the client nor another
//! program that moves things about can turn a path into a different one.

mod sys;
mod wire;

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{chown, symlink, DirBuilderExt, DirEntryExt, FileExt, FileTypeExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use sys::Time;
use wire::{Reader, Writer};

/// The most that a message may be, in bytes. The client asks for its own size.
pub const MSIZE: u32 = 1 << 20;
const READ_HEADER: u32 = 11;

mod errno {
    pub const EPERM: i32 = 1;
    pub const ENOENT: i32 = 2;
    pub const EIO: i32 = 5;
    pub const EBADF: i32 = 9;
    pub const EACCES: i32 = 13;
    pub const EEXIST: i32 = 17;
    pub const ENOTDIR: i32 = 20;
    pub const EISDIR: i32 = 21;
    pub const EINVAL: i32 = 22;
    pub const EROFS: i32 = 30;
    pub const EOPNOTSUPP: i32 = 95;
}
use errno::*;

/// A Linux error number, which is what 9P2000.L answers with.
#[derive(Debug)]
struct Error(i32);
type Result<T> = std::result::Result<T, Error>;
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error(e.raw_os_error().unwrap_or(EIO))
    }
}

// Message types. An answer is one more than its question.
const RLERROR: u8 = 7;
const TSTATFS: u8 = 8;
const TLOPEN: u8 = 12;
const TLCREATE: u8 = 14;
const TSYMLINK: u8 = 16;
const TMKNOD: u8 = 18;
const TREADLINK: u8 = 22;
const TGETATTR: u8 = 24;
const TSETATTR: u8 = 26;
const TREADDIR: u8 = 40;
const TFSYNC: u8 = 50;
const TLOCK: u8 = 52;
const TGETLOCK: u8 = 54;
const TLINK: u8 = 70;
const TMKDIR: u8 = 72;
const TRENAMEAT: u8 = 74;
const TUNLINKAT: u8 = 76;
const TVERSION: u8 = 100;
const TATTACH: u8 = 104;
const TFLUSH: u8 = 108;
const TWALK: u8 = 110;
const TREAD: u8 = 116;
const TWRITE: u8 = 118;
const TCLUNK: u8 = 120;

// Flags of open(2). The ones that a message can have are the same there. These
// two differ between architectures.
#[cfg(target_arch = "aarch64")]
const DIRECTORY_NOFOLLOW: (i32, i32) = (0o40000, 0o100000);
#[cfg(not(target_arch = "aarch64"))]
const DIRECTORY_NOFOLLOW: (i32, i32) = (0o200000, 0o400000);
const O_DIRECTORY: i32 = DIRECTORY_NOFOLLOW.0;
const O_NOFOLLOW: i32 = DIRECTORY_NOFOLLOW.1;
const O_PATH: i32 = 0o10000000;
const O_NONBLOCK: i32 = 0o4000;
const ACCESS: u32 = 3;
const CREAT: u32 = 0o100;
const EXCL: u32 = 0o200;
const TRUNC: u32 = 0o1000;
const APPEND: u32 = 0o2000;
const SYNC: u32 = 0o4010000;

const S_IFMT: u32 = 0o170000;
const S_IFREG: u32 = 0o100000;
const S_IFIFO: u32 = 0o010000;
const S_IFSOCK: u32 = 0o140000;

const AT_REMOVEDIR: u32 = 0x200;

/// Who owns what is the host user's, as far as the guest knows: `user` there, linux/etc/passwd.
/// web/jarvis/folder.js has the same.
const USER: u32 = 1000;
/// And what belongs to somebody else.
const NOBODY: u32 = 65534;

/// Something in the directory, held open by an `O_PATH` handle.
struct Node {
    handle: File,
    /// As it was when it was found. What is used of it never changes.
    meta: Metadata,
    /// Where it leads, if it is a symbolic link.
    target: Option<PathBuf>,
}

impl Node {
    /// Holds what is at `path`: a link itself, and not what it leads to.
    fn hold(path: &Path) -> Result<Rc<Node>> {
        let handle = OpenOptions::new().read(true).custom_flags(O_PATH | O_NOFOLLOW).open(path)?;
        let meta = handle.metadata()?;
        let target = if meta.is_symlink() { Some(fs::read_link(path)?) } else { None };
        Ok(Rc::new(Node { handle, meta, target }))
    }
    /// A path to the thing itself, whatever it is called by now.
    fn path(&self) -> PathBuf {
        fd_path(&self.handle)
    }
    /// A path to something in this directory.
    fn child(&self, name: &OsStr) -> Result<PathBuf> {
        if self.meta.is_dir() { Ok(self.path().join(name)) } else { Err(Error(ENOTDIR)) }
    }
    fn id(&self) -> (u64, u64) {
        (self.meta.dev(), self.meta.ino())
    }
    /// Opens the thing itself. Only files: a pipe could hang, and a device could
    /// do anything.
    fn open(&self, flags: u32) -> Result<File> {
        let flags = flags & !(CREAT | EXCL);
        if self.meta.is_file() { Ok(options(flags).open(self.path())?) } else { Err(Error(EACCES)) }
    }
}

fn fd_path(f: &File) -> PathBuf {
    format!("/proc/self/fd/{}", f.as_raw_fd()).into()
}
/// How to open a file with the flags of a message.
fn options(flags: u32) -> OpenOptions {
    let mut o = OpenOptions::new();
    o.read(flags & ACCESS != 1).write(flags & ACCESS != 0);
    o.custom_flags((flags & (CREAT | EXCL | TRUNC | APPEND | SYNC)) as i32 | O_NONBLOCK);
    o
}
/// No set-user-id programs: they would run as the host's user, for anyone there.
fn safe_mode(mode: u32, dir: bool) -> u32 {
    mode & if dir { 0o7777 } else { 0o1777 }
}

enum Opened {
    File { file: File, writable: bool },
    /// A directory as it was when it was last read from the start: names, kinds as
    /// in `d_type`, and inode numbers.
    Dir(Vec<(OsString, u8, u64)>),
}

/// What a client's number for a file stands for.
struct Fid {
    node: Rc<Node>,
    /// Where it was found: a directory and a name there. The root has none.
    at: Option<(Rc<Node>, OsString)>,
    opened: Option<Opened>,
}

/// `DIR[:/PATH][:ro]`: a directory of the host, where the guest should mount it
/// (`/mnt`), and whether the guest may only read it.
pub struct Mount {
    pub dir: PathBuf,
    /// The guest's path, with `:ro` after it if that is so. It goes to the guest as
    /// the device's tag, and `/init` mounts it.
    pub tag: String,
    pub read_only: bool,
}

impl Mount {
    /// Where the guest has it.
    pub fn path(&self) -> &str {
        self.tag.strip_suffix(":ro").unwrap_or(&self.tag)
    }
    /// web/jarvis/file-server.js has the same.
    pub fn parse(spec: &str) -> Self {
        let read_only = spec.ends_with(":ro");
        let rest = spec.strip_suffix(":ro").or(spec.strip_suffix(":rw")).unwrap_or(spec);
        let (dir, path) = rest.rfind(":/").map_or((rest, "/mnt"), |i| (&rest[..i], &rest[i + 1..]));
        Mount { dir: dir.into(), tag: format!("{path}{}", if read_only { ":ro" } else { "" }), read_only }
    }
}

/// One client's view of one directory.
pub struct Server {
    root: Rc<Node>,
    read_only: bool,
    /// Whose files are shown as USER's: user and group.
    me: (u32, u32),
    msize: u32,
    fids: HashMap<u32, Fid>,
}

impl Server {
    /// Serves `dir`. If `read_only`, nothing that a client asks for changes it.
    pub fn new(dir: &Path, read_only: bool) -> io::Result<Self> {
        sys::raise_file_limit();
        let handle = OpenOptions::new().read(true).custom_flags(O_PATH | O_DIRECTORY).open(dir)?;
        let me = fs::metadata("/proc/self")?;
        fs::metadata(fd_path(&handle))?; // it all goes through there, so find out now
        let root = Rc::new(Node { meta: handle.metadata()?, handle, target: None });
        Ok(Server { root, read_only, me: (me.uid(), me.gid()), msize: MSIZE, fids: HashMap::new() })
    }

    /// Answers one message.
    pub fn handle(&mut self, message: &[u8]) -> Vec<u8> {
        let (kind, tag) = match message {
            [_, _, _, _, kind, a, b, ..] => (*kind, u16::from_le_bytes([*a, *b])),
            _ => (0, 0xffff),
        };
        let mut w = Writer::new(kind.wrapping_add(1), tag);
        if let Err(Error(e)) = self.answer(kind, Reader(message.get(7..).unwrap_or(&[])), &mut w) {
            w = Writer::new(RLERROR, tag);
            w.u32(e as u32);
        }
        w.finish()
    }

    fn answer(&mut self, kind: u8, mut r: Reader, w: &mut Writer) -> Result<()> {
        // This is what keeps a read-only directory as it is. Opening a file is the
        // other way to change one, and `open` sees to that.
        let changes = matches!(
            kind,
            TLCREATE | TSYMLINK | TMKNOD | TSETATTR | TLINK | TMKDIR | TRENAMEAT | TUNLINKAT | TWRITE
        );
        if changes && self.read_only {
            return Err(Error(EROFS));
        }
        match kind {
            TVERSION => {
                self.fids.clear();
                self.msize = r.u32()?.min(MSIZE);
                let known = r.str()? == "9P2000.L" && self.msize >= 4096;
                w.u32(self.msize).str(OsStr::new(if known { "9P2000.L" } else { "unknown" }));
            }
            TATTACH => {
                let fid = r.u32()?;
                self.add(fid, Fid { node: self.root.clone(), at: None, opened: None })?;
                self.qid(w, &self.root.meta);
            }
            // Messages are answered in order, so there is never one to flush.
            TFLUSH => {}
            TWALK => self.walk(r, w)?,
            TCLUNK => {
                self.fids.remove(&r.u32()?).ok_or(Error(EBADF))?;
            }

            TGETATTR => self.get_attr(&self.fid(r.u32()?)?.node, w)?,
            TSETATTR => self.set_attr(r)?,
            TREADLINK => {
                let target = self.fid(r.u32()?)?.node.target.as_ref().ok_or(Error(EINVAL))?;
                w.str(target.as_os_str());
            }
            TSTATFS => {
                let s = sys::stat_fs(&self.fid(r.u32()?)?.node.path())?;
                const V9FS_MAGIC: u32 = 0x0102_1997;
                w.u32(V9FS_MAGIC).u32(s.frsize as u32);
                w.u64(s.blocks).u64(s.bfree).u64(s.bavail).u64(s.files).u64(s.ffree);
                w.u64(s.fsid as u64).u32(s.namemax as u32);
            }

            TLOPEN => {
                let (n, flags) = (r.u32()?, r.u32()?);
                let opened = self.open(&self.fid(n)?.node, flags)?;
                let fid = self.fids.get_mut(&n).unwrap();
                fid.opened = Some(opened);
                self.opened(w, n);
            }
            TLCREATE => {
                let (n, name, flags, mode) = (r.u32()?, r.name()?, r.u32()?, r.u32()?);
                let dir = self.fid(n)?.node.clone();
                let path = dir.child(name)?;
                let (node, opened) = match options(flags | CREAT | EXCL).mode(safe_mode(mode, false)).open(&path) {
                    Ok(file) => {
                        // Not by its name, which may have another file by now.
                        let handle = OpenOptions::new().read(true).custom_flags(O_PATH).open(fd_path(&file))?;
                        let meta = handle.metadata()?;
                        let writable = flags & ACCESS != 0;
                        (Rc::new(Node { handle, meta, target: None }), Opened::File { file, writable })
                    }
                    Err(e) if e.raw_os_error() == Some(EEXIST) && flags & EXCL == 0 => {
                        let node = Node::hold(&path)?;
                        let opened = self.open(&node, flags)?;
                        (node, opened)
                    }
                    Err(e) => return Err(e.into()),
                };
                self.fids.insert(n, Fid { node, at: Some((dir, name.into())), opened: Some(opened) });
                self.opened(w, n);
            }
            TREAD => {
                let (n, at, count) = (r.u32()?, r.u64()?, r.u32()?);
                let Some(Opened::File { file, .. }) = &self.fid(n)?.opened else { return Err(Error(EBADF)) };
                let mut left = count.min(self.msize - READ_HEADER) as usize;
                w.u32(0);
                w.0.resize(READ_HEADER as usize + left, 0);
                let mut got = 0;
                while left > 0 {
                    match file.read_at(&mut w.0[READ_HEADER as usize + got..], at + got as u64) {
                        Ok(0) => break,
                        Ok(k) => (got, left) = (got + k, left - k),
                        Err(_) if got > 0 => break,
                        Err(e) => return Err(e.into()),
                    }
                }
                w.0.truncate(READ_HEADER as usize + got);
                w.0[7..11].copy_from_slice(&(got as u32).to_le_bytes());
            }
            TWRITE => {
                let (n, at, count) = (r.u32()?, r.u64()?, r.u32()?);
                let data = r.bytes(count as usize)?;
                let Some(Opened::File { file, .. }) = &self.fid(n)?.opened else { return Err(Error(EBADF)) };
                let mut put = 0;
                while put < data.len() {
                    match file.write_at(&data[put..], at + put as u64) {
                        Ok(k) if k > 0 => put += k,
                        Ok(_) => break,
                        Err(_) if put > 0 => break,
                        Err(e) => return Err(e.into()),
                    }
                }
                w.u32(put as u32);
            }
            TFSYNC => {
                let (n, data_only) = (r.u32()?, r.u32()?);
                match &self.fid(n)?.opened {
                    Some(Opened::File { file, .. }) if data_only != 0 => file.sync_data()?,
                    Some(Opened::File { file, .. }) => file.sync_all()?,
                    _ => File::open(self.fid(n)?.node.path())?.sync_all()?,
                }
            }
            TREADDIR => self.read_dir(r, w)?,

            TMKDIR => {
                let (n, name, mode) = (r.u32()?, r.name()?, r.u32()?);
                let path = self.fid(n)?.node.child(name)?;
                DirBuilder::new().mode(safe_mode(mode, true)).create(&path)?;
                self.qid(w, &Node::hold(&path)?.meta);
            }
            TSYMLINK => {
                let (n, name, target) = (r.u32()?, r.name()?, r.str()?);
                let path = self.fid(n)?.node.child(name)?;
                symlink(target, &path)?;
                self.qid(w, &Node::hold(&path)?.meta);
            }
            TMKNOD => {
                let (n, name, mode) = (r.u32()?, r.name()?, r.u32()?);
                let path = self.fid(n)?.node.child(name)?;
                match mode & S_IFMT {
                    S_IFIFO | S_IFSOCK => sys::make_node(&path, mode & S_IFMT | safe_mode(mode, false))?,
                    0 | S_IFREG => {
                        let mode = safe_mode(mode, false);
                        OpenOptions::new().write(true).create_new(true).mode(mode).open(&path)?;
                    }
                    _ => return Err(Error(EPERM)),
                }
                self.qid(w, &Node::hold(&path)?.meta);
            }
            TLINK => {
                let (to, n, name) = (r.u32()?, r.u32()?, r.name()?);
                let to = self.fid(to)?.node.child(name)?;
                let fid = self.fid(n)?;
                let (dir, old) = fid.at.as_ref().ok_or(Error(EPERM))?;
                let from = dir.child(old)?;
                // It has to be linked by name, so see that the name still fits.
                let now = fs::symlink_metadata(&from)?;
                if (now.dev(), now.ino()) != fid.node.id() {
                    return Err(Error(ENOENT));
                }
                fs::hard_link(from, to)?;
            }
            TRENAMEAT => {
                let (from, old, to, new) = (r.u32()?, r.name()?, r.u32()?, r.name()?);
                let (from, to) = (self.fid(from)?.node.clone(), self.fid(to)?.node.clone());
                fs::rename(from.child(old)?, to.child(new)?)?;
                for at in self.fids.values_mut().filter_map(|f| f.at.as_mut()) {
                    if at.0.id() == from.id() && at.1 == old {
                        *at = (to.clone(), new.into());
                    }
                }
            }
            TUNLINKAT => {
                let (n, name, flags) = (r.u32()?, r.name()?, r.u32()?);
                let path = self.fid(n)?.node.child(name)?;
                if flags & AT_REMOVEDIR != 0 { fs::remove_dir(path)? } else { fs::remove_file(path)? }
            }

            // The guest's kernel keeps its own locks. They do not reach the host.
            TLOCK => {
                self.fid(r.u32()?)?;
                w.u8(0);
            }
            TGETLOCK => {
                self.fid(r.u32()?)?;
                r.u8()?;
                const F_UNLCK: u8 = 2;
                w.u8(F_UNLCK).put(r.0);
            }
            // Extended attributes among them.
            _ => return Err(Error(EOPNOTSUPP)),
        }
        Ok(())
    }

    fn fid(&self, n: u32) -> Result<&Fid> {
        self.fids.get(&n).ok_or(Error(EBADF))
    }
    fn add(&mut self, n: u32, fid: Fid) -> Result<()> {
        if self.fids.contains_key(&n) {
            return Err(Error(EBADF));
        }
        self.fids.insert(n, fid);
        Ok(())
    }

    /// A file's identity: a kind, a version and a number. The number is the
    /// inode's, stirred for what is mounted below the directory. The version is
    /// always the same. Linux takes a new one for another file, and would then
    /// keep two caches for a file that is written while it is open.
    fn qid(&self, w: &mut Writer, m: &Metadata) {
        let kind = if m.is_dir() { 0x80 } else if m.is_symlink() { 2 } else { 0 };
        w.u8(kind).u32(1).u64(self.number(m.dev(), m.ino()));
    }
    fn number(&self, dev: u64, ino: u64) -> u64 {
        ino ^ (dev ^ self.root.meta.dev()).rotate_right(16)
    }
    /// The answer for a file that has just been opened.
    fn opened(&self, w: &mut Writer, n: u32) {
        self.qid(w, &self.fids[&n].node.meta);
        w.u32(self.msize - READ_HEADER - 13); // Twrite has the larger header
    }

    fn walk(&mut self, mut r: Reader, w: &mut Writer) -> Result<()> {
        let (from, to, names) = (r.u32()?, r.u32()?, r.u16()?);
        let fid = self.fid(from)?;
        let (mut node, mut at) = (fid.node.clone(), fid.at.clone());
        let mut found = vec![];
        for _ in 0..names {
            let name = r.name()?;
            match node.child(name).and_then(|p| Node::hold(&p)) {
                Ok(next) => {
                    at = Some((std::mem::replace(&mut node, next.clone()), name.into()));
                    found.push(next);
                }
                // As far as it went, and no new fid.
                Err(e) if found.is_empty() => return Err(e),
                Err(_) => break,
            }
        }
        if found.len() == names as usize {
            if to == from {
                self.fids.remove(&from);
            }
            self.add(to, Fid { node, at, opened: None })?;
        }
        w.u16(found.len() as u16);
        found.iter().for_each(|n| self.qid(w, &n.meta));
        Ok(())
    }

    fn open(&self, node: &Node, flags: u32) -> Result<Opened> {
        let writable = flags & ACCESS != 0;
        if self.read_only && (writable || flags & TRUNC != 0) {
            return Err(Error(EROFS));
        }
        if node.meta.is_dir() {
            return if writable { Err(Error(EISDIR)) } else { Ok(Opened::Dir(vec![])) };
        }
        Ok(Opened::File { file: node.open(flags)?, writable })
    }

    fn get_attr(&self, node: &Node, w: &mut Writer) -> Result<()> {
        let m = node.handle.metadata()?;
        let owner = |id, me| if id == me { USER } else { NOBODY };
        const BASIC: u64 = 0x7ff;
        w.u64(BASIC);
        self.qid(w, &m);
        w.u32(m.mode()).u32(owner(m.uid(), self.me.0)).u32(owner(m.gid(), self.me.1));
        w.u64(m.nlink()).u64(m.rdev()).u64(m.size()).u64(m.blksize()).u64(m.blocks());
        for (sec, nsec) in [(m.atime(), m.atime_nsec()), (m.mtime(), m.mtime_nsec()), (m.ctime(), m.ctime_nsec())] {
            w.u64(sec as u64).u64(nsec as u64);
        }
        // Birth time, generation and data version: none.
        w.u64(0).u64(0).u64(0).u64(0);
        Ok(())
    }

    fn set_attr(&self, mut r: Reader) -> Result<()> {
        let (n, valid) = (r.u32()?, r.u32()?);
        let (mode, uid, gid, size) = (r.u32()?, r.u32()?, r.u32()?, r.u64()?);
        let times = [r.u64()?, r.u64()?, r.u64()?, r.u64()?].map(|t| t as i64);
        let has = |bit: u32| valid & bit != 0;
        let fid = self.fid(n)?;
        let path = fid.node.path();
        // Here is only one to give to. Root in the guest makes files too, and what it unpacks
        // or copies it wants to have, so that is no error, and they are USER's as well.
        let owner = |bit, id, me| match (has(bit), id) {
            (false, _) => Ok(None),
            (true, 0 | USER) => Ok(Some(me)),
            _ => Err(Error(EPERM)),
        };
        let (uid, gid) = (owner(2, uid, self.me.0)?, owner(4, gid, self.me.1)?);
        if uid.is_some() || gid.is_some() {
            chown(&path, uid, gid)?;
        }
        if has(8) {
            match &fid.opened {
                Some(Opened::File { file, writable: true }) => file.set_len(size)?,
                _ => fid.node.open(1)?.set_len(size)?,
            }
        }
        if has(1) {
            let mode = safe_mode(mode, fid.node.meta.is_dir());
            fs::set_permissions(&path, Permissions::from_mode(mode))?;
        }
        if has(0x10 | 0x20) {
            let time = |change, given, sec, nsec| match (has(change), has(given)) {
                (false, _) => Time::Keep,
                (true, false) => Time::Now,
                (true, true) => Time::At(sec, nsec),
            };
            let [asec, ansec, msec, mnsec] = times;
            sys::set_times(&path, [time(0x10, 0x80, asec, ansec), time(0x20, 0x100, msec, mnsec)])?;
        }
        Ok(())
    }

    fn read_dir(&mut self, mut r: Reader, w: &mut Writer) -> Result<()> {
        let (n, from, count) = (r.u32()?, r.u64()?, r.u32()?);
        let fid = self.fid(n)?;
        if !matches!(fid.opened, Some(Opened::Dir(_))) {
            return Err(Error(EBADF));
        }
        if from == 0 {
            let mut list: Vec<_> =
                [".", ".."].iter().map(|d| (OsString::from(d), DT_DIR, fid.node.meta.ino())).collect();
            for e in fs::read_dir(fid.node.path())? {
                let e = e?;
                list.push((e.file_name(), dir_type(&e.file_type()?), e.ino()));
            }
            self.fids.get_mut(&n).unwrap().opened = Some(Opened::Dir(list));
        }
        let fid = self.fid(n)?;
        let Some(Opened::Dir(list)) = &fid.opened else { unreachable!() };
        let room = count.min(self.msize - READ_HEADER) as usize;
        w.u32(0);
        for (i, (name, kind, ino)) in list.iter().enumerate().skip(from.min(list.len() as u64) as usize) {
            if w.0.len() - READ_HEADER as usize + 13 + 8 + 1 + 2 + name.len() > room {
                break;
            }
            let q = if *kind == DT_DIR { 0x80 } else if *kind == DT_LNK { 2 } else { 0 };
            w.u8(q).u32(1).u64(self.number(fid.node.meta.dev(), *ino));
            w.u64(i as u64 + 1).u8(*kind).str(name);
        }
        let size = (w.0.len() - READ_HEADER as usize) as u32;
        w.0[7..11].copy_from_slice(&size.to_le_bytes());
        Ok(())
    }
}

const DT_DIR: u8 = 4;
const DT_LNK: u8 = 10;
fn dir_type(t: &fs::FileType) -> u8 {
    match t {
        t if t.is_file() => 8,
        t if t.is_dir() => DT_DIR,
        t if t.is_symlink() => DT_LNK,
        t if t.is_fifo() => 1,
        t if t.is_char_device() => 2,
        t if t.is_block_device() => 6,
        t if t.is_socket() => 12,
        _ => 0,
    }
}

/// Answers messages from `input` on `output` until there are no more.
pub fn serve(server: &mut Server, input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    let mut message = vec![];
    loop {
        let mut size = [0; 4];
        match input.read_exact(&mut size) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            r => r?,
        }
        let n = u32::from_le_bytes(size);
        if !(7..=MSIZE).contains(&n) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "a message of an impossible size"));
        }
        message.resize(n as usize, 0);
        message[..4].copy_from_slice(&size);
        input.read_exact(&mut message[4..])?;
        output.write_all(&server.handle(&message))?;
        output.flush()?;
    }
}
