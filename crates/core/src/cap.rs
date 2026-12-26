//! RV32LYA capability format: encoding, bounds, permissions.
//!
//! Follows the "RV32LYA Capability Base for RV32" chapter of the RISC-V CHERI
//! draft pinned in docs/isa-profile.md. A capability is kept in its in-memory
//! form (32-bit address, 32-bit metadata) plus the out-of-band tag, so every
//! bit pattern, including malformed ones, round-trips.

/// Its first 8 bytes are what it is in memory.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
#[repr(C)]
pub struct Cap {
    pub addr: u32,
    pub meta: u32,
    pub tag: bool,
}

/// Mantissa width.
pub const MW: u32 = 10;
/// CAP_MAX_E = XLEN - MW + 2.
pub const MAX_E: i32 = 24;

const SDP_SHIFT: u32 = 30;
pub(crate) const AP_SHIFT: u32 = 25;
const AP_MASK: u32 = 0x1f << AP_SHIFT;
/// Zylg global flag. Reserved (must be zero) without Zylg.
pub const META_G: u32 = 1 << 24;
const RESERVED_MASK: u32 = 0x7 << 21;
/// Capability type (sealed entry).
pub const META_CT: u32 = 1 << 20;
pub(crate) const META_EF: u32 = 1 << 19;
pub(crate) const META_LE: u32 = 1 << 18;
pub(crate) const BOUNDS_MASK: u32 = (1 << 20) - 1;

/// Permission bits, at the positions YPERMR/YPERMC use.
pub mod perm {
    pub const W: u32 = 1 << 0;
    pub const LM: u32 = 1 << 1;
    pub const LG: u32 = 1 << 2;
    pub const SL: u32 = 1 << 3;
    pub const G: u32 = 1 << 4;
    pub const C: u32 = 1 << 5;
    pub const SDP_SHIFT: u32 = 6;
    pub const SDP: u32 = 3 << SDP_SHIFT;
    pub const ASR: u32 = 1 << 16;
    pub const X: u32 = 1 << 17;
    pub const R: u32 = 1 << 18;
    /// Bits of [23:0] that no extension in this core allocates; they read as 1.
    pub const RESERVED_ONES: u32 = (0x1f << 19) | (0xff << 8);
    /// Internal marker for the hybrid P-bit (integer pointer mode). Never
    /// visible through YPERMR.
    pub const INT_MODE: u32 = 1 << 31;
    /// Internal marker for an AP encoding that is reserved.
    pub const INVALID: u32 = 1 << 30;
}
use perm::*;

/// Which optional extensions affect the capability format.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CapExt {
    /// Zyhybrid: the AP field also carries the pointer-mode bit.
    pub hybrid: bool,
    /// Zylg: local/global flow control (G, LG, SL).
    pub levels: bool,
}

/// Capability format, specialised for a set of extensions.
#[derive(Clone, Debug)]
pub struct CapFmt {
    pub ext: CapExt,
    /// AP field -> permission bits (without G/SDP), or INVALID.
    ap: [u32; 32],
}

impl CapFmt {
    /// Where the permissions of each AP field are, for jit.rs.
    pub(crate) const AP: usize = std::mem::offset_of!(CapFmt, ap);

    pub fn new(ext: CapExt) -> Self {
        let mut ap = [INVALID; 32];
        let full = R | W | C | LM | LG | SL;
        // Quadrant 0: non-capability data.
        ap[0o00] = 0;
        ap[0o01] = R;
        ap[0o04] = W;
        ap[0o05] = R | W;
        // Quadrant 1: executable.
        ap[0o10] = full | X | ASR;
        ap[0o12] = R | C | LM | LG | X;
        ap[0o14] = full | X;
        ap[0o16] = R | W | X;
        if ext.hybrid {
            for i in [0o10, 0o12, 0o14, 0o16] {
                ap[i | 1] = ap[i] | INT_MODE;
            }
        }
        // Quadrant 2: restricted capability data.
        ap[0o23] = R | C;
        if ext.levels {
            ap[0o26] = R | W | C | LM | SL;
            ap[0o27] = R | W | C | LM;
        }
        // Quadrant 3: capability data.
        ap[0o33] = R | C | LM | LG;
        ap[0o37] = R | W | C | LM | LG;
        if ext.levels {
            ap[0o36] = R | W | C | LM | LG | SL;
        } else {
            for v in ap.iter_mut() {
                if *v & INVALID == 0 {
                    *v &= !(LG | SL);
                }
            }
        }
        CapFmt { ext, ap }
    }

