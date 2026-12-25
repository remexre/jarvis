//! The Sail model, loaded from a shared library built by scripts/build-sail.sh.

use crate::state::RAM_BASE;
use std::ffi::{c_char, c_int, c_void, CStr, CString};

extern "C" {
    fn dlopen(path: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}
const RTLD_LAZY: c_int = 1;
const BLOCK: usize = 16 << 20;

/// The model keeps its state in globals, so there is one per process.
pub struct Oracle {
    set: unsafe extern "C" fn(*const u32),
    get: unsafe extern "C" fn(*mut u32),
    step: unsafe extern "C" fn() -> c_int,
    ram: unsafe extern "C" fn(u32) -> *mut u8,
    tags: *mut u8,
    size: usize,
    words: usize,
    trace: *mut bool,
}

impl Oracle {
    pub fn load(path: &str, ram_size: u32) -> Result<Oracle, String> {
        assert!(ram_size <= 128 << 20);
        let cpath = CString::new(path).unwrap();
        // SAFETY: the library is the one built from crates/cosim/sail, whose
        // oracle.h declares exactly these symbols and types.
        unsafe {
            let lib = dlopen(cpath.as_ptr(), RTLD_LAZY);
            if lib.is_null() {
                return Err(CStr::from_ptr(dlerror()).to_string_lossy().into_owned());
            }
            let sym = |name: &CStr| -> Result<*mut c_void, String> {
                let p = dlsym(lib, name.as_ptr());
                if p.is_null() { Err(format!("{name:?} missing from {path}")) } else { Ok(p) }
            };
            type Init = unsafe extern "C" fn(*const c_char, u32) -> c_int;
            type Words = unsafe extern "C" fn() -> u32;
            type Ptr = unsafe extern "C" fn() -> *mut u8;
            let init: Init = std::mem::transmute(sym(c"oracle_init")?);
            let words: Words = std::mem::transmute(sym(c"oracle_state_words")?);
            let tags: Ptr = std::mem::transmute(sym(c"oracle_tags")?);
            let config = CString::new(include_str!("../sail/rv32y.json")).unwrap();
            if init(config.as_ptr(), ram_size) != 0 {
                return Err("the Sail model rejected sail/rv32y.json".into());
            }
            Ok(Oracle {
                set: std::mem::transmute(sym(c"oracle_set")?),
                get: std::mem::transmute(sym(c"oracle_get")?),
                step: std::mem::transmute(sym(c"oracle_step")?),
                trace: sym(c"oracle_trace")? as *mut bool,
                ram: std::mem::transmute(sym(c"oracle_ram")?),
                tags: tags(),
                size: ram_size as usize,
                words: words() as usize,
            })
        }
    }

    pub fn words(&self) -> usize {
        self.words
    }
    pub fn trace(&mut self, on: bool) {
        // SAFETY: points at the library's global.
        unsafe { *self.trace = on }
    }
    pub fn set(&mut self, state: &[u32]) {
        assert_eq!(state.len(), self.words);
        // SAFETY: reads exactly `words` words.
        unsafe { (self.set)(state.as_ptr()) }
    }
    pub fn get(&mut self, state: &mut [u32]) {
        assert_eq!(state.len(), self.words);
        // SAFETY: writes exactly `words` words.
        unsafe { (self.get)(state.as_mut_ptr()) }
    }
    /// One instruction or trap, then one clock tick. False if the model threw.
    pub fn step(&mut self) -> bool {
        // SAFETY: the model was initialised in `load`.
        unsafe { (self.step)() == 0 }
    }
    /// RAM in pieces of up to 16 MiB, the size of the model's own blocks.
    pub fn ram(&mut self) -> Vec<&mut [u8]> {
        let mut out = vec![];
        for off in (0..self.size).step_by(BLOCK) {
            // SAFETY: RAM starts at a block boundary, and the model never
            // moves or frees a block.
            out.push(unsafe {
                let p = (self.ram)(RAM_BASE + off as u32);
                std::slice::from_raw_parts_mut(p, BLOCK.min(self.size - off))
            });
        }
        out
    }
    /// One byte (0 or 1) per 8-byte granule of RAM.
    pub fn tags(&mut self) -> &mut [u8] {
        // SAFETY: a tag block covers 128 MiB, and `load` checked the size.
        unsafe { std::slice::from_raw_parts_mut(self.tags, self.size / 8) }
    }
}
