//! Boots Linux and says where it goes wrong: traps other than system calls and
//! demand paging, with the capability registers and the last jumps, symbolised.
//!
//!   cargo run --release -p jarvis-run --example trace -- DIR SYSTEM_MAP STEPS [OPTION...]
//!     --skip N     say nothing about the first N reports
//!     --stop N     stop after N reports (default 1)
//!     --all        report every trap into S-mode, one line each
//!     --at SYMBOL  report arrivals at a kernel function too
//!     --append S   more kernel command line
use jarvis_core::boot::{self, Linux};
use jarvis_core::cap::Cap;
use jarvis_core::cpu::{Config, Cpu, Priv};
use jarvis_core::bus::Board;
use std::io::Write;

const NAMES: [&str; 32] = [
    "zero", "ra", "sp", "gp", "tp", "t0", "t1", "t2", "s0", "s1", "a0", "a1", "a2", "a3", "a4",
    "a5", "a6", "a7", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11", "t3", "t4",
    "t5", "t6",
];

struct Syms(Vec<(u32, String)>);
impl Syms {
    fn at(&self, pc: u32) -> String {
        // Before paging is on, the kernel runs at its physical address.
        let v = if (0x8040_0000..0x8800_0000).contains(&pc) { pc - 0x8040_0000 + 0xc000_0000 } else { pc };
        match self.0.partition_point(|s| s.0 <= v).checked_sub(1) {
            Some(i) if v - self.0[i].0 < 0x10000 => format!("{}+{:#x}", self.0[i].1, v - self.0[i].0),
            _ => format!("{pc:#x}"),
        }
    }
}

