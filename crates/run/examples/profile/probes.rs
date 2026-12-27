//! Turns how often each instruction of a program ran into a profile that clang takes with
//! `-fprofile-sample-use`, for a program that was compiled with
//! `-fpseudo-probe-for-profiling`.
//!
//! Such a program has a list of probes: for each block and call of the source's functions,
//! wherever they were inlined to, the address it ended up at. LLVM describes the format in
//! llvm/MC/MCPseudoProbe.h. Functions go by the start of the MD5 hash of their name there.
//!
//! Where a function was inlined is only in the list if the program has line numbers, which
//! clang goes without. So the profile adds up all copies of a function, as one from an
//! instrumented program would.
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn bytes<const N: usize>(&mut self) -> [u8; N] {
        let (a, b) = self.0.split_at(N);
        self.0 = b;
        a.try_into().unwrap()
    }
    fn quad(&mut self) -> u64 {
        u64::from_le_bytes(self.bytes())
    }
    /// A LEB128 number, and how many bits it has.
    fn leb(&mut self) -> (u64, u32) {
        let (mut v, mut bits) = (0, 0);
        loop {
            let [b] = self.bytes();
            v |= ((b & 127) as u64) << bits;
            bits += 7;
            if b < 128 {
                return (v, bits);
            }
        }
    }
    fn number(&mut self) -> u64 {
        self.leb().0
    }
    fn signed(&mut self) -> i64 {
        let (v, bits) = self.leb();
        let unused = 64u32.saturating_sub(bits);
        (v << unused) as i64 >> unused
    }
}

/// A function's probes with how often they ran, and the functions that were inlined at some
/// of them.
#[derive(Default)]
struct Function {
    /// What says that the source is the same.
    hash: u64,
    total: u64,
    /// How often it was called, wherever it was not inlined.
    calls: u64,
    probes: BTreeMap<u64, u64>,
    inlined: BTreeMap<u64, Functions>,
}
type Functions = BTreeMap<String, Function>;
/// What the program says about functions: a hash of their blocks, and the name.
type Names = HashMap<u64, (u64, String)>;

impl Function {
    /// What the list has next. `at` is the address before. A function that is not inlined to
    /// another begins with its own, by the name that is among `starts`, or with that of
    /// what it is a part of.
    fn read(r: &mut Reader, at: &mut u32, starts: Option<&HashMap<u64, u32>>, names: &Names, count: &dyn Fn(u32) -> u64) -> (String, Self) {
        let guid = r.quad();
        let (hash, name) = names.get(&guid).cloned().unwrap_or_default();
        if let Some(a) = starts.and_then(|s| s.get(&guid)) {
            *at = *a;
        }
        let mut f = Function { hash, ..Default::default() };
        if starts.is_some_and(|s| s.contains_key(&guid)) {
            f.calls = count(*at);
        }
        let (probes, inlined) = (r.number(), r.number());
        for _ in 0..probes {
            let id = r.number();
            let [flags] = r.bytes();
            *at = match (flags & 0x80 != 0, flags & 0x20 != 0) {
                (true, _) => at.wrapping_add(r.signed() as u32),
                (_, false) => r.quad() as u32,
                _ => {
                    let guid = r.quad();
                    *starts.and_then(|s| s.get(&guid)).unwrap_or_else(|| panic!("no function {guid:x}"))
                }
            };
            if flags & 0x40 != 0 {
                r.number();
            }
            if flags & 0x20 == 0 {
                let n = count(*at);
                f.total += n;
                *f.probes.entry(id).or_default() += n;
            }
        }
        for _ in 0..inlined {
            let site = r.number();
            let (name, g) = Self::read(r, at, None, names, count);
            f.total += g.total;
            add(f.inlined.entry(site).or_default(), name, g);
        }
        (name, f)
    }
    fn write(&self, out: &mut String, depth: usize) {
        let pad = " ".repeat(depth);
        // Those that never ran too: what isn't there counts as unknown.
        for (id, n) in &self.probes {
            writeln!(out, "{pad}{id}: {n}").unwrap();
        }
        for (site, list) in &self.inlined {
            for (name, f) in list.iter().filter(|(_, f)| f.total > 0) {
                writeln!(out, "{pad}{site}: {name}:{}", f.total).unwrap();
                f.write(out, depth + 1);
            }
        }
        writeln!(out, "{pad}!CFGChecksum: {}", self.hash).unwrap();
    }
}

