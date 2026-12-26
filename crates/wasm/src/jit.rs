//! Runs what jarvis-core compiles: see crates/core/src/jit.rs.
//!
//! The host instantiates the modules, through what it gives as the import `jit.load`, and
//! puts their functions into this module's table, where a function pointer is an index.

use jarvis_core::jit::Host;
use jarvis_core::{Bus, Cpu};

type One<B> = extern "C" fn(*mut Cpu<B>, u64) -> bool;
type ReachOf<B> = extern "C" fn(*const Cpu<B>, u32, u32) -> u64;

#[link(wasm_import_module = "jit")]
extern "C" {
    /// Makes room for more entries in the table. Returns the number of the first, or -1 if
    /// there can be no compiled code here. The functions are for modules to import.
    #[link_name = "start"]
    fn jit_start(entries: u32, one: usize, reach_of: usize) -> i32;
    /// Instantiates the module at an address, and puts its function into an entry. Returns
    /// whether that worked.
    #[link_name = "load"]
    fn jit_load(ptr: *const u8, len: usize, entry: u32) -> bool;
}

/// Where the first entry is, and how many there are.
static mut ROOM: (u32, u32) = (0, 0);

extern "C" fn one<B: Bus>(cpu: *mut Cpu<B>, op: u64) -> bool {
    // SAFETY: this is only called from inside `enter`, which has the cpu to itself.
    unsafe { (*cpu).one(op) }
}
extern "C" fn reach_of<B: Bus>(cpu: *const Cpu<B>, addr: u32, meta: u32) -> u64 {
    // SAFETY: the same.
    unsafe { (*cpu).reach_of(addr, meta) }
}
/// Code that `start` has made room for.
pub struct Compiled;
impl Host for Compiled {
    #[inline(always)]
    fn enter(func: u32, steps: u32) -> u64 {
        // SAFETY: the core only asks for functions that `load` has put there, and they have
        // this type.
        unsafe {
            let f: extern "C" fn(u32) -> u64 = std::mem::transmute(ROOM.0 + func - 1);
            f(steps)
        }
    }
    fn load(module: &[u8], func: u32) -> bool {
        // SAFETY: the host only reads the bytes.
        unsafe { jit_load(module.as_ptr(), module.len(), ROOM.0 + func - 1) }
    }
}

/// # Safety
/// `cpu` must not move from now on, and this module must have only one thread.
pub unsafe fn start<B: Bus>(cpu: &mut Cpu<B>, after: u32, funcs: u32) -> bool {
    if after == 0 || funcs == 0 {
        return false;
    }
    if ROOM.1 < funcs {
        let (one, reach_of): (One<B>, ReachOf<B>) = (one::<B>, reach_of::<B>);
        let first = jit_start(funcs, one as usize, reach_of as usize);
        if first < 0 {
            return false;
        }
        ROOM = (first as u32, funcs);
    }
    cpu.compile_after(after, funcs);
    true
}