fn cap(cpu: &Cpu<Board>, c: Cap) -> String {
    if c.meta == 0 && !c.tag {
        return format!("{:08x}", c.addr);
    }
    let (b, t) = cpu.fmt.bounds(c).unwrap_or((0, 0));
    format!(
        "{:08x} {} [{:08x},{:09x}) p={:05x}{}",
        c.addr, if c.tag { 'v' } else { '-' }, b, t, cpu.fmt.ypermr(c.meta) & 0x700ff,
        if c.sealed() { " sealed" } else { "" }
    )
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("DIR");
    let map = std::fs::read_to_string(args.next().expect("SYSTEM_MAP")).expect("System.map");
    let steps: u64 = args.next().expect("STEPS").parse().unwrap();
    let (mut skip, mut stop, mut all, mut at, mut append) = (0u32, 1u32, false, None, String::new());
    while let Some(a) = args.next() {
        match a.as_str() {
            "--skip" => skip = args.next().unwrap().parse().unwrap(),
            "--stop" => stop = args.next().unwrap().parse().unwrap(),
            "--all" => all = true,
            "--at" => at = args.next(),
            "--append" => append = args.next().unwrap(),
            _ => panic!("{a}?"),
        }
    }
    let mut syms: Vec<(u32, String)> = map
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let (a, _, n) = (w.next()?, w.next()?, w.next()?);
            (!n.starts_with("size$") && !n.starts_with(".L")).then_some(())?;
            Some((u32::from_str_radix(a, 16).ok()?, n.to_string()))
        })
        .collect();
    syms.sort();
    let at = at.map(|n| syms.iter().find(|s| s.1 == n).expect("symbol").0);
    let syms = Syms(syms);
    let read = |f: &str| std::fs::read(format!("{dir}/{f}")).expect(f);
    let bootargs = format!("console=ttyS0 earlycon=sbi {append}");
    let mut cpu = boot::linux(
        128 << 20,
        Config::default(),
        &Linux { firmware: &read("fw_dynamic.bin"), kernel: &read("Image"), initrd: &read("rootfs.cpio"), bootargs: &bootargs, js: false, console: None, disks: &[] },
    )
    .unwrap();

    let mut jumps = [(0u32, 0u32, 0u64); 48];
    let (mut nj, mut done, mut seen) = (0usize, 0u64, 0u32);
    while done < steps && cpu.bus.exit.is_none() {
        let (pc, was) = (cpu.pcc, cpu.prv);
        step(&mut cpu, done);
        done += 1;
        if !cpu.bus.uart.tx.is_empty() {
            let out: Vec<u8> = cpu.bus.uart.tx.drain(..).collect();
            std::io::stdout().write_all(&out).unwrap();
        }
        let now = cpu.pcc.addr;
        if now.wrapping_sub(pc.addr) > 4 {
            jumps[nj % 48] = (pc.addr, now, done);
            nj += 1;
        }
        let trapped = cpu.prv == Priv::S && now == (cpu.csr.stvec.addr & !3) && cpu.csr.sepc.addr == pc.addr
            && cpu.csr.scause >> 31 == 0 && now.wrapping_sub(pc.addr) > 4;
        let wild = was == Priv::M && cpu.prv == Priv::M && now == cpu.csr.mtvec.addr && cpu.csr.mepc.addr == pc.addr
            && cpu.csr.mcause >> 31 == 0 && now != pc.addr && done > 5_400_000;
        if wild {
            println!("M trap cause {} tval {:#x} at {:#x}; mscratch {}", cpu.csr.mcause, cpu.csr.mtval, pc.addr, cap(&cpu, cpu.csr.mscratch));
        }
        let hit = at == Some(now) && was == Priv::S;
        if !trapped && !hit && !wild {
            continue;
        }
        let cause = cpu.csr.scause;
        let usual = cause == 8 || (was == Priv::U && matches!(cause, 12 | 13 | 15));
        if all && trapped {
            println!("{done}: {was:?} cause {cause} tval {:#x} at {}", cpu.csr.stval, syms.at(pc.addr));
            continue;
        }
        let user = matches!(cause, 13 | 15) && cpu.csr.stval < 0x9c80_0000;
        let user = user || (cause >= 32 && syms.at(pc.addr).starts_with("__cheri_usercopy"));
        // The kernel turns paging on by faulting into its own trap vector.
        let paging_on = cause == 12 && was == Priv::S && pc.addr >> 28 == 8;
        if (usual || user || paging_on) && !hit {
            continue;
        }
        seen += 1;
        if seen <= skip {
            continue;
        }
        println!("\n--- step {done}, {was:?}: {} cause {cause} tval {:#x} at {}", if hit { "reached" } else { "trap" }, cpu.csr.stval, syms.at(pc.addr));
        println!("pcc  {}\nddc  {}", cap(&cpu, pc), cap(&cpu, cpu.csr.ddc));
        for i in 1..32 {
            println!("{:4} {}  {}", NAMES[i], cap(&cpu, cpu.x[i]), if cpu.x[i].addr > 0x8000_0000 { syms.at(cpu.x[i].addr) } else { String::new() });
        }
        for r in [10, 11, 12] {
            for i in 0..if hit { 6 } else { 0 } {
                let va = (cpu.x[r].addr & !7).wrapping_add(8 * i);
                if let Some(off) = walk(&cpu, va).and_then(|pa| cpu.bus.ram.offset(pa, 8)) {
                    let (bits, tag) = cpu.bus.ram.load_cap(off);
                    println!("  {} {va:08x}: {:016x} {}", NAMES[r], bits, cap(&cpu, Cap::from_bits(bits, tag)));
                }
            }
        }
        for k in nj.saturating_sub(48)..nj {
            let (a, b, d) = jumps[k % 48];
            println!("  {d}: {} -> {}", syms.at(a), syms.at(b));
        }
        if seen >= skip + stop {
            break;
        }
    }
    if seen < skip + stop {
        println!("\npcc  {}", cap(&cpu, cpu.pcc));
        for i in 1..32 {
            println!("{:4} {}  {}", NAMES[i], cap(&cpu, cpu.x[i]), if cpu.x[i].addr > 0x8000_0000 { syms.at(cpu.x[i].addr) } else { String::new() });
        }
        for k in nj.saturating_sub(48)..nj {
            let (a, b, d) = jumps[k % 48];
            println!("  {d}: {} -> {}", syms.at(a), syms.at(b));
        }
        println!("mcause {:#x} mepc {} mtval {:#x}", cpu.csr.mcause, syms.at(cpu.csr.mepc.addr), cpu.csr.mtval);
    }
    println!("\nstopped after {done} steps at {}, {:?}", syms.at(cpu.pcc.addr), cpu.prv);
}

/// One step on the clock of `run_counted`, near enough.
fn step(cpu: &mut Cpu<Board>, done: u64) {
    let ran = cpu.run(1);
    if done % 800 == 0 || cpu.wfi {
        cpu.bus.clint.mtime += 100;
        if cpu.wfi && ran == 1 {
            if let Some(t) = cpu.next_timer() {
                cpu.bus.clint.mtime = cpu.bus.clint.mtime.max(t);
            }
        }
        cpu.update_irqs();
    }
}

/// Where the page tables put `va`.
fn walk(cpu: &Cpu<Board>, va: u32) -> Option<u32> {
    let pte = |pa: u32| cpu.bus.ram.offset(pa, 4).map(|o| cpu.bus.ram.load(o, 4));
    let top = pte((cpu.csr.satp << 12) + (va >> 22) * 4)?;
    if top & 0xf == 1 {
        let leaf = pte((top >> 10 << 12) + (va >> 12 & 0x3ff) * 4)?;
        (leaf & 1 != 0).then_some((leaf >> 10 << 12) + (va & 0xfff))
    } else {
        (top & 1 != 0).then_some((top >> 10 << 12) + (va & 0x3f_ffff))
    }
}
