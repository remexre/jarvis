//! Random hart states, memory images and programs.
//!
//! Uniformly random bits mostly fault, so nearly everything here is biased
//! towards values that get past the first check and towards the edges of the
//! next one. The core's own capability operations build the starting
//! capabilities; that only shapes the inputs, never the expected results.

use crate::state::{TestBus, RAM_BASE};
use jarvis_core::cap::{perm, META_CT};
use jarvis_core::{Cap, CapFmt, Config, Cpu, Priv};

pub const RAM_SIZE: u32 = 0x1_0000;
const CODE_PAGES: u32 = 4;
/// Root table, then two leaf tables.
const PT_PAGE: u32 = 12;
const PT_PAGES: std::ops::Range<u32> = PT_PAGE..PT_PAGE + 3;

/// xorshift64*
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // Spread nearby seeds apart, and avoid the all-zero state.
        let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ z >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        Rng((z ^ z >> 31) | 1)
    }
    pub fn u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    pub fn u32(&mut self) -> u32 {
        (self.u64() >> 32) as u32
    }
    pub fn below(&mut self, n: u32) -> u32 {
        ((self.u32() as u64 * n as u64) >> 32) as u32
    }
    pub fn pct(&mut self, p: u32) -> bool {
        self.below(100) < p
    }
    pub fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len() as u32) as usize]
    }
}

/// An address worth having in a register.
fn addr(r: &mut Rng) -> u32 {
    let edge = |r: &mut Rng| r.below(33).wrapping_sub(16);
    match r.below(16) {
        0..=8 => {
            // Data pages, usually 8-byte aligned.
            let a = RAM_BASE + (CODE_PAGES << 12) + r.below((PT_PAGE - CODE_PAGES) << 12);
            if r.pct(75) { a & !7 } else { a }
        }
        9 => RAM_BASE + r.below(RAM_SIZE),
        10 | 11 => {
            (RAM_BASE + (r.below(RAM_SIZE >> 12) << 12)).wrapping_add(edge(r))
        }
        12 => (RAM_BASE + RAM_SIZE).wrapping_add(edge(r)),
        13 => edge(r),
        14 => 1u32.wrapping_shl(r.u32()).wrapping_add(edge(r)),
        _ => r.u32(),
    }
}

fn int(r: &mut Rng) -> u32 {
    match r.below(8) {
        0 | 1 => addr(r),
        2 => r.below(64),
        3 => r.below(64).wrapping_neg(),
        4 => 1u32.wrapping_shl(r.u32()),
        5 => r.pick(&[0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 0]),
        _ => r.u32(),
    }
}

fn length(r: &mut Rng) -> u32 {
    match r.below(8) {
        0 => r.below(16),
        1 => 8 << r.below(4),
        2 => r.below(1024),
        3 => 0x1000 << r.below(5),
        4 => r.below(RAM_SIZE),
        5 => 1u32.wrapping_shl(r.u32()).wrapping_add(r.below(5)).wrapping_sub(2),
        6 => RAM_SIZE,
        _ => r.u32(),
    }
}

/// Permission bits to clear; often none.
fn perm_mask(r: &mut Rng) -> u32 {
    use perm::*;
    match r.below(8) {
        0..=2 => 0,
        // One permission, or a pair whose loss changes the encoding row.
        3..=6 => r.pick(&[W, LM, LG, SL, G, C, SDP, ASR, X, R, LM | X, C | X, W | X, C | LM, 1 << SDP_SHIFT]),
        _ => r.u32() & r.u32(),
    }
}

/// Any capability-register value.
fn cap(r: &mut Rng, f: &CapFmt) -> Cap {
    match r.below(20) {
        0..=2 => return Cap::int(int(r)),
        3 => return Cap { addr: int(r), meta: r.u32(), tag: false },
        // Never produced by capability operations, but each instruction still
        // has defined behaviour on it.
        4 if r.pct(40) => return Cap { addr: addr(r), meta: r.u32(), tag: true },
        // Well-formed fields around arbitrary bounds, anywhere.
        5 => {
            let addr = if r.pct(50) { int(r) } else { r.u32() };
            let meta = f.root().meta & !0xf_ffff | r.u32() & 0xf_ffff;
            return Cap { addr, meta, tag: true };
        }
        _ => {}
    }
    let mut c = f.root();
    c.addr = addr(r);
    match r.below(6) {
        0 => {}
        1 => {
            c.addr = RAM_BASE;
            c = f.set_bounds(c, RAM_SIZE, false);
            c.addr = RAM_BASE + r.below(RAM_SIZE);
        }
        _ => {
            let len = length(r);
            c = f.set_bounds(c, len, false);
            match r.below(10) {
                0..=3 => c = f.yaddrw(c, c.addr.wrapping_add(r.below(len.max(1))), false),
                // Near the ends of the representable region, which reaches a
                // quarter of 2^(E+MW) below the base.
                4 | 5 => {
                    let unit = 1u32 << (32 - len.leading_zeros()).saturating_sub(9);
                    let edge = r.pick(&[256u32.wrapping_neg(), 768]).wrapping_mul(unit);
                    let near = r.below(97).wrapping_sub(48);
                    c = f.yaddrw(c, c.addr.wrapping_add(edge).wrapping_add(near), false);
                }
                _ => {}
            }
        }
    }
    let mask = perm_mask(r);
    c = f.ypermc(c, mask);
    if f.ext.hybrid && f.perms(c.meta) & perm::X != 0 && r.pct(40) {
        c.meta = f.with_mode(c.meta, true);
    }
    if r.pct(10) {
        c.meta |= META_CT;
    }
    if r.pct(4) {
        c.meta ^= 1 << r.below(32);
    }
    if r.pct(4) {
        c.tag = false;
    }
    c
}

