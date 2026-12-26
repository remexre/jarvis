//! Runs commands in the guest and says where the instructions went: how many each
//! command took, and in which functions, by looking at the pc every so often.
//!
//!   cargo run --release -p jarvis-run --example profile -- DIR SCRIPT [OPTION...]
//!     SCRIPT       types its lines, one at each shell prompt, as `--type` does. The
//!                  first is for warming up, and counts for nothing
//!     --elf FILE   a program with its symbols, to name functions of. Repeat it
//!     --map FILE   the kernel's System.map
//!     --top N      this many functions (default 40)
//!     --disk FILE  a disk, to go with those in DIR/disks
//!     --ram MIB    (default 256)
//!     --quiet      without what the guest prints
//!
//! The guest runs by a clock that counts instructions, so two runs are the same.
use jarvis_core::boot::{self, Linux};
use jarvis_core::cpu::{Config, Cpu, Priv};
use jarvis_core::disk::SECTOR;
use jarvis_core::Board;
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

/// Instructions between two looks. A prime, so as not to keep step with a loop.
const EVERY: u32 = 499;

/// The functions of a program, and its bytes, to recognize it by.
struct Program {
    name: String,
    file: Vec<u8>,
    /// Address, size, and place in the file.
    segments: Vec<(u32, u32, usize)>,
    syms: Vec<(u32, String)>,
}
impl Program {
    fn read(path: &str) -> Self {
        let file = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let half = |o: usize| u16::from_le_bytes(file[o..o + 2].try_into().unwrap()) as usize;
        let word = |o: usize| u32::from_le_bytes(file[o..o + 4].try_into().unwrap());
        assert_eq!(&file[..5], b"\x7fELF\x01", "{path}: not a 32-bit ELF file");
        let (ph, sh) = (word(28) as usize, word(32) as usize);
        let segments = (0..half(44)).map(|i| ph + i * half(42)).filter(|&p| word(p) == 1)
            .map(|p| (word(p + 8), word(p + 16), word(p + 4) as usize)).collect();
        let mut syms = vec![];
        for s in (0..half(48)).map(|i| sh + i * half(46)).filter(|&s| word(s + 4) == 2) {
            let names = word(sh + word(s + 24) as usize * half(46) + 16) as usize;
            for y in (word(s + 16)..word(s + 16) + word(s + 20)).step_by(16).map(|y| y as usize) {
                if file[y + 12] & 15 == 2 {
                    let name = &file[names + word(y) as usize..];
                    let name = &name[..name.iter().position(|&c| c == 0).unwrap()];
                    syms.push((word(y + 4), String::from_utf8_lossy(name).into_owned()));
                }
            }
        }
        syms.sort();
        syms.dedup_by_key(|s| s.0);
        let name = path.rsplit('/').next().unwrap().to_string();
        Program { name, file, segments, syms }
    }
    /// Whether these bytes are at `va`.
    fn has(&self, va: u32, bytes: &[u8]) -> bool {
        self.segments.iter().any(|&(at, len, offset)| {
            va >= at && va - at < len && self.file[offset + (va - at) as usize..].starts_with(bytes)
        })
    }
}

