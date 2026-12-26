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

use jarvis_core::{Cap, Config, Cpu};
use state::{TestBus, RAM_BASE};

const FUNCS: u32 = 64;

pub struct Check {
    /// Interpreted, and compiled.
    cpus: [Cpu<TestBus>; 2],
    names: Vec<String>,
    report: String,
}

/// What random programs hardly ever do, for the first seeds: instructions, by their offsets.
/// x2 and x9 to x11 are pointers to data and to the pages with the code.
const PROGRAMS: [&[(u32, &[u32])]; 2] = [
    // A function that mostly returns to where another one was called from.
    &[
        (0x00, &[0x0400_00ef]), //              jal   ra, 0x40
        (0x04, &[0x0012_8293]), //              addi  t0, t0, 1
        (0x08, &[0x0480_00ef]), //              jal   ra, 0x50
        (0x0c, &[0x0013_8393, 0xff5f_f06f]), // addi  t2, t2, 1; j 0x04
        (0x40, &[0x0011_207b, 0x0000_8067]), // sy    ra, 0(sp); ret
        (0x50, &[0x0032_fe13, 0x000e_0463]), // andi  t3, t0, 3; beqz t3, 0x5c
        (0x58, &[0x0001_10fb, 0x0000_8067]), // ly    ra, 0(sp); ret
    ],
    // A function on another page that changes after it ran 500 times.
    &[
        (0x00, &[0x1f40_0313, 0x0023_8eb7]), // li    t1, 500; lui t4, 0x238
        (0x08, &[0x393e_8e93]), //              addi  t4, t4, 0x393: addi t2, t2, 2
        (0x0c, &[0x0012_8293]), //              addi  t0, t0, 1
        (0x10, &[0x7f10_00ef]), //              jal   ra, 0x1000
        (0x14, &[0xfe62_9ce3]), //              bne   t0, t1, 0x0c
        (0x18, &[0x01d5_2023, 0xff1f_f06f]), // sw    t4, 0(a0); j 0x0c
        (0x1000, &[0x0013_8393, 0x0000_8067]), // addi t2, t2, 1; ret
    ],
];
fn fixed(cpu: &mut Cpu<TestBus>, program: &[(u32, &[u32])]) {
    *cpu = Cpu::new(TestBus::new(gen::RAM_SIZE), Config::default(), RAM_BASE);
    for &(at, words) in program {
        for (i, w) in words.iter().enumerate() {
            cpu.bus.ram.store(at as usize + 4 * i, 4, *w);
        }
    }
    let root = cpu.fmt.root();
    cpu.pcc.meta = cpu.fmt.with_mode(root.meta, false);
    for (r, at) in [(2, 0x8000), (9, 0), (10, 0x1000), (11, 0x2000)] {
        cpu.x[r] = Cap { addr: RAM_BASE + at, ..root };
    }
    cpu.sync();
}

#[no_mangle]
pub extern "C" fn check_new() -> *mut Check {
    let mut cpus = [(); 2].map(|_| Cpu::new(TestBus::new(gen::RAM_SIZE), Config::default(), RAM_BASE));
    let names = state::names(&mut cpus[0]);
    Box::into_raw(Box::new(Check { cpus, names, report: String::new() }))
}

/// Runs the program of a seed for up to `max` steps. Returns how many it took, or minus that
/// and one more if there is a difference.
///
/// # Safety
/// `c` is from `check_new`.
#[no_mangle]
pub unsafe extern "C" fn check_run(c: *mut Check, seed: u64, max: u32) -> i32 {
    let Check { cpus, names, report } = &mut *c;
    let mut end = [vec![], vec![]];
    let mut ran = 0;
    for (which, cpu) in cpus.iter_mut().enumerate() {
        let mut r = gen::Rng::new(seed);
        if let Some(p) = PROGRAMS.get(seed as usize) {
            fixed(cpu, p);
        } else if r.pct(85) {
            gen::fill_loops(cpu, &mut r, Config::default());
        } else {
            gen::fill(cpu, &mut r, Config::default());
        }
        let (after, funcs) = (1 + r.below(60), r.pick(&[FUNCS, FUNCS, 3]));
        if which == 1 && !jit::start(cpu, after, funcs) {
            *report = "    cannot compile anything\n".into();
            return -1;
        }
        let steps = (if (seed as usize) < PROGRAMS.len() { 5000 } else { 1 + r.below(4000) }).min(max);
        let mut left = steps;
        while left > 0 {
            let most = if r.pct(30) { 60 } else { 2000 };
            let n = (1 + r.below(most)).min(left);
            left -= if which == 0 { cpu.run(n) } else { cpu.run_on::<jit::Compiled>(n) };
            if cpu.wfi {
                // Nothing will wake it.
                break;
            }
            if r.pct(10) {
                gen::remap(cpu, &mut r);
            }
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
