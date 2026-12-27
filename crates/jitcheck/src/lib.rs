//! Runs random programs twice in WebAssembly, interpreted and compiled, and compares the
//! state and memory afterwards. scripts/check-jit.mjs calls this.
#![cfg(target_family = "wasm")]

#[allow(dead_code)]
#[path = "../../cosim/src/gen.rs"]
mod gen;
#[path = "../../wasm/src/jit.rs"]
mod jit;
#[allow(dead_code)]
#[path = "../../cosim/src/state.rs"]
mod state;

use jarvis_core::jit::{Host, Pace, KEY};
use jarvis_core::profile::Profile;
use jarvis_core::cap::perm::LM;
use jarvis_core::{Cap, Config, Cpu};
use state::{TestBus, RAM_BASE};

const FUNCS: u32 = 64;

/// The interpreter, noting what it runs.
struct Recording;
impl Host for Recording {
    const COMPILES: bool = false;
    const RECORDS: bool = true;
    fn table() -> u32 {
        unreachable!()
    }
    fn enter(_: *mut (), _: u32, _: u32, _: u32, _: u32) -> u32 {
        unreachable!()
    }
    fn load(_: &[u8]) -> bool {
        false
    }
}

pub struct Check {
    /// Interpreted, and compiled.
    cpus: [Cpu<TestBus>; 2],
    names: Vec<String>,
    report: String,
}

