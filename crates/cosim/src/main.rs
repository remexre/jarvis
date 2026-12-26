//! Lockstep comparison of the jarvis core with the Sail RISC-V CHERI model.
//!
//!   jarvis-cosim ORACLE.so random [--seed N] [--tests N] [--steps N]
//!   jarvis-cosim ORACLE.so bursts [--seed N] [--tests N] [--steps N]
//!   jarvis-cosim ORACLE.so elf FILE...
//!   jarvis-cosim ORACLE.so reset
//!   jarvis-cosim ORACLE.so linux [--skip N] [--steps N] [SCRIPT]
//!
//! ORACLE.so is stock.so, profile.so or purecap.so, as scripts/build-sail.sh
//! makes them. Its name decides how the core is configured.
//!
//! After every step the whole architectural state is compared: registers with
//! their metadata and tags, PCC, privilege and every CSR. Memory and memory
//! tags are compared at the end of each random test.
//!
//! The core only takes single steps there. `bursts` compares those with longer runs of
//! the core itself, and leaves Sail out: only the name of ORACLE.so counts.

mod gen;
mod linux;
mod oracle;
mod state;

use jarvis_core::{CapExt, Config, Cpu, Ram};
use oracle::Oracle;
use state::{TestBus, RAM_BASE};
use std::collections::BTreeMap;

struct Args {
    lib: String,
    mode: String,
    files: Vec<String>,
    seed: u64,
    tests: u64,
    steps: u64,
    skip: u64,
    keep_going: u32,
    trace: bool,
}

fn args() -> Args {
    let mut it = std::env::args().skip(1);
    let usage = "usage: jarvis-cosim ORACLE.so random|bursts|elf|reset|linux [options] [files]";
    let mut a = Args {
        lib: it.next().expect(usage),
        mode: it.next().expect(usage),
        files: vec![],
        seed: 0,
        tests: 1000,
        steps: 0,
        skip: 0,
        keep_going: 1,
        trace: false,
    };
    while let Some(x) = it.next() {
        let mut num = || it.next().and_then(|v| v.parse::<u64>().ok()).expect("a number");
        match x.as_str() {
            "--trace" => a.trace = true,
            "--seed" => a.seed = num(),
            "--tests" => a.tests = num(),
            "--steps" => a.steps = num(),
            "--skip" => a.skip = num(),
            "--max-failures" => a.keep_going = num() as u32,
            _ => a.files.push(x),
        }
    }
    a
}

/// The two sides, and scratch space to compare them.
struct Pair {
    cpu: Cpu<TestBus>,
    sail: Oracle,
    ours: Vec<u32>,
    theirs: Vec<u32>,
    names: Vec<String>,
}

fn push_memory(sail: &mut Oracle, ram: &Ram) {
    let mut off = 0;
    for piece in sail.ram() {
        piece.copy_from_slice(&ram.bytes[off..off + piece.len()]);
        off += piece.len();
    }
    sail.tags().copy_from_slice(&ram.tags);
}

fn memory_diff(sail: &mut Oracle, ram: &Ram) -> Option<String> {
    let mut off = 0;
    for piece in sail.ram() {
        let ours = &ram.bytes[off..off + piece.len()];
        if let Some(i) = (0..piece.len()).find(|&i| piece[i] != ours[i]) {
            return Some(format!(
                "    byte {:#x}: core {:#04x}, sail {:#04x}\n",
                RAM_BASE as usize + off + i,
                ours[i],
                piece[i]
            ));
        }
        off += piece.len();
    }
    let tags = sail.tags();
    (0..tags.len()).find(|&i| tags[i] != ram.tags[i]).map(|i| {
        format!("    tag at {:#x}: sail {}, core differs\n", RAM_BASE as usize + 8 * i, tags[i])
    })
}

fn state_diff(ours: &[u32], theirs: &[u32], names: &[String]) -> Option<String> {
    if ours == theirs {
        return None;
    }
    let mut s = String::new();
    for ((n, a), b) in names.iter().zip(ours).zip(theirs) {
        if a != b {
            s += &format!("    {n}: core {a:#010x}, sail {b:#010x}\n");
        }
    }
    Some(s)
}

