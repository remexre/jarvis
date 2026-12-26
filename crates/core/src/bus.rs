//! Physical memory. The hart only sees the trait [`Bus`]; `None` is an access fault.

use crate::console::Console;
use crate::disk::{Disk, Request};
use crate::jsport::JsPort;
use crate::p9::{self, P9};
use crate::plic::Plic;
use crate::uart::Uart;

/// Everything the hart needs from the platform.
pub trait Bus {
    /// The memory: free of side effects, and home to code, atomics and page tables.
    fn ram(&self) -> &Ram;
    fn ram_mut(&mut self) -> &mut Ram;
    /// The hart has written at this offset in RAM.
    #[inline(always)]
    fn wrote(&mut self, _off: usize) {}
    /// Naturally aligned load of 1, 2 or 4 bytes outside RAM, zero-extended. Interrupts
    /// get another look after it, and after a store.
    fn load(&mut self, pa: u32, size: u32) -> Option<u32>;
    fn store(&mut self, pa: u32, size: u32, val: u32) -> Option<()>;
    /// Current `mtime`.
    fn time(&self) -> u64;
    /// Machine timer and software interrupt levels: (MTIP, MSIP).
    fn timer_irqs(&self) -> (bool, bool) {
        (false, false)
    }
    /// When the machine timer next raises MTIP.
    fn mtimecmp(&self) -> u64 {
        u64::MAX
    }
    /// External interrupt levels: (MEIP, SEIP).
    fn external_irqs(&self) -> (bool, bool) {
        (false, false)
    }
    /// The host should look at the machine before it runs on: it has powered
    /// off, or a device has something for the host.
    fn wants_host(&self) -> bool {
        false
    }
}

/// Tagged RAM: bytes, and for every 8 of them a tag.
#[derive(Clone)]
pub struct Ram {
    pub base: u32,
    /// Who writes here directly must call [`Ram::clear_tags`] afterwards.
    pub bytes: Vec<u8>,
    /// A byte for each tag, 0 or 1. With a bit for each, a store would have to read first.
    pub tags: Vec<u8>,
    /// Which pages are watched, and those that were when something wrote to them.
    code: Vec<bool>,
    changed: Vec<u32>,
}

impl Ram {
    pub fn new(base: u32, size: u32) -> Self {
        assert!(base % 4096 == 0 && size % 4096 == 0 && size > 0);
        assert!(base as u64 + size as u64 <= 1 << 32);
        Ram {
            base,
            bytes: vec![0; size as usize],
            tags: vec![0; size as usize / 8],
            code: vec![false; size as usize / 4096],
            changed: vec![],
        }
    }

    /// Offset of an access, if all of it is inside.
    #[inline(always)]
    pub fn offset(&self, pa: u32, size: u32) -> Option<usize> {
        let off = pa.wrapping_sub(self.base) as usize;
        if off < self.bytes.len() && self.bytes.len() - off >= size as usize { Some(off) } else { None }
    }

    /// Asks to be told of the next write to the page at an offset.
    pub fn watch(&mut self, off: usize) {
        self.code[off >> 12] = true;
    }
    #[inline(always)]
    pub fn watched(&self, off: usize) -> bool {
        self.code[off >> 12]
    }
    /// The address of a page that was watched and has been written. It is not watched any
    /// more.
    pub fn changed(&mut self) -> Option<u32> {
        self.changed.pop()
    }
    /// Notes a write. Returns whether the page was watched.
    #[inline(always)]
    pub fn note(&mut self, off: usize) -> bool {
        self.code[off >> 12] && self.unwatch(off)
    }
    #[cold]
    fn unwatch(&mut self, off: usize) -> bool {
        self.code[off >> 12] = false;
        self.changed.push(self.base + (off as u32 & !0xfff));
        true
    }

    #[inline(always)]
    pub fn load(&self, off: usize, size: u32) -> u32 {
        let b = &self.bytes;
        match size {
            1 => b[off] as u32,
            2 => u16::from_le_bytes(b[off..off + 2].try_into().unwrap()) as u32,
            _ => u32::from_le_bytes(b[off..off + 4].try_into().unwrap()),
        }
    }

    /// Stores, and clears the tag. Whoever calls this or `store_cap` must also call
    /// [`Ram::note`], unless the page is not watched.
    #[inline(always)]
    pub fn store(&mut self, off: usize, size: u32, val: u32) {
        match size {
            1 => self.bytes[off] = val as u8,
            2 => self.bytes[off..off + 2].copy_from_slice(&(val as u16).to_le_bytes()),
            _ => self.bytes[off..off + 4].copy_from_slice(&val.to_le_bytes()),
        }
        self.tags[off >> 3] = 0;
    }