/// A capability that code can run from, most of the time.
fn code_cap(r: &mut Rng, f: &CapFmt) -> Cap {
    if r.pct(3) {
        // No operation can leave an odd address in pcc or xepc.
        let c = cap(r, f);
        return Cap { addr: c.addr & !1, ..c };
    }
    let mut c = f.root();
    if r.pct(25) {
        c.addr = RAM_BASE;
        c = f.set_bounds(c, RAM_SIZE, false);
    } else if r.pct(10) {
        c.addr = RAM_BASE + (r.below(0x400) & !3);
        c = f.set_bounds(c, 0x100 + r.below(0x3000), false);
    }
    let start = c.addr.max(RAM_BASE);
    c = f.yaddrw(c, (start + r.below(0x800)) & !1, false);
    if r.pct(30) {
        // Keep X, or nothing runs.
        let m = if r.pct(50) { perm::ASR } else { perm_mask(r) & !(perm::X | perm::R) };
        c = f.ypermc(c, m);
    }
    let int = f.ext.hybrid && r.pct(40) && f.perms(c.meta) & perm::X != 0;
    if f.ext.hybrid && f.perms(c.meta) & perm::X != 0 {
        c.meta = f.with_mode(c.meta, int);
    }
    c
}

const CSRS: &[u32] = &[
    0x03f, 0x07f, 0x100, 0x104, 0x105, 0x106, 0x10a, 0x140, 0x141, 0x142, 0x143, 0x144, 0x14d, 0x15d,
    0x17f, 0x180, 0x300, 0x301, 0x302, 0x303, 0x304, 0x305, 0x306, 0x30a, 0x310, 0x312, 0x31a, 0x320,
    0x323, 0x340, 0x341, 0x342, 0x343, 0x344, 0x37f, 0xb00, 0xb02, 0xb03, 0xb80, 0xb82, 0xb83, 0xc00,
    0xc01, 0xc02, 0xc03, 0xc80, 0xc81, 0xc82, 0xc83, 0xf11, 0xf12, 0xf13, 0xf14, 0xf15,
];

fn reg(r: &mut Rng) -> u32 {
    if r.pct(50) { 8 + r.below(8) } else { r.below(32) }
}

/// Destination: usually one of a few registers, so good pointers survive.
fn dest(r: &mut Rng) -> u32 {
    if r.pct(75) { r.pick(&[0, 5, 6, 7, 28, 29, 30, 31]) } else { reg(r) }
}

fn small(r: &mut Rng) -> u32 {
    match r.below(4) {
        0 => 0,
        1 => r.below(256) & !7,
        2 => r.below(64).wrapping_sub(32) & 0xfff,
        _ => r.below(4096),
    }
}

/// What a test concentrates on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// Anything goes, from any state.
    Wild,
    /// A state in which most things work, so that long runs retire.
    Tame,
    /// Capability manipulation, with nothing that can trap.
    Caps,
    /// Supervisor memory accesses while the controls on them change.
    Paging,
    /// Machine-mode traffic through the capability CSRs.
    Csrs,
}

/// One instruction: (bits, length in bytes).
pub fn insn(r: &mut Rng, style: Style) -> (u32, u32) {
    if style == Style::Caps {
        let pick = [58, 60, 62, 64, 66, 67, 68, 70, 72, 73, 76, 78, 79, 81];
        let which = r.pick(&pick);
        return (insn32(r, which), 4);
    }
    if style == Style::Csrs && r.pct(70) {
        let csr = r.pick(&[0x03f, 0x07f, 0x105, 0x105, 0x140, 0x141, 0x17f, 0x305, 0x305, 0x340, 0x341, 0x37f]);
        let (rs1, op, rd) = (reg(r), r.pick(&[1, 1, 1, 2, 3, 5, 6, 7]), dest(r));
        return (csr << 20 | rs1 << 15 | op << 12 | rd << 7 | 0x73, 4);
    }
    if style == Style::Paging && r.pct(60) {
        if r.pct(35) {
            return (flip_status(r), 4);
        }
        let which = r.pick(&[25, 26, 32, 33, 37, 42, 49, 54, 97]);
        return (insn32(r, which), 4);
    }
    if r.pct(25) {
        if r.pct(3) {
            return (nop_hint(r), 2);
        }
        // Any 16-bit parcel, usually one that is legal in some mode.
        loop {
            let h = r.u32() & 0xffff;
            let legal = [false, true].iter().any(|&cap| jarvis_core::rvc::expand(h, cap, false) != 0);
            if h & 3 != 3 && (legal || r.pct(4)) {
                return (h, 2);
            }
        }
    }
    let which = r.below(100);
    (insn32(r, which), 4)
}

/// C.ADDI, C.SLLI, C.SRLI or C.SRAI that leaves the value of rd alone.
fn nop_hint(r: &mut Rng) -> u32 {
    let (rd, rdc) = (1 + r.below(31), r.below(8));
    r.pick(&[1 | rd << 7, 2 | rd << 7, 0x8001 | rdc << 7, 0x8401 | rdc << 7])
}

/// Set or clear SUM, MXR or MPRV, whose masks fill() leaves in x24 to x26.
fn flip_status(r: &mut Rng) -> u32 {
    let (csr, op) = (r.pick(&[0x100, 0x100, 0x300]), r.pick(&[2, 3]));
    csr << 20 | r.pick(&[24, 25, 26]) << 15 | op << 12 | 0x73
}

