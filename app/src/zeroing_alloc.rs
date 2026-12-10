//! The app's global allocator: every block is zeroed before it goes back to
//! the system, so a secret in a buffer a library frees without wiping it
//! (serde_json's scratch buffer, a `Vec` that grew, a dropped `String`) does
//! not stay behind in freed memory.
//!
//! `realloc` keeps the trait's default (allocate, copy, `dealloc`), so the old
//! block passes through the wipe too: `System.realloc` could move it and leave
//! the old copy unwiped.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{Ordering, compiler_fence},
};

pub(crate) struct ZeroingAlloc;

#[global_allocator]
pub(crate) static GLOBAL: ZeroingAlloc = ZeroingAlloc;

/// Zeroes `size` bytes at `ptr`. The writes are volatile, so the compiler
/// cannot drop them as dead stores before the free.
///
/// ponytail: one byte at a time, like `zeroize`; word-sized writes if frees
/// ever show up in a profile.
///
/// # Safety
///
/// `ptr` must be valid for writes of `size` bytes.
unsafe fn wipe(ptr: *mut u8, size: usize) {
    for i in 0..size {
        // SAFETY: `i < size`, and the caller promises `ptr` is valid for
        // writes of `size` bytes.
        unsafe { ptr.add(i).write_volatile(0) };
    }
    compiler_fence(Ordering::SeqCst);
}

// SAFETY: every request goes to `System`, which upholds the `GlobalAlloc`
// contract. `dealloc` only writes inside the block before freeing it, and
// `realloc` is the trait's default, built on these three.
unsafe impl GlobalAlloc for ZeroingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds `alloc`'s contract (a non-zero size).
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as in `alloc`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller promises `ptr` came from this allocator with
        // `layout`, so it is valid for `layout.size()` bytes until it is
        // freed, and `System` made it, so `System` frees it.
        unsafe {
            wipe(ptr, layout.size());
            System.dealloc(ptr, layout);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_is_zeroed_before_the_system_frees_it() {
        let layout = Layout::array::<u8>(64).unwrap();
        // SAFETY: `layout` has a non-zero size; the block is checked for
        // null, used only within its 64 bytes, and freed once with `layout`.
        unsafe {
            let ptr = ZeroingAlloc.alloc(layout);
            assert!(!ptr.is_null());
            ptr.write_bytes(0xAB, layout.size());

            wipe(ptr, layout.size());

            let bytes = std::slice::from_raw_parts(ptr, layout.size());
            assert!(bytes.iter().all(|&byte| byte == 0));
            ZeroingAlloc.dealloc(ptr, layout);
        }
    }
}
