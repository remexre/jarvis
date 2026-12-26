//! The server against a client that does not mean well, or that is not Linux.

use jarvis_9p::{serve, Mount, Server};
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::PathBuf;

const EPERM: u32 = 1;
const ENOENT: u32 = 2;
const EBADF: u32 = 9;
const EACCES: u32 = 13;
const EEXIST: u32 = 17;
const ENOTDIR: u32 = 20;
const EINVAL: u32 = 22;
const EROFS: u32 = 30;

/// A scratch directory with `shared` in it, and next to that a secret.
struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("jarvis-9p-{}-{name}", std::process::id()));
        fs::create_dir_all(dir.join("shared/sub")).unwrap();
        fs::write(dir.join("secret"), "secret").unwrap();
        fs::write(dir.join("shared/file"), "contents").unwrap();
        Scratch(dir)
    }
    fn shared(&self, f: &str) -> PathBuf {
        self.0.join("shared").join(f)
    }
    fn client(&self, read_only: bool) -> Client {
        let mut c = Client(Server::new(&self.shared(""), read_only).unwrap());
        assert_eq!(c.ask(100, &[&n(8192), &s("9P2000.L")]).unwrap(), [&n(8192)[..], &s("9P2000.L")].concat());
        c.ask(104, &[&n(ROOT), &n(!0), &s("amy"), &s("/etc"), &n(0)]).unwrap();
        c
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const ROOT: u32 = 0;
struct Client(Server);

fn word(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn n(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}
fn s(v: &str) -> Vec<u8> {
    [&(v.len() as u16).to_le_bytes(), v.as_bytes()].concat()
}

impl Client {
    /// Sends a message and returns the answer, or the error number.
    fn ask(&mut self, kind: u8, parts: &[&[u8]]) -> Result<Vec<u8>, u32> {
        let body = parts.concat();
        let m = [&(body.len() as u32 + 7).to_le_bytes()[..], &[kind, 0x34, 0x12], &body].concat();
        let a = self.0.handle(&m);
        assert_eq!((word(&a) as usize, &a[5..7]), (a.len(), &[0x34, 0x12][..]));
        match a[4] {
            7 => Err(word(&a[7..])),
            k => {
                assert_eq!(k, kind + 1);
                Ok(a[7..].to_vec())
            }
        }
    }
    /// Walks to a new fid, name by name. Returns how many were found.
    fn walk(&mut self, from: u32, to: u32, names: &[&str]) -> Result<u16, u32> {
        let count = (names.len() as u16).to_le_bytes();
        let names: Vec<u8> = names.iter().flat_map(|n| s(n)).collect();
        self.ask(110, &[&n(from), &n(to), &count, &names]).map(|a| u16::from_le_bytes([a[0], a[1]]))
    }
    fn open(&mut self, fid: u32, flags: u32) -> Result<Vec<u8>, u32> {
        self.ask(12, &[&n(fid), &n(flags)])
    }
    fn read(&mut self, fid: u32, at: u64, count: u32) -> Result<Vec<u8>, u32> {
        self.ask(116, &[&n(fid), &at.to_le_bytes(), &n(count)]).map(|a| {
            assert_eq!(word(&a) as usize, a.len() - 4);
            a[4..].to_vec()
        })
    }
    fn write(&mut self, fid: u32, at: u64, data: &[u8]) -> Result<u32, u32> {
        self.ask(118, &[&n(fid), &at.to_le_bytes(), &n(data.len() as u32), data]).map(|a| word(&a))
    }
    fn create(&mut self, fid: u32, name: &str, flags: u32, mode: u32) -> Result<Vec<u8>, u32> {
        self.ask(14, &[&n(fid), &s(name), &n(flags), &n(mode), &n(0)])
    }
    fn set_attr(&mut self, fid: u32, valid: u32, mode: u32, uid: u32, size: u64) -> Result<Vec<u8>, u32> {
        self.ask(26, &[&n(fid), &n(valid), &n(mode), &n(uid), &n(0), &size.to_le_bytes(), &[0; 32]])
    }
    fn clunk(&mut self, fid: u32) {
        self.ask(120, &[&n(fid)]).unwrap();
    }
}

#[test]
fn reads_and_writes_what_the_host_has() {
    let t = Scratch::new("rw");
    let mut c = t.client(false);
    assert_eq!(c.walk(ROOT, 1, &["file"]), Ok(1));
    assert_eq!(c.read(1, 0, 100), Err(EBADF), "not open yet");
    c.open(1, 2).unwrap();
    assert_eq!(c.read(1, 3, 100).unwrap(), b"tents");
    assert_eq!(c.read(1, 3, 2).unwrap(), b"te");
    assert_eq!(c.read(1, 100, 2).unwrap(), b"");
    assert_eq!(c.write(1, 8, b" and more"), Ok(9));
    assert_eq!(fs::read(t.shared("file")).unwrap(), b"contents and more");
    // A new file, by a fid of the directory that becomes the file's.
    c.walk(ROOT, 2, &["sub"]).unwrap();
    c.create(2, "new", 1 | 0o100, 0o6755).unwrap();
    assert_eq!(c.write(2, 0, b"abc"), Ok(3));
    let m = fs::metadata(t.shared("sub/new")).unwrap();
    assert_eq!((m.len(), m.mode() & 0o7000), (3, 0), "and never set-user-id");
    c.set_attr(2, 8, 0, 0, 1).unwrap();
    c.set_attr(2, 1, 0o4711, 0, 0).unwrap();
    let m = fs::metadata(t.shared("sub/new")).unwrap();
    assert_eq!((m.len(), m.mode() & 0o7777), (1, 0o711));
    // Owners: only the guest's user, who is us, and root, who gets what it wants without a change.
    assert_eq!([0, 1000, 1001].map(|id| c.set_attr(2, 2, 0, id, 0).err()), [None, None, Some(EPERM)]);
    // Exclusive, and not.
    c.walk(ROOT, 3, &[]).unwrap();
    assert_eq!(c.create(3, "file", 1 | 0o300, 0o644), Err(EEXIST));
    c.create(3, "file", 0o100, 0o644).unwrap();
    assert_eq!(c.read(3, 0, 8).unwrap(), b"contents");
}

#[test]
fn no_name_leads_out() {
    let t = Scratch::new("out");
    let mut c = t.client(false);
    for bad in ["..", ".", "", "../secret", "sub/../../secret", "/etc", "a/b", "nul\0"] {
        assert_eq!(c.walk(ROOT, 9, &[bad]), Err(EINVAL), "{bad}");
        assert_eq!(c.create(ROOT, bad, 0o101, 0o644), Err(EINVAL), "{bad}");
        assert_eq!(c.ask(72, &[&n(ROOT), &s(bad), &n(0o755), &n(0)]), Err(EINVAL), "mkdir {bad}");
        assert_eq!(c.ask(16, &[&n(ROOT), &s(bad), &s("x"), &n(0)]), Err(EINVAL), "symlink {bad}");
        assert_eq!(c.ask(18, &[&n(ROOT), &s(bad), &n(0o010644), &n(0), &n(0), &n(0)]), Err(EINVAL), "mknod {bad}");
        assert_eq!(c.ask(70, &[&n(ROOT), &n(ROOT), &s(bad)]), Err(EINVAL), "link {bad}");
        assert_eq!(c.ask(76, &[&n(ROOT), &s(bad), &n(0)]), Err(EINVAL), "unlink {bad}");
        assert_eq!(c.ask(74, &[&n(ROOT), &s("file"), &n(ROOT), &s(bad)]), Err(EINVAL), "rename to {bad}");
        assert_eq!(c.ask(74, &[&n(ROOT), &s(bad), &n(ROOT), &s("x")]), Err(EINVAL), "rename {bad}");
    }
    assert_eq!(c.walk(ROOT, 9, &["sub", "..", "..", "secret"]), Err(EINVAL));
    assert_eq!(c.open(9, 0), Err(EBADF), "and makes no fid");
}

#[test]
fn symbolic_links_are_never_followed() {
    let t = Scratch::new("links");
    symlink("../secret", t.shared("up")).unwrap();
    symlink("../..", t.shared("dir")).unwrap();
    symlink("nowhere", t.shared("dangling")).unwrap();
    let mut c = t.client(false);
    c.walk(ROOT, 1, &["up"]).unwrap();
    assert_eq!(c.ask(22, &[&n(1)]).unwrap(), s("../secret"));
    assert_eq!(c.open(1, 0), Err(EACCES));
    assert_eq!(c.set_attr(1, 8, 0, 0, 0), Err(EACCES), "truncating it");
    assert!(c.set_attr(1, 1, 0o777, 0, 0).is_err(), "chmod");
    assert_eq!(fs::metadata(t.0.join("secret")).unwrap().len(), 6);
    assert_ne!(fs::metadata(t.0.join("secret")).unwrap().mode() & 0o777, 0o777);
    assert_eq!(c.walk(ROOT, 2, &["dir", "secret"]), Ok(1));
    c.walk(ROOT, 3, &["dir"]).unwrap();
    assert_eq!(c.walk(3, 4, &["secret"]), Err(ENOTDIR));
    assert_eq!(c.create(3, "x", 0o101, 0o644), Err(ENOTDIR));
    // Creating "through" a link.
    for name in ["up", "dangling"] {
        c.walk(ROOT, 5, &[]).unwrap();
        assert_eq!(c.create(5, name, 0o1101, 0o644), Err(EACCES), "{name}");
        c.clunk(5);
    }
    assert!(!t.shared("nowhere").exists());
    assert_eq!(fs::read(t.0.join("secret")).unwrap(), b"secret");
    // One can be made to point anywhere. It is just text to us.
    c.ask(16, &[&n(ROOT), &s("abs"), &s("/etc/passwd"), &n(0)]).unwrap();
    c.walk(ROOT, 6, &["abs"]).unwrap();
    assert_eq!((c.ask(22, &[&n(6)]).unwrap(), c.open(6, 0)), (s("/etc/passwd"), Err(EACCES)));
    // A hard link to a link is one to the link itself.
    c.ask(70, &[&n(ROOT), &n(1), &s("hard")]).unwrap();
    assert!(fs::symlink_metadata(t.shared("hard")).unwrap().is_symlink());
}

#[test]
fn a_directory_swapped_for_a_link_does_not_matter() {
    let t = Scratch::new("swap");
    fs::write(t.shared("sub/secret"), "ours").unwrap();
    let mut c = t.client(false);
    c.walk(ROOT, 1, &["sub"]).unwrap();
    // Another program on the host replaces the directory that the client holds.
    fs::rename(t.shared("sub"), t.shared("moved")).unwrap();
    symlink("..", t.shared("sub")).unwrap();
    c.walk(1, 2, &["secret"]).unwrap();
    c.open(2, 0).unwrap();
    assert_eq!(c.read(2, 0, 10).unwrap(), b"ours");
    assert_eq!(c.walk(ROOT, 3, &["sub", "secret"]), Ok(1));
}

#[test]
fn read_only_means_it() {
    let t = Scratch::new("ro");
    let mut c = t.client(true);
    c.walk(ROOT, 1, &["file"]).unwrap();
    for flags in [1, 2, 0o1000, 0o2001] {
        assert_eq!(c.open(1, flags), Err(EROFS), "{flags:o}");
    }
    c.open(1, 0).unwrap();
    assert_eq!(c.read(1, 0, 10).unwrap(), b"contents");
    let before = fs::metadata(t.shared("file")).unwrap();
    assert_eq!(c.write(1, 0, b"x"), Err(EROFS));
    assert_eq!(c.create(ROOT, "x", 0o100, 0o644), Err(EROFS));
    assert_eq!(c.create(ROOT, "file", 0, 0o644), Err(EROFS));
    for valid in [1, 2, 4, 8, 0x10, 0x20, 0x1b0] {
        assert_eq!(c.set_attr(1, valid, 0o777, 0, 0), Err(EROFS));
    }
    assert_eq!(c.ask(16, &[&n(ROOT), &s("l"), &s("x"), &n(0)]), Err(EROFS));
    assert_eq!(c.ask(18, &[&n(ROOT), &s("p"), &n(0o010644), &n(0), &n(0), &n(0)]), Err(EROFS));
    assert_eq!(c.ask(70, &[&n(ROOT), &n(1), &s("h")]), Err(EROFS));
    assert_eq!(c.ask(72, &[&n(ROOT), &s("d"), &n(0o755), &n(0)]), Err(EROFS));
    assert_eq!(c.ask(74, &[&n(ROOT), &s("file"), &n(ROOT), &s("g")]), Err(EROFS));
    assert_eq!(c.ask(76, &[&n(ROOT), &s("file"), &n(0)]), Err(EROFS));
    assert_eq!(c.ask(76, &[&n(ROOT), &s("sub"), &n(0x200)]), Err(EROFS));
    // Every other kind of message there could be, with a file and some zeroes.
    for kind in (0..=254).step_by(2).filter(|k| ![100, 120].contains(k)) {
        let _ = c.ask(kind, &[&n(1), &[0; 60]]);
    }
    let after = fs::metadata(t.shared("file")).unwrap();
    assert_eq!((before.mtime_nsec(), before.ctime_nsec(), before.mode()), (after.mtime_nsec(), after.ctime_nsec(), after.mode()));
    let mut names: Vec<_> = fs::read_dir(t.shared("")).unwrap().map(|e| e.unwrap().file_name()).collect();
    names.sort();
    assert_eq!(names, ["file", "sub"]);
}

#[test]
fn only_plain_files_are_opened() {
    let t = Scratch::new("special");
    let mut c = t.client(false);
    // Opening a pipe with nobody at the other end would hang.
    c.ask(18, &[&n(ROOT), &s("pipe"), &n(0o010644), &n(0), &n(0), &n(0)]).unwrap();
    c.walk(ROOT, 1, &["pipe"]).unwrap();
    assert_eq!(c.open(1, 0), Err(EACCES));
    assert_eq!(c.create(ROOT, "pipe", 0o101, 0o644), Err(EACCES));
    assert_eq!(c.ask(18, &[&n(ROOT), &s("sda"), &n(0o060644), &n(8), &n(0), &n(0)]), Err(EPERM));
    assert_eq!(c.ask(18, &[&n(ROOT), &s("null"), &n(0o020644), &n(1), &n(3), &n(0)]), Err(EPERM));
}

#[test]
fn files_outlive_their_names() {
    let t = Scratch::new("names");
    let mut c = t.client(false);
    c.walk(ROOT, 1, &["file"]).unwrap();
    c.walk(1, 2, &[]).unwrap();
    c.open(2, 0).unwrap();
    // After a rename, a link to the same fid works. After an unlink, it cannot.
    c.ask(74, &[&n(ROOT), &s("file"), &n(ROOT), &s("other")]).unwrap();
    c.ask(70, &[&n(ROOT), &n(1), &s("again")]).unwrap();
    assert_eq!(fs::metadata(t.shared("other")).unwrap().nlink(), 2);
    c.ask(76, &[&n(ROOT), &s("other"), &n(0)]).unwrap();
    fs::write(t.shared("other"), "another file").unwrap();
    assert_eq!(c.ask(70, &[&n(ROOT), &n(1), &s("third")]), Err(ENOENT));
    assert_eq!(c.read(2, 0, 10).unwrap(), b"contents");
    let attr = c.ask(24, &[&n(1), &0x7ffu64.to_le_bytes()]).unwrap();
    assert_eq!(attr.len(), 153);
}

#[test]
fn a_long_directory_comes_in_pieces() {
    let t = Scratch::new("dir");
    for i in 0..300 {
        fs::write(t.shared(&format!("sub/{i:0100}")), "").unwrap();
    }
    let mut c = t.client(false);
    c.walk(ROOT, 1, &["sub"]).unwrap();
    c.open(1, 0).unwrap();
    let (mut at, mut names) = (0u64, vec![]);
    loop {
        let a = c.ask(40, &[&n(1), &at.to_le_bytes(), &n(4000)]).unwrap();
        assert!(a.len() <= 4004);
        let mut e = &a[4..];
        if e.is_empty() {
            break;
        }
        while !e.is_empty() {
            at = u64::from_le_bytes(e[13..21].try_into().unwrap());
            let len = u16::from_le_bytes([e[22], e[23]]) as usize;
            names.push(String::from_utf8(e[24..24 + len].to_vec()).unwrap());
            e = &e[24 + len..];
        }
    }
    names.sort();
    names.dedup();
    assert_eq!((names.len(), &names[0][..], &names[1][..]), (302, ".", ".."));
}

#[test]
fn rubbish_is_an_error_and_not_a_crash() {
    let t = Scratch::new("rubbish");
    let mut c = t.client(false);
    c.walk(ROOT, 1, &["file"]).unwrap();
    c.open(1, 2).unwrap();
    let mut state = 1u32;
    let mut rnd = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state >> 3
    };
    for _ in 0..200_000 {
        let len = rnd() % 60;
        // Small numbers mostly, so that some of it makes sense.
        let mut m: Vec<u8> = (0..len).map(|_| if rnd() % 3 == 0 { rnd() as u8 } else { (rnd() % 3) as u8 }).collect();
        if let Some(kind) = m.get_mut(4) {
            *kind = (rnd() % 64 * 2) as u8;
            if *kind == 100 {
                continue;
            }
        }
        let a = c.0.handle(&m);
        assert_eq!(word(&a) as usize, a.len());
    }
    assert_eq!(fs::read(t.0.join("secret")).unwrap(), b"secret");
    assert_eq!(fs::read_dir(&t.0).unwrap().count(), 2);
}

#[test]
fn over_a_stream() {
    let t = Scratch::new("stream");
    let version = [&n(21)[..], &[100, 0xff, 0xff], &n(1 << 30), &s("9P2000.L")].concat();
    let unknown = [&n(7)[..], &[200, 1, 0]].concat();
    let mut out = vec![];
    let mut server = Server::new(&t.shared(""), false).unwrap();
    serve(&mut server, &mut &[version.clone(), unknown].concat()[..], &mut out).unwrap();
    assert_eq!(out[..21], [&n(21)[..], &[101, 0xff, 0xff], &n(1 << 20), &s("9P2000.L")].concat());
    assert_eq!(out[21..], [&n(11)[..], &[7, 1, 0], &n(95)].concat());
    for bad in [&n(6)[..], &n(u32::MAX), &version[..9]] {
        assert!(serve(&mut server, &mut &bad[..], &mut vec![]).is_err());
    }
}

#[test]
fn what_to_mount() {
    for (spec, dir, tag, read_only) in [
        ("/a", "/a", "/mnt", false),
        ("b:ro", "b", "/mnt:ro", true),
        ("/a:/x/y", "/a", "/x/y", false),
        ("/a:/x:ro", "/a", "/x:ro", true),
        ("/a:/x:rw", "/a", "/x", false),
        ("/a:b:/x", "/a:b", "/x", false),
    ] {
        let m = Mount::parse(spec);
        assert_eq!((m.dir.to_str().unwrap(), &m.tag[..], m.read_only), (dir, tag, read_only), "{spec}");
    }
    assert!(Server::new("/no/such".as_ref(), true).is_err());
    assert!(Server::new("/dev/null".as_ref(), true).is_err(), "not a directory");
}