enum Outcome {
    Agree,
    /// Sail raised an internal error rather than defining a behaviour.
    SailThrew,
    /// The instruction is one the profile deliberately treats differently.
    Known(&'static str),
    Differ(String),
}

impl Pair {
    fn new(lib: &str, ram: u32, cfg: Config) -> Pair {
        let mut cpu = Cpu::new(TestBus::new(ram), cfg, RAM_BASE);
        let sail = Oracle::load(lib, ram).unwrap_or_else(|e| {
            eprintln!("cannot load the Sail model: {e}\nrun scripts/build-sail.sh first");
            std::process::exit(2);
        });
        let names = state::names(&mut cpu);
        assert_eq!(names.len(), sail.words(), "state vectors out of step");
        let n = names.len();
        Pair { cpu, sail, ours: vec![], theirs: vec![0; n], names }
    }

    /// Copy our state and memory into Sail.
    fn push(&mut self) {
        state::get(&mut self.cpu, &mut self.ours);
        self.sail.set(&self.ours);
        push_memory(&mut self.sail, &self.cpu.bus.ram);
    }

    fn state_diff(&mut self) -> Option<String> {
        state::get(&mut self.cpu, &mut self.ours);
        self.sail.get(&mut self.theirs);
        state_diff(&self.ours, &self.theirs, &self.names)
    }

    fn memory_diff(&mut self) -> Option<String> {
        memory_diff(&mut self.sail, &self.cpu.bus.ram)
    }

    /// The instruction about to run, as far as it can be peeked at.
    fn peek(&mut self) -> Option<u32> {
        self.cpu.peek_insn(|bus, pa| bus.ram.offset(pa, 2).map(|o| bus.ram.load(o, 2)))
    }

    /// Step both sides once and compare.
    fn step(&mut self) -> Outcome {
        let insn = self.peek();
        self.cpu.step();
        self.cpu.bus.clint.mtime = self.cpu.bus.clint.mtime.wrapping_add(1);
        self.cpu.update_irqs();
        if std::mem::take(&mut self.cpu.bus.pt_written) {
            // Sail's side never caches translations.
            self.cpu.flush_tlb();
        }
        if !self.sail.step() {
            return Outcome::SailThrew;
        }
        match self.state_diff() {
            None => Outcome::Agree,
            Some(d) => match insn.and_then(known) {
                Some(k) => Outcome::Known(k),
                None => Outcome::Differ(d),
            },
        }
    }
}

/// Encodings where the pinned Sail model goes beyond the extensions it claims.
fn known(insn: u32) -> Option<&'static str> {
    if insn & 0x7f == 0x73 && insn >> 12 & 7 != 0 && insn >> 20 == 0x7a0 {
        return Some("tselect, a debug CSR");
    }
    None
}

/// The core's configuration to match a model.
fn config(lib: &str) -> Config {
    let model = std::path::Path::new(lib).file_stem().and_then(|s| s.to_str());
    let (hybrid, levels, sail_compat) = match model {
        // Unmodified: Zylg is always there, and the draft's latest changes not.
        Some("stock") => (true, true, true),
        // The jarvis profile, exactly.
        Some("profile") => (true, false, false),
        // The same without Zyhybrid, as a purecap-only machine would be.
        Some("purecap") => (false, false, false),
        _ => panic!("{lib}: expected stock.so, profile.so or purecap.so"),
    };
    Config { ext: CapExt { hybrid, levels }, pte_caps: false, sail_compat, tlb: false }
}

