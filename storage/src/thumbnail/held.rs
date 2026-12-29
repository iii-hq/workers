//! How much memory each thread holds.
//!
//! A decoder says how large a picture is, not what it takes to open it: 3 MB
//! of WebP, 8 x 8 pixels, make tables of 700 MB. So what a thread takes is
//! counted, and whoever feeds a decoder can stop.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    /// What another thread took and this one gave back is less here.
    static HELD: Cell<isize> = const { Cell::new(0) };
}

/// What this thread took and did not give back, in bytes. Only the difference
/// between two moments says something.
pub fn held() -> isize {
    HELD.get()
}

struct Counted;

#[global_allocator]
static COUNTED: Counted = Counted;

fn count(bytes: isize) {
    // Fails only while the thread ends, when nobody asks any more.
    let _ = HELD.try_with(|held| {
        held.set(held.get() + bytes);
        #[cfg(test)]
        peak::note(held.get());
    });
}

// SAFETY: every call goes to `System` as it came. A layout's size is at most
// `isize::MAX`, and `count` neither allocates nor panics.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size as isize - layout.size() as isize);
        unsafe { System.realloc(at, layout, size) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        count(-(layout.size() as isize));
        unsafe { System.dealloc(at, layout) }
    }
}

#[cfg(test)]
pub mod peak {
    use super::*;

    thread_local!(static PEAK: Cell<isize> = const { Cell::new(0) });

    pub fn note(held: isize) {
        let _ = PEAK.try_with(|peak| peak.set(peak.get().max(held)));
    }

    /// The most `work` held at once of what it took itself, and its answer.
    pub fn of<T>(work: impl FnOnce() -> T) -> (u64, T) {
        let before = held();
        PEAK.set(before);
        let answer = work();
        ((PEAK.get() - before) as u64, answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_taken_and_given_back_is_counted() {
        let before = held();
        let mut bytes = vec![0_u8; 1000];
        assert_eq!(held() - before, 1000);
        bytes.reserve_exact(4000);
        assert_eq!(held() - before, 5000);
        drop(bytes);
        assert_eq!(held(), before);
        let (most, _) = peak::of(|| drop(vec![1_u8; 5000]));
        assert_eq!(most, 5000);
    }
}
