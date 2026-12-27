//! Functions that are compiled before anything has run them, from the bytes of the disks that
//! they are on.
//!
//! The guest reads a program into any pages that it likes, and may do so again later. So a
//! function here goes by what its pages have on them, and not by where they are. When a page
//! gets decoded instructions, it is looked up: its bytes have to be those that the functions
//! were made from. From then on, they are entered as others are, after the same look at where
//! all of their pages are. Until then they are not in the way of anything.

use super::region::Source;
use crate::decode::{decode, Compiled, Op};
use crate::profile::{hash, Profile, Warm};
use crate::rvc;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const PAGE: usize = 0x1000;
const WORDS: usize = PAGE / 4;
/// How often a fingerprint goes over a page.
const ROUNDS: usize = 3;
/// How many random bytes a [`Print`] takes.
pub const KEY: usize = 4 * (WORDS + 4 * (ROUNDS - 1));

/// A fingerprint of a page. This is NH, as in RFC 4418: whatever two pages there are, for one
/// of 2^96 keys they have the same one. So nobody who does not know the key can make a page
/// that is taken for another.
type Print = [u64; ROUNDS];
fn print(key: &[u32], page: &[u8]) -> Print {
    std::array::from_fn(|i| {
        let words = page.chunks_exact(8).zip(key[4 * i..].chunks_exact(2));
        words.fold(0, |sum: u64, (b, k)| {
            let half = |i: usize| u32::from_le_bytes(b[4 * i..][..4].try_into().unwrap()).wrapping_add(k[i]);
            sum.wrapping_add(half(0) as u64 * half(1) as u64)
        })
    })
}

/// A page that functions have code from.
struct Page {
    print: Print,
    /// Which blocks on it enter one, by their halfword.
    entries: BTreeMap<u16, Compiled>,
    /// The blocks that are in one.
    inside: BTreeSet<u16>,
}

/// Some pages of a disk that are next to each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub disk: u32,
    pub first: u32,
    pub count: u32,
}
/// The pages of one span, those from `from` until `to` to look for functions on. The others are
/// there because functions may go on.
#[derive(Clone, Copy)]
struct Part {
    span: Span,
    from: u32,
    to: u32,
}
/// A part goes no further than to a multiple of this many pages, and that many come with it.
const PART: u32 = 256;
const MORE: u32 = 16;

/// A function and the pages that it has code from: how far they are from its first one, and
/// which they are.
pub(crate) type Pages = Vec<(u32, u32)>;

#[derive(Default)]
pub(crate) struct Ahead {
    key: Vec<u32>,
    pages: Vec<Page>,
    by_hash: BTreeMap<u64, u32>,
    /// Where they have been seen: the disk and the number of the page there.
    places: BTreeMap<(u32, u32), u32>,
    /// The functions, by how many came before them.
    pub units: Vec<Pages>,
    /// What to read, the last one next.
    parts: Vec<Part>,
    /// What has been read, and where functions start that are still to be compiled: the
    /// number of the page, and the halfword. The last one is next. After those come hot blocks
    /// for which nobody knows where the function starts.
    bytes: Vec<u8>,
    span: Option<Span>,
    /// Which page of the profile each of them is.
    known: Vec<Option<u32>>,
    todo: Vec<(u32, u16)>,
    /// How many of `todo` are such blocks.
    blocks: usize,
}

