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

/// Wipes every block, then hands it to `A`. Generic so a test can put an
/// allocator under it that checks what reaches the free.
pub(crate) struct ZeroingAlloc<A = System>(A);

#[global_allocator]
pub(crate) static GLOBAL: ZeroingAlloc = ZeroingAlloc(System);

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

// SAFETY: every request goes to the inner allocator, which upholds the
// `GlobalAlloc` contract. `dealloc` only writes inside the block before
// freeing it, and `realloc` is the trait's default, built on these three.
unsafe impl<A: GlobalAlloc> GlobalAlloc for ZeroingAlloc<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds `alloc`'s contract (a non-zero size).
        unsafe { self.0.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as in `alloc`.
        unsafe { self.0.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller promises `ptr` came from this allocator with
        // `layout`, so it is valid for `layout.size()` bytes until it is
        // freed, and the inner allocator made it, so it frees it.
        unsafe {
            wipe(ptr, layout.size());
            self.0.dealloc(ptr, layout);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// Takes blocks from `System`, and at the free records whether every
    /// byte was already zero.
    #[derive(Default)]
    struct Inspecting {
        zeroed_at_free: Cell<Option<bool>>,
    }

    // SAFETY: every request goes to `System`; `dealloc` only reads the
    // block before freeing it.
    unsafe impl GlobalAlloc for Inspecting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: the caller upholds `alloc`'s contract.
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: `ptr` is valid for `layout.size()` bytes until the
            // free below, which `System`, its maker, does.
            unsafe {
                let bytes = std::slice::from_raw_parts(ptr, layout.size());
                self.zeroed_at_free
                    .set(Some(bytes.iter().all(|&byte| byte == 0)));
                System.dealloc(ptr, layout);
            }
        }
    }

    /// Fails if `dealloc` ever frees before it wipes, or skips the wipe.
    #[test]
    fn a_block_is_zeroed_before_the_inner_allocator_frees_it() {
        let alloc = ZeroingAlloc(Inspecting::default());
        let layout = Layout::array::<u8>(64).unwrap();
        // SAFETY: `layout` has a non-zero size; the block is checked for
        // null, used only within its 64 bytes, and freed once with `layout`.
        unsafe {
            let ptr = alloc.alloc(layout);
            assert!(!ptr.is_null());
            ptr.write_bytes(0xAB, layout.size());

            alloc.dealloc(ptr, layout);
        }

        assert_eq!(alloc.0.zeroed_at_free.get(), Some(true));
    }
}
