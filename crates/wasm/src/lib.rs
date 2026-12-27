//! A plain C-ABI surface over [`jarvis_core`], for JavaScript to call without
//! generated bindings. web/jarvis/hart.js wraps it.
//!
//! Every function takes the handle that `jarvis_create` returned. Pointers are
//! offsets into this module's linear memory.
#![allow(clippy::missing_safety_doc)]
#![cfg(target_family = "wasm")]

use jarvis_core::boot::{self, Linux};
use jarvis_core::jsport::{Event, WINDOW};
use jarvis_core::jit::{Pace, KEY};
use jarvis_core::profile::Profile;
use jarvis_core::{elf, Board, Config, Cpu};

mod jit;
mod memory;

pub struct Machine {
    cpu: Cpu<Board>,
    /// Offset in RAM of the riscv-tests `tohost` word, if the image has one.
    tohost: Option<usize>,
    /// The last 9P message taken.
    message: Vec<u8>,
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
    Box::into_raw(Box::new(Machine { cpu, tohost: None, message: vec![] }))
}
/// A machine about to boot Linux: OpenSBI's fw_dynamic.bin, a RISC-V Image, a
/// cpio archive (or nothing), and UTF-8 boot arguments. Null if they do not
/// fit in RAM or the kernel is not an Image. `seed` is for the guest's random numbers. `js` adds a JavaScript port, which
/// the host then has to serve. `disks` is text, with a line for each disk: its
/// size in sectors of 512 bytes, a space, and its name. `mounts` is the same for file
/// systems, with their tags. `cols` and `rows` add a virtio console of that size,
/// unless they are 0.
#[no_mangle]
pub unsafe extern "C" fn jarvis_create_linux(
    ram_mib: u32,
    firmware: *const u8,
    firmware_len: usize,
    kernel: *const u8,
    kernel_len: usize,
    initrd: *const u8,
    initrd_len: usize,
    args: *const u8,
    args_len: usize,
    js: bool,
    seed: *const [u8; 32],
    disks: *const u8,
    disks_len: usize,
    mounts: *const u8,
    mounts_len: usize,
    cols: u16,
    rows: u16,
) -> *mut Machine {
    let bytes = |p, n| std::slice::from_raw_parts(p, n);
    let text = |p, n| std::str::from_utf8(bytes(p, n));
    let (Ok(bootargs), Ok(disks), Ok(mounts)) =
        (text(args, args_len), text(disks, disks_len), text(mounts, mounts_len))
    else {
        return std::ptr::null_mut();
    };
    let disks: Vec<(&str, u32)> = disks
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter_map(|(sectors, name)| Some((name, sectors.parse().ok()?)))
        .collect();
    let mounts: Vec<&str> = mounts.lines().collect();
    let image = Linux {
        firmware: bytes(firmware, firmware_len),
        kernel: bytes(kernel, kernel_len),
        initrd: bytes(initrd, initrd_len),
        bootargs,
        js,
        seed: *seed,
        disks: &disks,
        mounts: &mounts,
        console: (cols != 0 && rows != 0).then_some((cols, rows)),
    };
    match boot::linux(ram_mib.clamp(1, 2047) << 20, Config::default(), &image) {
        Ok(cpu) => Box::into_raw(Box::new(Machine { cpu, tohost: None, message: vec![] })),
        Err(_) => std::ptr::null_mut(),
    }
}
#[no_mangle]
pub unsafe extern "C" fn jarvis_destroy(h: *mut Machine) {
    drop(Box::from_raw(h));
}

/// Compile code that has taken `after` steps to WebAssembly, unless the host does not allow
/// that. There is room for `funcs` functions. `profile` has code that gets compiled sooner,
/// see crates/core/src/profile.rs, or is anything else. Another call replaces all this. Only
/// one machine can have this at a time. Returns whether it is on.
#[no_mangle]
pub unsafe extern "C" fn jarvis_jit(
    h: *mut Machine,
    after: u32,
    funcs: u32,
    profile: *const u8,
    profile_len: usize,
) -> bool {
    let profile = Profile::read(std::slice::from_raw_parts(profile, profile_len));
    jit::start(&mut m(h).cpu, Pace::new(after), funcs, profile.unwrap_or_default())
}

