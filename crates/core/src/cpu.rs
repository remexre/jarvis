//! Hart state, the step loop and trap entry/return.

use crate::bus::Bus;
use crate::cap::{self, perm, Cap, CapExt, CapFmt, Reach};
use crate::csr::Csrs;
use crate::decode::{decode, CodeCache, Kind, Op, MAX_BLOCK};
use crate::jit::{Host, Interpreter, State};
use crate::mmu::{Acc, Tlb};
use crate::profile::Recorder;
use crate::rvc;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[repr(u8)]
pub enum Priv {
    U = 0,
    S = 1,
    M = 3,
}

impl Priv {
    pub fn from_bits(b: u32) -> Priv {
        match b & 3 {
            0 => Priv::U,
            1 => Priv::S,
            _ => Priv::M,
        }
    }
}

/// Exception causes.
pub mod cause {
    pub const FETCH_ACCESS: u32 = 1;
    pub const ILLEGAL: u32 = 2;
    pub const BREAKPOINT: u32 = 3;
    pub const LOAD_ALIGN: u32 = 4;
    pub const LOAD_ACCESS: u32 = 5;
    pub const STORE_ALIGN: u32 = 6;
    pub const STORE_ACCESS: u32 = 7;
    pub const ECALL_U: u32 = 8;
    pub const FETCH_PAGE: u32 = 12;
    pub const LOAD_PAGE: u32 = 13;
    pub const STORE_PAGE: u32 = 15;
    pub const CHERI_FETCH: u32 = 32;
    pub const CHERI_LOAD: u32 = 33;
    pub const CHERI_STORE: u32 = 34;
    pub const CAP_LOAD_PAGE: u32 = 35;
    pub const CAP_STORE_PAGE: u32 = 36;
}

/// A synchronous exception.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Trap {
    pub cause: u32,
    pub tval: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Config {
    pub ext: CapExt,
    /// jarvis-only, nonstandard: capability bits in Sv32 PTEs (docs/isa-profile.md).
    pub pte_caps: bool,
    /// Follow the pinned Sail model where it and the pinned spec text differ,
    /// or where the profile picks another allowed behaviour. For cosimulation.
    pub sail_compat: bool,
    /// Cache translations. Off, every access walks the page table.
    pub tlb: bool,
}

impl Default for Config {
    /// The jarvis profile.
    fn default() -> Self {
        Config {
            ext: CapExt { hybrid: true, levels: false },
            pte_caps: false,
            sail_compat: false,
            tlb: true,
        }
    }
}

/// How a run of blocks ended.
enum End {
    /// Between two instructions, with nothing left to do.
    Between,
    /// Before an instruction that takes a slow step.
    Alone(Option<Op>),
    /// The last instruction has to be settled.
    Within(Result<(), Trap>),
    /// Before a block that is to be compiled.
    Hot,
}

pub struct Cpu<B: Bus> {
    pub bus: B,
    pub cfg: Config,
    pub fmt: CapFmt,
    /// Capability registers; x0 stays null. The one after x31 is not a register: it takes
    /// what is written to x0. The others are there so that a masked index needs no check.
    pub x: [Cap; 64],
    /// For each register, what the capability that was last in it as the base of an
    /// access or of address arithmetic can reach. The one after x31 is for ddc.
    pub(crate) reach: [Reach; 64],
    /// Program counter capability. `pcc.addr` is the pc.
    pub pcc: Cap,
    pub prv: Priv,
    pub csr: Csrs,
    /// Physical address of the live LR reservation.
    pub reservation: Option<u32>,
    /// Set by WFI. The hart does not stall; the host may sleep and clear it.
    pub wfi: bool,
    /// External interrupt lines, in their `mip` positions. They are kept apart
    /// from `csr.mip`, whose SEIP bit is software's own.
    ext_irq: u32,

