//! The hart keeps decoded instructions. Programs must not be able to tell.

use jarvis_core::bus::RAM_BASE;
use jarvis_core::{Board, Config, Cpu};

const NOP: u32 = 0x13;
/// addi x5, x5, n
fn add(n: u32) -> u32 {
    n << 20 | 5 << 15 | 5 << 7 | 0x13
}
/// sw x9, imm(x8)
fn sw(imm: u32) -> u32 {
    (imm >> 5) << 25 | 9 << 20 | 8 << 15 | 2 << 12 | (imm & 31) << 7 | 0x23
}
/// beq x0, x0, by
fn go(by: i32) -> u32 {
    let u = by as u32;
    (u >> 12 & 1) << 31 | (u >> 5 & 0x3f) << 25 | (u >> 1 & 0xf) << 8 | (u >> 11 & 1) << 7 | 0x63
}

/// jalr rd, by(rs1)
fn jalr(rd: u32, rs1: u32, by: u32) -> u32 {
    by << 20 | rs1 << 15 | rd << 7 | 0x67
}
const RET: u32 = 1 << 15 | 0x67;

fn hart(at: u32, code: &[u32]) -> Cpu<Board> {
    let mut cpu = Cpu::new(Board::new(1 << 16), Config::default(), at);
    for (i, w) in code.iter().enumerate() {
        cpu.bus.ram.write(at + 4 * i as u32, &w.to_le_bytes()).unwrap();
    }
    cpu
}

/// A loop whose third instruction the first one replaces, each time around.
#[test]
fn stores_to_code_take_effect_at_once() {
    for fence in [NOP, 0x0000_100f] {
        for at in [RAM_BASE, RAM_BASE + 0xff4] {
            let mut cpu = hart(at, &[sw(8), fence, add(1), go(-12)]);
            cpu.x[8].addr = at;
            cpu.x[9].addr = add(1);
            assert_eq!(cpu.run(8), 8);
            assert_eq!(cpu.x[5].addr, 2);
            cpu.x[9].addr = add(100);
            assert_eq!(cpu.run(8), 8);
            assert_eq!(cpu.x[5].addr, 202);
        }
    }
}

/// The same for the host, which has to say so.
#[test]
fn the_host_can_change_code() {
    let mut cpu = hart(RAM_BASE, &[add(1), go(-4)]);
    cpu.run(10);
    cpu.bus.ram.write(RAM_BASE, &add(10).to_le_bytes());
    cpu.update_irqs();
    cpu.run(10);
    assert_eq!(cpu.x[5].addr, 55);
}

/// An instruction half on one page and half on the next follows either half.
#[test]
fn an_instruction_across_pages() {
    let at = RAM_BASE + 0xffe;
    let mut cpu = hart(at, &[add(1), go(-4)]);
    cpu.run(4);
    // The high half, which has the immediate, is on the second page.
    cpu.bus.ram.write(RAM_BASE + 0x1000, &(add(7) >> 16).to_le_bytes()[..2]);
    cpu.update_irqs();
    cpu.run(4);
    assert_eq!((cpu.x[5].addr, cpu.pcc.addr), (16, at));
}

/// How a run is cut into calls does not show.
#[test]
fn counts_do_not_depend_on_slices() {
    // Across a page, with a trap to a handler that loops (mtvec is the base).
    let run = |slice: u32| {
        let mut cpu = hart(RAM_BASE + 0xff8, &[add(1), add(2), add(3), 0xffff_ffff]);
        cpu.csr.mtvec.addr = RAM_BASE + 0x800;
        cpu.bus.ram.write(RAM_BASE + 0x800, &add(1).to_le_bytes());
        cpu.bus.ram.write(RAM_BASE + 0x804, &go(-4).to_le_bytes());
        cpu.sync();
        let mut left = 100;
        while left > 0 {
            left -= cpu.run(slice.min(left));
        }
        (cpu.x[5].addr, cpu.pcc.addr, cpu.csr.minstret, cpu.csr.mcycle)
    };
    let one = run(1);
    assert_eq!((one.2, one.3), (99, 100));
    for slice in [2, 3, 7, 100] {
        assert_eq!(run(slice), one);
    }
}

