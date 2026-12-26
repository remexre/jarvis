//! Compiles hot code to WebAssembly.
//!
//! What gets compiled is a region: the block that turned out to be hot and those that its
//! branches, jumps and calls lead to, on up to eight pages, as far as they have run too. It
//! becomes one function, with the guest's registers in locals. It loads those that it needs.
//! If the region has a loop, it stores what it changed on every way out, and otherwise at
//! once.
//!
//! The function does nothing of its own that is not the plain case: an access that the
//! interpreter would call quick, arithmetic, jumps inside PCC. For everything else it calls
//! the interpreter for that one instruction ([`Cpu::one`]), or leaves with pc at it. So
//! traps, devices, page table walks and odd capabilities exist once, in exec.rs.
//!
//! It counts steps as the interpreter does, and leaves before a block that there are not
//! enough left for.
//!
//! Three things about a register `r` are kept apart from its value. `b[r]`, `l[r]` and
//! `p[r]` are the base, length and permissions that its capability has, and `l[r]` is 0 if
//! nobody has worked them out, or it is not a capability that can be used.

use crate::bus::Bus;
use crate::cap::{self, perm, Cap, CapFmt, Reach, AP_SHIFT, META_CT};
use crate::cpu::Cpu;
use crate::decode::{decode, CodeCache, Kind, Op};
use crate::mmu::Acc;
use crate::wasm::{module, Code, Mem, Type, I, I32, I64};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::mem::{offset_of, size_of};

/// How the host runs compiled code. crates/wasm has a way.
pub trait Host {
    /// Whether there may be any.
    const COMPILES: bool = true;
    /// Calls the function with a number, from 1 on, and gives it how many steps are left. It
    /// returns how many are left then, and above that, in bit 32 on, one of the `LEFT_*`.
    fn enter(func: u32, steps: u32) -> u64;
    /// Instantiates a module and gives its function the number. If this returns false,
    /// nothing gets compiled any more. The module imports the memory that all this is in as
    /// `e.m`, [`Cpu::one`] as `e.0`, which is `(cpu, op) -> i32`, and [`Cpu::reach_of`] as
    /// `e.1`, `(cpu, address, metadata) -> i64`. It exports the function as `f`.
    fn load(module: &[u8], func: u32) -> bool;
}
/// Leaves everything to the interpreter.
pub struct Interpreter;
impl Host for Interpreter {
    const COMPILES: bool = false;
    fn enter(_: u32, _: u32) -> u64 {
        unreachable!()
    }
    fn load(_: &[u8], _: u32) -> bool {
        false
    }
}

/// The function is done, and pc is where to go on.
pub const LEFT: u64 = 0;
/// pc is at an instruction that the interpreter has to do.
pub const LEFT_BEFORE: u64 = 1;
/// The instruction at pc was the last one, and has to be settled. `next_pc` is set.
pub const LEFT_WITHIN: u64 = 2;

/// Where things are in the host's memory.
#[derive(Clone, Copy)]
struct Map {
    cpu: u32,
    x: u32,
    reach: u32,
    pcc: u32,
    pcc_reach: u32,
    ap: u32,
    next_pc: u32,
    tlb_key: u32,
    tlb_load: u32,
    tlb_store: u32,
    ram: u32,
    tags: u32,
}

const ONE: u32 = 0;
const REACH_OF: u32 = 1;

impl<B: Bus> Cpu<B> {
    fn map(&self) -> Map {
        let cpu = self as *const Self as usize as u32;
        let (tlb_load, tlb_store) = self.tlb.tables();
        let ram = self.bus.ram();
        Map {
            cpu,
            x: cpu + offset_of!(Self, x) as u32,
            reach: cpu + offset_of!(Self, reach) as u32,
            pcc: cpu + offset_of!(Self, pcc) as u32,
            pcc_reach: cpu + offset_of!(Self, pcc_reach) as u32,
            ap: cpu + (offset_of!(Self, fmt) + CapFmt::AP) as u32,
            next_pc: cpu + offset_of!(Self, next_pc) as u32,
            tlb_key: cpu + (offset_of!(Self, tlb) + crate::mmu::Tlb::DATA_KEY) as u32,
            tlb_load,
            tlb_store,
            ram: ram.bytes.as_ptr() as usize as u32,
            tags: ram.tags.as_ptr() as usize as u32,
        }
    }

    /// From now on, `run_on` has a block compiled after it took some number of steps. There
    /// is room for some number of functions. The hart must stay where it is in memory, and so
    /// must its RAM.
    pub fn compile_after(&mut self, steps: u32, funcs: u32) {
        // There are more of these checks, or they work differently, than compiled code does.
        let known = !self.cfg.pte_caps && !self.cfg.ext.levels && self.cfg.tlb;
        self.code().compile_after(if known && funcs > 0 { steps } else { 0 }, funcs);
    }

    /// Compiles the block at pc.
    #[cold]
    pub(crate) fn compile<H: Host>(&mut self) {
        let (pc, entry) = (self.pcc.addr, self.pcc.addr & 0xfff);
        // Pages with code that has run, by how far they are from this one: the slot, and
        // where they are in RAM.
        let mut pages: BTreeMap<u32, Option<(usize, usize)>> = BTreeMap::new();
        // Which pages there are has to be known before anything borrows them.
        let mut todo = vec![0];
        let mut region = None;
        while let Some(by) = todo.pop() {
            let page = self.code_page((pc & !0xfff).wrapping_add(by));
            pages.insert(by, page);
            if by == 0 && page.is_none() {
                return;
            }
            let new = RefCell::new(BTreeSet::new());
            let page = |off: u32| {
                let page = pages.get(&(off & !0xfff));
                if page.is_none() && pages.len() < MAX_PAGES {
                    new.borrow_mut().insert(off & !0xfff);
                }
                page.copied().flatten()
            };
            let ram = self.bus.ram();
            let op = |off: u32| {
                let at = page(off)?.1 + (off & 0xfff) as usize;
                let lo = ram.load(at, 2);
                if lo & 3 != 3 {
                    return Some(self.decode16(lo));
                }
                // One that is on two pages is left to the interpreter.
                (off & 0xfff != 0xffe).then(|| decode(ram.load(at + 2, 2) << 16 | lo, false, self.cheri_on))
            };
            let warm = |off| page(off).is_some_and(|(slot, _)| self.code_ref().is_warm(slot, off));
            region = Region::new(entry, op, warm);
            if todo.is_empty() {
                todo.extend(new.into_inner().into_iter().take(MAX_PAGES - pages.len()));
            }
        }
        let Some(mut region) = region else { return };
        for (by, page) in pages {
            if let Some((slot, _)) = page.filter(|_| region.bbs.iter().any(|b| b.start & !0xfff == by)) {
                region.pages.push((by, slot));
            }
        }
        let block = self.code().head(region.pages[0].1, entry);
        let mut w = Writer::new(&region, self.map());
        w.write();
        let imports: [Type; 2] = [(&[I32, I64], &[I32]), (&[I32, I32, I32], &[I64])];
        let module = module(&imports, (&[I32], &[I64]), &w.locals, &w.c.out);
        let n = self.code().next_func();
        if H::load(&module, n) {
            region.pages.retain(|p| p.0 != 0);
            self.code().compiled(block, n, region.steps[0], &region.pages);
        } else {
            self.code().compile_after(0, 0);
        }
    }

    /// The slot of a page with decoded code and where it is in RAM, if the hart can run on
    /// from here to there.
    fn code_page(&mut self, va: u32) -> Option<(usize, usize)> {
        if !cap::in_bounds(self.pcc_bounds, va, 0x1000) {
            return None;
        }
        let pa = self.translate(va, Acc::Fetch).ok()?;
        let at = self.bus.ram().offset(pa, 0x1000)?;
        let mode = self.cheri_on as u32;
        Some((self.code_ref().find_slot(pa, mode)?, at))
    }
    /// Whether the function of a block is good where the hart is. If it is not, the block
    /// loses it. If it has code from other pages, they have to be the same ones here.
    #[inline(always)]
    pub(crate) fn may_enter(&mut self, code: &mut CodeCache, id: u32, key: u32, left: u32) -> bool {
        code.jump_func(self.pcc.addr, self.pcc.meta, key, left).is_some() || self.check_pages(code, id, key)
    }
    #[inline(never)]
    fn check_pages(&mut self, code: &mut CodeCache, id: u32, key: u32) -> bool {
        let pc = self.pcc.addr;
        let mode = self.cheri_on as u32;
        for i in 0.. {
            let Some(p) = code.func_page(id, i) else { break };
            let va = (pc & !0xfff).wrapping_add(p.by);
            let same = cap::in_bounds(self.pcc_bounds, va, 0x1000)
                && self.translate(va, Acc::Fetch).is_ok_and(|pa| code.find_slot(pa, mode) == Some(p.slot))
                && code.is_same(p);
            if !same {
                code.drop_func(id);
                return false;
            }
        }
        code.jumped_to_func(pc, self.pcc.meta, key, id);
        true
    }