fn insn32(r: &mut Rng, which: u32) -> u32 {
    let (rd, rs1, rs2) = (dest(r), reg(r), reg(r));
    let i = |op: u32, f3: u32, imm: u32| imm << 20 | rs1 << 15 | f3 << 12 | rd << 7 | op;
    let s = |op: u32, f3: u32, imm: u32| {
        (imm >> 5 & 0x7f) << 25 | rs2 << 20 | rs1 << 15 | f3 << 12 | (imm & 31) << 7 | op
    };
    let rr = |op: u32, f7: u32, f3: u32| f7 << 25 | rs2 << 20 | rs1 << 15 | f3 << 12 | rd << 7 | op;
    match which {
        // Integer
        0..=5 => i(0x13, r.below(8), small(r)),
        6..=8 => rr(0x13, r.pick(&[0, 0, 0x20, 1]), r.pick(&[1, 5])),
        9..=14 => rr(0x33, r.pick(&[0, 0x20, 1, 1]), r.below(8)),
        15 => r.u32() & !0xfff | rd << 7 | 0x37,
        16 | 17 => (r.u32() & !0xfff & if r.pct(50) { 0x7fff } else { !0 }) | rd << 7 | 0x17,
        // Control flow: short hops.
        18..=20 => {
            let imm = r.below(128).wrapping_sub(32) & !1;
            let imm = if r.pct(5) { r.u32() } else { imm };
            (imm >> 12 & 1) << 31 | (imm >> 5 & 0x3f) << 25 | rs2 << 20 | rs1 << 15 | r.below(8) << 12
                | (imm >> 1 & 15) << 8 | (imm >> 11 & 1) << 7 | 0x63
        }
        21 | 22 => {
            let imm = if r.pct(5) { r.u32() } else { r.below(256).wrapping_sub(64) };
            (imm >> 20 & 1) << 31 | (imm >> 1 & 0x3ff) << 21 | (imm >> 11 & 1) << 20
                | (imm >> 12 & 0xff) << 12 | rd << 7 | 0x6f
        }
        23 | 24 => i(0x67, 0, if r.pct(60) { 0 } else { small(r) }),
        // Integer memory
        25..=31 => i(0x03, r.pick(&[0, 1, 2, 2, 4, 5, 3, 6]), small(r)),
        32..=36 => s(0x23, r.pick(&[0, 1, 2, 2, 3]), small(r)),
        37..=41 => {
            let f5 = r.pick(&[2, 2, 3, 3, 1, 0, 4, 12, 8, 16, 20, 24, 28, 5]);
            let rs2 = if f5 == 2 && r.pct(95) { 0 } else { rs2 };
            let f3 = if r.pct(80) { 2 } else { r.below(3) };
            f5 << 27 | r.below(4) << 25 | rs2 << 20 | rs1 << 15 | f3 << 12 | rd << 7 | 0x2f
        }
        // Capability memory
        42..=48 => i(0x7b, 1, small(r) & if r.pct(90) { 0xff8 } else { !0 }),
        49..=53 => s(0x7b, 2, small(r) & if r.pct(90) { 0xff8 } else { !0 }),
        54..=57 => {
            let f5 = r.pick(&[2, 2, 3, 3, 1, 1, 0]);
            let rs2 = if f5 == 2 && r.pct(95) { 0 } else { rs2 };
            f5 << 27 | r.below(4) << 25 | rs2 << 20 | rs1 << 15 | 3 << 12 | rd << 7 | 0x7b
        }
        // Capability manipulation
        58..=67 => rr(
            0x7b,
            r.pick(&[
                0b0000011, 0b0000001, 0b0000110, 0b0000111, 0b0001011, 0b0001110, 0b0001111, 0b0010011,
                0b0010011, 0b0011011, 0b0100011, 0b0101011,
            ]),
            0,
        ),
        68..=72 => {
            let f7 = r.pick(&[0b1111010, 0b1111010, 0b1111000, 0b0000011]);
            let sel = if f7 == 0b1111010 { r.below(9) } else { 0 };
            f7 << 25 | sel << 20 | rs1 << 15 | rd << 7 | 0x7b
        }
        73 | 74 => 0b0010111 << 25 | rs2 << 20 | rd << 7 | 0x7b,
        75 => 0b0101011 << 25 | r.below(2) << 20 | 0x7b,
        76..=78 => i(0x7b, 4, small(r)),
        79..=81 => i(0x7b, 5, 7 << 9 | r.below(512)),
        // System
        82..=91 => {
            let csr = match r.below(100) {
                0..=2 => r.below(4096),
                // The widened and new capability CSRs deserve extra attention.
                3..=40 => r.pick(&[0x03f, 0x07f, 0x105, 0x140, 0x141, 0x17f, 0x305, 0x340, 0x341, 0x37f]),
                _ => r.pick(CSRS),
            };
            let rs1 = if r.pct(30) { 0 } else { rs1 };
            csr << 20 | rs1 << 15 | r.pick(&[1, 1, 2, 3, 5, 6, 7]) << 12 | rd << 7 | 0x73
        }
        92 => r.pick(&[0x73, 0x73, 0x0010_0073]),
        93 | 94 => r.pick(&[0x3020_0073, 0x1020_0073]),
        95 => r.pick(&[0x1050_0073, 0x1200_0073, 0x100f, 0x0ff0_000f]) | rs1 << 15 & r.pick(&[0, 0xf_8000]),
        96 => rr(0x7b, r.below(128), r.below(8)),
        97 => 0b0001001 << 25 | rs2 << 20 | rs1 << 15 | 0x73,
        98 => r.u32(),
        _ => rr(0x33, r.pick(&[0, 0x20]), r.below(8)),
    }
}

