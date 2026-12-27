//! Decoding, and a cache of decoded instructions.
//!
//! An instruction decodes to an [`Op`] of 8 bytes, and those that run one after the other
//! are kept together, as a [`Block`]. The cache is invisible to programs: a store to a page
//! with cached instructions drops them before the next instruction, whether or not there is
//! a FENCE.I.

use crate::bus::Ram;
use crate::jit::{Ahead, Units};
use crate::profile::{hash, Profile, Recorder, Warm};
use std::collections::{BTreeMap, BTreeSet};

/// What to do. The common instructions have one each, with their operands in the
/// [`Op`]. The others keep the instruction word in `imm`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug)]
#[repr(u8)]
pub enum Kind {
    /// CSRs, traps and fences for the TLB. They see the hart's counters, so they are not
    /// in blocks.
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

/// All of them, in order.
const KINDS: [Kind; 51] = {
    use Kind::*;
    [
        System, Illegal, Nop, Li, AuipcY, AuipcX, J, Jal, Jalr, Beq, Bne, Blt, Bge,
        Bltu, Bgeu, Lb, Lh, Lw, Lbu, Lhu, Ly, Sb, Sh, Sw, Sy, Addi, Slli, Slti, Sltiu,
        Xori, Srli, Srai, Ori, Andi, Add, Sub, Sll, Slt, Sltu, Xor, Srl, Sra, Or, And,
        MulDiv, YMv, YAddi, YAdd, Amo, AmoY, Rvy,
    ]
};

#[derive(Clone, Copy, Debug)]
pub struct Op {
    pub kind: Kind,
    /// 32, a register that nobody reads, in place of x0, for the kinds that have
    /// their operands decoded.
    rd: u8,
    rs1: u8,
    /// The top bit says that the instruction is compressed.
    rs2: u8,
    pub imm: u32,
}

impl Op {
    const ILLEGAL: Op = Op { kind: Kind::Illegal, rd: 0, rs1: 0, rs2: 0, imm: 0 };

    #[inline(always)]
    pub fn rd(self) -> usize {
        (self.rd & 63) as usize
    }
    #[inline(always)]
    pub fn rs1(self) -> usize {
        (self.rs1 & 31) as usize
    }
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
    /// In one number, for compiled code.
    pub fn pack(self) -> u64 {
        let [kind, a, b, c] = [self.kind as u8, self.rd, self.rs1, self.rs2];
        u32::from_le_bytes([kind, a, b, c]) as u64 | (self.imm as u64) << 32
    }
    pub fn unpack(v: u64) -> Op {
        let [kind, rd, rs1, rs2] = (v as u32).to_le_bytes();
        let kind = KINDS.get(kind as usize).copied().unwrap_or(Kind::Illegal);
        Op { kind, rd, rs1, rs2, imm: (v >> 32) as u32 }
    }
    /// Whether it may jump or not.
    pub fn branches(self) -> bool {
        use Kind::*;
        matches!(self.kind, Beq | Bne | Blt | Bge | Bltu | Bgeu)
    }
    /// Whether a block ends here.
    pub fn ends(self) -> bool {
        use Kind::*;
        matches!(self.kind, J | Jal | Jalr | Beq | Bne | Blt | Bge | Bltu | Bgeu | Illegal)
    }
    /// The same instruction, `by` bytes into a block: it takes the pc to be where the block
    /// starts.
    pub fn within(self, by: u32) -> Op {
        use Kind::*;
        match self.kind {
            AuipcX | AuipcY | J | Jal | Beq | Bne | Blt | Bge | Bltu | Bgeu => {
                Op { imm: self.imm.wrapping_add(by), ..self }
            }
            _ => self,
        }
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
    let illegal = Op::ILLEGAL;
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

/// Halfwords in a page: where a block can start.
const HEADS: usize = 2048;
/// Pages with decoded instructions, 8 KiB each. A compiler run goes through more than 5,000.
const SLOTS: usize = 1 << 13;
/// The mode of the only code that gets compiled: capability mode.
const PLAIN: u32 = 1;
/// All pages that RAM can have, at 0x8000_0000.
const PAGES: usize = 1 << 19;
/// When there are more instructions than this in blocks, all are forgotten. 32 MiB.
const MAX_OPS: usize = 1 << 22;
/// A block has no more instructions than this.
pub(crate) const MAX_BLOCK: usize = 64;
pub(crate) const JUMPS: usize = 1 << 15;
/// Code of the profile is compiled after so many times fewer steps than other code, and its
/// functions after they have been called once for so many of the steps that others take.
const SOONER: u32 = 20;
const CALLS: u32 = 5000;

/// How many places it notes that one jump went to.
const MOST_TARGETS: usize = 256;

/// How much of `cold` has to be gone for a block to be warm.
fn warm_after(cold: u32) -> u32 {
    (cold / 16).max(1)
}

/// Instructions that run one after the other: only the last can be a jump. All are on one
/// page.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Block {
    /// Where its instructions are in `ops`.
    pub at: u32,
    /// How many, and their length in bytes. A block without any stands for an
    /// instruction that has to be looked at on its own.
    pub n: u16,
    pub len: u16,
    /// The blocks that come after it on the same page: where it falls through to, and
    /// where its jump goes. 0 if there is none, or not yet.
    pub link: [u32; 2],
    /// Whether it ends in a jump to an address in a register.
    pub indirect: bool,
    /// Whether something has called it.
    pub called: bool,
    /// Whether it ends in a jump to a register that is neither a call nor a return.
    pub switch: bool,
    /// The slot of its page.
    pub slot: u16,
    /// How often it still has to run before it gets compiled.
    pub cold: u32,
    pub code: Compiled,
}

/// How to enter compiled code at a block.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct Compiled {
    /// The number of the function, or 0 if there is none.
    pub func: u32,
    /// Which of its ways in to take.
    pub entry: u32,
    /// How far it is from the start of the page that the function starts on.
    pub by: u32,
    /// How many steps there must be left.
    pub steps: u32,
}

/// Where a jump went, and the block there.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Jump {
    pub pc: u32,
    /// The metadata of PCC, which with `pc` says what its bounds are.
    pub meta: u32,
    /// See [`CodeCache::jump`].
    pub key: u32,
    pub block: u32,
    /// What the block has.
    pub code: Compiled,
}
const NO_JUMP: Jump =
    Jump { pc: 1, meta: 0, key: 0, block: 0, code: Compiled { func: 0, entry: 0, by: 0, steps: 0 } };