/// After `jarvis_jit`: allow some of what is in the profile to be compiled before it runs.
/// `disks` is as for `jarvis_create_linux`, and `key` is random.
#[no_mangle]
pub unsafe extern "C" fn jarvis_ahead(h: *mut Machine, key: *const [u8; KEY], disks: *const u8, disks_len: usize) {
    let disks = std::str::from_utf8(std::slice::from_raw_parts(disks, disks_len)).unwrap_or_default();
    let names: Vec<&str> = disks.lines().filter_map(|l| Some(l.split_once(' ')?.1)).collect();
    m(h).cpu.compile_ahead(&*key, &names);
}
/// How much `key` is.
#[no_mangle]
pub extern "C" fn jarvis_ahead_key() -> usize {
    KEY
}
/// The next pages that are wanted for that, of 4 KiB: which disk, the number of the first, and
/// how many. Returns false if there are none.
#[no_mangle]
pub unsafe extern "C" fn jarvis_ahead_next(h: *mut Machine, out: *mut [u32; 3]) -> bool {
    let next = m(h).cpu.next_ahead();
    if let Some(s) = next {
        *out = [s.disk, s.first, s.count];
    }
    next.is_some()
}
/// Those pages, or nothing to skip them.
#[no_mangle]
pub unsafe extern "C" fn jarvis_ahead_read(h: *mut Machine, bytes: *const u8, len: usize) {
    m(h).cpu.read_ahead(std::slice::from_raw_parts(bytes, len));
}
/// Compile up to `most` functions of what has been read. Returns whether there are more.
#[no_mangle]
pub unsafe extern "C" fn jarvis_ahead_compile(h: *mut Machine, most: usize) -> bool {
    m(h).cpu.compile_some_ahead::<jit::Compiled>(most)
}