fn pte(r: &mut Rng, ppn: u32, tame: bool) -> u32 {
    if tame && r.pct(85) {
        return ppn << 10 | 0xcf | r.below(2) << 4;
    }
    let flags = match r.below(12) {
        0..=5 => 0xcf | r.below(2) << 4,
        6 => 0xcb | r.below(2) << 4,
        7 => r.u32() & 0x3ff,
        _ => (0xc1 | r.below(16) << 1) & !(1 << r.below(16)) | r.below(2) << 4,
    };
    let ppn = if r.pct(4) { ppn ^ 1 << r.below(22) } else { ppn };
    ppn << 10 | flags
}

/// Fill `cpu` with a random state and program.
pub fn fill(cpu: &mut Cpu<TestBus>, r: &mut Rng, cfg: Config) {
    let f = cpu.fmt.clone();
    cpu.cfg = cfg;
    let style = r.pick(&[
        Style::Wild, Style::Wild, Style::Tame, Style::Tame, Style::Caps, Style::Paging, Style::Csrs,
    ]);
    let tame = style != Style::Wild;

    // Memory: code, then data with some capabilities in it, then page tables.
    let ram = &mut cpu.bus.ram;
    ram.tags.fill(0);
    let code_end = (CODE_PAGES << 12) as usize;
    let mut at = 0;
    while at < code_end {
        if style == Style::Paging && at % 4 == 0 && code_end - at >= 12 && r.pct(25) {
            // The same access on both sides of a change to its permissions.
            let which = r.pick(&[25, 32, 42, 49]);
            let w = insn32(r, which) & !(31 << 15) | (8 + r.below(7)) << 15;
            for w in [w, flip_status(r), w] {
                ram.store(at, 4, w);
                at += 4;
            }
            continue;
        }
        let (w, n) = insn(r, style);
        let n = n.min((code_end - at) as u32);
        ram.store(at, n, w);
        at += n as usize;
    }
    for off in (code_end..RAM_SIZE as usize).step_by(8) {
        if r.pct(30) {
            let mut c = cap(r, &f);
            if r.pct(15) && !c.sealed() {
                // Writable but holding no capabilities: loads treat it apart.
                c = f.ypermc(c, perm::C);
            }
            ram.store_cap(off, c.bits(), c.tag);
        } else {
            ram.store_cap(off, r.u64(), false);
        }
    }
    let pt = |n: u32| (RAM_BASE >> 12) + PT_PAGE + n;
    for i in 0..1024u32 {
        // RAM through the first leaf table, near-zero addresses through the
        // second, and an aliasing superpage or two.
        let v = match i {
            0x200 => pt(1) << 10 | 1,
            0x000 | 0x3ff => pt(2) << 10 | 1,
            0x201 | 0x100 => pte(r, RAM_BASE >> 12, tame),
            _ => 0,
        };
        let v = if v != 0 && r.pct(3) { v ^ 1 << r.below(32) } else { v };
        ram.store((PT_PAGE as usize) << 12 | (i as usize) << 2, 4, v);
        for t in 1..3u32 {
            let page = i % 16;
            let code = i < CODE_PAGES && t == 1 && r.pct(97);
            let v = if t == 1 && i >= 17 {
                0
            } else if code {
                // Supervisor code has to be off user pages to run at all.
                let user = style != Style::Paging && r.pct(50);
                ((RAM_BASE >> 12) + page) << 10 | 0xcf | (user as u32) << 4
            } else {
                let to = if r.pct(80) { page } else { r.below(18) };
                pte(r, (RAM_BASE >> 12) + to, tame)
            };
            ram.store(((PT_PAGE + t) as usize) << 12 | (i as usize) << 2, 4, v);
        }
    }
    cpu.bus.pt_pages = PT_PAGES;
    cpu.bus.pt_written = false;

    for i in 1..32 {
        cpu.x[i] = cap(r, &f);
    }
    cpu.x[2].addr &= !15;
    if matches!(style, Style::Tame | Style::Paging) {
        // Roomy pointers in the registers that memory operands favour.
        for i in [2, 8, 9, 10, 11, 12, 13, 14] {
            if r.pct(70) {
                let mut c = f.root();
                // Few pages when testing paging, so that translations repeat.
                let pages = if style == Style::Paging { 2 } else { PT_PAGE - CODE_PAGES };
                c.addr = RAM_BASE + (CODE_PAGES << 12) + (r.below(pages << 12) & !7);
                let mask = match r.below(10) {
                    0..=2 => perm_mask(r),
                    3 => perm::LM,
                    _ => 0,
                };
                cpu.x[i] = f.ypermc(c, mask);
            }
        }
    }

    let c = &mut cpu.csr;
    c.mstatus = 0;
    for bit in [1, 3, 5, 7, 8, 17, 18, 18, 19, 20, 21, 22] {
        if r.pct(if bit < 17 { 50 } else { 25 }) {
            c.mstatus |= 1 << bit;
        }
    }
    c.mstatus |= r.pick(&[0, 1, 3]) << 11;
    c.medeleg = r.u64() & 0x1f_0000_b3ff;
    c.mideleg = r.u32() & 0x222;
    c.mie = if r.pct(70) { 0 } else { r.u32() & 0xaaa };
    c.mip = r.u32() & r.u32() & 0x22a;
    c.mcause = r.u32() & 0x8000_003f;
    c.scause = r.u32() & 0x8000_003f;
    c.mtval = int(r);
    c.stval = int(r);
    c.menvcfg = r.u32() & 1 | (r.pct(80) as u32) << 9;
    c.menvcfgh = (r.pct(50) as u32) << 31;
    c.senvcfg = r.u32() & 1 | (r.pct(80) as u32) << 9;
    c.mcounteren = r.u32() & 7;
    c.scounteren = r.u32() & 7;
    c.mcountinhibit = if r.pct(80) { 0 } else { r.u32() & 5 };
    c.mcycle = if r.pct(20) { u32::MAX as u64 - r.below(64) as u64 } else { r.u64() };
    c.minstret = if r.pct(20) { u32::MAX as u64 - r.below(64) as u64 } else { r.u64() };
    let sv32 = r.pct(80);
    c.satp = (sv32 as u32) << 31 | r.below(512) << 22 | (RAM_BASE >> 12) + PT_PAGE;
    if r.pct(3) {
        c.satp ^= 1 << r.below(20);
    }
    let tvec = |r: &mut Rng| {
        let mut c = code_cap(r, &f);
        c.tag &= !f.malformed(c.meta);
        c.addr = c.addr & !3 | (r.pct(40) as u32);
        c
    };
    c.mtvec = tvec(r);
    c.stvec = tvec(r);
    let epc = |r: &mut Rng| {
        let mut c = code_cap(r, &f);
        if r.pct(20) {
            c.meta |= META_CT;
        }
        // Nothing leaves a tag on a malformed xepc.
        c.tag &= !f.malformed(c.meta);
        c.addr &= !1;
        c
    };
    c.mepc = epc(r);
    c.sepc = epc(r);
    c.mscratch = cap(r, &f);
    c.sscratch = cap(r, &f);
    c.mtidc = cap(r, &f);
    c.stidc = cap(r, &f);
    c.utidc = cap(r, &f);
    c.ddc = if r.pct(if tame { 90 } else { 50 }) { f.root() } else { cap(r, &f) };
    if !cfg.ext.hybrid {
        c.menvcfg |= 1 << 9;
        c.senvcfg |= 1 << 9;
        c.ddc = f.root();
    }

    cpu.bus.clint.mtime = r.u64() >> r.below(40);
    let near = |r: &mut Rng, t: u64| match r.below(4) {
        0 => t.wrapping_add(r.below(64) as u64),
        1 => 0,
        _ => u64::MAX,
    };
    cpu.bus.clint.mtimecmp = near(r, cpu.bus.clint.mtime);
    cpu.csr.stimecmp = near(r, cpu.bus.clint.mtime);
    cpu.bus.clint.msip = cpu.csr.mip & 8 != 0;

    cpu.prv = r.pick(&[Priv::M, Priv::S, Priv::S, Priv::U]);
    cpu.pcc = code_cap(r, &f);
    if matches!(style, Style::Caps | Style::Csrs) {
        cpu.prv = Priv::M;
        cpu.csr.mie = 0;
        cpu.pcc = Cap { addr: RAM_BASE + (r.below(0x800) & !3), ..f.root() };
        if r.pct(70) && f.ext.hybrid {
            cpu.pcc.meta = f.with_mode(cpu.pcc.meta, false);
        }
    }
    if style == Style::Paging {
        cpu.prv = r.pick(&[Priv::S, Priv::S, Priv::M]);
        cpu.csr.satp |= 1 << 31;
        if cpu.prv == Priv::S {
            // MPRV cannot be set below M. Handle most traps in S too, or the
            // rest of the test would run untranslated.
            cpu.csr.mstatus &= !(1 << 17);
            if r.pct(80) {
                cpu.csr.medeleg = 0x1f_0000_b3ff;
                cpu.csr.mstatus |= 1 << 18;
            }
        }
        for (i, bit) in [(24, 18), (25, 19), (26, 17)] {
            cpu.x[i] = Cap::int(1 << bit);
        }
    }
    cpu.reservation = r.pct(30).then(|| (RAM_BASE + r.below(RAM_SIZE)) & !7);
    cpu.sync();
}

