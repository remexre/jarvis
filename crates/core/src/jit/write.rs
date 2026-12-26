//! Turns a region into a function of WebAssembly.
//!
//! The function has the guest's registers in locals. A register `r` that some instruction
//! uses as a capability has its address, metadata and tag in `a`, `m` and `t`. What that
//! capability can reach is kept apart: `b` and `l` are the base and length. `l` is -1 if there
//! is none that can be used.
//!
//! Browsers take a while to optimize code, and until then this is no faster than the
//! interpreter. So what counts most here is that there is little of it. What happens rarely
//! is left to the host as soon as possible, and what happens a lot but takes many
//! instructions is a function of its own.

use super::region::{Bb, Last, Region, To};
use super::uses::{access, bit, each, quick, uses, Access, Group, Quick, Regs, Uses};
use super::{ENTRY, ONE_CALL, WARM};
use crate::cap::{self, perm, Cap, Reach, AP_SHIFT, META_CT, META_EF};
use crate::decode::{Jump, Kind, Op, JUMPS};
use crate::mmu::Tlb;
use crate::wasm::{Code, Func, Mem, Type, I, I32, I64};
use std::mem::{offset_of, size_of};
use std::rc::Rc;

/// Where things are in the host's memory.
#[derive(Clone, Copy)]
pub struct Map {
    pub x: u32,
    pub pcc: u32,
    pub pcc_reach: u32,
    /// The permissions of each AP field.
    pub ap: [u32; 32],
    /// See [`super::State`].
    pub stamp: u32,
    pub key: u32,
    pub before: u32,
    pub valid: u32,
    pub sites: u32,
    pub jumps: u32,
    pub tlb_key: u32,
    pub tlb_load: u32,
    pub tlb_store: u32,
    pub ram: u32,
    pub tags: u32,
    /// The index in the table of what would be function 0.
    pub table: u32,
}

// The functions that a module imports, by number.
const ONE: u32 = 0;
const WITHIN: u32 = 1;
const INTERP: u32 = 2;
const COME_IN: u32 = 3;
const SETTLE: u32 = 4;
const RECALL: u32 = 5;
const RESOLVE: u32 = 6;
pub const IMPORTS: [Type; 7] = [
    (&[I64], &[I32]),
    (&[I32; 2], &[I32]),
    (&[I32; 3], &[I32]),
    (&[I32; 4], &[I32]),
    (&[], &[]),
    (&[I32; 4], &[I64]),
    (&[I32; 4], &[I32]),
];
/// The number of the module's first own function and type.
const OWN: u32 = IMPORTS.len() as u32;
/// The types that those have: the guest's functions and `jumper`, and `reach`.
pub const TYPES: [Type; 2] = [(&[I32; 3], &[I32]), (&[I32; 4], &[I32, I64])];

const NOWHERE: u32 = u32::MAX;

/// The locals of one register, those that it has.
#[derive(Clone, Copy)]
struct Reg {
    a: u32,
    m: u32,
    t: u32,
    b: u32,
    l: u32,
}

