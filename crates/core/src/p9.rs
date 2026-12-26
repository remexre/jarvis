//! A virtio 9P device: a file system that the host serves to the guest.
//!
//! The device passes 9P messages along and does not look into them. A message
//! becomes a [`Request`] that the host takes with [`P9::next_request`] and answers
//! with [`P9::complete`], at once or later, and in any order. docs/host-files.md
//! says what jarvis does with it.

use crate::bus::Ram;
use crate::virtio::{Chain, Virtio};
use std::collections::VecDeque;

/// The longest message to take from the guest. Linux sends no more than 500 KiB.
const MESSAGE: u64 = 1 << 20;

/// A message that the host has to answer.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Request {
    /// Never 0.
    pub id: u32,
    pub message: Vec<u8>,
}

pub struct P9 {
    virtio: Virtio,
    /// Requests the host has not taken yet, and those it has.
    new: VecDeque<(Request, Chain)>,
    taken: Vec<(u32, Chain)>,
    ids: u32,
}

const F_MOUNT_TAG: u64 = 1;

impl P9 {
    pub const SIZE: u32 = Virtio::SIZE;

    /// The guest tells devices apart by their tags.
    pub fn new(tag: &str) -> Self {
        // The tag's length, in two bytes, and the tag.
        let mut config = (tag.len() as u16).to_le_bytes().to_vec();
        config.extend(tag.bytes());
        config.resize(config.len().next_multiple_of(4), 0);
        let config = config.chunks(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect();
        P9 { virtio: Virtio::new(9, F_MOUNT_TAG, 1, config), new: VecDeque::new(), taken: vec![], ids: 0 }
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
        let (r, chain) = self.new.pop_front()?;
        self.taken.push((r.id, chain));
        Some(r)
    }

    /// Answers a request. One from before the driver reset the device does nothing.
    /// After this the host must call [`crate::Cpu::update_irqs`].
    pub fn complete(&mut self, id: u32, answer: &[u8], ram: &mut Ram) {
        let Some(i) = self.taken.iter().position(|t| t.0 == id) else { return };
        let (_, chain) = self.taken.swap_remove(i);
        if self.virtio.live(&chain) {
            chain.write(ram, 0, answer);
            let written = chain.room().min(answer.len() as u32);
            self.virtio.finish(0, chain, written, ram);
        }
    }

    /// Linux reads the tag a byte at a time. All else is in words.
    pub fn load(&self, off: u32, size: u32) -> Option<u32> {
        if off < 0x100 && size != 4 {
            return None;
        }
        Some((self.virtio.load(off & !3)? >> (8 * (off % 4))) & (u32::MAX >> (32 - 8 * size)))
    }

    pub fn store(&mut self, off: u32, v: u32, ram: &Ram) -> Option<()> {
        if let Some(queue) = self.virtio.store(off, v)? {
            while let Some(chain) = self.virtio.next(queue, ram) {
                if chain.input.iter().map(|p| p.1 as u64).sum::<u64>() > MESSAGE {
                    self.virtio.fail();
                    break;
                }
                self.ids = self.ids.wrapping_add(1).max(1);
                self.new.push_back((Request { id: self.ids, message: chain.read(ram) }, chain));
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Board, Bus, P9_BASE, P9_IRQ, PLIC_BASE, RAM_BASE};

    const DESC: u32 = RAM_BASE + 0x1000;
    const AVAIL: u32 = RAM_BASE + 0x2000;
    const USED: u32 = RAM_BASE + 0x3000;
    const BUF: u32 = RAM_BASE + 0x4000;
    const SLOT: u32 = P9_BASE + P9::SIZE;
    const NEXT: u32 = 1;
    const WRITE: u32 = 2;

    /// A board with this device second, as a driver leaves it.
    fn board() -> Board {
        let mut b = Board::new(1 << 20);
        b.mounts = vec![P9::new(""), P9::new("/home")];
        start(&mut b);
        b
    }
    fn start(b: &mut Board) {
        b.ram.write(AVAIL, &[0; 64]).unwrap();
        b.ram.write(USED, &[0; 64]).unwrap();
        for (r, v) in [(0x70, 0), (0x38, 4), (0x80, DESC), (0x90, AVAIL), (0xa0, USED), (0x44, 1), (0x70, 15)] {
            b.store(SLOT + r, 4, v).unwrap();
        }
    }
    fn desc(b: &mut Board, i: u32, at: u32, len: u32, more: u32) {
        for (k, w) in [at, 0, len, more].into_iter().enumerate() {
            b.store(DESC + 16 * i + 4 * k as u32, 4, w).unwrap();
        }
    }
    /// Makes descriptor `head` available, as the `n`th since the start.
    fn send(b: &mut Board, head: u32, n: u32) {
        b.store(AVAIL + 4 + 2 * ((n - 1) % 4), 2, head).unwrap();
        b.store(AVAIL + 2, 2, n).unwrap();
        b.store(SLOT + 0x50, 4, 0).unwrap();
    }
    fn used(b: &mut Board, n: u32) -> (u32, u32, u32) {
        let at = USED + 4 + 8 * ((n - 1) % 4);
        (b.load(USED + 2, 2).unwrap(), b.load(at, 4).unwrap(), b.load(at + 4, 4).unwrap())
    }

    #[test]
    fn the_tag_reads_in_any_size() {
        let mut b = board();
        let mut get = |off, size| b.load(SLOT + off, size);
        assert_eq!((get(0x08, 4), get(0x08, 1)), (Some(9), None));
        assert_eq!((get(0x100, 2), get(0x100, 4)), (Some(5), Some(0x682f_0005)));
        let tag: Vec<_> = (0x102..0x108).map(|a| get(a, 1).unwrap() as u8).collect();
        assert_eq!(tag, b"/home\0");
        assert_eq!(b.load(P9_BASE + 2 * P9::SIZE, 4), None);
    }

    #[test]
    fn messages_and_answers_in_any_order() {
        let mut b = board();
        b.store(PLIC_BASE + 4 * (P9_IRQ + 1), 4, 1);
        b.store(PLIC_BASE + 0x2080, 4, 1 << (P9_IRQ + 1));
        for i in 0..2 {
            b.ram.write(BUF + 0x100 * i, &[b'a' + i as u8; 9]).unwrap();
            let at = b.ram.offset(BUF + 0x100 * i + 0x80, 8).unwrap();
            b.ram.store_cap(at, 1, true);
            desc(&mut b, 2 * i, BUF + 0x100 * i, 9, NEXT | (2 * i + 1) << 16);
            desc(&mut b, 2 * i + 1, BUF + 0x100 * i + 0x80, 16, WRITE);
        }
        let mut n = 0;
        for round in 0..5 {
            send(&mut b, 0, n + 1);
            send(&mut b, 2, n + 2);
            assert!(b.wants_host());
            let (mount, first) = b.p9_request().unwrap();
            let (_, second) = b.p9_request().unwrap();
            assert!(!b.wants_host());
            assert_eq!((mount, &first.message[..], &second.message[..]), (1, &[b'a'; 9][..], &[b'b'; 9][..]));
            b.p9_complete(1, second.id, &[round; 5]);
            assert_eq!(used(&mut b, n + 1), (n + 1, 2, 5));
            assert!(b.external_irqs().1);
            b.store(SLOT + 0x64, 4, 1);
            assert!(!b.external_irqs().1);
            // Too long an answer is cut, and one answer is all there is.
            b.p9_complete(1, first.id, &[round; 99]);
            b.p9_complete(1, first.id, &[9; 5]);
            b.p9_complete(7, first.id, &[9; 5]);
            assert_eq!(used(&mut b, n + 2), (n + 2, 0, 16));
            assert_eq!(b.load(BUF + 0x90, 1), Some(0));
            b.store(SLOT + 0x64, 4, 1);
            n += 2;
        }
        let tag = |pa| b.ram.tag(b.ram.offset(pa, 8).unwrap());
        assert_eq!((tag(BUF + 0x80), tag(BUF + 0x180)), (false, false));
    }

    #[test]
    fn a_reset_forgets_requests() {
        let mut b = board();
        desc(&mut b, 0, BUF, 16, WRITE);
        send(&mut b, 0, 1);
        let old = b.p9_request().unwrap().1.id;
        start(&mut b);
        b.p9_complete(1, old, b"late");
        assert_eq!((used(&mut b, 1), b.load(BUF, 4)), ((0, 0, 0), Some(0)));
        send(&mut b, 0, 1);
        assert_ne!(b.p9_request().unwrap().1.id, old);
    }

    #[test]
    fn a_message_beyond_all_reason_stops_the_device() {
        let mut b = Board::new(4 << 20);
        b.mounts = vec![P9::new(""), P9::new("/home")];
        start(&mut b);
        desc(&mut b, 0, BUF, 1 << 20, NEXT | 1 << 16);
        desc(&mut b, 1, BUF, 1, 0);
        send(&mut b, 0, 1);
        assert_eq!((b.p9_request(), b.load(SLOT + 0x70, 4)), (None, Some(0x4f)));
    }
}
