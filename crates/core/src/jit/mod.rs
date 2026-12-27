//! Compiles code to WebAssembly.
//!
//! What gets compiled as one function is a [`Region`] of the guest's code, and region.rs says
//! which. Functions go into modules of their own, many at once where that is possible: those
//! in a module call each other directly, as the guest's functions do.
//!
//! A function does nothing of its own that is not the plain case: an access to RAM that the
//! interpreter would call quick, arithmetic, jumps inside PCC. For some of the rest it calls
//! the interpreter for that one instruction ([`Cpu::one`]). For everything else it leaves
//! with pc at the instruction. So traps, devices, page table walks and odd capabilities exist
//! once, in exec.rs.
//!
//! Compiled functions call each other while the guest goes on wherever it likes: a call may
//! not return, or not to there. So whoever called looks at pc afterwards. If the guest is not
//! where that call returns to, the interpreter goes on until it is ([`Cpu::interp`]), through
//! traps, the kernel, other functions, compiled or not. If that does not work out, everyone
//! returns: [`Cpu::run_on`] can go on from anywhere, since registers are in memory during
//! calls, and functions can also be entered where their calls return to.
//!
//! A function is entered with the number of steps left, and returns how many are left then.
//! It takes no more than that, as it looks before each part of it that has no loop.
//!
//! What a function assumes about the hart is that its pages are those that it was compiled
//! from, inside PCC, and that there is nothing else to look at between two instructions. The
//! first is looked up when it is entered. It is still so after a call, because a call only
//! returns with the same `stamp`, or with an odd pc: then everyone returns.

mod ahead;
mod region;
mod uses;
mod write;

use crate::bus::Bus;
use crate::cap::{self, perm, Cap, META_EF};
use crate::cpu::Cpu;
use crate::decode::{decode, Compiled, Op};
use crate::mmu::Acc;
use crate::profile::Profile;
use crate::wasm::module;
pub(crate) use ahead::Ahead;
pub use ahead::{Span, KEY};
use ahead::{page_at, OnDisk};
use region::{Region, Source};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::mem::{offset_of, size_of};
use write::{jumper, reach, Map, Writer, IMPORTS, SITES, TYPES};

/// How the host runs compiled code. crates/wasm has a way.
pub trait Host {
    /// Whether there may be any.
    const COMPILES: bool = true;
    /// Whether to note what is run: see [`crate::profile::Recorder`].
    const RECORDS: bool = false;
    /// The index in the function table of what would be function 0. They count from 1.
    fn table() -> u32;
    /// Calls a function with how many steps are left, how to enter it, and the address of the
    /// page that it starts on. It returns how many steps are left then. In between, anything
    /// may happen to the hart, which is what `cpu` points to.
    fn enter(cpu: *mut (), func: u32, steps: u32, how: u32, page: u32) -> u32;
    /// Instantiates a module, which puts its functions into the table. If this returns false,
    /// nothing gets compiled any more. The module imports the memory that all this is in as
    /// `e.m`, the table as `e.t`, and as `e.A` and so on [`Cpu::one`], [`Cpu::within`],
    /// [`Cpu::interp`], [`Cpu::come_in`], [`Cpu::settle_jump`], [`Cpu::recall`] and
    /// [`Cpu::resolve`], without the hart: there is only one.
    fn load(module: &[u8]) -> bool;
}

/// Leaves everything to the interpreter.
pub struct Interpreter;
impl Host for Interpreter {
    const COMPILES: bool = false;
    fn table() -> u32 {
        unreachable!()
    }
    fn enter(_: *mut (), _: u32, _: u32, _: u32, _: u32) -> u32 {
        unreachable!()
    }
    fn load(_: &[u8]) -> bool {
        false
    }
}

// The second parameter of a function: which way to take in, and in the rest how many calls
// there may be inside this one, itself counted, so that they do not run out of stack.
const ENTRY: u32 = 0xffff;
const ONE_CALL: u32 = 0x1_0000;
/// With this and no calls, the function does nothing but go around a loop that all of it is in,
/// as often as the first parameter says. Browsers optimize a function when it has been running
/// for some time, and that is how they measure it.
const WARM: u32 = 0xffff;
const MOST_CALLS: u32 = 200;
/// The interpreter counts as this many when a function calls it, and may call others.
const INTERPRETER: u32 = 4;