    /// Does one instruction for compiled code. The registers that it reads are in `x`, and
    /// what it writes will be. Returns what `exec` does.
    pub fn one(&mut self, op: u64) -> bool {
        self.exec_one(&Op::unpack(op))
    }

    /// [`CapFmt::reach_packed`]
    #[inline(always)]
    pub fn reach_of(&self, addr: u32, meta: u32) -> u64 {
        self.fmt.reach_packed(addr, meta)
    }
}

/// Where a block goes on.
#[derive(Clone, Copy, Debug)]
enum To {
    /// Another block of the region.
    In(usize),
    /// Out, to an address relative to the page.
    Out(u32),
}

#[derive(Debug)]
enum Last {
    Go(To),
    /// The last instruction is a branch: taken, and not.
    Branch(To, To),
    /// It is a jump to a register, and nobody knows where.
    Jalr,
    /// The same, but where the function was called from is a block of the region.
    Return(usize),
}

#[derive(Debug)]
struct Bb {
    start: u32,
    /// With their offsets in the page.
    ops: Vec<(Op, u32)>,
    last: Last,
}

impl Bb {
    fn succs(&self) -> impl Iterator<Item = usize> {
        let (a, b) = match self.last {
            Last::Go(a) => (Some(a), None),
            Last::Return(a) => (Some(To::In(a)), None),
            Last::Branch(a, b) => (Some(a), Some(b)),
            Last::Jalr => (None, None),
        };
        [a, b].into_iter().flatten().filter_map(|t| match t {
            To::In(i) => Some(i),
            To::Out(_) => None,
        })
    }
}

/// Whether this is a RET.
fn returns(op: &Op) -> bool {
    op.kind == Kind::Jalr && bit(op.rd()) == 0 && op.rs1() == 1 && op.imm == 0
}

/// Blocks in reverse postorder: the first is where it is entered.
struct Region {
    bbs: Vec<Bb>,
    /// The immediate dominator of each block.
    idom: Vec<usize>,
    /// How many steps it can take from the start of a block to the next loop, or out.
    steps: Vec<u32>,
    /// Pages with code of it, by their distance from the one with the first block, and
    /// their slots.
    pages: Vec<(u32, usize)>,
}

/// A block by its offset, and which call it belongs to: a function that is called from
/// two places is in the region twice.
type Place = (u32, usize);

// More than this mostly takes longer to compile. The same goes for calls inside calls.
const MAX_PAGES: usize = 8;
const MAX_BLOCKS: usize = 40;
const MAX_OPS: usize = 250;

impl Region {
    fn new(entry: u32, op: impl Fn(u32) -> Option<Op>, warm: impl Fn(u32) -> bool) -> Option<Region> {
        // Where each call returns to. The first is not a call.
        let mut calls = vec![0];
        // Which one a jump and link instruction starts, by its place.
        let mut started: BTreeMap<Place, usize> = BTreeMap::new();
        // Which blocks there are. A block goes on until one of `starts`.
        let mut starts = BTreeSet::from([(entry, 0)]);
        let mut todo = vec![(entry, 0)];
        let mut at = 0;
        while at < todo.len() && at < MAX_BLOCKS {
            let (mut off, call) = todo[at];
            at += 1;
            // Registers with a capability made from pc.
            let mut known = BTreeMap::new();
            while let Some(o) = op(off).filter(|o| !matches!(o.kind, Kind::System | Kind::Illegal)) {
                let fall = off + o.len();
                if o.ends() {
                    let mut to = [None; 2];
                    match o.kind {
                        Kind::Jal | Kind::Jalr => {
                            let there = match o.kind {
                                Kind::Jal => Some(off.wrapping_add(o.imm)),
                                _ => known.get(&o.rs1()).map(|a: &u32| a.wrapping_add(o.imm) & !1),
                            };
                            let links = bit(o.rd()) != 0;
                            if there.is_none() && returns(&o) && call != 0 {
                                to[0] = Some((calls[call], 0));
                            }
                            if let Some(there) = there.filter(|&t| warm(t)) {
                                if !links {
                                    to[0] = Some((there, call));
                                } else if call == 0 {
                                    calls.push(fall);
                                    started.insert((off, call), calls.len() - 1);
                                    to[0] = Some((there, calls.len() - 1));
                                }
                            }
                        }
                        Kind::J => to[0] = Some((off.wrapping_add(o.imm), call)),
                        _ => to = [Some((off.wrapping_add(o.imm), call)), Some((fall, call))],
                    }
                    for to in to.into_iter().flatten() {
                        if warm(to.0) && starts.insert(to) {
                            todo.push(to);
                        }
                    }
                    break;
                }
                let rd = o.rd();
                if o.kind == Kind::AuipcY {
                    known.insert(rd, off.wrapping_add(o.imm));
                } else if uses(&o).def != 0 {
                    known.remove(&rd);
                }
                off = fall;
            }
        }
        // What is in them.
        let mut ids = BTreeMap::from([((entry, 0), 0)]);
        let mut order = vec![(entry, 0)];
        let mut bbs: Vec<Bb> = vec![];
        let mut size = 0;
        while bbs.len() < order.len() {
            let (start, call) = order[bbs.len()];
            let mut to = |place: Place| {
                if let Some(&i) = ids.get(&place) {
                    return To::In(i);
                }
                if !starts.contains(&place) || size > MAX_OPS || order.len() >= MAX_BLOCKS {
                    return To::Out(place.0);
                }
                ids.insert(place, order.len());
                order.push(place);
                To::In(order.len() - 1)
            };
            let mut ops = vec![];
            let mut known = BTreeMap::new();
            let mut off = start;
            let last = loop {
                if off != start && starts.contains(&(off, call)) {
                    break Last::Go(to((off, call)));
                }
                let Some(o) = op(off).filter(|o| !matches!(o.kind, Kind::System | Kind::Illegal)) else {
                    break Last::Go(To::Out(off));
                };
                ops.push((o, off));
                let at = off;
                let there = off.wrapping_add(o.imm);
                off += o.len();
                match o.kind {
                    Kind::J => break Last::Go(to((there, call))),
                    Kind::Jal | Kind::Jalr => {
                        let there = match o.kind {
                            Kind::Jal => Some(there),
                            _ => known.get(&o.rs1()).map(|a: &u32| a.wrapping_add(o.imm) & !1),
                        };
                        let links = bit(o.rd()) != 0;
                        break match (there, started.get(&(at, call))) {
                            (Some(there), Some(&into)) => Last::Go(to((there, into))),
                            (Some(there), None) if !links => Last::Go(to((there, call))),
                            (Some(there), None) => Last::Go(To::Out(there)),
                            _ if returns(&o) && call != 0 => {
                                match to((calls[call], 0)) {
                                    To::Out(_) => Last::Jalr,
                                    To::In(back) => Last::Return(back),
                                }
                            }
                            _ => Last::Jalr,
                        };
                    }
                    _ if o.branches() => break Last::Branch(to((there, call)), to((off, call))),
                    _ => {}
                }
                if o.kind == Kind::AuipcY {
                    known.insert(o.rd(), there);
                } else if uses(&o).def != 0 {
                    known.remove(&o.rd());
                }
            };
            size += ops.len();
            bbs.push(Bb { start, ops, last });
        }
        if bbs[0].ops.is_empty() {
            return None;
        }
        let mut region = Region { bbs, idom: vec![], steps: vec![], pages: vec![] };
        while region.sort() {}
        region.steps = vec![0; region.bbs.len()];
        let preds = region.preds();
        for (i, bb) in region.bbs.iter().enumerate().rev() {
            let loops = |s: usize| preds[s].iter().any(|&p| p >= s);
            let on = bb.succs().filter(|&s| s > i && !loops(s)).map(|s| region.steps[s]).max();
            region.steps[i] = bb.ops.len() as u32 + on.unwrap_or(0);
        }
        Some(region)
    }

