//! What gets compiled as one function of WebAssembly: blocks of the guest's code, and how
//! they follow each other.
//!
//! There are two kinds. A [`Region::function`] is a function of the guest, with all of its
//! blocks that matter, and it can also be entered where one of its calls returns to. A
//! [`Region::around`] is the block that turned out to be hot and those near it, with calls
//! that are inlined, one level deep. That is for loops, and entered at that block only.
//!
//! Addresses are relative to the page of the first block.

use super::uses::{bit, uses};
use crate::decode::{Kind, Op};
use std::collections::{BTreeMap, BTreeSet};

/// The guest's code, by address.
pub trait Source {
    /// The instruction there, unless its page can't be had.
    fn op(&self, off: u32) -> Option<Op>;
    /// Whether a block starts there that has run, or can be expected to.
    fn warm(&self, off: u32) -> bool;
    /// Whether something calls it.
    fn called(&self, off: u32) -> bool;
    /// Where the jump to a register at an address has gone, if it is neither a call nor a
    /// return.
    fn targets(&self, off: u32) -> Vec<u32>;
}

/// Where a block goes on.
#[derive(Clone, Copy, Debug)]
pub enum To {
    /// Another block of the region.
    In(usize),
    /// Out, to an address.
    Out(u32),
}

#[derive(Debug)]
pub enum Last {
    Go(To),
    /// The last instruction is a branch: taken, and not.
    Branch(To, To),
    /// It is a jump to a register, and nobody knows where.
    Jalr,
    /// The same, but where the function was called from is a block of the region.
    Return(usize),
    /// It calls a function, by its address or through a register, which returns to a block.
    Call(u32, Option<usize>),
    CallReg(Option<usize>),
    /// It is a jump to a register, mostly to one of these.
    Switch(Vec<usize>),
}

#[derive(Debug)]
pub struct Bb {
    pub start: u32,
    /// With their addresses.
    pub ops: Vec<(Op, u32)>,
    pub last: Last,
    /// Blocks that are jumped to from here on the way in: see [`Region::ways`].
    pub inward: Vec<usize>,
}

impl Bb {
    /// The blocks that come next, those of `inward` left out.
    pub fn succs(&self) -> Vec<usize> {
        let inside = |t: &To| match *t {
            To::In(i) => Some(i),
            To::Out(_) => None,
        };
        match &self.last {
            Last::Go(a) => inside(a).into_iter().collect(),
            Last::Branch(a, b) => inside(a).into_iter().chain(inside(b)).collect(),
            Last::Jalr => vec![],
            Last::Return(a) => vec![*a],
            Last::Call(_, a) | Last::CallReg(a) => a.iter().copied().collect(),
            Last::Switch(to) => to.clone(),
        }
    }
    /// Whether what comes next is after a call.
    pub fn calls(&self) -> bool {
        matches!(self.last, Last::Call(..) | Last::CallReg(_))
    }
    fn renumber(&mut self, new: impl Fn(usize) -> usize) {
        let fix = |t: &mut To| {
            if let To::In(i) = t {
                *i = new(*i);
            }
        };
        match &mut self.last {
            Last::Go(a) => fix(a),
            Last::Return(a) => *a = new(*a),
            Last::Branch(a, b) => {
                fix(a);
                fix(b);
            }
            Last::Jalr => {}
            Last::Call(_, a) | Last::CallReg(a) => *a = a.map(&new),
            Last::Switch(to) => to.iter_mut().for_each(|a| *a = new(*a)),
        }
        self.inward.iter_mut().for_each(|a| *a = new(*a));
    }
}

/// Whether this is a RET, or like one: RISC-V keeps return addresses in x1 and x5.
fn returns(op: &Op) -> bool {
    op.kind == Kind::Jalr && bit(op.rd()) == 0 && matches!(op.rs1(), 1 | 5)
}

/// Blocks in reverse postorder.
pub struct Region {
    pub bbs: Vec<Bb>,
    /// The immediate dominator of each block.
    pub idom: Vec<usize>,
    /// How many steps it can take from the start of a block to the next one that counts them,
    /// or out.
    pub steps: Vec<u32>,
    /// Whether a block looks at how many steps are left before it starts: where the region is
    /// entered, loops start or calls return to.
    pub counts: Vec<bool>,
    /// Where it can be entered. The first is block 0.
    pub entries: Vec<usize>,
    /// The way in to each of `entries` that is not block 0, for the blocks with an `inward`:
    /// there to which of them. An entry in a loop is entered by the start of that loop, since
    /// WebAssembly has no other way.
    pub ways: BTreeMap<usize, Vec<Option<usize>>>,
}