    /// The infinite capability: tagged, all permissions, infinite bounds.
    pub fn root(&self) -> Cap {
        let ap = if self.ext.hybrid { 0o11 } else { 0o10 };
        let g = if self.ext.levels { META_G } else { 0 };
        Cap { addr: 0, meta: (3 << SDP_SHIFT) | (ap << AP_SHIFT) | g, tag: true }
    }

    #[inline(always)]
    fn ap_perms(&self, meta: u32) -> u32 {
        self.ap[((meta & AP_MASK) >> AP_SHIFT) as usize]
    }

    #[inline(always)]
    fn reserved_mask(&self) -> u32 {
        if self.ext.levels { RESERVED_MASK } else { RESERVED_MASK | META_G }
    }

    /// The integrity check: reserved fields, AP encoding and bounds.
    #[inline(always)]
    pub fn malformed(&self, meta: u32) -> bool {
        meta & self.reserved_mask() != 0
            || self.ap_perms(meta) & INVALID != 0
            || bounds_malformed(meta)
    }

    /// Architectural permissions, or 0 if the capability is malformed.
    #[inline(always)]
    pub fn perms(&self, meta: u32) -> u32 {
        if self.malformed(meta) { 0 } else { self.ap_perms(meta) }
    }

    /// Decoded `[base, top)`, or None if the integrity check fails.
    #[inline(always)]
    pub fn bounds(&self, c: Cap) -> Option<(u32, u64)> {
        if self.malformed(c.meta) { None } else { Some(decode_bounds(c.addr, c.meta)) }
    }

    /// YPERMR result.
    pub fn ypermr(&self, meta: u32) -> u32 {
        let mut p = RESERVED_ONES;
        if !self.ext.levels {
            p |= G | LG | SL;
        }
        if !self.malformed(meta) {
            p |= self.ap_perms(meta) & !INT_MODE;
            p |= (meta >> SDP_SHIFT) << perm::SDP_SHIFT;
            if meta & META_G != 0 {
                p |= G;
            }
        }
        p
    }

    /// Apply the RV32LYA YPERMC rules, in order, to a set of permissions.
    /// `p` may carry INT_MODE.
    fn legalize(&self, mut p: u32) -> u32 {
        let has = |p: u32, m: u32| p & m == m;
        if !self.ext.levels {
            // LG and SL follow whatever the base format implies; pretend they
            // are granted so the shared rules reduce to the base ones.
            p |= LG | SL;
        }
        if !has(p, R) { p &= !C } // RV32-base-1
        if !has(p, R) { p &= !X } // RV32-base-2
        if has(p, C) && !has(p, LM) { p &= !W } // RV32-base-3
        if p & (W | C) == 0 { p &= !X } // RV32-base-4
        if !has(p, C) { p &= !LM } // RV32-base-5
        if p & (W | LG) == 0 { p &= !LM } // RV32-l1-1
        if !has(p, LM) { p &= !LG } // RV32-l1-2
        if !has(p, LM | W) { p &= !SL } // RV32-l1-3
        let x_ok = (has(p, C | LM | LG) && (has(p, SL) || !has(p, W)))
            || p & (C | LM | LG | SL) == 0;
        if !x_ok { p &= !X } // RV32-l1-4 (implies RV32-base-6)
        if !has(p, W | C | X) { p &= !ASR } // RV32-base-7
        if !has(p, X) { p &= !INT_MODE } // RV32-hybrid-1
        if !self.ext.levels {
            p &= !(LG | SL);
        }
        p
    }

    /// Replace the architectural permissions (and mode), legalising them.
    fn with_perms(&self, meta: u32, p: u32) -> u32 {
        let p = self.legalize(p);
        let ap = self
            .ap
            .iter()
            .position(|&v| v == p)
            .expect("legalised permissions are encodable") as u32;
        (meta & !AP_MASK) | (ap << AP_SHIFT)
    }

