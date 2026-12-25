//! A read-only virtio disk, whose contents the host supplies when the guest reads
//! them.
//!
//! The device keeps no data. A read becomes a [`Request`] that the host takes with
//! [`Disk::next_request`] and answers with [`Disk::complete`], at once or much
//! later, and in any order. So a page can fetch a large file system piece by piece.

use crate::bus::Ram;
use crate::virtio::{Chain, Virtio, QUEUE_MAX};
use std::collections::VecDeque;

pub const SECTOR: u32 = 512;

/// A read that the host has to answer, in bytes from the start of the disk.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Request {
    /// Never 0.
    pub id: u32,
    pub offset: u64,
    pub len: u32,
}

pub struct Disk {
    /// Tells it from other disks, in Linux as /sys/block/vdX/serial.
    pub name: String,
    sectors: u32,
    virtio: Virtio,
    /// Requests the host has not taken yet, and those it has.
    new: VecDeque<(Request, Chain)>,
    taken: Vec<(Request, Chain)>,
    ids: u32,
}

const F_SEG_MAX: u64 = 1 << 2;
const F_RO: u64 = 1 << 5;

const READ: u32 = 0;
const GET_ID: u32 = 8;
const OK: u8 = 0;
const IO_ERROR: u8 = 1;
const UNSUPPORTED: u8 = 2;

impl Disk {
    pub const SIZE: u32 = Virtio::SIZE;

    /// `name` counts up to 20 bytes.
    pub fn new(name: &str, sectors: u32) -> Self {
        // The capacity, in two words, and then the most segments in one request:
        // the header and the status take a descriptor each.
        let config = vec![sectors, 0, 0, QUEUE_MAX - 2];
        Disk {
            name: name.into(),
            sectors,
            virtio: Virtio::new(2, F_SEG_MAX | F_RO, 1, config),
            new: VecDeque::new(),
            taken: vec![],
            ids: 0,
        }
    }

    /// Level of the interrupt line.
    pub fn irq(&self) -> bool {
        self.virtio.irq()
    }
    /// The host has requests to take.
    pub fn busy(&self) -> bool {
        !self.new.is_empty()
    }
    pub fn next_request(&mut self) -> Option<Request> {
        let r = self.new.pop_front()?;
        let req = r.0;
        self.taken.push(r);
        Some(req)
    }

    /// Answers a request with its bytes, or with too few of them if they cannot be
    /// had. One from before the driver reset the device does nothing. After this
    /// the host must call [`crate::Cpu::update_irqs`].
    pub fn complete(&mut self, id: u32, data: &[u8], ram: &mut Ram) {
        let Some(i) = self.taken.iter().position(|(r, _)| r.id == id) else { return };
        let (req, chain) = self.taken.remove(i);
        if self.virtio.live(&chain) {
            let ok = data.len() == req.len as usize;
            self.answer(chain, if ok { OK } else { IO_ERROR }, if ok { data } else { &[] }, ram);
        }
    }

    /// The status goes in the last byte of the output.
    fn answer(&mut self, chain: Chain, status: u8, data: &[u8], ram: &mut Ram) {
        chain.write(ram, 0, data);
        chain.write(ram, chain.room() - 1, &[status]);
        self.virtio.finish(0, chain, data.len() as u32 + 1, ram);
    }

    pub fn load(&self, off: u32) -> Option<u32> {
        self.virtio.load(off)
    }

    pub fn store(&mut self, off: u32, v: u32, ram: &mut Ram) -> Option<()> {
        if let Some(queue) = self.virtio.store(off, v)? {
            while let Some(c) = self.virtio.next(queue, ram) {
                self.take(c, ram);
            }
        }
        Some(())
    }