    #[inline(always)]
    pub fn tag(&self, off: usize) -> bool {
        self.tags[off >> 3] != 0
    }

    #[inline(always)]
    pub fn load_cap(&self, off: usize) -> (u64, bool) {
        (u64::from_le_bytes(self.bytes[off..off + 8].try_into().unwrap()), self.tag(off))
    }

    #[inline(always)]
    pub fn store_cap(&mut self, off: usize, bits: u64, tag: bool) {
        self.bytes[off..off + 8].copy_from_slice(&bits.to_le_bytes());
        self.tags[off >> 3] = tag as u8;
    }

    /// Host-side write (image loading). Clears every tag it touches.
    pub fn write(&mut self, pa: u32, data: &[u8]) -> Option<()> {
        if data.is_empty() {
            return Some(());
        }
        let len = u32::try_from(data.len()).ok()?;
        let off = self.offset(pa, len)?;
        self.bytes[off..off + data.len()].copy_from_slice(data);
        self.clear_tags(pa, len)
    }

    /// Clears every tag in a range, for a host that wrote to `bytes` itself.
    pub fn clear_tags(&mut self, pa: u32, len: u32) -> Option<()> {
        if len == 0 {
            return Some(());
        }
        let off = self.offset(pa, len)?;
        for page in off >> 12..=(off + len as usize - 1) >> 12 {
            self.note(page << 12);
        }
        self.tags[off >> 3..=(off + len as usize - 1) >> 3].fill(0);
        Some(())
    }
}

/// CLINT-compatible timer and software interrupt block, relative offsets.
#[derive(Clone, Debug)]
pub struct Clint {
    pub mtime: u64,
    pub mtimecmp: u64,
    pub msip: bool,
}

impl Default for Clint {
    fn default() -> Self {
        Clint { mtime: 0, mtimecmp: u64::MAX, msip: false }
    }
}

impl Clint {
    pub const SIZE: u32 = 0xc000;

    pub fn load(&self, off: u32) -> Option<u32> {
        Some(match off {
            0x0000 => self.msip as u32,
            0x4000 => self.mtimecmp as u32,
            0x4004 => (self.mtimecmp >> 32) as u32,
            0xbff8 => self.mtime as u32,
            0xbffc => (self.mtime >> 32) as u32,
            _ => return None,
        })
    }

    pub fn store(&mut self, off: u32, v: u32) -> Option<()> {
        let lo = |r: &mut u64| *r = *r & !0xffff_ffff | v as u64;
        let hi = |r: &mut u64| *r = *r & 0xffff_ffff | (v as u64) << 32;
        match off {
            0x0000 => self.msip = v & 1 != 0,
            0x4000 => lo(&mut self.mtimecmp),
            0x4004 => hi(&mut self.mtimecmp),
            0xbff8 => lo(&mut self.mtime),
            0xbffc => hi(&mut self.mtime),
            _ => return None,
        }
        Some(())
    }
}

/// The jarvis v1 board: RAM, a CLINT, a PLIC, a serial port and a power-off
/// port. [`crate::fdt::board`] describes it to Linux.
pub struct Board {
    pub ram: Ram,
    pub clint: Clint,
    pub plic: Plic,
    /// The serial port. `tx` is what the guest wrote.
    pub uart: Uart,
    /// A better console, if this machine has one. Firmware and early boot
    /// messages still come from the serial port.
    pub console: Option<Console>,
    /// The JavaScript port, if this machine has one. After the host raises a
    /// channel it must call [`Board::js_raise`].
    pub js: Option<JsPort>,
    /// At most [`DISKS`]. The host takes requests with [`Board::disk_request`] and
    /// answers them with [`Board::disk_complete`].
    pub disks: Vec<Disk>,
    /// File systems, at most [`MOUNTS`]. The host takes requests with
    /// [`Board::p9_request`] and answers them with [`Board::p9_complete`].
    pub mounts: Vec<P9>,
    /// Set when the guest writes the power-off port.
    pub exit: Option<u32>,
    /// How many loads and stores went to devices, for lockstep checks.
    pub device_accesses: u64,
}