    /// YPERMC: clear the permissions set in `mask`.
    pub fn ypermc(&self, c: Cap, mask: u32) -> Cap {
        if self.malformed(c.meta) {
            // Integrity failure: AP, SDP, P (and G) all read as zero.
            let keep = !(AP_MASK | (3 << SDP_SHIFT) | if self.ext.levels { META_G } else { 0 });
            return Cap { addr: c.addr, meta: c.meta & keep, tag: false };
        }
        let new = self.ypermr(c.meta) & !mask;
        let mode = self.ap_perms(c.meta) & INT_MODE;
        let arch = new & (W | LM | C | ASR | X | R | if self.ext.levels { LG | SL } else { 0 });
        let mut meta = self.with_perms(c.meta, arch | mode);
        meta = (meta & !(3 << SDP_SHIFT)) | ((new & SDP) >> perm::SDP_SHIFT) << SDP_SHIFT;
        if self.ext.levels && new & G == 0 {
            meta &= !META_G;
        }
        // Only AP/SDP changes invalidate a sealed capability; G may drop.
        let changed = (meta ^ c.meta) & (AP_MASK | (3 << SDP_SHIFT)) != 0;
        Cap { addr: c.addr, meta, tag: c.tag && !(c.sealed() && changed) }
    }

    /// Pointer mode bit; malformed capabilities read as capability mode.
    #[inline(always)]
    pub fn int_mode(&self, meta: u32) -> bool {
        self.perms(meta) & INT_MODE != 0
    }

    /// Set the pointer mode of an executable capability.
    pub fn with_mode(&self, meta: u32, int: bool) -> u32 {
        let p = self.perms(meta) & !INT_MODE;
        self.with_perms(meta, p | if int { INT_MODE } else { 0 })
    }

    /// Set the address. Returns whether the bounds were preserved.
    #[inline]
    pub fn set_addr(&self, c: Cap, addr: u32) -> (bool, Cap) {
        let n = Cap { addr, ..c };
        if self.malformed(c.meta) {
            return (false, n);
        }
        (representable(c.addr, addr, c.meta), n)
    }

    /// YADDRW semantics. `sealed_same_ok` keeps the tag of a sealed capability
    /// whose address does not change (used for xEPC only).
    #[inline]
    pub fn yaddrw(&self, c: Cap, addr: u32, sealed_same_ok: bool) -> Cap {
        let (rep, mut n) = self.set_addr(c, addr);
        if !rep || (c.sealed() && !(sealed_same_ok && addr == c.addr)) {
            n.tag = false;
        }
        n
    }

    /// Shared part of YBNDSW, YBNDSWI and YBNDSRW.
    pub fn set_bounds(&self, c: Cap, len: u32, need_exact: bool) -> Cap {
        let base = c.addr;
        let top = base as u64 + len as u64;
        let in_bounds = match self.bounds(c) {
            Some((b, t)) => base >= b && top <= t,
            None => false,
        };
        let (exact, bmeta) = encode_bounds(base, top);
        let meta = (c.meta & !BOUNDS_MASK) | bmeta;
        let ok = in_bounds && (exact || !need_exact) && !self.malformed(meta) && !c.sealed();
        Cap { addr: base, meta, tag: c.tag && ok }
    }

    /// Is `c0` a capability subset of `c1`? Ignores tags and sealing.
    pub fn is_subset(&self, c0: Cap, c1: Cap) -> bool {
        let (Some((b0, t0)), Some((b1, t1))) = (self.bounds(c0), self.bounds(c1)) else {
            return false;
        };
        let p0 = self.ypermr(c0.meta);
        b0 >= b1 && t0 <= t1 && p0 & self.ypermr(c1.meta) == p0
    }

    /// YBLD.
    pub fn ybld(&self, auth: Cap, c: Cap) -> Cap {
        Cap { tag: auth.tag && !auth.sealed() && self.is_subset(c, auth), ..c }
    }

    /// YUNSEALS.
    pub fn yunseals(&self, auth: Cap, c: Cap) -> Cap {
        let u = c.unsealed();
        Cap { tag: auth.tag && c.tag && !auth.sealed() && c.sealed() && self.is_subset(u, auth), ..u }
    }

    /// YSEALE.
    pub fn yseale(&self, c: Cap) -> Cap {
        Cap { tag: c.tag && !c.sealed() && !self.malformed(c.meta), meta: c.meta | META_CT, ..c }
    }

    /// Permission stripping on a capability load through `auth_perms`.
    #[inline]
    pub fn legalize_loaded(&self, mut c: Cap, auth_perms: u32) -> Cap {
        if !c.tag {
            return c;
        }
        let no_lg = self.ext.levels && auth_perms & LG == 0;
        if no_lg {
            c.meta &= !META_G;
        }
        let ap = self.ap_perms(c.meta);
        // A malformed AP is kept as is; anything malformed reads as no
        // permissions once it goes through the rules.
        if ap & INVALID != 0 || c.sealed() {
            return c;
        }
        let no_lm = auth_perms & LM == 0;
        if no_lm || no_lg {
            let mut p = self.perms(c.meta);
            if no_lm {
                p &= !(W | LM);
            }
            if no_lg {
                p &= !LG;
            }
            c.meta = self.with_perms(c.meta, p);
        }
        c
    }

