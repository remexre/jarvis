//! Taking 9P messages apart and putting them together. Numbers are little-endian.

use crate::{errno, Error, Result};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

/// What is left of a message.
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.0.len() {
            return Err(Error(errno::EINVAL));
        }
        let (now, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(now)
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    pub fn str(&mut self) -> Result<&'a OsStr> {
        let n = self.u16()?;
        Ok(OsStr::from_bytes(self.bytes(n as usize)?))
    }
    /// The name of something in a directory. This is what keeps a client inside
    /// the directory it was given: anything that could lead elsewhere is refused.
    pub fn name(&mut self) -> Result<&'a OsStr> {
        let name = self.str()?;
        match name.as_bytes() {
            b"" | b"." | b".." => Err(Error(errno::EINVAL)),
            n if n.contains(&b'/') || n.contains(&0) => Err(Error(errno::EINVAL)),
            _ => Ok(name),
        }
    }
}

/// An answer: size, type and tag first. The size is filled in at the end.
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn new(kind: u8, tag: u16) -> Self {
        let mut w = Writer(Vec::with_capacity(32));
        w.u32(0).u8(kind).u16(tag);
        w
    }
    pub fn put(&mut self, b: &[u8]) -> &mut Self {
        self.0.extend_from_slice(b);
        self
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.put(&[v])
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.put(&v.to_le_bytes())
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.put(&v.to_le_bytes())
    }
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.put(&v.to_le_bytes())
    }
    pub fn str(&mut self, s: &OsStr) -> &mut Self {
        self.u16(s.len() as u16).put(s.as_bytes())
    }
    pub fn finish(mut self) -> Vec<u8> {
        let size = self.0.len() as u32;
        self.0[..4].copy_from_slice(&size.to_le_bytes());
        self.0
    }
}