impl Ahead {
    /// With a random `key` of [`KEY`] bytes. `disks` are the names of those there are.
    pub fn new(key: &[u8], disks: &[&str], profile: &Profile) -> Ahead {
        let mut parts = vec![];
        for (name, pages) in &profile.places {
            let Some(disk) = disks.iter().position(|d| d == name) else { continue };
            let there = |p: &u32| pages.binary_search(p).is_ok();
            for some in pages.chunk_by(|a, b| a / PART == b / PART) {
                let (from, to) = (some[0], some[some.len() - 1] + 1);
                // Others only if they are read anyway.
                let first = (from.saturating_sub(MORE)..from).rev().take_while(there).last().unwrap_or(from);
                let last = (to..to + MORE).take_while(there).last().map_or(to, |p| p + 1);
                parts.push(Part { span: Span { disk: disk as u32, first, count: last - first }, from, to });
            }
        }
        parts.reverse();
        let key = key.chunks_exact(4).map(|k| u32::from_le_bytes(k.try_into().unwrap())).collect();
        Ahead { key, parts, ..Ahead::default() }
    }
    /// The bytes that it wants next.
    pub fn next(&self) -> Option<Span> {
        self.parts.last().map(|p| p.span)
    }
    /// Takes them, or skips them if there are not as many.
    pub fn put(&mut self, bytes: &[u8], profile: &Profile) {
        let Some(Part { span, from, to }) = self.parts.pop() else { return };
        (self.span, self.todo) = (None, vec![]);
        if bytes.len() != span.count as usize * PAGE {
            return;
        }
        self.bytes = bytes.to_vec();
        self.span = Some(span);
        self.known = bytes.chunks_exact(PAGE).map(|b| profile.find(b)).collect();
        let (mut functions, mut blocks) = (vec![], vec![]);
        for p in (from..to).rev() {
            let Some(k) = self.known[(p - span.first) as usize] else { continue };
            for &(at, warm) in profile.blocks(k).iter().rev() {
                match warm {
                    Warm { function: true, .. } => functions.push((p, at)),
                    Warm { hot: true, .. } => blocks.push((p, at)),
                    _ => {}
                }
            }
        }
        self.blocks = blocks.len();
        self.todo = [blocks, functions].concat();
    }
    /// The next place to compile a function from, unless there is one that has it already: the
    /// number of the page, and how far it is from there.
    pub fn take(&mut self) -> Option<(u32, u32)> {
        loop {
            let (page, at) = self.todo.pop()?;
            let off = at as u32 * 2;
            let there = self.places.get(&(self.span?.disk, page)).map(|&p| self.entry(p, off));
            let done = match there {
                Some((entry, _)) if self.todo.len() >= self.blocks => entry.is_some_and(|c| c.entry == 0),
                Some((_, inside)) => inside,
                None => false,
            };
            if !done {
                return Some((page, off));
            }
        }
    }
    pub fn is_done(&self) -> bool {
        self.todo.is_empty()
    }
    /// Which of the pages that have been read is the one with a number on their disk.
    fn index(&self, page: u32) -> Option<usize> {
        let s = self.span?;
        page.checked_sub(s.first).filter(|&i| i < s.count).map(|i| i as usize)
    }
    fn at(&self, page: u32) -> Option<&[u8]> {
        Some(&self.bytes[self.index(page)? * PAGE..][..PAGE])
    }

    /// The function that starts on a page of the present disk, if there is one.
    pub fn function(&self, page: u32, off: u32) -> Option<u32> {
        let at = self.places.get(&(self.span?.disk, page))?;
        let c = self.pages[*at as usize].entries.get(&half(off))?;
        (c.entry == 0).then_some(c.func)
    }
    /// The number of a page of the present disk that a function has code from.
    pub fn page(&mut self, page: u32) -> u32 {
        let bytes = self.at(page).expect("its code has been read");
        let (h, print) = (hash(bytes), print(&self.key, bytes));
        let new = self.pages.len() as u32;
        // Of two with the same hash, nobody would find the second.
        let at = *self.by_hash.entry(h).or_insert(new);
        let same = at != new && self.pages[at as usize].print == print;
        if !same {
            self.pages.push(Page { print, entries: BTreeMap::new(), inside: BTreeSet::new() });
        }
        let at = if same { at } else { new };
        self.places.insert((self.span.expect("it is there").disk, page), at);
        at
    }
    /// A block on a page enters a function. Where there are two, the start of one counts.
    pub fn enters(&mut self, page: u32, off: u32, code: Compiled) {
        let entries = &mut self.pages[page as usize].entries;
        if code.entry == 0 || !entries.contains_key(&half(off)) {
            entries.insert(half(off), code);
        }
    }
    pub fn has(&mut self, page: u32, off: u32) {
        self.pages[page as usize].inside.insert(half(off));
    }
    /// Nobody enters this function any more: its pages do not come together. It has none then.
    pub fn leave(&mut self, n: usize, func: u32) {
        self.units[n].clear();
        for p in &mut self.pages {
            p.entries.retain(|_, c| c.func != func);
        }
    }

    /// Which page this is.
    pub fn find(&self, hash: u64, bytes: &[u8]) -> Option<u32> {
        let at = *self.by_hash.get(&hash)?;
        (print(&self.key, bytes) == self.pages[at as usize].print).then_some(at)
    }
    /// How the block at an address on a page enters a function, and whether it is in one.
    pub fn entry(&self, page: u32, pc: u32) -> (Option<Compiled>, bool) {
        let p = &self.pages[page as usize];
        (p.entries.get(&half(pc)).copied(), p.inside.contains(&half(pc)))
    }
}
fn half(off: u32) -> u16 {
    ((off & 0xfff) >> 1) as u16
}

