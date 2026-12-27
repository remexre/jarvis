//! `jarvis-run linux`: boots target/linux (scripts/build-linux.sh) with the
//! terminal as its console. Ctrl-] stops the machine.
//!
//!   --counted      clock the guest by steps, not by the host. Runs with the
//!                  same input then match exactly, natively and in wasm.
//!   --type FILE    type the lines of FILE, one at each shell prompt, in place
//!                  of the terminal
//!   --profile FILE
//!                  write what ran most while each line of --type did to FILE, for the
//!                  wasm hart to compile early (docs/speed.md)
//!   --append ARGS  more kernel arguments
//!   --dir DIR      where the images are (target/linux)
//!   --disk FILE    a disk image, to go with those in DIR/disks
//!   --no-disks     without those in DIR/disks
//!   --mount DIR[:/PATH][:ro]
//!                  a directory of this machine, for the guest to read and write, or
//!                  only to read. It is at PATH in the guest, or /mnt. Repeat it for
//!                  more. See docs/host-files.md.

use crate::{flush_console, ticks, SLICE};
use jarvis_9p::{Mount, Server};
use jarvis_core::boot::{self, Linux};
use jarvis_core::disk::SECTOR;
use jarvis_core::jit::Host;
use jarvis_core::{Board, Config, Cpu};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{IsTerminal, Read, Seek};
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Kernel arguments. web/run-linux.mjs has the same.
const BOOTARGS: &str = "console=ttyS0 earlycon=sbi panic=-1";
/// Steps between looks at the prompt. web/run-linux.mjs has the same.
const COUNTED_SLICE: u32 = 80_000;
const CTRL_RBRACKET: u8 = 0x1d;

/// How much of the steps of a line a profile accounts for, and how much is in what it takes for
/// hot.
const SHARE: f64 = 0.97;
const HOT: f64 = 0.7;

/// A host that has the hart note what it runs.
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

/// Lines to type, each once the output ends in a shell prompt.
struct Script {
    lines: VecDeque<String>,
    tail: Vec<u8>,
}
impl Script {
    /// Returns whether there was a prompt.
    fn see(&mut self, out: &[u8], cpu: &mut Cpu<Board>) -> bool {
        self.tail.extend(out);
        self.tail.drain(..self.tail.len().saturating_sub(16));
        let prompt = boot::at_prompt(&self.tail);
        if prompt {
            if let Some(l) = self.lines.pop_front() {
                self.tail.clear();
                cpu.bus.type_in(format!("{l}\r").as_bytes());
                cpu.update_irqs();
            }
        }
        prompt
    }
}

/// Puts the terminal in raw mode until dropped.
struct RawTerminal(String);
impl RawTerminal {
    fn new() -> Option<Self> {
        let stty = |args: &[&str]| {
            let out = Command::new("stty").args(args).stdin(Stdio::inherit()).output().ok()?;
            out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        };
        if !std::io::stdin().is_terminal() {
            return None;
        }
        let saved = stty(&["-g"])?;
        stty(&["raw", "-echo"])?;
        Some(RawTerminal(saved))
    }
}
impl Drop for RawTerminal {
    fn drop(&mut self) {
        let _ = Command::new("stty").arg(&self.0).status();
    }
}

fn stdin_thread() -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = [0; 256];
        while let Ok(n @ 1..) = std::io::stdin().read(&mut buf) {
            if tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    rx
}