/// How many functions that has been.
#[no_mangle]
pub unsafe extern "C" fn jarvis_ahead_count(h: *mut Machine) -> usize {
    m(h).cpu.functions_ahead()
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
/// is waiting for an interrupt, the machine powered off, or the JavaScript port
/// has an event.
#[no_mangle]
pub unsafe extern "C" fn jarvis_run(h: *mut Machine, steps: u32) -> u32 {
    let m = m(h);
    let mut done = 0;
    // Short slices, so that a power-off takes effect promptly.
    while done < steps && jarvis_exit_code(m) < 0 {
        let n = (steps - done).min(100_000);
        let ran = m.cpu.run_on::<jit::Compiled>(n);
        done += ran;
        if ran < n {
            break;
        }
    }
    done
}

/// Run with a clock that counts steps: see `Cpu::run_counted`.
#[no_mangle]
pub unsafe extern "C" fn jarvis_run_counted(h: *mut Machine, steps: u32) -> u32 {
    m(h).cpu.run_counted_on::<jit::Compiled>(steps)
}

/// Ticks until the next enabled timer interrupt, at most `u32::MAX`. While the
/// hart is idle, the host can sleep that long or until there is input.
#[no_mangle]
pub unsafe extern "C" fn jarvis_idle_ticks(h: *mut Machine) -> u32 {
    let cpu = &m(h).cpu;
    let due = cpu.next_timer().unwrap_or(u64::MAX);
    due.saturating_sub(cpu.bus.clint.mtime).min(u32::MAX as u64) as u32
}

/// Low and high halves of a hash of guest RAM.
#[no_mangle]
pub unsafe extern "C" fn jarvis_ram_hash(h: *mut Machine, high: u32) -> u32 {
    (boot::ram_hash(&m(h).cpu) >> (32 * (high & 1))) as u32
}

/// Advance the platform timer (`mtime`), in ticks of 100 ns.
#[no_mangle]
pub unsafe extern "C" fn jarvis_set_time(h: *mut Machine, lo: u32, hi: u32) {
    let m = m(h);
    m.cpu.bus.clint.mtime = lo as u64 | (hi as u64) << 32;
    m.cpu.update_irqs();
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
    let bus = &mut m(h).cpu.bus;
    let out = match &mut bus.console {
        Some(c) if bus.uart.tx.is_empty() => &mut c.tx,
        _ => &mut bus.uart.tx,
    };
    let n = len.min(out.len());
    std::slice::from_raw_parts_mut(ptr, n).copy_from_slice(&out[..n]);
    out.drain(..n);
    n
}
/// Queue console input.
#[no_mangle]
pub unsafe extern "C" fn jarvis_console_write(h: *mut Machine, ptr: *const u8, len: usize) {
    let m = m(h);
    m.cpu.bus.type_in(std::slice::from_raw_parts(ptr, len));
    m.cpu.update_irqs();
}

/// Change the size of the virtio console, if there is one.
#[no_mangle]
pub unsafe extern "C" fn jarvis_console_resize(h: *mut Machine, cols: u16, rows: u16) {
    let m = m(h);
    m.cpu.bus.resize_console(cols, rows);
    m.cpu.update_irqs();
}

/// The next event of the JavaScript port, or -1: the channel, plus 256 times 0
/// for a close, 1 for an open, or 2 and up for a ring with a code from 1.
#[no_mangle]
pub unsafe extern "C" fn jarvis_js_event(h: *mut Machine) -> i32 {
    let Some((ch, e)) = m(h).cpu.bus.js.as_mut().and_then(|js| js.next_event()) else { return -1 };
    let what = match e {
        Event::Close => 0,
        Event::Open => 1,
        Event::Ring(code) => 1 + code as i32,
    };
    ch as i32 | what << 8
}
/// The window of an open channel, `jarvis_js_window_size` bytes, or null.
#[no_mangle]
pub unsafe extern "C" fn jarvis_js_window(h: *mut Machine, ch: usize) -> *mut u8 {
    let ram = &mut m(h).cpu.bus;
    let at = ram.js.as_ref().and_then(|js| js.window(ch)).and_then(|pa| ram.ram.offset(pa, WINDOW));
    at.map_or(std::ptr::null_mut(), |off| ram.ram.bytes[off..].as_mut_ptr())
}
#[no_mangle]
pub extern "C" fn jarvis_js_window_size() -> u32 {
    WINDOW
}
/// Interrupt the guest for a channel, whose window the host has written `len`
/// bytes of, at `off`.
#[no_mangle]
pub unsafe extern "C" fn jarvis_js_raise(h: *mut Machine, ch: usize, off: u32, len: u32) {
    let m = m(h);
    m.cpu.bus.js_raise(ch, off, len);
    m.cpu.update_irqs();
}

/// What the guest wants next from a disk. Returns the request's number, or 0 if
/// there is none; `at` gets the disk's number, the offset in bytes, as two words, and
/// the length.
#[no_mangle]
pub unsafe extern "C" fn jarvis_disk_request(h: *mut Machine, at: *mut u32) -> u32 {
    let Some((n, r)) = m(h).cpu.bus.disk_request() else { return 0 };
    let words = [n as u32, r.offset as u32, (r.offset >> 32) as u32, r.len];
    std::ptr::copy_nonoverlapping(words.as_ptr(), at, 4);
    r.id
}
/// Answer a request with its bytes, or with none if they cannot be had.
#[no_mangle]
pub unsafe extern "C" fn jarvis_disk_complete(
    h: *mut Machine,
    disk: usize,
    id: u32,
    ptr: *const u8,
    len: usize,
) {
    let m = m(h);
    m.cpu.bus.disk_complete(disk, id, std::slice::from_raw_parts(ptr, len));
    m.cpu.update_irqs();
}

/// The guest's next message to a file system. Returns the request's number, or 0 if
/// there is none; `at` gets the file system's number, and the message's address and
/// length. The message is there until the next call.
#[no_mangle]
pub unsafe extern "C" fn jarvis_p9_request(h: *mut Machine, at: *mut u32) -> u32 {
    let m = m(h);
    let Some((n, r)) = m.cpu.bus.p9_request() else { return 0 };
    m.message = r.message;
    let words = [n as u32, m.message.as_ptr() as u32, m.message.len() as u32];
    std::ptr::copy_nonoverlapping(words.as_ptr(), at, 3);
    r.id
}
/// Answer one.
#[no_mangle]
pub unsafe extern "C" fn jarvis_p9_complete(
    h: *mut Machine,
    mount: usize,
    id: u32,
    ptr: *const u8,
    len: usize,
) {
    let m = m(h);
    m.cpu.bus.p9_complete(mount, id, std::slice::from_raw_parts(ptr, len));
    m.cpu.update_irqs();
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
