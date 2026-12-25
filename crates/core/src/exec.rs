//! Instruction decode and execution.

use crate::bus::Bus;
use crate::cap::{self, perm, Cap};
use crate::cpu::{cause, Cpu, Priv, Trap};
use crate::csr::{CsrOp, TSR, TVM, TW};
use crate::mmu::{Acc, PG_Y};

const fn trap<T>(cause: u32, tval: u32) -> Result<T, Trap> {
    Err(Trap { cause, tval })
}

#[inline(always)]
fn imm_i(insn: u32) -> u32 {
    ((insn as i32) >> 20) as u32
}
#[inline(always)]
fn imm_s(insn: u32) -> u32 {
    ((insn as i32) >> 25 << 5) as u32 | insn >> 7 & 0x1f
}
#[inline(always)]
fn imm_b(insn: u32) -> u32 {
    ((insn as i32) >> 31 << 12) as u32
        | (insn >> 7 & 1) << 11
        | (insn >> 25 & 0x3f) << 5
        | (insn >> 8 & 0xf) << 1
}
#[inline(always)]
fn imm_j(insn: u32) -> u32 {
    ((insn as i32) >> 31 << 20) as u32
        | insn & 0xf_f000
        | (insn >> 20 & 1) << 11
        | (insn >> 21 & 0x3ff) << 1
}

impl<B: Bus> Cpu<B> {
    #[inline(always)]
    fn w(&mut self, rd: usize, v: Cap) {
        self.x[rd] = v;
        self.x[0] = Cap::NULL;
    }
    #[inline(always)]
    fn wi(&mut self, rd: usize, v: u32) {
        self.w(rd, Cap::int(v));
    }

    /// Execute `insn`. `raw` is what mtval reports if it is illegal (the
    /// 16-bit parcel, for compressed instructions).
    #[inline(always)]
    pub(crate) fn execute(&mut self, insn: u32, raw: u32) -> Result<(), Trap> {
        match self.dispatch(insn) {
            Ok(true) => Ok(()),
            Ok(false) => trap(cause::ILLEGAL, raw),
            Err(t) => Err(t),
        }
    }

