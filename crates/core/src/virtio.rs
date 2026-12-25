//! The part of a virtio device that all of them share: version 2 of virtio over
//! MMIO, with split queues. A device such as [`crate::disk::Disk`] owns a [`Virtio`],
//! passes it the guest's loads and stores, and gets [`Chain`]s of buffers from it.

use crate::bus::Ram;

/// Descriptors in a queue, at most.
pub const QUEUE_MAX: u32 = 128;

#[derive(Clone, Default)]
struct Queue {
    size: u32,
    ready: bool,
    desc: u32,
    avail: u32,
    used: u32,
    /// How far into the available and the used ring we are.
    seen: u16,
    done: u16,
}

/// Buffers that the driver made available together. Each is a physical address and a
/// length, and all of it is in RAM.
#[derive(Clone, Debug)]
pub struct Chain {
    /// What the driver knows it by.
    head: u16,
    epoch: u32,
    /// What the device may read, and then what it may write.
    pub input: Vec<(u32, u32)>,
    pub output: Vec<(u32, u32)>,
}

impl Chain {
    /// Everything the device may read.
    pub fn read(&self, ram: &Ram) -> Vec<u8> {
        let mut all = vec![];
        for &(pa, len) in &self.input {
            let off = ram.offset(pa, len).expect("checked when it was taken");
            all.extend_from_slice(&ram.bytes[off..off + len as usize]);
        }
        all
    }
    /// How much the device may write.
    pub fn room(&self) -> u32 {
        self.output.iter().map(|p| p.1).sum()
    }
    /// Writes `data`, or what there is room for, from byte `at` of the output.
    pub fn write(&self, ram: &mut Ram, mut at: u32, mut data: &[u8]) {
        for &(pa, len) in &self.output {
            if at >= len {
                at -= len;
                continue;
            }
            let (part, rest) = data.split_at(data.len().min((len - at) as usize));
            ram.write(pa + at, part);
            data = rest;
            at = 0;
        }
    }
}

/// The registers and queues of one device.
pub struct Virtio {
    device: u32,
    features: u64,
    /// Those of ours that the driver took.
    pub accepted: u64,
    /// The device's configuration, in words from offset 0x100. Only word access works.
    pub config: Vec<u32>,
    /// Counts changes to it.
    generation: u32,
    queues: Vec<Queue>,
    status: u32,
    interrupt: u32,
    device_word: u32,
    driver_word: u32,
    queue: usize,
    /// Counts resets, so that buffers from before one are left alone.
    epoch: u32,
}

const VERSION_1: u64 = 1 << 32;
const DRIVER_OK: u32 = 4;
const NEEDS_RESET: u32 = 0x40;
const DESC_NEXT: u32 = 1;
const DESC_WRITE: u32 = 2;

fn word(ram: &Ram, pa: u32) -> Option<u32> {
    ram.offset(pa, 4).map(|o| ram.load(o, 4))
}
fn half(ram: &Ram, pa: u32) -> Option<u16> {
    ram.offset(pa, 2).map(|o| ram.load(o, 2) as u16)
}

impl Virtio {
    pub const SIZE: u32 = 0x1000;

    /// `device` is virtio's number for the kind of device. VERSION_1 is added to
    /// `features`.
    pub fn new(device: u32, features: u64, queues: usize, config: Vec<u32>) -> Self {
        Virtio {
            device,
            features: features | VERSION_1,
            accepted: 0,
            config,
            generation: 0,
            queues: vec![Queue::default(); queues],
            status: 0,
            interrupt: 0,
            device_word: 0,
            driver_word: 0,
            queue: 0,
            epoch: 0,
        }
    }

    /// A driver has set the device up, and has done nothing senseless since.
    pub fn running(&self) -> bool {
        self.status & (DRIVER_OK | NEEDS_RESET) == DRIVER_OK
    }