/// What is known about registers where a block starts.
#[derive(Clone, Copy, PartialEq)]
struct Known {
    /// They may have been written since the function was entered, and are not in memory yet.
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
    const NOTHING: Known = Known { dirty: 0, int: 0, a: 0, all: 0, near: 0 };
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

// The parameters: how many steps are left, how to enter it, and where the page is that it
// starts on. The last function of a module gets the address to call instead of that.
const STEPS: u32 = 0;
const HOW: u32 = 1;
const PAGE: u32 = 2;

/// Ways to leave. The first two have pc in `va`. The others have what `packed` makes there.
#[derive(Clone, Copy, PartialEq)]
enum Exit {
    /// To an address on one of the function's pages, or one that PCC is known to allow.
    Plain,
    /// To any other.
    Far,
    /// pc is at an instruction that the interpreter has to do.
    Before,
    /// The instruction at pc was the last one, which the host has done, and has to be settled.
    Within,
    /// There are not enough steps left to go on.
    Short,
}
const EXITS: [Exit; 5] = [Exit::Plain, Exit::Far, Exit::Before, Exit::Within, Exit::Short];

/// An address relative to the page, and a small number of steps to give back.
fn packed(off: u32, steps: u32) -> u32 {
    assert!(steps < 256 && (off << 8) as i32 >> 8 == off as i32);
    off << 8 | steps
}

/// The state inside a block.
#[derive(Clone)]
struct Here {
    now: Known,
    /// Registers that this block has made dirty, in order, and the labels to leave from
    /// with that many of them.
    added: Vec<usize>,
    exits: Vec<u32>,
    /// Permissions that a register has been found to have.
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

/// What is left to write. Regions can be deep, so this is not done by recursion.
enum Todo {
    Tree(usize),
    End,
    Go(usize, To, Rc<Here>),
    /// Goes to the block that starts at `va`, of some that are in order.
    Switch(usize, Vec<usize>, Rc<Here>),
    /// Goes on at `va` for good.
    Tail,
    /// Has the interpreter do an instruction.
    Before(u32, Rc<Here>),
    Jump(Op, u32, Rc<Here>),
    /// The ends of a block, if registers stay in locals.
    Exits(usize, Rc<Here>),
}

const CAP: u32 = size_of::<Cap>() as u32;

pub struct Writer<'a> {
    r: &'a Region,
    map: Map,
    /// The number of the function.
    n: u32,
    /// Its pages, by how far they are from the first.
    pages: &'a [u32],
    /// The function that starts at an address relative to the page, if there is one now.
    callee: &'a dyn Fn(u32) -> Option<u32>,
    /// Which one of the module looks for one later.
    jumper: u32,
    next_site: &'a mut u32,
    c: Code,
    locals: Vec<(u32, u8)>,
    next_local: u32,
    regs: [Reg; 32],
    known: Vec<Known>,
    preds: Vec<Vec<usize>>,
    todo: Vec<Todo>,
    /// Blocks that need a label because they are jumped forward to, and their labels, as
    /// [`Code::block`] gives them.
    merges: Vec<bool>,
    labels: Vec<u32>,
    /// Registers with `m` and `t`, and with `b` and `l`.
    full: Regs,
    bases: Regs,
    /// Whether registers stay in locals until the function is left. That is for small loops:
    /// it takes more code, and more work on the way in and out. If not, they are stored when
    /// they are written, and loaded when they are read first.
    keep: bool,
    /// Where to leave from if not, by [`Exit`].
    exits: [u32; EXITS.len()],
    /// Whether something does.
    leaves: [bool; EXITS.len()],
    /// Whether it accesses memory, and what `Tlb::find` ors into its key.
    access: bool,
    key: u32,
    /// The same as for a register, for PCC.
    pcc: Reg,
    /// Scratch: an address, and an index or offset.
    va: u32,
    at: u32,
    /// For a group of accesses: where its lowest offset is in RAM, and an eighth of that.
    group: u32,
    eighth: u32,
}

impl<'a> Writer<'a> {
    pub fn new(
        r: &'a Region,
        map: Map,
        n: u32,
        pages: &'a [u32],
        callee: &'a dyn Fn(u32) -> Option<u32>,
        jumper: u32,
        next_site: &'a mut u32,
    ) -> Self {
        let none = Reg { a: NOWHERE, m: NOWHERE, t: NOWHERE, b: NOWHERE, l: NOWHERE };
        let len = r.bbs.len();
        let preds = r.preds();
        let mut merges: Vec<bool> =
            (0..len).map(|y| preds[y].iter().filter(|&&p| p < y).count() > 1).collect();
        for &y in r.bbs.iter().flat_map(|b| &b.inward) {
            merges[y] = true;
        }
        Writer {
            r,
            map,
            n,
            pages,
            callee,
            jumper: OWN + jumper,
            next_site,
            c: Code::default(),
            locals: vec![],
            next_local: 3,
            regs: [none; 32],
            known: vec![],
            preds,
            todo: vec![],
            merges,
            labels: vec![0; len],
            full: 0,
            bases: 0,
            keep: false,
            exits: [0; EXITS.len()],
            leaves: [false; EXITS.len()],
            access: false,
            key: 0,
            pcc: none,
            va: 0,
            at: 0,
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

    /// The registers that an instruction needs to know the reach of, in a local.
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
                let out = bb.succs().into_iter().fold(0, |l, s| l | live[s]);
                let l = bb.ops.iter().rev().fold(out, |l, (op, _)| l & !uses(op).def | need(op));
                changed |= l != live[i];
                live[i] = l;
            }
            if !changed {
                return live[0];
            }
        }
    }

    pub fn write(mut self) -> Func {
        let r = self.r;
        let loops = (0..r.bbs.len()).any(|b| self.preds[b].iter().any(|&p| p >= b));
        // Calls that it does not go on after are ways out like others.
        let calls = r.bbs.iter().any(|b| matches!(b.last, Last::Call(_, Some(_)) | Last::CallReg(Some(_)) | Last::Switch(_)));
        self.keep = loops && !calls && r.bbs.iter().map(|b| b.ops.len()).sum::<usize>() <= 500;
        let load = self.registers();
        let warm = self.c.start_loop();
        let warms = self.c.block();
        self.enter(load, warms);
        // If registers stay in locals, all ways out share one.
        let exits = if self.keep { 1 } else { EXITS.len() };
        for e in &mut self.exits[..exits] {
            *e = self.c.block();
        }
        self.todo.push(Todo::Tree(0));
        while let Some(t) = self.todo.pop() {
            self.next(t);
        }
        if self.keep {
            self.c.op(I::End);
            self.leave_as_told();
        } else {
            for e in EXITS.into_iter().rev() {
                self.c.op(I::End);
                if self.leaves[e as usize] {
                    self.leave(e);
                }
            }
        }
        // Every way has left by now.
        self.c.op(I::Unreachable);
        self.c.op(I::End);
        // See WARM.
        self.c.get(STEPS);
        self.c.i32(!0);
        self.c.op(I::I32Add);
        self.c.tee(STEPS);
        self.c.br_if(warm);
        self.c.op(I::End);
        self.finish();
        self.c.op(I::Unreachable);
        Func { ty: 0, locals: self.locals, code: self.c }
    }