    /// Puts the blocks in reverse postorder and works out the dominators. A jump back to a
    /// block that does not dominate where it comes from has no place in WebAssembly, so it
    /// leaves the region instead. Returns whether there were any.
    fn sort(&mut self) -> bool {
        let n = self.bbs.len();
        let mut post = vec![];
        let mut seen = vec![false; n];
        let mut stack = vec![(0, self.bbs[0].succs().collect::<Vec<_>>())];
        seen[0] = true;
        while let Some((b, left)) = stack.last_mut() {
            match left.pop() {
                Some(s) if !seen[s] => {
                    seen[s] = true;
                    stack.push((s, self.bbs[s].succs().collect()));
                }
                Some(_) => {}
                None => {
                    post.push(*b);
                    stack.pop();
                }
            }
        }
        post.reverse();
        let mut new = vec![usize::MAX; n];
        for (i, &b) in post.iter().enumerate() {
            new[b] = i;
        }
        let mut old: Vec<Option<Bb>> = std::mem::take(&mut self.bbs).into_iter().map(Some).collect();
        for &b in &post {
            let mut bb = old[b].take().unwrap();
            let fix = |t: &mut To| {
                if let To::In(i) = t {
                    *i = new[*i];
                }
            };
            match &mut bb.last {
                Last::Go(a) => fix(a),
                Last::Return(a) => *a = new[*a],
                Last::Branch(a, b) => (fix(a), fix(b)).0,
                Last::Jalr => {}
            }
            self.bbs.push(bb);
        }
        let n = self.bbs.len();
        let preds = self.preds();
        let mut idom = vec![usize::MAX; n];
        idom[0] = 0;
        let meet = |idom: &[usize], mut a: usize, mut b: usize| {
            while a != b {
                while a > b {
                    a = idom[a];
                }
                while b > a {
                    b = idom[b];
                }
            }
            a
        };
        loop {
            let mut changed = false;
            for b in 1..n {
                let mut d = usize::MAX;
                for &p in preds[b].iter().filter(|&&p| idom[p] != usize::MAX) {
                    d = if d == usize::MAX { p } else { meet(&idom, d, p) };
                }
                changed |= idom[b] != d;
                idom[b] = d;
            }
            if !changed {
                break;
            }
        }
        self.idom = idom;
        let mut cut = false;
        for b in 0..n {
            for s in self.bbs[b].succs().collect::<Vec<_>>() {
                if s <= b && !self.dominates(s, b) {
                    cut = true;
                    let out = To::Out(self.bbs[s].start);
                    let fix = |t: &mut To| {
                        if matches!(t, To::In(i) if *i == s) {
                            *t = out;
                        }
                    };
                    match &mut self.bbs[b].last {
                        Last::Go(a) => fix(a),
                        Last::Branch(a, b) => (fix(a), fix(b)).0,
                        // Its only one.
                        last => *last = Last::Jalr,
                    }
                }
            }
        }
        cut
    }

    fn dominates(&self, a: usize, mut b: usize) -> bool {
        while b > a {
            b = self.idom[b];
        }
        a == b
    }

    fn preds(&self) -> Vec<Vec<usize>> {
        let mut p = vec![vec![]; self.bbs.len()];
        for (i, b) in self.bbs.iter().enumerate() {
            for s in b.succs() {
                p[s].push(i);
            }
        }
        p
    }
}

/// A set of registers.
type Regs = u32;
fn bit(r: usize) -> Regs {
    // x0, and what stands for it as a destination, are in no set.
    if r == 0 || r > 31 { 0 } else { 1 << r }
}
fn each(set: Regs) -> impl Iterator<Item = usize> {
    (1..32).filter(move |r| set >> r & 1 != 0)
}

/// What the kinds of instruction do to registers.
struct Uses {
    /// Registers whose address or integer it needs in a local.
    addr: Regs,
    /// Those that it needs all of.
    full: Regs,
    /// Those that it accesses memory through, or moves.
    base: Regs,
    /// Those that the interpreter needs in memory if it does the instruction.
    one: Regs,
    /// The register that it writes, and whether it only ever gets an integer.
    def: Regs,
    int: bool,
}

/// Those of `Kind::Rvy` that have a quick way too.
#[derive(Clone, Copy, PartialEq)]
enum Quick {
    /// YBNDSWI to a length for which bounds are always exact.
    Bounds(u32),
    /// YADDRW, YEQ, YBASER, YLENR
    Addr,
    Eq,
    Base,
    Len,
}
fn quick(op: &Op) -> Option<Quick> {
    let insn = op.imm;
    if op.kind != Kind::Rvy || op.rd() == 0 || op.rs1() == 0 {
        return None;
    }
    if insn >> 12 & 7 == 5 {
        let len = cap::ybndswi_len(insn >> 20 & 0x1ff);
        return Some(Quick::Bounds(len)).filter(|_| insn >> 29 == 7 && len < 512);
    }
    match (insn >> 25, op.rs2()) {
        (0b0001011, _) => Some(Quick::Addr),
        (0b0000110, _) => Some(Quick::Eq),
        (0b1111010, 0) => Some(Quick::Base),
        (0b1111010, 3) => Some(Quick::Len),
        _ => None,
    }
}

/// What a load or a store does.
struct Access {
    load: bool,
    size: u32,
    m: Mem,
    /// The permissions that it takes to be a plain one.
    need: u32,
}
fn access(op: &Op) -> Option<Access> {
    use Kind::*;
    let (load, size, m) = match op.kind {
        Lb => (true, 1, Mem::I32Load8S),
        Lh => (true, 2, Mem::I32Load16S),
        Lw => (true, 4, Mem::I32Load),
        Lbu => (true, 1, Mem::I32Load8U),
        Lhu => (true, 2, Mem::I32Load16U),
        Ly => (true, 8, Mem::I64Load),
        Sb => (false, 1, Mem::I32Store8),
        Sh => (false, 2, Mem::I32Store16),
        Sw => (false, 4, Mem::I32Store),
        Sy => (false, 8, Mem::I64Store),
        _ => return None,
    };
    let need = match (load, size) {
        (true, 8) => perm::R | perm::C | perm::LM,
        (true, _) => perm::R,
        (false, 8) => perm::W | perm::C,
        _ => perm::W,
    };
    Some(Access { load, size, m, need })
}

/// Accesses near each other through the same register, which are checked together, and
/// arithmetic between them.
struct Group {
    /// How many instructions.
    n: usize,
    /// The lowest offset, which is aligned if everything is, and how many bytes from there.
    low: u32,
    range: u32,
    /// The largest access.
    size: u32,
    load: bool,
    need: u32,
}
impl Group {
    /// The group that starts with the first instruction, which is an access.
    fn new(ops: &[(Op, u32)]) -> Option<Group> {
        let base = ops[0].0.rs1();
        let load = access(&ops[0].0)?.load;
        let mut list: Vec<(u32, u32)> = vec![];
        let mut good = None;
        for (i, (op, _)) in ops.iter().enumerate() {
            if let Some(a) = access(op) {
                if op.rs1() != base || a.load != load {
                    break;
                }
                list.push((op.imm, a.size));
                let &(at, size) = list.iter().max_by_key(|a| a.1).unwrap();
                if list.iter().any(|a| a.0.wrapping_sub(at) & (a.1 - 1) != 0) {
                    break;
                }
                let low = list.iter().map(|a| a.0 as i32).min().unwrap() as u32;
                let low = low.wrapping_sub(low.wrapping_sub(at) & (size - 1));
                let range = list.iter().map(|a| a.0.wrapping_sub(low) + a.1).max().unwrap();
                if range > 2048 {
                    break;
                }
                let need = good.as_ref().map_or(0, |g: &Group| g.need) | a.need;
                if i > 0 {
                    good = Some(Group { n: i + 1, low, range, size, load, need });
                } else {
                    good = Some(Group { n: 0, low, range, size, load, need });
                }
            } else if op.kind < Kind::Addi && op.kind != Kind::Li || op.kind > Kind::MulDiv {
                break;
            }
            if uses(op).def & bit(base) != 0 {
                break;
            }
        }
        good.filter(|g| g.n > 0)
    }
}

fn uses(op: &Op) -> Uses {
    use Kind::*;
    let (rd, a, b) = (bit(op.rd()), bit(op.rs1()), bit(op.rs2()));
    let u = Uses { addr: 0, full: 0, base: 0, one: 0, def: rd, int: true };
    match op.kind {
        Nop | J | System | Illegal => Uses { def: 0, ..u },
        Li | AuipcX => u,
        AuipcY | Jal => Uses { int: false, ..u },
        Jalr => Uses { full: a, int: false, ..u },
        Beq | Bne | Blt | Bge | Bltu | Bgeu => Uses { addr: a | b, def: 0, ..u },
        Lb | Lh | Lw | Lbu | Lhu => Uses { full: a, base: a, one: a | rd, ..u },
        Ly => Uses { full: a, base: a, one: a | rd, int: false, ..u },
        Sb | Sh | Sw => Uses { full: a, addr: b, base: a, one: a | b, def: 0, ..u },
        Sy => Uses { full: a | b, base: a, one: a | b, def: 0, ..u },
        Addi | Slli | Slti | Sltiu | Xori | Srli | Srai | Ori | Andi => Uses { addr: a, ..u },
        Add | Sub | Sll | Slt | Sltu | Xor | Srl | Sra | Or | And | MulDiv => Uses { addr: a | b, ..u },
        YMv => Uses { full: a, int: false, ..u },
        YAddi => Uses { full: a, base: a, one: a | rd, int: false, ..u },
        YAdd => Uses { full: a, addr: b, base: a, one: a | b | rd, int: false, ..u },
        Amo | AmoY | Rvy => match quick(op) {
            Some(Quick::Bounds(_)) => Uses { full: a, base: a, one: a | rd, int: false, ..u },
            Some(Quick::Addr) => Uses { full: a, addr: b, base: a, one: a | b | rd, int: false, ..u },
            Some(Quick::Eq) => Uses { full: a | b, ..u },
            Some(Quick::Base | Quick::Len) => Uses { full: a, base: a, one: a | rd, ..u },
            None => Uses { one: a | b | rd, int: false, ..u },
        },
    }
}