    // --- derived from pcc / prv / csr, refreshed when those change ---
    pub(crate) pcc_ok: bool,
    pub(crate) pcc_bounds: (u32, u64),
    /// The same bounds and the permissions, if it is one that can be used.
    pub(crate) pcc_reach: Reach,
    pub(crate) asr: bool,
    /// Integer pointer mode in effect for the current instruction.
    pub(crate) int_mode: bool,
    /// CHERI registers and instructions available at this privilege.
    pub(crate) cheri_on: bool,
    pub(crate) irq: Option<(u32, Priv)>,

    // --- scratch for the instruction in flight ---
    pub(crate) next_pc: u32,
    /// Replacement PCC, when the instruction installs one.
    pub(crate) next_pcc: Option<Cap>,
    pub(crate) inc_instret: bool,
    /// The interrupt lines or a page of code may have changed.
    pub(crate) poll_irqs: bool,
    /// The instruction did more than go on to `next_pc`: `next_pcc` or `poll_irqs`
    /// is set.
    pub(crate) unusual: bool,
    /// The trap that it takes, unless it is an illegal instruction.
    pub(crate) trap: Option<Trap>,
    prv_changed: bool,

    pub(crate) tlb: Tlb,
    pub(crate) jit: State,
    /// How many steps were left when the counters were last brought up to date.
    counted: u32,
    /// Here except while blocks run.
    code: Option<Box<CodeCache>>,
    rvc_table: rvc::Table,
}

impl<B: Bus> Cpu<B> {
    /// A hart in its reset state, about to fetch from `reset_pc`.
    pub fn new(bus: B, cfg: Config, reset_pc: u32) -> Self {
        let fmt = CapFmt::new(cfg.ext);
        let root = fmt.root();
        let mut cpu = Cpu {
            bus,
            cfg,
            x: [Cap::NULL; 64],
            reach: [Reach::NONE; 64],
            pcc: Cap { addr: reset_pc, ..root },
            prv: Priv::M,
            csr: Csrs::reset(root, cfg),
            reservation: None,
            wfi: false,
            ext_irq: 0,
            pcc_ok: false,
            pcc_bounds: (0, 0),
            pcc_reach: Reach::NONE,
            asr: false,
            int_mode: false,
            cheri_on: false,
            irq: None,
            next_pc: reset_pc,
            next_pcc: None,
            inc_instret: false,
            poll_irqs: false,
            unusual: false,
            trap: None,
            prv_changed: false,
            tlb: Tlb::new(),
            jit: State::new(),
            counted: 0,
            code: Some(Box::new(CodeCache::new())),
            rvc_table: rvc::Table::new(cfg.sail_compat),
            fmt,
        };
        cpu.refresh();
        cpu.update_irqs();
        cpu
    }

    /// Recompute cached state after writing architectural state from outside.
    pub fn sync(&mut self) {
        self.x[0] = Cap::NULL;
        self.tlb.flush();
        self.code().flush();
        self.refresh();
    }
    pub(crate) fn code_ref(&self) -> &CodeCache {
        self.code.as_ref().expect("no block is running")
    }
    pub(crate) fn take_code(&mut self) -> Box<CodeCache> {
        self.code.take().expect("no block is running")
    }
    pub(crate) fn put_code(&mut self, code: Box<CodeCache>) {
        self.code = Some(code);
    }
    pub(crate) fn code(&mut self) -> &mut CodeCache {
        self.code.as_mut().expect("no block is running")
    }

    /// Recompute everything derived from pcc, prv and the CSRs.
    pub(crate) fn refresh(&mut self) {
        self.refresh_pcc();
        self.refresh_irq();
    }