/// The number of the page that is so far from the start of another one.
pub(crate) fn page_at(page: u32, off: u32) -> u32 {
    page.wrapping_add((off as i32 >> 12) as u32)
}

/// Code on the present disk, by how far it is from a page there.
pub(crate) struct OnDisk<'a> {
    pub ahead: &'a Ahead,
    pub profile: &'a Profile,
    pub rvc: &'a rvc::Table,
    pub page: u32,
}
impl OnDisk<'_> {
    fn half(&self, off: u32) -> Option<u32> {
        let b = &self.ahead.at(page_at(self.page, off))?[(off & 0xfff) as usize..];
        Some(u16::from_le_bytes([b[0], b[1]]) as u32)
    }
    fn known(&self, off: u32) -> Option<u32> {
        self.ahead.known[self.ahead.index(page_at(self.page, off))?]
    }
    /// Whether the block there is worth compiling.
    pub fn hot(&self, off: u32) -> bool {
        self.known(off).and_then(|k| self.profile.block(k, off)).is_some_and(|w| w.hot)
    }
}
impl Source for OnDisk<'_> {
    fn op(&self, off: u32) -> Option<Op> {
        let lo = self.half(off)?;
        // As in Cpu::decode16, in capability mode.
        if lo & 3 != 3 {
            return Some(decode(self.rvc.expand(lo as u16, true), false, true).compressed());
        }
        Some(decode(self.half(off.wrapping_add(2))? << 16 | lo, false, true))
    }
    fn warm(&self, off: u32) -> bool {
        self.known(off).is_some_and(|k| self.profile.block(k, off).is_some())
    }
    fn called(&self, off: u32) -> bool {
        self.known(off).and_then(|k| self.profile.block(k, off)).is_some_and(|w| w.function)
    }
    fn targets(&self, off: u32) -> Vec<u32> {
        let list = self.known(off).map_or(&[][..], |k| self.profile.jump(k, off));
        list.iter().map(|&by| off.wrapping_add(by as u32)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile;

    /// Something else on a page that has the same hash. Each step of that can be undone.
    fn twin(page: &[u8]) -> Vec<u8> {
        let mut other = page.to_vec();
        other[0] ^= 1;
        let last = PAGE - 8;
        let word = |b: &[u8]| u64::from_le_bytes(b[last..].try_into().unwrap());
        // What the hash is before the last word goes in, which is xored to it.
        let state = |b: &[u8]| hash(&b[..last]);
        let w = word(page) ^ state(page) ^ state(&other);
        other[last..].copy_from_slice(&w.to_le_bytes());
        other
    }

    #[test]
    fn takes_no_other_page_with_the_same_hash() {
        let page: Vec<u8> = (0..PAGE).map(|i| (i * 7 >> 3) as u8).collect();
        let other = twin(&page);
        assert!(page != other && hash(&page) == hash(&other));
        let mut p = Profile::default();
        let warm = Warm { function: true, hot: true };
        p.add(hash(&page), profile::Page { blocks: vec![(8, warm)], jumps: vec![] });
        p.look_at("a", &[&page[..], &[1; PAGE]].concat());
        let key: Vec<u8> = (0..KEY).map(|i| (i * i >> 5) as u8).collect();
        let mut a = Ahead::new(&key, &["b", "a"], &p);
        assert_eq!(a.next(), Some(Span { disk: 1, first: 0, count: 1 }));
        a.put(&page, &p);
        assert_eq!((a.take(), a.take(), a.next()), (Some((0, 16)), None, None));
        let n = a.page(0);
        assert_eq!((a.find(hash(&page), &page), a.find(hash(&other), &other)), (Some(n), None));
    }

    #[test]
    fn reads_what_goes_on_too() {
        let mut p = Profile::default();
        p.places.push(("a".into(), vec![1, 254, 255, 256, 257, 300, 1000]));
        let a = Ahead::new(&[0; KEY], &["a"], &p);
        let parts: Vec<_> = a.parts.iter().rev().map(|p| (p.span.first, p.span.count, p.from, p.to)).collect();
        assert_eq!(parts, [(1, 257, 1, 256), (254, 47, 256, 301), (1000, 1, 1000, 1001)]);
    }
}