    /// Ok(false) means the instruction is illegal here.
    #[inline(always)]
    fn dispatch(&mut self, insn: u32) -> Result<bool, Trap> {
        let rd = (insn >> 7 & 31) as usize;
        let rs1 = (insn >> 15 & 31) as usize;
        let rs2 = (insn >> 20 & 31) as usize;
        let f3 = insn >> 12 & 7;
        let f7 = insn >> 25;
        match insn & 0x7f {
            // LUI
            0x37 => self.wi(rd, insn & !0xfff),
            // AUIPC
            0x17 => {
                let v = self.pcc.addr.wrapping_add(insn & !0xfff);
                if self.int_mode {
                    self.wi(rd, v);
                } else {
                    let (ok, mut c) = self.fmt.set_addr(self.pcc, v);
                    c.tag &= ok;
                    self.w(rd, c);
                }
            }
            // JAL
            0x6f => {
                let link = self.link();
                self.next_pc = self.pcc.addr.wrapping_add(imm_j(insn));
                self.w(rd, link);
            }
            // JALR
            0x67 if f3 == 0 => {
                let src = self.x[rs1];
                let imm = imm_i(insn);
                let target = src.addr.wrapping_add(imm) & !1;
                let link = self.link();
                self.w(rd, link);
                self.next_pc = target;
                if !self.int_mode {
                    let c = if imm == 0 && src.addr & 1 == 0 { src.unsealed() } else { src };
                    self.next_pcc = Some(self.fmt.yaddrw(c, target, false));
                }
            }
            // Branches
            0x63 => {
                let (a, b) = (self.x[rs1].addr, self.x[rs2].addr);
                let take = match f3 {
                    0 => a == b,
                    1 => a != b,
                    4 => (a as i32) < b as i32,
                    5 => a as i32 >= b as i32,
                    6 => a < b,
                    7 => a >= b,
                    _ => return Ok(false),
                };
                if take {
                    self.next_pc = self.pcc.addr.wrapping_add(imm_b(insn));
                }
            }
            // Loads
            0x03 => {
                let size = 1 << (f3 & 3);
                if f3 == 3 || f3 >= 6 || self.reserved_base(rs1) {
                    return Ok(false);
                }
                let v = self.load(rs1, imm_i(insn), size)?;
                self.wi(rd, match f3 {
                    0 => v as u8 as i8 as u32,
                    1 => v as u16 as i16 as u32,
                    _ => v,
                });
            }
            // Stores
            0x23 => {
                if f3 > 2 || self.reserved_base(rs1) {
                    return Ok(false);
                }
                self.store(rs1, imm_s(insn), 1 << f3, self.x[rs2].addr)?;
            }
            // OP-IMM
            0x13 => {
                let a = self.x[rs1].addr;
                let imm = imm_i(insn);
                let sh = rs2 as u32;
                let v = match f3 {
                    0 => a.wrapping_add(imm),
                    1 if f7 == 0 => a << sh,
                    2 => ((a as i32) < imm as i32) as u32,
                    3 => (a < imm) as u32,
                    4 => a ^ imm,
                    5 if f7 == 0 => a >> sh,
                    5 if f7 == 0x20 => (a as i32 >> sh) as u32,
                    6 => a | imm,
                    7 => a & imm,
                    _ => return Ok(false),
                };
                self.wi(rd, v);
            }
            // OP
            0x33 => {
                let (a, b) = (self.x[rs1].addr, self.x[rs2].addr);
                let v = match (f7, f3) {
                    (0, 0) => a.wrapping_add(b),
                    (0x20, 0) => a.wrapping_sub(b),
                    (0, 1) => a << (b & 31),
                    (0, 2) => ((a as i32) < b as i32) as u32,
                    (0, 3) => (a < b) as u32,
                    (0, 4) => a ^ b,
                    (0, 5) => a >> (b & 31),
                    (0x20, 5) => (a as i32 >> (b & 31)) as u32,
                    (0, 6) => a | b,
                    (0, 7) => a & b,
                    (1, _) => muldiv(f3, a, b),
                    _ => return Ok(false),
                };
                self.wi(rd, v);
            }
            // FENCE, FENCE.I. One hart, no instruction cache: both are no-ops.
            0x0f => return Ok(f3 <= 1),
            // AMO
            0x2f => return self.amo(insn, rd, rs1, rs2),
            // SYSTEM
            0x73 => return self.system(insn, rd, rs1, rs2, f3),
            // RVY
            0x7b => return self.rvy(insn, rd, rs1, rs2, f3, f7),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Link value: a sealed entry in capability mode, else an integer.
    #[inline(always)]
    fn link(&self) -> Cap {
        if self.int_mode {
            Cap::int(self.next_pc)
        } else {
            Cap { addr: self.next_pc, ..self.pcc }.sealed_entry()
        }
    }

    /// Memory instructions based on x0 are reserved in capability mode.
    #[inline(always)]
    fn reserved_base(&self, rs1: usize) -> bool {
        rs1 == 0 && !self.int_mode
    }

    /// The authorising capability and effective address of an access.
    #[inline(always)]
    fn authority(&self, rs1: usize, off: u32) -> (Cap, u32) {
        let base = self.x[rs1];
        let auth = if self.int_mode { self.csr.ddc } else { base };
        (auth, base.addr.wrapping_add(off))
    }

    #[inline(always)]
    fn load(&mut self, rs1: usize, off: u32, size: u32) -> Result<u32, Trap> {
        let (auth, va) = self.authority(rs1, off);
        if !self.fmt.authorizes(auth, va, size, perm::R) {
            return trap(cause::CHERI_LOAD, va);
        }
        if va & (size - 1) == 0 {
            return self.load_piece(va, size);
        }
        // Misaligned: split into naturally aligned pieces, low address first.
        let part = 1 << va.trailing_zeros();
        let mut v = 0;
        let mut i = 0;
        while i < size {
            v |= self.load_piece(va.wrapping_add(i), part)? << (8 * i);
            i += part;
        }
        Ok(v)
    }

    #[inline(always)]
    fn load_piece(&mut self, va: u32, size: u32) -> Result<u32, Trap> {
        let pa = self.translate(va, Acc::Load)?;
        let v = self.bus.load(pa, size).ok_or(Trap { cause: cause::LOAD_ACCESS, tval: va })?;
        // Reading a device can change its interrupt line.
        self.poll_irqs |= !self.bus.is_ram(pa);
        Ok(v)
    }

    #[inline(always)]
    fn store(&mut self, rs1: usize, off: u32, size: u32, v: u32) -> Result<(), Trap> {
        let (auth, va) = self.authority(rs1, off);
        if !self.fmt.authorizes(auth, va, size, perm::W) {
            return trap(cause::CHERI_STORE, va);
        }
        if va & (size - 1) == 0 {
            return self.store_piece(va, size, v);
        }
        let part = 1 << va.trailing_zeros();
        let mut i = 0;
        while i < size {
            self.store_piece(va.wrapping_add(i), part, v >> (8 * i))?;
            i += part;
        }
        Ok(())
    }

    #[inline(always)]
    fn store_piece(&mut self, va: u32, size: u32, v: u32) -> Result<(), Trap> {
        let pa = self.translate(va, Acc::Store)?;
        self.store_pa(pa, va, size, v)
    }

    #[inline(always)]
    fn store_pa(&mut self, pa: u32, va: u32, size: u32, v: u32) -> Result<(), Trap> {
        match self.bus.store(pa, size, v) {
            Some(device) => {
                self.poll_irqs |= device;
                Ok(())
            }
            None => trap(cause::STORE_ACCESS, va),
        }
    }

    fn amo(&mut self, insn: u32, rd: usize, rs1: usize, rs2: usize) -> Result<bool, Trap> {
        let f5 = insn >> 27;
        if insn >> 12 & 7 != 2 || self.reserved_base(rs1) {
            return Ok(false);
        }
        let (auth, va) = self.authority(rs1, 0);
        match f5 {
            // LR.W
            2 if rs2 == 0 => {
                if !self.fmt.authorizes(auth, va, 4, perm::R) {
                    return trap(cause::CHERI_LOAD, va);
                }
                if va & 3 != 0 {
                    return trap(cause::LOAD_ALIGN, va);
                }
                let pa = self.translate(va, Acc::Load)?;
                if !self.bus.is_ram(pa) {
                    return trap(cause::LOAD_ACCESS, va);
                }
                let v = self.bus.load(pa, 4).unwrap_or(0);
                self.reservation = Some(pa);
                self.wi(rd, v);
            }
            // SC.W
            3 => {
                if !self.fmt.authorizes(auth, va, 4, perm::W) {
                    return trap(cause::CHERI_STORE, va);
                }
                if va & 3 != 0 {
                    return trap(cause::STORE_ALIGN, va);
                }
                let pa = self.translate(va, Acc::Store)?;
                if !self.bus.is_ram(pa) {
                    return trap(cause::STORE_ACCESS, va);
                }
                let ok = self.reservation.take() == Some(pa);
                if ok {
                    self.store_pa(pa, va, 4, self.x[rs2].addr)?;
                }
                self.wi(rd, !ok as u32);
            }
            0 | 1 | 4 | 8 | 12 | 16 | 20 | 24 | 28 => {
                if !self.fmt.authorizes(auth, va, 4, perm::R | perm::W) {
                    return trap(cause::CHERI_STORE, va);
                }
                if va & 3 != 0 {
                    return trap(cause::STORE_ALIGN, va);
                }
                let pa = self.translate(va, Acc::Amo)?;
                if !self.bus.is_ram(pa) {
                    return trap(cause::STORE_ACCESS, va);
                }
                let m = self.bus.load(pa, 4).unwrap_or(0);
                let r = self.x[rs2].addr;
                let v = match f5 {
                    0 => r.wrapping_add(m),
                    1 => r,
                    4 => r ^ m,
                    8 => r | m,
                    12 => r & m,
                    16 => (r as i32).min(m as i32) as u32,
                    20 => (r as i32).max(m as i32) as u32,
                    24 => r.min(m),
                    _ => r.max(m),
                };
                self.store_pa(pa, va, 4, v)?;
                self.wi(rd, m);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn system(
        &mut self,
        insn: u32,
        rd: usize,
        rs1: usize,
        rs2: usize,
        f3: u32,
    ) -> Result<bool, Trap> {
        if f3 == 0 {
            return self.system_priv(insn, rd, rs2);
        }
        if f3 == 4 {
            return Ok(false);
        }
        let uimm = rs1 as u32;
        let src = if f3 & 4 != 0 { Cap::int(uimm) } else { self.x[rs1] };
        let op = match (f3 & 3, rs1) {
            // CSRRWI writes an address, never metadata.
            (1, _) if f3 & 4 != 0 => CsrOp::Modify { and: 0, or: uimm },
            (1, _) => CsrOp::Write(src),
            (_, 0) => CsrOp::ReadOnly,
            (2, _) => CsrOp::Modify { and: !0, or: src.addr },
            _ => CsrOp::Modify { and: !src.addr, or: 0 },
        };
        match self.csr_op(insn >> 20, op) {
            Ok(v) => self.w(rd, v),
            Err(_) => return Ok(false),
        }
        Ok(true)
    }

    fn system_priv(&mut self, insn: u32, rd: usize, _rs2: usize) -> Result<bool, Trap> {
        let status = self.csr.mstatus;
        // SFENCE.VMA
        if insn >> 25 == 0b0001001 && rd == 0 {
            if self.prv == Priv::U || (self.prv == Priv::S && status & TVM != 0) {
                return Ok(false);
            }
            self.tlb.flush();
            return Ok(true);
        }
        match insn {
            // ECALL, EBREAK
            0x0000_0073 => return trap(cause::ECALL_U + self.prv as u32, 0),
            0x0010_0073 => return trap(cause::BREAKPOINT, self.pcc.addr),
            // MRET
            0x3020_0073 => {
                if self.prv != Priv::M || !self.asr {
                    return Ok(false);
                }
                self.trap_return(Priv::M);
            }
            // SRET
            0x1020_0073 => {
                let denied = self.prv == Priv::U || (self.prv == Priv::S && status & TSR != 0);
                if denied || !self.asr {
                    return Ok(false);
                }
                self.trap_return(Priv::S);
            }
            // WFI
            0x1050_0073 => {
                if self.prv == Priv::U || (self.prv == Priv::S && status & TW != 0) {
                    return Ok(false);
                }
                self.wfi = true;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    #[inline(always)]
    fn rvy(
        &mut self,
        insn: u32,
        rd: usize,
        rs1: usize,
        rs2: usize,
        f3: u32,
        f7: u32,
    ) -> Result<bool, Trap> {
        if !self.cheri_on {
            return Ok(false);
        }
        let a = self.x[rs1];
        match f3 {
            // LY
            1 => {
                if self.reserved_base(rs1) {
                    return Ok(false);
                }
                let c = self.load_cap(rs1, imm_i(insn), false)?;
                self.w(rd, c);
                Ok(true)
            }
            // SY
            2 => {
                if self.reserved_base(rs1) {
                    return Ok(false);
                }
                self.store_cap(rs1, imm_s(insn), self.x[rs2])?;
                Ok(true)
            }
            // YADDI
            4 => {
                let c = self.fmt.yaddrw(a, a.addr.wrapping_add(imm_i(insn)), false);
                self.w(rd, c);
                Ok(true)
            }
            // YBNDSWI
            5 if insn >> 29 == 7 => {
                let len = cap::ybndswi_len(insn >> 20 & 0x1ff);
                let c = self.fmt.set_bounds(a, len, true);
                self.w(rd, c);
                Ok(true)
            }
            3 => self.amo_cap(insn, rd, rs1, rs2),
            0 => Ok(self.rvy_reg(rd, rs1, rs2, f7)),
            _ => Ok(false),
        }
    }

    fn rvy_reg(&mut self, rd: usize, rs1: usize, rs2: usize, f7: u32) -> bool {
        let (a, b) = (self.x[rs1], self.x[rs2]);
        let hybrid = self.cfg.ext.hybrid;
        let fmt = &self.fmt;
        let v = match f7 {
            0b1111010 => Cap::int(match rs2 {
                0 => fmt.bounds(a).map_or(0, |(base, _)| base),
                1 => fmt.ypermr(a.meta),
                2 => fmt.bounds(a).map_or(0, |(_, top)| top.min(u32::MAX as u64) as u32),
                3 => fmt.bounds(a).map_or(0, |(base, top)| {
                    top.saturating_sub(base as u64).min(u32::MAX as u64) as u32
                }),
                4 => a.tag as u32,
                5 => a.sealed() as u32,
                6 if hybrid => fmt.int_mode(a.meta) as u32,
                7 => a.meta,
                _ => return false,
            }),
            0b1111000 if rs2 == 0 => Cap::int(cap::yamask(a.addr)),
            0b0000011 if rs2 == 0 => a,
            0b0000011 => fmt.yaddrw(a, a.addr.wrapping_add(b.addr), false),
            0b0000001 => Cap { addr: a.addr, meta: b.addr, tag: false },
            0b0000110 => Cap::int((a == b) as u32),
            0b0000111 => fmt.yunseals(a, b),
            0b0001011 => fmt.yaddrw(a, b.addr, false),
            0b0001110 => Cap::int((a.tag == b.tag && fmt.is_subset(b, a)) as u32),
            0b0001111 => fmt.ybld(a, b),
            0b0010011 => fmt.ypermc(a, b.addr),
            0b0010111 if rs1 == 0 => fmt.yseale(b),
            0b0011011 => fmt.set_bounds(a, b.addr, true),
            0b0100011 => fmt.set_bounds(a, b.addr, false),
            // YMODEW
            0b0101011 if hybrid && rd != 0 => {
                if a.sealed() || fmt.malformed(a.meta) {
                    Cap { tag: false, ..a }
                } else if fmt.perms(a.meta) & perm::X != 0 {
                    Cap { meta: fmt.with_mode(a.meta, b.addr & 1 != 0), ..a }
                } else {
                    a
                }
            }
            // YMODESWY, YMODESWI
            0b0101011 if hybrid && rs1 == 0 && rs2 <= 1 => {
                let meta = fmt.with_mode(self.pcc.meta, rs2 == 1);
                self.next_pcc = Some(Cap { meta, ..self.pcc });
                return true;
            }
            _ => return false,
        };
        self.w(rd, v);
        true
    }

    /// Checks shared by all capability-sized accesses.
    #[inline(always)]
    fn cap_access(&self, auth: Cap, va: u32, need: u32) -> Result<(), Trap> {
        let load = need == perm::R;
        if !self.fmt.authorizes(auth, va, 8, need) {
            return trap(if load { cause::CHERI_LOAD } else { cause::CHERI_STORE }, va);
        }
        if va & 7 != 0 {
            return trap(if load { cause::LOAD_ACCESS } else { cause::STORE_ACCESS }, va);
        }
        Ok(())
    }

    /// What a capability read from memory looks like through `auth` and the
    /// page it came from.
    #[inline(always)]
    fn loaded(&self, auth: Cap, attr: u32, (bits, mut tag): (u64, bool)) -> Cap {
        let p = self.fmt.perms(auth.meta);
        tag &= p & perm::C != 0 && attr & PG_Y != 0;
        self.fmt.legalize_loaded(Cap::from_bits(bits, tag), p)
    }

    #[inline(always)]
    fn load_cap(&mut self, rs1: usize, off: u32, reserve: bool) -> Result<Cap, Trap> {
        let (auth, va) = self.authority(rs1, off);
        self.cap_access(auth, va, perm::R)?;
        let (pa, attr) = self.translate_attr(va, Acc::Load, false)?;
        let raw = self.bus.load_cap(pa).ok_or(Trap { cause: cause::LOAD_ACCESS, tval: va })?;
        if self.cfg.pte_caps && raw.1 && self.fmt.perms(auth.meta) & perm::C != 0 && self.cap_load_traps(attr)
        {
            return trap(cause::CAP_LOAD_PAGE, va);
        }
        if reserve {
            self.reservation = Some(pa);
        }
        Ok(self.loaded(auth, attr, raw))
    }

    /// The value a capability store through `auth` writes.
    #[inline(always)]
    fn stored(&self, auth: Cap, mut c: Cap) -> Cap {
        let p = self.fmt.perms(auth.meta);
        c.tag &= p & perm::C != 0;
        self.fmt.legalize_stored(c, p)
    }

    #[inline(always)]
    fn store_cap(&mut self, rs1: usize, off: u32, c: Cap) -> Result<(), Trap> {
        let (auth, va) = self.authority(rs1, off);
        self.cap_access(auth, va, perm::W)?;
        let c = self.stored(auth, c);
        let (pa, _) = self.translate_attr(va, Acc::Store, c.tag)?;
        self.bus
            .store_cap(pa, c.bits(), c.tag)
            .ok_or(Trap { cause: cause::STORE_ACCESS, tval: va })
    }

    /// LR.Y, SC.Y, AMOSWAP.Y
    fn amo_cap(&mut self, insn: u32, rd: usize, rs1: usize, rs2: usize) -> Result<bool, Trap> {
        if self.reserved_base(rs1) {
            return Ok(false);
        }
        let (auth, va) = self.authority(rs1, 0);
        let fault = Trap { cause: cause::STORE_ACCESS, tval: va };
        match insn >> 27 {
            2 if rs2 == 0 => {
                let c = self.load_cap(rs1, 0, true)?;
                self.w(rd, c);
            }
            3 => {
                self.cap_access(auth, va, perm::W)?;
                let c = self.stored(auth, self.x[rs2]);
                let (pa, _) = self.translate_attr(va, Acc::Store, c.tag)?;
                let ok = self.reservation == Some(pa);
                // The Sail model skips the physical check when the
                // reservation is lost, unlike for SC.W.
                if !self.bus.is_ram(pa) && (ok || !self.cfg.sail_compat) {
                    return Err(fault);
                }
                if ok {
                    self.bus.store_cap(pa, c.bits(), c.tag).ok_or(fault)?;
                }
                self.reservation = None;
                self.wi(rd, !ok as u32);
            }
            1 => {
                self.cap_access(auth, va, perm::R | perm::W)?;
                let c = self.stored(auth, self.x[rs2]);
                let (pa, attr) = self.translate_attr(va, Acc::Amo, c.tag)?;
                let raw = self.bus.load_cap(pa).ok_or(fault)?;
                let sees_tag = raw.1 && self.fmt.perms(auth.meta) & perm::C != 0;
                if sees_tag && self.cap_load_traps(attr) {
                    return trap(cause::CAP_LOAD_PAGE, va);
                }
                self.bus.store_cap(pa, c.bits(), c.tag).ok_or(fault)?;
                let v = self.loaded(auth, attr, raw);
                self.w(rd, v);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn muldiv(f3: u32, a: u32, b: u32) -> u32 {
    let (sa, sb) = (a as i32, b as i32);
    match f3 {
        0 => a.wrapping_mul(b),
        1 => ((sa as i64 * sb as i64) >> 32) as u32,
        2 => ((sa as i64 * b as i64) >> 32) as u32,
        3 => ((a as u64 * b as u64) >> 32) as u32,
        4 if b == 0 => u32::MAX,
        4 => sa.wrapping_div(sb) as u32,
        5 => a.checked_div(b).unwrap_or(u32::MAX),
        6 if b == 0 => a,
        6 => sa.wrapping_rem(sb) as u32,
        _ => a.checked_rem(b).unwrap_or(a),
    }
}
