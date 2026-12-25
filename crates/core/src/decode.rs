//! Decoding, and a cache of decoded instructions.
//!
//! An instruction decodes to an [`Op`] of 8 bytes, once per time that its page is
//! cached. The cache is invisible to programs: a store to a page with cached
//! instructions drops them before the next instruction, whether or not there is a
//! FENCE.I.

use crate::bus::Bus;

/// What to do. The common instructions have one each, with their operands in the
/// [`Op`]. The others keep the instruction word in `imm`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug)]
#[repr(u8)]
pub enum Kind {
    /// Not decoded yet.
    Blank,
    /// The instruction runs over the end of the page.
    Split,
    /// CSRs, traps and fences for the TLB. They see the hart's counters.
    System,
    Illegal,
    Nop,
    /// rd = imm
    Li,
    /// PC plus imm, a capability or an integer
    AuipcY,
    AuipcX,
    /// A jump without a link, and with one
    J,
    Jal,
    Jalr,
    Beq,
    Bne,
    Blt,
    Bge,
    Bltu,
    Bgeu,
    Lb,
    Lh,
    Lw,
    Lbu,
    Lhu,
    Ly,
    Sb,
    Sh,
    Sw,
    Sy,
    Addi,
    Slli,
    Slti,
    Sltiu,
    Xori,
    Srli,
    Srai,
    Ori,
    Andi,
    Add,
    Sub,
    Sll,
    Slt,
    Sltu,
    Xor,
    Srl,
    Sra,
    Or,
    And,
    /// M; the function is in imm
    MulDiv,
    /// Capability moves and address arithmetic
    YMv,
    YAddi,
    YAdd,
    Amo,
    AmoY,
    /// The rest of RVY
    Rvy,
}

#[derive(Clone, Copy, Debug)]
pub struct Op {
    pub kind: Kind,
    /// 32, a register that nobody reads, in place of x0, for the kinds that have
    /// their operands decoded.
    pub rd: u8,
    pub rs1: u8,
    /// The top bit says that the instruction is compressed.
    rs2: u8,
    pub imm: u32,
}

impl Op {
    pub const BLANK: Op = Op { kind: Kind::Blank, rd: 0, rs1: 0, rs2: 0, imm: 0 };
    pub const SPLIT: Op = Op { kind: Kind::Split, ..Op::BLANK };

    #[inline(always)]
    pub fn rs2(self) -> usize {
        (self.rs2 & 31) as usize
    }
    /// Length in bytes.
    #[inline(always)]
    pub fn len(self) -> u32 {
        4 - (self.rs2 as u32 >> 7 << 1)
    }
    pub fn compressed(self) -> Op {
        Op { rs2: self.rs2 | 0x80, ..self }
    }
}

fn imm_i(insn: u32) -> u32 {
    ((insn as i32) >> 20) as u32
}
fn imm_s(insn: u32) -> u32 {
    ((insn as i32) >> 25 << 5) as u32 | insn >> 7 & 0x1f
}
fn imm_b(insn: u32) -> u32 {
    ((insn as i32) >> 31 << 12) as u32
        | (insn >> 7 & 1) << 11
        | (insn >> 25 & 0x3f) << 5
        | (insn >> 8 & 0xf) << 1
}
fn imm_j(insn: u32) -> u32 {
    ((insn as i32) >> 31 << 20) as u32
        | insn & 0xf_f000
        | (insn >> 20 & 1) << 11
        | (insn >> 21 & 0x3ff) << 1
}

