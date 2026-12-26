//! Boots target/linux, or the directory after SCRIPT, in lockstep with Sail, comparing the whole architectural
//! state after every instruction and all of RAM at the end.
//!
//! Sail gets no devices. An instruction that touches one runs only on the
//! core, and Sail then takes over the core's registers. So this checks the
//! hart (paging, traps, interrupts, integer code), and not the devices.
//!
//! SCRIPT has lines to type, one at each shell prompt. `--skip N` runs N steps
//! on the core alone first, so that several processes can share out a long run:
//! a step is the same step in each.

use crate::state;
use crate::state::state_diff;
use crate::{config, known, memory_diff, push_memory, Args, Oracle};
use jarvis_core::boot::{self, Linux};
use jarvis_core::{Config, Priv};
use std::collections::BTreeMap;
use std::io::Write;
use std::time::Instant;

/// Enough for the self-test, and little more, since all of it is copied and compared.
const RAM: u32 = 64 << 20;

pub fn run(a: &Args) -> bool {
    let dir = a.files.get(1).map_or("target/linux", |d| d);
    let read = |f: &str| std::fs::read(format!("{dir}/{f}")).expect("scripts/build-linux.sh or build-cheri.sh");
    let (firmware, kernel, initrd) = (read("fw_dynamic.bin"), read("Image"), read("rootfs.cpio"));
    let bootargs = "console=ttyS0 earlycon=sbi panic=-1";
    let image = Linux { firmware: &firmware, kernel: &kernel, initrd: &initrd, bootargs, ..Default::default() };
    // With the TLB, unlike the other modes: the kernel fences as it should.
    let cfg = Config { tlb: true, ..config(&a.lib) };
    let mut cpu = boot::linux(RAM, cfg, &image).expect("RAM fits the images");
    let mut sail = Oracle::load(&a.lib, RAM).expect("scripts/build-sail.sh");
    let names = state::names(&mut cpu);
    let (mut ours, mut theirs) = (vec![], vec![0; names.len()]);
    let mut script: Vec<String> = a.files.first().map_or(vec![], |f| {
        std::fs::read_to_string(f).expect("SCRIPT").lines().rev().map(String::from).collect()
    });

    let max = if a.steps == 0 { u64::MAX } else { a.skip + a.steps };
    let mut n = 0u64;
    let (mut compared, mut devices, mut skipped) = (0u64, 0u64, 0u64);
    let mut by_priv = [0u64; 4];
    let mut traps: BTreeMap<String, u64> = BTreeMap::new();
    let mut tail = vec![];
    let start = Instant::now();
    let mut failed = None;
    while n < max && cpu.bus.exit.is_none() {
        if n == a.skip {
            push_memory(&mut sail, &cpu.bus.ram);
            state::get(&mut cpu, &mut ours);
            sail.set(&ours);
        }
        let lockstep = n >= a.skip;
        n += 1;
        let accesses = cpu.bus.device_accesses;
        let (pc, prv, instret) = (cpu.pcc.addr, cpu.prv, cpu.csr.minstret);
        cpu.step();
        cpu.bus.clint.mtime += 1;
        let idle = std::mem::take(&mut cpu.wfi) && cpu.mip() & cpu.csr.mie == 0;
        cpu.update_irqs();
        if lockstep && cpu.csr.minstret == instret {
            let c = if cpu.prv == Priv::M { cpu.csr.mcause } else { cpu.csr.scause };
            let kind = if c >> 31 != 0 { "interrupt" } else { "cause" };
            *traps.entry(format!("{kind} {} from {prv:?} to {:?}", c & 0xff, cpu.prv)).or_default() += 1;
        }
        let mut resync = cpu.bus.device_accesses != accesses;
        if resync {
            devices += lockstep as u64;
        } else if lockstep {
            let threw = !sail.step();
            state::get(&mut cpu, &mut ours);
            sail.get(&mut theirs);
            compared += 1;
            by_priv[prv as usize] += 1;
            if threw || ours != theirs {
                let read = |b: &jarvis_core::Board, pa| b.ram.offset(pa, 2).map(|o| b.ram.load(o, 2));
                // Only good for firmware, which runs at physical addresses.
                let lo = read(&cpu.bus, pc).unwrap_or(0);
                let insn = read(&cpu.bus, pc.wrapping_add(2)).unwrap_or(0) << 16 | lo;
                if prv == Priv::M && known(insn).is_some() {
                    skipped += 1;
                    resync = true;
                } else {
                    let d = state_diff(&ours, &theirs, &names).unwrap_or("    Sail error\n".into());
                    failed = Some(format!("pc {pc:#x} from {prv:?}, insn {insn:#010x} if physical\n{d}"));
                    break;
                }
            }
        }
        // Idle: move both clocks to the next timer.
        if idle {
            if !tail.is_empty() && tail.ends_with(b"# ") {
                if let Some(line) = script.pop() {
                    cpu.bus.type_in(format!("{line}\r").as_bytes());
                    tail.clear();
                } else {
                    break;
                }
            } else if let Some(t) = cpu.next_timer() {
                cpu.bus.clint.mtime = t.max(cpu.bus.clint.mtime);
            }
            cpu.update_irqs();
            resync = true;
        }
        if resync {
            if lockstep {
                state::get(&mut cpu, &mut ours);
                sail.set(&ours);
            }
            if !cpu.bus.uart.tx.is_empty() {
                let out = std::mem::take(&mut cpu.bus.uart.tx);
                let _ = std::io::stdout().write_all(&out);
                tail.extend(out);
                // Drop the shell's cursor query.
                if tail.ends_with(b"\x1b[6n") {
                    tail.truncate(tail.len() - 4);
                }
                tail.drain(..tail.len().saturating_sub(16));
            }
        }
    }
    println!(
        "\nup to step {n}: {compared} steps compared in {:.0}s ({} in M, {} in S, {} in U), {devices} device accesses \
         not compared, {skipped} known differences",
        start.elapsed().as_secs_f64(),
        by_priv[3],
        by_priv[1],
        by_priv[0],
    );
    for (t, n) in traps {
        println!("  {n:>8} {t}");
    }
    if compared == 0 {
        println!("nothing compared: the run ended first");
        return false;
    }
    let failed = failed.or_else(|| memory_diff(&mut sail, &cpu.bus.ram));
    match &failed {
        Some(d) => println!("MISMATCH: {d}"),
        None => println!("registers, CSRs, RAM and tags all agree"),
    }
    failed.is_none()
}