    fn refresh_pcc(&mut self) {
        self.refresh_ctx();
        let c = &self.csr;
        self.cheri_on = !self.cfg.ext.hybrid
            || match self.prv {
                Priv::M => true,
                Priv::S => c.menvcfg_y(),
                Priv::U => c.menvcfg_y() && c.senvcfg_y(),
            };
        let p = self.fmt.perms(self.pcc.meta);
        self.asr = p & perm::ASR != 0;
        self.int_mode = !self.cheri_on || p & perm::INT_MODE != 0;
        self.pcc_ok = self.pcc.tag
            && !self.pcc.sealed()
            && !self.fmt.malformed(self.pcc.meta)
            && p & perm::X != 0;
        self.pcc_bounds = if self.fmt.malformed(self.pcc.meta) {
            (0, 0)
        } else {
            cap::decode_bounds(self.pcc.addr, self.pcc.meta)
        };
        self.pcc_reach = if self.pcc_ok { self.fmt.reach(self.pcc) } else { None }.unwrap_or(Reach::NONE);
    }

    /// Work out which interrupt, if any, is taken before the next instruction.
    pub(crate) fn refresh_irq(&mut self) {
        let c = &self.csr;
        let pending = self.mip() & c.mie;
        self.irq = None;
        if pending == 0 {
            return;
        }
        let m = pending & !c.mideleg;
        let s = pending & c.mideleg;
        let m_on = self.prv != Priv::M || c.mstatus & crate::csr::MIE != 0;
        let s_on = self.prv == Priv::U
            || (self.prv == Priv::S && c.mstatus & crate::csr::SIE != 0);
        let (set, to) = if m_on && m != 0 {
            (m, Priv::M)
        } else if s_on && s != 0 {
            (s, Priv::S)
        } else {
            return;
        };
        // MEI, MSI, MTI, SEI, SSI, STI
        self.irq = [11, 3, 7, 9, 1, 5].into_iter().find(|i| set >> i & 1 != 0).map(|i| (i, to));
    }

    /// `mip` as software reads it, with the external lines.
    #[inline(always)]
    pub fn mip(&self) -> u32 {
        self.csr.mip | self.ext_irq
    }

    /// Re-sample the interrupt lines. Call after the host advances time, gives a
    /// device input or writes to RAM.
    pub fn update_irqs(&mut self) {
        while let Some(page) = self.bus.ram_mut().changed() {
            self.code().forget(page);
        }
        let (meip, seip) = self.bus.external_irqs();
        self.ext_irq = (meip as u32) << 11 | (seip as u32) << 9;
        // Leave `run` promptly.
        self.wfi |= self.bus.wants_host();
        let (mtip, msip) = self.bus.timer_irqs();
        let mut mip = self.csr.mip & !(1 << 7 | 1 << 3);
        mip |= (mtip as u32) << 7 | (msip as u32) << 3;
        if self.csr.stce() {
            let hit = self.bus.time() >= self.csr.stimecmp;
            mip = mip & !(1 << 5) | (hit as u32) << 5;
        }
        self.csr.mip = mip;
        self.refresh_irq();
    }

    /// Forget cached translations, as SFENCE.VMA does.
    pub fn flush_tlb(&mut self) {
        self.tlb.flush();
        self.code().forget_jumps();
    }
    /// The same for the page table entry of one address.
    pub fn flush_tlb_page(&mut self, va: u32) {
        if self.tlb.flush_page(va) {
            self.code().forget_jumps();
        } else {
            self.code().forget_page(va);
        }
    }

    /// Is integer pointer mode in effect?
    pub fn in_int_mode(&self) -> bool {
        self.int_mode
    }

    /// For debuggers: the instruction the next step would fetch, or None if
    /// fetching it would trap. `read` returns a 16-bit parcel.
    pub fn peek_insn(&mut self, read: impl Fn(&B, u32) -> Option<u32>) -> Option<u32> {
        let pc = self.pcc.addr;
        let mut half = |va| {
            let pa = self.translate(va, Acc::Fetch).ok()?;
            read(&self.bus, pa)
        };
        let lo = half(pc)?;
        if lo & 3 != 3 { Some(lo) } else { Some(half(pc.wrapping_add(2))? << 16 | lo) }
    }

