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