/// Decoded instructions, by physical page and the pointer mode that they were decoded for.
///
/// The number of a block is good until one of `forget`, `flush` and `add` is called, and
/// then only if [`CodeCache::age`] is still the same.
pub(crate) struct CodeCache {
    /// The slot of each page, counted from 1, or 0.
    slots: Box<[u16]>,
    /// Which page and mode a slot has, or 0.
    keys: Vec<u32>,
    /// How often each slot has been taken.
    turns: Vec<u32>,
    /// Which page of the profile it is, if any.
    known: Vec<Option<u32>>,
    /// The hash of what is on it, and which page that is of those with functions compiled
    /// ahead.
    found: Vec<(u64, Option<u32>)>,
    /// The block that starts at each halfword of the pages in the slots, or 0.
    heads: Vec<u32>,
    /// The first one is not used.
    pub blocks: Vec<Block>,
    pub ops: Vec<Op>,
    /// Slots whose page has been forgotten.
    free: Vec<usize>,
    /// The slot to take over next, once there are SLOTS.
    next: usize,
    jumps: Box<[Jump; JUMPS]>,
    /// Goes up when a block or a translation that `jumps` may rest on is forgotten.
    pub age: u32,
    /// Pages of code whose translation something rests on since the last change of `age`: the
    /// bits of their numbers, so there may be others.
    seen: [u64; 64],
    /// How many steps a block takes before it is compiled. 0 is never.
    after: u32,
    profile: Profile,
    pub units: Units,
    /// Those are here for good, whatever is forgotten.
    pub ahead: Ahead,
    /// Where jumps to a register went, by slot and place on the page, while they were cold.
    went: BTreeMap<(usize, u32), Vec<i32>>,
    pub recorder: Option<Box<Recorder>>,
}