    /// Execute one instruction, or take one trap or interrupt.
    pub fn step(&mut self) {
        self.counted = 1;
        while self.burst::<Interpreter>(1, 1) == 0 {}
    }

    /// Takes up to `max` steps, stopping early where something out of the
    /// ordinary happens, or before an instruction at `until`, if that is not the first one.
    /// Returns how many. If it was none, the next call takes some.
    pub(crate) fn burst<H: Host>(&mut self, max: u32, until: u32) -> u32 {
        if !self.is_plain() {
            self.counted -= 1;
            return self.slow_step(None);
        }
        let mut code = self.code.take();
        // The mode stays the same as long as nothing is unusual.
        let (ran, end) = if self.int_mode {
            // Nobody has compiled any of this.
            self.run_blocks::<true, Interpreter>(&mut code, max, until)
        } else {
            self.run_blocks::<false, H>(&mut code, max, until)
        };
        self.code = code;
        let left = max - ran;
        match end {
            End::Between => {
                self.sync_to(left);
                ran
            }
            End::Alone(op) => {
                self.sync_to(left);
                self.counted -= 1;
                ran + self.slow_step(op)
            }
            End::Within(r) => {
                self.settle_after(left, r);
                ran
            }
            End::Hot => {
                self.sync_to(left);
                self.compile::<H>();
                ran
            }
        }
    }
    /// Whether nothing has to be looked at before the next instruction.
    pub(crate) fn is_plain(&self) -> bool {
        self.irq.is_none() && self.csr.mcountinhibit == 0
    }
    /// Counts the steps up to where so many are left.
    pub(crate) fn sync_to(&mut self, left: u32) {
        self.count(self.counted.wrapping_sub(left));
        self.counted = left;
    }
    /// Ends the last step before so many are left, with what came of it.
    fn settle_after(&mut self, left: u32, r: Result<(), Trap>) {
        self.sync_to(left.wrapping_add(1));
        // settle() counts that one.
        self.counted = left;
        self.settle(r, true);
    }
    /// The same for one that compiled code had `exec_one` do.
    pub(crate) fn settle_at(&mut self, left: u32) {
        let r = self.outcome();
        self.settle_after(left, r);
    }