/// What random programs hardly ever do, for the first seeds: instructions, by their offsets.
/// x2 and x9 to x11 are pointers to data and to the pages with the code. x12 is a pointer to
/// data that points 16 bytes below its bounds, x14 is one that lacks LM, and x20 is one to 0x40
/// for code that ends with the first page. x21 is one to there that has lost its tag, and x22
/// one to the first page. x23 reaches past the end of the address space. Traps go to 0x100.
#[rustfmt::skip]
const PROGRAMS: [&[(u32, &[u32])]; 12] = [
    // A function that mostly returns to where another one was called from.
    &[
        (0x00, &[0x0400_00ef]),                 // jal   ra, 0x40
        (0x04, &[0x0012_8293]),                 // addi  t0, t0, 1
        (0x08, &[0x0480_00ef]),                 // jal   ra, 0x50
        (0x0c, &[0x0013_8393, 0xff5f_f06f]),    // addi  t2, t2, 1; j 0x04
        (0x40, &[0x0011_207b, 0x0000_8067]),    // sy    ra, 0(sp); ret
        (0x50, &[0x0032_fe13, 0x000e_0463]),    // andi  t3, t0, 3; beqz t3, 0x5c
        (0x58, &[0x0001_10fb, 0x0000_8067]),    // ly    ra, 0(sp); ret
    ],
    // A function on another page that changes after it ran 200 times, called from another one.
    &[
        (0x00, &[0x0c80_0313, 0x0023_8eb7]),    // li    t1, 200; lui t4, 0x238
        (0x08, &[0x393e_8e93]),                 // addi  t4, t4, 0x393: addi t2, t2, 2
        (0x0c, &[0x0340_00ef]),                 // jal   ra, 0x40
        (0x10, &[0xfe62_9ee3, 0x01d5_2023, 0xff5f_f06f]),// bne   t0, t1, 0x0c; sw t4, 0(a0); j 0x0c
        (0x40, &[0x0011_207b, 0x7bd0_00ef]),    // sy    ra, 0(sp); jal ra, 0x1000
        (0x48, &[0x7b90_00ef]),                 // jal   ra, 0x1000
        (0x4c, &[0x0001_10fb, 0x0012_8293, 0x0000_8067]),// ly    ra, 0(sp); addi t0, t0, 1; ret
        (0x1000, &[0x0013_8393, 0x0000_8067]),  // addi  t2, t2, 1; ret
    ],
    // A function that changes the one that called it, after 200 times.
    &[
        (0x00, &[0x0c80_0313, 0x0023_8eb7]),    // li    t1, 200; lui t4, 0x238
        (0x08, &[0x393e_8e93]),                 // addi  t4, t4, 0x393: addi t2, t2, 2
        (0x0c, &[0x0340_00ef, 0xffdf_f06f]),    // jal   ra, 0x40; j 0x0c
        (0x40, &[0x0011_207b, 0x7bd0_00ef]),    // sy    ra, 0(sp); jal ra, 0x1000
        (0x48, &[0x0013_8393]),                 // addi  t2, t2, 1
        (0x4c, &[0x0001_10fb, 0x0000_8067]),    // ly    ra, 0(sp); ret
        (0x1000, &[0x0012_8293, 0x0062_9463]),  // addi  t0, t0, 1; bne t0, t1, 0x100c
        (0x1008, &[0x05d4_a423, 0x0000_8067]),  // sw    t4, 0x48(s1); ret
    ],
    // Accesses 1 KiB below what a pointer reaches that is a little below that itself, through one
    // that has lost its tag on the way out of its bounds, and through an integer that is inside
    // those of the pointer that was there before.
    &[
        (0x00, &[0x0012_8293]),                 // addi  t0, t0, 1
        (0x04, &[0x0032_fe13, 0x020e_1263]),    // andi  t3, t0, 3; bnez t3, 0x2c
        (0x0c, &[0xc106_2e03]),                 // lw    t3, -1008(a2)
        (0x10, &[0xc186_4e7b, 0x3f8e_2e03]),    // addi  t3, a2, -1000; lw t3, 1016(t3)
        (0x18, &[0x8000_8eb7]),                 // lui   t4, 0x80008
        (0x1c, &[0x0186_4e7b, 0x000e_2783]),    // addi  t3, a2, 24; lw a5, 0(t3)
        (0x24, &[0x410e_ce7b, 0x000e_2e03]),    // cheri addi t3, t4, 0x410; lw t3, 0(t3)
        (0x2c, &[0x0001_2e03, 0x0106_2e03]),    // lw    t3, 0(sp); lw t3, 16(a2): both are in the TLB
        (0x34, &[0xfcdf_f06f]),                 // j     0x00
        (0x100, &[0x3410_2ff3, 0x004f_cffb]),   // csrr  t6, mepc; addi t6, t6, 4
        (0x108, &[0x341f_9073, 0x3020_0073]),   // csrw  mepc, t6; mret
    ],
    // Two modes. The function in one of them has a part that is compiled before it
    // first runs, and that may happen while the hart is in the other. It starts with something for
    // the interpreter.
    &[
        (0x00, &[0x0400_10ef]),                 // jal   ra, 0x1040
        (0x04, &[0x5610_007b, 0x0140_0e13]),    // ymodeswi; li t3, 20
        (0x0c, &[0xfffe_0e13, 0xfe0e_1ee3]),    // addi  t3, t3, -1; bnez t3, 0x0c
        (0x14, &[0x5600_007b, 0xfe9f_f06f]),    // ymodeswy; j 0x00
        (0x1040, &[0x0012_8293]),                 // addi  t0, t0, 1
        (0x1044, &[0x03f2_f313, 0x0003_1e63]),    // andi  t1, t0, 63; bnez t1, 0x1064
        (0x104c, &[0x0011_207b, 0x0200_00ef]),    // sy    ra, 0(sp); jal ra, 0x1070
        (0x1054, &[0x0007_1efb, 0x0001_868a]),    // ly    t4, 0(a4); c.mv a3, sp; c.nop
        (0x105c, &[0x0001_10fb, 0x0006_a783]),    // ly    ra, 0(sp); lw a5, 0(a3)
        (0x1064, &[0x0000_8067]),                 // ret
        (0x1070, &[0x0023_8393, 0x0000_8067]),    // addi  t2, t2, 2; ret
    ],
    // A function that calls itself 300 times: more than there may be calls inside each other.
    &[
        (0x00, &[0x12c0_0293, 0x03c0_00ef]),    // li    t0, 300; jal ra, 0x40
        (0x08, &[0x0013_8393, 0xff5f_f06f]),    // addi  t2, t2, 1; j 0x00
        (0x40, &[0xff01_417b, 0x0011_207b]),    // addi  sp, sp, -16; sy ra, 0(sp)
        (0x48, &[0xfff2_8293, 0x0002_8463]),    // addi  t0, t0, -1; beqz t0, 0x54
        (0x50, &[0xff1f_f0ef]),                 // jal   ra, 0x40
        (0x54, &[0x0001_10fb, 0x0101_417b, 0x0000_8067]),// ly    ra, 0(sp); addi sp, sp, 16; ret
    ],
    // For pages that trade places: the same on each of them, but for the last function.
    &[
        (0x00, &[0x0400_00ef, 0xffdf_f06f]), //   jal   ra, 0x40; j 0x00
        (0x40, &[0x0600_897b, 0x0bc0_10ef]), //   ymv   s2, ra; jal ra, 0x1100
        (0x48, &[0x0609_00fb, 0x0000_8067]), //   ymv   ra, s2; ret
        (0x100, &[0x0013_8393, 0x0000_8067]), //  addi  t2, t2, 1; ret
    ],
    // The length of an integer in a register that had a capability, that of everything, and that of
    // something that is cut off by the end of the address space.
    &[
        (0x00, &[0x0012_8293]),                 // addi  t0, t0, 1
        (0x04, &[0x0186_4e7b, 0x000e_2783]),    // cheri addi t3, a2, 24; lw a5, 0(t3)
        (0x0c, &[0x8000_8eb7, 0x410e_ce7b]),    // lui   t4, 0x80008; cheri addi t3, t4, 0x410
        (0x14, &[0xf43e_0f7b, 0xf431_087b]),    // ylenr t5, t3; ylenr a6, sp
        (0x1c, &[0xf43b_88fb, 0xfe1f_f06f]),    // ylenr a7, s7; j 0x00
        (0x100, &[0x3410_2ff3, 0x004f_cffb]),   // csrr  t6, mepc; addi t6, t6, 4
        (0x108, &[0x341f_9073, 0x3020_0073]),   // csrw  mepc, t6; mret
    ],
    // A function that goes on on the next page, which PCC does not reach each fourth time.
    &[
        (0x00, &[0x0012_8293]),                 // addi  t0, t0, 1
        (0x04, &[0x0032_fe13, 0x000e_1663]),    // andi  t3, t0, 3; bnez t3, 0x14
        (0x0c, &[0x000a_00e7, 0xff1f_f06f]),    // jalr  ra, 0(s4); j 0x00
        (0x14, &[0x02c0_00ef, 0xfe9f_f06f]),    // jal   ra, 0x40; j 0x00
        (0x40, &[0x0600_897b, 0x0bc0_10ef]),    // ymv   s2, ra; jal ra, 0x1100
        (0x48, &[0x0609_00fb, 0x0000_8067]),    // ymv   ra, s2; ret
        (0x100, &[0xf01f_f06f]),                // j     0x00
        (0x1100, &[0x0013_8393, 0x0000_8067]),  // addi  t2, t2, 1; ret
    ],
    // A function that each fourth time is called, and each fourth time returns, through a
    // pointer without its tag.
    &[
        (0x00, &[0x0012_8293]),                 // addi  t0, t0, 1
        (0x04, &[0x0032_fe13, 0x000e_1663]),    // andi  t3, t0, 3; bnez t3, 0x14
        (0x0c, &[0x000a_80e7, 0xff1f_f06f]),    // jalr  ra, 0(s5); j 0x00
        (0x14, &[0x02c0_00ef, 0xfe9f_f06f]),    // jal   ra, 0x40; j 0x00
        (0x40, &[0x0013_8393, 0x0033_fe93]),    // addi  t2, t2, 1; andi t4, t2, 3
        (0x48, &[0x000e_9a63, 0x0011_207b]),    // bnez  t4, 0x5c; sy ra, 0(sp)
        (0x50, &[0x0001_2f83, 0x01f1_2023]),    // lw    t6, 0(sp); sw t6, 0(sp)
        (0x58, &[0x0001_10fb, 0x0000_8067]),    // ly    ra, 0(sp); ret
        (0x100, &[0xf01f_f06f]),                // j     0x00
    ],
    // A loop around a jump to one of four places, one of which calls a function.
    &[
        (0x00, &[0x0012_8293]),                 // addi  t0, t0, 1
        (0x04, &[0x0032_fe13, 0x004e_1e13]),    // andi  t3, t0, 3; slli t3, t3, 4
        (0x0c, &[0x07cb_0efb, 0x040e_8067]),    // cheri add t4, s6, t3; jr 0x40(t4)
        (0x40, &[0x0013_8393, 0xfbdf_f06f]),    // addi  t2, t2, 1; j 0x00
        (0x50, &[0x0051_2023, 0xfadf_f06f]),    // sw    t0, 0(sp); j 0x00
        (0x60, &[0x7a10_00ef, 0xf9df_f06f]),    // jal   ra, 0x1000; j 0x00
        (0x70, &[0x0001_2f03, 0xf8df_f06f]),    // lw    t5, 0(sp); j 0x00
        (0x1000, &[0x0013_8393, 0x0000_8067]),  // addi  t2, t2, 1; ret
    ],
    // For pages that trade places too, but here a function goes on on the next one.
    &[
        (0x00, &[0x0400_00ef, 0xffdf_f06f]), //   jal   ra, 0x40; j 0x00
        (0x40, &[0x0012_8293, 0x0bc0_106f]), //   addi  t0, t0, 1; j 0x1100
        (0x100, &[0x0013_8393, 0x0000_8067]), //  addi  t2, t2, 1; ret
    ],
];
/// How many seeds each of them gets, for other numbers of steps and other profiles.
const WAYS: usize = 64;