fn random(a: &Args) -> bool {
    let cfg = config(&a.lib);
    let mut p = Pair::new(&a.lib, gen::RAM_SIZE, cfg);
    let (mut steps, mut failures, mut threw) = (0u64, 0, 0u64);
    let mut known: BTreeMap<&str, u64> = BTreeMap::new();
    let mut traps: BTreeMap<u32, u64> = BTreeMap::new();
    let mut ops: BTreeMap<String, u64> = BTreeMap::new();
    for t in 0..a.tests {
        let seed = a.seed + t;
        let mut r = gen::Rng::new(seed);
        let tlb = r.pct(50);
        gen::fill(&mut p.cpu, &mut r, Config { tlb, ..cfg });
        p.push();
        let mut last_trap = (0, 0);
        let limit = if a.steps == 0 { 100 } else { a.steps };
        for n in 0..limit {
            let insn = p.peek();
            let pc = p.cpu.pcc.addr;
            let (before, instret) = (p.cpu.prv, p.cpu.csr.minstret);
            let int = p.cpu.in_int_mode();
            if a.trace {
                p.sail.trace(true);
            }
            let out = p.step();
            steps += 1;
            let mut stuck = false;
            if p.cpu.csr.minstret == instret.wrapping_add(1) {
                *ops.entry(op_name(insn.unwrap_or(0))).or_default() += 1;
                last_trap = (0, 0);
            } else {
                let c = &p.cpu.csr;
                let cause = if p.cpu.prv == jarvis_core::Priv::S { c.scause } else { c.mcause };
                if cause >> 31 != 0 || cause <= 36 {
                    *traps.entry(cause).or_default() += 1;
                }
                // A handler that faults on its first instruction goes nowhere.
                let here = (cause, p.cpu.pcc.addr);
                stuck = here == last_trap;
                last_trap = here;
            }
            let diff = match out {
                Outcome::Agree if stuck || n + 1 == limit => match p.memory_diff() {
                    None => break,
                    Some(d) => d,
                },
                Outcome::Agree => continue,
                Outcome::Known(k) => {
                    *known.entry(k).or_default() += 1;
                    break;
                }
                Outcome::SailThrew => {
                    threw += 1;
                    break;
                }
                Outcome::Differ(d) => d,
            };
            failures += 1;
            println!(
                "seed {seed} step {n}: pc {pc:#010x} insn {} from {before:?} {} tlb {tlb}\n{diff}",
                insn.map_or("?".into(), |i| format!("{i:#010x} ({})", op_name(i))),
                if int { "int" } else { "cap" },
            );
            break;
        }
        if failures >= a.keep_going {
            break;
        }
    }
    println!("{steps} steps compared, {failures} mismatches, {threw} tests cut short by Sail errors");
    for (k, n) in known {
        println!("  {n} tests cut short: {k}");
    }
    if a.trace || std::env::var_os("JARVIS_STATS").is_some() {
        println!("retired: {ops:?}\ntraps: {traps:x?}");
    }
    failures == 0
}

/// Runs random programs twice on the core: one step at a time, and in runs of random
/// lengths. The state afterwards and memory have to be the same.
fn bursts(a: &Args) -> bool {
    let cfg = config(&a.lib);
    let mut cpus = [(); 2].map(|_| Cpu::new(TestBus::new(gen::RAM_SIZE), cfg, RAM_BASE));
    let names = state::names(&mut cpus[0]);
    let (mut steps, mut failures, mut skipped, mut retired) = (0u64, 0, 0, 0u64);
    for seed in a.seed..a.seed + a.tests {
        let mut end = [vec![], vec![]];
        for (which, cpu) in cpus.iter_mut().enumerate() {
            let mut r = gen::Rng::new(seed);
            let tlb = r.pct(80);
            gen::fill(cpu, &mut r, Config { tlb, ..cfg });
            let start = cpu.csr.minstret;
            let mut left = if a.steps == 0 { 1 + r.below(400) } else { a.steps as u32 };
            steps += left as u64;
            while left > 0 {
                left -= cpu.run(if which == 0 { 1 } else { (1 + r.below(60)).min(left) });
            }
            retired += cpu.csr.minstret.wrapping_sub(start) & 0x3ff;
            state::get(cpu, &mut end[which]);
        }
        // Without a fence, it is anyone's guess when a new page table entry counts.
        if cpus[0].bus.pt_written {
            skipped += 1;
            continue;
        }
        let [one, many] = &end;
        let memory = cpus[0].bus.ram.bytes != cpus[1].bus.ram.bytes || cpus[0].bus.ram.tags != cpus[1].bus.ram.tags;
        if let Some(d) = state_diff(one, many, &names).or(memory.then(|| "    memory\n".into())) {
            println!("seed {seed}: single steps (as \"core\") and runs (as \"sail\") differ\n{d}");
            failures += 1;
            if failures >= a.keep_going {
                break;
            }
        }
    }
    println!("{} steps in {} tests, {} retired: {failures} differ, {skipped} left out since they wrote page tables", steps / 2, a.tests, retired / 2);
    failures == 0
}

