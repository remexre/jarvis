//! Sv32 translation with a small direct-mapped TLB.

use crate::bus::Bus;
use crate::cpu::{cause, Cpu, Priv, Trap};
use crate::csr::{MPRV, MXR, SUM};

/// What an access needs from the page table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Acc {
    Fetch,
    Load,
    Store,
    /// AMOs need read and write.
    Amo,
}

impl Acc {
    fn page_fault(self) -> u32 {
        match self {
            Acc::Fetch => cause::FETCH_PAGE,
            Acc::Load => cause::LOAD_PAGE,
            _ => cause::STORE_PAGE,
        }
    }
    fn access_fault(self) -> u32 {
        match self {
            Acc::Fetch => cause::FETCH_ACCESS,
            Acc::Load => cause::LOAD_ACCESS,
            _ => cause::STORE_ACCESS,
        }
    }
}

mod pte {
    pub const V: u32 = 1 << 0;
    pub const R: u32 = 1 << 1;
    pub const W: u32 = 1 << 2;
    pub const X: u32 = 1 << 3;
    pub const U: u32 = 1 << 4;
    pub const A: u32 = 1 << 6;
    pub const D: u32 = 1 << 7;
    /// Nonstandard (pte_caps): capability access enabled.
    pub const Y: u32 = 1 << 31;
    /// Nonstandard (pte_caps): capability read generation.
    pub const YRG: u32 = 1 << 30;
}

/// Capability attributes of a page, kept in the low bits of a TLB entry.
pub(crate) const PG_Y: u32 = 1;
pub(crate) const PG_YRG: u32 = 2;
pub(crate) const PG_U: u32 = 4;

/// Addresses are physical. No other context is even.
const BARE: u32 = 0;

const TLB_BITS: u32 = 10;
const TLB_SIZE: usize = 1 << TLB_BITS;

/// `key` is the virtual page, the access class, the translation context and, above
/// them, the number of flushes before this; `val` is the physical page plus PG_*
/// attributes.
#[derive(Clone, Copy)]
struct Entry {
    key: u64,
    val: u32,
}

pub(crate) struct Tlb {
    e: Box<[Entry]>,
    flushes: u32,
    /// The 4 MiB regions with entries that come from a superpage.
    large: [u32; 32],
}

impl Tlb {
    pub fn new() -> Self {
        Tlb { e: vec![Entry { key: 0, val: 0 }; TLB_SIZE * 4].into(), flushes: 0, large: [0; 32] }
    }
    pub fn flush(&mut self) {
        self.flushes = self.flushes.wrapping_add(1);
        self.large = [0; 32];
        if self.flushes == 0 {
            self.e.fill(Entry { key: 0, val: 0 });
        }
    }
    /// Forgets what the page table entry for `va` allowed.
    pub fn flush_page(&mut self, va: u32) {
        if self.large[(va >> 27) as usize] & 1 << (va >> 22 & 31) != 0 {
            return self.flush();
        }
        let idx = ((va >> 12) as usize & (TLB_SIZE - 1)) * 4;
        self.e[idx..idx + 4].fill(Entry { key: 0, val: 0 });
    }
}

impl<B: Bus> Cpu<B> {
    /// Privilege that data accesses and fetches translate with.
    #[inline(always)]
    fn eff_priv(&self, acc: Acc) -> Priv {
        if self.csr.mstatus & MPRV != 0 && acc != Acc::Fetch {
            Priv::from_bits(self.csr.mstatus >> 11)
        } else {
            self.prv
        }
    }

    #[inline(always)]
    pub(crate) fn translate(&mut self, va: u32, acc: Acc) -> Result<u32, Trap> {
        self.translate_attr(va, acc, false).map(|(pa, _)| pa)
    }

    /// Works out `data_ctx` and `fetch_ctx`: everything except the page tables that
    /// the outcome of a translation depends on, or BARE if there is none.
    pub(crate) fn refresh_ctx(&mut self) {
        let of = |acc| {
            let prv = self.eff_priv(acc);
            if prv == Priv::M || self.csr.satp >> 31 == 0 {
                return BARE;
            }
            let ctx = (self.csr.mstatus & (SUM | MXR)) >> 18 << 1 | (prv == Priv::S) as u32;
            ctx << 1 | 1
        };
        (self.data_ctx, self.fetch_ctx) = (of(Acc::Load), of(Acc::Fetch));
    }