/// A block by its address, and which call it belongs to: a function that is called from
/// two places is in a region twice.
type Place = (u32, usize);

// More than this mostly takes longer to compile. The same goes for calls inside calls.
const NEAR_BLOCKS: usize = 40;
const NEAR_OPS: usize = 250;
/// For whole functions.
const MAX_BLOCKS: usize = 2000;
const MAX_OPS: usize = 8000;
/// A block is no longer than this, and more steps than twice that are not counted at once:
/// where there are fewer left, the interpreter has to go on.
const LONG: usize = 200;

/// Which registers have an address made from pc, while going through a block.
#[derive(Default)]
struct Known(BTreeMap<usize, u32>);
impl Known {
    fn after(&mut self, op: &Op, off: u32) {
        if op.kind == Kind::AuipcY {
            self.0.insert(op.rd(), off.wrapping_add(op.imm));
        } else if uses(op).def != 0 {
            self.0.remove(&op.rd());
        }
    }
    /// Where a jump goes, if that is certain.
    fn target(&self, op: &Op, off: u32) -> Option<u32> {
        match op.kind {
            Kind::Jalr => self.0.get(&op.rs1()).map(|a| a.wrapping_add(op.imm) & !1),
            _ => Some(off.wrapping_add(op.imm)),
        }
    }
}

fn plain(op: &Op) -> bool {
    !matches!(op.kind, Kind::System | Kind::Illegal)
}

impl Region {
    /// The function that starts at an address.
    pub fn function(entry: u32, code: &impl Source) -> Option<Region> {
        // Code that is jumped to and also called is a function of its own.
        let inside = |to: u32| to == entry || code.warm(to) && !code.called(to);
        let mut starts = BTreeSet::from([entry]);
        let mut targets: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        let mut todo = vec![entry];
        let mut at = 0;
        while at < todo.len() && at < MAX_BLOCKS {
            let mut off = todo[at];
            at += 1;
            let mut known = Known::default();
            let mut long = 0;
            while let Some(op) = code.op(off).filter(plain) {
                long += 1;
                if long % LONG == 0 {
                    starts.insert(off);
                }
                let fall = off.wrapping_add(op.len());
                if op.ends() {
                    let to = match op.kind {
                        Kind::Jal | Kind::Jalr if bit(op.rd()) != 0 => vec![fall],
                        Kind::J => vec![off.wrapping_add(op.imm)],
                        Kind::Jalr => match known.target(&op, off) {
                            Some(to) => vec![to],
                            None if returns(&op) => vec![],
                            None => targets.entry(off).or_insert_with(|| code.targets(off)).clone(),
                        },
                        _ => vec![off.wrapping_add(op.imm), fall],
                    };
                    for to in to {
                        if inside(to) && starts.insert(to) {
                            todo.push(to);
                        }
                    }
                    break;
                }
                known.after(&op, off);
                off = fall;
            }
        }
        let mut ids = BTreeMap::from([(entry, 0)]);
        let mut order = vec![entry];
        let mut bbs: Vec<Bb> = vec![];
        let mut size = 0;
        while bbs.len() < order.len() {
            let start = order[bbs.len()];
            let mut to = |off: u32| {
                if let Some(&i) = ids.get(&off) {
                    return To::In(i);
                }
                if !starts.contains(&off) || size > MAX_OPS || order.len() >= MAX_BLOCKS {
                    return To::Out(off);
                }
                ids.insert(off, order.len());
                order.push(off);
                To::In(order.len() - 1)
            };
            let id = |to: To| match to {
                To::In(i) => Some(i),
                To::Out(_) => None,
            };
            let mut ops = vec![];
            let mut known = Known::default();
            let mut off = start;
            let last = loop {
                if off != start && starts.contains(&off) {
                    break Last::Go(to(off));
                }
                let Some(op) = code.op(off).filter(plain) else {
                    break Last::Go(To::Out(off));
                };
                ops.push((op, off));
                let at = off;
                off = off.wrapping_add(op.len());
                if op.ends() {
                    let there = known.target(&op, at);
                    break match (op.kind, there) {
                        (Kind::Jal | Kind::Jalr, Some(there)) if bit(op.rd()) != 0 => Last::Call(there, id(to(off))),
                        (Kind::Jalr, None) if op.rs1() == 0 || returns(&op) => Last::Jalr,
                        (Kind::Jalr, None) if bit(op.rd()) != 0 => Last::CallReg(id(to(off))),
                        (Kind::Jalr, None) => {
                            let list = targets.get(&at).cloned().unwrap_or_default();
                            Last::Switch(list.into_iter().filter_map(|t| id(to(t))).collect())
                        }
                        (Kind::J | Kind::Jalr, Some(there)) => Last::Go(to(there)),
                        (_, there) => Last::Branch(to(there.expect("a branch has a target")), to(off)),
                    };
                }
                known.after(&op, at);
            };
            size += ops.len();
            bbs.push(Bb { start, ops, last, inward: vec![] });
        }
        Region::finish(bbs, true)
    }