    /// Zylg store rule: storing a local capability needs SL.
    #[inline]
    pub fn legalize_stored(&self, mut c: Cap, auth_perms: u32) -> Cap {
        if self.ext.levels && auth_perms & SL == 0 && c.meta & META_G == 0 {
            c.tag = false;
        }
        c
    }

    /// What accesses through `c` may do and where, if they may do anything.
    #[inline]
    pub fn reach(&self, c: Cap) -> Option<Reach> {
        if !c.tag || c.sealed() || self.malformed(c.meta) {
            return None;
        }
        let perms = self.ap_perms(c.meta);
        let (e, t, b) = fields(c.meta);
        if e <= MAX_E - 3 {
            // The same as decode_bounds, unless something wraps around: the address is in
            // a region of 2^(E+MW) bytes that starts 2^(E+MW-2) below the base.
            let r = b.wrapping_sub(0x100);
            let a = c.addr >> e;
            let start = a.wrapping_sub(a.wrapping_sub(r) & 0x3ff);
            let base = start.wrapping_add(0x100) << e;
            let len = ((t.wrapping_sub(r) & 0x3ff) as u64).wrapping_sub(0x100) << e;
            if len <= (1 << 32) - base as u64 {
                return Some(Reach { meta: c.meta, base, len, perms });
            }
        }
        let (base, top) = decode_bounds(c.addr, c.meta);
        // Bounds that wrap around are left to `authorizes`.
        let len = if base == 0 && top >= 1 << 32 { 1 << 32 } else { top.min(1 << 32).checked_sub(base as u64)? };
        Some(Reach { meta: c.meta, base, len, perms })
    }

    /// The base of what a capability with its tag can reach, and in bit 32 on, the length.
    /// That is 0 if it cannot be used, and may be one byte less than it is at the end of the
    /// address space. This is `reach` for compiled code, which has the permissions itself.
    #[inline(always)]
    pub fn reach_packed(&self, addr: u32, meta: u32) -> u64 {
        let (e, _, b) = fields(meta);
        let odd = meta & (self.reserved_mask() | META_CT) | self.ap_perms(meta) & INVALID;
        if odd == 0 && (meta & META_EF != 0 || (1..=MAX_E - 3).contains(&e)) {
            let (t, e) = (fields(meta).1, e & 31);
            let r = b.wrapping_sub(0x100);
            let a = addr >> e;
            let base = a.wrapping_sub(a.wrapping_sub(r) & 0x3ff).wrapping_add(0x100) << e;
            let len = (t.wrapping_sub(r) & 0x3ff).wrapping_sub(0x100) << e;
            if len as u64 + base as u64 <= 1 << 32 {
                return base as u64 | (len as u64) << 32;
            }
        }
        self.reach_packed_slow(addr, meta)
    }
    #[cold]
    #[inline(never)]
    fn reach_packed_slow(&self, addr: u32, meta: u32) -> u64 {
        let r = self.reach(Cap { addr, meta, tag: true });
        r.map_or(0, |r| r.base as u64 | r.len.min(u32::MAX as u64) << 32)
    }

    /// Does a data access of `size` bytes at `addr` pass the capability check?
    #[inline(always)]
    pub fn authorizes(&self, c: Cap, addr: u32, size: u32, need: u32) -> bool {
        if !c.tag || c.sealed() || self.malformed(c.meta) {
            return false;
        }
        if self.ap_perms(c.meta) & need != need {
            return false;
        }
        in_bounds(decode_bounds(c.addr, c.meta), addr, size)
    }
}

/// The decoded bounds and permissions of an unsealed capability that had its tag.
///
/// They hold for every tagged capability with the same metadata whose address is
/// inside these bounds: an address inside the bounds decodes to the same ones.
#[derive(Clone, Copy, Debug)]
pub struct Reach {
    meta: u32,
    base: u32,
    len: u64,
    pub perms: u32,
}

impl Reach {
    /// Where its fields are, for jit.rs.
    pub const META: usize = std::mem::offset_of!(Reach, meta);
    pub const BASE: usize = std::mem::offset_of!(Reach, base);
    pub const LEN: usize = std::mem::offset_of!(Reach, len);
    pub const PERMS: usize = std::mem::offset_of!(Reach, perms);