fn symbol(syms: &[(u32, String)], pc: u32) -> &str {
    syms.partition_point(|s| s.0 <= pc).checked_sub(1).map_or("?", |i| &syms[i].1)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("DIR");
    let script = std::fs::read_to_string(args.next().expect("SCRIPT")).expect("SCRIPT");
    let mut lines = script.lines();
    let (mut programs, mut kernel, mut top, mut disks, mut ram, mut quiet) = (vec![], vec![], 40, vec![], 256, false);
    while let Some(a) = args.next() {
        let mut val = || args.next().unwrap_or_else(|| panic!("{a} needs a value"));
        match a.as_str() {
            "--elf" => programs.push(Program::read(&val())),
            "--map" => {
                kernel = std::fs::read_to_string(val()).expect("--map").lines().filter_map(|l| {
                    let mut w = l.split_whitespace();
                    let (at, _, name) = (w.next()?, w.next()?, w.next()?);
                    (!name.starts_with(".L")).then_some(())?;
                    Some((u32::from_str_radix(at, 16).ok()?, name.to_string()))
                }).collect();
                kernel.sort();
            }
            "--top" => top = val().parse().expect("--top N"),
            "--disk" => disks.push(PathBuf::from(val())),
            "--ram" => ram = val().parse().expect("--ram MIB"),
            "--quiet" => quiet = true,
            _ => panic!("{a}?"),
        }
    }
    let own = std::fs::read_dir(format!("{dir}/disks")).into_iter().flatten().flatten();
    disks.extend(own.map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "img")));
    disks.sort_by_key(|p| p.file_stem().map(|s| s.to_owned()));
    let disks: Vec<(String, File)> = disks.iter().map(|p| {
        (p.file_stem().unwrap().to_string_lossy().into(), File::open(p).expect("a disk"))
    }).collect();
    let sizes: Vec<(&str, u32)> = disks.iter()
        .map(|(n, f)| (&n[..], (f.metadata().unwrap().len() / SECTOR as u64) as u32)).collect();
    let read = |f: &str| std::fs::read(format!("{dir}/{f}")).expect(f);
    let image = Linux {
        firmware: &read("fw_dynamic.bin"), kernel: &read("Image"), initrd: &read("rootfs.cpio"),
        bootargs: "console=ttyS0 earlycon=sbi panic=-1", disks: &sizes, ..Default::default()
    };
    let mut cpu = boot::linux(ram << 20, Config::default(), &image).unwrap();

    let (mut steps, mut tail) = (0u64, vec![]);
    let mut command: Option<(&str, u64, [u64; 3])> = None;
    let mut warm = false;
    let mut seen: HashMap<(String, String), u64> = HashMap::new();
    let mut total = 0u64;
    while cpu.bus.exit.is_none() {
        let ran = cpu.run(EVERY);
        steps += ran as u64;
        cpu.bus.clint.mtime += (EVERY / 8) as u64;
        while let Some((n, r)) = cpu.bus.disk_request() {
            let mut data = vec![0; r.len as usize];
            disks[n].1.read_exact_at(&mut data, r.offset).expect("a disk");
            cpu.bus.disk_complete(n, r.id, &data);
        }
        if ran < EVERY && cpu.wfi {
            if let Some(t) = cpu.next_timer() {
                cpu.bus.clint.mtime = cpu.bus.clint.mtime.max(t);
            }
        }
        cpu.update_irqs();
        if let Some((_, _, by)) = &mut command {
            by[match cpu.prv { Priv::U => 0, Priv::S => 1, Priv::M => 2 }] += ran as u64;
            if warm {
                total += ran as u64;
                let pc = cpu.pcc.addr;
                let at = if cpu.prv != Priv::U {
                    ("kernel".to_string(), symbol(&kernel, pc).to_string())
                } else {
                    // Short of the end of the page, which may be all that is there.
                    let len = (4096 - (pc & 4095)).min(16);
                    let bytes = walk(&cpu, pc).and_then(|pa| cpu.bus.ram.offset(pa, len))
                        .map_or(vec![], |o| cpu.bus.ram.bytes[o as usize..][..len as usize].to_vec());
                    match programs.iter().find(|p| !bytes.is_empty() && p.has(pc, &bytes)) {
                        Some(p) => (p.name.clone(), symbol(&p.syms, pc).to_string()),
                        None => ("others".into(), String::new()),
                    }
                };
                *seen.entry(at).or_default() += ran as u64;
            }
        }
        if cpu.bus.uart.tx.is_empty() {
            continue;
        }
        let out: Vec<u8> = cpu.bus.uart.tx.drain(..).collect();
        if !quiet {
            std::io::stdout().write_all(&out).unwrap();
        }
        tail.extend(out);
        tail.drain(..tail.len().saturating_sub(16));
        if [&b"# "[..], b"# \x1b[6n"].iter().any(|p| tail.ends_with(p)) {
            tail.clear();
            if let Some((l, from, by)) = command.take() {
                println!("\n[{:>13} instructions, {:>4.1}% user] {l}", steps - from,
                    100.0 * by[0] as f64 / by.iter().sum::<u64>() as f64);
                warm = true;
            }
            let Some(l) = lines.next() else { break };
            cpu.bus.type_in(format!("{l}\r").as_bytes());
            cpu.update_irqs();
            command = Some((l, steps, [0; 3]));
        }
    }
    let mut by_program: HashMap<&str, u64> = HashMap::new();
    for ((p, _), n) in &seen {
        *by_program.entry(p).or_default() += n;
    }
    let percent = |n: u64| 100.0 * n as f64 / total.max(1) as f64;
    let mut list: Vec<_> = by_program.into_iter().collect();
    list.sort_by_key(|x| std::cmp::Reverse(x.1));
    println!("\n{total} instructions after the first line");
    for (p, n) in list {
        println!("{:6.2}%  {p}", percent(n));
    }
    println!();
    let mut list: Vec<_> = seen.iter().collect();
    list.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    for ((p, f), n) in list.into_iter().take(top) {
        println!("{:6.2}%  {p:12} {f}", percent(*n));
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