    fn take(&mut self, chain: Chain, ram: &mut Ram) {
        let input = chain.read(ram);
        let word = |i: usize| input.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        let (Some(kind), Some(sector), Some(high), Some(len)) =
            (word(0), word(8), word(12), chain.room().checked_sub(1))
        else {
            // There is nowhere to put a status, or no header.
            return self.virtio.fail();
        };
        let inside = high == 0
            && len % SECTOR == 0
            && sector.checked_add(len / SECTOR).is_some_and(|end| end <= self.sectors);
        match kind {
            READ if inside => {
                self.ids = self.ids.wrapping_add(1).max(1);
                let req = Request { id: self.ids, offset: sector as u64 * SECTOR as u64, len };
                self.new.push_back((req, chain));
            }
            READ => self.answer(chain, IO_ERROR, &[], ram),
            GET_ID if len == 20 => {
                let mut name = [0; 20];
                name.iter_mut().zip(self.name.bytes()).for_each(|(to, b)| *to = b);
                self.answer(chain, OK, &name, ram);
            }
            _ => self.answer(chain, UNSUPPORTED, &[], ram),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESC_NEXT: u32 = 1;
    const DESC_WRITE: u32 = 2;
    const BASE: u32 = 0x8000_0000;
    const DESC: u32 = BASE;
    const AVAIL: u32 = BASE + 0x1000;
    const USED: u32 = BASE + 0x2000;
    const HEADER: u32 = BASE + 0x3000;
    const STATUS: u32 = BASE + 0x3010;
    const DATA: u32 = BASE + 0x4000;

    struct Driver {
        disk: Disk,
        ram: Ram,
        made: u16,
    }
    impl Driver {
        fn new(sectors: u32) -> Self {
            let mut d = Driver { disk: Disk::new("test", sectors), ram: Ram::new(BASE, 1 << 20), made: 0 };
            d.start();
            d
        }
        fn start(&mut self) {
            self.made = 0;
            for (r, v) in
                [(0x70, 0), (0x38, 8), (0x80, DESC), (0x90, AVAIL), (0xa0, USED), (0x44, 1), (0x70, 7)]
            {
                self.disk.store(r, v, &mut self.ram);
            }
        }
        fn put(&mut self, pa: u32, words: &[u32]) {
            for (i, w) in words.iter().enumerate() {
                self.ram.write(pa + 4 * i as u32, &w.to_le_bytes()).unwrap();
            }
        }
        fn get(&self, pa: u32) -> u32 {
            self.ram.load(self.ram.offset(pa, 4).unwrap(), 4)
        }
        fn status(&self) -> u8 {
            self.ram.load(self.ram.offset(STATUS, 1).unwrap(), 1) as u8
        }
        /// Makes a request at descriptor 3, with two buffers.
        fn ask(&mut self, kind: u32, sector: u32, lens: [u32; 2]) {
            self.put(HEADER, &[kind, 0, sector, 0]);
            self.put(STATUS, &[0xff]);
            self.put(DESC + 48, &[HEADER, 0, 16, DESC_NEXT | 5 << 16]);
            self.put(DESC + 80, &[DATA, 0, lens[0], DESC_NEXT | DESC_WRITE | 1 << 16]);
            self.put(DESC + 16, &[DATA + 0x1000, 0, lens[1], DESC_NEXT | DESC_WRITE | 2 << 16]);
            self.put(DESC + 32, &[STATUS, 0, 1, DESC_WRITE]);
            let slot = AVAIL + 4 + 2 * (self.made as u32 % 8);
            self.ram.write(slot, &3u16.to_le_bytes());
            self.made += 1;
            self.ram.write(AVAIL + 2, &self.made.to_le_bytes());
            self.disk.store(0x50, 0, &mut self.ram).unwrap();
        }
    }

    #[test]
    fn a_read_fills_its_buffers() {
        let mut d = Driver::new(100);
        for round in 0..20u16 {
            d.ask(READ, 7, [512, 1024]);
            assert!(d.disk.busy() && !d.disk.irq());
            let r = d.disk.next_request().unwrap();
            assert_eq!((r.offset, r.len, d.disk.busy()), (3584, 1536, false));
            let data: Vec<u8> = (0..1536u32).map(|i| (i / 512) as u8 + 1).collect();
            d.disk.complete(r.id, &data, &mut d.ram);
            assert_eq!((d.get(DATA + 508), d.get(DATA + 512)), (0x0101_0101, 0));
            assert_eq!((d.get(DATA + 0x1000), d.get(DATA + 0x13fc)), (0x0202_0202, 0x0303_0303));
            assert_eq!((d.status(), d.get(USED) >> 16), (0, round as u32 + 1));
            let slot = USED + 4 + 8 * (round as u32 % 8);
            assert_eq!((d.get(slot), d.get(slot + 4)), (3, 1537));
            assert!(d.disk.irq());
            d.disk.store(0x64, 1, &mut d.ram);
            assert!(!d.disk.irq());
        }
    }

    #[test]
    fn what_cannot_be_read_is_an_error() {
        let mut d = Driver::new(100);
        for (kind, sector, lens, want) in [
            (READ, 98, [512, 1024], IO_ERROR),
            (READ, u32::MAX, [512, 512], IO_ERROR),
            (READ, 0, [512, 100], IO_ERROR),
            (1, 0, [512, 512], UNSUPPORTED),
        ] {
            d.ask(kind, sector, lens);
            assert_eq!((d.disk.busy(), d.status()), (false, want), "{kind} {sector}");
        }
        d.ask(READ, 0, [512, 512]);
        let id = d.disk.next_request().unwrap().id;
        d.disk.complete(id, &[1; 100], &mut d.ram);
        assert_eq!(d.status(), IO_ERROR);
        // Outside RAM: there is nowhere to say so.
        d.put(DESC + 48, &[0x7000_0000, 0, 16, DESC_NEXT | 5 << 16]);
        d.ram.write(AVAIL + 2, &(d.made + 1).to_le_bytes());
        d.disk.store(0x50, 0, &mut d.ram);
        assert_eq!(d.disk.load(0x70), Some(0x47));
    }

    #[test]
    fn a_reset_forgets_requests() {
        let mut d = Driver::new(100);
        d.ask(READ, 0, [512, 512]);
        let id = d.disk.next_request().unwrap().id;
        d.start();
        d.disk.complete(id, &[1; 1024], &mut d.ram);
        assert_eq!((d.status(), d.disk.irq(), d.get(DATA)), (0xff, false, 0));
        d.ask(READ, 0, [512, 512]);
        assert_ne!(d.disk.next_request().unwrap().id, id);
    }
}