/// When something gets compiled.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// After how many steps a block is compiled that no profile knows. Those in the profile
    /// are compiled sooner.
    pub after: u32,
    /// Every module costs browsers a few milliseconds, so functions wait until there are
    /// `BATCH` to compile at once, or until the first has been waiting for so many steps. With
    /// more than one it is as many times shorter. What no profile knows is running a lot
    /// already, so it counts as more: a function as `FUNCTION`, and a loop as `LOOP`.
    pub wait: u32,
    /// How many turns to warm a new function up for: see `WARM`. Firefox takes about 30,000
    /// until it optimizes one, and with 0 it is up to what the guest does.
    pub warm: u32,
}
impl Pace {
    /// The usual one for a number of steps after which to compile a block.
    pub fn new(after: u32) -> Pace {
        Pace { after, wait: after.saturating_mul(2560), warm: 30_000 }
    }
}
const BATCH: usize = 128;
const STAMPS: usize = 256;
/// See `Pace::wait`.
const FUNCTION: u32 = 4;
const LOOP: u32 = 128;
/// Pages that a function can have code on.
const MAX_PAGES: usize = 64;
const NEAR_PAGES: usize = 8;
/// And how far they may be from its first one.
const FAR: u32 = 1 << 22;
fn near(by: u32) -> bool {
    by.wrapping_add(FAR) < 2 * FAR
}

/// What compiled code shares with the hart.
pub(crate) struct State {
    /// Stands for everything that decides what a function finds in its pages, besides its own
    /// address: see [`CodeCache::jump`].
    stamp: u32,
    /// The present `key` for that.
    key: u32,
    /// Not 0 if pc is at an instruction that compiled code has left to the interpreter.
    before: u32,
    /// The length of the instruction that `one` was last asked for, if it did not go on.
    len: u32,
    next_stamp: u32,
    /// Whether compiled code is calling what is at pc.
    pub calling: bool,
    /// For each function, the stamp for which it is good, and the page.
    valid: Box<[[u32; 2]]>,
    /// For each place where a capability is first used: the metadata of the last one there,
    /// its base, and its length in two words. The first one is for `recall` to return a base.
    sites: Box<[[u32; 4]]>,
    /// How many calls there may be inside the function that is entered next.
    depth: u32,
    /// Whether all functions are to return.
    unwind: bool,
    pace: Pace,
}

impl State {
    pub fn new() -> State {
        State {
            stamp: 0,
            key: 0,
            before: 0,
            len: 0,
            next_stamp: 1,
            calling: false,
            valid: Box::new([]),
            sites: Box::new([]),
            depth: 0,
            unwind: false,
            pace: Pace::new(0),
        }
    }
}

/// A page with code, by how far it is from the first one of a function: its slot, that one's
/// `turn`, and where it is in RAM.
#[derive(Clone, Copy)]
struct Page {
    by: u32,
    slot: usize,
    turn: u32,
    at: usize,
}

/// A compiled function: the pages that it has code from, and the blocks that enter it.
#[derive(Default)]
struct Unit {
    pages: Vec<Page>,
    blocks: Vec<u32>,
}

/// One that is still to be compiled.
struct Waiting {
    region: Region,
    /// Its own come first.
    pages: Vec<Page>,
    own: usize,
}

/// One that is being compiled.
struct Writing<'a> {
    /// Its number.
    n: u32,
    region: &'a Region,
    /// How far its pages are from the first.
    own: Vec<u32>,
    /// The function that starts at an address, from there, if there is one now.
    callee: Box<dyn Fn(u32) -> Option<u32> + 'a>,
}

/// The compiled functions, by number. There is no function 0.
#[derive(Default)]
pub(crate) struct Units {
    list: Vec<Unit>,
    waiting: Vec<Waiting>,
    /// How many functions these count as, and how many steps ago the first came.
    weight: u32,
    since: u32,
    /// The next one of `sites`.
    site: u32,
    /// The last stamps, by a hash of what they are for: the key, and the metadata and base of
    /// PCC. There is no stamp 0.
    stamps: Vec<([u32; 3], u32)>,
}

impl Units {
    pub fn flush(&mut self) {
        self.list.clear();
        self.list.push(Unit::default());
        self.waiting.clear();
        (self.weight, self.since, self.site) = (0, 0, 0);
        self.forget_stamps();
    }
    pub fn forget_stamps(&mut self) {
        self.stamps.clear();
        self.stamps.resize(STAMPS, Default::default());
    }
}

impl Units {
    fn wait_for(&mut self, weight: u32) {
        if self.weight == 0 {
            self.since = 0;
        }
        self.weight += weight;
    }
}

