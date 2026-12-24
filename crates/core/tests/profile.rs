//! Behaviour that the published Sail model does not have. Lockstep only sees it
//! against patched builds of the model, so these check it directly as well.

use jarvis_core::bus::RAM_BASE;
use jarvis_core::{Board, Cap, CapExt, Config, Cpu};

fn hart(cfg: Config, code: &[u32]) -> Cpu<Board> {
    let mut cpu = Cpu::new(Board::new(1 << 16), cfg, RAM_BASE);
    for (i, w) in code.iter().enumerate() {
        cpu.bus.ram.store(4 * i, 4, *w);
    }
    cpu
}
fn cap_mode(mut cpu: Cpu<Board>) -> Cpu<Board> {
    cpu.pcc.meta = cpu.fmt.with_mode(cpu.pcc.meta, false);
    cpu.sync();
    cpu
}

/// C.ADDI x8, 0; C.SLLI x8, 0; C.SRLI x8, 0; C.SRAI x8, 0
const HINTS: [u32; 4] = [0x0401, 0x0402, 0x8001, 0x8401];

#[test]
fn zero_effect_compressed_hints_keep_metadata() {
    for h in HINTS {
        for cap in [false, true] {
            let mut cpu = hart(Config::default(), &[h]);
            if cap {
                cpu = cap_mode(cpu);
            }
            let p = Cap { addr: 0x8000_1234, ..cpu.fmt.root() };
            cpu.x[8] = p;
            cpu.step();
            assert_eq!(cpu.pcc.addr, RAM_BASE + 2, "hint {h:#x}");
            assert_eq!(cpu.x[8], p, "hint {h:#x}");
        }
        // The model instead traps in capability mode.
        let mut cpu = cap_mode(hart(Config { sail_compat: true, ..Config::default() }, &[h]));
        cpu.step();
        assert_eq!(cpu.csr.mcause, 2);
    }
}

#[test]
fn no_floating_point_state() {
    // li t0, FS|VS (via lui+addi); csrrs x6, mstatus, t0; csrrs x6, mstatus, x0
    let code = [0x0000_62b7, 0x6002_8293, 0x3002_a373, 0x3000_2373];
    let mut cpu = hart(Config::default(), &code);
    for _ in 0..4 {
        cpu.step();
    }
    assert_eq!(cpu.x[5].addr, 0x6600);
    assert_eq!(cpu.x[6].addr, 0);
}

#[test]
fn store_conditional_checks_the_address_even_without_a_reservation() {
    // sc.y x5, x9, (x8), to an address with no memory behind it
    let insn = 3 << 27 | 9 << 20 | 8 << 15 | 3 << 12 | 5 << 7 | 0x7b;
    let mut cpu = cap_mode(hart(Config::default(), &[insn]));
    cpu.x[8] = Cap { addr: 0x4000_0000, ..cpu.fmt.root() };
    cpu.step();
    assert_eq!((cpu.csr.mcause, cpu.csr.mtval), (7, 0x4000_0000));
}

/// The shared, purecap-only configuration: no pointer mode anywhere.
#[test]
fn without_zyhybrid() {
    let cfg = Config { ext: CapExt { hybrid: false, levels: false }, ..Config::default() };
    let ymoder = 0x7a << 25 | 6 << 20 | 8 << 15 | 5 << 7 | 0x7b;
    let ymodeswi = 0x2b << 25 | 1 << 20 | 0x7b;
    let read_ddc = 0x03f << 20 | 2 << 12 | 5 << 7 | 0x73;
    for insn in [ymoder, ymodeswi, read_ddc] {
        let mut cpu = hart(cfg, &[insn]);
        cpu.step();
        assert_eq!(cpu.csr.mcause, 2, "{insn:#x}");
    }
    // Resets straight into capability mode: loads through x0 are reserved,
    // and AUIPC yields a capability.
    let mut cpu = hart(cfg, &[0x0000_0297, 0x0000_2303]);
    cpu.step();
    assert!(cpu.x[5].tag);
    cpu.step();
    assert_eq!(cpu.csr.mcause, 2);
}
