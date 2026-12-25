//! Control and status registers.

use crate::bus::Bus;
use crate::cap::Cap;
use crate::cpu::{Config, Cpu, Priv};

pub const SIE: u32 = 1 << 1;
pub const MIE: u32 = 1 << 3;
pub const SPIE: u32 = 1 << 5;
pub const MPIE: u32 = 1 << 7;
pub const SPP: u32 = 1 << 8;
pub const VS: u32 = 3 << 9;
pub const MPP: u32 = 3 << 11;
pub const FS: u32 = 3 << 13;
pub const MPRV: u32 = 1 << 17;
pub const SUM: u32 = 1 << 18;
pub const MXR: u32 = 1 << 19;
pub const TVM: u32 = 1 << 20;
pub const TW: u32 = 1 << 21;
pub const TSR: u32 = 1 << 22;
pub const SD: u32 = 1 << 31;

const SSTATUS: u32 = SIE | SPIE | SPP | VS | FS | SUM | MXR | SD;

/// RV32IMAC + S + U + Y.
pub const MISA: u32 = 0x4114_1105;

const ENVCFG_FIOM: u32 = 1;
const ENVCFG_Y: u32 = 1 << 9;
/// STCE, in menvcfgh.
const STCE_H: u32 = 1 << 31;

/// medeleg[31:0]: every standard cause but ecall from M (and the reserved 10, 14).
const MEDELEG: u32 = 0xb3ff;
/// medelegh: causes 32 to 36.
const MEDELEGH: u32 = 0x1f;
const MIDELEG: u32 = 0x222;
const MIE_MASK: u32 = 0xaaa;
const XCAUSE: u32 = 1 << 31 | 0x3f;
/// Largest vectored interrupt number (machine external).
const MAX_IRQ: u32 = 11;

#[derive(Clone, Debug)]
pub struct Csrs {
    pub mstatus: u32,
    pub medeleg: u64,
    pub mideleg: u32,
    pub mie: u32,
    pub mip: u32,
    pub mtvec: Cap,
    pub mscratch: Cap,
    pub mepc: Cap,
    pub mcause: u32,
    pub mtval: u32,
    pub mtidc: Cap,
    pub menvcfg: u32,
    pub menvcfgh: u32,
    pub mcounteren: u32,
    pub mcountinhibit: u32,
    pub mcycle: u64,
    pub minstret: u64,
    pub stvec: Cap,
    pub sscratch: Cap,
    pub sepc: Cap,
    pub scause: u32,
    pub stval: u32,
    pub stidc: Cap,
    pub senvcfg: u32,
    pub scounteren: u32,
    pub satp: u32,
    pub stimecmp: u64,
    pub utidc: Cap,
    pub ddc: Cap,
    /// Nonstandard (pte_caps): bit 0 enable, bit 1 user generation, bit 2
    /// supervisor generation.
    pub ypte: u32,
}

impl Csrs {
    pub fn reset(root: Cap, cfg: Config) -> Self {
        let y = if cfg.ext.hybrid { 0 } else { ENVCFG_Y };
        Csrs {
            mstatus: 0,
            medeleg: 0,
            mideleg: 0,
            mie: 0,
            mip: 0,
            mtvec: root,
            mscratch: Cap::NULL,
            mepc: root,
            mcause: 0,
            mtval: 0,
            mtidc: Cap::NULL,
            menvcfg: y,
            menvcfgh: 0,
            mcounteren: 0,
            mcountinhibit: 0,
            mcycle: 0,
            minstret: 0,
            stvec: root,
            sscratch: Cap::NULL,
            sepc: root,
            scause: 0,
            stval: 0,
            stidc: Cap::NULL,
            senvcfg: y,
            scounteren: 0,
            satp: 0,
            stimecmp: 0,
            utidc: Cap::NULL,
            ddc: root,
            ypte: 0,
        }
    }

    #[inline(always)]
    pub fn menvcfg_y(&self) -> bool {
        self.menvcfg & ENVCFG_Y != 0
    }
    #[inline(always)]
    pub fn senvcfg_y(&self) -> bool {
        self.senvcfg & ENVCFG_Y != 0
    }
    #[inline(always)]
    pub fn stce(&self) -> bool {
        self.menvcfgh & STCE_H != 0
    }