/// What is known about registers where a block starts.
#[derive(Clone, Copy, PartialEq)]
struct Known {
    /// They may have been written since the region was entered, and are not in memory yet.
    dirty: Regs,
    /// They have integers.
    int: Regs,
    /// Their address or integer is in its local, what else there is, and what they reach.
    /// Where the first is missing, the register is not dirty.
    a: Regs,
    all: Regs,
    near: Regs,
}

impl Known {
    fn and(self, o: Known) -> Known {
        Known {
            dirty: self.dirty | o.dirty,
            int: self.int & o.int,
            a: self.a & o.a,
            all: self.all & o.all,
            near: self.near & o.near,
        }
    }
}

const NOWHERE: u32 = u32::MAX;

/// The locals of one register, those that it has.
#[derive(Clone, Copy)]
struct Reg {
    a: u32,
    m: u32,
    t: u32,
    b: u32,
    l: u32,
    p: u32,
}

struct Writer<'a> {
    r: &'a Region,
    map: Map,
    c: Code,
    locals: Vec<(u32, u8)>,
    next_local: u32,
    regs: [Reg; 32],
    known: Vec<Known>,
    preds: Vec<Vec<usize>>,
    /// Labels of the blocks that are jumped to, as [`Code::block`] gives them.
    labels: Vec<u32>,
    /// Registers with `m` and `t`, and with `b`, `l` and `p`.
    full: Regs,
    bases: Regs,
    /// Whether registers stay in locals until the function is left. That is for loops: it
    /// takes more code, and more work on the way in and out. If not, they are stored when
    /// they are written, and loaded when they are read first.
    keep: bool,
    /// Where to leave from if not.
    exit: u32,
    /// Where the page is, and what `Tlb::find` ors into its key.
    page: u32,
    key: u32,
    /// The same as for a register, for PCC.
    pcc: Reg,
    /// Scratch: an address, an index or offset, and how to leave.
    va: u32,
    at: u32,
    how: u32,
    /// For a group of accesses: where its lowest offset is in RAM, and an eighth of that.
    group: u32,
    eighth: u32,
}

/// The local with the number of steps left: the parameter.
const STEPS: u32 = 0;

/// The state inside a block.
struct Here {
    now: Known,
    /// Registers that this block has made dirty, in order, and the labels to leave from
    /// with that many of them.
    added: Vec<usize>,
    exits: Vec<u32>,
    /// Permissions that have been checked for `p` of a register.
    checked: [u32; 32],
    /// The number of instructions, and which one this is.
    n: u32,
    k: u32,
}

impl Here {
    fn exit(&self) -> u32 {
        let dirty = self.added.iter().take_while(|&&r| self.now.dirty >> r & 1 != 0).count();
        self.exits[dirty]
    }
}

/// The stack pointer.
const SP: usize = 2;
const CAP: u32 = size_of::<Cap>() as u32;
const REACH: u32 = size_of::<Reach>() as u32;

impl<'a> Writer<'a> {
    fn new(r: &'a Region, map: Map) -> Self {
        let none = Reg { a: NOWHERE, m: NOWHERE, t: NOWHERE, b: NOWHERE, l: NOWHERE, p: NOWHERE };
        let n = r.bbs.len();
        Writer {
            r,
            map,
            c: Code::default(),
            locals: vec![],
            next_local: 1,
            regs: [none; 32],
            known: vec![Known { dirty: 0, int: !0, a: !0, all: !0, near: !0 }; n],
            preds: r.preds(),
            labels: vec![0; n],
            full: 0,
            bases: 0,
            keep: false,
            exit: 0,
            page: 0,
            key: 0,
            pcc: none,
            va: 0,
            at: 0,
            how: 0,
            group: 0,
            eighth: 0,
        }
    }

    fn local(&mut self, ty: u8) -> u32 {
        match self.locals.last_mut() {
            Some(l) if l.1 == ty => l.0 += 1,
            _ => self.locals.push((1, ty)),
        }
        self.next_local += 1;
        self.next_local - 1
    }

    /// The registers that an instruction needs to know the reach of.
    fn needs(&self, op: &Op, u: &Uses) -> Regs {
        let moves = op.kind == Kind::YMv && self.bases & u.def != 0;
        u.base | if moves { u.full } else { 0 }
    }
    fn after(&self, mut k: Known, op: &Op) -> Known {
        let u = uses(op);
        if self.keep {
            k.dirty |= u.def;
        }
        k.int = if u.int { k.int | u.def } else { k.int & !u.def };
        let a = u.addr | u.full | u.def;
        k.a |= a;
        k.all |= a & self.full;
        k.near |= self.needs(op, &u);
        // Address arithmetic keeps what is known, and so does a move.
        let knows = match op.kind {
            Kind::YMv | Kind::YAddi | Kind::YAdd => k.near & u.full != 0,
            Kind::AuipcY => true,
            Kind::Rvy => matches!(quick(op), Some(Quick::Bounds(_) | Quick::Addr)),
            _ => false,
        };
        k.near = if knows { k.near | u.def & self.bases } else { k.near & !u.def };
        k
    }

    /// The registers that something needs before they are written.
    fn live(&self, need: impl Fn(&Op) -> Regs) -> Regs {
        let mut live = vec![0; self.r.bbs.len()];
        loop {
            let mut changed = false;
            for (i, bb) in self.r.bbs.iter().enumerate().rev() {
                let out = bb.succs().fold(0, |l, s| l | live[s]);
                let l = bb.ops.iter().rev().fold(out, |l, (op, _)| l & !uses(op).def | need(op));
                changed |= l != live[i];
                live[i] = l;
            }
            if !changed {
                return live[0];
            }
        }
    }

    fn write(&mut self) {
        self.keep = (0..self.r.bbs.len()).any(|b| self.preds[b].iter().any(|&p| p >= b));
        // Which registers need which locals.
        let mut addr = 0;
        let mut moves = vec![];
        let (mut pcc, mut access) = (false, false);
        for (op, _) in self.r.bbs.iter().flat_map(|bb| &bb.ops) {
            let u = uses(op);
            addr |= u.addr | u.def;
            self.full |= u.full | if self.keep || !u.int { u.def } else { 0 };
            self.bases |= u.base;
            access |= u.base != 0;
            if matches!(op.kind, Kind::YMv | Kind::YAddi | Kind::YAdd) || matches!(quick(op), Some(Quick::Bounds(_) | Quick::Addr)) {
                moves.push((bit(op.rd()), bit(op.rs1())));
            }
            pcc |= matches!(op.kind, Kind::AuipcY | Kind::Jal | Kind::Jalr);
        }
        // What moves into a base comes with what is known about it.
        while let Some(&(_, from)) = moves.iter().find(|m| m.0 & self.bases != 0 && m.1 & !self.bases != 0) {
            self.bases |= from;
        }
        // What is loaded on the way in, and then what is known at the start of each block, to
        // a fixed point.
        let (mut load, mut recall) = (0, 0);
        if self.keep {
            load = self.live(|op| uses(op).addr | uses(op).full);
            recall = self.live(|op| self.needs(op, &uses(op)));
        }
        loop {
            self.known.fill(Known { dirty: 0, int: !0, a: !0, all: !0, near: !0 });
            self.known[0] = Known { dirty: 0, int: 0, a: load, all: load & self.full, near: recall };
            loop {
                let mut changed = false;
                for (i, bb) in self.r.bbs.iter().enumerate() {
                    let out = bb.ops.iter().fold(self.known[i], |k, (op, _)| self.after(k, op));
                    for s in bb.succs() {
                        let to = self.known[s].and(out);
                        changed |= to != self.known[s];
                        self.known[s] = to;
                    }
                }
                if !changed {
                    break;
                }
            }
            // Those that only some of the ways to a block have written.
            let missing = self.known.iter().fold(0, |m, k| m | k.dirty & !k.a);
            if missing == 0 {
                break;
            }
            load |= missing;
        }
        for r in each(addr | self.full) {
            self.regs[r].a = self.local(I32);
        }
        for r in each(self.full) {
            self.regs[r].m = self.local(I32);
            self.regs[r].t = self.local(I32);
        }
        for r in each(self.bases) {
            self.regs[r].b = self.local(I32);
            self.regs[r].p = self.local(I32);
        }
        [self.page, self.va, self.at, self.how, self.group, self.eighth] = [(); 6].map(|_| self.local(I32));
        [self.pcc.m, self.pcc.b, self.pcc.p] = [(); 3].map(|_| self.local(I32));
        for r in each(self.bases) {
            self.regs[r].l = self.local(I64);
        }
        self.key = self.local(I64);
        self.pcc.l = self.local(I64);

        let map = self.map;
        self.fetch(Mem::I32Load, map.pcc + offset_of!(Cap, addr) as u32);
        self.c.i32(!0xfff);
        self.c.op(I::I32And);
        self.c.set(self.page);
        if access {
            self.fetch(Mem::I64Load, map.tlb_key);
            self.c.set(self.key);
        }
        if pcc {
            self.fetch(Mem::I32Load, map.pcc + offset_of!(Cap, meta) as u32);
            self.c.set(self.pcc.m);
            self.load_reach(map.pcc_reach, self.pcc);
        }
        if self.keep {
            for r in each(load) {
                self.reload(r);
            }
            for r in each(recall) {
                self.recall(r);
            }
        } else {
            self.exit = self.c.block();
        }
        self.tree(0);
        if !self.keep {
            self.c.op(I::End);
            self.leave();
        }
        // Every way has left by now.
        self.c.out.push(0);
    }