    /// Changes the configuration and, if it is not the same, tells the driver.
    pub fn set_config(&mut self, config: Vec<u32>) {
        if self.config != config {
            self.config = config;
            self.config_changed();
        }
    }
    pub fn config_changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if self.running() {
            self.interrupt |= 2;
        }
    }

    /// Level of the interrupt line.
    pub fn irq(&self) -> bool {
        self.interrupt != 0
    }

    pub fn load(&self, off: u32) -> Option<u32> {
        Some(match off {
            0x000 => u32::from_le_bytes(*b"virt"),
            0x004 => 2,
            0x008 => self.device,
            0x00c => u32::from_le_bytes(*b"jrvs"),
            0x010 if self.device_word < 2 => (self.features >> (32 * self.device_word)) as u32,
            0x034 if self.queue < self.queues.len() => QUEUE_MAX,
            0x044 => self.queues.get(self.queue).is_some_and(|q| q.ready) as u32,
            0x060 => self.interrupt,
            0x070 => self.status,
            0x0fc => self.generation,
            _ if off % 4 != 0 || off >= Self::SIZE => return None,
            0x100.. => self.config.get((off as usize - 0x100) / 4).copied().unwrap_or(0),
            _ => 0,
        })
    }

    /// Returns the queue that the driver put something in, if that is what it said.
    /// The device then takes it with [`Virtio::next`].
    pub fn store(&mut self, off: u32, v: u32) -> Option<Option<usize>> {
        match off {
            0x014 => self.device_word = v,
            0x020 if self.driver_word < 2 => {
                let at = 32 * self.driver_word;
                let word = self.features & (v as u64) << at;
                self.accepted = self.accepted & !(0xffff_ffff << at) | word;
            }
            0x024 => self.driver_word = v,
            0x030 => self.queue = v as usize,
            0x050 => return Some(Some(v as usize).filter(|&q| q < self.queues.len())),
            0x064 => self.interrupt &= !v,
            0x070 if v == 0 => {
                let config = std::mem::take(&mut self.config);
                let epoch = self.epoch.wrapping_add(1);
                *self = Virtio { epoch, ..Virtio::new(self.device, self.features, self.queues.len(), config) };
            }
            0x070 => self.status = v,
            0x038 | 0x044 | 0x080 | 0x090 | 0x0a0 => {
                if let Some(q) = self.queues.get_mut(self.queue) {
                    match off {
                        0x038 => q.size = if v.is_power_of_two() && v <= QUEUE_MAX { v } else { 0 },
                        0x044 => q.ready = v == 1 && q.size != 0,
                        0x080 => q.desc = v,
                        0x090 => q.avail = v,
                        _ => q.used = v,
                    }
                }
            }
            _ if off < Self::SIZE && off % 4 == 0 => {}
            _ => return None,
        }
        Some(None)
    }

    /// The next buffers that the driver has made available in a queue. What is not
    /// a chain of buffers in RAM stops the device until the driver resets it.
    pub fn next(&mut self, queue: usize, ram: &Ram) -> Option<Chain> {
        if !self.running() {
            return None;
        }
        let q = self.queues.get_mut(queue).filter(|q| q.ready)?;
        if half(ram, q.avail.wrapping_add(2))? == q.seen {
            return None;
        }
        let slot = q.avail.wrapping_add(4 + 2 * (q.seen as u32 % q.size));
        q.seen = q.seen.wrapping_add(1);
        let (desc, size) = (q.desc, q.size);
        let chain = half(ram, slot).and_then(|head| self.chain(desc, size, head, ram));
        if chain.is_none() {
            self.fail();
        }
        chain
    }

    /// Says that the driver has done something senseless. The device stops until it
    /// is reset.
    pub fn fail(&mut self) {
        self.status |= NEEDS_RESET;
        self.interrupt |= 2;
    }

    fn chain(&self, desc: u32, size: u32, head: u16, ram: &Ram) -> Option<Chain> {
        let mut c = Chain { head, epoch: self.epoch, input: vec![], output: vec![] };
        let mut i = head as u32;
        for _ in 0..size {
            if i >= size {
                return None;
            }
            let at = desc.wrapping_add(16 * i);
            let (pa, high) = (word(ram, at)?, word(ram, at.wrapping_add(4))?);
            let (len, more) = (word(ram, at.wrapping_add(8))?, word(ram, at.wrapping_add(12))?);
            ram.offset(pa, len).filter(|_| high == 0)?;
            if more & DESC_WRITE != 0 {
                c.output.push((pa, len));
            } else if c.output.is_empty() {
                c.input.push((pa, len));
            } else {
                return None; // what we read comes first
            }
            if more & DESC_NEXT == 0 {
                // So that the sums of lengths fit in a word.
                let total: u64 = c.input.iter().chain(&c.output).map(|p| p.1 as u64).sum();
                return (total <= u32::MAX as u64).then_some(c);
            }
            i = more >> 16;
        }
        None
    }

    /// Whether the driver still waits for these buffers: it has not reset the device
    /// since it made them available.
    pub fn live(&self, chain: &Chain) -> bool {
        chain.epoch == self.epoch
    }

    /// Gives buffers back, with how many bytes the device wrote to them. After this
    /// the host must call [`crate::Cpu::update_irqs`], unless it is in a store.
    pub fn finish(&mut self, queue: usize, chain: Chain, written: u32, ram: &mut Ram) {
        // The driver may ask not to be interrupted.
        let avail = self.queues[queue].avail;
        if self.live(&chain) && half(ram, avail).is_some_and(|flags| flags & 1 == 0) {
            self.interrupt |= 1;
        }
        self.finish_quietly(queue, chain, written, ram);
    }
    /// The same without an interrupt, for a driver that is known to look by itself.
    pub fn finish_quietly(&mut self, queue: usize, chain: Chain, written: u32, ram: &mut Ram) {
        if !self.live(&chain) {
            return;
        }
        let q = &mut self.queues[queue];
        let slot = q.used.wrapping_add(4 + 8 * (q.done as u32 % q.size));
        ram.write(slot, &(chain.head as u32).to_le_bytes());
        ram.write(slot.wrapping_add(4), &written.to_le_bytes());
        q.done = q.done.wrapping_add(1);
        ram.write(q.used.wrapping_add(2), &q.done.to_le_bytes());
    }
}