    pub(crate) fn mstatus_push_m(&mut self, from: Priv) {
        let s = self.mstatus;
        let mie = (s & MIE) << 4;
        self.mstatus = s & !(MPIE | MIE | MPP) | mie | (from as u32) << 11;
    }
    pub(crate) fn mstatus_push_s(&mut self, from: Priv) {
        let s = self.mstatus;
        let sie = (s & SIE) << 4;
        self.mstatus = s & !(SPIE | SIE | SPP) | sie | (from as u32 & 1) << 8;
    }
    pub(crate) fn mstatus_pop_m(&mut self) -> Priv {
        let s = self.mstatus;
        let to = Priv::from_bits(s >> 11);
        let mie = (s & MPIE) >> 4;
        self.mstatus = s & !(MIE | MPP) | MPIE | mie;
        if to != Priv::M {
            self.mstatus &= !MPRV;
        }
        to
    }
    pub(crate) fn mstatus_pop_s(&mut self) -> Priv {
        let s = self.mstatus;
        let to = if s & SPP != 0 { Priv::S } else { Priv::U };
        let sie = (s & SPIE) >> 4;
        // Always lands below M, so MPRV clears.
        self.mstatus = s & !(SIE | SPP | MPRV) | SPIE | sie;
        to
    }
}

/// How a CSR relates to YLEN.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Width {
    X,
    /// An XLEN CSR widened to YLEN; the integer-mode view stays XLEN.
    Widened,
    /// A new YLEN CSR; always accessed at full width by CSRRW.
    New,
}

fn width(csr: u32) -> Width {
    match csr {
        0x105 | 0x140 | 0x141 | 0x305 | 0x340 | 0x341 => Width::Widened,
        0x03f | 0x07f | 0x17f | 0x37f => Width::New,
        _ => Width::X,
    }
}

/// An access that must raise an illegal-instruction exception.
pub struct Illegal;

/// The write half of a CSR instruction.
#[derive(Clone, Copy)]
pub enum CsrOp {
    /// CSRRW with a register source.
    Write(Cap),
    /// CSRRWI, CSRRS[I], CSRRC[I]: clear these bits, then set those.
    Modify { and: u32, or: u32 },
    /// CSRRS/C with x0 or a zero immediate.
    ReadOnly,
}

impl<B: Bus> Cpu<B> {
    fn csr_exists(&self, csr: u32) -> bool {
        match csr {
            // Unprivileged
            0x03f => self.cfg.ext.hybrid && self.cheri_on,
            0x07f | 0x17f | 0x37f => self.cheri_on,
            0xc00..=0xc1f | 0xc80..=0xc9f => true,
            // Supervisor
            0x100 | 0x104..=0x106 | 0x10a | 0x140..=0x144 | 0x14d | 0x15d | 0x180 => true,
            0x5c0 => self.cfg.pte_caps,
            // Machine
            0x300..=0x306 | 0x30a | 0x310 | 0x312 | 0x31a | 0x320 | 0x323..=0x33f => true,
            0x340..=0x344 => true,
            0xb00 | 0xb02..=0xb1f | 0xb80 | 0xb82..=0xb9f => true,
            0xf11..=0xf15 => true,
            _ => false,
        }
    }

    fn csr_allowed(&self, csr: u32, write: bool) -> bool {
        let need = csr >> 8 & 3;
        let prv = self.prv as u32;
        if !self.csr_exists(csr) || prv < need || (write && csr >> 10 == 3) {
            return false;
        }
        // Thread ID CSRs need ASR only to write; everything privileged needs
        // it both ways.
        let needs_asr = if matches!(csr, 0x07f | 0x17f | 0x37f) { write } else { need != 0 };
        if needs_asr && !self.asr {
            return false;
        }
        let c = &self.csr;
        match csr {
            0x180 => self.prv != Priv::S || c.mstatus & TVM == 0,
            0xc00..=0xc1f | 0xc80..=0xc9f => {
                let bit = 1 << (csr & 0x1f);
                match self.prv {
                    Priv::M => true,
                    Priv::S => c.mcounteren & bit != 0,
                    Priv::U => c.mcounteren & c.scounteren & bit != 0,
                }
            }
            0x14d | 0x15d => {
                self.prv == Priv::M || (c.mcounteren & 2 != 0 && c.stce())
            }
            _ => true,
        }
    }