    /// Loads what an instruction needs and is not there yet.
    fn need(&mut self, op: &Op, now: &Known) {
        let u = uses(op);
        for r in each((u.addr | u.full) & !now.a | u.full & !now.all) {
            self.reload(r);
        }
        for r in each(self.needs(op, &u) & !now.near) {
            self.recall(r);
        }
    }
    /// Works out what a register reaches, for the first time with the capability that is in
    /// it now.
    fn recall(&mut self, r: usize) {
        let g = self.regs[r];
        if r != SP {
            self.c.i64(0);
            self.c.set(g.l);
            self.c.get(g.t);
            self.c.start_if();
            self.c.i32(self.map.cpu);
            self.c.get(g.a);
            self.c.get(g.m);
            self.c.call(REACH_OF);
            self.c.tee(g.l);
            self.c.op(I::I32WrapI64);
            self.c.set(g.b);
            self.c.get(g.l);
            self.c.i64(32);
            self.c.op(I::I64ShrU);
            self.c.set(g.l);
            self.c.get(g.m);
            self.c.i32(AP_SHIFT - 2);
            self.c.op(I::I32ShrU);
            self.c.i32(31 << 2);
            self.c.op(I::I32And);
            self.c.mem(Mem::I32Load, self.map.ap);
            self.c.set(g.p);
            self.c.op(I::End);
            return;
        }
        // The interpreter most likely knows. If that is about another capability, it is
        // nothing.
        let at = self.map.reach + r as u32 * REACH;
        self.load_reach(at, g);
        self.c.get(g.l);
        self.c.i64(0);
        self.c.get(g.a);
        self.c.get(g.b);
        self.c.ops(&[I::I32Sub, I::I64ExtendI32U]);
        self.c.get(g.l);
        self.c.op(I::I64LtU);
        self.c.get(g.m);
        self.fetch(Mem::I32Load, at + Reach::META as u32);
        self.c.op(I::I32Eq);
        self.c.get(g.t);
        self.c.ops(&[I::I32And, I::I32And, I::Select]);
        self.c.set(g.l);
    }

    /// Pushes what is in the host's memory at an address.
    fn fetch(&mut self, m: Mem, at: u32) {
        self.c.i32(0);
        self.c.mem(m, at);
    }
    fn load_reach(&mut self, at: u32, g: Reg) {
        self.fetch(Mem::I32Load, at + Reach::BASE as u32);
        self.c.set(g.b);
        self.fetch(Mem::I32Load, at + Reach::PERMS as u32);
        self.c.set(g.p);
        self.fetch(Mem::I64Load, at + Reach::LEN as u32);
        self.c.set(g.l);
    }
    /// Takes a register from memory.
    fn reload(&mut self, r: usize) {
        let (at, g) = (self.map.x + r as u32 * CAP, self.regs[r]);
        self.fetch(Mem::I32Load, at + offset_of!(Cap, addr) as u32);
        self.c.set(g.a);
        if self.full & bit(r) != 0 {
            self.fetch(Mem::I32Load, at + offset_of!(Cap, meta) as u32);
            self.c.set(g.m);
            self.fetch(Mem::I32Load8U, at + offset_of!(Cap, tag) as u32);
            self.c.set(g.t);
        }
    }
    /// Puts it there.
    fn spill(&mut self, r: usize) {
        let (at, g) = (self.map.x + r as u32 * CAP, self.regs[r]);
        for (local, m, off) in [
            (g.a, Mem::I32Store, offset_of!(Cap, addr)),
            (g.m, Mem::I32Store, offset_of!(Cap, meta)),
            (g.t, Mem::I32Store8, offset_of!(Cap, tag)),
        ] {
            self.c.i32(0);
            self.c.get(local);
            self.c.mem(m, at + off as u32);
        }
    }
    /// Puts what an instruction has written there, unless that can wait.
    fn wrote(&mut self, r: usize) {
        if !self.keep && bit(r) != 0 {
            self.spill(r);
        }
    }

    /// Writes a block and those that it dominates. This is the way of "Beyond Relooper",
    /// Ramsey 2022.
    fn tree(&mut self, x: usize) {
        let is_loop = self.preds[x].iter().any(|&p| p >= x);
        if is_loop {
            self.labels[x] = self.c.start_loop();
        }
        let merges: Vec<usize> = (x + 1..self.r.bbs.len())
            .filter(|&y| self.r.idom[y] == x && self.is_merge(y))
            .collect();
        for &y in merges.iter().rev() {
            // A loop that is also jumped forward to has another label inside.
            self.labels[y] = self.c.block();
        }
        self.body(x);
        for &y in &merges {
            self.c.op(I::End);
            self.tree(y);
        }
        if is_loop {
            self.c.op(I::End);
        }
    }
    fn is_merge(&self, y: usize) -> bool {
        self.preds[y].iter().filter(|&&p| p < y).count() > 1
    }
    fn go(&mut self, from: usize, to: To, h: &Here) {
        match to {
            To::In(y) if y <= from || self.is_merge(y) => self.c.br(self.labels[y]),
            To::In(y) => self.tree(y),
            To::Out(off) => {
                self.pc(off);
                self.c.set(self.va);
                self.c.br(h.exit());
            }
        }
    }
    /// Pushes an address relative to the page.
    fn pc(&mut self, off: u32) {
        self.c.get(self.page);
        self.c.i32(off);
        self.c.op(I::I32Add);
    }