    /// Translate, also returning the page's capability attributes.
    /// `tagged_store` says a valid capability is about to be written.
    #[inline(always)]
    pub(crate) fn translate_attr(
        &mut self,
        va: u32,
        acc: Acc,
        tagged_store: bool,
    ) -> Result<(u32, u32), Trap> {
        let ctx = if acc == Acc::Fetch { self.fetch_ctx } else { self.data_ctx };
        if ctx == BARE {
            return Ok((va, PG_Y));
        }
        let key = (va & !0xfff | (acc as u32) << 4 | ctx) as u64 | (self.tlb.flushes as u64) << 32;
        let idx = ((va >> 12) as usize & (TLB_SIZE - 1)) * 4 + acc as usize;
        let e = self.tlb.e[idx];
        let val = if e.key == key {
            e.val
        } else {
            let val = self.walk(va, acc, self.eff_priv(acc), tagged_store)?;
            if self.cfg.tlb {
                self.tlb.e[idx] = Entry { key, val };
            }
            val
        };
        if tagged_store && val & PG_Y == 0 {
            return Err(Trap { cause: cause::CAP_STORE_PAGE, tval: va });
        }
        Ok((val & !0xfff | va & 0xfff, val & 0xfff))
    }

    #[cold]
    fn walk(&mut self, va: u32, acc: Acc, prv: Priv, tagged_store: bool) -> Result<u32, Trap> {
        let page = Trap { cause: acc.page_fault(), tval: va };
        let access = Trap { cause: acc.access_fault(), tval: va };
        let caps = self.cfg.pte_caps && self.csr.ypte & 1 != 0;
        let mut table = (self.csr.satp & 0xf_ffff) << 12;
        let mut level = 1;
        loop {
            let vpn = va >> (12 + 10 * level) & 0x3ff;
            let pa = table | vpn << 2;
            if !self.bus.is_ram(pa) {
                return Err(access);
            }
            let p = self.bus.load(pa, 4).ok_or(access)?;
            if p & pte::V == 0 || p & (pte::R | pte::W) == pte::W {
                return Err(page);
            }
            let ppn = if caps { p >> 10 & 0xf_ffff } else { p >> 10 };
            if p & (pte::R | pte::X) == 0 {
                // Pointer to the next level: A, D and U are reserved.
                if p & (pte::A | pte::D | pte::U) != 0
                    || (caps && p & (pte::Y | pte::YRG) != 0)
                    || level == 0
                {
                    return Err(page);
                }
                if ppn >> 20 != 0 {
                    return Err(access);
                }
                table = ppn << 12;
                level -= 1;
                continue;
            }
            if level == 1 && ppn & 0x3ff != 0 {
                return Err(page);
            }
            let user = p & pte::U != 0;
            let sum = self.csr.mstatus & SUM != 0;
            let u_ok = match prv {
                Priv::U => user,
                _ => !user || (sum && acc != Acc::Fetch),
            };
            if !u_ok {
                return Err(page);
            }
            if caps && tagged_store && p & pte::Y == 0 {
                return Err(Trap { cause: cause::CAP_STORE_PAGE, tval: va });
            }
            let readable = p & pte::R != 0 || (self.csr.mstatus & MXR != 0 && p & pte::X != 0);
            let writable = p & pte::W != 0;
            let ok = match acc {
                Acc::Fetch => p & pte::X != 0,
                Acc::Load => readable,
                Acc::Store => writable,
                Acc::Amo => readable && writable,
            };
            let need = if matches!(acc, Acc::Store | Acc::Amo) { pte::A | pte::D } else { pte::A };
            if !ok || p & need != need {
                return Err(page);
            }
            // No memory above 4 GiB.
            if ppn >> 20 != 0 {
                return Err(access);
            }
            let ppn = if level == 1 {
                self.tlb.large[(va >> 27) as usize] |= 1 << (va >> 22 & 31);
                ppn | va >> 12 & 0x3ff
            } else {
                ppn
            };
            let mut attr = if user { PG_U } else { 0 };
            if !caps || p & pte::Y != 0 {
                attr |= PG_Y;
            }
            if caps && p & pte::YRG != 0 {
                attr |= PG_YRG;
            }
            return Ok(ppn << 12 | attr);
        }
    }

    /// With pte_caps on: does this page's read generation call for a trap?
    #[inline(always)]
    pub(crate) fn cap_load_traps(&self, attr: u32) -> bool {
        if !self.cfg.pte_caps || self.csr.ypte & 1 == 0 || attr & PG_Y == 0 {
            return false;
        }
        // M-mode and bare accesses never see page attributes other than PG_Y.
        if self.csr.satp >> 31 == 0 || self.eff_priv(Acc::Load) == Priv::M {
            return false;
        }
        let want = if attr & PG_U != 0 { self.csr.ypte >> 1 } else { self.csr.ypte >> 2 };
        (attr & PG_YRG != 0) != (want & 1 != 0)
    }
}