/// Code around some address, as `region` looks at it.
struct Code<'a, B: Bus> {
    cpu: &'a Cpu<B>,
    pages: &'a BTreeMap<u32, Option<Page>>,
    max: usize,
    /// Pages that are not there yet.
    more: RefCell<BTreeSet<u32>>,
}
impl<B: Bus> Code<'_, B> {
    fn page(&self, off: u32) -> Option<Page> {
        let by = off & !0xfff;
        if !near(by) {
            return None;
        }
        let page = self.pages.get(&by);
        if page.is_none() && self.pages.len() < self.max {
            self.more.borrow_mut().insert(by);
        }
        page.copied().flatten()
    }
    fn half(&self, off: u32) -> Option<u32> {
        Some(self.cpu.bus.ram().load(self.page(off)?.at + (off & 0xfff) as usize, 2))
    }
}
impl<B: Bus> Source for Code<'_, B> {
    fn op(&self, off: u32) -> Option<Op> {
        let lo = self.half(off)?;
        if lo & 3 != 3 {
            return Some(self.cpu.decode16(lo, false, self.cpu.cheri_on));
        }
        Some(decode(self.half(off.wrapping_add(2))? << 16 | lo, false, self.cpu.cheri_on))
    }
    fn warm(&self, off: u32) -> bool {
        let code = self.cpu.code_ref();
        self.page(off).is_some_and(|p| code.profiled(p.slot, off).is_some() || code.is_warm(p.slot, off))
    }
    fn called(&self, off: u32) -> bool {
        let code = self.cpu.code_ref();
        self.page(off).is_some_and(|p| {
            code.profiled(p.slot, off).is_some_and(|w| w.function) || code.blocks[code.head(p.slot, off) as usize].called
        })
    }
    fn targets(&self, off: u32) -> Vec<u32> {
        let Some(p) = self.page(off) else { return vec![] };
        self.cpu.code_ref().jumps_from(p.slot, off).iter().map(|&by| off.wrapping_add(by as u32)).collect()
    }
}

/// How far the pages are that a region has instructions on.
fn own_pages(region: &Region) -> BTreeSet<u32> {
    let ops = region.bbs.iter().flat_map(|b| &b.ops);
    ops.flat_map(|(op, off)| [*off, off.wrapping_add(op.len() - 1)]).map(|off| off & !0xfff).collect()
}

/// The last parameter of [`Cpu::resolve`].
fn resolve_how(low: u32, range: u32, size: u32, load: bool, cap: bool) -> u32 {
    low.wrapping_add(4096) | range << 13 | size.trailing_zeros() << 26 | (load as u32) << 28 | (cap as u32) << 29
}

impl<B: Bus> Cpu<B> {
    fn map<H: Host>(&self) -> Map {
        let at = |p: *const ()| p as usize as u32;
        let cpu = at(self as *const Self as _);
        let ap = |i: u32| self.fmt.perms_of(i);
        let jit = cpu + offset_of!(Self, jit) as u32;
        let (tlb_load, tlb_store) = self.tlb.tables();
        let ram = self.bus.ram();
        Map {
            x: cpu + offset_of!(Self, x) as u32,
            pcc: cpu + offset_of!(Self, pcc) as u32,
            pcc_reach: cpu + offset_of!(Self, pcc_reach) as u32,
            ap: std::array::from_fn(|i| ap(i as u32)),
            stamp: jit + offset_of!(State, stamp) as u32,
            key: jit + offset_of!(State, key) as u32,
            before: jit + offset_of!(State, before) as u32,
            valid: at(self.jit.valid.as_ptr() as _),
            sites: at(self.jit.sites.as_ptr() as _),
            jumps: at(self.code_ref().jumps_at() as _),
            tlb_key: cpu + (offset_of!(Self, tlb) + crate::mmu::Tlb::DATA_KEY) as u32,
            tlb_load,
            tlb_store,
            ram: at(ram.bytes.as_ptr() as _),
            tags: at(ram.tags.as_ptr() as _),
            table: H::table(),
        }
    }

    /// From now on, `run_on` compiles code. There is room for some number of functions. The
    /// hart must stay where it is in memory, and so must its RAM.
    pub fn compile_at(&mut self, pace: Pace, funcs: u32, profile: Profile) {
        // There are more of these checks, or they work differently, than compiled code does.
        let known = !self.cfg.pte_caps && !self.cfg.ext.levels && self.cfg.tlb;
        if !known || funcs == 0 || pace.after == 0 {
            return self.code().compile_after(0, Profile::default());
        }
        self.jit.valid = vec![[0; 2]; funcs as usize + 1].into();
        // A length of -1 is less than anything.
        self.jit.sites = vec![[0, 0, !0, !0]; SITES as usize].into();
        self.jit.pace = pace;
        self.code().compile_after(pace.after, profile);
    }

