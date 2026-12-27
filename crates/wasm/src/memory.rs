//! The usual allocator, but large blocks of zeros that come from the browser as such are not
//! written to. So a machine takes only as much memory as its guest has used of its RAM.
use std::alloc::{GlobalAlloc, Layout, System};
use std::arch::wasm32::memory_size;

struct Lazy;

#[global_allocator]
static ALLOCATOR: Lazy = Lazy;

/// What the allocator itself may have written at either end of a new block.
const EDGE: usize = 64;

// SAFETY: it is `System`, and what alloc_zeroed() returns is zero: linear memory is when it is
// added, and nobody but `System` has seen that yet.
unsafe impl GlobalAlloc for Lazy {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        System.dealloc(p, layout)
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        System.realloc(p, layout, size)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let size = layout.size();
        if size < 1 << 20 {
            return System.alloc_zeroed(layout);
        }
        let before = memory_size::<0>() << 16;
        let p = System.alloc(layout);
        if !p.is_null() {
            let old = (before + EDGE).saturating_sub(p as usize).max(EDGE);
            p.write_bytes(0, old.min(size));
            p.add(size - EDGE).write_bytes(0, EDGE);
        }
        p
    }
}
