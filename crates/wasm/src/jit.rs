//! Runs what jarvis-core compiles: see crates/core/src/jit/mod.rs.
//!
//! The host instantiates the modules, through what it gives as the import `jit.load`. Those
//! put their functions into this module's table, where a function pointer is an index.

use jarvis_core::jit::{Host, Pace};
use jarvis_core::profile::Profile;
use jarvis_core::{Bus, Cpu};

#[link(wasm_import_module = "jit")]
extern "C" {
    /// Makes room for more entries in the table. Returns the number of the first, or -1 if
    /// there can be no compiled code here. `funcs` is where the entries are of the functions
    /// for modules to import.
    #[link_name = "start"]
    fn jit_start(entries: u32, funcs: *const usize, count: usize) -> i32;
    /// Instantiates the module at an address. Returns whether that worked.
    #[link_name = "load"]
    fn jit_load(ptr: *const u8, len: usize) -> bool;
}

/// Where the first entry is, and how many there are.
static mut ROOM: (u32, u32) = (0, 0);
/// The hart that has compiled code.
static mut HART: *mut () = std::ptr::null_mut();

// SAFETY of these: they are only called from inside `enter`, which has the hart to itself.
unsafe fn hart<'a, B: Bus>() -> &'a mut Cpu<B> {
    &mut *(HART as *mut Cpu<B>)
}
extern "C" fn one<B: Bus>(op: u64) -> bool {
    unsafe { hart::<B>().one(op) }
}
extern "C" fn within<B: Bus>(left: u32, how: u32) -> u32 {
    unsafe { hart::<B>().within::<Compiled>(left, how) }
}
extern "C" fn interp<B: Bus>(left: u32, until: u32, how: u32) -> u32 {
    unsafe { hart::<B>().interp::<Compiled>(left, until, how) }
}
extern "C" fn come_in<B: Bus>(func: u32, page: u32, how: u32, start: u32) -> bool {
    unsafe { hart::<B>().come_in(func, page, how, start) }
}
extern "C" fn settle_jump<B: Bus>() {
    unsafe { hart::<B>().settle_jump() }
}
extern "C" fn recall<B: Bus>(addr: u32, meta: u32, tag: bool, site: u32) -> i64 {
    unsafe { hart::<B>().recall(addr, meta, tag, site) }
}
extern "C" fn resolve<B: Bus>(addr: u32, meta: u32, tag: bool, how: u32) -> u32 {
    unsafe { hart::<B>().resolve(addr, meta, tag, how) }
}

pub struct Compiled;
impl Host for Compiled {
    #[inline(always)]
    fn table() -> u32 {
        // SAFETY: there is only one thread, and `start` is not running.
        unsafe { ROOM.0 }
    }
    #[inline(always)]
    fn enter(cpu: *mut (), func: u32, steps: u32, how: u32, page: u32) -> u32 {
        // Compiled code has the address of the hart in it. The compiler has to know that this
        // is where the functions above get it from.
        std::hint::black_box(cpu);
        // SAFETY: the core only asks for functions that a module has put there, and they have
        // this type.
        unsafe {
            let f: extern "C" fn(u32, u32, u32) -> u32 = std::mem::transmute(ROOM.0 + func);
            f(steps, how, page)
        }
    }
    fn load(module: &[u8]) -> bool {
        // SAFETY: the host only reads the bytes.
        unsafe { jit_load(module.as_ptr(), module.len()) }
    }
}

/// # Safety
/// `cpu` must not move from now on, and this module must have only one thread.
pub unsafe fn start<B: Bus>(cpu: &mut Cpu<B>, pace: Pace, funcs: u32, profile: Profile) -> bool {
    if pace.after == 0 || funcs == 0 {
        return false;
    }
    HART = cpu as *mut Cpu<B> as _;
    if ROOM.1 < funcs {
        // As jarvis_core::jit::Host::load has them.
        let list = [
            one::<B> as extern "C" fn(_) -> _ as usize,
            within::<B> as extern "C" fn(_, _) -> _ as usize,
            interp::<B> as extern "C" fn(_, _, _) -> _ as usize,
            come_in::<B> as extern "C" fn(_, _, _, _) -> _ as usize,
            settle_jump::<B> as extern "C" fn() as usize,
            recall::<B> as extern "C" fn(_, _, _, _) -> _ as usize,
            resolve::<B> as extern "C" fn(_, _, _, _) -> _ as usize,
        ];
        // There is no function 0.
        let first = jit_start(funcs + 1, list.as_ptr(), list.len());
        if first < 0 {
            return false;
        }
        ROOM = (first as u32, funcs);
    }
    cpu.compile_at(pace, funcs, profile);
    true
}