pub fn main(mut args: impl Iterator<Item = String>) -> i32 {
    let (mut ram, mut max, mut counted, mut script) = (256, u64::MAX, false, None);
    let mut profile = None;
    let (mut append, mut dir) = (String::new(), "target/linux".to_string());
    let (mut disks, mut own_disks) = (vec![], true);
    let mut mounts: Vec<Mount> = vec![];
    while let Some(a) = args.next() {
        let mut val = || args.next().unwrap_or_else(|| panic!("{a} needs a value"));
        match a.as_str() {
            "--ram" => ram = val().parse().expect("--ram MIB"),
            "--max-steps" => max = val().parse().expect("--max-steps N"),
            "--counted" => counted = true,
            "--type" => script = Some(val()),
            "--profile" => profile = Some(val()),
            "--append" => append = val(),
            "--dir" => dir = val(),
            "--disk" => disks.push(PathBuf::from(val())),
            "--no-disks" => own_disks = false,
            "--mount" => {
                let m = Mount::parse(&val());
                if mounts.iter().any(|n| n.path() == m.path()) {
                    eprintln!("--mount: two directories on {}. Say where: DIR:/PATH", m.path());
                    std::process::exit(2);
                }
                mounts.push(m);
            }
            _ => panic!("unknown option {a}"),
        }
    }
    let read = |f: &str| {
        let path = format!("{dir}/{f}");
        std::fs::read(&path).unwrap_or_else(|e| {
            eprintln!("{path}: {e}\nrun scripts/build-linux.sh or scripts/build-cheri.sh first");
            std::process::exit(2);
        })
    };
    let mut script = script.map(|f| Script {
        lines: std::fs::read_to_string(&f).expect("--type FILE").lines().map(String::from).collect(),
        tail: vec![],
    });
    // For linux/init, unless every run should be the same.
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let now = if counted { String::new() } else { format!(" now={now:.3}") };
    let bootargs = format!("{BOOTARGS}{now} {append}");
    let (firmware, kernel, initrd) = (read("fw_dynamic.bin"), read("Image"), read("rootfs.cpio"));
    if own_disks {
        let own = std::fs::read_dir(format!("{dir}/disks")).into_iter().flatten().flatten();
        disks.extend(own.map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "img")));
    }
    let mut disks: Vec<(String, File)> = disks.iter().map(|p| {
        let file = File::open(p).unwrap_or_else(|e| {
            eprintln!("{}: {e}", p.display());
            std::process::exit(2);
        });
        (p.file_stem().unwrap_or_default().to_string_lossy().into(), file)
    }).collect();
    disks.sort_by(|a, b| a.0.cmp(&b.0));
    let sizes: Vec<(&str, u32)> = disks.iter().map(|(name, f)| {
        (&name[..], f.metadata().map_or(0, |m| m.len() / SECTOR as u64) as u32)
    }).collect();
    let mut servers: Vec<Server> = mounts.iter().map(|m| {
        Server::new(&m.dir, m.read_only).unwrap_or_else(|e| {
            eprintln!("{}: {e}", m.dir.display());
            std::process::exit(2);
        })
    }).collect();
    let tags: Vec<&str> = mounts.iter().map(|m| &m.tag[..]).collect();
    let mut seed = [0; 32];
    if !counted {
        if let Err(e) = File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut seed)) {
            eprintln!("/dev/urandom: {e}");
            std::process::exit(2);
        }
    }
    let image = Linux {
        firmware: &firmware,
        kernel: &kernel,
        initrd: &initrd,
        bootargs: bootargs.trim(),
        js: false,
        seed,
        disks: &sizes,
        console: None,
        mounts: &tags,
    };
    let mut cpu = boot::linux(ram << 20, Config::default(), &image).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });

    if profile.is_some() {
        cpu.record();
    }

    let input = if script.is_none() { Some(stdin_thread()) } else { None };
    let raw = if input.is_some() { RawTerminal::new() } else { None };
    let start = Instant::now();
    let mut steps = 0u64;
    let mut busy = Duration::ZERO;
    let why = loop {
        let t = Instant::now();
        let mut served = false;
        let slice = if counted { COUNTED_SLICE } else { SLICE };
        let ran = match (counted, profile.is_some()) {
            (true, true) => cpu.run_counted_on::<Recording>(slice),
            (true, false) => cpu.run_counted(slice),
            (false, true) => cpu.run_on::<Recording>(slice),
            (false, false) => cpu.run(slice),
        };
        steps += ran as u64;
        busy += t.elapsed();
        while let Some((n, r)) = cpu.bus.disk_request() {
            let mut data = vec![0; r.len as usize];
            if let Err(e) = disks[n].1.read_exact_at(&mut data, r.offset) {
                eprintln!("{}: {e}\r", disks[n].0);
                data.clear();
            }
            cpu.bus.disk_complete(n, r.id, &data);
            cpu.update_irqs();
            served = true;
        }
        while let Some((n, r)) = cpu.bus.p9_request() {
            let answer = servers[n].handle(&r.message);
            cpu.bus.p9_complete(n, r.id, &answer);
            cpu.update_irqs();
            served = true;
        }
        let out = flush_console(&mut cpu);
        if let Some(c) = cpu.bus.exit {
            if profile.is_some() {
                cpu.record().keep(SHARE, HOT);
            }
            break if c == 0 { "powered off".into() } else { format!("stopped with code {c}") };
        }
        if steps >= max {
            break format!("still running at pc {:#x}", cpu.pcc.addr);
        }
        if let Some(s) = &mut script {
            if s.see(&out, &mut cpu) && profile.is_some() {
                cpu.record().keep(SHARE, HOT);
            }
        }
        if !counted {
            cpu.bus.clint.mtime = ticks(start.elapsed());
            cpu.update_irqs();
        }
        // Idle: sleep until the next timer or a key.
        let wait = if ran == slice || served {
            Duration::ZERO
        } else if counted {
            Duration::from_millis(if input.is_some() { 100 } else { 0 })
        } else {
            let due = cpu.next_timer().map_or(u64::MAX, |t| t.saturating_sub(cpu.bus.clint.mtime));
            Duration::from_micros((due / 10).min(100_000))
        };
        let keys = match &input {
            Some(rx) if wait.is_zero() => rx.try_recv().ok(),
            Some(rx) => match rx.recv_timeout(wait) {
                Ok(k) => Some(k),
                // Standard input is closed, but the guest can go on.
                Err(RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(wait);
                    None
                }
                Err(RecvTimeoutError::Timeout) => None,
            },
            None => {
                std::thread::sleep(wait);
                None
            }
        };
        if let Some(k) = keys {
            if raw.is_some() && k.contains(&CTRL_RBRACKET) {
                break "stopped from the keyboard".into();
            }
            cpu.bus.type_in(&k);
            cpu.update_irqs();
        }
    };
    drop(raw);
    if let Some(p) = profile {
        let mut found = cpu.record().profile();
        for (name, file) in &mut disks {
            let mut bytes = vec![];
            if let Err(e) = file.rewind().and_then(|_| file.read_to_end(&mut bytes)) {
                eprintln!("{name}: {e}");
                return 1;
            }
            found.look_at(name, &bytes);
        }
        if let Err(e) = std::fs::write(&p, found.write()) {
            eprintln!("{p}: {e}");
            return 1;
        }
    }
    println!(
        "\njarvis: {why} after {steps} steps in {:.2}s, {:.0} million/s while running; RAM hash {:016x}",
        start.elapsed().as_secs_f64(),
        steps as f64 / busy.as_secs_f64() / 1e6,
        boot::ram_hash(&cpu),
    );
    (cpu.bus.exit != Some(0)) as i32
}