    /// Execute a CSR instruction and return the value for rd.
    pub(crate) fn csr_op(&mut self, csr: u32, op: CsrOp) -> Result<Cap, Illegal> {
        if !self.csr_allowed(csr, !matches!(op, CsrOp::ReadOnly)) {
            return Err(Illegal);
        }
        let w = width(csr);
        if w == Width::X {
            let old = self.csr_read(csr);
            match op {
                CsrOp::ReadOnly => return Ok(Cap::int(old)),
                CsrOp::Write(v) => self.csr_write(csr, v.addr),
                // The external line shows in SEIP but is not written back to it.
                CsrOp::Modify { and, or } if csr == 0x344 => {
                    self.csr_write(csr, self.csr.mip & and | or)
                }
                CsrOp::Modify { and, or } => self.csr_write(csr, old & and | or),
            }
            self.refresh();
            return Ok(Cap::int(old));
        }
        let full = !self.int_mode || w == Width::New;
        let old = *self.ycsr(csr);
        match op {
            CsrOp::ReadOnly => {}
            CsrOp::Write(v) if full => {
                self.ycsr_write_cap(csr, v);
            }
            CsrOp::Write(v) => self.ycsr_write_addr(csr, v.addr),
            CsrOp::Modify { and, or } => self.ycsr_write_addr(csr, old.addr & and | or),
        }
        Ok(if full { old } else { Cap::int(old.addr) })
    }

    fn ycsr(&mut self, csr: u32) -> &mut Cap {
        let c = &mut self.csr;
        match csr {
            0x03f => &mut c.ddc,
            0x07f => &mut c.utidc,
            0x17f => &mut c.stidc,
            0x37f => &mut c.mtidc,
            0x105 => &mut c.stvec,
            0x140 => &mut c.sscratch,
            0x141 => &mut c.sepc,
            0x305 => &mut c.mtvec,
            0x340 => &mut c.mscratch,
            _ => &mut c.mepc,
        }
    }

    /// Full-width write. Malformed capabilities lose their tag on the way in.
    fn ycsr_write_cap(&mut self, csr: u32, mut v: Cap) {
        v.tag &= !self.fmt.malformed(v.meta);
        let v = match csr {
            0x105 | 0x305 => {
                let a = legal_tvec(self.ycsr(csr).addr, v.addr);
                self.check_tvec(self.fmt.yaddrw(v, a, false))
            }
            0x141 | 0x341 => self.fmt.yaddrw(v, v.addr & !1, true),
            _ => v,
        };
        *self.ycsr(csr) = v;
    }

    /// Address-only write, with YADDRW semantics on the rest.
    fn ycsr_write_addr(&mut self, csr: u32, v: u32) {
        let old = *self.ycsr(csr);
        let new = match csr {
            0x105 | 0x305 => {
                self.check_tvec(self.fmt.yaddrw(old, legal_tvec(old.addr, v), false))
            }
            0x141 | 0x341 => self.fmt.yaddrw(old, v & !1, false),
            _ => self.fmt.yaddrw(old, v, false),
        };
        *self.ycsr(csr) = new;
    }

    /// Clear the tag unless every address a trap may vector to is
    /// representable.
    fn check_tvec(&self, mut c: Cap) -> Cap {
        let base = c.addr & !3;
        let (mut ok, _) = self.fmt.set_addr(c, base);
        if c.addr & 3 == 1 {
            ok &= self.fmt.set_addr(c, base.wrapping_add(4 * MAX_IRQ)).0;
        }
        c.tag &= ok;
        c
    }

    fn csr_read(&self, csr: u32) -> u32 {
        let c = &self.csr;
        let hi = |v: u64| (v >> 32) as u32;
        match csr {
            0x100 => c.mstatus & SSTATUS,
            0x104 => c.mie & c.mideleg,
            0x106 => c.scounteren,
            0x10a => c.senvcfg,
            0x142 => c.scause,
            0x143 => c.stval,
            0x144 => self.mip() & c.mideleg,
            0x14d => c.stimecmp as u32,
            0x15d => hi(c.stimecmp),
            0x180 => c.satp,
            0x300 => c.mstatus,
            0x301 => MISA,
            0x302 => c.medeleg as u32,
            0x303 => c.mideleg,
            0x304 => c.mie,
            0x306 => c.mcounteren,
            0x30a => c.menvcfg,
            0x312 => hi(c.medeleg),
            0x31a => c.menvcfgh,
            0x320 => c.mcountinhibit,
            0x342 => c.mcause,
            0x343 => c.mtval,
            0x344 => self.mip(),
            0x5c0 => c.ypte,
            0xb00 | 0xc00 => c.mcycle as u32,
            0xb80 | 0xc80 => hi(c.mcycle),
            0xb02 | 0xc02 => c.minstret as u32,
            0xb82 | 0xc82 => hi(c.minstret),
            0xc01 => self.bus.time() as u32,
            0xc81 => hi(self.bus.time()),
            // mstatush, ID registers, and counters that are hardwired to zero.
            _ => 0,
        }
    }

