//! A plain C-ABI surface over [`jarvis_core`], for JavaScript to call without
//! generated bindings. web/jarvis.mjs wraps it.
//!
//! Every function takes the handle that `jarvis_create` returned. Pointers are
//! offsets into this module's linear memory.
#![allow(clippy::missing_safety_doc)]

use jarvis_core::{elf, Board, Config, Cpu};

pub struct Machine {
    cpu: Cpu<Board>,
    /// Offset in RAM of the riscv-tests `tohost` word, if the image has one.
    tohost: Option<usize>,
}

/// SAFETY for all callers below: `m` is a live handle from `jarvis_create`,
/// and each (ptr, len) pair lies inside linear memory.
unsafe fn m<'a>(m: *mut Machine) -> &'a mut Machine {
    &mut *m
}

/// Scratch memory for passing bytes in and out.
#[no_mangle]
pub extern "C" fn jarvis_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()) as *mut u8
}
#[no_mangle]
pub unsafe extern "C" fn jarvis_free(ptr: *mut u8, len: usize) {
    drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)));
}

/// A machine with `ram_mib` MiB of RAM and no program.
#[no_mangle]
pub extern "C" fn jarvis_create(ram_mib: u32) -> *mut Machine {
    let ram = ram_mib.clamp(1, 2047) << 20;
    let cpu = Cpu::new(Board::new(ram), Config::default(), jarvis_core::bus::RAM_BASE);
    Box::into_raw(Box::new(Machine { cpu, tohost: None }))
}
#[no_mangle]
pub unsafe extern "C" fn jarvis_destroy(h: *mut Machine) {
    drop(Box::from_raw(h));
}

/// Load an ELF32 image and point the reset pc at it. Returns 0, or -1.
#[no_mangle]
pub unsafe extern "C" fn jarvis_load_elf(h: *mut Machine, ptr: *const u8, len: usize) -> i32 {
    let Some(image) = elf::parse(std::slice::from_raw_parts(ptr, len)) else { return -1 };
    let m = m(h);
    for (pa, data) in &image.segments {
        if m.cpu.bus.ram.write(*pa, data).is_none() {
            return -1;
        }
    }
    m.tohost = image.tohost.and_then(|a| m.cpu.bus.ram.offset(a, 4));
    m.cpu.pcc.addr = image.entry;
    m.cpu.sync();
    0
}

/// Run up to `steps` instructions. Returns how many ran; fewer means the hart
/// is waiting for an interrupt or the machine powered off.
#[no_mangle]
pub unsafe extern "C" fn jarvis_run(h: *mut Machine, steps: u32) -> u32 {
    let m = m(h);
    let mut done = 0;
    // Short slices, so that a power-off takes effect promptly.
    while done < steps && jarvis_exit_code(m) < 0 {
        let n = (steps - done).min(20_000);
        let ran = m.cpu.run(n);
        done += ran;
        if ran < n {
            break;
        }
    }
    done
}

/// Advance the platform timer (`mtime`).
#[no_mangle]
pub unsafe extern "C" fn jarvis_set_time(h: *mut Machine, lo: u32, hi: u32) {
    let m = m(h);
    m.cpu.bus.clint.mtime = lo as u64 | (hi as u64) << 32;
    m.cpu.update_timer();
}

/// -1 while running, else the code the program powered off with.
#[no_mangle]
pub unsafe extern "C" fn jarvis_exit_code(h: *mut Machine) -> i32 {
    let m = m(h);
    let tohost = m.tohost.map_or(0, |o| m.cpu.bus.ram.load(o, 4));
    match m.cpu.bus.exit {
        Some(c) => (c & 0x7fff_ffff) as i32,
        None if tohost != 0 => (tohost >> 1) as i32,
        None => -1,
    }
}

/// Move up to `len` bytes of console output to `ptr`. Returns the count.
#[no_mangle]
pub unsafe extern "C" fn jarvis_console_read(h: *mut Machine, ptr: *mut u8, len: usize) -> usize {
    let out = &mut m(h).cpu.bus.console_out;
    let n = len.min(out.len());
    std::slice::from_raw_parts_mut(ptr, n).copy_from_slice(&out[..n]);
    out.drain(..n);
    n
}
/// Queue console input.
#[no_mangle]
pub unsafe extern "C" fn jarvis_console_write(h: *mut Machine, ptr: *const u8, len: usize) {
    m(h).cpu.bus.console_in.extend(std::slice::from_raw_parts(ptr, len));
}

/// Where guest RAM starts in linear memory, and its size.
#[no_mangle]
pub unsafe extern "C" fn jarvis_ram(h: *mut Machine) -> *mut u8 {
    m(h).cpu.bus.ram.bytes.as_mut_ptr()
}
#[no_mangle]
pub unsafe extern "C" fn jarvis_ram_size(h: *mut Machine) -> usize {
    m(h).cpu.bus.ram.bytes.len()
}
