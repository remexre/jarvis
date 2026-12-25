//! The hart keeps translations. SFENCE.VMA of one address must forget them for every
//! page that its page table entry maps, and may keep the others.

use jarvis_core::bus::RAM_BASE;
use jarvis_core::{Board, Cap, Config, Cpu, Priv};

const LW_X5_X8: u32 = 8 << 15 | 2 << 12 | 5 << 7 | 0x03;
const SFENCE_X6: u32 = 0b0001001 << 25 | 6 << 15 | 0x73;
const SFENCE_ALL: u32 = 0b0001001 << 25 | 0x73;
const VA: u32 = 0x4000_0000;
const VALID: u32 = 0xcf;

/// Loads from VA + `read`, changes the page table entry at `pte` (an offset in RAM) to
/// `new`, runs `fence` with x6 = VA + `fenced`, and loads again. Gives both values.
fn reload(entries: &[(u32, u32)], pte: u32, new: u32, read: u32, fence: u32, fenced: u32) -> (u32, u32) {
    let mut cpu = Cpu::new(Board::new(16 << 20), Config::default(), RAM_BASE);
    let ram = &mut cpu.bus.ram;
    // Code through a superpage.
    ram.store(0x1000 + (0x200 << 2), 4, (RAM_BASE >> 12) << 10 | VALID);
    for &(at, e) in entries {
        ram.store(at as usize, 4, e);
    }
    for (i, insn) in [LW_X5_X8, fence, LW_X5_X8].into_iter().enumerate() {
        ram.store(4 * i, 4, insn);
    }
    // Every page of RAM from the third on starts with its number.
    for page in 3..4096 {
        ram.store(page << 12, 4, page as u32);
    }
    let f = cpu.fmt.clone();
    let any = Cap { meta: f.with_mode(f.root().meta, false), ..f.root() };
    cpu.x[8] = Cap { addr: VA + read, ..any };
    cpu.x[6] = Cap { addr: VA + fenced, ..any };
    cpu.pcc = Cap { addr: RAM_BASE, ..any };
    cpu.csr.satp = 1 << 31 | (RAM_BASE + 0x1000) >> 12;
    cpu.prv = Priv::S;
    cpu.sync();
    cpu.step();
    let first = cpu.x[5].addr;
    cpu.bus.ram.store(pte as usize, 4, new);
    cpu.step();
    cpu.step();
    assert!(cpu.prv == Priv::S, "trapped: {}", cpu.csr.mcause);
    (first, cpu.x[5].addr)
}

fn to(page: u32) -> u32 {
    ((RAM_BASE >> 12) + page) << 10 | VALID
}

const ROOT_VA: u32 = 0x1000 + (0x100 << 2);

#[test]
fn a_page() {
    let table = [(ROOT_VA, ((RAM_BASE >> 12) + 2) << 10 | 1), (0x2000 + 4 * 7, to(5))];
    let new = |fence, fenced| reload(&table, 0x2000 + 4 * 7, to(6), 0x7000, fence, fenced);
    assert_eq!(new(SFENCE_ALL, 0), (5, 6));
    assert_eq!(new(SFENCE_X6, 0x7000), (5, 6));
    // Anywhere in the page.
    assert_eq!(new(SFENCE_X6, 0x7ffc), (5, 6));
    // Another page: the old translation may stay, and does.
    assert_eq!(new(SFENCE_X6, 0x8000), (5, 5));
}

/// The address that is fenced need not be the one that was used.
#[test]
fn a_superpage() {
    let table = [(ROOT_VA, to(0))];
    assert_eq!(reload(&table, ROOT_VA, to(1024), 0x9000, SFENCE_X6, 0x9000), (9, 1033));
    assert_eq!(reload(&table, ROOT_VA, to(1024), 0x9000, SFENCE_X6, 0x3f_f000), (9, 1033));
    assert_eq!(reload(&table, ROOT_VA, to(1024), 0x9000, SFENCE_X6, 0x40_0000), (9, 9));
}