    /// A block and what is around it.
    pub fn around(entry: u32, code: &impl Source) -> Option<Region> {
        // Where each call returns to. The first is not a call.
        let mut calls = vec![0];
        // Which one a jump and link instruction starts, by its place.
        let mut started: BTreeMap<Place, usize> = BTreeMap::new();
        // Which blocks there are. A block goes on until one of `starts`.
        let mut starts = BTreeSet::from([(entry, 0)]);
        let mut todo = vec![(entry, 0)];
        let mut at = 0;
        while at < todo.len() && at < NEAR_BLOCKS {
            let (mut off, call) = todo[at];
            at += 1;
            let mut known = Known::default();
            while let Some(op) = code.op(off).filter(plain) {
                let fall = off.wrapping_add(op.len());
                if op.ends() {
                    let there = known.target(&op, off);
                    let mut to = [None; 2];
                    match op.kind {
                        Kind::Jal | Kind::Jalr => {
                            if there.is_none() && returns(&op) && call != 0 {
                                to[0] = Some((calls[call], 0));
                            }
                            if let Some(there) = there.filter(|&t| code.warm(t)) {
                                if bit(op.rd()) == 0 {
                                    to[0] = Some((there, call));
                                } else if call == 0 {
                                    calls.push(fall);
                                    started.insert((off, call), calls.len() - 1);
                                    to[0] = Some((there, calls.len() - 1));
                                }
                            }
                        }
                        Kind::J => to[0] = there.map(|t| (t, call)),
                        _ => to = [there.map(|t| (t, call)), Some((fall, call))],
                    }
                    for to in to.into_iter().flatten() {
                        if code.warm(to.0) && starts.insert(to) {
                            todo.push(to);
                        }
                    }
                    break;
                }
                known.after(&op, off);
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
                if !starts.contains(&place) || size > NEAR_OPS || order.len() >= NEAR_BLOCKS {
                    return To::Out(place.0);
                }
                ids.insert(place, order.len());
                order.push(place);
                To::In(order.len() - 1)
            };
            let mut ops = vec![];
            let mut known = Known::default();
            let mut off = start;
            let last = loop {
                if off != start && starts.contains(&(off, call)) {
                    break Last::Go(to((off, call)));
                }
                let Some(op) = code.op(off).filter(plain) else {
                    break Last::Go(To::Out(off));
                };
                ops.push((op, off));
                let at = off;
                off = off.wrapping_add(op.len());
                if op.ends() {
                    let there = known.target(&op, at);
                    break match (op.kind, there) {
                        (Kind::Jal | Kind::Jalr, Some(there)) => match started.get(&(at, call)) {
                            Some(&into) => Last::Go(to((there, into))),
                            None if bit(op.rd()) == 0 => Last::Go(to((there, call))),
                            None => Last::Call(there, None),
                        },
                        (Kind::Jalr, None) if returns(&op) && call != 0 => match to((calls[call], 0)) {
                            To::Out(_) => Last::Jalr,
                            To::In(back) => Last::Return(back),
                        },
                        (Kind::Jalr, None) => Last::Jalr,
                        (Kind::J, Some(there)) => Last::Go(to((there, call))),
                        (_, there) => {
                            let there = there.expect("a branch has a target");
                            Last::Branch(to((there, call)), to((off, call)))
                        }
                    };
                }
                known.after(&op, at);
            };
            size += ops.len();
            bbs.push(Bb { start, ops, last, inward: vec![] });
        }
        Region::finish(bbs, false)
    }

