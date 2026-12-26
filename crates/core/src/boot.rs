//! Loading Linux: OpenSBI in M-mode, which starts the kernel in S-mode.

use crate::bus::{Board, Bus, DISKS, MOUNTS, RAM_BASE};
use crate::cap::Cap;
use crate::console::Console;
use crate::cpu::{Config, Cpu};
use crate::disk::Disk;
use crate::jit::{Host, Interpreter};
use crate::fdt;
use crate::p9::P9;

/// What to boot. `firmware` is OpenSBI's `fw_dynamic.bin`, `kernel` a RISC-V
/// `Image`, and `initrd` an optional cpio archive.
#[derive(Default)]
pub struct Linux<'a> {
    pub firmware: &'a [u8],
    pub kernel: &'a [u8],
    pub initrd: &'a [u8],
    pub bootargs: &'a str,
    /// Give the machine a JavaScript port, for a host that can run one.
    pub js: bool,
    /// Where the guest's random numbers start. It has no other source, and without this
    /// it would wait for one. The same seed makes the same run.
    pub seed: [u8; 32],
    /// Names and sizes, in sectors, of the disks to give the machine. The host answers
    /// for what is on them.
    pub disks: &'a [(&'a str, u32)],
    /// Give the machine a virtio console of this many columns and rows, which
    /// Linux calls hvc0. Without one, its console is the serial port, ttyS0.
    pub console: Option<(u16, u16)>,
    /// Tags of the file systems to give the machine. The host serves them.
    pub mounts: &'a [&'a str],
}

/// An rv32 kernel must be loaded at a multiple of 4 MiB.
const KERNEL: u32 = RAM_BASE + (4 << 20);
/// Room for the device tree, at the end of RAM.
const FDT_ROOM: u32 = 64 << 10;

/// A machine with `ram` bytes, ready to run from the firmware's first
/// instruction. The error says what did not fit.
pub fn linux(ram: u32, cfg: Config, l: &Linux) -> Result<Cpu<Board>, &'static str> {
    if l.kernel.get(0x38..0x3c) != Some(b"RSC\x05") {
        return Err("the kernel is not a RISC-V Image");
    }
    // The header gives the size with .bss, which the file leaves out.
    let kernel_size = u32::from_le_bytes(l.kernel[0x10..0x14].try_into().unwrap());
    let kernel_end = KERNEL as u64 + kernel_size.max(l.kernel.len() as u32) as u64;
    let fdt_at = (RAM_BASE as u64 + ram as u64).saturating_sub(FDT_ROOM as u64);
    let initrd_at = fdt_at.saturating_sub(l.initrd.len() as u64) & !0xfff;
    if initrd_at < kernel_end || l.firmware.len() as u32 > KERNEL - RAM_BASE {
        return Err("RAM is too small for the images");
    }
    let (fdt_at, initrd_at) = (fdt_at as u32, initrd_at as u32);
    let initrd = (!l.initrd.is_empty()).then_some((initrd_at, initrd_at + l.initrd.len() as u32));
    let console = l.console.is_some();
    let tree =
        fdt::board(ram, l.bootargs, &l.seed, initrd, l.js, console, l.disks.len(), l.mounts.len());
    // struct fw_dynamic_info: magic "OSBI", version 2, next address, next mode
    // (S), options, boot hart. It goes after the tree.
    let info: Vec<u8> =
        [0x4942_534f, 2, KERNEL, 1, 0, 0].iter().flat_map(|w: &u32| w.to_le_bytes()).collect();
    let info_at = fdt_at + FDT_ROOM - 64;
    if tree.len() as u32 > FDT_ROOM / 2 {
        return Err("the boot arguments are too long");
    }
    if l.disks.len() > DISKS {
        return Err("too many disks");
    }
    if l.mounts.len() > MOUNTS || l.mounts.iter().any(|tag| tag.len() > 1024) {
        return Err("too many mounts, or too long a path for one");
    }

    let mut cpu = Cpu::new(Board::new(ram), cfg, RAM_BASE);
    cpu.bus.js = l.js.then(Default::default);
    cpu.bus.disks = l.disks.iter().map(|&(name, sectors)| Disk::new(name, sectors)).collect();
    cpu.bus.console = l.console.map(|(cols, rows)| Console::new(cols, rows));
    cpu.bus.mounts = l.mounts.iter().map(|tag| P9::new(tag)).collect();
    for (at, data) in [
        (RAM_BASE, l.firmware),
        (KERNEL, l.kernel),
        (initrd_at, l.initrd),
        (fdt_at, &tree),
        (info_at, &info),
    ] {
        cpu.bus.ram.write(at, data).ok_or("RAM is too small for the images")?;
    }
    // a0 is the hart id, a1 the device tree, a2 the info above.
    cpu.x[11] = Cap::int(fdt_at);
    cpu.x[12] = Cap::int(info_at);
    Ok(cpu)
}

impl Cpu<Board> {
    /// [`Cpu::run`] with a clock that counts steps, as if the hart ran at 80
    /// million a second, and that skips ahead when there is nothing to do.
    /// Given the same calls and input, every host runs this the same way.
    ///
    /// Returns early when the machine powers off, when it is idle and has
    /// printed something or has no timer set, or when a device has something
    /// for the host.
    pub fn run_counted(&mut self, n: u32) -> u32 {
        self.run_counted_on::<Interpreter>(n)
    }
    /// The same with a host for compiled code: see [`Cpu::run_on`].
    pub fn run_counted_on<H: Host>(&mut self, n: u32) -> u32 {
        const SLICE: u32 = 800;
        let mut done = 0;
        while done < n && self.bus.exit.is_none() {
            let ran = self.run_on::<H>(SLICE);
            done += ran;
            self.bus.clint.mtime += (SLICE / 8) as u64;
            if self.bus.wants_host() {
                return done;
            }
            if ran < SLICE && self.wfi {
                // Let the host see any output first; it may have an answer.
                let said = self.bus.console.as_ref().is_some_and(|c| !c.tx.is_empty());
                if said || !self.bus.uart.tx.is_empty() {
                    return done;
                }
                match self.next_timer() {
                    Some(t) => self.bus.clint.mtime = self.bus.clint.mtime.max(t),
                    None => return done,
                }
            }
            self.update_irqs();
        }
        done
    }
}

/// FNV-1a over the words of RAM, to tell whether two runs ended alike.
pub fn ram_hash(cpu: &Cpu<Board>) -> u64 {
    cpu.bus.ram.bytes.chunks_exact(8).fold(0xcbf2_9ce4_8422_2325, |h, w| {
        (h ^ u64::from_le_bytes(w.try_into().unwrap())).wrapping_mul(0x100_0000_01b3)
    })
}

/// Whether a console's output ends in a shell's prompt, root's or a user's, for those who
/// type at one by themselves. Gentoo's bashrc ends it with a color, and BusyBox's shell may
/// follow it with a question about the cursor. web/prompt.mjs has the same.
pub fn at_prompt(output: &[u8]) -> bool {
    let s = output.strip_suffix(b"\x1b[6n").unwrap_or(output);
    let Some(s) = s.strip_suffix(b" ") else { return false };
    let s = s.strip_suffix(b"\x1b[00m").unwrap_or(s);
    s.ends_with(b"#") || s.ends_with(b"$")
}