    fn body(&mut self, x: usize) {
        let bb = &self.r.bbs[x];
        let mut h = Here {
            now: self.known[x],
            added: vec![],
            exits: vec![],
            checked: [0; 32],
            n: bb.ops.len() as u32,
            k: 0,
        };
        if self.keep {
            for (op, _) in &bb.ops {
                h.added.extend(each(uses(op).def & !h.now.dirty));
                h.now = self.after(h.now, op);
            }
            h.now = self.known[x];
            // Leaving from exits[i] stores the first i registers that this block has added,
            // and those that were dirty before.
            for _ in 0..=h.added.len() {
                h.exits.push(self.c.block());
            }
        } else {
            h.exits.push(self.exit);
        }
        if self.preds[x].iter().any(|&p| p >= x) {
            // Another time around takes this many steps.
            self.c.get(STEPS);
            self.c.i32(self.r.steps[x]);
            self.c.op(I::I32LtU);
            self.c.start_if();
            self.go(x, To::Out(bb.start), &h);
            self.c.op(I::End);
        }
        self.steps(h.n.wrapping_neg());
        let mut until = 0;
        for (i, &(op, off)) in bb.ops.iter().enumerate() {
            if i < until {
                continue;
            }
            self.need(&op, &h.now);
            let plain = access(&op).is_some() && op.rs1() != 0 && h.now.int & bit(op.rs1()) == 0;
            if let Some(g) = Some(()).filter(|_| plain).and_then(|_| Group::new(&bb.ops[i..])) {
                self.group(&bb.ops[i..][..g.n], &g, &mut h);
                until = i + g.n;
                continue;
            }
            match (op.kind, &bb.last) {
                // To what AUIPC has just made from pc: that is inside PCC, or it has left.
                (Kind::Jalr, Last::Go(_)) => self.link(op.rd(), off + op.len(), &mut h),
                (Kind::Jalr, &Last::Return(to)) => {
                    let back = self.r.bbs[to].start;
                    let other = self.c.block();
                    let s = self.regs[op.rs1()];
                    self.c.get(s.a);
                    self.pc(back);
                    self.c.op(I::I32Ne);
                    self.c.br_if(other);
                    self.c.get(s.m);
                    self.c.get(self.pcc.m);
                    self.c.i32(META_CT);
                    self.c.op(I::I32Or);
                    self.c.op(I::I32Ne);
                    self.c.br_if(other);
                    self.c.get(s.t);
                    self.c.op(I::I32Eqz);
                    self.c.br_if(other);
                    self.go(x, To::In(to), &h);
                    self.c.op(I::End);
                    self.op(&op, off, &mut h);
                }
                _ => self.op(&op, off, &mut h),
            }
            h.now = self.after(h.now, &op);
            h.k += 1;
        }
        match bb.last {
            Last::Go(to) => self.go(x, to, &h),
            Last::Branch(yes, no) => {
                let op = bb.ops.last().unwrap().0;
                self.addr(op.rs1());
                self.addr(op.rs2());
                self.c.op(match op.kind {
                    Kind::Beq => I::I32Eq,
                    Kind::Bne => I::I32Ne,
                    Kind::Blt => I::I32LtS,
                    Kind::Bge => I::I32GeS,
                    Kind::Bltu => I::I32LtU,
                    _ => I::I32GeU,
                });
                self.c.start_if();
                self.go(x, yes, &h);
                self.c.op(I::End);
                self.go(x, no, &h);
            }
            // It has left already.
            Last::Jalr | Last::Return(_) => {}
        }
        if !self.keep {
            return;
        }
        for i in (0..h.added.len()).rev() {
            self.c.op(I::End);
            self.spill(h.added[i]);
        }
        self.c.op(I::End);
        for r in each(self.known[x].dirty) {
            self.spill(r);
        }
        self.leave();
    }
    /// Returns, with pc being `va`.
    fn leave(&mut self) {
        self.c.i32(0);
        self.c.get(self.va);
        self.c.mem(Mem::I32Store, self.map.pcc + offset_of!(Cap, addr) as u32);
        self.c.get(STEPS);
        self.c.op(I::I64ExtendI32U);
        self.c.get(self.how);
        self.c.op(I::I64ExtendI32U);
        self.c.i64(32);
        self.c.ops(&[I::I64Shl, I::I64Or, I::Return]);
    }

    /// Adds to the number of steps left.
    fn steps(&mut self, by: u32) {
        if by != 0 {
            self.c.get(STEPS);
            self.c.i32(by);
            self.c.op(I::I32Add);
            self.c.set(STEPS);
        }
    }
    /// Leaves with pc at the instruction, for the interpreter to do it.
    fn leave_before(&mut self, off: u32, h: &Here) {
        self.pc(off);
        self.c.set(self.va);
        self.c.i32(LEFT_BEFORE as u32);
        self.c.set(self.how);
        self.steps(h.n - h.k);
        self.c.br(h.exit());
    }
    /// Has the interpreter do the instruction, here and now.
    fn one(&mut self, op: &Op, off: u32, h: &Here) {
        for r in each(uses(op).one & h.now.dirty) {
            self.spill(r);
        }
        self.c.i32(self.map.cpu);
        self.c.i64(op.pack());
        self.c.call(ONE);
        self.c.set(self.at);
        for r in each(uses(op).def) {
            self.reload(r);
        }
        self.c.get(self.at);
        self.c.op(I::I32Eqz);
        self.c.start_if();
        self.c.i32(0);
        self.pc(off + op.len());
        self.c.mem(Mem::I32Store, self.map.next_pc);
        self.pc(off);
        self.c.set(self.va);
        self.c.i32(LEFT_WITHIN as u32);
        self.c.set(self.how);
        self.steps(h.n - h.k - 1);
        self.c.br(h.exit());
        self.c.op(I::End);
    }

    /// After `one` for an access or address arithmetic with a register.
    fn renewed(&mut self, r: usize) {
        if r == SP {
            self.load_reach(self.map.reach + r as u32 * REACH, self.regs[r]);
        }
    }

    fn addr(&mut self, r: usize) {
        if r == 0 { self.c.i32(0) } else { self.c.get(self.regs[r].a) }
    }
    /// Pops an integer into a register.
    fn set_int(&mut self, rd: usize, h: &mut Here) {
        if bit(rd) == 0 {
            self.c.op(I::Drop);
            return;
        }
        let g = self.regs[rd];
        self.c.set(g.a);
        let new = h.now.int >> rd & 1 == 0;
        if !self.keep {
            let at = self.map.x + rd as u32 * CAP;
            self.c.i32(0);
            self.c.get(g.a);
            if new {
                // The metadata too.
                self.c.op(I::I64ExtendI32U);
                self.c.mem(Mem::I64Store, at);
                self.c.i32(0);
                self.c.i32(0);
                self.c.mem(Mem::I32Store8, at + offset_of!(Cap, tag) as u32);
            } else {
                self.c.mem(Mem::I32Store, at);
            }
        }
        if (new || h.now.all >> rd & 1 == 0) && self.full & bit(rd) != 0 {
            for l in [g.m, g.t] {
                self.c.i32(0);
                self.c.set(l);
            }
        }
        h.checked[rd] = 0;
    }
    fn copy(&mut self, from: u32, to: u32) {
        if from != to {
            self.c.get(from);
            self.c.set(to);
        }
    }
    /// Copies what is known about the capability in one register to another.
    fn copy_reach(&mut self, from: usize, to: usize, h: &mut Here) {
        if self.bases & bit(to) != 0 {
            let (f, t) = (self.regs[from], self.regs[to]);
            self.copy(f.b, t.b);
            self.copy(f.p, t.p);
            self.copy(f.l, t.l);
        }
        h.checked[to & 31] = h.checked[from];
    }

    /// Pushes whether an access of some bytes at `va` is inside what the register reaches.
    fn inside(&mut self, g: Reg, size: u32) {
        self.c.get(self.va);
        self.c.get(g.b);
        self.c.ops(&[I::I32Sub, I::I64ExtendI32U]);
        self.c.i64(size as u64);
        self.c.op(I::I64Add);
        self.c.get(g.l);
        self.c.op(I::I64LeU);
    }
    /// Pushes whether it has all of some permissions.
    fn permits(&mut self, g: Reg, need: u32) {
        self.c.get(g.p);
        self.c.i32(need);
        self.c.op(I::I32And);
        self.c.i32(need);
        self.c.op(I::I32Eq);
    }

    /// Has a group of accesses done.
    fn group(&mut self, ops: &[(Op, u32)], g: &Group, h: &mut Here) {
        let r = ops[0].0.rs1();
        let (k, now, mut checked) = (h.k, h.now, h.checked);
        let done = self.c.block();
        let slow = self.c.block();
        self.check(r, g.low, g.range, g.size, g.need, g.load, slow, h);
        self.copy(self.at, self.group);
        if g.size == 8 {
            self.c.get(self.at);
            self.c.i32(3);
            self.c.op(I::I32ShrU);
            self.c.set(self.eighth);
        }
        for (i, (op, off)) in ops.iter().enumerate() {
            if i > 0 {
                self.need(op, &h.now);
            }
            match access(op) {
                Some(a) => self.plain(op, &a, Some((op.imm.wrapping_sub(g.low), g.size)), h),
                None => self.op(op, *off, h),
            }
            h.now = self.after(h.now, op);
        }
        self.c.br(done);
        self.c.op(I::End);
        h.now = now;
        for (i, (op, off)) in ops.iter().enumerate() {
            if i > 0 {
                self.need(op, &h.now);
            }
            match access(op) {
                Some(_) => self.one(op, *off, h),
                None => self.op(op, *off, h),
            }
            h.now = self.after(h.now, op);
            h.k += 1;
        }
        self.renewed(r);
        self.c.op(I::End);
        checked[r] |= g.need & (perm::R | perm::W);
        let defs = ops.iter().fold(0, |d, o| d | uses(&o.0).def);
        for r in each(defs) {
            checked[r] = 0;
        }
        h.checked = checked;
        debug_assert_eq!(h.k as usize, k as usize + ops.len());
    }

