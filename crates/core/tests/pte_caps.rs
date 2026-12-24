//! The jarvis-only capability bits in Sv32 PTEs (docs/isa-profile.md). They
//! are not in the RISC-V draft, so the Sail model cannot check them; these
//! tests are all the checking they get.

use jarvis_core::bus::RAM_BASE;
use jarvis_core::{Board, Cap, Config, Cpu, Priv};

const DATA: u32 = 0x4000_0000;
const Y: u32 = 1 << 31;
const YRG: u32 = 1 << 30;
const EN: u32 = 1;
const UYRG: u32 = 2;
const SYRG: u32 = 4;

const LY_X5_X8: u32 = 1 << 12 | 8 << 15 | 5 << 7 | 0x7b;
const SY_X9_X8: u32 = 9 << 20 | 8 << 15 | 2 << 12 | 0x7b;
const AMOSWAP_Y_X5_X9_X8: u32 = 1 << 27 | 9 << 20 | 8 << 15 | 3 << 12 | 5 << 7 | 0x7b;
const SW_X9_X8: u32 = 9 << 20 | 8 << 15 | 2 << 12 | 0x23;

/// Run one instruction in `prv` against a page mapped with `pte_bits`, with a
/// tagged capability already in memory there. Returns the hart and the cause,
/// if it trapped.
fn run(insn: u32, prv: Priv, pte_bits: u32, ypte: u32, pte_caps: bool) -> (Cpu<Board>, Option<u32>) {
    let mut cpu = Cpu::new(Board::new(1 << 20), Config { pte_caps, ..Config::default() }, RAM_BASE);
    let user = if prv == Priv::U { 0x10 } else { 0 };
    let root = RAM_BASE + 0x1000;
    let leaf = RAM_BASE + 0x2000;
    let page = RAM_BASE + 0x3000;
    let ram = &mut cpu.bus.ram;
    // Code through a superpage; the data page through a leaf table.
    ram.store(0x1000 + (0x200 << 2), 4, (RAM_BASE >> 12) << 10 | 0xcf | user);
    ram.store(0x1000 + (0x100 << 2), 4, (leaf >> 12) << 10 | 1);
    ram.store(0x2000, 4, page >> 12 << 10 & !(Y | YRG) | 0xc7 | user | pte_bits);
    ram.store(0, 4, insn);
    let f = cpu.fmt.clone();
    let mut any = f.root();
    any.meta = f.with_mode(any.meta, false);
    let stored = f.set_bounds(Cap { addr: DATA + 64, ..any }, 16, true);
    assert!(stored.tag);
    cpu.bus.ram.store_cap(0x3000, stored.bits(), true);
    cpu.x[8] = Cap { addr: DATA, ..any };
    cpu.x[9] = stored;
    cpu.pcc = Cap { addr: RAM_BASE, ..any };
    cpu.csr.menvcfg = 1 << 9;
    cpu.csr.senvcfg = 1 << 9;
    cpu.csr.satp = 1 << 31 | root >> 12;
    cpu.csr.ypte = ypte;
    cpu.prv = prv;
    cpu.sync();
    cpu.step();
    let cause = (cpu.prv == Priv::M).then_some(cpu.csr.mcause);
    if cause.is_some() && cpu.csr.mcause != 2 {
        assert_eq!(cpu.csr.mtval, DATA);
    }
    (cpu, cause)
}

/// With 32-bit physical addresses, PTE bits 31 and 30 set mean an address
/// above 4 GiB unless the extension claims them.
#[test]
fn off_by_default() {
    for (caps, ypte) in [(false, EN), (true, 0)] {
        let (cpu, cause) = run(LY_X5_X8, Priv::S, 0, ypte, caps);
        assert_eq!(cause, None);
        assert!(cpu.x[5].tag, "plain Sv32 leaves tags alone");
        assert_eq!(run(LY_X5_X8, Priv::S, Y, ypte, caps).1, Some(5));
    }
}

#[test]
fn without_y_tags_do_not_cross_the_page() {
    for prv in [Priv::U, Priv::S] {
        let (cpu, cause) = run(LY_X5_X8, prv, 0, EN, true);
        assert_eq!(cause, None);
        assert!(!cpu.x[5].tag);
        assert_eq!(cpu.x[5].addr, DATA + 64);
        assert_eq!(run(SY_X9_X8, prv, 0, EN, true).1, Some(36));
        assert_eq!(run(AMOSWAP_Y_X5_X9_X8, prv, 0, EN, true).1, Some(36));
        // Data stores are unaffected.
        assert_eq!(run(SW_X9_X8, prv, 0, EN, true).1, None);
    }
}

#[test]
fn with_y_tags_pass_when_the_generation_matches() {
    for prv in [Priv::U, Priv::S] {
        let gen = if prv == Priv::U { UYRG } else { SYRG };
        for insn in [LY_X5_X8, AMOSWAP_Y_X5_X9_X8] {
            for (pte, csr, traps) in [
                (Y, EN, false),
                (Y | YRG, EN | gen, false),
                (Y | YRG, EN, true),
                (Y, EN | gen, true),
                // The other privilege's generation has no say.
                (Y, EN | (gen ^ (UYRG | SYRG)), false),
            ] {
                let (cpu, cause) = run(insn, prv, pte, csr, true);
                assert_eq!(cause, traps.then_some(35), "{prv:?} pte {pte:#x} csr {csr}");
                assert_eq!(cpu.x[5].tag, !traps);
            }
        }
        assert_eq!(run(SY_X9_X8, prv, Y, EN | gen, true).1, None, "stores ignore the generation");
    }
}
