//! What is known about programs before they run.
//!
//! A profile says for pages of code, by a hash of what is on them, which blocks run at all,
//! which of those take most of the time or are the start of a function, and where jumps to a
//! register go.
//! It is made along with the disks, by running some programs. It only ever decides what gets
//! compiled and when: compiled code comes from the bytes that are in RAM, and nothing goes
//! wrong if a profile is about something else.

use crate::decode::{Kind, Op};
use std::collections::{BTreeMap, BTreeSet};

const MAGIC: &[u8] = b"jarvis profile 2\n";
const PAGE: usize = 4096;

/// What is known about a block that runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Warm {
    /// It is the start of a function.
    pub function: bool,
    /// It is worth compiling. If not, it is only worth going along with others.
    pub hot: bool,
}

/// Some code on a page, in halfwords from its start.
#[derive(Default, Clone)]
pub struct Page {
    /// Where blocks start, in order.
    pub blocks: Vec<(u16, Warm)>,
    /// How far jumps to a register go, in bytes, by where they are, in order.
    pub jumps: Vec<(u16, Vec<i32>)>,
}

#[derive(Default)]
pub struct Profile {
    pages: BTreeMap<u64, u32>,
    list: Vec<Page>,
    /// Where they are on disks, by the name of the disk: the numbers of its pages, in order.
    pub places: Vec<(String, Vec<u32>)>,
}

/// A hash of the bytes of a page.
pub fn hash(page: &[u8]) -> u64 {
    let mut h = 0u64;
    for w in page.chunks_exact(8) {
        let w = u64::from_le_bytes(w.try_into().unwrap());
        h = (h ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h ^= h >> 32;
    }
    h
}

fn put(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}
struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (a, b) = self.0.split_first_chunk()?;
        self.0 = b;
        Some(*a)
    }
    fn get(&mut self) -> Option<u32> {
        let mut v = 0;
        for i in 0..5 {
            let [b] = self.bytes()?;
            v |= (b as u32 & 0x7f) << (7 * i);
            if b < 0x80 {
                return Some(v);
            }
        }
        None
    }
    /// The next one of an ascending list of places on a page.
    fn place(&mut self, last: &mut u32, by: u32) -> Option<u16> {
        *last = last.checked_add(by).filter(|&v| v <= PAGE as u32 / 2)?;
        Some(*last as u16 - 1)
    }
}

impl Profile {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
    pub fn add(&mut self, hash: u64, page: Page) {
        self.pages.insert(hash, self.list.len() as u32);
        self.list.push(page);
    }
    /// The bytes that `read` takes.
    pub fn write(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        put(&mut out, self.pages.len() as u32);
        for (h, &i) in &self.pages {
            let p = &self.list[i as usize];
            out.extend(h.to_le_bytes());
            put(&mut out, p.blocks.len() as u32);
            // Each is relative to the one before, and to -1.
            let mut last = 0;
            for &(at, Warm { function, hot }) in &p.blocks {
                put(&mut out, (at as u32 + 1 - last) << 2 | (hot as u32) << 1 | function as u32);
                last = at as u32 + 1;
            }
            put(&mut out, p.jumps.len() as u32);
            let mut last = 0;
            for (at, to) in &p.jumps {
                put(&mut out, *at as u32 + 1 - last);
                last = *at as u32 + 1;
                put(&mut out, to.len() as u32);
                for &t in to {
                    put(&mut out, (t << 1 ^ t >> 31) as u32);
                }
            }
        }
        put(&mut out, self.places.len() as u32);
        for (name, pages) in &self.places {
            put(&mut out, name.len() as u32);
            out.extend(name.as_bytes());
            put(&mut out, pages.len() as u32);
            let mut last = 0;
            for &p in pages {
                put(&mut out, p - last);
                last = p;
            }
        }
        out
    }
    pub fn read(bytes: &[u8]) -> Option<Profile> {
        let mut r = Reader(bytes.strip_prefix(MAGIC)?);
        let mut p = Profile::default();
        for _ in 0..r.get()? {
            let hash = u64::from_le_bytes(r.bytes()?);
            let mut page = Page::default();
            let mut last = 0;
            for _ in 0..r.get()? {
                let v = r.get()?;
                let warm = Warm { function: v & 1 != 0, hot: v & 2 != 0 };
                page.blocks.push((r.place(&mut last, v >> 2)?, warm));
            }
            let mut last = 0;
            for _ in 0..r.get()? {
                let by = r.get()?;
                let at = r.place(&mut last, by)?;
                let to: Option<Vec<i32>> =
                    (0..r.get()?).map(|_| r.get().map(|v| (v >> 1) as i32 ^ -(v as i32 & 1))).collect();
                page.jumps.push((at, to?));
            }
            p.add(hash, page);
        }
        for _ in 0..r.get()? {
            let n = r.get()? as usize;
            let (name, rest) = r.0.split_at_checked(n)?;
            r.0 = rest;
            let mut last = 0u32;
            let mut next = |by| {
                last = last.checked_add(by).filter(|&p| p <= u32::MAX / PAGE as u32)?;
                Some(last)
            };
            let pages: Option<Vec<u32>> = (0..r.get()?).map(|_| next(r.get()?)).collect();
            p.places.push((std::str::from_utf8(name).ok()?.into(), pages?));
        }
        r.0.is_empty().then_some(p)
    }
    /// Notes where its pages are on a disk.
    pub fn look_at(&mut self, name: &str, disk: &[u8]) {
        let pages = (0..).zip(disk.chunks_exact(PAGE)).filter(|(_, b)| self.find(b).is_some());
        let pages = pages.map(|(i, _)| i).collect();
        self.places.push((name.into(), pages));
    }