/// Two calls of one function, on the page of its callers: it returns to each.
#[test]
fn a_return_goes_where_it_should() {
    let to = RAM_BASE + 0x100;
    let mut cpu = hart(RAM_BASE, &[jalr(1, 8, 0), add(1), jalr(1, 8, 0), add(10), go(-16)]);
    cpu.bus.ram.write(to, &add(100).to_le_bytes());
    cpu.bus.ram.write(to + 4, &RET.to_le_bytes());
    cpu.x[8].addr = to;
    assert_eq!(cpu.run(9 * 5), 9 * 5);
    assert_eq!((cpu.x[5].addr, cpu.pcc.addr), (211 * 5, RAM_BASE));
}

/// A page that is written, then run, then written again. The TLB knows it from the first
/// time.
#[test]
fn a_page_of_data_becomes_code() {
    let to = RAM_BASE + 0x1000;
    let mut cpu = hart(RAM_BASE, &[sw(0), sw(8), jalr(1, 8, 4), go(-12)]);
    cpu.bus.ram.write(to + 4, &add(0).to_le_bytes());
    cpu.bus.ram.write(to + 12, &RET.to_le_bytes());
    cpu.x[8].addr = to;
    for n in 1..5 {
        cpu.x[9].addr = add(n);
        assert_eq!(cpu.run(7), 7);
        assert_eq!((cpu.x[5].addr, cpu.pcc.addr), ((1..=n).sum(), RAM_BASE));
    }
}

/// The same, where all that wrote to the page while it was code is an SC that failed.
#[test]
fn a_failed_sc_does_not_open_a_page_of_code() {
    let to = RAM_BASE + 0x1000;
    // sc.w x6, x9, (x8)
    let sc = 3 << 27 | 9 << 20 | 8 << 15 | 2 << 12 | 6 << 7 | 0x2f;
    let lw = 8 << 15 | 2 << 12 | 7 << 7 | 0x03;
    let mut cpu = hart(RAM_BASE, &[jalr(1, 8, 0), lw, sc, sw(0), jalr(1, 8, 0), go(0)]);
    cpu.bus.ram.write(to, &add(1).to_le_bytes());
    cpu.bus.ram.write(to + 4, &RET.to_le_bytes());
    cpu.x[8].addr = to;
    cpu.x[9].addr = add(10);
    cpu.run(10);
    assert_eq!((cpu.x[5].addr, cpu.x[6].addr), (11, 1));
}

/// A page of code that moves: SFENCE.VMA has the hart look where it is now.
#[test]
fn code_that_is_mapped_anew() {
    const VA: u32 = 0x4000_0000;
    for fence in [0x1200_0073, 0x1200_0073 | 8 << 15] {
        let mut cpu = Cpu::new(Board::new(1 << 16), Config::default(), RAM_BASE);
        let ram = &mut cpu.bus.ram;
        let pte = |page: u32| (RAM_BASE / 4096 + page) << 10 | 0xcf;
        // Tables on pages 1 and 2. The first page of RAM is where it is, and VA is page 4.
        for (at, v) in [(0x1000 + 4 * 0x200, pte(3) & !0xce), (0x1000 + 4 * 0x100, pte(2) & !0xce), (0x3000, pte(0)), (0x2000, pte(4))] {
            ram.write(RAM_BASE + at, &v.to_le_bytes());
        }
        // sw x9, (x10) changes where VA is.
        for (i, w) in [jalr(1, 8, 0), 9 << 20 | 10 << 15 | 2 << 12 | 0x23, fence, jalr(1, 8, 0), go(0)].iter().enumerate() {
            ram.write(RAM_BASE + 4 * i as u32, &w.to_le_bytes());
        }
        for (page, n) in [(4, 1), (5, 10)] {
            ram.write(RAM_BASE + page * 4096, &add(n).to_le_bytes());
            ram.write(RAM_BASE + page * 4096 + 4, &RET.to_le_bytes());
        }
        // The table itself has to be in reach, on another page of the first table.
        ram.write(RAM_BASE + 0x3000 + 4 * 2, &pte(2).to_le_bytes());
        cpu.x[8].addr = VA;
        cpu.x[9].addr = pte(5);
        cpu.x[10].addr = RAM_BASE + 0x2000;
        cpu.csr.satp = 1 << 31 | RAM_BASE / 4096 + 1;
        cpu.prv = jarvis_core::Priv::S;
        cpu.sync();
        cpu.run(9);
        assert_eq!(cpu.x[5].addr, 11, "{}", cpu.csr.mcause);
    }
}