/// The same, with a program of functions that call each other and loop, in capability mode,
/// and in which few things trap. It is for `run`, not for single steps against Sail.
pub fn fill_loops(cpu: &mut Cpu<TestBus>, r: &mut Rng, cfg: Config) {
    fill(cpu, r, cfg);
    let f = cpu.fmt.clone();
    // Good pointers for x8 to x15, and what handles traps, are at the end of the code.
    let code_end = (CODE_PAGES << 12) - 0x200;
    let (handlers, table) = (code_end, code_end + 0x100);
    // Where functions start: some of them near the end of a page.
    let mut starts = vec![];
    for i in 0..2 + r.below(6) {
        let page = (i % CODE_PAGES) << 12;
        starts.push(page + if r.pct(30) { 0xf00 + (r.below(0xe0) & !1) } else { r.below(0xe00) & !1 });
    }
    for i in 0..starts.len() {
        function(&mut cpu.bus.ram, r, &starts, i, code_end);
    }
    let bounded = r.pct(50);
    let wide = r.pct(50);
    let code = |r: &mut Rng, off: Option<u32>| {
        let mut c = f.root();
        c.meta = f.with_mode(c.meta, false);
        c.addr = RAM_BASE;
        if off.is_none() && bounded {
            c = f.set_bounds(c, CODE_PAGES << 12, true);
        }
        c.addr += off.unwrap_or_else(|| r.pick(&starts));
        c
    };
    // Most pointers that memory is accessed through have to be good.
    for i in 8..16 {
        let c = pointer(r, &f, &starts, wide);
        cpu.x[i] = c;
        cpu.bus.ram.store_cap(table as usize + 8 * (i - 8), c.bits(), c.tag);
    }
    if r.pct(80) {
        let sp = (CODE_PAGES << 12) + 8 * r.below(256);
        cpu.x[2] = Cap { addr: RAM_BASE + sp, ..f.root() };
        // More of them on the stack, so that one place sees many.
        for i in 0..POINTERS {
            let c = pointer(r, &f, &starts, wide);
            cpu.bus.ram.store_cap((sp + STACK + 8 * i) as usize, c.bits(), c.tag);
        }
    }
    for i in 16..24 {
        cpu.x[i] = Cap::int(r.pick(&[0, 1, !0, !0, 1 << 31, 1 << 31, i32::MAX as u32, 0x1234_5678]));
    }
    let start = code(r, None);
    cpu.bus.ram.store_cap(table as usize + 64, start.bits(), start.tag);
    // A handler restores those pointers and goes on after the instruction that trapped, or
    // from `start` if that was not on a page with code.
    let (link, data) = (31, 30);
    for (i, (scratch, epc, cause, ret)) in
        [(0x340, 0x341, 0x342, 0x3020_0073), (0x140, 0x141, 0x142, 0x1020_0073)].into_iter().enumerate()
    {
        let csr = |csr: u32, op: u32, rs1: u32, rd: u32| csr << 20 | rs1 << 15 | op << 12 | rd << 7 | 0x73;
        let ly = |rd: u32, off: u32| off << 20 | link << 15 | 1 << 12 | rd << 7 | 0x7b;
        let li = |rd: u32, v: u32| v << 20 | rd << 7 | 0x13;
        // BNE, over the instruction after it
        let other = |a: u32, b: u32| b << 20 | a << 15 | 1 << 12 | 8 << 7 | 0x63;
        let mut w = vec![csr(scratch, 2, 0, link)];
        w.extend((8..16).map(|rd| ly(rd, 8 * (rd - 8))));
        w.extend([ly(29, 64), csr(epc, 2, 0, link), 4 << 20 | link << 15 | 4 << 12 | link << 7 | 0x7b]);
        w.push(csr(cause, 2, 0, data));
        for cause in [1, 12, 32] {
            // YMV link, x29
            w.extend([li(28, cause), other(data, 28), 0b0000011 << 25 | 29 << 15 | link << 7 | 0x7b]);
        }
        w.extend([csr(epc, 1, link, 0), ret]);
        for (j, w) in w.into_iter().enumerate() {
            cpu.bus.ram.store(handlers as usize + 0x80 * i + 4 * j, 4, w);
        }
    }
    let c = &mut cpu.csr;
    (c.mtvec, c.stvec) = (code(r, Some(handlers)), code(r, Some(handlers + 0x80)));
    c.mscratch = Cap { addr: RAM_BASE + table, ..f.root() };
    c.sscratch = c.mscratch;
    c.ddc = f.root();
    c.menvcfg |= 1 << 9;
    c.senvcfg |= 1 << 9;
    c.mcountinhibit = 0;
    c.mstatus &= !(1 << 17);
    if r.pct(90) {
        c.mie = 0;
    }
    if cpu.prv == Priv::U {
        c.medeleg = 0;
    }
    // Code has to be on pages that it can run on.
    for i in 0..CODE_PAGES {
        let user = (cpu.prv == Priv::U) as u32;
        let v = ((RAM_BASE >> 12) + i) << 10 | 0xcf | user << 4;
        cpu.bus.ram.store(((PT_PAGE + 1) as usize) << 12 | (i as usize) << 2, 4, v);
    }
    cpu.pcc = code(r, None);
    cpu.sync();
}