    /// The number of a page with these bytes.
    pub fn find(&self, page: &[u8]) -> Option<u32> {
        self.find_hash(hash(page))
    }
    pub fn find_hash(&self, hash: u64) -> Option<u32> {
        self.pages.get(&hash).copied()
    }
    /// The blocks on one, in order.
    pub fn blocks(&self, page: u32) -> &[(u16, Warm)] {
        &self.list[page as usize].blocks
    }
    /// What is known about the block that starts at an address on it.
    pub fn block(&self, page: u32, pc: u32) -> Option<Warm> {
        let b = &self.list[page as usize].blocks;
        let at = ((pc & 0xfff) >> 1) as u16;
        b.binary_search_by_key(&at, |b| b.0).ok().map(|i| b[i].1)
    }
    /// Where the jump at an address goes, relative to that.
    pub fn jump(&self, page: u32, pc: u32) -> &[i32] {
        let j = &self.list[page as usize].jumps;
        let at = ((pc & 0xfff) >> 1) as u16;
        j.binary_search_by_key(&at, |j| j.0).map_or(&[], |i| &j[i].1)
    }
}

/// Notes what programs do, to make a profile.
#[derive(Default)]
pub struct Recorder {
    /// What the pages in the slots have on them, by its hash.
    slots: Vec<u64>,
    /// For each block: the page and the place, how many instructions it has, and how often it
    /// ran.
    blocks: Vec<(u64, u16, u64, u64)>,
    /// Whether the next block is called.
    called: bool,
    functions: BTreeSet<(u64, u16)>,
    /// Where jumps to a register went, and how often.
    jumps: BTreeMap<(u64, u16), BTreeMap<i32, u64>>,
    /// The same as `blocks` for those that are forgotten.
    done: BTreeMap<(u64, u16), (u64, u64)>,
    /// What has been kept, and whether it is hot.
    warm: BTreeMap<(u64, u16), bool>,
}

