//! Hart state, the step loop and trap entry/return.

use crate::bus::Bus;
use crate::cap::{self, perm, Cap, CapExt, CapFmt, Reach};
use crate::csr::Csrs;
use crate::decode::{decode, CodeCache, Kind, Op};
use crate::mmu::{Acc, Tlb};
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

pub struct Cpu<B: Bus> {
    pub bus: B,
    pub cfg: Config,
    pub fmt: CapFmt,
    /// Capability registers; x0 stays null. The last one is not a register: it takes
    /// what is written to x0.
    pub x: [Cap; 33],
    /// For each register, what the capability that was last in it as the base of an
    /// access or of address arithmetic can reach. The last one is for ddc.
    pub(crate) reach: [Reach; 33],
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
    pub(crate) asr: bool,
    /// Integer pointer mode in effect for the current instruction.
    pub(crate) int_mode: bool,
    /// CHERI registers and instructions available at this privilege.
    pub(crate) cheri_on: bool,
    pub(crate) irq: Option<(u32, Priv)>,
    /// How data accesses and fetches translate, for the TLB: see mmu.rs.
    pub(crate) data_ctx: u32,
    pub(crate) fetch_ctx: u32,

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
    prv_changed: bool,

    pub(crate) tlb: Tlb,
    code: CodeCache,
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
            x: [Cap::NULL; 33],
            reach: [Reach::NONE; 33],
            pcc: Cap { addr: reset_pc, ..root },
            prv: Priv::M,
            csr: Csrs::reset(root, cfg),
            reservation: None,
            wfi: false,
            ext_irq: 0,
            pcc_ok: false,
            pcc_bounds: (0, 0),
            asr: false,
            int_mode: false,
            cheri_on: false,
            irq: None,
            data_ctx: 0,
            fetch_ctx: 0,
            next_pc: reset_pc,
            next_pcc: None,
            inc_instret: false,
            poll_irqs: false,
            unusual: false,
            prv_changed: false,
            tlb: Tlb::new(),
            code: CodeCache::new(),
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
        self.code.flush();
        self.refresh();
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
        while let Some(page) = self.bus.changed_code() {
            self.code.forget(page);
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
        self.burst(1);
    }

    /// Takes from 1 to `max` steps, stopping early where something out of the
    /// ordinary happens. Returns how many.
    #[inline(always)]
    fn burst(&mut self, max: u32) -> u32 {
        let mut ran = 0;
        if self.irq.is_some() || self.csr.mcountinhibit != 0 {
            return self.slow_step();
        }
        while let Some(page) = self.code_page() {
            let start = self.pcc.addr;
            let before = ran;
            let mut pc = start;
            loop {
                let at = page + ((pc & 0xfff) >> 1) as usize;
                let mut op = self.code.get(at);
                if op.kind == Kind::Blank {
                    op = self.decode_at(at, pc);
                }
                if op.kind <= Kind::System {
                    self.count(ran - before);
                    return if ran > 0 { ran } else { self.slow_step() };
                }
                let mut next = pc.wrapping_add(op.len());
                let r = self.exec(op, pc, &mut next);
                ran += 1;
                if r.is_err() || self.unusual || (next ^ start) >> 12 != 0 {
                    // settle() counts the last one.
                    self.count(ran - before - 1);
                    let more = r.is_ok() && !self.unusual;
                    self.next_pc = next;
                    self.settle(r, true);
                    if more && ran < max {
                        break;
                    }
                    return ran;
                }
                pc = next;
                self.pcc.addr = pc;
                if ran == max {
                    self.count(ran - before);
                    return ran;
                }
            }
        }
        if ran > 0 { ran } else { self.slow_step() }
    }

    /// One step with nothing taken for granted: it may be an interrupt, or a trap
    /// from fetching.
    #[cold]
    fn slow_step(&mut self) -> u32 {
        self.inc_instret = self.csr.mcountinhibit & 4 == 0;
        if let Some((n, to)) = self.irq {
            self.enter_trap(n, 0, Some(to));
            self.settle(Ok(()), false);
        } else {
            let r = self.fetch().and_then(|op| {
                let mut next = self.next_pc;
                let r = self.exec(op, self.pcc.addr, &mut next);
                self.next_pc = next;
                r
            });
            // A write to minstret takes the place of counting this instruction.
            self.settle(r, self.inc_instret);
        }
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
        // Advance pc. Staying inside the bounds of an unchanged PCC cannot
        // affect its tag, so only the other cases need the full check.
        let next = self.next_pc;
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
        self.wfi = false;
        let mut ran = 0;
        while ran < n {
            ran += self.burst(n - ran);
            if self.wfi {
                self.wfi = false;
                if self.mip() & self.csr.mie == 0 || self.bus.wants_host() {
                    self.wfi = true;
                    break;
                }
            }
        }
        ran
    }

    /// The decoded instructions of the page that pc is on, if all of it is inside the
    /// bounds and it is in RAM.
    #[inline(always)]
    fn code_page(&mut self) -> Option<usize> {
        let pc = self.pcc.addr;
        if !self.pcc_ok || !cap::in_bounds(self.pcc_bounds, pc & !0xfff, 0x1000) {
            return None;
        }
        let pa = self.translate(pc, Acc::Fetch).ok()?;
        if !self.bus.is_ram(pa) {
            return None;
        }
        let mode = (self.int_mode as u32) << 1 | self.cheri_on as u32;
        Some(self.code.slot(pa, mode, &mut self.bus))
    }

    /// Fills in one instruction of the page that pc is on.
    #[cold]
    fn decode_at(&mut self, at: usize, pc: u32) -> Op {
        // It does not trap: `code_page` has been here.
        let op = match self.fetch_half(pc) {
            Ok(lo) if lo & 3 == 3 && pc & 0xfff == 0xffe => Op::SPLIT,
            _ => self.fetch().unwrap_or(Op::SPLIT),
        };
        self.code.set(at, op);
        op
    }

    #[inline(always)]
    fn fetch_half(&mut self, va: u32) -> Result<u32, Trap> {
        let pa = self.translate(va, Acc::Fetch)?;
        match self.bus.fetch16(pa) {
            Some(h) => Ok(h as u32),
            None => Err(Trap { cause: cause::FETCH_ACCESS, tval: va }),
        }
    }

    /// Fetches the instruction at pc, checking everything, and sets `next_pc`.
    fn fetch(&mut self) -> Result<Op, Trap> {
        const CHERI: Trap = Trap { cause: cause::CHERI_FETCH, tval: 0 };
        let pc = self.pcc.addr;
        self.next_pc = pc;
        if !self.pcc_ok || !cap::in_bounds(self.pcc_bounds, pc, 2) {
            return Err(CHERI);
        }
        let lo = self.fetch_half(pc)?;
        if lo & 3 != 3 {
            self.next_pc = pc.wrapping_add(2);
            let insn = self.rvc_table.expand(lo as u16, !self.int_mode);
            Ok(decode(insn, self.int_mode, self.cheri_on).compressed())
        } else {
            let pc2 = pc.wrapping_add(2);
            if !cap::in_bounds(self.pcc_bounds, pc2, 2) {
                return Err(CHERI);
            }
            let hi = self.fetch_half(pc2)?;
            self.next_pc = pc.wrapping_add(4);
            Ok(decode(hi << 16 | lo, self.int_mode, self.cheri_on))
        }
    }

    /// The trap of an illegal instruction, which reports its bits: 16 of them if it
    /// is compressed. It has just been fetched, so this fetch does not trap.
    #[cold]
    pub(crate) fn illegal(&mut self) -> Trap {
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