    /// Where the functions are that it calls.
    pub fn calls(&self) -> impl Iterator<Item = u32> + '_ {
        self.bbs.iter().filter_map(|b| match b.last {
            Last::Call(to, _) => Some(to),
            _ => None,
        })
    }
    /// Whether it has a loop, and nothing in it but returns goes where only registers say, or
    /// to functions that are not in here.
    pub fn is_a_loop(&self) -> bool {
        let loops = self.bbs.iter().enumerate().any(|(i, b)| b.succs().iter().any(|&s| s <= i));
        let odd = |b: &Bb| match b.last {
            Last::Call(..) | Last::CallReg(_) | Last::Switch(_) => true,
            Last::Jalr => b.ops.last().is_some_and(|(op, _)| !returns(op)),
            _ => false,
        };
        loops && !self.bbs.iter().any(odd)
    }

    /// Puts the blocks in order and works out the rest. With `returns`, the region can also
    /// be entered where its calls return to.
    fn finish(bbs: Vec<Bb>, returns: bool) -> Option<Region> {
        if bbs[0].ops.is_empty() {
            return None;
        }
        let mut r = Region { bbs, idom: vec![], steps: vec![], counts: vec![], entries: vec![0], ways: BTreeMap::new() };
        while r.sort() {}
        if returns {
            r.enter_at_returns();
        }
        let n = r.bbs.len();
        let preds = r.preds();
        r.counts = (0..n).map(|b| preds[b].iter().any(|&p| p >= b || r.bbs[p].calls())).collect();
        r.counts[0] = true;
        for &e in &r.entries {
            r.counts[e] = true;
        }
        r.steps = vec![0; n];
        for i in (0..n).rev() {
            let here = r.bbs[i].ops.len() as u32;
            for s in r.bbs[i].succs() {
                if !r.counts[s] && here + r.steps[s] > 2 * LONG as u32 {
                    r.counts[s] = true;
                }
            }
            let on = r.bbs[i].succs().into_iter().filter(|&s| !r.counts[s]).map(|s| r.steps[s]).max();
            r.steps[i] = here + on.unwrap_or(0);
        }
        Some(r)
    }

    /// Makes the blocks that calls return to entries, and gives each its way in.
    fn enter_at_returns(&mut self) {
        let n = self.bbs.len();
        let preds = self.preds();
        // The start of the innermost loop around each block, itself left out if it is one.
        // The blocks of a loop that starts at `h` reach a jump back to `h` without it. An
        // outer loop has a lower number, so the last one to come is the innermost.
        let mut around: Vec<Option<usize>> = vec![None; n];
        for h in 0..n {
            let mut todo: Vec<usize> = preds[h].iter().copied().filter(|&p| p >= h).collect();
            let mut seen = vec![false; n];
            while let Some(b) = todo.pop() {
                if b != h && !seen[b] {
                    seen[b] = true;
                    around[b] = Some(h);
                    todo.extend(&preds[b]);
                }
            }
        }
        for b in 0..n {
            if b != 0 && preds[b].iter().any(|&p| self.bbs[p].calls()) {
                self.entries.push(b);
            }
        }
        let count = self.entries.len();
        for (i, &e) in self.entries.iter().enumerate().skip(1) {
            let mut to = e;
            loop {
                let from = around[to].unwrap_or(0);
                if !self.bbs[from].inward.contains(&to) {
                    self.bbs[from].inward.push(to);
                }
                self.ways.entry(from).or_insert_with(|| vec![None; count])[i] = Some(to);
                if from == 0 {
                    break;
                }
                to = from;
            }
        }
        let cut = self.sort();
        debug_assert!(!cut, "a way in only leads from the start of a loop into it");
    }

    /// Puts the blocks in reverse postorder and works out the dominators. A jump back to a
    /// block that does not dominate where it comes from has no place in WebAssembly, so it
    /// leaves the region instead. Returns whether there were any.
    fn sort(&mut self) -> bool {
        let n = self.bbs.len();
        let next = |bb: &Bb| {
            let mut s = bb.succs();
            s.extend(&bb.inward);
            s
        };
        let mut post = vec![];
        let mut seen = vec![false; n];
        let mut stack = vec![(0, next(&self.bbs[0]))];
        seen[0] = true;
        while let Some((b, left)) = stack.last_mut() {
            match left.pop() {
                Some(s) if !seen[s] => {
                    seen[s] = true;
                    stack.push((s, next(&self.bbs[s])));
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
            let mut bb = old[b].take().expect("each block is there once");
            bb.renumber(|i| new[i]);
            self.bbs.push(bb);
        }
        self.entries.iter_mut().for_each(|e| *e = new[*e]);
        self.ways = std::mem::take(&mut self.ways)
            .into_iter()
            .map(|(b, to)| (new[b], to.into_iter().map(|t| t.map(|t| new[t])).collect()))
            .collect();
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
            for s in self.bbs[b].succs() {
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
                        Last::Branch(a, b) => {
                            fix(a);
                            fix(b);
                        }
                        Last::Call(_, a) | Last::CallReg(a) => *a = None,
                        Last::Switch(to) => to.retain(|&t| t != s),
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

    /// Where each block is jumped to from, on the way in too.
    pub fn preds(&self) -> Vec<Vec<usize>> {
        let mut p = vec![vec![]; self.bbs.len()];
        for (i, b) in self.bbs.iter().enumerate() {
            for s in b.succs().into_iter().chain(b.inward.iter().copied()) {
                p[s].push(i);
            }
        }
        p
    }
}
