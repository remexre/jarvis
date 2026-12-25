//! The architectural state vector shared with sail/oracle.cpp.

use jarvis_core::{Board, Bus, Cap, Clint, Cpu, Priv, Ram};

pub const RAM_BASE: u32 = 0x8000_0000;

/// Physical memory for lockstep runs: RAM and nothing else, with the timer
/// registers reachable only by the harness.
pub struct TestBus {
    pub ram: Ram,
    pub clint: Clint,
    /// Pages holding page tables, relative to RAM; writes set `pt_written`.
    pub pt_pages: std::ops::Range<u32>,
    pub pt_written: bool,
}

impl TestBus {
    pub fn new(size: u32) -> Self {
        TestBus {
            ram: Ram::new(RAM_BASE, size),
            clint: Clint::default(),
            pt_pages: 0..0,
            pt_written: false,
        }
    }
    fn note(&mut self, pa: u32) {
        self.pt_written |= self.pt_pages.contains(&(pa.wrapping_sub(RAM_BASE) >> 12));
    }
}

impl Bus for TestBus {
    fn fetch16(&mut self, pa: u32) -> Option<u16> {
        self.ram.offset(pa, 2).map(|o| self.ram.load(o, 2) as u16)
    }
    fn load(&mut self, pa: u32, size: u32) -> Option<u32> {
        self.ram.offset(pa, size).map(|o| self.ram.load(o, size))
    }
    fn store(&mut self, pa: u32, size: u32, val: u32) -> Option<bool> {
        let o = self.ram.offset(pa, size)?;
        self.note(pa);
        Some(self.ram.store(o, size, val))
    }
    fn load_cap(&mut self, pa: u32) -> Option<(u64, bool)> {
        self.ram.offset(pa, 8).map(|o| self.ram.load_cap(o))
    }
    fn store_cap(&mut self, pa: u32, bits: u64, tag: bool) -> Option<bool> {
        let o = self.ram.offset(pa, 8)?;
        self.note(pa);
        Some(self.ram.store_cap(o, bits, tag))
    }
    fn watch_code(&mut self, pa: u32) {
        self.ram.watch(pa);
    }
    fn changed_code(&mut self) -> Option<u32> {
        self.ram.changed()
    }
    fn is_ram(&self, pa: u32) -> bool {
        self.ram.offset(pa, 1).is_some()
    }
    fn time(&self) -> u64 {
        self.clint.mtime
    }
    fn timer_irqs(&self) -> (bool, bool) {
        (self.clint.mtime >= self.clint.mtimecmp, self.clint.msip)
    }
}

/// A bus whose timer registers are part of the compared state.
pub trait Timed: Bus {
    fn clint(&mut self) -> &mut Clint;
}
impl Timed for TestBus {
    fn clint(&mut self) -> &mut Clint {
        &mut self.clint
    }
}
impl Timed for Board {
    fn clint(&mut self) -> &mut Clint {
        &mut self.clint
    }
}

pub trait Visit {
    fn name(&mut self, _n: &str) {}
    fn w(&mut self, r: &mut u32);
    fn d(&mut self, r: &mut u64) {
        let (mut lo, mut hi) = (*r as u32, (*r >> 32) as u32);
        self.w(&mut lo);
        self.w(&mut hi);
        *r = lo as u64 | (hi as u64) << 32;
    }
    fn c(&mut self, r: &mut Cap) {
        let mut t = r.tag as u32;
        self.w(&mut r.addr);
        self.w(&mut r.meta);
        self.w(&mut t);
        r.tag = t != 0;
    }
}

pub fn visit<B: Timed>(cpu: &mut Cpu<B>, v: &mut impl Visit) {
    macro_rules! f {
        ($m:ident $n:literal $r:expr) => {{
            v.name($n);
            v.$m(&mut $r)
        }};
    }
    for i in 1..32 {
        v.name(&format!("x{i}"));
        v.c(&mut cpu.x[i]);
    }
    f!(c "pcc" cpu.pcc);
    let mut p = cpu.prv as u32;
    f!(w "priv" p);
    cpu.prv = Priv::from_bits(p);
    let mut status = cpu.csr.mstatus as u64;
    f!(d "mstatus" status);
    cpu.csr.mstatus = status as u32;
    f!(d "medeleg" cpu.csr.medeleg);
    f!(w "mideleg" cpu.csr.mideleg);
    f!(w "mie" cpu.csr.mie);
    // The model has one SEIP bit, so it holds the external line too.
    let mut mip = cpu.mip();
    f!(w "mip" mip);
    f!(c "mtvec" cpu.csr.mtvec);
    f!(c "mscratch" cpu.csr.mscratch);
    f!(c "mepc" cpu.csr.mepc);
    f!(w "mcause" cpu.csr.mcause);
    f!(w "mtval" cpu.csr.mtval);
    f!(c "mtidc" cpu.csr.mtidc);
    f!(w "menvcfg" cpu.csr.menvcfg);
    f!(w "menvcfgh" cpu.csr.menvcfgh);
    f!(w "mcounteren" cpu.csr.mcounteren);
    f!(w "mcountinhibit" cpu.csr.mcountinhibit);
    f!(d "mcycle" cpu.csr.mcycle);
    f!(d "minstret" cpu.csr.minstret);
    f!(c "stvec" cpu.csr.stvec);
    f!(c "sscratch" cpu.csr.sscratch);
    f!(c "sepc" cpu.csr.sepc);
    f!(w "scause" cpu.csr.scause);
    f!(w "stval" cpu.csr.stval);
    f!(c "stidc" cpu.csr.stidc);
    f!(w "senvcfg" cpu.csr.senvcfg);
    f!(w "scounteren" cpu.csr.scounteren);
    f!(w "satp" cpu.csr.satp);
    f!(d "stimecmp" cpu.csr.stimecmp);
    f!(c "utidc" cpu.csr.utidc);
    f!(c "ddc" cpu.csr.ddc);
    f!(d "mtime" cpu.bus.clint().mtime);
    f!(d "mtimecmp" cpu.bus.clint().mtimecmp);
    let mut valid = cpu.reservation.is_some() as u32;
    let mut addr = cpu.reservation.unwrap_or(0);
    f!(w "reservation.valid" valid);
    f!(w "reservation.addr" addr);
    cpu.reservation = (valid != 0).then_some(addr);
}

struct Get<'a>(&'a mut Vec<u32>);
impl Visit for Get<'_> {
    fn w(&mut self, r: &mut u32) {
        self.0.push(*r);
    }
}

/// Serialise the core's state into `out`.
pub fn get<B: Timed>(cpu: &mut Cpu<B>, out: &mut Vec<u32>) {
    out.clear();
    visit(cpu, &mut Get(out));
}

struct Names(Vec<String>, String);
impl Visit for Names {
    fn name(&mut self, n: &str) {
        self.1 = n.into();
    }
    fn w(&mut self, _: &mut u32) {
        self.0.push(self.1.clone());
    }
    fn d(&mut self, _: &mut u64) {
        self.0.push(format!("{}[31:0]", self.1));
        self.0.push(format!("{}[63:32]", self.1));
    }
    fn c(&mut self, _: &mut Cap) {
        for part in ["addr", "meta", "tag"] {
            self.0.push(format!("{}.{part}", self.1));
        }
    }
}

/// What each word of the state vector is.
pub fn names<B: Timed>(cpu: &mut Cpu<B>) -> Vec<String> {
    let mut n = Names(vec![], String::new());
    visit(cpu, &mut n);
    n.0
}