/// Where `fill_loops` puts pointers above the stack pointer, and how many.
const STACK: u32 = 1024;
const POINTERS: u32 = 16;

/// A pointer to data that is mostly good, and if it is not to be `wide`, has bounds.
fn pointer(r: &mut Rng, f: &CapFmt, starts: &[u32], wide: bool) -> Cap {
    let data = RAM_BASE + (CODE_PAGES << 12);
    let mut c = f.root();
    c.addr = data + (r.below((PT_PAGE - CODE_PAGES) << 12) & !7);
    if r.pct(8) {
        // The end of a page.
        c.addr = (c.addr | 0xfff) - 7 - 8 * r.below(4);
    }
    if r.pct(4) {
        // To code that is likely to run.
        c.addr = (RAM_BASE + r.pick(starts) + r.below(96)) & !7;
    }
    match r.below(if wide { 10 } else { 6 }) {
        0..=3 => {
            c = f.set_bounds(c, (8 << r.below(9)) - r.pick(&[0, 0, 0, 2, 4, 5]), false);
            if r.pct(50) {
                // Not at the start, for what steps through it.
                let len = f.reaches(c).map_or(0, |b| b.1 as u32);
                c.addr += r.below(len) & !7;
            }
            if r.pct(20) {
                c = f.yaddrw(c, c.addr - 8 * r.below(33), false);
            }
        }
        // These all have the same metadata.
        4 | 5 => {
            c.addr = data + 0x800 * r.below(8) + 0x80;
            c = f.set_bounds(c, 0x300, false);
            c.addr += 8 * r.below(64);
        }
        _ => {}
    }
    match r.below(20) {
        0..=2 => c = f.ypermc(c, perm_mask(r)),
        3 | 4 => c = f.ypermc(c, perm::LM),
        5 => c = f.ypermc(c, perm::C),
        6 => c = Cap::int(r.below(20)),
        7 => c = c.sealed_entry(),
        _ => {}
    }
    c
}