    /// Compiles the block at pc, or has it wait for others.
    #[cold]
    pub(crate) fn compile<H: Host>(&mut self) {
        let pc = self.pcc.addr;
        let Some(page) = self.code_page(pc) else { return };
        // This may be the middle of one, with a loop.
        let known = self.code_ref().profiled(page.slot, pc).is_some();
        let (w, weight) = if known {
            (self.region(pc, true), 1)
        } else {
            match self.region(pc, false) {
                Some(w) if !w.region.is_a_loop() => (self.function_at(pc).or(Some(w)), FUNCTION),
                w => (w, LOOP),
            }
        };
        let Some(w) = w else { return };
        let most = BATCH.min(self.jit.valid.len() - 1);
        let units = &mut self.code().units;
        units.wait_for(weight);
        units.waiting.push(w);
        if units.waiting.len() >= most {
            self.compile_waiting::<H>();
        }
    }
    /// To be called after a run of so many steps. Compiles what has been waiting, if that is
    /// for long enough.
    pub(crate) fn waited<H: Host>(&mut self, steps: u32) {
        let Pace { wait, .. } = self.jit.pace;
        let units = &mut self.code().units;
        if units.weight == 0 {
            return;
        }
        units.since = units.since.saturating_add(steps);
        if units.since.saturating_mul(units.weight) > wait {
            self.compile_waiting::<H>();
        }
    }
    fn compile_waiting<H: Host>(&mut self) {
        let units = &mut self.code().units;
        units.weight = 0;
        let list = std::mem::take(&mut units.waiting);
        self.compile_new::<H>(list);
    }

    /// The function that has a block, going by what has been called nearby. If it takes blocks
    /// that hardly ran to get there, it is the part of the function that comes after it.
    fn function_at(&mut self, pc: u32) -> Option<Waiting> {
        let mut page = pc & !0xfff;
        let mut start = None;
        for _ in 0..3 {
            let from = if page == pc & !0xfff { pc } else { !0 };
            let Some(p) = self.code_page(page) else { break };
            start = self.code_ref().function_before(p.slot, from).map(|off| page | off);
            if start.is_some() {
                break;
            }
            page = page.wrapping_sub(0x1000);
        }
        let has = |w: &Waiting| w.region.bbs.iter().any(|b| b.start == pc.wrapping_sub(page));
        let whole = start.and_then(|s| self.region(s, true)).filter(has);
        whole.or_else(|| self.region(pc, true))
    }
    /// The function that starts at an address, or else what is around it.
    fn region(&mut self, pc: u32, function: bool) -> Option<Waiting> {
        let (pc, entry) = (pc & !0xfff, pc & 0xfff);
        // Which pages there are has to be known before anything borrows them.
        let mut pages = BTreeMap::new();
        let mut more = BTreeSet::from([0]);
        let max = if function { MAX_PAGES } else { NEAR_PAGES };
        let region = loop {
            for by in std::mem::take(&mut more).into_iter().take(max - pages.len()) {
                let page = self.code_page(pc.wrapping_add(by));
                pages.insert(by, page.map(|p| Page { by, ..p }));
            }
            let code = Code { cpu: self, pages: &pages, max, more: RefCell::new(more) };
            let region = if function { Region::function(entry, &code) } else { Region::around(entry, &code) };
            more = code.more.into_inner();
            if more.is_empty() {
                break region?;
            }
        };
        // Functions that it calls may be on others.
        for by in region.calls().map(|to| to & !0xfff).filter(|&by| near(by)) {
            pages.entry(by).or_insert_with(|| self.known_page(pc.wrapping_add(by)).map(|p| Page { by, ..p }));
        }
        let own = own_pages(&region);
        let pages = pages.into_values().flatten();
        let (mut pages, others): (Vec<_>, Vec<_>) = pages.partition(|p| own.contains(&p.by));
        let own = pages.len();
        pages.extend(others);
        Some(Waiting { region, pages, own })
    }

