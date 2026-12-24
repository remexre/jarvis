//! Properties of the RV32LYA format that hold by the specification, checked
//! without reference to the Sail model.

use jarvis_core::cap::{self, perm, Cap, CapExt, CapFmt, META_CT, META_G};

const BASE: CapExt = CapExt { hybrid: false, levels: false };
const HYBRID: CapExt = CapExt { hybrid: true, levels: false };
const ZYLG: CapExt = CapExt { hybrid: true, levels: true };

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
    /// A value whose magnitude is spread evenly over the powers of two.
    fn log(&mut self) -> u32 {
        let s = self.next() % 32;
        self.next() >> s
    }
}

#[test]
fn root_covers_everything() {
    for (ext, meta) in [(BASE, 0xd000_0000u32), (HYBRID, 0xd200_0000), (ZYLG, 0xd300_0000)] {
        let f = CapFmt::new(ext);
        let r = f.root();
        assert!(r.tag && !r.sealed());
        assert_eq!(r.meta, meta);
        assert_eq!(f.bounds(r), Some((0, 1 << 32)));
        assert_eq!(f.ypermr(r.meta), 0x00ff_ffff);
        assert_eq!(f.int_mode(r.meta), ext.hybrid);
    }
}

#[test]
fn null_has_infinite_bounds_and_no_permissions() {
    let f = CapFmt::new(HYBRID);
    assert_eq!(f.bounds(Cap::NULL), Some((0, 1 << 32)));
    assert_eq!(f.perms(Cap::NULL.meta), 0);
}

#[test]
fn small_regions_are_exact() {
    let f = CapFmt::new(HYBRID);
    let mut r = Rng(1);
    for len in 0..=511 {
        for _ in 0..50 {
            let base = r.next() % (u32::MAX - 1024);
            let c = f.set_bounds(Cap { addr: base, ..f.root() }, len, true);
            assert!(c.tag, "{base:#x}+{len} is not exact");
            assert_eq!(f.bounds(c), Some((base, base as u64 + len as u64)));
        }
    }
}

#[test]
fn set_bounds_never_shrinks_what_was_asked_for_and_stays_monotonic() {
    let f = CapFmt::new(HYBRID);
    let mut r = Rng(2);
    for _ in 0..2_000_000 {
        let (addr, len) = (r.next(), r.log());
        let parent = f.set_bounds(Cap { addr, ..f.root() }, len, false);
        if !parent.tag {
            continue;
        }
        let (b, t) = f.bounds(parent).unwrap();
        assert!(b <= addr && t >= addr as u64 + len as u64, "{addr:#x}+{len:#x} got {b:#x}..{t:#x}");
        // Each end moves by less than a 32nd of the length.
        assert!((addr - b) as u64 * 32 <= len as u64);
        assert!((t - addr as u64 - len as u64) * 32 <= len as u64);

        let c = f.yaddrw(parent, addr.wrapping_add(r.log() % len.max(1)), false);
        let c = f.set_bounds(c, r.log(), false);
        if c.tag {
            let (b2, t2) = f.bounds(c).unwrap();
            assert!(b2 >= b && t2 <= t, "bounds grew");
        }
    }
}

#[test]
fn moving_the_address_keeps_the_bounds_or_clears_the_tag() {
    let f = CapFmt::new(HYBRID);
    let mut r = Rng(3);
    let mut kept = 0;
    for _ in 0..2_000_000 {
        let c = f.set_bounds(Cap { addr: r.next(), ..f.root() }, r.log(), false);
        if !c.tag {
            continue;
        }
        let d = r.log();
        let to = if r.next() & 1 == 0 { c.addr.wrapping_add(d) } else { c.addr.wrapping_sub(d) };
        let m = f.yaddrw(c, to, false);
        if m.tag {
            kept += 1;
            assert_eq!(f.bounds(m), f.bounds(c), "{c:x?} -> {to:#x}");
        }
        // Anything in bounds, and one past the end, must stay representable.
        let (b, t) = f.bounds(c).unwrap();
        if to >= b && to as u64 <= t {
            assert!(m.tag, "in-bounds move of {c:x?} to {to:#x} lost the tag");
        }
    }
    assert!(kept > 100_000);
}

#[test]
fn yamask_gives_an_exact_region() {
    let f = CapFmt::new(HYBRID);
    let mut r = Rng(4);
    for _ in 0..1_000_000 {
        let len = r.log();
        let mask = cap::yamask(len);
        let rounded = (len as u64 + !mask as u64) & (mask as i32 as i64 as u64);
        if rounded > u32::MAX as u64 {
            continue;
        }
        let base = r.next() & mask;
        if base as u64 + rounded > 1 << 32 {
            continue;
        }
        let c = f.set_bounds(Cap { addr: base, ..f.root() }, rounded as u32, true);
        assert!(c.tag, "len {len:#x} mask {mask:#x} base {base:#x}");
    }
}