    /// Is for no capability.
    pub const NONE: Reach = Reach { meta: META_CT, base: 0, len: 0, perms: 0 };

    #[inline(always)]
    pub fn contains(&self, addr: u32) -> bool {
        (addr.wrapping_sub(self.base) as u64) < self.len
    }
    /// Whether these are the bounds and permissions of `c`. If not, they may be all
    /// the same.
    #[inline(always)]
    pub fn is_for(&self, c: Cap) -> bool {
        c.tag && c.meta == self.meta && self.contains(c.addr)
    }
    /// Whether an access is allowed. If not, ask [`CapFmt::authorizes`].
    #[inline(always)]
    pub fn allows(&self, addr: u32, size: u32, need: u32) -> bool {
        addr.wrapping_sub(self.base) as u64 + size as u64 <= self.len && self.perms & need == need
    }
}

impl Cap {
    pub const NULL: Cap = Cap { addr: 0, meta: 0, tag: false };

    /// An integer in a capability register: null metadata, no tag.
    #[inline(always)]
    pub const fn int(v: u32) -> Cap {
        Cap { addr: v, meta: 0, tag: false }
    }

    #[inline(always)]
    pub fn sealed(self) -> bool {
        self.meta & META_CT != 0
    }

    #[inline(always)]
    pub fn unsealed(self) -> Cap {
        Cap { meta: self.meta & !META_CT, ..self }
    }

    #[inline(always)]
    pub fn sealed_entry(self) -> Cap {
        Cap { meta: self.meta | META_CT, ..self }
    }

    /// Memory image: address in the low word, metadata in the high word.
    #[inline(always)]
    pub fn bits(self) -> u64 {
        self.addr as u64 | (self.meta as u64) << 32
    }

    #[inline(always)]
    pub fn from_bits(v: u64, tag: bool) -> Cap {
        Cap { addr: v as u32, meta: (v >> 32) as u32, tag }
    }
}

/// `[addr, addr + size)` within bounds. Only infinite bounds allow wrapping.
#[inline(always)]
pub fn in_bounds((base, top): (u32, u64), addr: u32, size: u32) -> bool {
    let end = addr as u64 + size as u64;
    (addr >= base && end <= top.min(1 << 32)) || (base == 0 && top >= 1 << 32)
}

/// (E, T, B) as the bounds chapter defines them. E may be negative.
#[inline(always)]
fn fields(meta: u32) -> (i32, u32, u32) {
    let te = (meta >> 10) & 3;
    let be = meta & 3;
    let tm = (meta >> 12) & 0x3f;
    let bm = (meta >> 2) & 0xff;
    let le = (meta >> 18) & 1;
    let (e, t, b, lmsb) = if meta & META_EF != 0 {
        (0, tm << 2 | te, bm << 2 | be, le)
    } else {
        (MAX_E - (le << 4 | te << 2 | be) as i32, tm << 2, bm << 2, 1)
    };
    let lc = (t < (b & 0xff)) as u32;
    let t = (((b >> 8) + lc + lmsb) & 3) << 8 | t;
    (e, t, b)
}

/// The malformed-bounds check alone.
#[inline(always)]
pub fn bounds_malformed(meta: u32) -> bool {
    if meta & META_EF != 0 {
        return false;
    }
    let (e, _, b) = fields(meta);
    e <= 0 || (e == MAX_E && b != 0) || (e == MAX_E - 1 && b & 0x200 != 0)
}

/// Decode bounds of a capability that is known not to be malformed.
#[inline(always)]
pub fn decode_bounds(addr: u32, meta: u32) -> (u32, u64) {
    let (e, t, b) = fields(meta);
    let e = e as u32;
    let a = addr as u64;
    let a_mid = (a >> e) as u32 & 0x3ff;
    let r = b.wrapping_sub(0x100) & 0x3ff;
    let a_hi = (a_mid < r) as i64;
    let cb = (b < r) as i64 - a_hi;
    let ct = (t < r) as i64 - a_hi;
    let a_top = (a >> (e + MW)) as i64;
    let base = (((a_top + cb) as u64) << (e + MW)) | (b as u64) << e;
    let mut top = ((((a_top + ct) as u64) << (e + MW)) | (t as u64) << e) & 0x1_ffff_ffff;
    let base = base as u32;
    if (e as i32) < MAX_E - 1 {
        let d = ((top >> 31) as u32).wrapping_sub(base >> 31) & 3;
        if d > 1 {
            top ^= 1 << 32;
        }
    }
    (base, top)
}