impl Recorder {
    pub(crate) fn page(&mut self, slot: usize, bytes: &[u8]) {
        self.slots.resize(self.slots.len().max(slot + 1), 0);
        self.slots[slot] = hash(bytes);
    }
    pub(crate) fn block(&mut self, slot: usize, pc: u32, n: usize) {
        self.blocks.push((self.slots[slot], ((pc & 0xfff) >> 1) as u16, n as u64, 0));
    }
    fn sum_up(&mut self) {
        for (page, at, n, runs) in &mut self.blocks {
            let d = self.done.entry((*page, *at)).or_default();
            *d = (d.0.max(*n), d.1 + std::mem::take(runs));
        }
    }
    /// All blocks are forgotten.
    pub(crate) fn flush(&mut self) {
        self.sum_up();
        self.blocks.clear();
    }
    /// Has the profile include the blocks that took the most steps since the last time, until
    /// they make up some share of all. Those that make up another one are hot. Returns how many
    /// steps there were.
    pub fn keep(&mut self, share: f64, hot: f64) -> u64 {
        self.sum_up();
        let mut list: Vec<_> = std::mem::take(&mut self.done).into_iter().map(|(at, (n, runs))| (n * runs, at)).collect();
        list.sort();
        let all: u64 = list.iter().map(|b| b.0).sum();
        let (share, hot) = ((all as f64 * share) as u64, (all as f64 * hot) as u64);
        let mut sum = 0;
        for (steps, at) in list.into_iter().rev() {
            if sum >= share || steps == 0 {
                break;
            }
            *self.warm.entry(at).or_default() |= sum < hot;
            sum += steps;
        }
        all
    }
    /// What has been kept.
    pub fn profile(&self) -> Profile {
        let mut pages: BTreeMap<u64, Page> = BTreeMap::new();
        for (at, &hot) in &self.warm {
            let warm = Warm { function: self.functions.contains(at), hot };
            pages.entry(at.0).or_default().blocks.push((at.1, warm));
        }
        for (&(page, at), to) in &self.jumps {
            // Those from blocks that are not there are of no use.
            if let Some(p) = pages.get_mut(&page) {
                p.jumps.push((at, to.keys().copied().collect()));
            }
        }
        let mut p = Profile::default();
        for (hash, page) in pages {
            p.add(hash, page);
        }
        p
    }
    /// A block ran, up to a last instruction that ends at `fall` on the way to `next`.
    pub(crate) fn ran(&mut self, id: u32, last: Op, fall: u32, next: u32) {
        let b = &mut self.blocks[id as usize - 1];
        b.3 += 1;
        if std::mem::take(&mut self.called) {
            self.functions.insert((b.0, b.1));
        }
        let links = matches!(last.rd(), 1..=31);
        if last.kind == Kind::Jal || last.kind == Kind::Jalr && links {
            self.called = true;
        } else if last.kind == Kind::Jalr && !matches!(last.rs1(), 1 | 5) {
            let from = fall.wrapping_sub(last.len());
            let place = (b.0, ((from & 0xfff) >> 1) as u16);
            *self.jumps.entry(place).or_default().entry(next.wrapping_sub(from) as i32).or_default() += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        let mut p = Profile::default();
        let bytes = |b| [b; PAGE];
        let [a, b, c] = [(true, false), (false, true), (true, true)].map(|(function, hot)| Warm { function, hot });
        p.add(hash(&bytes(1)), Page { blocks: vec![(0, a), (3, b), (2047, c)], jumps: vec![] });
        let jumps = vec![(0, vec![-2, 4, i32::MIN, i32::MAX]), (9, vec![0])];
        p.add(hash(&bytes(2)), Page { blocks: vec![(8, b)], jumps });
        p.places = vec![("a".into(), vec![0, 3, 4, 70_000]), ("".into(), vec![])];
        let text = p.write();
        let q = Profile::read(&text).unwrap();
        assert_eq!((q.write(), &q.places), (text.clone(), &p.places));
        let one = q.find(&bytes(1)).unwrap();
        assert_eq!([0, 2, 6, 0xfffe].map(|pc| q.block(one, pc)), [Some(a), None, Some(b), Some(c)]);
        let two = q.find(&bytes(2)).unwrap();
        assert_eq!(q.jump(two, 0x1000), [-2, 4, i32::MIN, i32::MAX]);
        assert_eq!((q.jump(two, 0x12), q.jump(two, 2)), (&[0][..], &[][..]));
        assert_eq!(q.find(&bytes(3)), None);
        // Nothing that is cut off or goes on is one.
        for n in 0..text.len() {
            assert!(Profile::read(&text[..n]).is_none());
        }
        assert!(Profile::read(&[text, vec![0]].concat()).is_none());
    }
}