#[test]
fn clearing_permissions_never_grants_any() {
    for ext in [BASE, HYBRID, ZYLG] {
        let f = CapFmt::new(ext);
        for ap in 0..32u32 {
            let c = Cap { addr: 0, meta: 0xc000_0000 | ap << 25, tag: true };
            if f.malformed(c.meta) {
                continue;
            }
            let before = f.ypermr(c.meta);
            for mask in 0..1u32 << 11 {
                // Spread 11 bits over the defined permission positions.
                let m = mask & 0xff | (mask >> 8) << 16;
                let d = f.ypermc(c, m);
                let after = f.ypermr(d.meta);
                assert!(!f.malformed(d.meta));
                assert_eq!(after & !before, 0);
                let reserved = if ext.levels { 0 } else { perm::G | perm::LG | perm::SL };
                assert_eq!(after & m & !reserved, 0, "ap {ap:#o} mask {m:#x}");
                // Applying the result to itself changes nothing.
                assert_eq!(f.ypermc(d, 0), d);
            }
        }
    }
}

#[test]
fn sealing() {
    let f = CapFmt::new(HYBRID);
    let c = f.set_bounds(Cap { addr: 0x8000_1000, ..f.root() }, 64, true);
    let s = f.yseale(c);
    assert!(s.tag && s.sealed());
    assert!(!f.authorizes(s, s.addr, 4, perm::R));
    // Changing a sealed capability invalidates it.
    assert!(!f.yaddrw(s, s.addr + 4, false).tag);
    assert!(!f.yaddrw(s, s.addr, false).tag);
    assert!(!f.set_bounds(s, 8, false).tag);
    assert!(!f.ypermc(s, perm::W).tag);
    assert!(f.ypermc(s, 0).tag);
    assert!(!f.yseale(s).tag);
    // Only an authority that covers it can unseal it.
    assert_eq!(f.yunseals(f.root(), s), c);
    let other = f.set_bounds(Cap { addr: 0x8000_2000, ..f.root() }, 64, true);
    assert!(!f.yunseals(other, s).tag);
}

#[test]
fn malformed_capabilities_are_inert() {
    let f = CapFmt::new(HYBRID);
    let root = f.root();
    // Each reserved bit, and a nonzero base under the largest exponent.
    for bad in [1 << 21, 1 << 22, 1 << 23, META_G, 1 << 2] {
        let c = Cap { meta: root.meta ^ bad, ..root };
        assert!(f.malformed(c.meta), "{bad:#x}");
        assert!(!f.authorizes(c, 0x8000_0000, 1, perm::R));
        assert_eq!(f.bounds(c), None);
        assert!(!f.yaddrw(c, 0, false).tag);
        assert!(!f.ybld(root, c).tag);
    }
}

#[test]
fn rebuilding_needs_an_authority() {
    let f = CapFmt::new(HYBRID);
    let c = f.set_bounds(Cap { addr: 0x1234_5678, ..f.root() }, 100, true);
    let bits = Cap { tag: false, ..c };
    assert_eq!(f.ybld(f.root(), bits), c);
    let narrow = f.set_bounds(c, 50, true);
    assert!(!f.ybld(narrow, bits).tag);
    // A sealed entry may be rebuilt too: YBLD ignores the type.
    assert!(f.ybld(f.root(), Cap { meta: bits.meta | META_CT, ..bits }).tag);
}

#[test]
fn bound_immediates() {
    assert_eq!(cap::ybndswi_len(0), 4096);
    assert_eq!(cap::ybndswi_len(1), 1);
    assert_eq!(cap::ybndswi_len(255), 255);
    assert_eq!(cap::ybndswi_len(0x100), 256);
    assert_eq!(cap::ybndswi_len(0x110), 264);
    assert_eq!(cap::ybndswi_len(0x101), 272);
    assert_eq!(cap::ybndswi_len(0x11f), 504);
    assert_eq!(cap::ybndswi_len(0x120), 512);
    assert_eq!(cap::ybndswi_len(0x1ff), 4080);
}

/// What docs/isa-profile.md promises C code: how far a pointer may stray, and
/// how large objects have to be padded.
#[test]
fn documented_precision() {
    let f = CapFmt::new(HYBRID);
    let mut r = Rng(5);
    for _ in 0..2_000_000 {
        let len = r.log() >> 1;
        let c = f.set_bounds(Cap { addr: r.next(), ..f.root() }, len, false);
        let Some((b, t)) = f.bounds(c).filter(|_| c.tag) else { continue };
        let slack = 256.max((t - b as u64) as u32 / 4);
        let d = r.next() % (slack + 1);
        assert!(f.yaddrw(c, b.wrapping_sub(d), false).tag, "{b:#x}..{t:#x} - {d:#x}");
        let d = r.next() % slack;
        assert!(f.yaddrw(c, (t as u32).wrapping_add(d), false).tag, "{b:#x}..{t:#x} + {d:#x}");
    }
    for (len, align) in [(511, 1), (512, 8), (1007, 8), (4096, 64), (65536, 1024), (1 << 20, 1 << 14)] {
        assert_eq!(!cap::yamask(len) + 1, align, "length {len}");
    }
}