impl CodeCache {
    pub fn new() -> Self {
        let mut c = CodeCache {
            slots: vec![0; PAGES].into(),
            keys: vec![],
            turns: vec![],
            known: vec![],
            found: vec![],
            heads: vec![],
            blocks: vec![],
            ops: vec![],
            free: vec![],
            next: 0,
            jumps: vec![NO_JUMP; JUMPS].try_into().ok().unwrap(),
            age: 0,
            seen: [0; 64],
            after: 0,
            profile: Profile::default(),
            units: Units::default(),
            ahead: Ahead::default(),
            went: BTreeMap::new(),
            recorder: None,
        };
        c.flush();
        c
    }
    fn page(pa: u32) -> usize {
        (pa >> 12) as usize % PAGES
    }
    pub fn flush(&mut self) {
        self.slots.fill(0);
        self.keys.clear();
        self.turns.clear();
        self.known.clear();
        self.found.clear();
        self.heads.clear();
        self.ops.clear();
        self.blocks.clear();
        self.blocks.push(Block::default());
        self.units.flush();
        self.went.clear();
        self.free.clear();
        self.next = 0;
        if let Some(r) = &mut self.recorder {
            r.flush();
        }
        self.forget_jumps();
    }
    /// To be called when the page tables may have changed.
    pub fn forget_jumps(&mut self) {
        self.seen = [0; 64];
        // Leaves room for the low bits of a key.
        self.age = (self.age + 1) & 0x3ff_ffff;
        if self.age == 0 {
            self.jumps.fill(NO_JUMP);
            self.units.forget_stamps();
        }
    }
    /// Notes that something rests on the translation of a page with code.
    #[inline(always)]
    pub fn see(&mut self, va: u32) {
        self.seen[(va >> 18) as usize % 64] |= 1 << (va >> 12 & 63);
    }
    /// The same for the page table entry of one address.
    pub fn forget_page(&mut self, va: u32) {
        if self.seen[(va >> 18) as usize % 64] >> (va >> 12 & 63) & 1 != 0 {
            self.forget_jumps();
        }
    }
    /// Forgets the instructions of the page at a physical address.
    pub fn forget(&mut self, page: u32) {
        let s = std::mem::take(&mut self.slots[Self::page(page)]);
        if s != 0 {
            self.keys[s as usize - 1] = 0;
            self.turns[s as usize - 1] += 1;
            self.free.push(s as usize - 1);
            self.went.retain(|k, _| k.0 != s as usize - 1);
            self.forget_jumps();
        }
    }
    /// The slot of the page at `pa`, and whether the page has just been given it. `mode`
    /// is less than 4. The page has to be RAM, and `bytes` is what is there.
    pub fn slot(&mut self, pa: u32, mode: u32, bytes: &[u8]) -> (usize, bool) {
        let key = pa & !0xfff | mode << 1 | 1;
        // Two modes of a page are never wanted at the same time.
        let s = self.slots[Self::page(pa)] as usize;
        if s != 0 && self.keys[s - 1] == key {
            return (s - 1, false);
        }
        let slot = if s != 0 {
            self.forget_jumps();
            s - 1
        } else if let Some(s) = self.free.pop() {
            s
        } else if self.keys.len() < SLOTS {
            self.keys.push(0);
            self.turns.push(0);
            self.known.push(None);
            self.found.push((0, None));
            self.heads.resize(self.keys.len() * HEADS, 0);
            self.keys.len() - 1
        } else {
            let s = self.next;
            self.next = (s + 1) % SLOTS;
            if self.keys[s] != 0 {
                self.slots[Self::page(self.keys[s])] = 0;
                self.forget_jumps();
            }
            s
        };
        self.slots[Self::page(pa)] = slot as u16 + 1;
        self.keys[slot] = key;
        self.turns[slot] += 1;
        self.heads[slot * HEADS..][..HEADS].fill(0);
        (self.known[slot], self.found[slot]) = (None, (0, None));
        if !self.profile.is_empty() {
            let h = hash(bytes);
            self.known[slot] = self.profile.find_hash(h);
            self.found[slot] = (h, if mode == PLAIN { self.ahead.find(h, bytes) } else { None });
        }
        if let Some(r) = &mut self.recorder {
            r.page(slot, bytes);
        }
        (slot, true)
    }
    /// The slot of a page if it has one for this mode.
    pub fn find_slot(&self, pa: u32, mode: u32) -> Option<usize> {
        let s = (self.slots[Self::page(pa)] as usize).checked_sub(1)?;
        (self.keys[s] == pa & !0xfff | mode << 1 | 1).then_some(s)
    }
    /// Whether the page in it was decoded in integer pointer mode, and with CHERI instructions.
    pub fn mode(&self, slot: usize) -> (bool, bool) {
        (self.keys[slot] & 4 != 0, self.keys[slot] & 2 != 0)
    }
    /// This changes when the slot gets another page, or the page other bytes.
    pub fn turn(&self, slot: usize) -> u32 {
        self.turns[slot]
    }
    /// The block that starts at `pc` on the page in a slot, or 0.
    pub fn head(&self, slot: usize, pc: u32) -> u32 {
        self.heads[slot * HEADS + ((pc & 0xfff) >> 1) as usize]
    }
    /// The last block at or before an address, on the page in a slot, that something has called.
    pub fn function_before(&self, slot: usize, pc: u32) -> Option<u32> {
        (0..=pc & 0xffe).rev().step_by(2).find(|&at| self.blocks[self.head(slot, at) as usize].called)
    }
    /// Has blocks ask to be compiled after they took some number of steps, or never if that is
    /// 0. A profile may know better.
    pub fn compile_after(&mut self, steps: u32, profile: Profile) {
        self.after = steps;
        self.profile = profile;
        self.ahead = Ahead::default();
        self.flush();
    }
    pub fn profile(&self) -> &Profile {
        &self.profile
    }
    /// Which page it is, of those with functions compiled ahead, that is in a slot.
    pub fn on(&self, slot: usize) -> Option<u32> {
        self.found[slot].1
    }
    /// Looks the pages in the slots up again, after there are more functions compiled ahead,
    /// with code from the pages `new`.
    pub fn look_again(&mut self, ram: &Ram, new: &BTreeSet<u32>) {
        for slot in 0..self.keys.len() {
            let (key, (hash, on)) = (self.keys[slot], self.found[slot]);
            if key & 0xfff != PLAIN << 1 | 1 {
                continue;
            }
            let page = ram.offset(key & !0xfff, 0x1000).map(|at| &ram.bytes[at..][..0x1000]);
            let Some(p) = on.or_else(|| self.ahead.find(hash, page?)).filter(|p| new.contains(p)) else { continue };
            self.found[slot].1 = Some(p);
            for place in 0..HEADS {
                let (id, pc) = (self.heads[slot * HEADS + place], place as u32 * 2);
                if id == 0 || self.blocks[id as usize].code.func != 0 {
                    continue;
                }
                match self.ahead.entry(p, pc) {
                    (Some(code), _) => self.compiled(id, code),
                    (None, true) => self.is_in_function(slot, pc),
                    _ => {}
                }
            }
        }
        self.renew_jumps();
    }
    /// What a new block of `n` instructions has as `cold`.
    fn cold(&self, n: usize) -> u32 {
        if self.after == 0 { 0 } else { (self.after / n.max(1) as u32).max(1) }
    }
    /// What the profile says about the block at an address on the page in a slot.
    pub fn profiled(&self, slot: usize, pc: u32) -> Option<Warm> {
        self.profile.block(self.known[slot]?, pc)
    }
    /// Where the jump there goes, relative to that: what the profile says, or else where it has
    /// gone.
    pub fn jumps_from(&self, slot: usize, pc: u32) -> &[i32] {
        let known = self.known[slot].map_or(&[][..], |k| self.profile.jump(k, pc));
        if known.is_empty() {
            return self.went.get(&(slot, pc & 0xfff)).map_or(&[], |w| &w[..]);
        }
        known
    }
    /// Notes where a jump to a register went.
    pub fn went(&mut self, block: u32, pc: u32, to: u32) {
        let slot = self.blocks[block as usize].slot as usize;
        let list = self.went.entry((slot, pc & 0xfff)).or_default();
        let by = to.wrapping_sub(pc) as i32;
        if let Err(i) = list.binary_search(&by) {
            if list.len() < MOST_TARGETS {
                list.insert(i, by);
            }
        }
    }
    /// Whether the block that starts there has run often enough to be compiled along with
    /// one that is to be.
    pub fn is_warm(&self, slot: usize, pc: u32) -> bool {
        let head = self.head(slot, pc);
        let b = &self.blocks[head as usize];
        let cold = self.cold(b.n as usize);
        head != 0 && (b.code.func != 0 || cold.wrapping_sub(b.cold) >= warm_after(cold))
    }
    /// Whether to `flush` before the next `add`.
    pub fn full(&self) -> bool {
        self.ops.len() > MAX_OPS
    }
    /// Adds the block that starts at `pc` on the page in a slot, with the instructions
    /// that were pushed to `ops` since `at`.
    pub fn add(&mut self, slot: usize, pc: u32, at: usize, len: u32) -> u32 {
        let n = self.ops.len() - at;
        let indirect = n > 0 && self.ops[at + n - 1].kind == Kind::Jalr;
        let (code, inside) = self.on(slot).map_or((None, false), |p| self.ahead.entry(p, pc));
        let cold = match self.profiled(slot, pc) {
            _ if self.after == 0 => 0,
            _ if inside => self.cold(n),
            Some(Warm { hot: true, function: true }) => self.after / CALLS + 1,
            Some(Warm { hot: true, .. }) => (self.cold(n) / SOONER).max(1),
            _ => self.cold(n),
        };
        let switches = |op: &Op| op.rd() % 32 == 0 && !matches!(op.rs1(), 0 | 1 | 5);
        let b = Block {
            at: at as u32,
            n: n as u16,
            len: len as u16,
            indirect,
            switch: self.after != 0 && indirect && switches(&self.ops[at + n - 1]),
            slot: slot as u16,
            cold,
            code: code.unwrap_or_default(),
            ..Block::default()
        };
        self.blocks.push(b);
        let id = self.blocks.len() as u32 - 1;
        self.heads[slot * HEADS + ((pc & 0xfff) >> 1) as usize] = id;
        if let Some(r) = &mut self.recorder {
            r.block(slot, pc, n);
        }
        id
    }
    /// The block at `pc`, if a jump has been there lately. `key` is the present
    /// [`CodeCache::age`], and below it everything but `pc` and `meta` that decides what is
    /// fetched from there.
    #[inline(always)]
    pub fn jump(&self, pc: u32, meta: u32, key: u32) -> Option<&Jump> {
        let j = &self.jumps[(pc >> 1) as usize % JUMPS];
        (j.pc == pc && j.meta == meta && j.key == key).then_some(j)
    }
    pub fn jumped(&mut self, pc: u32, meta: u32, key: u32, block: u32) {
        self.see(pc);
        let code = self.blocks[block as usize].code;
        self.jumps[(pc >> 1) as usize % JUMPS] = Jump { pc, meta, key, block, code };
    }
    /// Gives a block compiled code, or with the default, takes it away. This is to be followed
    /// by `renew_jumps`.
    pub fn compiled(&mut self, block: u32, code: Compiled) {
        let cold = self.cold(self.blocks[block as usize].n as usize);
        let b = &mut self.blocks[block as usize];
        (b.code, b.cold) = (code, cold);
    }
    /// The block that starts there is part of a compiled function, so there is no hurry to
    /// compile it. It stays warm.
    pub fn is_in_function(&mut self, slot: usize, pc: u32) {
        let id = self.head(slot, pc) as usize;
        let cold = self.cold(self.blocks[id].n as usize);
        if self.blocks[id].code.func == 0 {
            self.blocks[id].cold = (cold - warm_after(cold).min(cold)).max(1);
        }
    }
    /// Takes a function away that was compiled ahead, after `n` others.
    pub fn leave_ahead(&mut self, n: usize, func: u32) {
        self.ahead.leave(n, func);
        for id in 0..self.blocks.len() {
            if self.blocks[id].code.func == func {
                self.compiled(id as u32, Compiled::default());
            }
        }
        self.renew_jumps();
    }
    pub fn renew_jumps(&mut self) {
        for j in self.jumps.iter_mut().filter(|j| (j.block as usize) < self.blocks.len()) {
            j.code = self.blocks[j.block as usize].code;
        }
    }
    /// Where `jumps` is.
    pub fn jumps_at(&self) -> *const Jump {
        self.jumps.as_ptr()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_in_order() {
        for (i, k) in KINDS.into_iter().enumerate() {
            assert_eq!(k as usize, i);
        }
        assert_eq!(*KINDS.last().unwrap(), Kind::Rvy);
        let op = decode(0xfe05_0ee3, false, true).compressed();
        assert_eq!(format!("{:?}", Op::unpack(op.pack())), format!("{op:?}"));
    }
}