    /// Finds out which registers need which locals, and what is known where. Returns the
    /// registers to load on the way in, and those to recall.
    fn registers(&mut self) -> (Regs, Regs) {
        let mut addr = 0;
        let mut moves = vec![];
        let mut pcc = false;
        for (op, _) in self.r.bbs.iter().flat_map(|bb| &bb.ops) {
            let u = uses(op);
            addr |= u.addr | u.def;
            self.full |= u.full | if self.keep || !u.int { u.def } else { 0 };
            self.bases |= u.base;
            self.access |= u.base != 0;
            if matches!(op.kind, Kind::YMv | Kind::YAddi | Kind::YAdd)
                || matches!(quick(op), Some(Quick::Bounds(_) | Quick::Addr))
            {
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
            self.known = vec![Known { dirty: 0, int: !0, a: !0, all: !0, near: !0 }; self.r.bbs.len()];
            self.known[0] = Known { dirty: 0, int: 0, a: load, all: load & self.full, near: recall };
            loop {
                let mut changed = false;
                for (i, bb) in self.r.bbs.iter().enumerate() {
                    let out = bb.ops.iter().fold(self.known[i], |k, (op, _)| self.after(k, op));
                    let out = if bb.calls() { Known::NOTHING } else { out };
                    let on = bb.succs().into_iter().map(|s| (s, out));
                    for (s, out) in on.chain(bb.inward.iter().map(|&s| (s, Known::NOTHING))) {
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
        }
        [self.va, self.at, self.group, self.eighth] = [(); 4].map(|_| self.local(I32));
        if pcc {
            [self.pcc.m, self.pcc.b] = [(); 2].map(|_| self.local(I32));
        }
        for r in each(self.bases) {
            self.regs[r].l = self.local(I64);
        }
        [self.key, self.pcc.l] = [(); 2].map(|_| self.local(I64));
        (load, recall)
    }

    /// The way in.
    fn enter(&mut self, (load, recall): (Regs, Regs), warms: u32) {
        let map = self.map;
        // May there be another call, and is this the same code as when it was compiled?
        self.c.get(HOW);
        self.c.i32(ONE_CALL);
        self.c.op(I::I32LtU);
        let valid = map.valid + 8 * self.n;
        self.fetch(Mem::I32Load, valid);
        self.fetch(Mem::I32Load, map.stamp);
        self.c.ops(&[I::I32Xor, I::I32Or]);
        self.fetch(Mem::I32Load, valid + 4);
        self.c.get(PAGE);
        self.c.ops(&[I::I32Xor, I::I32Or]);
        self.c.hint(false);
        self.c.start_if();
        self.c.get(HOW);
        self.c.i32(WARM);
        self.c.op(I::I32Eq);
        self.c.br_if(warms);
        self.c.i32(self.n);
        self.c.get(PAGE);
        self.c.get(HOW);
        self.c.i32(self.r.bbs[0].start);
        self.c.call(COME_IN);
        self.c.op(I::I32Eqz);
        self.c.start_if();
        self.finish();
        self.c.op(I::End);
        self.c.op(I::End);
        self.load_key();
        if self.pcc.m != NOWHERE {
            self.fetch(Mem::I32Load, map.pcc + offset_of!(Cap, meta) as u32);
            self.c.set(self.pcc.m);
            self.fetch(Mem::I32Load, map.pcc_reach + Reach::BASE as u32);
            self.c.set(self.pcc.b);
            self.fetch(Mem::I64Load, map.pcc_reach + Reach::LEN as u32);
            self.c.set(self.pcc.l);
        }
        for r in each(load) {
            self.reload(r);
        }
        for r in each(recall) {
            self.recall(r);
        }
    }
    fn load_key(&mut self) {
        if self.access {
            self.fetch(Mem::I64Load, self.map.tlb_key);
            self.c.set(self.key);
        }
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
    /// Works out what a register reaches, with the capability that is in it now.
    fn recall(&mut self, r: usize) {
        let g = self.regs[r];
        self.c.get(g.a);
        self.c.get(g.m);
        self.c.get(g.t);
        // The first one is for the host to return the base.
        self.c.i32(*self.next_site % (SITES - 1) + 1);
        *self.next_site += 1;
        self.c.call(self.jumper + 1);
        self.c.set(g.l);
        self.c.set(g.b);
    }
    /// Pops a condition that is hardly ever true, and leaves for a label if it is.
    fn unlikely(&mut self, to: u32) {
        unlikely(&mut self.c, to);
    }

    /// Pushes what is in the host's memory at an address.
    fn fetch(&mut self, m: Mem, at: u32) {
        self.c.i32(0);
        self.c.mem(m, at);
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

    fn next(&mut self, t: Todo) {
        match t {
            Todo::Tree(x) => self.tree(x),
            Todo::End => self.c.op(I::End),
            Todo::Go(from, to, h) => self.go(from, to, &h),
            Todo::Switch(x, to, h) => self.switch(x, to, h),
            Todo::Tail => {
                self.call_jumper();
                self.c.op(I::Return);
            }
            Todo::Before(off, h) => self.leave_before(off, &h),
            Todo::Jump(op, off, h) => self.jump(&op, off, &h),
            Todo::Exits(x, h) => {
                for i in (0..h.added.len()).rev() {
                    self.c.op(I::End);
                    self.spill(h.added[i]);
                }
                self.c.op(I::End);
                for r in each(self.known[x].dirty) {
                    self.spill(r);
                }
                self.c.br(self.exits[0]);
            }
        }
    }
    /// Has something written next, in order.
    fn then(&mut self, list: Vec<Todo>) {
        self.todo.extend(list.into_iter().rev());
    }

    /// Writes a block and those that it dominates. This is the way of "Beyond Relooper",
    /// Ramsey 2022.
    fn tree(&mut self, x: usize) {
        let is_loop = self.preds[x].iter().any(|&p| p >= x);
        if is_loop {
            self.labels[x] = self.c.start_loop();
            self.then(vec![Todo::End]);
        }
        let r = self.r;
        let merges = (x + 1..r.bbs.len()).filter(|&y| r.idom[y] == x && self.merges[y]);
        let merges: Vec<usize> = merges.collect();
        for &y in merges.iter().rev() {
            // A loop that is also jumped forward to has another label inside.
            self.labels[y] = self.c.block();
            self.then(vec![Todo::End, Todo::Tree(y)]);
        }
        self.body(x);
    }
    fn go(&mut self, from: usize, to: To, h: &Here) {
        match to {
            To::In(y) if y <= from || self.merges[y] => self.c.br(self.labels[y]),
            To::In(y) => self.then(vec![Todo::Tree(y)]),
            To::Out(off) => {
                if !self.keep {
                    if let Some(f) = (self.callee)(off) {
                        self.call_func(off, f);
                        return self.c.op(I::Return);
                    }
                }
                self.out(off, h);
            }
        }
    }
    /// Leaves for an address.
    fn out(&mut self, off: u32, h: &Here) {
        self.leave_to(off, if self.has(off) { Exit::Plain } else { Exit::Far }, h);
    }
    fn leave_to(&mut self, off: u32, how: Exit, h: &Here) {
        self.pc(off);
        self.c.set(self.va);
        self.exit(how, h);
    }
    /// Whether an address is on one of its pages, which are all inside PCC.
    fn has(&self, off: u32) -> bool {
        self.pages.contains(&(off & !0xfff))
    }

    /// Calls a function that starts at an address. This is through the table, since it may be
    /// replaced by a better one.
    fn call_func(&mut self, off: u32, n: u32) {
        self.c.get(STEPS);
        self.less_depth();
        self.pc(off & !0xfff);
        self.c.i32(self.map.table + n);
        self.c.call_indirect(OWN);
    }
    /// Calls what is at `va`.
    fn call_jumper(&mut self) {
        self.c.get(STEPS);
        self.less_depth();
        self.c.get(self.va);
        self.c.call(self.jumper);
    }
    fn less_depth(&mut self) {
        self.c.get(HOW);
        self.c.i32(ONE_CALL);
        self.c.op(I::I32Sub);
    }
    /// After a call that returns to `off`, whose result is on the stack: goes on at `ret`, or
    /// leaves. If pc is somewhere else, the interpreter goes on until it is there, or gives
    /// up. What it does on the way may be anything, so registers are in memory from here on.
    fn back(&mut self, off: u32, ret: Option<usize>) {
        if ret.is_none() {
            return self.c.op(I::Return);
        }
        self.c.set(STEPS);
        self.fetch(Mem::I32Load, self.map.pcc);
        self.pc(off);
        self.c.op(I::I32Ne);
        self.c.hint(false);
        self.c.start_if();
        self.c.get(STEPS);
        self.pc(off);
        self.c.get(HOW);
        self.c.call(INTERP);
        self.c.set(STEPS);
        // It is there, or pc is odd.
        self.fetch(Mem::I32Load, self.map.pcc);
        self.c.i32(1);
        self.c.op(I::I32And);
        self.c.start_if();
        self.finish();
        self.c.op(I::End);
        self.c.op(I::End);
        self.load_key();
    }

    /// Checks a jump to a register, and leaves where it goes in `va`: that is inside PCC. If
    /// something is odd, goes to `other`.
    fn target(&mut self, op: &Op, other: u32) {
        let (s, imm) = (self.regs[op.rs1()], op.imm);
        self.c.get(s.t);
        self.c.op(I::I32Eqz);
        self.unlikely(other);
        self.c.get(s.m);
        if imm == 0 {
            self.c.i32(!META_CT);
            self.c.op(I::I32And);
        }
        self.c.get(self.pcc.m);
        self.c.op(I::I32Ne);
        self.unlikely(other);
        self.copy(s.a, self.va);
        self.inside(self.pcc, 1);
        self.c.op(I::I32Eqz);
        self.unlikely(other);
        if imm == 0 {
            // Only without the lowest bit does it unseal.
            self.c.get(self.va);
            self.c.i32(1);
            self.c.op(I::I32And);
            self.unlikely(other);
        } else {
            self.c.get(self.va);
            self.c.i32(imm);
            self.c.op(I::I32Add);
            self.c.i32(!1);
            self.c.op(I::I32And);
            self.c.set(self.va);
            self.inside(self.pcc, 1);
            self.c.op(I::I32Eqz);
            self.unlikely(other);
        }
    }

    /// Pushes an address relative to the page.
    fn pc(&mut self, off: u32) {
        self.c.get(PAGE);
        if off != 0 {
            self.c.i32(off);
            self.c.op(I::I32Add);
        }
    }
    /// Stores `va` as pc.
    fn set_pc(&mut self) {
        self.c.i32(0);
        self.c.get(self.va);
        self.c.mem(Mem::I32Store, self.map.pcc + offset_of!(Cap, addr) as u32);
    }

    /// Writes a block without the ones after it.
    fn body(&mut self, x: usize) {
        let r = self.r;
        let bb = &r.bbs[x];
        let mut h = Here {
            now: self.known[x],
            added: vec![],
            exits: vec![],
            checked: [0; 32],
            n: bb.ops.len() as u32,
            k: 0,
        };
        self.ways_in(x);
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
        }
        if r.counts[x] {
            self.c.get(STEPS);
            self.c.i32(r.steps[x]);
            self.c.op(I::I32LtU);
            self.c.hint(false);
            self.c.start_if();
            self.leave_at(bb.start, 0, Exit::Short, &h);
            self.c.op(I::End);
        }
        self.steps(h.n.wrapping_neg());
        let mut until = 0;
        for (i, &(op, off)) in bb.ops.iter().enumerate() {
            if i < until {
                continue;
            }
            self.need(&op, &h.now);
            if i + 1 == bb.ops.len() && op.kind == Kind::Jalr && !matches!(bb.last, Last::Go(_) | Last::Call(..)) {
                break;
            }
            let plain = access(&op).is_some() && op.rs1() != 0 && h.now.int & bit(op.rs1()) == 0;
            if let Some(g) = Some(()).filter(|_| plain).and_then(|_| Group::new(&bb.ops[i..])) {
                self.group(&bb.ops[i..][..g.n], &g, &mut h);
                until = i + g.n;
                continue;
            }
            if op.kind == Kind::Jalr {
                // To what AUIPC has just made from pc: that is inside PCC, or it has left.
                self.link(op.rd(), off + op.len(), &mut h);
            } else {
                self.op(&op, off, &mut h);
            }
            h.now = self.after(h.now, &op);
            h.k += 1;
        }
        self.last(x, bb, h);
    }

    /// Goes on to the block that the function is entered at, if there is one, and that can be
    /// reached from here.
    fn ways_in(&mut self, x: usize) {
        if let Some(ways) = self.r.ways.get(&x) {
            self.c.get(HOW);
            self.c.i32(ENTRY);
            self.c.op(I::I32And);
            self.c.tee(self.at);
            self.c.hint(false);
            let none = self.c.start_if();
            let to: Vec<u32> = ways.iter().map(|w| w.map_or(none, |y| self.labels[y])).collect();
            self.c.get(self.at);
            self.c.br_table(&to, none);
            self.c.op(I::End);
        }
        if x != 0 && self.r.entries.contains(&x) {
            self.c.get(HOW);
            self.c.i32(!ENTRY);
            self.c.op(I::I32And);
            self.c.set(HOW);
        }
    }

    /// Writes how a block goes on.
    fn last(&mut self, x: usize, bb: &Bb, h: Here) {
        let Some(&(op, off)) = bb.ops.last() else {
            let Last::Go(to) = bb.last else { unreachable!("no instruction jumps") };
            let h = Rc::new(h);
            if self.keep {
                self.then(vec![Todo::Exits(x, h.clone())]);
            }
            return self.then(vec![Todo::Go(x, to, h)]);
        };
        let after = off + op.len();
        // After the last instruction, if that was a jump to a register that has not been
        // written.
        let done = Rc::new(Here { now: self.after(h.now, &op), ..h.clone() });
        let h = Rc::new(h);
        if self.keep {
            self.then(vec![Todo::Exits(x, h.clone())]);
        }
        match &bb.last {
            Last::Go(to) => self.then(vec![Todo::Go(x, *to, h)]),
            Last::Branch(yes, no) => {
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
                self.then(vec![Todo::Go(x, *yes, h.clone()), Todo::End, Todo::Go(x, *no, h)]);
            }
            Last::Call(to, _) if self.keep => self.out(*to, &h),
            Last::Call(to, ret) => {
                if let Some(f) = (self.callee)(*to) {
                    self.call_func(*to, f);
                } else {
                    self.pc(*to);
                    self.c.set(self.va);
                    self.call_jumper();
                }
                self.back(after, *ret);
                self.then(ret.map(|r| Todo::Go(x, To::In(r), h)).into_iter().collect());
            }
            Last::CallReg(ret) if !self.keep => {
                let other = self.c.block();
                self.target(&op, other);
                self.link(op.rd(), after, &mut (*h).clone());
                self.call_jumper();
                self.back(after, *ret);
                let go = ret.map(|r| Todo::Go(x, To::In(r), done));
                self.then(go.into_iter().chain([Todo::End, Todo::Before(off, h)]).collect());
            }
            Last::Switch(to) if !self.keep => {
                let other = self.c.block();
                self.target(&op, other);
                let mut to = to.clone();
                to.sort_by_key(|&t| self.r.bbs[t].start as i32);
                let switch = Todo::Switch(x, to, done);
                self.then(vec![switch, Todo::Tail, Todo::End, Todo::Before(off, h)]);
            }
            Last::Jalr | Last::CallReg(_) | Last::Switch(_) => self.jump(&op, off, &h),
            Last::Return(to) => {
                let other = self.c.block();
                let s = self.regs[op.rs1()];
                self.c.get(s.a);
                self.pc(self.r.bbs[*to].start);
                self.c.op(I::I32Ne);
                self.unlikely(other);
                self.c.get(s.m);
                self.c.get(self.pcc.m);
                self.c.i32(META_CT);
                self.c.ops(&[I::I32Or, I::I32Ne]);
                self.unlikely(other);
                self.c.get(s.t);
                self.c.op(I::I32Eqz);
                self.unlikely(other);
                self.then(vec![Todo::Go(x, To::In(*to), h.clone()), Todo::End, Todo::Jump(op, off, h)]);
            }
        }
    }
    fn switch(&mut self, x: usize, mut to: Vec<usize>, h: Rc<Here>) {
        let at = |w: &mut Self, i: usize| w.r.bbs[i].start;
        if to.len() < 2 {
            let Some(&t) = to.first() else { return };
            self.c.get(self.va);
            let start = at(self, t);
            self.pc(start);
            self.c.op(I::I32Eq);
            self.c.start_if();
            return self.then(vec![Todo::Go(x, To::In(t), h), Todo::End]);
        }
        let high = to.split_off(to.len() / 2);
        self.c.get(self.va);
        self.c.get(PAGE);
        self.c.op(I::I32Sub);
        let start = at(self, high[0]);
        self.c.i32(start);
        self.c.op(I::I32LtS);
        self.c.start_if();
        self.then(vec![Todo::Switch(x, to, h.clone()), Todo::End, Todo::Switch(x, high, h)]);
    }
    /// A jump to a register that leaves the function.
    fn jump(&mut self, op: &Op, off: u32, h: &Here) {
        if op.rs1() == 0 {
            return self.leave_before(off, h);
        }
        let other = self.c.block();
        self.target(op, other);
        let mut h2 = h.clone();
        self.link(op.rd(), off + op.len(), &mut h2);
        h2.now = self.after(h2.now, op);
        self.exit(Exit::Plain, &h2);
        self.c.op(I::End);
        self.leave_before(off, h);
    }

    /// Leaves the function.
    fn exit(&mut self, how: Exit, h: &Here) {
        self.leaves[how as usize] = true;
        if !self.keep {
            return self.c.br(self.exits[how as usize]);
        }
        self.c.i32(how as u32);
        self.c.set(self.at);
        self.c.br(h.exit());
    }
    /// The same for an instruction at `off`, with some steps to give back.
    fn leave_at(&mut self, off: u32, steps: u32, how: Exit, h: &Here) {
        self.steps(steps & !0xff);
        self.c.i32(packed(off, steps & 0xff));
        self.c.set(self.va);
        self.exit(how, h);
    }
    /// The end of the function, for one of the ways to leave.
    fn leave(&mut self, how: Exit) {
        if !matches!(how, Exit::Plain | Exit::Far) {
            self.c.get(STEPS);
            self.c.get(self.va);
            self.c.i32(0xff);
            self.c.ops(&[I::I32And, I::I32Add]);
            self.c.set(STEPS);
            self.c.get(PAGE);
            self.c.get(self.va);
            self.c.i32(8);
            self.c.ops(&[I::I32ShrS, I::I32Add]);
            self.c.set(self.va);
        }
        self.set_pc();
        match how {
            Exit::Plain | Exit::Short => {}
            Exit::Far => self.c.call(SETTLE),
            Exit::Before => {
                self.c.i32(0);
                self.c.i32(1);
                self.c.mem(Mem::I32Store, self.map.before);
            }
            Exit::Within => {
                self.c.get(STEPS);
                self.c.get(HOW);
                self.c.call(WITHIN);
                self.c.set(STEPS);
            }
        }
        self.finish();
    }
    /// The same for the way that `exit` has left in `at`.
    fn leave_as_told(&mut self) {
        for e in EXITS.into_iter().filter(|&e| e != Exit::Plain) {
            self.c.get(self.at);
            self.c.i32(e as u32);
            self.c.op(I::I32Eq);
            self.c.start_if();
            self.leave(e);
            self.c.op(I::End);
        }
        self.leave(Exit::Plain);
    }
    /// Returns, with everything in memory.
    fn finish(&mut self) {
        self.c.get(STEPS);
        self.c.op(I::Return);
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
        self.leave_at(off, h.n - h.k, Exit::Before, h);
    }
    /// Has the interpreter do the instruction, here and now.
    fn one(&mut self, op: &Op, off: u32, h: &Here) {
        for r in each(uses(op).one & h.now.dirty) {
            self.spill(r);
        }
        self.c.i64(op.pack());
        self.c.call(ONE);
        self.c.set(self.at);
        for r in each(uses(op).def) {
            self.reload(r);
        }
        self.c.get(self.at);
        self.c.op(I::I32Eqz);
        self.c.hint(false);
        self.c.start_if();
        self.leave_at(off, h.n - h.k - 1, Exit::Within, h);
        self.c.op(I::End);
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
            self.copy(f.l, t.l);
        }
        h.checked[to & 31] = h.checked[from];
    }

    /// Pushes whether an access of some bytes at `va` is inside what the register reaches. With
    /// none, its end is inside too.
    fn inside(&mut self, g: Reg, size: u32) {
        self.c.get(self.va);
        self.c.get(g.b);
        self.c.ops(&[I::I32Sub, I::I64ExtendI32U]);
        self.c.i64(size as u64);
        self.c.op(I::I64Add);
        self.c.get(g.l);
        self.c.op(I::I64LeS);
    }
    /// Pushes whether a capability has all of some permissions, going by its AP field.
    fn permits(&mut self, g: Reg, need: u32) {
        is_ap(&mut self.c, &self.map, g.m, |p| p & need == need);
    }

    /// Has a group of accesses done.
    fn group(&mut self, ops: &[(Op, u32)], g: &Group, h: &mut Here) {
        let r = ops[0].0.rs1();
        self.check(r, g, ops[0].1, h);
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
            h.k += 1;
        }
    }

    /// Leaves the offset in RAM of an access through a register in `at`, for the instruction
    /// at `off`. If it does not get past the checks here, the host does them all, and if there
    /// is anything about it that is not plain, the interpreter has to do the instruction.
    fn check(&mut self, r: usize, acc: &Group, off: u32, h: &mut Here) {
        let Group { low, range, size, load, need, .. } = *acc;
        let g = self.regs[r];
        let tlb = if load { self.map.tlb_load } else { self.map.tlb_store };
        let done = self.c.block();
        let slow = self.c.block();
        self.c.get(g.a);
        if low != 0 {
            self.c.i32(low);
            self.c.op(I::I32Add);
        }
        self.c.set(self.va);
        self.inside(g, range);
        self.c.op(I::I32Eqz);
        self.unlikely(slow);
        if h.checked[r] & need != need {
            self.permits(g, need);
            self.c.op(I::I32Eqz);
            self.unlikely(slow);
        }
        if range > size {
            // All of it has to be on one page.
            self.c.get(self.va);
            self.c.i32(0xfff);
            self.c.op(I::I32And);
            self.c.i32(0x1000 - range);
            self.c.op(I::I32GtU);
            self.unlikely(slow);
        }
        // As Tlb::find does it.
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
        self.unlikely(slow);
        self.c.get(self.at);
        self.c.mem(Mem::I32Load, tlb + Tlb::OFF as u32);
        self.c.get(self.va);
        self.c.op(I::I32Add);
        self.c.set(self.at);
        self.c.br(done);
        self.c.op(I::End);
        self.c.get(g.a);
        self.c.get(g.m);
        self.c.get(g.t);
        self.c.i32(super::resolve_how(low, range, size, load, need & perm::C != 0));
        self.c.call(RESOLVE);
        self.c.tee(self.at);
        self.c.i32(!0);
        self.c.op(I::I32Ne);
        self.c.hint(true);
        self.c.br_if(done);
        self.leave_before(off, h);
        self.c.op(I::End);
        h.checked[r] |= need;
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
                self.pc(to);
                self.c.set(self.va);
                if !self.has(to) {
                    self.inside(self.pcc, 1);
                    self.c.op(I::I32Eqz);
                    self.c.hint(false);
                    self.c.start_if();
                    self.leave_before(off, h);
                    self.c.op(I::End);
                }
                if bit(rd) != 0 {
                    self.copy(self.va, g.a);
                    self.copy(self.pcc.m, g.m);
                    self.c.i32(1);
                    self.c.set(g.t);
                    if self.bases & bit(rd) != 0 {
                        self.copy(self.pcc.b, g.b);
                        self.copy(self.pcc.l, g.l);
                    }
                    h.checked[rd] = 0;
                    self.wrote(rd);
                }
            }
            Jal => self.link(rd, off + op.len(), h),
            Jalr => unreachable!("only the last one can be a jump"),
            Lb | Lh | Lw | Lbu | Lhu | Ly | Sb | Sh | Sw | Sy => {
                if rs1 == 0 || h.now.int & bit(rs1) != 0 {
                    // It traps, whatever it is.
                    return self.leave_before(off, h);
                }
                let a = access(op).unwrap();
                let acc = Group { n: 1, low: imm, range: a.size, size: a.size, load: a.load, need: a.need };
                self.check(rs1, &acc, off, h);
                self.plain(op, &a, None, h);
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
                if quick(op) == Some(Quick::Len) {
                    // At the end of the address space, it may be only what is left of it.
                    self.c.get(s.b);
                    self.c.op(I::I64ExtendI32U);
                    self.c.get(s.l);
                    self.c.op(I::I64Add);
                    self.c.i64(0xffff_ffff);
                    self.c.ops(&[I::I64LeU, I::I32And]);
                }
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
                self.c.i64(!0);
                self.c.set(g.l);
            }
            return;
        }
        self.c.set(self.va);
        // Inside its bounds or at their end, or not a capability at all.
        self.inside(s, 0);
        self.c.get(s.t);
        self.c.ops(&[I::I32Eqz, I::I32Or]);
        self.c.hint(true);
        self.c.start_if();
        self.copy(self.va, g.a);
        self.copy(s.m, g.m);
        self.copy(s.t, g.t);
        self.wrote(rd);
        self.c.op(I::Else);
        self.one(op, off, h);
        self.c.op(I::End);
        // If it still has its tag, it still has its bounds.
        self.copy_reach(rs1, rd, h);
        if self.bases & bit(rd) != 0 {
            self.c.get(g.l);
            self.c.i64(!0);
            self.c.get(g.t);
            self.c.op(I::Select);
            self.c.set(g.l);
        }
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

/// How many places have a memory of the last capability there. Two may share one.
pub const SITES: u32 = 1 << 17;

/// The last function of a module: it goes to a function that the interpreter has gone to from
/// a jump, or leaves for there. Its last parameter is the address.
pub fn jumper(map: Map) -> Func {
    let mut c = Code::default();
    let (steps, how, pc, j) = (0, 1, 2, 3);
    c.get(pc);
    c.i32((JUMPS as u32 - 1) << 1);
    c.op(I::I32And);
    c.i32(size_of::<Jump>() as u32 / 2);
    c.op(I::I32Mul);
    c.tee(j);
    c.mem(Mem::I32Load, map.jumps + offset_of!(Jump, pc) as u32);
    c.get(pc);
    c.op(I::I32Eq);
    let meta = map.pcc + offset_of!(Cap, meta) as u32;
    for (field, at) in [(offset_of!(Jump, meta), meta), (offset_of!(Jump, key), map.key)] {
        c.get(j);
        c.mem(Mem::I32Load, map.jumps + field as u32);
        c.i32(0);
        c.mem(Mem::I32Load, at);
        c.ops(&[I::I32Eq, I::I32And]);
    }
    c.get(j);
    c.mem(Mem::I32Load, map.jumps + offset_of!(Jump, code.func) as u32);
    c.ops(&[I::I32Eqz, I::I32Eqz, I::I32And]);
    c.start_if();
    // Where it is entered elsewhere than at the start, it takes pc from there.
    c.i32(0);
    c.get(pc);
    c.mem(Mem::I32Store, map.pcc);
    c.get(steps);
    c.get(how);
    c.get(j);
    c.mem(Mem::I32Load, map.jumps + offset_of!(Jump, code.entry) as u32);
    c.op(I::I32Or);
    c.get(pc);
    c.get(j);
    c.mem(Mem::I32Load, map.jumps + offset_of!(Jump, code.by) as u32);
    c.op(I::I32Sub);
    c.get(j);
    c.mem(Mem::I32Load, map.jumps + offset_of!(Jump, code.func) as u32);
    c.i32(map.table);
    c.op(I::I32Add);
    c.call_indirect(OWN);
    c.op(I::Return);
    c.op(I::End);
    c.i32(0);
    c.get(pc);
    c.mem(Mem::I32Store, map.pcc);
    c.call(SETTLE);
    c.get(steps);
    Func { ty: 0, locals: vec![(1, I32)], code: c }
}

/// Pushes whether an AP field is one of some.
fn is_ap(c: &mut Code, map: &Map, m: u32, one_of: impl Fn(u32) -> bool) {
    let mask = map.ap.iter().enumerate().filter(|(_, &p)| one_of(p));
    c.i32(mask.fold(0, |m, (i, _)| m | 1 << i));
    c.get(m);
    c.i32(AP_SHIFT);
    // Only the lowest 5 bits of how far to shift count.
    c.ops(&[I::I32ShrU, I::I32ShrU]);
    c.i32(1);
    c.op(I::I32And);
}
fn unlikely(c: &mut Code, to: u32) {
    c.hint(false);
    c.br_if(to);
}

/// The one after it works out what a capability reaches: from its address, metadata and tag,
/// and one of [`SITES`], the base and the length. The length is -1 if it can't be used. If the
/// exponent is 0, that is a few instructions. If not, the last one in that place mostly had
/// the same metadata, and so the same bounds if this address is inside those.
pub fn reach(map: &Map) -> Func {
    /// Everything that makes a capability one that can't be used, and EF.
    const ODD: u32 = 0x1f << 20 | META_EF;
    let (a, m, t, site, b, x, l) = (0, 1, 2, 3, 4, 5, 6);
    let mut c = Code::default();
    let slow = c.block();
    c.get(t);
    c.op(I::I32Eqz);
    unlikely(&mut c, slow);
    c.get(m);
    c.i32(ODD);
    c.op(I::I32And);
    c.i32(META_EF);
    c.op(I::I32Eq);
    c.start_if();
    is_ap(&mut c, map, m, |p| p & perm::INVALID != 0);
    unlikely(&mut c, slow);
    // At either end of the address space, bounds may wrap around.
    c.get(a);
    c.i32(0x400);
    c.op(I::I32Add);
    c.i32(0x800);
    c.op(I::I32LtU);
    unlikely(&mut c, slow);
    // The base is up to 511 bytes below an address inside, which is looked at below. The
    // length has 9 bits, of which the lower 8 are the difference of T and B.
    c.get(a);
    c.get(a);
    c.get(m);
    c.op(I::I32Sub);
    c.i32(0x3ff);
    c.ops(&[I::I32And, I::I32Sub]);
    c.set(b);
    c.get(m);
    c.i32(10);
    c.op(I::I32ShrU);
    c.tee(x);
    c.get(m);
    c.op(I::I32Sub);
    c.i32(0xff);
    c.op(I::I32And);
    c.get(x);
    c.i32(0x100);
    c.ops(&[I::I32And, I::I32Or, I::I64ExtendI32U]);
    c.set(l);
    c.op(I::Else);
    c.get(site);
    c.i32(4);
    c.op(I::I32Shl);
    c.tee(x);
    c.mem(Mem::I32Load, map.sites);
    c.get(m);
    c.op(I::I32Ne);
    unlikely(&mut c, slow);
    c.get(x);
    c.mem(Mem::I32Load, map.sites + 4);
    c.set(b);
    c.get(x);
    c.mem(Mem::I64Load, map.sites + 8);
    c.set(l);
    c.op(I::End);
    // An address below the base would give other bounds in both cases.
    c.get(a);
    c.get(b);
    c.ops(&[I::I32Sub, I::I64ExtendI32U]);
    c.get(l);
    c.op(I::I64GtS);
    unlikely(&mut c, slow);
    c.get(b);
    c.get(l);
    c.op(I::Return);
    c.op(I::End);
    for p in [a, m, t, site] {
        c.get(p);
    }
    c.call(RECALL);
    c.set(l);
    c.i32(0);
    c.mem(Mem::I32Load, map.sites + 4);
    c.get(l);
    Func { ty: 1, locals: vec![(2, I32), (1, I64)], code: c }
}