    /// Leaves the offset in RAM of an access in `at`, or goes to `slow`. It is of `range`
    /// bytes from an offset on, and what it is aligned to is `size`.
    #[allow(clippy::too_many_arguments)]
    fn check(&mut self, r: usize, by: u32, range: u32, size: u32, need: u32, load: bool, slow: u32, h: &Here) {
        let tlb = if load { self.map.tlb_load } else { self.map.tlb_store };
        let g = self.regs[r];
        self.c.get(g.a);
        self.c.i32(by);
        self.c.op(I::I32Add);
        self.c.set(self.va);
        let checked = h.checked[r] & need == need;
        self.inside(g, range);
        self.c.op(I::I32Eqz);
        self.c.br_if(slow);
        if !checked {
            self.permits(g, need);
            self.c.op(I::I32Eqz);
            self.c.br_if(slow);
        }
        if range > size {
            // All of it has to be on one page.
            self.c.get(self.va);
            self.c.i32(0xfff);
            self.c.op(I::I32And);
            self.c.i32(0x1000 - range);
            self.c.op(I::I32GtU);
            self.c.br_if(slow);
        }
        // As Tlb::find does it.
        use crate::mmu::Tlb;
        self.c.get(self.va);
        self.c.i32(12 - Tlb::STRIDE.trailing_zeros());
        self.c.op(I::I32ShrU);
        self.c.i32((Tlb::LEN as u32 - 1) * Tlb::STRIDE as u32);
        self.c.op(I::I32And);
        self.c.tee(self.at);
        self.c.mem(Mem::I64Load, tlb + Tlb::KEY as u32);
        self.c.get(self.va);
        self.c.i32(!0xfff | (size - 1));
        self.c.ops(&[I::I32And, I::I64ExtendI32U]);
        self.c.get(self.key);
        self.c.ops(&[I::I64Or, I::I64Ne]);
        self.c.br_if(slow);
        self.c.get(self.at);
        self.c.mem(Mem::I32Load, tlb + Tlb::OFF as u32);
        self.c.get(self.va);
        self.c.op(I::I32Add);
        self.c.set(self.at);
    }

    fn op(&mut self, op: &Op, off: u32, h: &mut Here) {
        use Kind::*;
        let (rd, rs1, rs2, imm) = (op.rd(), op.rs1(), op.rs2(), op.imm);
        // Everything that writes a register gets past this with rd in `regs`.
        let g = if bit(rd) != 0 { self.regs[rd] } else { self.regs[0] };
        match op.kind {
            Nop | J | Beq | Bne | Blt | Bge | Bltu | Bgeu => {}
            Li => {
                self.c.i32(imm);
                self.set_int(rd, h);
            }
            AuipcY => {
                let to = off.wrapping_add(imm);
                if self.in_pcc(to) {
                    self.c.op(I::I32Eqz);
                    self.c.start_if();
                    self.leave_before(off, h);
                    self.c.op(I::End);
                }
                self.pc(to);
                self.c.set(self.va);
                if bit(rd) != 0 {
                    self.copy(self.va, g.a);
                    self.copy(self.pcc.m, g.m);
                    self.c.i32(1);
                    self.c.set(g.t);
                    if self.bases & bit(rd) != 0 {
                        self.copy(self.pcc.b, g.b);
                        self.copy(self.pcc.p, g.p);
                        self.copy(self.pcc.l, g.l);
                    }
                    h.checked[rd] = 0;
                    self.wrote(rd);
                }
            }
            Jal => self.link(rd, off + op.len(), h),
            Jalr => {
                let s = self.regs[rs1];
                if rs1 == 0 {
                    return self.leave_before(off, h);
                }
                // Where it goes, if that is inside PCC, or the interpreter does it.
                let other = self.c.block();
                self.c.get(s.t);
                self.c.op(I::I32Eqz);
                self.c.br_if(other);
                self.c.get(s.m);
                if imm == 0 {
                    self.c.i32(!META_CT);
                    self.c.op(I::I32And);
                }
                self.c.get(self.pcc.m);
                self.c.op(I::I32Ne);
                self.c.br_if(other);
                self.copy(s.a, self.va);
                self.inside(self.pcc, 1);
                self.c.op(I::I32Eqz);
                self.c.br_if(other);
                if imm == 0 {
                    // Only without the lowest bit does it unseal.
                    self.c.get(self.va);
                    self.c.i32(1);
                    self.c.op(I::I32And);
                    self.c.br_if(other);
                } else {
                    self.c.get(self.va);
                    self.c.i32(imm);
                    self.c.op(I::I32Add);
                    self.c.i32(!1);
                    self.c.op(I::I32And);
                    self.c.set(self.va);
                    self.inside(self.pcc, 1);
                    self.c.op(I::I32Eqz);
                    self.c.br_if(other);
                }
                self.link(rd, off + op.len(), h);
                let before = h.now;
                h.now = self.after(h.now, op);
                self.c.br(h.exit());
                h.now = before;
                self.c.op(I::End);
                self.leave_before(off, h);
            }
            Lb | Lh | Lw | Lbu | Lhu | Ly | Sb | Sh | Sw | Sy => {
                if rs1 == 0 || h.now.int & bit(rs1) != 0 {
                    // It traps, whatever it is.
                    return self.one(op, off, h);
                }
                let done = self.c.block();
                let slow = self.c.block();
                let a = access(op).unwrap();
                self.check(rs1, imm, a.size, a.size, a.need, a.load, slow, h);
                self.plain(op, &a, None, h);
                self.c.br(done);
                self.c.op(I::End);
                self.one(op, off, h);
                self.renewed(rs1);
                self.c.op(I::End);
                if uses(op).def & bit(rs1) == 0 {
                    // The slow way does not tell whether it had the others.
                    h.checked[rs1] |= a.need & (perm::R | perm::W);
                }
            }
            Addi | Slli | Slti | Sltiu | Xori | Srli | Srai | Ori | Andi => {
                self.addr(rs1);
                self.c.i32(imm);
                self.c.op(match op.kind {
                    Addi => I::I32Add,
                    Slli => I::I32Shl,
                    Slti => I::I32LtS,
                    Sltiu => I::I32LtU,
                    Xori => I::I32Xor,
                    Srli => I::I32ShrU,
                    Srai => I::I32ShrS,
                    Ori => I::I32Or,
                    _ => I::I32And,
                });
                self.set_int(rd, h);
            }
            Add | Sub | Sll | Slt | Sltu | Xor | Srl | Sra | Or | And => {
                self.addr(rs1);
                self.addr(rs2);
                self.c.op(match op.kind {
                    Add => I::I32Add,
                    Sub => I::I32Sub,
                    Sll => I::I32Shl,
                    Slt => I::I32LtS,
                    Sltu => I::I32LtU,
                    Xor => I::I32Xor,
                    Srl => I::I32ShrU,
                    Sra => I::I32ShrS,
                    Or => I::I32Or,
                    _ => I::I32And,
                });
                self.set_int(rd, h);
            }
            MulDiv => {
                self.muldiv(imm, rs1, rs2);
                self.set_int(rd, h);
            }
            YMv => {
                if bit(rd) == 0 {
                } else if rs1 == 0 {
                    self.c.i32(0);
                    self.set_int(rd, h);
                } else {
                    let s = self.regs[rs1];
                    self.copy(s.a, g.a);
                    self.copy(s.m, g.m);
                    self.copy(s.t, g.t);
                    self.copy_reach(rs1, rd, h);
                    self.wrote(rd);
                }
            }
            YAddi | YAdd => {
                if bit(rd) == 0 {
                    return;
                }
                self.addr(rs1);
                if op.kind == YAddi { self.c.i32(imm) } else { self.addr(rs2) }
                self.c.op(I::I32Add);
                self.moved(op, off, h);
            }
            Rvy if quick(op) == Some(Quick::Addr) => {
                self.addr(rs2);
                self.moved(op, off, h);
            }
            Rvy if quick(op) == Some(Quick::Eq) => {
                let zero = Reg { a: NOWHERE, ..self.regs[0] };
                let of = |r: usize, w: &Self| if r == 0 { zero } else { w.regs[r] };
                let (s, o) = (of(rs1, self), of(rs2, self));
                for (i, (x, y)) in [(s.a, o.a), (s.m, o.m), (s.t, o.t)].into_iter().enumerate() {
                    self.c.get(x);
                    if y == NOWHERE { self.c.i32(0) } else { self.c.get(y) }
                    self.c.op(I::I32Eq);
                    if i > 0 {
                        self.c.op(I::I32And);
                    }
                }
                self.set_int(rd, h);
            }
            Rvy if matches!(quick(op), Some(Quick::Base | Quick::Len)) && h.now.int & bit(rs1) == 0 => {
                let s = self.regs[rs1];
                // That of everything does not fit.
                self.c.get(s.l);
                self.c.i64(1);
                self.c.op(I::I64Sub);
                self.c.i64(0xffff_ffff);
                self.c.op(I::I64LtU);
                self.c.start_if();
                self.c.get(if quick(op) == Some(Quick::Len) { s.l } else { s.b });
                if quick(op) == Some(Quick::Len) {
                    self.c.op(I::I32WrapI64);
                }
                self.set_int(rd, h);
                self.c.op(I::Else);
                self.one(op, off, h);
                self.c.op(I::End);
            }
            Rvy if matches!(quick(op), Some(Quick::Bounds(_))) && h.now.int & bit(rs1) == 0 => {
                let Some(Quick::Bounds(len)) = quick(op) else { unreachable!() };
                let s = self.regs[rs1];
                self.copy(s.a, self.va);
                self.inside(s, len);
                self.c.start_if();
                self.copy(s.a, g.a);
                self.c.get(s.m);
                self.c.i32(!cap::BOUNDS_MASK);
                self.c.op(I::I32And);
                self.c.i32(cap::META_EF | (len >> 8) * cap::META_LE);
                self.c.op(I::I32Or);
                self.c.get(self.va);
                self.c.i32(len);
                self.c.op(I::I32Add);
                self.c.i32(0xff);
                self.c.op(I::I32And);
                self.c.i32(10);
                self.c.ops(&[I::I32Shl, I::I32Or]);
                self.c.get(self.va);
                self.c.i32(0x3ff);
                self.c.ops(&[I::I32And, I::I32Or]);
                self.c.set(g.m);
                self.c.i32(1);
                self.c.set(g.t);
                if self.bases & bit(rd) != 0 {
                    self.copy(self.va, g.b);
                    self.copy(s.p, g.p);
                    self.c.i64(len as u64);
                    self.c.set(g.l);
                }
                self.wrote(rd);
                self.c.op(I::Else);
                self.one(op, off, h);
                if self.bases & bit(rd) != 0 {
                    self.recall(rd);
                }
                self.c.op(I::End);
                h.checked[rd] = h.checked[rs1];
            }
            Amo | AmoY | Rvy => {
                self.one(op, off, h);
                if matches!(quick(op), Some(Quick::Bounds(_))) && self.bases & bit(rd) != 0 {
                    self.recall(rd);
                }
                h.checked[rd & 31] = 0;
            }
            AuipcX | System | Illegal => self.leave_before(off, h),
        }
    }