    /// Whether the pages of a function still have what it was compiled from.
    fn is_same(&self, pages: &[Page]) -> bool {
        pages.iter().all(|p| self.code_ref().turn(p.slot) == p.turn)
    }
    /// Compiles new functions.
    fn compile_new<H: Host>(&mut self, mut list: Vec<Waiting>) {
        list.retain(|w| self.is_same(&w.pages[..w.own]));
        let first = self.code_ref().units.list.len() as u32;
        if first as usize + list.len() > self.jit.valid.len() - self.code_ref().ahead.units.len() {
            // These will come back.
            return self.code().flush();
        }
        let code = self.code_ref();
        // Functions of this module by where they start.
        let new: BTreeMap<(usize, u32), u32> = (first..)
            .zip(&list)
            .filter_map(|(n, w)| Some(((w.pages.iter().find(|p| p.by == 0)?.slot, w.region.bbs[0].start), n)))
            .collect();
        let writing = (first..).zip(&list).map(|(n, w)| {
            let callee = |off: u32| {
                let page = w.pages.iter().find(|p| p.by == off & !0xfff && code.turn(p.slot) == p.turn)?;
                let c = code.blocks[code.head(page.slot, off) as usize].code;
                let old = Some(c.func).filter(|&f| f != 0 && c.entry == 0);
                old.or_else(|| new.get(&(page.slot, off & 0xfff)).copied())
            };
            let own = w.pages[..w.own].iter().map(|p| p.by).collect();
            Writing { n, region: &w.region, own, callee: Box::new(callee) }
        });
        let (module, site) = self.write::<H>(&writing.collect::<Vec<_>>());
        let n = first..first + list.len() as u32;
        if !self.load_module::<H>(&module, site, n) {
            return;
        }
        for w in list {
            self.add_unit(w);
        }
        self.code().renew_jumps();
    }
    /// Writes a module. Returns the next one of `sites` too.
    fn write<H: Host>(&self, list: &[Writing]) -> (Vec<u8>, u32) {
        let map = self.map::<H>();
        let mut site = self.code_ref().units.site;
        let jumper_at = list.len() as u32;
        let mut funcs: Vec<_> = list
            .iter()
            .map(|f| Writer::new(f.region, map, f.n, &f.own, &f.callee, jumper_at, &mut site).write())
            .collect();
        funcs.extend([jumper(map), reach(&map)]);
        let at: Vec<u32> = list.iter().map(|f| H::table() + f.n).collect();
        (module(&IMPORTS, &TYPES, &at, &funcs), site)
    }
    /// Loads a module with some functions.
    fn load_module<H: Host>(&mut self, module: &[u8], site: u32, funcs: std::ops::Range<u32>) -> bool {
        if funcs.is_empty() {
            return true;
        }
        self.code().units.site = site;
        let good = H::load(module);
        let warm = self.jit.pace.warm;
        if good && warm > 0 {
            for n in funcs {
                H::enter(self as *mut Self as _, n, warm, WARM, 0);
            }
        }
        if !good {
            self.code().compile_after(0, Profile::default());
        }
        good
    }