/// Decodes a 32-bit instruction. `int_mode` is integer pointer mode, and `cheri`
/// whether there are CHERI instructions here.
pub fn decode(insn: u32, int_mode: bool, cheri: bool) -> Op {
    use Kind::*;
    let rd = (insn >> 7 & 31) as u8;
    let rs1 = (insn >> 15 & 31) as u8;
    let rs2 = (insn >> 20 & 31) as u8;
    let f3 = insn >> 12 & 7;
    let f7 = insn >> 25;
    let illegal = Op { kind: Illegal, ..Op::BLANK };
    let whole = |kind| Op { kind, rd, rs1, rs2, imm: insn };
    let sink = if rd == 0 { 32 } else { rd };
    let op = |kind, imm| Op { kind, rd: sink, rs1, rs2, imm };
    // An instruction that only writes an integer to rd.
    let alu = |kind, imm| if rd == 0 { op(Nop, 0) } else { op(kind, imm) };
    // Memory instructions based on x0 are reserved in capability mode.
    let based = |o: Op| if rs1 == 0 && !int_mode { illegal } else { o };
    match insn & 0x7f {
        0x37 => alu(Li, insn & !0xfff),
        0x17 => alu(if int_mode { AuipcX } else { AuipcY }, insn & !0xfff),
        0x6f => op(if rd == 0 { J } else { Jal }, imm_j(insn)),
        0x67 if f3 == 0 => op(Jalr, imm_i(insn)),
        0x63 => match f3 {
            0 => op(Beq, imm_b(insn)),
            1 => op(Bne, imm_b(insn)),
            4 => op(Blt, imm_b(insn)),
            5 => op(Bge, imm_b(insn)),
            6 => op(Bltu, imm_b(insn)),
            7 => op(Bgeu, imm_b(insn)),
            _ => illegal,
        },
        0x03 => match f3 {
            0 => based(op(Lb, imm_i(insn))),
            1 => based(op(Lh, imm_i(insn))),
            2 => based(op(Lw, imm_i(insn))),
            4 => based(op(Lbu, imm_i(insn))),
            5 => based(op(Lhu, imm_i(insn))),
            _ => illegal,
        },
        0x23 => match f3 {
            0 => based(op(Sb, imm_s(insn))),
            1 => based(op(Sh, imm_s(insn))),
            2 => based(op(Sw, imm_s(insn))),
            _ => illegal,
        },
        0x13 => match f3 {
            0 if rs1 == 0 => alu(Li, imm_i(insn)),
            0 => alu(Addi, imm_i(insn)),
            1 if f7 == 0 => alu(Slli, rs2 as u32),
            2 => alu(Slti, imm_i(insn)),
            3 => alu(Sltiu, imm_i(insn)),
            4 => alu(Xori, imm_i(insn)),
            5 if f7 == 0 => alu(Srli, rs2 as u32),
            5 if f7 == 0x20 => alu(Srai, rs2 as u32),
            6 => alu(Ori, imm_i(insn)),
            7 => alu(Andi, imm_i(insn)),
            _ => illegal,
        },
        0x33 => match (f7, f3) {
            (0, 0) => alu(Add, 0),
            (0x20, 0) => alu(Sub, 0),
            (0, 1) => alu(Sll, 0),
            (0, 2) => alu(Slt, 0),
            (0, 3) => alu(Sltu, 0),
            (0, 4) => alu(Xor, 0),
            (0, 5) => alu(Srl, 0),
            (0x20, 5) => alu(Sra, 0),
            (0, 6) => alu(Or, 0),
            (0, 7) => alu(And, 0),
            (1, _) => alu(MulDiv, f3),
            _ => illegal,
        },
        // FENCE, FENCE.I. There is one hart, and it sees every store at once.
        0x0f if f3 <= 1 => op(Nop, 0),
        0x2f if f3 == 2 => based(whole(Amo)),
        // LR and SC of a byte or half: with bounds, they can't be made from LR.W.
        0x2f if f3 < 2 && matches!(insn >> 27, 2 | 3) => based(whole(Amo)),
        0x73 => whole(System),
        0x7b if cheri => match (f3, f7, rs2) {
            (1, ..) => based(op(Ly, imm_i(insn))),
            (2, ..) => based(op(Sy, imm_s(insn))),
            (3, ..) => based(whole(AmoY)),
            (4, ..) => op(YAddi, imm_i(insn)),
            (0, 3, 0) => op(YMv, 0),
            (0, 3, _) => op(YAdd, 0),
            (0, ..) | (5, ..) => whole(Rvy),
            _ => illegal,
        },
        _ => illegal,
    }
}

const PAGE_OPS: usize = 2048;
/// 16 KiB each, taken as code runs. A large program has a few thousand hot pages.
const SLOTS: usize = 4096;
/// All pages that RAM can have, at 0x8000_0000.
const PAGES: usize = 1 << 19;

/// Decoded instructions, by physical page and the pointer mode that they were
/// decoded for.
pub(crate) struct CodeCache {
    /// The slot of each page, counted from 1, or 0.
    slots: Box<[u16]>,
    /// Which page and mode a slot has, or 0.
    keys: Vec<u32>,
    ops: Vec<Op>,
    /// The slot to take over next, once there are SLOTS.
    next: usize,
}

impl CodeCache {
    pub fn new() -> Self {
        CodeCache { slots: vec![0; PAGES].into(), keys: vec![], ops: vec![], next: 0 }
    }
    fn page(pa: u32) -> usize {
        (pa >> 12) as usize % PAGES
    }
    pub fn flush(&mut self) {
        self.slots.fill(0);
        self.keys.fill(0);
    }
    /// Forgets the instructions of the page at a physical address.
    pub fn forget(&mut self, page: u32) {
        let s = std::mem::take(&mut self.slots[Self::page(page)]);
        if s != 0 {
            self.keys[s as usize - 1] = 0;
        }
    }
    /// The slot of the page at `pa`. `mode` is less than 4. The page has to be RAM.
    #[inline(always)]
    pub fn slot<B: Bus>(&mut self, pa: u32, mode: u32, bus: &mut B) -> usize {
        let key = pa & !0xfff | mode << 1 | 1;
        // Two modes of a page are never wanted at the same time.
        let s = self.slots[Self::page(pa)] as usize;
        if s != 0 && self.keys[s - 1] == key {
            return (s - 1) * PAGE_OPS;
        }
        self.claim(key, bus) * PAGE_OPS
    }
    #[cold]
    fn claim<B: Bus>(&mut self, key: u32, bus: &mut B) -> usize {
        let slot = match self.slots[Self::page(key)] as usize {
            0 if self.keys.len() < SLOTS => {
                // The whole reservation at once: no copying, and it costs nothing
                // until it is used.
                self.ops.reserve_exact(SLOTS * PAGE_OPS - self.ops.len());
                self.ops.resize(self.ops.len() + PAGE_OPS, Op::BLANK);
                self.keys.push(0);
                self.keys.len() - 1
            }
            0 => {
                let s = self.next;
                self.next = (s + 1) % SLOTS;
                if self.keys[s] != 0 {
                    self.slots[Self::page(self.keys[s])] = 0;
                }
                s
            }
            s => s - 1,
        };
        self.slots[Self::page(key)] = slot as u16 + 1;
        self.keys[slot] = key;
        self.ops[slot * PAGE_OPS..][..PAGE_OPS].fill(Op::BLANK);
        bus.watch_code(key & !0xfff);
        slot
    }
    #[inline(always)]
    pub fn get(&self, at: usize) -> Op {
        self.ops[at]
    }
    pub fn set(&mut self, at: usize, op: Op) {
        self.ops[at] = op;
    }
}