/// Copies the first page of code to the others, with another number in the instruction at 0x100,
/// and turns on paging. This is for crates/jitcheck.
#[allow(dead_code)]
pub fn copy_pages(cpu: &mut Cpu<TestBus>) {
    let ram = &mut cpu.bus.ram;
    for page in 0..16 {
        let v = ((RAM_BASE >> 12) + page) << 10 | 0xcf;
        ram.store(((PT_PAGE + 1) as usize) << 12 | (page as usize) << 2, 4, v);
        for at in (0..0x1000).step_by(4).filter(|_| (1..CODE_PAGES).contains(&page)) {
            let w = ram.load(at, 4) + if at == 0x100 { page << 20 } else { 0 };
            ram.store((page as usize) << 12 | at, 4, w);
        }
    }
    ram.store((PT_PAGE as usize) << 12 | 0x200 << 2, 4, ((RAM_BASE >> 12) + PT_PAGE + 1) << 10 | 1);
    cpu.prv = Priv::S;
    cpu.csr.menvcfg |= 1 << 9;
    cpu.csr.satp = 1 << 31 | ((RAM_BASE >> 12) + PT_PAGE);
}

/// Has two pages of code from `first` on trade places, as far as the page table is concerned. This is for
/// crates/jitcheck.
#[allow(dead_code)]
pub fn remap(cpu: &mut Cpu<TestBus>, r: &mut Rng, first: u32) {
    let at = |i: u32| ((PT_PAGE + 1) << 12 | i << 2) as usize;
    let pages = [(); 2].map(|_| first + r.below(CODE_PAGES - first));
    let [i, j] = pages.map(at);
    let ram = &mut cpu.bus.ram;
    let (a, b) = (ram.load(i, 4), ram.load(j, 4));
    ram.store(i, 4, b);
    ram.store(j, 4, a);
    if r.pct(50) {
        cpu.flush_tlb();
    } else {
        pages.iter().for_each(|p| cpu.flush_tlb_page(RAM_BASE + (p << 12)));
    }
}

