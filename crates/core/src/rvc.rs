//! Compressed instructions, expanded to 32-bit ones.
//!
//! Expansion depends on the pointer mode: capability mode gives several
//! encodings a capability meaning.

/// Expansion for all 2^16 parcels in both pointer modes. 0 is illegal.
pub struct Table {
    cap: Box<[u32]>,
    int: Box<[u32]>,
}

impl Table {
    pub fn new(sail_compat: bool) -> Self {
        let build = |cap| (0..=0xffffu32).map(|h| expand(h, cap, sail_compat)).collect();
        Table { cap: build(true), int: build(false) }
    }
    #[inline(always)]
    pub fn expand(&self, h: u16, cap: bool) -> u32 {
        let t = if cap { &self.cap } else { &self.int };
        t[h as usize]
    }
}

const NOP: u32 = 0x13;

fn i(op: u32, f3: u32, rd: u32, rs1: u32, imm: i32) -> u32 {
    (imm as u32 & 0xfff) << 20 | rs1 << 15 | f3 << 12 | rd << 7 | op
}
fn r(op: u32, f7: u32, f3: u32, rd: u32, rs1: u32, rs2: u32) -> u32 {
    f7 << 25 | rs2 << 20 | rs1 << 15 | f3 << 12 | rd << 7 | op
}
fn s(op: u32, f3: u32, rs1: u32, rs2: u32, imm: u32) -> u32 {
    (imm >> 5 & 0x7f) << 25 | rs2 << 20 | rs1 << 15 | f3 << 12 | (imm & 0x1f) << 7 | op
}
fn j(rd: u32, imm: i32) -> u32 {
    let u = imm as u32;
    (u >> 20 & 1) << 31 | (u >> 1 & 0x3ff) << 21 | (u >> 11 & 1) << 20 | (u >> 12 & 0xff) << 12
        | rd << 7
        | 0x6f
}
fn b(f3: u32, rs1: u32, imm: i32) -> u32 {
    let u = imm as u32;
    (u >> 12 & 1) << 31 | (u >> 5 & 0x3f) << 25 | rs1 << 15 | f3 << 12 | (u >> 1 & 0xf) << 8
        | (u >> 11 & 1) << 7
        | 0x63
}

/// Gather `h` bits: each (from, to) moves one bit.
fn bits(h: u32, map: &[(u32, u32)]) -> u32 {
    map.iter().fold(0, |a, &(f, t)| a | (h >> f & 1) << t)
}
fn sext(v: u32, n: u32) -> i32 {
    ((v << (32 - n)) as i32) >> (32 - n)
}

const Y: u32 = 0x7b;

