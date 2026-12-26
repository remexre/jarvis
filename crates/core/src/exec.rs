//! Instruction execution.

use crate::bus::Bus;
use crate::cap::{self, perm, Cap, Reach};
use crate::cpu::{cause, Cpu, Priv, Trap};
use crate::csr::{CsrOp, TSR, TVM, TW};
use crate::decode::{Kind, Op};
use crate::mmu::{Acc, PG_Y};

const fn trap<T>(cause: u32, tval: u32) -> Result<T, Trap> {
    Err(Trap { cause, tval })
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

    /// Execute a decoded instruction. `pc` is where its block starts, or it itself if it is
    /// on its own, and `next` is the address after them, which a jump changes. Returns
    /// whether to just go on. If not, there is a trap, or something is `unusual`, or the
    /// instruction is illegal. INT is integer pointer mode.
    #[inline(always)]
    pub(crate) fn exec<const INT: bool>(&mut self, op: &Op, pc: u32, next: &mut u32) -> bool {
        let (rd, rs1, rs2, imm) = (op.rd(), op.rs1(), op.rs2(), op.imm);
        macro_rules! set {
            ($v:expr) => {{
                let v: u32 = $v;
                self.x[rd] = Cap::int(v)
            }};
        }
        macro_rules! a {
            () => {
                self.x[rs1].addr
            };
        }
        macro_rules! b {
            () => {
                self.x[rs2].addr
            };
        }
        macro_rules! branch {
            ($take:expr) => {
                if $take {
                    *next = pc.wrapping_add(imm);
                }
            };
        }
        match op.kind {
            Kind::Nop => {}
            Kind::Li => set!(imm),
            Kind::AuipcX => set!(pc.wrapping_add(imm)),
            Kind::AuipcY => {
                let to = pc.wrapping_add(imm);
                self.x[rd] = if self.pcc_ok && cap::in_bounds(self.pcc_bounds, to, 1) {
                    Cap { addr: to, ..self.pcc }
                } else {
                    let (ok, c) = self.fmt.set_addr(self.pcc, to);
                    Cap { tag: c.tag && ok, ..c }
                };
            }
            Kind::J => *next = pc.wrapping_add(imm),
            Kind::Jal => {
                self.x[rd] = self.link::<INT>(*next);
                *next = pc.wrapping_add(imm);
            }
            Kind::Jalr => {
                let src = self.x[rs1];
                let target = src.addr.wrapping_add(imm) & !1;
                self.x[rd] = self.link::<INT>(*next);
                *next = target;
                if !INT {
                    let c = if imm == 0 && src.addr & 1 == 0 { src.unsealed() } else { src };
                    // Most jumps stay in the PCC, and then nothing changes but pc.
                    let same = self.pcc_ok
                        && c.tag
                        && c.meta == self.pcc.meta
                        && cap::in_bounds(self.pcc_bounds, c.addr, 1)
                        && cap::in_bounds(self.pcc_bounds, target, 1);
                    if !same {
                        self.next_pcc = Some(self.fmt.yaddrw(c, target, false));
                        self.unusual = true;
                        return false;
                    }
                }
            }
            Kind::Beq => branch!(a!() == b!()),
            Kind::Bne => branch!(a!() != b!()),
            Kind::Blt => branch!((a!() as i32) < b!() as i32),
            Kind::Bge => branch!(a!() as i32 >= b!() as i32),
            Kind::Bltu => branch!(a!() < b!()),
            Kind::Bgeu => branch!(a!() >= b!()),
            Kind::Lb => match self.quick_load::<INT>(rs1, imm, 1) {
                Some(v) => set!(v as i8 as u32),
                None => return self.slow_load(op),
            },
            Kind::Lh => match self.quick_load::<INT>(rs1, imm, 2) {
                Some(v) => set!(v as i16 as u32),
                None => return self.slow_load(op),
            },
            Kind::Lw => match self.quick_load::<INT>(rs1, imm, 4) {
                Some(v) => set!(v),
                None => return self.slow_load(op),
            },
            Kind::Lbu => match self.quick_load::<INT>(rs1, imm, 1) {
                Some(v) => set!(v),
                None => return self.slow_load(op),
            },
            Kind::Lhu => match self.quick_load::<INT>(rs1, imm, 2) {
                Some(v) => set!(v),
                None => return self.slow_load(op),
            },
            Kind::Ly => match self.quick_load_cap::<INT>(rs1, imm) {
                Some(c) => self.x[rd] = c,
                None => return self.slow_load(op),
            },
            Kind::Sb => return self.quick_store::<INT>(rs1, imm, 1, b!()) || self.slow_store(op),
            Kind::Sh => return self.quick_store::<INT>(rs1, imm, 2, b!()) || self.slow_store(op),
            Kind::Sw => return self.quick_store::<INT>(rs1, imm, 4, b!()) || self.slow_store(op),
            Kind::Sy => return self.quick_store_cap::<INT>(rs1, imm, self.x[rs2]) || self.slow_store(op),
            Kind::Addi => set!(a!().wrapping_add(imm)),
            Kind::Slli => set!(a!() << (imm & 31)),
            Kind::Slti => set!(((a!() as i32) < imm as i32) as u32),
            Kind::Sltiu => set!((a!() < imm) as u32),
            Kind::Xori => set!(a!() ^ imm),
            Kind::Srli => set!(a!() >> (imm & 31)),
            Kind::Srai => set!((a!() as i32 >> (imm & 31)) as u32),
            Kind::Ori => set!(a!() | imm),
            Kind::Andi => set!(a!() & imm),
            Kind::Add => set!(a!().wrapping_add(b!())),
            Kind::Sub => set!(a!().wrapping_sub(b!())),
            Kind::Sll => set!(a!() << (b!() & 31)),
            Kind::Slt => set!(((a!() as i32) < b!() as i32) as u32),
            Kind::Sltu => set!((a!() < b!()) as u32),
            Kind::Xor => set!(a!() ^ b!()),
            Kind::Srl => set!(a!() >> (b!() & 31)),
            Kind::Sra => set!((a!() as i32 >> (b!() & 31)) as u32),
            Kind::Or => set!(a!() | b!()),
            Kind::And => set!(a!() & b!()),
            Kind::MulDiv => set!(muldiv(imm, a!(), b!())),
            Kind::YMv => self.x[rd] = self.x[rs1],
            Kind::YAddi => self.x[rd] = self.moved(rs1, imm),
            Kind::YAdd => self.x[rd] = self.moved(rs1, b!()),
            Kind::Amo | Kind::AmoY | Kind::Rvy => return self.exec_other(op),
            Kind::System | Kind::Illegal => return false,
        }
        true
    }

    /// Does an instruction for compiled code, which has tried the quick way. Returns what
    /// `exec` does. If this is an access or address arithmetic, `reach` is right about the
    /// capability that was in rs1, or is for none.
    pub(crate) fn exec_one(&mut self, op: &Op) -> bool {
        use Kind::*;
        let (rs1, c) = (op.rs1(), self.x[op.rs1()]);
        let on = match op.kind {
            Lb | Lh | Lw | Lbu | Lhu | Ly => self.slow_load(op),
            Sb | Sh | Sw | Sy => self.slow_store(op),
            YAddi | YAdd => {
                let by = if op.kind == YAddi { op.imm } else { self.x[op.rs2()].addr };
                self.x[op.rd()] = self.moved(rs1, by);
                true
            }
            _ => return self.exec_other(op),
        };
        if !self.reach[rs1].is_for(c) {
            self.reach[rs1] = Reach::NONE;
        }
        on
    }

    /// The kinds that still have the instruction word. `next_pc` has to be set for
    /// `System`. Returns what `exec` does.
    #[inline(never)]
    pub(crate) fn exec_other(&mut self, op: &Op) -> bool {
        let (insn, rd, rs1, rs2) = (op.imm, op.rd(), op.rs1(), op.rs2());
        let r = match op.kind {
            Kind::System => self.system(insn, rd, rs1, rs2, insn >> 12 & 7),
            Kind::Amo => self.amo(insn, rd, rs1, rs2),
            Kind::AmoY => self.amo_cap(insn, rd, rs1, rs2),
            _ => self.rvy(insn, rd, rs1, rs2),
        };
        // An illegal one has no trap.
        self.go_on(r.map(|legal| legal.then_some(()))).is_some()
    }

    /// Keeps the trap, if there is one. Gives nothing if there is, or if something is
    /// unusual.
    #[inline(always)]
    fn go_on<T>(&mut self, r: Result<Option<T>, Trap>) -> Option<T> {
        match r {
            Ok(v) if !self.unusual => v,
            Ok(_) => None,
            Err(t) => {
                self.trap = Some(t);
                None
            }
        }
    }

    /// Link value: a sealed entry in capability mode, else an integer.
    #[inline(always)]
    fn link<const INT: bool>(&self, to: u32) -> Cap {
        if INT {
            Cap::int(to)
        } else {
            Cap { addr: to, ..self.pcc }.sealed_entry()
        }
    }

    /// Has interrupts and changed code looked at before the next instruction.
    #[cold]
    fn look_up(&mut self) {
        self.poll_irqs = true;
        self.unusual = true;
    }

    /// A register's capability with `by` added to its address.
    #[inline(always)]
    fn moved(&mut self, rs1: usize, by: u32) -> Cap {
        let c = self.x[rs1];
        let to = c.addr.wrapping_add(by);
        if self.reach[rs1].is_for(c) && self.reach[rs1].contains(to) {
            return Cap { addr: to, ..c };
        }
        self.moved_far(rs1, c, to)
    }
    #[inline(never)]
    fn moved_far(&mut self, rs1: usize, c: Cap, to: u32) -> Cap {
        if let Some(r) = self.fmt.reach(c) {
            self.reach[rs1] = r;
        }
        self.fmt.yaddrw(c, to, false)
    }

    /// The authorising capability and effective address of an access.
    #[inline(always)]
    fn authority(&self, rs1: usize, off: u32) -> (Cap, u32) {
        let base = self.x[rs1];
        let auth = if self.int_mode { self.csr.ddc } else { base };
        (auth, base.addr.wrapping_add(off))
    }

    /// The address of an access, if it passes the capability check with what `reach` has.
    #[inline(always)]
    fn quick_check<const INT: bool>(&self, rs1: usize, off: u32, size: u32, need: u32) -> Option<u32> {
        let base = &self.x[rs1];
        let va = base.addr.wrapping_add(off);
        let (auth, r) = if INT { (&self.csr.ddc, &self.reach[32]) } else { (base, &self.reach[rs1]) };
        (r.is_for(*auth) && r.allows(va, size, need)).then_some(va)
    }

    // The common case of each access: aligned, to RAM, and nothing has to be looked up.
    // Where these give up, nothing has happened yet.

    #[inline(always)]
    fn quick_load<const INT: bool>(&self, rs1: usize, off: u32, size: u32) -> Option<u32> {
        let va = self.quick_check::<INT>(rs1, off, size, perm::R)?;
        let at = self.quick(va, Acc::Load, size)?;
        Some(self.bus.ram().load(at, size))
    }
    #[inline(always)]
    fn quick_store<const INT: bool>(&mut self, rs1: usize, off: u32, size: u32, v: u32) -> bool {
        let Some(va) = self.quick_check::<INT>(rs1, off, size, perm::W) else { return false };
        let Some(at) = self.quick(va, Acc::Store, size) else { return false };
        self.bus.ram_mut().store(at, size, v);
        self.bus.wrote(at);
        true
    }
    /// Only through a capability that leaves what is loaded as it is.
    #[inline(always)]
    fn quick_load_cap<const INT: bool>(&self, rs1: usize, off: u32) -> Option<Cap> {
        const ALL: u32 = perm::R | perm::C | perm::LM;
        let va = self.quick_check::<INT>(rs1, off, 8, ALL)?;
        let at = self.quick_cap(va, Acc::Load)?;
        let (bits, tag) = self.bus.ram().load_cap(at);
        (!self.fmt.ext.levels).then_some(Cap::from_bits(bits, tag))
    }
    #[inline(always)]
    fn quick_store_cap<const INT: bool>(&mut self, rs1: usize, off: u32, c: Cap) -> bool {
        let Some(va) = self.quick_check::<INT>(rs1, off, 8, perm::W | perm::C) else { return false };
        let Some(at) = self.quick_cap(va, Acc::Store) else { return false };
        if self.fmt.ext.levels {
            return false;
        }
        self.bus.ram_mut().store_cap(at, c.bits(), c.tag);
        self.bus.wrote(at);
        true
    }

    /// A load, with nothing taken for granted. Returns what `exec` does.
    #[inline(never)]
    fn slow_load(&mut self, op: &Op) -> bool {
        let (rs1, off) = (op.rs1(), op.imm);
        // Mostly it is only another capability in that register than before.
        if self.renew(rs1) && !self.int_mode {
            let v = match op.kind {
                Kind::Lb => self.quick_load::<false>(rs1, off, 1).map(|v| Cap::int(v as i8 as u32)),
                Kind::Lh => self.quick_load::<false>(rs1, off, 2).map(|v| Cap::int(v as i16 as u32)),
                Kind::Lbu => self.quick_load::<false>(rs1, off, 1).map(Cap::int),
                Kind::Lhu => self.quick_load::<false>(rs1, off, 2).map(Cap::int),
                Kind::Lw => self.quick_load::<false>(rs1, off, 4).map(Cap::int),
                _ => self.quick_load_cap::<false>(rs1, off),
            };
            if let Some(v) = v {
                self.x[op.rd()] = v;
                return true;
            }
        }
        let r = match op.kind {
            Kind::Lb => self.load(rs1, off, 1).map(|v| Cap::int(v as i8 as u32)),
            Kind::Lh => self.load(rs1, off, 2).map(|v| Cap::int(v as i16 as u32)),
            Kind::Lbu => self.load(rs1, off, 1).map(Cap::int),
            Kind::Lhu => self.load(rs1, off, 2).map(Cap::int),
            Kind::Lw => self.load(rs1, off, 4).map(Cap::int),
            _ => self.load_cap(rs1, off, false),
        };
        if let Ok(v) = r {
            self.x[op.rd()] = v;
        }
        self.go_on(r.map(Some)).is_some()
    }
    /// The same for a store.
    #[inline(never)]
    fn slow_store(&mut self, op: &Op) -> bool {
        let (rs1, off, v) = (op.rs1(), op.imm, self.x[op.rs2()]);
        if self.renew(rs1) && !self.int_mode {
            let done = match op.kind {
                Kind::Sb => self.quick_store::<false>(rs1, off, 1, v.addr),
                Kind::Sh => self.quick_store::<false>(rs1, off, 2, v.addr),
                Kind::Sw => self.quick_store::<false>(rs1, off, 4, v.addr),
                _ => self.quick_store_cap::<false>(rs1, off, v),
            };
            if done {
                return true;
            }
        }
        let r = match op.kind {
            Kind::Sb => self.store(rs1, off, 1, v.addr),
            Kind::Sh => self.store(rs1, off, 2, v.addr),
            Kind::Sw => self.store(rs1, off, 4, v.addr),
            _ => self.store_cap(rs1, off, v),
        };
        self.go_on(r.map(Some)).is_some()
    }

    /// Works out what the capability in a register, or in ddc, can reach. Returns whether
    /// that has changed.
    fn renew(&mut self, rs1: usize) -> bool {
        let (auth, slot) = if self.int_mode { (self.csr.ddc, 32) } else { (self.x[rs1], rs1) };
        if self.reach[slot].is_for(auth) {
            return false;
        }
        match self.fmt.reach(auth) {
            Some(r) => self.reach[slot] = r,
            None => return false,
        }
        true
    }

    /// Does an access through `auth`, from `authority(rs1, _)`, pass the capability
    /// check?
    fn authorizes(&mut self, rs1: usize, auth: Cap, va: u32, size: u32, need: u32) -> bool {
        self.renew(rs1);
        self.fmt.authorizes(auth, va, size, need)
    }

    fn load(&mut self, rs1: usize, off: u32, size: u32) -> Result<u32, Trap> {
        let (auth, va) = self.authority(rs1, off);
        if !self.authorizes(rs1, auth, va, size, perm::R) {
            return trap(cause::CHERI_LOAD, va);
        }
        // Misaligned: split into naturally aligned pieces, low address first.
        let part = if va & (size - 1) == 0 { size } else { 1 << va.trailing_zeros() };
        let mut v = 0;
        let mut i = 0;
        while i < size {
            let va = va.wrapping_add(i);
            let pa = self.translate(va, Acc::Load)?;
            let ram = self.bus.ram();
            v |= match ram.offset(pa, part) {
                Some(at) => ram.load(at, part),
                None => {
                    let v = self.bus.load(pa, part);
                    let v = v.ok_or(Trap { cause: cause::LOAD_ACCESS, tval: va })?;
                    // Reading a device can change its interrupt line.
                    self.look_up();
                    v
                }
            } << (8 * i);
            i += part;
        }
        Ok(v)
    }

    fn store(&mut self, rs1: usize, off: u32, size: u32, v: u32) -> Result<(), Trap> {
        let (auth, va) = self.authority(rs1, off);
        if !self.authorizes(rs1, auth, va, size, perm::W) {
            return trap(cause::CHERI_STORE, va);
        }
        let part = if va & (size - 1) == 0 { size } else { 1 << va.trailing_zeros() };
        let mut i = 0;
        while i < size {
            let va = va.wrapping_add(i);
            let pa = self.translate(va, Acc::Store)?;
            match self.bus.ram().offset(pa, part) {
                Some(at) => self.store_ram(at, part, v >> (8 * i)),
                None => {
                    let r = self.bus.store(pa, part, v >> (8 * i));
                    r.ok_or(Trap { cause: cause::STORE_ACCESS, tval: va })?;
                    self.look_up();
                }
            }
            i += part;
        }
        Ok(())
    }

    /// Stores to a page that may be watched.
    fn store_ram(&mut self, at: usize, size: u32, v: u32) {
        self.bus.ram_mut().store(at, size, v);
        self.stored_at(at);
    }
    fn stored_at(&mut self, at: usize) {
        self.bus.wrote(at);
        if self.bus.ram_mut().note(at) {
            self.look_up();
        }
    }
    /// The offset of an aligned access that only RAM can take.
    fn ram_only(&self, pa: u32, size: u32, cause: u32, va: u32) -> Result<usize, Trap> {
        self.bus.ram().offset(pa, size).ok_or(Trap { cause, tval: va })
    }

    fn amo(&mut self, insn: u32, rd: usize, rs1: usize, rs2: usize) -> Result<bool, Trap> {
        let f5 = insn >> 27;
        let size = 1 << (insn >> 12 & 3);
        let (auth, va) = self.authority(rs1, 0);
        match f5 {
            // LR.B, LR.H, LR.W
            2 if rs2 == 0 => {
                if !self.fmt.authorizes(auth, va, size, perm::R) {
                    return trap(cause::CHERI_LOAD, va);
                }
                if va & (size - 1) != 0 {
                    return trap(cause::LOAD_ALIGN, va);
                }
                let pa = self.translate(va, Acc::Load)?;
                let at = self.ram_only(pa, size, cause::LOAD_ACCESS, va)?;
                let v = self.bus.ram().load(at, size);
                self.reservation = Some(pa);
                let up = 32 - 8 * size;
                self.wi(rd, ((v << up) as i32 >> up) as u32);
            }
            // SC.B, SC.H, SC.W
            3 => {
                if !self.fmt.authorizes(auth, va, size, perm::W) {
                    return trap(cause::CHERI_STORE, va);
                }
                if va & (size - 1) != 0 {
                    return trap(cause::STORE_ALIGN, va);
                }
                let pa = self.translate(va, Acc::Store)?;
                let at = self.ram_only(pa, size, cause::STORE_ACCESS, va)?;
                let ok = self.reservation.take() == Some(pa);
                if ok {
                    self.store_ram(at, size, self.x[rs2].addr);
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
                let at = self.ram_only(pa, 4, cause::STORE_ACCESS, va)?;
                let m = self.bus.ram().load(at, 4);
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
                self.store_ram(at, 4, v);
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
            // The address space, in rs2, is not looked at: that only forgets more.
            match (insn >> 15 & 31) as usize {
                0 => self.flush_tlb(),
                rs1 => self.flush_tlb_page(self.x[rs1].addr),
            }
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

    fn rvy(&mut self, insn: u32, rd: usize, rs1: usize, rs2: usize) -> Result<bool, Trap> {
        // YBNDSWI
        if insn >> 12 & 7 == 5 {
            if insn >> 29 != 7 {
                return Ok(false);
            }
            let len = cap::ybndswi_len(insn >> 20 & 0x1ff);
            let c = self.fmt.set_bounds(self.x[rs1], len, true);
            self.w(rd, c);
            return Ok(true);
        }
        Ok(self.rvy_reg(rd, rs1, rs2, insn >> 25))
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
                self.unusual = true;
                return true;
            }
            _ => return false,
        };
        self.w(rd, v);
        true
    }

    /// Checks shared by all capability-sized accesses. Returns the permissions of
    /// `auth`.
    fn cap_access(&mut self, rs1: usize, auth: Cap, va: u32, need: u32) -> Result<u32, Trap> {
        let load = need == perm::R;
        if !self.authorizes(rs1, auth, va, 8, need) {
            return trap(if load { cause::CHERI_LOAD } else { cause::CHERI_STORE }, va);
        }
        if va & 7 != 0 {
            return trap(if load { cause::LOAD_ACCESS } else { cause::STORE_ACCESS }, va);
        }
        // Whatever passes the check leaves this behind.
        Ok(self.reach[if self.int_mode { 32 } else { rs1 }].perms)
    }

    /// What a capability read from memory looks like through permissions `p` and the
    /// page it came from.
    #[inline(always)]
    fn loaded(&self, p: u32, attr: u32, (bits, mut tag): (u64, bool)) -> Cap {
        tag &= p & perm::C != 0 && attr & PG_Y != 0;
        self.fmt.legalize_loaded(Cap::from_bits(bits, tag), p)
    }

    fn load_cap(&mut self, rs1: usize, off: u32, reserve: bool) -> Result<Cap, Trap> {
        let (auth, va) = self.authority(rs1, off);
        let p = self.cap_access(rs1, auth, va, perm::R)?;
        let (pa, attr) = self.translate_attr(va, Acc::Load, false)?;
        let raw = self.bus.ram().load_cap(self.ram_only(pa, 8, cause::LOAD_ACCESS, va)?);
        if self.cfg.pte_caps && raw.1 && p & perm::C != 0 && self.cap_load_traps(attr) {
            return trap(cause::CAP_LOAD_PAGE, va);
        }
        if reserve {
            self.reservation = Some(pa);
        }
        Ok(self.loaded(p, attr, raw))
    }

    /// The value a capability store through permissions `p` writes.
    #[inline(always)]
    fn stored(&self, p: u32, mut c: Cap) -> Cap {
        c.tag &= p & perm::C != 0;
        self.fmt.legalize_stored(c, p)
    }

    fn store_cap(&mut self, rs1: usize, off: u32, c: Cap) -> Result<(), Trap> {
        let (auth, va) = self.authority(rs1, off);
        let p = self.cap_access(rs1, auth, va, perm::W)?;
        let c = self.stored(p, c);
        let (pa, _) = self.translate_attr(va, Acc::Store, c.tag)?;
        let at = self.ram_only(pa, 8, cause::STORE_ACCESS, va)?;
        self.store_cap_ram(at, c);
        Ok(())
    }

    fn store_cap_ram(&mut self, at: usize, c: Cap) {
        self.bus.ram_mut().store_cap(at, c.bits(), c.tag);
        self.stored_at(at);
    }

    /// LR.Y, SC.Y, AMOSWAP.Y
    fn amo_cap(&mut self, insn: u32, rd: usize, rs1: usize, rs2: usize) -> Result<bool, Trap> {
        let (auth, va) = self.authority(rs1, 0);
        match insn >> 27 {
            2 if rs2 == 0 => {
                let c = self.load_cap(rs1, 0, true)?;
                self.w(rd, c);
            }
            3 => {
                let p = self.cap_access(rs1, auth, va, perm::W)?;
                let c = self.stored(p, self.x[rs2]);
                let (pa, _) = self.translate_attr(va, Acc::Store, c.tag)?;
                let ok = self.reservation == Some(pa);
                // The Sail model skips the physical check when the
                // reservation is lost, unlike for SC.W.
                let at = self.ram_only(pa, 8, cause::STORE_ACCESS, va);
                if ok || !self.cfg.sail_compat {
                    at?;
                }
                if let (true, Ok(at)) = (ok, at) {
                    self.store_cap_ram(at, c);
                }
                self.reservation = None;
                self.wi(rd, !ok as u32);
            }
            1 => {
                let p = self.cap_access(rs1, auth, va, perm::R | perm::W)?;
                let c = self.stored(p, self.x[rs2]);
                let (pa, attr) = self.translate_attr(va, Acc::Amo, c.tag)?;
                let at = self.ram_only(pa, 8, cause::STORE_ACCESS, va)?;
                let raw = self.bus.ram().load_cap(at);
                let sees_tag = raw.1 && p & perm::C != 0;
                if sees_tag && self.cap_load_traps(attr) {
                    return trap(cause::CAP_LOAD_PAGE, va);
                }
                self.store_cap_ram(at, c);
                let v = self.loaded(p, attr, raw);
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