    /// Runs whole blocks, and part of one if it is longer than what is left of `max`.
    /// Returns how many steps it took, the last of which may still have to be settled.
    #[inline(never)]
    fn run_blocks<const INT: bool, H: Host>(
        &mut self,
        cache: &mut Option<Box<CodeCache>>,
        max: u32,
        until: u32,
    ) -> (u32, End) {
        let mut code = cache.as_deref_mut().expect("the code is not in use");
        let mut left = max;
        let mut key = self.jump_key(code);
        // That is for a PCC with its tag, and the last instruction may have been a jump to one
        // without.
        let good = H::COMPILES && self.pcc_ok;
        let known = code.jump(self.pcc.addr, self.pcc.meta, key).filter(|_| good).map(|j| j.block);
        let Some(mut id) = known.or_else(|| self.find_block(code)) else { return (0, End::Alone(None)) };
        if known.is_none() {
            // That may have forgotten everything.
            key = self.jump_key(code);
            if H::COMPILES {
                // Compiled code looks here for functions to call.
                code.jumped(self.pcc.addr, self.pcc.meta, key, id);
                code.blocks[id as usize].called |= self.jit.calling;
            }
        }
        self.jit.calling = false;
        // Whether compiled code has just left something to the interpreter.
        let mut before = H::COMPILES && self.take_before();
        loop {
            if H::COMPILES {
                if self.pcc.addr == until && left != max {
                    return (max - left, End::Between);
                }
                let b = &mut code.blocks[id as usize];
                let mut compiled = b.code;
                if compiled.func != 0 && !before && left >= compiled.steps {
                    // Compiled code may come back to the interpreter, so everything has to be
                    // in its place.
                    self.code = cache.take();
                    loop {
                        let had = left;
                        left = self.enter::<H>(compiled, left);
                        before = self.take_before() || left == had;
                        if self.unwinds() || before || self.pcc.addr == until {
                            break;
                        }
                        match self.code_ref().jump(self.pcc.addr, self.pcc.meta, key) {
                            Some(j) if j.code.func != 0 && left >= j.code.steps => compiled = j.code,
                            _ => break,
                        }
                    }
                    *cache = self.code.take();
                    code = cache.as_deref_mut().expect("it was there");
                    if self.unwinds() {
                        return (max - left, End::Between);
                    }
                    // Everything but pc is as it was.
                    let next = self.pcc.addr;
                    if let Some(j) = code.jump(next, self.pcc.meta, key) {
                        id = j.block;
                        continue;
                    }
                    match self.find_block(code) {
                        Some(to) => id = to,
                        None => return (max - left, End::Between),
                    }
                    key = self.jump_key(code);
                    code.jumped(next, self.pcc.meta, key, id);
                    continue;
                }
                before = false;
                b.cold = b.cold.wrapping_sub(1);
                if b.cold == 0 && compiled.func == 0 {
                    return (max - left, End::Hot);
                }
            }
            let b = &code.blocks[id as usize];
            let n = (b.n as u32).min(left);
            let pc = self.pcc.addr;
            let fall = pc.wrapping_add(b.len as u32);
            let mut next = fall;
            let ops = &code.ops[b.at as usize..][..n as usize];
            let mut rest = ops.iter();
            while let Some(op) = rest.next() {
                if !self.exec::<INT>(op, pc, &mut next) {
                    let i = n as usize - rest.len() - 1;
                    // The address after it. A jump has set `next`.
                    let at = ops[..i].iter().fold(pc, |at, op| at.wrapping_add(op.len()));
                    self.next_pc = if op.ends() { next } else { at.wrapping_add(op.len()) };
                    self.pcc.addr = at;
                    let r = self.outcome();
                    return (max - left + i as u32 + 1, End::Within(r));
                }
            }
            left -= n;
            if n < b.n as u32 {
                self.pcc.addr = ops.iter().fold(pc, |at, op| at.wrapping_add(op.len()));
                return (max - left, End::Between);
            }
            if n == 0 {
                if left == 0 {
                    return (max, End::Between);
                }
                let op = code.ops.get(b.at as usize).copied().filter(|_| b.len > 0);
                return (max - left, End::Alone(op));
            }
            if H::RECORDS {
                if let Some(r) = &mut code.recorder {
                    r.ran(id, ops[n as usize - 1], fall, next);
                }
            }
            let last = ops[n as usize - 1];
            if H::COMPILES && b.switch {
                // Compiling this needs to know where it goes.
                code.went(id, fall.wrapping_sub(last.len()), next);
            }
            let b = &code.blocks[id as usize];
            let near = (pc ^ next) >> 12 == 0;
            let way = (next != fall) as usize;
            if near && b.link[way] != 0 {
                id = b.link[way];
                self.pcc.addr = next;
                continue;
            }
            if !near && !cap::in_bounds(self.pcc_bounds, next, 1) {
                self.next_pc = next;
                return (max - left, End::Within(Ok(())));
            }
            let direct = !b.indirect;
            let calls = matches!(last.kind, Kind::Jal | Kind::Jalr) && last.rd() % 32 != 0;
            self.pcc.addr = next;
            if let Some(to) = code.jump(next, self.pcc.meta, key) {
                id = to.block;
            } else {
                // If everything is forgotten, there is no `from` any more.
                let from = Some(id as usize).filter(|_| near && direct && !code.full());
                match self.find_block(code) {
                    Some(to) => id = to,
                    None => return (max - left, End::Between),
                }
                code.blocks[id as usize].called |= calls;
                key = self.jump_key(code);
                if self.cfg.tlb {
                    code.jumped(next, self.pcc.meta, key, id);
                }
                if let Some(from) = from {
                    code.blocks[from].link[way] = id;
                }
            }
        }
    }

