//! Sv32 translation with a small direct-mapped TLB, which only has pages of RAM.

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

const TLB_SIZE: usize = 1 << 10;

/// `key` is the virtual page, the translation context in bits 4 to 7 and, above them, the
/// number of flushes before this. The offset in RAM is the virtual address plus `off`.
/// `attr` is PG_*.
#[derive(Clone, Copy)]
struct Entry {
    key: u64,
    off: u32,
    attr: u32,
}
const NONE: Entry = Entry { key: 0, off: 0, attr: 0 };

pub(crate) struct Tlb {
    /// For each kind of access. The pages in those for writing are not watched: a store
    /// that finds its page here has nobody to tell.
    e: Box<[[Entry; TLB_SIZE]; 4]>,
    /// Never 0.
    flushes: u32,
    /// The 4 MiB regions with entries that come from a superpage.
    large: [u32; 32],
    /// What a key has besides the page: for data, for capabilities, and for fetches.
    data: u64,
    caps: u64,
    fetch: u64,
}

impl Tlb {
    pub fn new() -> Self {
        let e = vec![[NONE; TLB_SIZE]; 4].try_into().ok().unwrap();
        Tlb { e, flushes: 1, large: [0; 32], data: 1 << 32, caps: 0, fetch: 1 << 32 }
    }
    pub fn flush(&mut self) {
        self.flushes = self.flushes.wrapping_add(1);
        self.large = [0; 32];
        if self.flushes == 0 {
            self.flushes = 1;
            self.e.fill([NONE; TLB_SIZE]);
        }
        for k in [&mut self.data, &mut self.caps, &mut self.fetch] {
            *k = *k & 0xffff_ffff | (self.flushes as u64) << 32;
        }
    }
    /// Forgets what the page table entry for `va` allowed. Returns whether that was everything:
    /// it may have been a superpage.
    pub fn flush_page(&mut self, va: u32) -> bool {
        if self.large[(va >> 27) as usize] & 1 << (va >> 22 & 31) != 0 {
            self.flush();
            return true;
        }
        for e in self.e.iter_mut() {
            e[(va >> 12) as usize % TLB_SIZE] = NONE;
        }
        false
    }
    // For compiled code, which does what `find` does: the size of the table for one kind of access,
    // where the fields of an entry are, and where the key for data is in here.
    pub const LEN: usize = TLB_SIZE;
    pub const STRIDE: usize = std::mem::size_of::<Entry>();
    pub const KEY: usize = std::mem::offset_of!(Entry, key);
    pub const OFF: usize = std::mem::offset_of!(Entry, off);
    pub const DATA_KEY: usize = std::mem::offset_of!(Tlb, data);
    /// Where the entries for loads and for stores are.
    pub fn tables(&self) -> (u32, u32) {
        let at = |acc: Acc| self.e[acc as usize].as_ptr() as usize as u32;
        (at(Acc::Load), at(Acc::Store))
    }

    /// Has the next store to the page at an offset in RAM go the long way.
    pub fn protect(&mut self, off: usize) {
        for acc in [Acc::Store, Acc::Amo] {
            for e in self.e[acc as usize].iter_mut() {
                if (e.key as u32 & !0xfff).wrapping_add(e.off) == off as u32 & !0xfff {
                    *e = NONE;
                }
            }
        }
    }
    /// The offset in RAM of an aligned access, if this is known to be allowed. `key` is
    /// one of the three above.
    #[inline(always)]
    fn find(&self, va: u32, acc: Acc, size: u32, key: u64) -> Option<usize> {
        let e = &self.e[acc as usize][(va >> 12) as usize % TLB_SIZE];
        // Low bits that should not be there make it another key.
        (e.key == (va & (!0xfff | (size - 1))) as u64 | key).then(|| va.wrapping_add(e.off) as usize)
    }
}