/// Writes a function of a few blocks to an offset in the code.
fn function(ram: &mut jarvis_core::Ram, r: &mut Rng, starts: &[u32], me: usize, end: u32) {
    let mut at = starts[me];
    let mut blocks = vec![at];
    // Many small blocks, or a few larger ones.
    let (blocks_left, items) = if r.pct(40) { (4 + r.below(16), 3) } else { (1 + r.below(6), 9) };
    let mut put = |at: &mut u32, w: u32, n: u32| {
        if *at + n <= end {
            for i in 0..n / 2 {
                ram.store((*at + 2 * i) as usize, 2, w >> (16 * i) & 0xffff);
            }
            *at += n;
        }
    };
    let jal = |rd: u32, by: u32| {
        (by >> 20 & 1) << 31 | (by >> 1 & 0x3ff) << 21 | (by >> 11 & 1) << 20 | (by >> 12 & 0xff) << 12 | rd << 7 | 0x6f
    };
    for _ in 0..blocks_left {
        for _ in 0..r.below(items) {
            match r.below(if items == 3 { 10 } else { 20 }) {
                // Another pointer.
                0..=2 if r.pct(70) => {
                    let (by, rd) = (STACK + 8 * r.below(POINTERS), 8 + r.below(8));
                    put(&mut at, by << 20 | 2 << 15 | 1 << 12 | rd << 7 | 0x7b, 4);
                }
                // Two accesses through one register, and something in between.
                0..=2 if r.pct(40) => {
                    let (p, q) = (8 + r.below(8), 8 + r.below(8));
                    let by = r.pick(&[8, 8, 264, 1024, 2040]);
                    let imm = |by: u32, rs1: u32, f3: u32, rd: u32, op: u32| (by & 0xfff) << 20 | rs1 << 15 | f3 << 12 | rd << 7 | op;
                    let change = match r.below(8) {
                        0..=2 => imm(STACK + 8 * r.below(POINTERS), 2, 1, p, 0x7b),
                        3 => imm(r.u32(), 0, 0, p, 0x13),
                        // There and back.
                        4 | 5 => imm(by, p, 4, p, 0x7b),
                        6 => 3 << 25 | q << 15 | p << 7 | 0x7b,
                        _ => imm(1, 5, 0, 5, 0x13),
                    };
                    let access = |r: &mut Rng, back: bool| {
                        let by = if back && r.pct(50) { by.wrapping_neg() } else { r.pick(&[0, 0, 4, 8, !2047]) };
                        let x = 5 + r.below(3);
                        match r.below(5) {
                            0 | 1 => imm(by, p, 2, x, 0x03),
                            2 => imm(by, p, 1, x, 0x7b),
                            f => (by >> 5 & 0x7f) << 25 | x << 20 | p << 15 | 2 << 12 | (by & 31) << 7 | if f == 3 { 0x23 } else { 0x7b },
                        }
                    };
                    for w in [access(r, false), change, access(r, true)] {
                        put(&mut at, w, 4);
                    }
                }
                // Steps through memory.
                0..=2 => {
                    let (rd, by) = (8 + r.below(8), r.pick(&[1u32, 4, 8, 16, !0, !7]) & 0xfff);
                    put(&mut at, by << 20 | rd << 15 | 4 << 12 | rd << 7 | 0x7b, 4);
                }
                // Several accesses near each other.
                3 | 4 => {
                    let (base, by, store) = (8 + r.below(8), r.below(64) * 8, r.pct(50));
                    for i in 0..2 + r.below(5) {
                        let (size, reg) = (r.pick(&[0, 1, 2, 2, 3, 3, 3]), 5 + r.below(3));
                        let by = by + if r.pct(95) { i * 8 } else { r.below(40) };
                        let (op, f3) = match size {
                            3 => (0x7b, if store { 2 } else { 1 }),
                            _ => (if store { 0x23 } else { 0x03 }, size),
                        };
                        let w = if store {
                            (by >> 5 & 0x7f) << 25 | reg << 20 | (by & 31) << 7
                        } else {
                            (by & 0xfff) << 20 | reg << 7
                        };
                        put(&mut at, w | base << 15 | f3 << 12 | op, 4);
                    }
                }
                5 => {
                    let to = if r.pct(6) { r.u32() & !1 } else { r.pick(starts).wrapping_sub(at) };
                    if r.pct(50) {
                        put(&mut at, jal(1, to), 4);
                    } else {
                        let ra = r.pick(&[1, 1, 1, 6]);
                        put(&mut at, (to.wrapping_add(0x800) & !0xfff) | ra << 7 | 0x17, 4);
                        put(&mut at, (to & 0xfff) << 20 | ra << 15 | ra << 7 | 0x67, 4);
                    }
                    // Something else may jump to where it returns.
                    blocks.push(at);
                }
                6 | 7 => {
                    let rr = |f7: u32, rs2: u32, rs1: u32, rd: u32| f7 << 25 | rs2 << 20 | rs1 << 15 | rd << 7 | 0x7b;
                    let (p, q) = (8 + r.below(8), 8 + r.below(8));
                    let by = 8 * r.below(4);
                    let list = match r.below(11) {
                        // A function's link, to memory and back, or that of another one.
                        0 | 1 => vec![1 << 20 | 2 << 15 | 2 << 12 | 0x7b],
                        2 => vec![2 << 15 | 1 << 12 | 1 << 7 | 0x7b],
                        // The same capability without its tag, and YEQ.
                        3 => vec![rr(0b1111010, 7, p, 5), rr(1, 5, p, 6), rr(0b0000110, 6, p, 7)],
                        // An integer that would be a good address.
                        4 => vec![
                            (RAM_BASE + ((CODE_PAGES + r.below(4)) << 12)) | 5 << 7 | 0x37,
                            by << 20 | 5 << 15 | 4 << 12 | p << 7 | 0x7b,
                            r.pick(&[p, q]) << 15 | 2 << 12 | 6 << 7 | 0x03,
                        ],
                        // Two capabilities, with something between them.
                        5 | 6 => vec![
                            by << 20 | p << 15 | 1 << 12 | 5 << 7 | 0x7b,
                            16 << 20 | q << 15 | 0x23,
                            8 * r.below(4) << 20 | p << 15 | 1 << 12 | 6 << 7 | 0x7b,
                        ],
                        // The length of the stack pointer, after an access through it.
                        7 => vec![by << 20 | 2 << 15 | 2 << 12 | 6 << 7 | 0x03, rr(0b1111010, 3, 2, 5)],
                        // An access where the bounds of a pointer that is a little below them
                        // would be if they were 1 KiB lower.
                        8 => {
                            let at = (8 * r.below(40)).wrapping_sub(1024) & 0xfff;
                            vec![at << 20 | p << 15 | 2 << 12 | 6 << 7 | 0x03]
                        }
                        // Division of integers that are special to it.
                        _ => {
                            let (a, b) = (16 + r.below(8), 16 + r.below(8));
                            vec![1 << 25 | b << 20 | a << 15 | (4 + r.below(4)) << 12 | 7 << 7 | 0x33]
                        }
                    };
                    for w in list {
                        put(&mut at, w, 4);
                    }
                }
                _ => loop {
                    let (w, n) = insn(r, Style::Tame);
                    // Jumps have their place below, and few things should change the state.
                    let jumps = n == 4 && matches!(w & 0x7f, 0x63 | 0x67 | 0x6f) || n == 2 && w >> 13 & 7 >= 4 && w & 3 != 0;
                    if !jumps && (w & 0x7f != 0x73 || r.pct(3)) {
                        put(&mut at, w, n);
                        break;
                    }
                },
            }
        }
        // To a block before this one, or a little ahead.
        let to = if r.pct(60) { r.pick(&blocks) } else { at + 4 + 4 * r.below(12) };
        let by = to.wrapping_sub(at);
        let (rs1, rs2) = (reg(r), reg(r));
        if r.pct(80) {
            let w = (by >> 12 & 1) << 31 | (by >> 5 & 0x3f) << 25 | rs2 << 20 | rs1 << 15
                | r.pick(&[0, 1, 4, 5, 6, 7]) << 12 | (by >> 1 & 15) << 8 | (by >> 11 & 1) << 7 | 0x63;
            put(&mut at, w, 4);
        } else if r.pct(50) {
            put(&mut at, jal(0, by), 4);
        }
        blocks.push(at);
    }
    // RET, short or long, or not quite.
    match r.below(20) {
        0..=12 => put(&mut at, 0x8082, 2),
        13..=18 => put(&mut at, 0x0000_8067, 4),
        _ => put(&mut at, r.below(16) << 20 | 0x0000_8067, 4),
    }
}