    /// What `exec` had to say, when it did not just go on.
    #[cold]
    fn outcome(&mut self) -> Result<(), Trap> {
        match self.trap.take() {
            Some(t) => Err(t),
            None if self.unusual => Ok(()),
            None => Err(self.illegal()),
        }
    }

    /// One step with nothing taken for granted: it may be an interrupt, or a trap
    /// from fetching. `op` is the instruction at pc if it has been fetched already.
    fn slow_step(&mut self, op: Option<Op>) -> u32 {
        self.inc_instret = self.csr.mcountinhibit & 4 == 0;
        if let Some((n, to)) = self.irq {
            self.enter_trap(n, 0, Some(to));
            self.settle(Ok(()), false);
            return 1;
        }
        let pc = self.pcc.addr;
        let r = match op.map_or_else(|| self.fetch(), Ok) {
            Ok(op) => {
                let mut next = pc.wrapping_add(op.len());
                self.next_pc = next;
                let on = match op.kind {
                    Kind::System => self.exec_other(&op),
                    _ if self.int_mode => self.exec::<true>(&op, pc, &mut next),
                    _ => self.exec::<false>(&op, pc, &mut next),
                };
                if op.kind != Kind::System {
                    self.next_pc = next;
                }
                if on { Ok(()) } else { self.outcome() }
            }
            Err(t) => {
                self.next_pc = pc;
                Err(t)
            }
        };
        // A write to minstret takes the place of counting this instruction.
        self.settle(r, self.inc_instret);
        1
    }

    /// Counts instructions that retired.
    #[inline(always)]
    fn count(&mut self, n: u32) {
        self.csr.minstret = self.csr.minstret.wrapping_add(n as u64);
        self.csr.mcycle = self.csr.mcycle.wrapping_add(n as u64);
    }

    /// Ends a step: takes the trap, moves on to `next_pc` and counts.
    fn settle(&mut self, r: Result<(), Trap>, count: bool) {
        self.unusual = false;
        if let Err(t) = r {
            self.enter_trap(t.cause, t.tval, None);
        }
        self.jump_to(self.next_pc);

        if count && r.is_ok() {
            self.csr.minstret = self.csr.minstret.wrapping_add(1);
        }
        if self.csr.mcountinhibit & 1 == 0 {
            self.csr.mcycle = self.csr.mcycle.wrapping_add(1);
        }
        if self.poll_irqs {
            self.poll_irqs = false;
            self.update_irqs();
        }
    }

    /// Advances pc, or moves to `next_pcc`.
    pub(crate) fn jump_to(&mut self, next: u32) {
        // Staying inside the bounds of an unchanged PCC cannot affect its tag, so only the
        // other cases need the full check.
        match self.next_pcc.take() {
            None if self.pcc_ok && cap::in_bounds(self.pcc_bounds, next, 1) => self.pcc.addr = next,
            new => {
                let base = new.unwrap_or(self.pcc);
                self.pcc = self.fmt.yaddrw(base, next, false);
                self.refresh_pcc();
                if self.prv_changed {
                    self.prv_changed = false;
                    self.refresh_irq();
                }
            }
        }
    }

    /// The `mtime` at which the next enabled timer interrupt is due.
    pub fn next_timer(&self) -> Option<u64> {
        let c = &self.csr;
        let s = (c.stce() && c.mie >> 5 & 1 != 0).then_some(c.stimecmp);
        let m = (c.mie >> 7 & 1 != 0).then(|| self.bus.mtimecmp());
        s.into_iter().chain(m).min().filter(|&t| t != u64::MAX)
    }