impl<B: Bus> Cpu<B> {
    /// Privilege that data accesses and fetches translate with.
    fn eff_priv(&self, acc: Acc) -> Priv {
        if self.csr.mstatus & MPRV != 0 && acc != Acc::Fetch {
            Priv::from_bits(self.csr.mstatus >> 11)
        } else {
            self.prv
        }
    }

    pub(crate) fn translate(&mut self, va: u32, acc: Acc) -> Result<u32, Trap> {
        self.translate_attr(va, acc, false).map(|(pa, _)| pa)
    }

    /// Notes everything except the page tables that the outcome of a translation depends
    /// on, or BARE if there is none.
    pub(crate) fn refresh_ctx(&mut self) {
        let of = |acc| {
            let prv = self.eff_priv(acc);
            if prv == Priv::M || self.csr.satp >> 31 == 0 {
                return BARE;
            }
            let ctx = (self.csr.mstatus & (SUM | MXR)) >> 18 << 1 | (prv == Priv::S) as u32;
            ctx << 1 | 1
        };
        let (data, fetch) = (of(Acc::Load), of(Acc::Fetch));
        let t = &mut self.tlb;
        let key = |ctx: u32| (t.flushes as u64) << 32 | (ctx << 4) as u64;
        (t.data, t.fetch) = (key(data), key(fetch));
        // With capability bits in the page table, there is more to look at. No entry has
        // this in its key.
        t.caps = if self.cfg.pte_caps { t.data | 1 << 11 } else { t.data };
    }

    /// The context of fetches.
    pub(crate) fn fetch_ctx(&self) -> u32 {
        self.tlb.fetch as u32 >> 4
    }

    /// The offset in RAM of an aligned load or store, if its translation is in the TLB and
    /// there is nothing else to it.
    #[inline(always)]
    pub(crate) fn quick(&self, va: u32, acc: Acc, size: u32) -> Option<usize> {
        self.tlb.find(va, acc, size, self.tlb.data)
    }
    /// The same for the load or store of a capability.
    #[inline(always)]
    pub(crate) fn quick_cap(&self, va: u32, acc: Acc) -> Option<usize> {
        self.tlb.find(va, acc, 8, self.tlb.caps)
    }

    /// Translate, also returning the page's capability attributes.
    /// `tagged_store` says a valid capability is about to be written.
    pub(crate) fn translate_attr(
        &mut self,
        va: u32,
        acc: Acc,
        tagged_store: bool,
    ) -> Result<(u32, u32), Trap> {
        let ctx = if acc == Acc::Fetch { self.tlb.fetch } else { self.tlb.data };
        let key = (va & !0xfff) as u64 | ctx;
        let e = self.tlb.e[acc as usize][(va >> 12) as usize % TLB_SIZE];
        let (pa, attr) = if e.key == key {
            (va.wrapping_add(e.off).wrapping_add(self.bus.ram().base), e.attr)
        } else {
            let val = if ctx as u32 == BARE {
                va & !0xfff | PG_Y
            } else {
                self.walk(va, acc, self.eff_priv(acc), tagged_store)?
            };
            let ram = self.bus.ram();
            if let Some(off) = ram.offset(val & !0xfff, 0x1000).filter(|_| self.cfg.tlb) {
                let writes = matches!(acc, Acc::Store | Acc::Amo);
                if !(writes && ram.watched(off)) {
                    let off = (off as u32).wrapping_sub(va & !0xfff);
                    self.tlb.e[acc as usize][(va >> 12) as usize % TLB_SIZE] =
                        Entry { key, off, attr: val & 0xfff };
                }
            }
            (val & !0xfff | va & 0xfff, val & 0xfff)
        };
        if tagged_store && attr & PG_Y == 0 {
            return Err(Trap { cause: cause::CAP_STORE_PAGE, tval: va });
        }
        Ok((pa, attr))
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
            let ram = self.bus.ram();
            let p = ram.load(ram.offset(pa, 4).ok_or(access)?, 4);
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
