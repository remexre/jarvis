//! The board's devices as the hart sees them, and the device tree.

use jarvis_core::boot::{self, Linux};
use jarvis_core::bus::{PLIC_BASE, POWEROFF_BASE, RAM_BASE, UART_BASE, UART_IRQ};
use jarvis_core::{fdt, Board, Bus, Config, Cpu, Priv, Ram};

const SEIP: u32 = 1 << 9;

fn hart(code: &[u32]) -> Cpu<Board> {
    let mut cpu = Cpu::new(Board::new(1 << 16), Config::default(), RAM_BASE);
    for (i, w) in code.iter().enumerate() {
        cpu.bus.ram.store(4 * i, 4, *w);
    }
    cpu
}
/// Let the serial port's receive interrupt reach S-mode.
fn enable_uart(cpu: &mut Cpu<Board>) {
    let b = &mut cpu.bus;
    b.store(UART_BASE + 1, 1, 1);
    b.store(PLIC_BASE + 4 * UART_IRQ, 4, 1);
    b.store(PLIC_BASE + 0x2080, 4, 1 << UART_IRQ);
}

#[test]
fn a_key_interrupts_supervisor_mode_until_it_is_read() {
    let mut cpu = hart(&[
        0x0000_0013, // nop
        0x0004_4503, // lbu a0, 0(s0)
        0x0000_0013,
    ]);
    enable_uart(&mut cpu);
    cpu.x[8].addr = UART_BASE;
    cpu.csr.mideleg = SEIP;
    cpu.csr.mie = SEIP;
    cpu.csr.stvec.addr = RAM_BASE + 4;
    cpu.prv = Priv::S;
    cpu.csr.mstatus = 1 << 1; // SIE
    cpu.sync();
    cpu.step();
    assert_eq!(cpu.pcc.addr, RAM_BASE + 4, "nothing pending yet");
    cpu.pcc.addr = RAM_BASE;

    cpu.bus.type_in(b"k");
    cpu.update_irqs();
    cpu.step();
    assert_eq!((cpu.csr.scause, cpu.pcc.addr), (1 << 31 | 9, RAM_BASE + 4));
    assert_ne!(cpu.mip() & SEIP, 0);
    // The load alone must lower the line; no store or host call follows it.
    cpu.step();
    assert_eq!((cpu.x[10].addr, cpu.mip() & SEIP), (b'k' as u32, 0));
}

#[test]
fn csrrs_on_mip_does_not_latch_the_external_line() {
    let mut cpu = hart(&[
        0x3440_e573, // csrrsi a0, mip, 1   (bit 0 is not writable)
        0x3440_2573, // csrr a0, mip
    ]);
    enable_uart(&mut cpu);
    cpu.bus.type_in(b"k");
    cpu.update_irqs();
    cpu.step();
    assert_eq!(cpu.x[10].addr & SEIP, SEIP, "the read sees the line");
    assert_eq!(cpu.csr.mip & SEIP, 0, "the write-back does not");
    cpu.bus.load(UART_BASE, 1);
    cpu.update_irqs();
    cpu.step();
    assert_eq!(cpu.x[10].addr & SEIP, 0);
}

#[test]
fn wfi_waits_for_input_and_power_off_stops_the_run() {
    let mut cpu = hart(&[
        0x1050_0073, // wfi
        0x0004_2023, // sw x0, 0(s0)
        0x0000_006f, // j .
    ]);
    enable_uart(&mut cpu);
    cpu.x[8].addr = POWEROFF_BASE;
    cpu.csr.mie = SEIP;
    assert_eq!((cpu.run(100), cpu.next_timer()), (1, None));
    cpu.bus.type_in(b"k");
    cpu.update_irqs();
    // Interrupts are off in M-mode, so WFI just ends and the store runs.
    assert_eq!((cpu.run(100), cpu.bus.exit), (1, Some(0)));
}

#[test]
fn next_timer_is_the_earliest_enabled_one() {
    let mut cpu = hart(&[]);
    assert_eq!(cpu.next_timer(), None);
    cpu.bus.clint.mtimecmp = 500;
    cpu.csr.stimecmp = 300;
    cpu.csr.mie = 1 << 7 | 1 << 5;
    assert_eq!(cpu.next_timer(), Some(500), "stimecmp means nothing without STCE");
    cpu.csr.menvcfgh = 1 << 31;
    assert_eq!(cpu.next_timer(), Some(300));
}

#[test]
fn device_tree_header() {
    let initrd = Some((0x8100_0000, 0x8100_1234));
    let t = fdt::board(64 << 20, "console=ttyS0", &[0; 32], initrd, false, false, 0, 0);
    let word = |i: usize| u32::from_be_bytes(t[4 * i..4 * i + 4].try_into().unwrap()) as usize;
    assert_eq!((word(0), word(1), word(5), word(6)), (0xd00d_feed, t.len(), 17, 16));
    // Structure block, then strings, end to end.
    assert_eq!((word(2) + word(9), word(3) + word(8)), (word(3), t.len()));
    assert_eq!(&t[word(3) - 4..word(3)], [0, 0, 0, 9]);
}

#[test]
fn refuses_images_that_do_not_fit() {
    let mut kernel = vec![0u8; 64];
    let boot = |ram, kernel: &[u8], initrd: &[u8]| {
        let l = Linux { firmware: &[0; 16], kernel, initrd, ..Default::default() };
        boot::linux(ram, Config::default(), &l).map(|c| c.x[11].addr)
    };
    assert!(boot(16 << 20, &kernel, &[]).is_err(), "no magic");
    kernel[0x38..0x3c].copy_from_slice(b"RSC\x05");
    kernel[0x12] = 0x80; // 8 MiB with .bss
    assert_eq!(boot(16 << 20, &kernel, &[1; 5000]), Ok(RAM_BASE + (16 << 20) - (64 << 10)));
    assert!(boot(12 << 20, &kernel, &[]).is_err(), "the kernel would meet the tree");
    assert!(boot(4 << 20, &kernel, &[]).is_err());
}

#[test]
fn clearing_tags_clears_just_the_granules_touched() {
    const N: u32 = 200;
    for (start, len) in (0..70).flat_map(|s| (0..140).map(move |l| (s * 4, l * 4))) {
        let mut ram = Ram::new(RAM_BASE, 4096);
        for g in 0..N {
            ram.store_cap(g as usize * 8, 1, true);
        }
        ram.clear_tags(RAM_BASE + start, len).unwrap();
        for g in 0..N {
            let hit = len != 0 && g >= start / 8 && g <= (start + len - 1) / 8;
            assert_eq!(ram.tag(g as usize * 8), !hit, "{start}+{len} granule {g}");
        }
    }
}
