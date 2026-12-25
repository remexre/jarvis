//! Runs programs on the core, natively:
//!
//!   jarvis-run [--ram MIB] [--max-steps N] [--purecap] FILE...
//!   jarvis-run linux [--ram MIB] [--max-steps N] [--counted] [--type FILE]
//!                    [--append ARGS] [--dir DIR] [--mount DIR[:/PATH][:ro]]...
//!   jarvis-run 9p DIR[:ro]
//!
//! The first form runs ELF images. A program ends by writing the power-off
//! port, or the riscv-tests `tohost` word, and the exit status is nonzero
//! unless every program reports success. `--purecap` runs a hart without
//! Zyhybrid, which only has capability mode.
//!
//! The second is in linux.rs. The third serves a directory over 9P on its standard
//! input and output, for web/serve.mjs.

mod linux;

use jarvis_core::bus::{RAM_BASE, TIMEBASE_HZ};
use jarvis_core::{elf, Board, CapExt, Config, Cpu};
use std::io::Write;
use std::time::{Duration, Instant};

/// Instructions between looks at the host clock and `tohost`.
const SLICE: u32 = 20_000;

/// The host clock in `mtime` ticks.
fn ticks(t: Duration) -> u64 {
    t.as_nanos() as u64 / (1_000_000_000 / TIMEBASE_HZ as u64)
}

/// Pass on what the guest printed, and return it.
fn flush_console(cpu: &mut Cpu<Board>) -> Vec<u8> {
    let out = std::mem::take(&mut cpu.bus.uart.tx);
    if !out.is_empty() {
        let mut o = std::io::stdout();
        let _ = o.write_all(&out).and_then(|()| o.flush());
    }
    out
}

fn run(file: &str, ram: u32, max: u64, cfg: Config) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let image = elf::parse(&bytes).ok_or("not an ELF32 image")?;
    let mut board = Board::new(ram);
    for (pa, data) in &image.segments {
        board.ram.write(*pa, data).ok_or("a segment lies outside RAM")?;
    }
    let tohost = image.tohost.and_then(|a| board.ram.offset(a, 4));
    let mut cpu = Cpu::new(board, cfg, image.entry);
    let start = Instant::now();
    let mut steps = 0u64;
    while steps < max {
        steps += cpu.run(SLICE) as u64;
        cpu.bus.clint.mtime = ticks(start.elapsed());
        cpu.update_irqs();
        flush_console(&mut cpu);
        let code = match (cpu.bus.exit, tohost.map(|o| cpu.bus.ram.load(o, 4))) {
            (Some(c), _) => Some(c),
            (_, Some(v)) if v != 0 => Some(v >> 1),
            _ => None,
        };
        if let Some(c) = code {
            let secs = start.elapsed().as_secs_f64();
            let rate = format!("{steps} steps, {:.0} million/s", steps as f64 / secs / 1e6);
            return if c == 0 { Ok(rate) } else { Err(format!("exit code {c}")) };
        }
    }
    Err(format!("still running after {steps} steps, pc {:#x} (RAM at {RAM_BASE:#x})", cpu.pcc.addr))
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("linux") {
        std::process::exit(linux::main(std::env::args().skip(2)));
    }
    if std::env::args().nth(1).as_deref() == Some("9p") {
        let spec = std::env::args().nth(2).expect("DIR[:ro]");
        let m = jarvis_9p::Mount::parse(&spec);
        let served = jarvis_9p::Server::new(&m.dir, m.read_only)
            .and_then(|mut s| jarvis_9p::serve(&mut s, &mut std::io::stdin().lock(), &mut std::io::stdout().lock()));
        if let Err(e) = served {
            eprintln!("{}: {e}", m.dir.display());
            std::process::exit(1);
        }
        return;
    }
    let (mut ram, mut max, mut files) = (16, 200_000_000, vec![]);
    let mut cfg = Config::default();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--ram" => ram = it.next().and_then(|v| v.parse().ok()).expect("--ram MIB"),
            "--max-steps" => max = it.next().and_then(|v| v.parse().ok()).expect("--max-steps N"),
            "--purecap" => cfg.ext = CapExt { hybrid: false, ..cfg.ext },
            _ => files.push(a),
        }
    }
    let mut failed = 0;
    for f in &files {
        match run(f, ram << 20, max, cfg) {
            Ok(r) => println!("ok   {f} ({r})"),
            Err(e) => {
                failed += 1;
                println!("FAIL {f}: {e}");
            }
        }
    }
    println!("{} passed, {failed} failed", files.len() - failed);
    std::process::exit((failed > 0) as i32);
}
