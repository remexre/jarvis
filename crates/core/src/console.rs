//! A virtio console. Unlike the serial port it moves whole buffers, and it has a
//! size: the guest hears when that changes, and tells the programs on it.

use crate::bus::Ram;
use crate::virtio::Virtio;
use std::collections::VecDeque;

pub struct Console {
    virtio: Virtio,
    /// Bytes the guest wrote.
    pub tx: Vec<u8>,
    /// Bytes that the guest has made no room for yet.
    rx: VecDeque<u8>,
}

/// The configuration has the size of the console.
const F_SIZE: u64 = 1;
const RX: usize = 0;
const TX: usize = 1;

/// The configuration: columns, and then rows, of 16 bits each.
fn config(cols: u16, rows: u16) -> Vec<u32> {
    vec![cols as u32 | (rows as u32) << 16]
}

impl Console {
    pub const SIZE: u32 = Virtio::SIZE;

    pub fn new(cols: u16, rows: u16) -> Self {
        Console { virtio: Virtio::new(3, F_SIZE, 2, config(cols, rows)), tx: vec![], rx: VecDeque::new() }
    }

    /// Level of the interrupt line.
    pub fn irq(&self) -> bool {
        self.virtio.irq()
    }

    /// Console input. After this the host must call [`crate::Cpu::update_irqs`].
    pub fn type_in(&mut self, bytes: &[u8], ram: &mut Ram) {
        self.rx.extend(bytes);
        self.fill(ram);
    }
    /// The same goes for this.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.virtio.set_config(config(cols, rows));
    }

    pub fn load(&self, off: u32, size: u32) -> Option<u32> {
        match (off, size) {
            (0x100 | 0x102, 2) => Some(self.virtio.config[0] >> (8 * (off & 2)) & 0xffff),
            (_, 4) => self.virtio.load(off),
            _ => None,
        }
    }
    pub fn store(&mut self, off: u32, v: u32, ram: &mut Ram) -> Option<()> {
        let was = self.virtio.running();
        match self.virtio.store(off, v)? {
            Some(RX) => self.fill(ram),
            Some(TX) => self.drain(ram),
            _ => {}
        }
        if self.virtio.running() && !was {
            // Linux reads the size only when told that it changed.
            self.virtio.config_changed();
            self.fill(ram);
        }
        Some(())
    }

    fn fill(&mut self, ram: &mut Ram) {
        while !self.rx.is_empty() {
            let Some(chain) = self.virtio.next(RX, ram) else { return };
            let n = self.rx.len().min(chain.room() as usize);
            let data: Vec<u8> = self.rx.drain(..n).collect();
            chain.write(ram, 0, &data);
            self.virtio.finish(RX, chain, n as u32, ram);
        }
    }
    fn drain(&mut self, ram: &mut Ram) {
        while let Some(chain) = self.virtio.next(TX, ram) {
            self.tx.extend(chain.read(ram));
            // Linux waits for the buffer without sleeping, and finds it done. The
            // interrupt that it does not turn off would double the cost of a line.
            self.virtio.finish_quietly(TX, chain, 0, ram);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u32 = 0x8000_0000;
    const WRITE: u32 = 2;

    /// The table, the two rings and the buffers of a queue.
    fn part(queue: u32, i: u32) -> u32 {
        BASE + 0x10000 * queue + 0x1000 * i
    }

    struct Driver {
        ram: Ram,
        c: Console,
    }
    impl Driver {
        fn new() -> Self {
            let mut d = Driver { ram: Ram::new(BASE, 1 << 20), c: Console::new(80, 24) };
            for q in 0..2 {
                let at = [part(q, 0), part(q, 1), part(q, 2)];
                for (r, v) in [(0x30, q), (0x38, 8), (0x80, at[0]), (0x90, at[1]), (0xa0, at[2]), (0x44, 1)] {
                    d.set(r, v);
                }
            }
            d.set(0x70, 15);
            d
        }
        fn get(&self, off: u32) -> u32 {
            self.c.load(off, 4).unwrap()
        }
        fn set(&mut self, off: u32, v: u32) {
            self.c.store(off, v, &mut self.ram).unwrap();
        }
        fn word(&self, pa: u32) -> u32 {
            self.ram.load(self.ram.offset(pa, 4).unwrap(), 4)
        }
        /// Offers a queue its `n`th buffer.
        fn offer(&mut self, queue: usize, n: u16, pa: u32, len: u32, flags: u32) {
            let q = queue as u32;
            for (i, w) in [pa, 0, len, flags].iter().enumerate() {
                self.ram.write(part(q, 0) + 16 + 4 * i as u32, &w.to_le_bytes()).unwrap();
            }
            self.ram.write(part(q, 1) + 4 + 2 * (n as u32 % 8), &[1, 0]).unwrap();
            self.ram.write(part(q, 1) + 2, &(n + 1).to_le_bytes()).unwrap();
            self.set(0x50, q);
        }
        fn size(&self) -> [u32; 2] {
            [0x100, 0x102].map(|r| self.c.load(r, 2).unwrap())
        }
    }

    #[test]
    fn output_is_taken_at_once() {
        let mut d = Driver::new();
        d.set(0x64, 3);
        d.ram.write(part(1, 4), b"hello").unwrap();
        for n in 0..20 {
            d.offer(TX, n, part(1, 4), 5, 0);
            assert_eq!(d.word(part(1, 2)) >> 16, n as u32 + 1);
        }
        assert_eq!((d.c.tx.clone(), d.get(0x60)), (b"hello".repeat(20), 0));
    }

    #[test]
    fn input_waits_for_room() {
        let mut d = Driver::new();
        d.set(0x64, 3);
        d.c.type_in(b"abcdef", &mut d.ram);
        assert!(!d.c.irq());
        d.offer(RX, 0, part(0, 4), 4, WRITE);
        assert_eq!((d.word(part(0, 4)), d.word(part(0, 2) + 8)), (u32::from_le_bytes(*b"abcd"), 4));
        assert_eq!(d.get(0x60), 1);
        d.offer(RX, 1, part(0, 5), 4096, WRITE);
        assert_eq!(d.word(part(0, 2) + 16), 2);
        d.offer(RX, 2, part(0, 6), 4096, WRITE);
        d.c.type_in(b"g", &mut d.ram);
        assert_eq!(d.word(part(0, 6)) as u8, b'g');
    }

    #[test]
    fn the_guest_hears_of_a_new_size() {
        let mut d = Driver::new();
        assert_eq!((d.get(0x60), d.size()), (2, [80, 24]), "and of the first one");
        d.set(0x64, 2);
        d.c.resize(80, 24);
        assert!(!d.c.irq(), "no change");
        let before = d.get(0xfc);
        d.c.resize(132, 43);
        assert_eq!((d.get(0x60), d.size()), (2, [132, 43]));
        assert_ne!(d.get(0xfc), before);
        d.set(0x70, 0);
        d.c.resize(1, 1);
        assert!(!d.c.irq(), "nobody to tell");
    }
}
