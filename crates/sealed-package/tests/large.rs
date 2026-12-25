//! 200 MB pass through a few buffers. Alone in its file: it counts the memory
//! of the whole process.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{self, BufReader, Read, Seek, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use iii_sealed_package::{Kind, SecretKey, seal, sealed_size, unseal};

struct Counts;
static NOW: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system's allocator as it came.
unsafe impl GlobalAlloc for Counts {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = NOW.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        MOST.fetch_max(now, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, there: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(there, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counts = Counts;

const SIZE: u64 = 200_000_000;

/// The same bytes each time, without keeping them.
struct Made(u64);

impl Read for Made {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let size = into.len().min((SIZE - self.0) as usize);
        for (at, byte) in into[..size].iter_mut().enumerate() {
            *byte = ((self.0 + at as u64) % 251) as u8;
        }
        self.0 += size as u64;
        Ok(size)
    }
}

#[test]
fn two_hundred_megabytes_take_two_of_memory() {
    let (a, b) = (SecretKey::generate(), SecretKey::generate());
    let mut package = tempfile::tempfile().unwrap();
    let before = NOW.load(Ordering::Relaxed);
    MOST.store(before, Ordering::Relaxed);
    let began = Instant::now();
    seal(Kind::Canvas, (&a, b.public()), SIZE, Made(0), &mut package).unwrap();
    package.flush().unwrap();
    let sealed = began.elapsed();
    assert_eq!(
        package.metadata().unwrap().len(),
        sealed_size(SIZE).unwrap()
    );

    package.rewind().unwrap();
    let began = Instant::now();
    let incoming = unseal(&mut package, &b, a.public()).unwrap();
    let opened = incoming.open(SIZE, &std::env::temp_dir()).unwrap();
    let checked = began.elapsed();
    let most = MOST.load(Ordering::Relaxed) - before;
    println!(
        "200 MB: {} bytes sealed in {sealed:?}, checked in {checked:?}, {most} bytes of memory at most",
        package.metadata().unwrap().len()
    );
    assert!(most < 2_500_000, "{most}");

    let (mut opened, mut made) = (BufReader::new(opened), Made(0));
    let (mut one, mut other) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    let mut left = SIZE;
    while left > 0 {
        let size = left.min(1 << 16) as usize;
        opened.read_exact(&mut one[..size]).unwrap();
        made.read_exact(&mut other[..size]).unwrap();
        assert!(one[..size] == other[..size]);
        left -= size as u64;
    }
}