/// Expand one parcel, or return 0 if it is illegal in this mode. `sail` picks
/// the pinned Sail model's treatment of the HINTs that would zero metadata.
pub fn expand(h: u32, cap: bool, sail: bool) -> u32 {
    let rd = h >> 7 & 31;
    let rs2 = h >> 2 & 31;
    let rdc = 8 + (h >> 2 & 7);
    let rsc = 8 + (h >> 7 & 7);
    let imm6 = sext(h >> 12 << 5 | rs2, 6);
    // A no-op on the value of rd, which would still strip its metadata. The
    // pinned spec makes these NOPs under RVY; the pinned Sail model does not.
    let hint = |plain: u32| match (sail, cap) {
        (false, _) => NOP,
        (true, true) => 0,
        (true, false) => plain,
    };
    match (h & 3, h >> 13) {
        (0, 0) => {
            let imm = bits(h, &[(12, 5), (11, 4), (10, 9), (9, 8), (8, 7), (7, 6), (6, 2), (5, 3)]);
            match (imm, cap) {
                (0, _) => 0,
                (_, true) => i(Y, 4, rdc, 2, imm as i32),
                (_, false) => i(0x13, 0, rdc, 2, imm as i32),
            }
        }
        (0, 2) | (0, 6) => {
            let imm = bits(h, &[(12, 5), (11, 4), (10, 3), (6, 2), (5, 6)]);
            if h >> 13 == 2 { i(0x03, 2, rdc, rsc, imm as i32) } else { s(0x23, 2, rsc, rdc, imm) }
        }
        (0, 3) | (0, 7) if cap => {
            let imm = bits(h, &[(12, 5), (11, 4), (10, 3), (6, 7), (5, 6)]);
            if h >> 13 == 3 { i(Y, 1, rdc, rsc, imm as i32) } else { s(Y, 2, rsc, rdc, imm) }
        }
        (1, 0) => match (rd, imm6) {
            (0, _) => NOP,
            (_, 0) => hint(i(0x13, 0, rd, rd, 0)),
            _ => i(0x13, 0, rd, rd, imm6),
        },
        (1, 1) | (1, 5) => {
            let imm = bits(
                h,
                &[(12, 11), (11, 4), (10, 9), (9, 8), (8, 10), (7, 6), (6, 7), (5, 3), (4, 2), (3, 1), (2, 5)],
            );
            j((h >> 13 == 1) as u32, sext(imm, 12))
        }
        (1, 2) => i(0x13, 0, rd, 0, imm6),
        (1, 3) if rd == 2 => {
            let imm = sext(bits(h, &[(12, 9), (6, 4), (5, 6), (4, 8), (3, 7), (2, 5)]), 10);
            match (imm, cap) {
                (0, _) => 0,
                (_, true) => i(Y, 4, 2, 2, imm),
                (_, false) => i(0x13, 0, 2, 2, imm),
            }
        }
        (1, 3) => {
            if imm6 == 0 { 0 } else { (imm6 as u32) << 12 | rd << 7 | 0x37 }
        }
        (1, 4) => {
            let hi = h >> 12 & 1;
            match h >> 10 & 3 {
                // On RV32 shift amounts of 32 and up are reserved for custom use.
                n @ (0 | 1) if hi == 0 => {
                    let plain = r(0x13, n << 5, 5, rsc, rsc, rs2);
                    if rs2 == 0 { hint(plain) } else { plain }
                }
                2 => i(0x13, 7, rsc, rsc, imm6),
                3 if hi == 0 => {
                    let (f7, f3) = [(0x20, 0), (0, 4), (0, 6), (0, 7)][(h >> 5 & 3) as usize];
                    r(0x33, f7, f3, rsc, rsc, rdc)
                }
                _ => 0,
            }
        }
        (1, 6) | (1, 7) => {
            let imm = bits(h, &[(12, 8), (11, 4), (10, 3), (6, 7), (5, 6), (4, 2), (3, 1), (2, 5)]);
            b(h >> 13 & 1, rsc, sext(imm, 9))
        }
        (2, 0) if h >> 12 & 1 == 0 => {
            let plain = r(0x13, 0, 1, rd, rd, rs2);
            match (rd, rs2) {
                (0, _) => NOP,
                (_, 0) => hint(plain),
                _ => plain,
            }
        }
        (2, 2) if rd != 0 => {
            let imm = bits(h, &[(12, 5), (6, 4), (5, 3), (4, 2), (3, 7), (2, 6)]);
            i(0x03, 2, rd, 2, imm as i32)
        }
        (2, 3) if cap && rd != 0 => {
            let imm = bits(h, &[(12, 5), (6, 4), (5, 3), (4, 8), (3, 7), (2, 6)]);
            i(Y, 1, rd, 2, imm as i32)
        }
        (2, 4) => match (h >> 12 & 1, rd, rs2) {
            (_, 0, 0) if h >> 12 & 1 == 1 => 0x0010_0073,
            (_, 0, 0) => 0,
            (link, _, 0) => i(0x67, 0, link, rd, 0),
            (0, 0, _) => NOP,
            (0, _, _) if cap => r(Y, 3, 0, rd, rs2, 0),
            (0, _, _) => r(0x33, 0, 0, rd, 0, rs2),
            (_, _, _) => r(0x33, 0, 0, rd, rd, rs2),
        },
        (2, 6) => {
            let imm = bits(h, &[(12, 5), (11, 4), (10, 3), (9, 2), (8, 7), (7, 6)]);
            s(0x23, 2, 2, rs2, imm)
        }
        (2, 7) if cap => {
            let imm = bits(h, &[(12, 5), (11, 4), (10, 3), (9, 8), (8, 7), (7, 6)]);
            s(Y, 2, 2, rs2, imm)
        }
        _ => 0,
    }
}