/// Adds up what is known about a function. Two that are not the same may have one name, if
/// they are static. Then this keeps the one that did more.
fn add(list: &mut Functions, name: String, f: Function) {
    match list.entry(name) {
        Entry::Vacant(e) => _ = e.insert(f),
        Entry::Occupied(mut e) if e.get().hash == f.hash => {
            let g = e.get_mut();
            g.total += f.total;
            g.calls += f.calls;
            for (id, n) in f.probes {
                *g.probes.entry(id).or_default() += n;
            }
            for (site, list) in f.inlined {
                for (name, f) in list {
                    add(g.inlined.entry(site).or_default(), name, f);
                }
            }
        }
        Entry::Occupied(mut e) => {
            if e.get().total < f.total {
                e.insert(f);
            }
        }
    }
}

/// Clang adds a number to the names of static functions, which depends on where the source
/// is. The program that the profile is for goes without.
pub fn plain(name: &str) -> &str {
    name.split(".__uniq.").next().unwrap()
}

/// The profile as text. `section` finds a section of the program by its name, and `symbols`
/// are all functions.
pub fn profile<'a>(
    section: impl Fn(&str) -> &'a [u8], symbols: impl Iterator<Item = (u32, &'a str)>, count: &dyn Fn(u32) -> u64,
) -> String {
    let starts = symbols.map(|(at, name)| (guid(name), at)).collect();
    let mut names = Names::new();
    let mut r = Reader(section(".pseudo_probe_desc"));
    while !r.0.is_empty() {
        let (guid, hash, len) = (r.quad(), r.quad(), r.number() as usize);
        let (name, rest) = r.0.split_at(len);
        r.0 = rest;
        names.insert(guid, (hash, plain(std::str::from_utf8(name).unwrap()).to_string()));
    }
    let mut functions = Functions::new();
    let (mut r, mut at) = (Reader(section(".pseudo_probe")), 0);
    while !r.0.is_empty() {
        let (name, f) = Function::read(&mut r, &mut at, Some(&starts), &names, count);
        add(&mut functions, name, f);
    }
    // Most functions are a few instructions, without a branch, or a call that is still one.
    // There is not much to say about those, as clang inlines them anyway.
    let mut list: Vec<_> = functions.iter()
        .filter(|(name, f)| f.total > 0 && !name.is_empty() && f.probes.len() > 1).collect();
    list.sort_by(|a, b| b.1.total.cmp(&a.1.total).then(a.0.cmp(b.0)));
    let mut out = String::new();
    for (name, f) in list {
        // The first probe, if it is still there, is in the function's first block.
        writeln!(out, "{name}:{}:{}", f.total, f.probes.get(&1).unwrap_or(&f.calls)).unwrap();
        f.write(&mut out, 1);
    }
    out
}

/// The first half of the MD5 hash of a name, RFC 1321.
fn guid(name: &str) -> u64 {
    const SHIFTS: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let mut h = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0x80);
    bytes.resize((bytes.len() + 8).next_multiple_of(64) - 8, 0);
    bytes.extend((name.len() as u64 * 8).to_le_bytes());
    for block in bytes.chunks(64) {
        let [mut a, mut b, mut c, mut d] = h;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => (b & c | !b & d, i),
                1 => (d & b | !d & c, 5 * i + 1),
                2 => (b ^ c ^ d, 3 * i + 5),
                _ => (c ^ (b | !d), 7 * i),
            };
            let word = u32::from_le_bytes(block[g % 16 * 4..][..4].try_into().unwrap());
            let sine = ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32;
            let sum = a.wrapping_add(f).wrapping_add(sine).wrapping_add(word);
            (a, d, c, b) = (d, c, b, b.wrapping_add(sum.rotate_left(SHIFTS[i / 16][i % 4])));
        }
        for (h, x) in h.iter_mut().zip([a, b, c, d]) {
            *h = h.wrapping_add(x);
        }
    }
    h[0] as u64 | (h[1] as u64) << 32
}