/// Would moving the address of a well-formed capability keep its bounds?
#[inline(always)]
pub fn representable(old: u32, new: u32, meta: u32) -> bool {
    let (e, _, b) = fields(meta);
    // For E > CAP_MAX_E - 3 the bounds do not depend on the address.
    if e > MAX_E - 3 {
        return true;
    }
    // Otherwise both addresses must fall in the same representable region,
    // which starts at R = B - 2^(MW-2), scaled by 2^E.
    let e = e as u32;
    let r = b.wrapping_sub(0x100) & 0x3ff;
    let region = |a: u32| (((a >> e) as u64).wrapping_sub(r as u64) >> MW) as u32;
    let m = (1u32 << (32 - e - MW)) - 1;
    region(old) & m == region(new) & m
}

/// Encode `[base, top)`. Returns whether the encoding is exact, and the low
/// 20 metadata bits (EF, LE, T, TE, B, BE).
pub fn encode_bounds(base: u32, top: u64) -> (bool, u32) {
    let len = top.wrapping_sub(base as u64) & 0x1_ffff_ffff;
    let msb = (len >> (MW - 1)) as u32;
    let e = 32 - msb.leading_zeros();
    if e == 0 {
        let b = base & 0x3ff;
        let t = top as u32 & 0x3ff;
        let le = (t.wrapping_sub(b) >> 8) & 1;
        return (true, META_EF | le * META_LE | (t & 0xff) << 10 | b);
    }
    let b64 = base as u64;
    let mut b = (b64 >> (e + 2)) as u32 & 0xff;
    let mut t = (top >> (e + 2)) as u32 & 0xff;
    let lo = (1u64 << (e + 2)) - 1;
    let mut lost_b = b64 & lo != 0;
    let mut lost_t = top & lo != 0;
    if lost_t {
        t = (t + 1) & 0xff;
    }
    let mut ee = e as i32;
    if t.wrapping_sub(b) & 0x80 != 0 {
        lost_b |= b & 1 != 0;
        lost_t |= t & 1 != 0;
        b = (b64 >> (e + 3)) as u32 & 0xff;
        t = ((top >> (e + 3)) as u32 + lost_t as u32) & 0xff;
        ee += 1;
    }
    let x = (MAX_E - ee) as u32 & 0x1f;
    let meta = (x >> 4) << 18 | (t & 0x3f) << 12 | ((x >> 2) & 3) << 10 | b << 2 | (x & 3);
    (!(lost_b || lost_t), meta)
}

/// YAMASK: alignment mask for a representable region of length `len`.
pub fn yamask(len: u32) -> u32 {
    let (_, meta) = encode_bounds(0, len as u64);
    if meta & META_EF != 0 {
        return u32::MAX;
    }
    let (e, _, _) = fields(meta);
    !((1u32 << (e + 2)) - 1)
}

/// YBNDSWI immediate decoding.
pub fn ybndswi_len(imm9: u32) -> u32 {
    let lo = imm9 & 0xff;
    if imm9 == 0 {
        4096
    } else if imm9 & 0x100 == 0 {
        lo
    } else if imm9 & 0xe0 == 0 {
        256 | (imm9 & 0xf) << 4 | (imm9 & 0x10) >> 1
    } else {
        lo << 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `reach` has a shorter way to the bounds than `decode_bounds`.
    #[test]
    fn reach_is_the_decoded_bounds() {
        let f = CapFmt::new(CapExt { hybrid: true, levels: false });
        let root = f.root();
        let mut x = 1u64;
        let mut some = 0;
        for i in 0..4_000_000 {
            x = x.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
            let (mut addr, bounds) = ((x >> 32) as u32, (x >> 12) as u32 & BOUNDS_MASK);
            // Also near the ends of the address space.
            match i % 4 {
                0 => addr >>= 20,
                1 => addr |= !0xfff,
                _ => {}
            }
            let c = Cap { addr, meta: root.meta & !BOUNDS_MASK | bounds, tag: true };
            assert_eq!(f.reach_packed(c.addr, c.meta), f.reach_packed_slow(c.addr, c.meta), "{c:x?}");
            let Some(r) = f.reach(c) else { continue };
            some += 1;
            let (base, top) = decode_bounds(c.addr, c.meta);
            let len = if base == 0 && top >= 1 << 32 { 1 << 32 } else { top.min(1 << 32) - base as u64 };
            assert_eq!((r.base, r.len), (base, len), "{c:x?}");
        }
        assert!(some > 1_000_000, "{some}");
    }
}