    /// From now on, functions of the profile can be compiled before anything runs them, from
    /// the disks with these names. This is to be called after `compile_at`. `key` is random,
    /// and nobody else knows it.
    pub fn compile_ahead(&mut self, key: &[u8; KEY], disks: &[&str]) {
        let code = self.code();
        code.ahead = Ahead::new(key, disks, code.profile());
    }
    /// The next part of a disk that `read_ahead` wants, if any.
    pub fn next_ahead(&self) -> Option<Span> {
        self.code_ref().ahead.next()
    }
    /// Takes the bytes of `next_ahead`, or none if they can't be had.
    pub fn read_ahead(&mut self, bytes: &[u8]) {
        let mut code = self.take_code();
        let mut ahead = std::mem::take(&mut code.ahead);
        ahead.put(bytes, code.profile());
        code.ahead = ahead;
        self.put_code(code);
    }
    /// Compiles up to so many functions of what has been read. Returns whether there are more.
    /// This can happen at any time between two runs.
    pub fn compile_some_ahead<H: Host>(&mut self, most: usize) -> bool {
        let room = self.jit.valid.len() / 2;
        let most = most.min(room);
        let code = self.code();
        if code.ahead.units.len() + most > room || code.units.list.len() + most > room {
            return false;
        }
        let mut ahead = std::mem::take(&mut code.ahead);
        let last = (self.jit.valid.len() - ahead.units.len()) as u32;
        let mut list: Vec<(u32, Region)> = vec![];
        let mut had = BTreeSet::new();
        // Not all of them are worth it, and finding that out takes time too.
        for _ in 0..4 * most {
            if list.len() == most {
                break;
            }
            let Some((page, off)) = ahead.take() else { break };
            if had.contains(&(page, off)) {
                continue;
            }
            let from = OnDisk { ahead: &ahead, profile: self.code_ref().profile(), rvc: self.rvc(), page };
            let region = Region::function(off, &from).filter(|r| r.bbs.iter().any(|b| from.hot(b.start)));
            if let Some(r) = region {
                had.extend(r.bbs.iter().map(|b| (page_at(page, b.start), b.start & 0xfff)));
                list.push((page, r));
            }
        }
        // These count down.
        let first = last - list.len() as u32;
        let new: BTreeMap<(u32, u32), u32> =
            (first..).zip(list.iter().rev()).map(|(n, (page, r))| ((*page, r.bbs[0].start), n)).collect();
        let writing = (first..).zip(list.iter().rev()).map(|(n, (page, region))| {
            let ahead = &ahead;
            let new = &new;
            let callee = move |off: u32| {
                let page = page_at(*page, off);
                ahead.function(page, off).or_else(|| new.get(&(page, off & 0xfff)).copied())
            };
            Writing { n, region, own: own_pages(region).into_iter().collect(), callee: Box::new(callee) }
        });
        let (module, site) = self.write::<H>(&writing.collect::<Vec<_>>());
        let mut touched = BTreeSet::new();
        for (n, (page, region)) in (first..last).rev().zip(&list) {
            let pages: Vec<(u32, u32)> =
                own_pages(region).into_iter().map(|by| (by, ahead.page(page_at(*page, by)))).collect();
            let at = |off: u32| pages.iter().find(|p| p.0 == off & !0xfff).map(|p| p.1);
            for (entry, &b) in region.entries.iter().enumerate() {
                let bb = &region.bbs[b];
                // One without instructions would not get anywhere.
                if let Some(p) = at(bb.start).filter(|_| !bb.ops.is_empty()) {
                    let steps = region.steps[b];
                    ahead.enters(p, bb.start, Compiled { func: n, entry: entry as u32, by: bb.start, steps });
                }
            }
            for bb in &region.bbs {
                if let Some(p) = at(bb.start) {
                    ahead.has(p, bb.start);
                }
            }
            touched.extend(pages.iter().map(|p| p.1));
            ahead.units.push(pages);
        }
        let more = !ahead.is_done();
        self.code().ahead = ahead;
        if !self.load_module::<H>(&module, site, first..last) {
            return false;
        }
        let mut code = self.take_code();
        code.look_again(self.bus.ram(), &touched);
        self.put_code(code);
        more
    }
    pub fn functions_ahead(&self) -> usize {
        self.code_ref().ahead.units.len()
    }
    /// The same as `is_good` for one that was compiled ahead: `n` came before it.
    fn is_good_ahead(&mut self, func: u32, n: usize, page: u32) -> bool {
        let age = self.code_ref().age;
        if self.code_ref().ahead.units[n].is_empty() {
            return false;
        }
        for i in 0.. {
            let Some((by, which)) = self.code_ref().ahead.units[n].get(i).copied() else { break };
            let va = page.wrapping_add(by);
            // One that has not been read yet is not there.
            let Some(p) = self.code_page(va) else { return false };
            if self.code_ref().on(p.slot) != Some(which) {
                // This is some other program.
                self.code().leave_ahead(n, func);
                return false;
            }
            self.code().see(va);
        }
        // Getting a slot for one may have cost another one its own.
        if self.code_ref().age != age {
            return false;
        }
        self.jit.valid[func as usize] = [self.jit.stamp, page];
        true
    }

    /// Has the blocks where a function can be entered do so.
    fn add_unit(&mut self, w: Waiting) {
        let mut code = self.take_code();
        let func = code.units.list.len() as u32;
        let mut blocks = vec![];
        for (entry, &b) in w.region.entries.iter().enumerate() {
            let bb = &w.region.bbs[b];
            // One without instructions would not get anywhere.
            let page = w.pages[..w.own].iter().find(|p| p.by == bb.start & !0xfff);
            let Some(page) = page.filter(|_| !bb.ops.is_empty()) else { continue };
            let id = match code.head(page.slot, bb.start) {
                0 => self.decode_block(&mut code, page.slot, page.at + (bb.start & 0xfff) as usize),
                id => id,
            };
            if entry == 0 || code.blocks[id as usize].code.func == 0 {
                let steps = w.region.steps[b];
                code.compiled(id, Compiled { func, entry: entry as u32, by: bb.start, steps });
                blocks.push(id);
            }
        }
        // The rest of it need not be a function too, unless there is a loop.
        for bb in &w.region.bbs {
            if let Some(p) = w.pages[..w.own].iter().find(|p| p.by == bb.start & !0xfff) {
                code.is_in_function(p.slot, bb.start);
            }
        }
        let mut pages = w.pages;
        pages.truncate(w.own);
        code.units.list.push(Unit { pages, blocks });
        self.put_code(code);
    }

    /// Where a page is that the hart can run on to, with a slot for its decoded code.
    fn code_page(&mut self, va: u32) -> Option<Page> {
        let va = va & !0xfff;
        if !self.pcc_ok || !cap::in_bounds(self.pcc_bounds, va, 0x1000) {
            return None;
        }
        let mut code = self.take_code();
        let found = self.find_page(&mut code, va);
        let page = found.map(|(slot, at)| Page { by: 0, slot, turn: code.turn(slot), at });
        self.put_code(code);
        page
    }