fn fixed(cpu: &mut Cpu<TestBus>, program: &[(u32, &[u32])]) {
    *cpu = Cpu::new(TestBus::new(gen::RAM_SIZE), Config::default(), RAM_BASE);
    for &(at, words) in program {
        for (i, w) in words.iter().enumerate() {
            cpu.bus.ram.store(at as usize + 4 * i, 4, *w);
        }
    }
    let paged = [6, 11].iter().any(|&i| std::ptr::eq(program, PROGRAMS[i]));
    if paged {
        gen::copy_pages(cpu);
    }
    let root = cpu.fmt.root();
    cpu.pcc.meta = cpu.fmt.with_mode(root.meta, false);
    for (r, at) in [(2, 0x8000), (9, 0), (10, 0x1000), (11, 0x2000)] {
        cpu.x[r] = Cap { addr: RAM_BASE + at, ..root };
    }
    let data = Cap { addr: RAM_BASE + 0x8400, ..root };
    let data = cpu.fmt.set_bounds(data, 64, true);
    cpu.x[12] = cpu.fmt.yaddrw(data, data.addr - 16, false);
    cpu.x[14] = cpu.fmt.ypermc(Cap { addr: RAM_BASE + 0x8800, ..root }, LM);
    let code = cpu.fmt.set_bounds(Cap { addr: RAM_BASE, ..cpu.pcc }, 0x1000, true);
    cpu.x[20] = cpu.fmt.yaddrw(code, RAM_BASE + 0x40, false);
    cpu.x[22] = cpu.pcc;
    cpu.x[21] = Cap { addr: RAM_BASE + 0x40, tag: false, ..cpu.pcc };
    let data = cpu.fmt.set_bounds(Cap { addr: 0x8000_f000, ..root }, 0x2000, true);
    cpu.x[23] = Cap { addr: 0xffff_f000, ..data };
    assert!([12, 14, 20, 23].iter().all(|&r| cpu.x[r].tag));
    cpu.csr.mtvec = Cap { addr: RAM_BASE + 0x100, ..cpu.pcc };
    cpu.sync();
}