    /// Pops an address, and gives rd what is in rs1 with that.
    fn moved(&mut self, op: &Op, off: u32, h: &mut Here) {
        let (rd, rs1) = (op.rd(), op.rs1());
        let (g, s) = (self.regs[rd], self.regs[rs1]);
        if rs1 == 0 || h.now.int & bit(rs1) != 0 {
            self.set_int(rd, h);
            if self.bases & bit(rd) != 0 {
                self.c.i64(0);
                self.c.set(g.l);
            }
            return;
        }
        self.c.set(self.va);
        // Inside its bounds, or not a capability at all.
        self.inside(s, 1);
        self.c.get(s.t);
        self.c.ops(&[I::I32Eqz, I::I32Or]);
        self.c.start_if();
        self.copy(self.va, g.a);
        self.copy(s.m, g.m);
        self.copy(s.t, g.t);
        self.wrote(rd);
        self.c.op(I::Else);
        self.one(op, off, h);
        if op.kind != Kind::Rvy {
            self.renewed(rs1);
        }
        self.c.op(I::End);
        // If it still has its tag, it still has its bounds.
        self.copy_reach(rs1, rd, h);
        if self.bases & bit(rd) != 0 {
            self.c.get(g.l);
            self.c.i64(0);
            self.c.get(g.t);
            self.c.op(I::Select);
            self.c.set(g.l);
        }
    }

    /// Pushes whether an address relative to the page is inside PCC, unless that is certain.
    /// Returns whether it is not.
    fn in_pcc(&mut self, to: u32) -> bool {
        if self.r.pages.iter().any(|p| p.0 == to & !0xfff) {
            return false;
        }
        self.pc(to);
        self.c.set(self.va);
        self.inside(self.pcc, 1);
        true
    }
    /// Sets a link register.
    fn link(&mut self, rd: usize, to: u32, h: &mut Here) {
        if bit(rd) == 0 {
            return;
        }
        let g = self.regs[rd];
        self.pc(to);
        self.c.set(g.a);
        self.c.get(self.pcc.m);
        self.c.i32(META_CT);
        self.c.op(I::I32Or);
        self.c.set(g.m);
        self.c.i32(1);
        self.c.set(g.t);
        h.checked[rd] = 0;
        self.wrote(rd);
    }

    /// A load or a store at `at`, or in a group, by its distance from the lowest offset and
    /// with the size of the largest.
    fn plain(&mut self, op: &Op, a: &Access, group: Option<(u32, u32)>, h: &mut Here) {
        let (rd, rs2) = (op.rd(), op.rs2());
        let (at, by) = group.map_or((self.at, 0), |g| (self.group, g.0));
        let ram = self.map.ram + by;
        // Pushes an eighth of where it is, and gives what is missing from that.
        let tag = |w: &mut Self| match group {
            Some((by, 8)) => {
                w.c.get(w.eighth);
                by >> 3
            }
            _ => {
                w.c.get(at);
                if by != 0 {
                    w.c.i32(by);
                    w.c.op(I::I32Add);
                }
                w.c.i32(3);
                w.c.op(I::I32ShrU);
                0
            }
        };
        if !a.load {
            self.c.get(at);
            self.addr(rs2);
            if a.size == 8 {
                self.c.op(I::I64ExtendI32U);
                if rs2 != 0 {
                    self.c.get(self.regs[rs2].m);
                    self.c.op(I::I64ExtendI32U);
                    self.c.i64(32);
                    self.c.ops(&[I::I64Shl, I::I64Or]);
                }
            }
            self.c.mem(a.m, ram);
            let more = tag(self);
            if a.size == 8 && rs2 != 0 { self.c.get(self.regs[rs2].t) } else { self.c.i32(0) }
            self.c.mem(Mem::I32Store8, self.map.tags + more);
        } else if bit(rd) == 0 {
            // Nothing to see here.
        } else if a.size == 8 {
            let g = self.regs[rd];
            self.c.get(at);
            self.c.mem(Mem::I32Load, ram);
            self.c.set(g.a);
            self.c.get(at);
            self.c.mem(Mem::I32Load, ram + 4);
            self.c.set(g.m);
            let more = tag(self);
            self.c.mem(Mem::I32Load8U, self.map.tags + more);
            self.c.set(g.t);
            h.checked[rd] = 0;
            self.wrote(rd);
        } else {
            self.c.get(at);
            self.c.mem(a.m, ram);
            self.set_int(rd, h);
        }
    }

    /// Pushes a result of M.
    fn muldiv(&mut self, f3: u32, rs1: usize, rs2: usize) {
        if f3 == 0 {
            self.addr(rs1);
            self.addr(rs2);
            return self.c.op(I::I32Mul);
        }
        if f3 < 4 {
            self.addr(rs1);
            self.c.op(if f3 == 3 { I::I64ExtendI32U } else { I::I64ExtendI32S });
            self.addr(rs2);
            self.c.op(if f3 == 1 { I::I64ExtendI32S } else { I::I64ExtendI32U });
            self.c.op(I::I64Mul);
            self.c.i64(32);
            self.c.ops(&[I::I64ShrU, I::I32WrapI64]);
            return;
        }
        // Division by 0 gives all ones, or the dividend as the remainder. That of the
        // smallest integer by -1 overflows. WebAssembly traps for the first, and for the
        // second when dividing.
        let signed = f3 & 1 == 0;
        let (a, b) = (self.va, self.at);
        self.addr(rs1);
        self.c.set(a);
        self.addr(rs2);
        self.c.set(b);
        let done = self.c.block();
        self.c.get(b);
        self.c.op(I::I32Eqz);
        self.c.start_if();
        if f3 < 6 {
            self.c.i32(!0);
            self.c.set(a);
        }
        self.c.br(done);
        self.c.op(I::End);
        if f3 == 4 {
            self.c.get(b);
            self.c.i32(!0);
            self.c.op(I::I32Eq);
            self.c.start_if();
            self.c.i32(0);
            self.c.get(a);
            self.c.op(I::I32Sub);
            self.c.set(a);
            self.c.br(done);
            self.c.op(I::End);
        }
        self.c.get(a);
        self.c.get(b);
        self.c.op(match (f3 < 6, signed) {
            (true, true) => I::I32DivS,
            (true, false) => I::I32DivU,
            (false, true) => I::I32RemS,
            (false, false) => I::I32RemU,
        });
        self.c.set(a);
        self.c.op(I::End);
        self.c.get(a);
    }
}