fn op_name(i: u32) -> String {
    if i & 3 != 3 {
        return format!("c.q{}.{}", i & 3, i >> 13 & 7);
    }
    let (op, f3, f7) = (i & 0x7f, i >> 12 & 7, i >> 25);
    match (op, f3) {
        (0x7b, 0) if f7 == 0b1111010 => format!("y.get{}", i >> 20 & 31),
        (0x7b, 0) => format!("y.{f7:07b}"),
        (0x7b, 3) | (0x2f, _) => format!("{op:02x}.{f3}.{:05b}", f7 >> 2),
        (0x73, 0) => format!("sys.{:03x}", i >> 20),
        (0x33, _) => format!("33.{f3}.{f7:02x}"),
        _ => format!("{op:02x}.{f3}"),
    }
}

fn elfs(a: &Args) -> bool {
    const RAM: u32 = 4 << 20;
    let mut p = Pair::new(&a.lib, RAM, config(&a.lib));
    let (mut ok, mut bad, mut steps) = (0, 0, 0u64);
    for f in &a.files {
        let bytes = std::fs::read(f).unwrap_or_default();
        let image = match jarvis_core::elf::parse(&bytes) {
            Some(i) => i,
            None => {
                println!("{f}: cannot read an ELF32 image");
                bad += 1;
                continue;
            }
        };
        let mut bus = TestBus::new(RAM);
        for (pa, data) in &image.segments {
            bus.ram.write(*pa, data).expect("segment outside RAM");
        }
        p.cpu = Cpu::new(bus, config(&a.lib), image.entry);
        // Match the timer comparator that both sides reset to.
        p.push();
        // Programs without the riscv-tests exit word just have to agree.
        let tohost = image.tohost.map(|a| (a - RAM_BASE) as usize);
        let mut result = "timed out".to_string();
        for n in 0..400_000 {
            let insn = p.peek();
            let pc = p.cpu.pcc.addr;
            let out = p.step();
            steps += 1;
            match out {
                Outcome::Agree => {}
                Outcome::Known(k) => result = format!("stopped at step {n}: {k}"),
                Outcome::SailThrew => result = format!("Sail error at step {n}"),
                Outcome::Differ(d) => {
                    result = format!("MISMATCH at step {n}, pc {pc:#x}, insn {insn:x?}\n{d}")
                }
            }
            if result != "timed out" {
                break;
            }
            let v = match tohost {
                Some(o) => p.cpu.bus.ram.load(o, 4),
                None => (n == 299_999) as u32,
            };
            if v != 0 {
                result = match p.memory_diff() {
                    Some(d) => format!("memory differs\n{d}"),
                    None if v == 1 => "pass".into(),
                    None => format!("agrees with Sail, but the test reports failure {}", v >> 1),
                };
                break;
            }
        }
        if result == "pass" {
            ok += 1;
        } else {
            bad += 1;
            println!("{f}: {result}");
        }
    }
    println!("{ok} of {} programs passed in lockstep, {steps} steps", ok + bad);
    bad == 0
}

/// Compare the two reset states. The pc and `mtimecmp` are the platform's
/// choice, so they are set aside.
fn reset(a: &Args) -> bool {
    let mut p = Pair::new(&a.lib, gen::RAM_SIZE, config(&a.lib));
    p.cpu.pcc.addr = 0;
    p.cpu.bus.clint.mtimecmp = 0;
    match p.state_diff() {
        None => println!("reset states agree"),
        Some(d) => {
            println!("reset states differ:\n{d}");
            return false;
        }
    }
    true
}

fn main() {
    let a = args();
    let ok = match a.mode.as_str() {
        "random" => random(&a),
        "bursts" => bursts(&a),
        "elf" => elfs(&a),
        "reset" => reset(&a),
        "linux" => linux::run(&a),
        m => panic!("unknown mode {m}"),
    };
    std::process::exit(!ok as i32);
}