    /// The same if there is some decoded code of it.
    fn known_page(&mut self, va: u32) -> Option<Page> {
        if !cap::in_bounds(self.pcc_bounds, va, 0x1000) {
            return None;
        }
        let pa = self.translate(va, Acc::Fetch).ok()?;
        let slot = self.code_ref().find_slot(pa, self.cheri_on as u32)?;
        let at = self.bus.ram().offset(pa, 0x1000)?;
        Some(Page { by: 0, slot, turn: self.code_ref().turn(slot), at })
    }

    /// Finds out what the present stamp is.
    fn restamp(&mut self) {
        let key = self.jump_key(self.code_ref());
        self.jit.key = key;
        let (meta, base) = (self.pcc.meta, self.pcc_bounds.0);
        let at = (key ^ meta >> 10 ^ meta ^ base >> 12 ^ base >> 4) as usize % STAMPS;
        // Comparing them as arrays is a call.
        let ([k, m, b], stamp) = self.code_ref().units.stamps[at];
        self.jit.stamp = stamp;
        if stamp != 0 && k == key && m == meta && b == base {
            return;
        }
        let new = match self.jit.next_stamp.checked_add(1) {
            Some(n) => std::mem::replace(&mut self.jit.next_stamp, n),
            None => {
                // The old ones must not count when their numbers come again.
                self.jit.valid.fill([0; 2]);
                self.code().units.forget_stamps();
                self.jit.next_stamp = 2;
                1
            }
        };
        self.code().units.stamps[at] = ([key, meta, base], new);
        self.jit.stamp = new;
    }

    /// Enters the function of a block, if it is good where the hart is. Returns how many steps
    /// are left. If that is all of them, the interpreter has to go on, and else it can.
    pub(crate) fn enter<H: Host>(&mut self, c: Compiled, left: u32) -> u32 {
        self.restamp();
        let page = self.pcc.addr.wrapping_sub(c.by);
        if self.jit.valid[c.func as usize] != [self.jit.stamp, page] && !self.is_good(c.func, page) {
            return left;
        }
        let how = c.entry | self.jit.depth * ONE_CALL;
        let left = H::enter(self as *mut Self as _, c.func, left, how, page);
        if self.pcc.addr & 1 != 0 {
            self.pcc.addr &= !1;
            self.jit.unwind = true;
        }
        left
    }
    /// Whether pc is at an instruction that a function has just left for the interpreter.
    pub(crate) fn take_before(&mut self) -> bool {
        std::mem::take(&mut self.jit.before) != 0
    }
    /// Whether all functions have returned because they had to.
    pub(crate) fn unwinds(&self) -> bool {
        self.jit.unwind
    }
    /// To be called before the first function is entered.
    pub(crate) fn wind(&mut self) {
        (self.jit.depth, self.jit.unwind) = (MOST_CALLS, false);
    }

    /// Whether the pages of a function are where it takes them to be. If one is not what it
    /// was any more, nobody enters it again.
    fn is_good(&mut self, func: u32, page: u32) -> bool {
        let from_last = self.jit.valid.len() - 1 - func as usize;
        if from_last < self.code_ref().ahead.units.len() {
            return self.is_good_ahead(func, from_last, page);
        }
        let mode = self.cheri_on as u32;
        for i in 0.. {
            let Some(p) = self.code_ref().units.list[func as usize].pages.get(i).copied() else { break };
            let va = page.wrapping_add(p.by);
            if self.code_ref().turn(p.slot) != p.turn {
                let code = self.code();
                for b in std::mem::take(&mut code.units.list[func as usize].blocks) {
                    if code.blocks[b as usize].code.func == func {
                        code.compiled(b, Compiled::default());
                    }
                }
                code.renew_jumps();
                return false;
            }
            self.code().see(va);
            if !cap::in_bounds(self.pcc_bounds, va, 0x1000)
                || !self.translate(va, Acc::Fetch).is_ok_and(|pa| self.code_ref().find_slot(pa, mode) == Some(p.slot))
            {
                return false;
            }
        }
        self.jit.valid[func as usize] = [self.jit.stamp, page];
        true
    }

    // What follows is for compiled code to call.