/// Compiles some functions from a disk. Returns whether there are more.
fn go_ahead(cpu: &mut Cpu<TestBus>, disk: &[u8], some: usize) -> bool {
    if cpu.compile_some_ahead::<jit::Compiled>(some) {
        return true;
    }
    let Some(s) = cpu.next_ahead() else { return false };
    cpu.read_ahead(&disk[s.first as usize * 4096..][..s.count as usize * 4096]);
    true
}

#[no_mangle]
pub extern "C" fn check_new() -> *mut Check {
    let mut cpus = [(); 2].map(|_| Cpu::new(TestBus::new(gen::RAM_SIZE), Config::default(), RAM_BASE));
    let names = state::names(&mut cpus[0]);
    Box::into_raw(Box::new(Check { cpus, names, report: String::new() }))
}

/// Runs the program of a seed for up to `max` steps. Returns how many it took, or minus that
/// and one more if there is a difference, or `i32::MIN` if one is to be expected.
///
/// # Safety
/// `c` is from `check_new`.
#[no_mangle]
pub unsafe extern "C" fn check_run(c: *mut Check, seed: u64, max: u32) -> i32 {
    let Check { cpus, names, report } = &mut *c;
    let mut end = [vec![], vec![]];
    let mut ran = 0;
    let mut profile = Profile::default();
    for (which, cpu) in cpus.iter_mut().enumerate() {
        let mut r = gen::Rng::new(seed);
        if let Some(p) = PROGRAMS.get(seed as usize / WAYS) {
            fixed(cpu, p);
        } else if r.pct(85) {
            gen::fill_loops(cpu, &mut r, Config::default());
        } else {
            gen::fill(cpu, &mut r, Config::default());
        }
        // As a host does it. Otherwise it is up to the first store to a page with decoded code,
        // and compiling decodes more of them.
        cpu.update_irqs();
        let (after, funcs) = (1 + r.below(60), r.pick(&[FUNCS, FUNCS, 3]));
        let pace = Pace { after, wait: r.pick(&[0, 100, 1000, 10_000]), warm: r.pick(&[0, 0, 0, 2]) };
        // Half of the time it knows all about the program, or about half of it.
        let share = r.pick(&[0.0, 0.0, 0.5, 1.0]);
        // And of what it knows, it may compile some from a disk that has what RAM has now: all of
        // it at once, or on the way. By then it may be in RAM no more.
        let ahead = r.pick(&[0, 1000, 1000, 50, 10]);
        let some = r.pick(&[1, 3, 32]);
        let mut disk = vec![];
        if which == 0 {
            cpu.record();
        } else {
            if ahead != 0 {
                disk = cpu.bus.ram.bytes.clone();
                profile.look_at("disk", &disk);
            }
            if !jit::start(cpu, pace, funcs, std::mem::take(&mut profile)) {
                *report = "    cannot compile anything\n".into();
                return -1;
            }
            let mut key = [0; KEY];
            key.iter_mut().zip(seed..).for_each(|(k, i)| *k = (i.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56) as u8);
            cpu.compile_ahead(&key, &["disk"]);
            if ahead == 1000 {
                while go_ahead(cpu, &disk, some) {}
            }
        }
        let steps = (if (seed as usize) < WAYS * PROGRAMS.len() { 5000 } else { 1 + r.below(4000) }).min(max);
        let mut left = steps;
        while left > 0 {
            let most = if r.pct(30) { 60 } else { 2000 };
            let n = (1 + r.below(most)).min(left);
            if r.pct(ahead % 1000) && which == 1 {
                let _ = go_ahead(cpu, &disk, some) && go_ahead(cpu, &disk, some);
            }
            left -= if which == 0 { cpu.run_on::<Recording>(n) } else { cpu.run_on::<jit::Compiled>(n) };
            if cpu.wfi {
                // Nothing will wake it.
                break;
            }
            if r.pct(if (seed as usize) < WAYS * PROGRAMS.len() { 50 } else { 10 }) {
                // Of the last program, the first page stays, for the function to go on elsewhere.
                gen::remap(cpu, &mut r, (seed as usize / WAYS == PROGRAMS.len() - 1) as u32);
            }
        }
        if which == 0 && share > 0.0 {
            cpu.record().keep(share, r.pick(&[0.5, 1.0]));
            profile = cpu.record().profile();
        }
        state::get(cpu, &mut end[which]);
        end[which].push(left);
        ran = steps - left;
    }
    let [one, two] = &end;
    let ram = cpus.each_ref().map(|c| (&c.bus.ram.bytes, &c.bus.ram.tags));
    if one == two && ram[0] == ram[1] {
        return ran as i32;
    }
    if seed as usize >= WAYS * PROGRAMS.len() && cpus[0].bus.pt_written {
        // Without a fence, it is anyone's guess when a new page table entry counts.
        return i32::MIN;
    }
    *report = state::state_diff(one, two, names).unwrap_or_default();
    if ram[0].0 != ram[1].0 {
        let at = (0..ram[0].0.len()).find(|&i| ram[0].0[i] != ram[1].0[i]).unwrap();
        *report += &format!("    memory, first at {:#x}\n", RAM_BASE as usize + at);
    }
    if ram[0].1 != ram[1].1 {
        let at = (0..ram[0].1.len()).find(|&i| ram[0].1[i] != ram[1].1[i]).unwrap();
        *report += &format!("    tags, first at {:#x}\n", RAM_BASE as usize + 8 * at);
    }
    -1 - ran as i32
}

/// What was different the last time: where the text is, and in bit 32 on, its length.
///
/// # Safety
/// `c` is from `check_new`.
#[no_mangle]
pub unsafe extern "C" fn check_report(c: *mut Check) -> u64 {
    let report = &(*c).report;
    report.as_ptr() as u64 | (report.len() as u64) << 32
}