    /// Run up to `n` steps, stopping early on WFI with nothing pending, or
    /// when a device wants the host, as at power-off. Returns the number of steps taken.
    pub fn run(&mut self, n: u32) -> u32 {
        self.run_on::<Interpreter>(n)
    }
    /// The same with a host for compiled code: see `compile_at`.
    pub fn run_on<H: Host>(&mut self, n: u32) -> u32 {
        self.wfi = false;
        self.counted = n;
        let mut ran = 0;
        while ran < n {
            if H::COMPILES {
                self.wind();
            }
            ran += self.burst::<H>(n - ran, 1);
            if self.wfi {
                self.wfi = false;
                if self.mip() & self.csr.mie == 0 || self.bus.wants_host() {
                    self.wfi = true;
                    break;
                }
            }
        }
        if H::COMPILES {
            self.waited::<H>(ran);
        }
        ran
    }

    /// From now on, notes what runs, for a `run_on` with a host that records. This is what it
    /// has noted.
    pub fn record(&mut self) -> &mut Recorder {
        let code = self.code();
        if code.recorder.is_none() {
            code.flush();
            code.recorder = Some(Box::default());
        }
        code.recorder.as_mut().unwrap()
    }

    /// What decides, besides pc and the metadata of PCC, which block comes next.
    pub(crate) fn jump_key(&self, code: &CodeCache) -> u32 {
        code.age << 5 | self.fetch_ctx() << 1 | self.cheri_on as u32
    }

    /// The block at pc, if the page is in RAM and all of it is inside the bounds.
    pub(crate) fn find_block(&mut self, code: &mut CodeCache) -> Option<u32> {
        let pc = self.pcc.addr;
        if !self.pcc_ok || !cap::in_bounds(self.pcc_bounds, pc & !0xfff, 0x1000) {
            return None;
        }
        if code.full() {
            code.flush();
        }
        let (slot, page) = self.find_page(code, pc)?;
        match code.head(slot, pc) {
            0 => Some(self.decode_block(code, slot, page + (pc & 0xfff) as usize)),
            id => Some(id),
        }
    }
    /// The slot of the page at an address, and where it is in RAM.
    pub(crate) fn find_page(&mut self, code: &mut CodeCache, va: u32) -> Option<(usize, usize)> {
        let pa = self.translate(va & !0xfff, Acc::Fetch).ok()?;
        let ram = self.bus.ram();
        let at = ram.offset(pa, 0x1000)?;
        let mode = (self.int_mode as u32) << 1 | self.cheri_on as u32;
        let (slot, new) = code.slot(pa, mode, &ram.bytes[at..][..0x1000]);
        if new {
            // The next write to it is to be noticed.
            self.bus.ram_mut().watch(at);
            self.tlb.protect(at);
        }
        Some((slot, at))
    }

    /// Decodes the block at an offset in RAM, for the mode that the slot of its page is for.
    #[cold]
    pub(crate) fn decode_block(&mut self, code: &mut CodeCache, slot: usize, at: usize) -> u32 {
        let ram = self.bus.ram();
        let (int_mode, cheri_on) = code.mode(slot);
        let first = code.ops.len();
        let mut len = 0;
        while code.ops.len() - first < MAX_BLOCK {
            let left = 0x1000 - (at & 0xfff) - len as usize;
            if left == 0 {
                break;
            }
            let lo = ram.load(at + len as usize, 2);
            let op = if lo & 3 != 3 {
                self.decode16(lo, int_mode, cheri_on)
            } else if left == 2 {
                // The rest is on the next page.
                break;
            } else {
                decode(ram.load(at + len as usize + 2, 2) << 16 | lo, int_mode, cheri_on)
            };
            if op.kind == Kind::System {
                if len == 0 {
                    // On its own, after an empty block.
                    let id = code.add(slot, at as u32, first, op.len());
                    code.ops.push(op);
                    return id;
                }
                break;
            }
            code.ops.push(op.within(len));
            len += op.len();
            if op.ends() {
                break;
            }
        }
        code.add(slot, at as u32, first, len)
    }