    /// Whether a function can be entered, and if so, it is good for the present stamp now. If
    /// not, everyone returns, or the interpreter goes on here. Whoever enters it elsewhere than
    /// at the start, which is at `start` on the page, has set pc.
    pub fn come_in(&mut self, func: u32, page: u32, how: u32, start: u32) -> bool {
        if how & ENTRY == 0 {
            self.pcc.addr = page.wrapping_add(start);
        }
        if how < ONE_CALL {
            self.pcc.addr |= 1;
            return false;
        }
        let good = self.is_good(func, page);
        if !good {
            self.settle_jump();
        }
        good
    }
    /// Settles a jump to where pc is.
    pub fn settle_jump(&mut self) {
        let pc = self.pcc.addr;
        if !cap::in_bounds(self.pcc_bounds, pc, 1) {
            // PCC has not changed until now, and its address was somewhere inside.
            self.pcc.addr = self.pcc_bounds.0;
            self.jump_to(pc);
            self.pcc.addr |= 1;
        }
    }

    /// Goes on until pc is `until` and everything is as it was, or until all functions have to
    /// return. Then pc is odd.
    pub fn interp<H: Host>(&mut self, left: u32, until: u32, how: u32) -> u32 {
        if self.pcc.addr & 1 != 0 {
            return left;
        }
        self.sync_to(left);
        self.jit.calling = true;
        self.nested::<H>(left, Some(until), how)
    }
    /// Settles the instruction at pc, which `one` has done and after which there are so many
    /// steps left, and goes on like `interp`, but wherever pc is.
    pub fn within<H: Host>(&mut self, left: u32, how: u32) -> u32 {
        self.next_pc = self.pcc.addr.wrapping_add(self.jit.len);
        self.settle_at(left);
        self.nested::<H>(left, None, how)
    }
    fn nested<H: Host>(&mut self, mut left: u32, until: Option<u32>, how: u32) -> u32 {
        let stamp = self.jit.stamp;
        let depth = std::mem::replace(&mut self.jit.depth, (how / ONE_CALL).saturating_sub(INTERPRETER));
        loop {
            if self.is_plain() && until.is_none_or(|pc| pc == self.pcc.addr) {
                self.restamp();
                // The stamp says nothing about the tag of PCC.
                if self.jit.stamp == stamp && self.pcc_ok {
                    break;
                }
            }
            if !self.jit.unwind && self.jit.depth > 0 && left > 0 && !self.wfi {
                left -= self.burst::<H>(left, until.unwrap_or(1));
                continue;
            }
            self.jit.unwind = false;
            self.pcc.addr |= 1;
            break;
        }
        self.jit.depth = depth;
        self.jit.calling = false;
        left
    }

    /// Does one instruction. The registers that it reads are in `x`, and what it writes will
    /// be. Returns what `exec` does.
    pub fn one(&mut self, op: u64) -> bool {
        let op = Op::unpack(op);
        let on = self.exec_one(&op);
        if !on {
            self.jit.len = op.len();
        }
        on
    }

    /// The length of what a capability reaches, or -1 if it is none or can't be used. The base
    /// is in the first of `sites`. `site` is the one for the place that it was used in.
    pub fn recall(&mut self, addr: u32, meta: u32, tag: bool, site: u32) -> i64 {
        let Some((base, len)) = self.fmt.reaches(Cap { addr, meta, tag }) else { return -1 };
        self.jit.sites[0][1] = base;
        if meta & META_EF == 0 {
            self.jit.sites[site as usize] = [meta, base, len as u32, (len >> 32) as u32];
        }
        len as i64
    }

    /// The offset in RAM of an access that is plain after all, or !0. `how` comes from
    /// `resolve_how`.
    pub fn resolve(&mut self, addr: u32, meta: u32, tag: bool, how: u32) -> u32 {
        let va = addr.wrapping_add(how & 0x1fff).wrapping_sub(4096);
        let (range, size) = (how >> 13 & 0x1fff, 1 << (how >> 26 & 3));
        let (load, cap) = (how >> 28 & 1 != 0, how >> 29 & 1 != 0);
        let need = match (load, cap) {
            (true, true) => perm::R | perm::C | perm::LM,
            (true, false) => perm::R,
            (false, true) => perm::W | perm::C,
            (false, false) => perm::W,
        };
        let fits = va & (size - 1) == 0 && (va & 0xfff) + range <= 0x1000;
        if !fits || !self.fmt.authorizes(Cap { addr, meta, tag }, va, range, need) {
            return !0;
        }
        let Ok(pa) = self.translate(va, if load { Acc::Load } else { Acc::Store }) else { return !0 };
        let ram = self.bus.ram();
        match ram.offset(pa, range) {
            Some(at) if load || !ram.watched(at) => at as u32,
            _ => !0,
        }
    }
}

// Compiled code reads these.
const _: () = assert!(size_of::<[u32; 2]>() == 8 && size_of::<[u32; 4]>() == 16);
