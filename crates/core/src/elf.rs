//! A minimal ELF32 loader: PT_LOAD segments, the entry point and `tohost`.

pub struct Image {
    pub entry: u32,
    /// Address of the riscv-tests `tohost` symbol, if there is one.
    pub tohost: Option<u32>,
    /// Physical address and contents, zero-padded to the memory size.
    pub segments: Vec<(u32, Vec<u8>)>,
}

/// None if `b` is not a well-formed little-endian ELF32 file.
pub fn parse(b: &[u8]) -> Option<Image> {
    let u16 = |o: usize| Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?) as usize);
    let u32 = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
    if b.get(..6)? != b"\x7fELF\x01\x01" {
        return None;
    }
    let mut segments = vec![];
    let (phoff, phentsize, phnum) = (u32(28)? as usize, u16(42)?, u16(44)?);
    for i in 0..phnum {
        let p = phoff + i * phentsize;
        if u32(p)? != 1 {
            continue;
        }
        let (off, pa, filesz, memsz) = (u32(p + 4)?, u32(p + 12)?, u32(p + 16)?, u32(p + 20)?);
        if memsz > 1 << 28 {
            return None;
        }
        let mut data = b.get(off as usize..)?.get(..filesz as usize)?.to_vec();
        data.resize(memsz.max(filesz) as usize, 0);
        segments.push((pa, data));
    }
    let mut tohost = None;
    let (shoff, shentsize, shnum) = (u32(32)? as usize, u16(46)?, u16(48)?);
    for i in 0..shnum {
        let s = shoff + i * shentsize;
        if u32(s + 4)? != 2 {
            continue;
        }
        let (off, size, link) = (u32(s + 16)? as usize, u32(s + 20)? as usize, u32(s + 24)? as usize);
        let strs = u32(shoff + link * shentsize + 16)? as usize;
        for sym in (off..off.checked_add(size)?).step_by(16) {
            let name = b.get(strs + u32(sym)? as usize..)?;
            if name.starts_with(b"tohost\0") {
                tohost = Some(u32(sym + 4)?);
            }
        }
    }
    Some(Image { entry: u32(24)?, tohost, segments })
}