    pub(crate) fn rvc(&self) -> &rvc::Table {
        &self.rvc_table
    }
    pub(crate) fn decode16(&self, lo: u32, int_mode: bool, cheri_on: bool) -> Op {
        let insn = self.rvc_table.expand(lo as u16, !int_mode);
        decode(insn, int_mode, cheri_on).compressed()
    }

    fn fetch_half(&mut self, va: u32) -> Result<u32, Trap> {
        let pa = self.translate(va, Acc::Fetch)?;
        let ram = self.bus.ram();
        match ram.offset(pa, 2) {
            Some(off) => Ok(ram.load(off, 2)),
            None => Err(Trap { cause: cause::FETCH_ACCESS, tval: va }),
        }
    }

    /// Fetches the instruction at pc, checking everything.
    fn fetch(&mut self) -> Result<Op, Trap> {
        const CHERI: Trap = Trap { cause: cause::CHERI_FETCH, tval: 0 };
        let pc = self.pcc.addr;
        if !self.pcc_ok || !cap::in_bounds(self.pcc_bounds, pc, 2) {
            return Err(CHERI);
        }
        let lo = self.fetch_half(pc)?;
        if lo & 3 != 3 {
            Ok(self.decode16(lo, self.int_mode, self.cheri_on))
        } else {
            let pc2 = pc.wrapping_add(2);
            if !cap::in_bounds(self.pcc_bounds, pc2, 2) {
                return Err(CHERI);
            }
            let hi = self.fetch_half(pc2)?;
            Ok(decode(hi << 16 | lo, self.int_mode, self.cheri_on))
        }
    }

    /// The trap of an illegal instruction, which reports its bits: 16 of them if it
    /// is compressed. It has just been fetched, so this fetch does not trap.
    #[cold]
    fn illegal(&mut self) -> Trap {
        let pc = self.pcc.addr;
        let lo = self.fetch_half(pc).unwrap_or(0);
        let hi = if lo & 3 == 3 { self.fetch_half(pc.wrapping_add(2)).unwrap_or(0) } else { 0 };
        Trap { cause: cause::ILLEGAL, tval: hi << 16 | lo }
    }

    /// Trap entry. `irq` carries the target privilege of an interrupt.
    #[cold]
    fn enter_trap(&mut self, code: u32, tval: u32, irq: Option<Priv>) {
        let to = irq.unwrap_or_else(|| {
            let deleg = (self.csr.medeleg >> code) & 1 != 0;
            if deleg && self.prv <= Priv::S { Priv::S } else { Priv::M }
        });
        let xcause = code | if irq.is_some() { 1 << 31 } else { 0 };
        let epc = self.fmt.yaddrw(self.pcc, self.pcc.addr & !1, true);
        let c = &mut self.csr;
        let tvec = if to == Priv::M {
            c.mstatus_push_m(self.prv);
            c.mcause = xcause;
            c.mtval = tval;
            c.mepc = epc;
            c.mtvec
        } else {
            c.mstatus_push_s(self.prv);
            c.scause = xcause;
            c.stval = tval;
            c.sepc = epc;
            c.stvec
        };
        self.prv = to;
        self.prv_changed = true;
        let mut target = tvec.addr & !3;
        if tvec.addr & 3 == 1 && irq.is_some() {
            target = target.wrapping_add(4 * code);
        }
        // The vector range was checked when xtvec was written.
        self.next_pcc = Some(Cap { addr: target, ..tvec });
        self.next_pc = target;
    }

    /// MRET / SRET.
    pub(crate) fn trap_return(&mut self, from: Priv) {
        self.prv_changed = true;
        let epc = if from == Priv::M {
            self.prv = self.csr.mstatus_pop_m();
            self.csr.mepc
        } else {
            self.prv = self.csr.mstatus_pop_s();
            self.csr.sepc
        };
        self.next_pcc = Some(epc.unsealed());
        self.next_pc = epc.addr;
    }
}