pub const CLINT_BASE: u32 = 0x0200_0000;
pub const PLIC_BASE: u32 = 0x0c00_0000;
pub const UART_BASE: u32 = 0x1000_0000;
/// The serial port's PLIC source.
pub const UART_IRQ: u32 = 10;
pub const JS_BASE: u32 = 0x1002_0000;
/// The JavaScript port's PLIC source.
pub const JS_IRQ: u32 = 11;
/// Disk n is at `DISK_BASE + n * Disk::SIZE`, and is PLIC source `DISK_IRQ + n`.
pub const DISK_BASE: u32 = 0x1003_0000;
pub const DISK_IRQ: u32 = 16;
pub const DISKS: usize = 8;
/// The same for file systems.
pub const P9_BASE: u32 = 0x1004_0000;
pub const P9_IRQ: u32 = 24;
pub const MOUNTS: usize = 8;
pub const CONSOLE_BASE: u32 = 0x1005_0000;
/// The virtio console's PLIC source.
pub const CONSOLE_IRQ: u32 = 12;
pub const POWEROFF_BASE: u32 = 0x1001_0000;
pub const RAM_BASE: u32 = 0x8000_0000;
/// Rate of `mtime`, as the device tree gives it.
pub const TIMEBASE_HZ: u32 = 10_000_000;

/// The number of the disk that has a register, if there is such a disk.
fn disk_at(pa: u32) -> usize {
    (pa.wrapping_sub(DISK_BASE) / Disk::SIZE) as usize
}

fn mount_at(pa: u32) -> usize {
    (pa.wrapping_sub(P9_BASE) / P9::SIZE) as usize
}

impl Board {
    pub fn new(ram_size: u32) -> Self {
        Board {
            ram: Ram::new(RAM_BASE, ram_size),
            clint: Clint::default(),
            plic: Plic::default(),
            uart: Uart::default(),
            console: None,
            js: None,
            disks: vec![],
            mounts: vec![],
            exit: None,
            device_accesses: 0,
        }
    }

    fn update_lines(&mut self) {
        let js = self.js.as_ref().is_some_and(|js| js.irq());
        let console = self.console.as_ref().is_some_and(|c| c.irq());
        self.plic.lines = (self.uart.irq() as u32) << UART_IRQ
            | (js as u32) << JS_IRQ
            | (console as u32) << CONSOLE_IRQ;
        for (n, d) in self.disks.iter().enumerate() {
            self.plic.lines |= (d.irq() as u32) << (DISK_IRQ + n as u32);
        }
        for (n, m) in self.mounts.iter().enumerate() {
            self.plic.lines |= (m.irq() as u32) << (P9_IRQ + n as u32);
        }
    }

    /// Queue console input, for the virtio console if there is one. After this
    /// the host must call [`crate::Cpu::update_irqs`].
    pub fn type_in(&mut self, bytes: &[u8]) {
        match &mut self.console {
            Some(c) => c.type_in(bytes, &mut self.ram),
            None => self.uart.rx.extend(bytes),
        }
        self.update_lines();
    }
    /// Take what the guest wrote to its consoles.
    pub fn take_output(&mut self) -> Vec<u8> {
        let mut out = std::mem::take(&mut self.uart.tx);
        if let Some(c) = &mut self.console {
            out.append(&mut c.tx);
        }
        out
    }
    /// Tell the guest the size of its console, if it has one that can change.
    /// After this the host must call [`crate::Cpu::update_irqs`].
    pub fn resize_console(&mut self, cols: u16, rows: u16) {
        if let Some(c) = &mut self.console {
            c.resize(cols, rows);
            self.update_lines();
        }
    }

    /// The host has written `len` bytes at `off` in a channel's window and wants
    /// the guest to look. Does nothing if the channel has closed.
    pub fn js_raise(&mut self, ch: usize, off: u32, len: u32) {
        let Some(js) = &mut self.js else { return };
        let Some(base) = js.window(ch) else { return };
        js.raise(ch);
        let end = off.saturating_add(len).min(crate::jsport::WINDOW);
        self.ram.clear_tags(base + off.min(end), end - off.min(end));
        self.update_lines();
    }

    /// What the guest wants next from a disk, and from which one.
    pub fn disk_request(&mut self) -> Option<(usize, Request)> {
        self.disks.iter_mut().enumerate().find_map(|(n, d)| Some((n, d.next_request()?)))
    }
    /// Answers a request of disk `n`: see [`Disk::complete`].
    pub fn disk_complete(&mut self, n: usize, id: u32, data: &[u8]) {
        if let Some(d) = self.disks.get_mut(n) {
            d.complete(id, data, &mut self.ram);
            self.update_lines();
        }
    }

    /// What the guest wants next from a file system, and from which one.
    pub fn p9_request(&mut self) -> Option<(usize, p9::Request)> {
        self.mounts.iter_mut().enumerate().find_map(|(n, m)| Some((n, m.next_request()?)))
    }
    /// Answers a request of file system `n`: see [`P9::complete`].
    pub fn p9_complete(&mut self, n: usize, id: u32, answer: &[u8]) {
        if let Some(m) = self.mounts.get_mut(n) {
            m.complete(id, answer, &mut self.ram);
            self.update_lines();
        }
    }