    fn write_mstatus(&mut self, v: u32) {
        let mut m = SIE | MIE | SPIE | MPIE | SPP | MPRV | SUM | MXR | TVM | TW | TSR;
        if self.cfg.sail_compat {
            m |= FS | VS;
        }
        let mpp = match v & MPP {
            // 2 is not a privilege mode; fall back to U.
            x if x == 2 << 11 => 0,
            x => x,
        };
        let mut s = v & m | mpp;
        if s & FS == FS || s & VS == VS {
            s |= SD;
        }
        self.csr.mstatus = s;
    }

    fn csr_write(&mut self, csr: u32, v: u32) {
        let lo = |r: &mut u64| *r = *r & !0xffff_ffff | v as u64;
        let hi = |r: &mut u64| *r = *r & 0xffff_ffff | (v as u64) << 32;
        let envcfg = if self.cfg.ext.hybrid {
            v & (ENVCFG_FIOM | ENVCFG_Y)
        } else {
            v & ENVCFG_FIOM | ENVCFG_Y
        };
        let c = &mut self.csr;
        match csr {
            0x100 => {
                let m = c.mstatus & !SSTATUS | v & SSTATUS;
                self.write_mstatus(m);
            }
            0x104 => c.mie = c.mie & !c.mideleg | v & c.mideleg,
            0x106 => c.scounteren = v & 7,
            0x10a => c.senvcfg = envcfg,
            0x142 => c.scause = v & XCAUSE,
            0x143 => c.stval = v,
            0x144 => {
                let m = c.mideleg & 2;
                c.mip = c.mip & !m | v & m;
            }
            0x14d => {
                lo(&mut c.stimecmp);
                self.poll_irqs = true;
            }
            0x15d => {
                hi(&mut c.stimecmp);
                self.poll_irqs = true;
            }
            0x180 => {
                // 9-bit ASID, 32-bit physical addresses.
                c.satp = v & !(3 << 20);
                self.tlb.flush();
            }
            0x300 => self.write_mstatus(v),
            0x302 => c.medeleg = c.medeleg & !0xffff_ffff | (v & MEDELEG) as u64,
            0x303 => c.mideleg = v & MIDELEG,
            0x304 => c.mie = v & MIE_MASK,
            0x306 => c.mcounteren = v & 7,
            0x30a => c.menvcfg = envcfg,
            0x312 => c.medeleg = c.medeleg & 0xffff_ffff | ((v & MEDELEGH) as u64) << 32,
            0x31a => {
                c.menvcfgh = v & STCE_H;
                self.poll_irqs = true;
            }
            0x320 => c.mcountinhibit = v & 5,
            0x342 => c.mcause = v & XCAUSE,
            0x343 => c.mtval = v,
            0x344 => {
                // SEIP and SSIP; STIP too unless Sstc drives it.
                let m = if c.stce() { 0x202 } else { 0x222 };
                c.mip = c.mip & !m | v & m;
            }
            0x5c0 => {
                c.ypte = v & 7;
                self.tlb.flush();
            }
            0xb00 => lo(&mut c.mcycle),
            0xb80 => hi(&mut c.mcycle),
            0xb02 => {
                lo(&mut c.minstret);
                self.inc_instret = false;
            }
            0xb82 => {
                hi(&mut c.minstret);
                self.inc_instret = false;
            }
            // misa, mstatush, and counters that are hardwired to zero.
            _ => {}
        }
    }
}

/// xtvec.MODE is WARL: reserved modes keep the old one.
fn legal_tvec(old: u32, new: u32) -> u32 {
    if new & 2 != 0 { new & !3 | old & 3 } else { new }
}