    fn device_load(&mut self, pa: u32, size: u32) -> Option<u32> {
        self.device_accesses += 1;
        let word = size == 4;
        if word && pa.wrapping_sub(CLINT_BASE) < Clint::SIZE {
            return self.clint.load(pa - CLINT_BASE);
        }
        if word && pa.wrapping_sub(PLIC_BASE) < Plic::SIZE {
            return Some(self.plic.load(pa - PLIC_BASE));
        }
        if size == 1 && pa.wrapping_sub(UART_BASE) < Uart::SIZE {
            let v = self.uart.load(pa - UART_BASE);
            self.update_lines();
            return Some(v as u32);
        }
        if let (true, Some(js), 0..JsPort::SIZE) = (word, &self.js, pa.wrapping_sub(JS_BASE)) {
            return js.load(pa - JS_BASE);
        }
        if let (true, Some(d)) = (word, self.disks.get(disk_at(pa))) {
            return d.load(pa % Disk::SIZE);
        }
        if let (Some(c), 0..Console::SIZE) = (&self.console, pa.wrapping_sub(CONSOLE_BASE)) {
            return c.load(pa - CONSOLE_BASE, size);
        }
        if let Some(m) = self.mounts.get(mount_at(pa)) {
            return m.load(pa % P9::SIZE, size);
        }
        // The power-off port. Drivers read it first, and Linux's skips the
        // write if that would change nothing, so read as no exit code in use.
        (word && pa == POWEROFF_BASE).then_some(u32::MAX)
    }

    fn device_store(&mut self, pa: u32, size: u32, val: u32) -> Option<()> {
        self.device_accesses += 1;
        let word = size == 4;
        if word && pa.wrapping_sub(CLINT_BASE) < Clint::SIZE {
            self.clint.store(pa - CLINT_BASE, val)?;
        } else if word && pa.wrapping_sub(PLIC_BASE) < Plic::SIZE {
            self.plic.store(pa - PLIC_BASE, val);
        } else if size == 1 && pa.wrapping_sub(UART_BASE) < Uart::SIZE {
            self.uart.store(pa - UART_BASE, val as u8);
            self.update_lines();
        } else if word && pa == POWEROFF_BASE {
            self.exit = Some(val);
        } else if let (true, Some(js), 0..JsPort::SIZE) = (word, &mut self.js, pa.wrapping_sub(JS_BASE)) {
            js.store(pa - JS_BASE, val, &self.ram)?;
            self.update_lines();
        } else if let Some(d) = self.disks.get_mut(disk_at(pa)).filter(|_| word) {
            d.store(pa % Disk::SIZE, val, &mut self.ram)?;
            self.update_lines();
        } else if let (true, Some(c), 0..Console::SIZE) =
            (word, &mut self.console, pa.wrapping_sub(CONSOLE_BASE))
        {
            c.store(pa - CONSOLE_BASE, val, &mut self.ram)?;
            self.update_lines();
        } else if let Some(m) = self.mounts.get_mut(mount_at(pa)).filter(|_| word) {
            m.store(pa % P9::SIZE, val, &self.ram)?;
            self.update_lines();
        } else {
            return None;
        }
        Some(())
    }
}

impl Bus for Board {
    #[inline(always)]
    fn ram(&self) -> &Ram {
        &self.ram
    }
    #[inline(always)]
    fn ram_mut(&mut self) -> &mut Ram {
        &mut self.ram
    }
    // These take RAM too, for the host's sake.
    #[cold]
    fn load(&mut self, pa: u32, size: u32) -> Option<u32> {
        match self.ram.offset(pa, size) {
            Some(off) => Some(self.ram.load(off, size)),
            None => self.device_load(pa, size),
        }
    }
    #[cold]
    fn store(&mut self, pa: u32, size: u32, val: u32) -> Option<()> {
        match self.ram.offset(pa, size) {
            Some(off) => {
                self.ram.store(off, size, val);
                self.ram.note(off);
                Some(())
            }
            None => self.device_store(pa, size, val),
        }
    }
    fn time(&self) -> u64 {
        self.clint.mtime
    }
    fn timer_irqs(&self) -> (bool, bool) {
        (self.clint.mtime >= self.clint.mtimecmp, self.clint.msip)
    }
    fn mtimecmp(&self) -> u64 {
        self.clint.mtimecmp
    }
    fn external_irqs(&self) -> (bool, bool) {
        (self.plic.irq(0), self.plic.irq(1))
    }
    fn wants_host(&self) -> bool {
        self.exit.is_some()
            || self.js.as_ref().is_some_and(|js| js.busy())
            || self.disks.iter().any(|d| d.busy())
            || self.mounts.iter().any(|m| m.busy())
    }
}
