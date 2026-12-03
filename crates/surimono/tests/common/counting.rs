//! A global allocator that counts what a render allocates, exactly, for the
//! memory tests (`finish_memory.rs`, `script_sheets_memory.rs`), each of which
//! includes it as `mod counting` with `#[path]`. Moved out of `finish_memory.rs`
//! (Q-PKG-17, #227 and #229, reviewed there) unchanged, with the lock the tests
//! take turns by (P2-DOM-32).
//!
//! A window is opened around a render; what the render's threads allocate in
//! it counts: the test's own thread ([`mark_caller`]) and the page worker of
//! the renderer being measured ([`measure_renderer`], [`mark_worker`]). Each
//! block carries the window it was allocated in, so only its own window's
//! frees count it out. What other threads allocate meanwhile is counted apart
//! ([`Counted::foreign`]). The counts are of `Layout` sizes, so they are the
//! same on every platform and under a sanitizer, whatever the system
//! allocator rounds them to or keeps.
//!
//! `unsafe` is opted in for this module only (the includer writes
//! `#[allow(unsafe_code)]` on the `mod`); every block has a `SAFETY:`
//! comment, and the allocator's own test drives it directly.

#![allow(dead_code)]

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Held by each test of a binary that measures, for its whole run: the
/// windows are the process's.
static SERIAL: Mutex<()> = Mutex::new(());

/// Takes this test's turn: see [`SERIAL`].
pub(crate) fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};

/// The open window's number, 0 while none is open. Numbers are never reused.
static WINDOW: AtomicU64 = AtomicU64::new(0);
/// The last window's number.
static WINDOWS: AtomicU64 = AtomicU64::new(0);
/// The renderer being measured: a thread marked with this number counts.
static RENDERER: AtomicU64 = AtomicU64::new(0);
/// The last renderer's number.
static RENDERERS: AtomicU64 = AtomicU64::new(0);
/// In the open window: bytes the render allocated, reallocations' growth
/// included.
static ALLOCATED: AtomicIsize = AtomicIsize::new(0);
/// In the open window: bytes the render allocated that are still live.
static LIVE: AtomicIsize = AtomicIsize::new(0);
/// In the open window: the most `LIVE` has been.
static PEAK: AtomicIsize = AtomicIsize::new(0);
/// In the open window: bytes other threads allocated, for the record.
static FOREIGN: AtomicIsize = AtomicIsize::new(0);

/// The mark of a thread whose allocations count in every window.
const CALLER: u64 = u64::MAX;

/// AddressSanitizer's defaults for this test binary, read once at start
/// when it is built with `-Zsanitizer=address` (`scripts/ci/asan.sh`);
/// in any other build nothing calls it. The allocator test hands
/// `System` a valid layout too large to allocate, and checks it answers
/// null with the block left as it was, as `GlobalAlloc` says. ASan's own
/// allocator aborts the process there instead unless
/// `allocator_may_return_null` is set (Q-PKG-17: main's ASan job, from
/// 35b02af4). Set only here, so the rest of the ASan run keeps aborting
/// on such a request; in this binary a null from an allocation Rust's
/// collections make still ends the process, through `handle_alloc_error`.
/// `ASAN_OPTIONS` from the environment is read after these and wins.
// SAFETY: the name and signature are the sanitizer runtime's hook
// (`const char *__asan_default_options(void)`, sanitizer/asan_interface.h);
// no other symbol of the binary has the name; the string is a static,
// NUL-terminated C string that lives as long as the process.
#[unsafe(no_mangle)]
pub extern "C" fn __asan_default_options() -> *const std::ffi::c_char {
    c"allocator_may_return_null=1".as_ptr()
}

thread_local! {
    /// This thread's mark: [`CALLER`], a renderer's number, or 0. A const
    /// `Cell` needs no allocation to reach.
    static MARK: Cell<u64> = const { Cell::new(0) };
}

/// Whether the calling thread's allocations count.
fn thread_counts() -> bool {
    let mark = MARK.try_with(Cell::get).unwrap_or(0);
    mark == CALLER || (mark != 0 && mark == RENDERER.load(Ordering::SeqCst))
}

/// Adds `delta` to what the render holds, and to its peak when it grows.
fn add_live(delta: isize) {
    let now = LIVE.fetch_add(delta, Ordering::SeqCst) + delta;
    if delta > 0 {
        ALLOCATED.fetch_add(delta, Ordering::SeqCst);
        PEAK.fetch_max(now, Ordering::SeqCst);
    }
}

/// Bytes ahead of each block, at least: the block's window is in the last 8.
const HEAD: usize = 16;

/// The layout asked of `System` for `layout`, and where the caller's block
/// starts in it: a head as large as the alignment (at least [`HEAD`]), so
/// the block keeps its alignment.
fn outer(layout: Layout) -> Option<(Layout, usize)> {
    let head = layout.align().max(HEAD);
    let size = layout.size().checked_add(head)?;
    Layout::from_size_align(size, head).ok().map(|l| (l, head))
}

/// The window a new block of `size` bytes belongs to (0: none), counting it.
fn tag_for(size: usize) -> u64 {
    let window = WINDOW.load(Ordering::SeqCst);
    if window == 0 {
        return 0;
    }
    if thread_counts() {
        add_live(size as isize);
        window
    } else {
        FOREIGN.fetch_add(size as isize, Ordering::SeqCst);
        0
    }
}

/// Where the window of the block at `user` is kept.
///
/// # Safety
///
/// `user` is a block this allocator handed out, so the [`HEAD`] bytes
/// before it are its own and it is aligned to at least 16.
unsafe fn tag_of(user: *mut u8) -> *mut u64 {
    // SAFETY: the caller's; 8 bytes back stays inside the head, aligned to 8.
    unsafe { user.sub(8).cast::<u64>() }
}

/// Counts the render's allocations: see the module's comment.
struct Counting;

// SAFETY: every block comes from `System` with a layout at least as large
// and as aligned as asked, the caller's part starting `head` bytes in, a
// multiple of its alignment; it goes back to `System` with the same layout.
// The counting only touches atomics, a const thread-local and the head, and
// never allocates.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let Some((outer, head)) = outer(layout) else {
            return ptr::null_mut();
        };
        // SAFETY: `outer` has a non-zero size (`head` at least).
        let base = unsafe { System.alloc(outer) };
        if base.is_null() {
            return base;
        }
        // SAFETY: `head` is inside the block, and `tag_of` inside the head.
        unsafe {
            let user = base.add(head);
            tag_of(user).write(tag_for(layout.size()));
            user
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let Some((outer, head)) = outer(layout) else {
            return ptr::null_mut();
        };
        // SAFETY: `outer` has a non-zero size (`head` at least).
        let base = unsafe { System.alloc_zeroed(outer) };
        if base.is_null() {
            return base;
        }
        // SAFETY: as in `alloc`.
        unsafe {
            let user = base.add(head);
            tag_of(user).write(tag_for(layout.size()));
            user
        }
    }

    unsafe fn dealloc(&self, user: *mut u8, layout: Layout) {
        let Some((outer, head)) = outer(layout) else {
            // Never handed out, so never given back.
            return;
        };
        // SAFETY: `user` came from `alloc` with this layout: its head is
        // there, and the block starts `head` bytes before it.
        unsafe {
            let window = tag_of(user).read();
            if window != 0 && window == WINDOW.load(Ordering::SeqCst) {
                add_live(-(layout.size() as isize));
            }
            System.dealloc(user.sub(head), outer);
        }
    }

    unsafe fn realloc(&self, user: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let Some((outer, head)) = outer(layout) else {
            return ptr::null_mut();
        };
        // The new outer size must make a layout too (at most `isize::MAX`
        // rounded to `head`), as `System.realloc` requires.
        let Some(new_outer) = new_size
            .checked_add(head)
            .filter(|&n| Layout::from_size_align(n, head).is_ok())
        else {
            return ptr::null_mut();
        };
        // SAFETY: `user` came from `alloc` with this layout, so its block
        // starts `head` bytes before it with layout `outer`; the new size
        // keeps the head, which `System` copies with the rest, and with
        // `head` it is a valid layout's size, as checked above.
        let base = unsafe { System.realloc(user.sub(head), outer, new_outer) };
        if base.is_null() {
            return base;
        }
        // SAFETY: as in `alloc`.
        unsafe {
            let user = base.add(head);
            let tag = tag_of(user);
            let window = WINDOW.load(Ordering::SeqCst);
            if window != 0 && tag.read() == window {
                add_live(new_size as isize - layout.size() as isize);
            } else if window != 0 && thread_counts() {
                // A block from before the window, or another thread's, that
                // the render resizes: from now on the render's, all of it.
                add_live(new_size as isize);
                tag.write(window);
            } else if window != 0 && new_size > layout.size() {
                FOREIGN.fetch_add((new_size - layout.size()) as isize, Ordering::SeqCst);
            }
            user
        }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// What one render cost, counted in its window.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Counted {
    /// Bytes allocated, reallocations' growth included.
    pub(crate) allocated: usize,
    /// The most bytes held at once of what it allocated.
    pub(crate) peak: usize,
    /// Bytes other threads allocated meanwhile.
    pub(crate) foreign: usize,
}

/// Opens a window: what the render's threads allocate from now on counts.
pub(crate) fn open_window() {
    ALLOCATED.store(0, Ordering::SeqCst);
    LIVE.store(0, Ordering::SeqCst);
    PEAK.store(0, Ordering::SeqCst);
    FOREIGN.store(0, Ordering::SeqCst);
    WINDOW.store(WINDOWS.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
}

/// Closes the window, and returns what it counted.
pub(crate) fn close_window() -> Counted {
    WINDOW.store(0, Ordering::SeqCst);
    let read = |a: &AtomicIsize| a.load(Ordering::SeqCst).max(0) as usize;
    Counted {
        allocated: read(&ALLOCATED),
        peak: read(&PEAK),
        foreign: read(&FOREIGN),
    }
}

/// Marks the calling thread as the test's: its allocations count in every
/// window.
pub(crate) fn mark_caller() {
    MARK.with(|m| m.set(CALLER));
}

/// Starts measuring a new renderer, and returns its number: from now on only
/// a thread marked with it ([`mark_worker`]) counts besides the test's.
pub(crate) fn measure_renderer() -> u64 {
    let number = RENDERERS.fetch_add(1, Ordering::SeqCst) + 1;
    RENDERER.store(number, Ordering::SeqCst);
    number
}

/// The renderer being measured.
pub(crate) fn measured() -> u64 {
    RENDERER.load(Ordering::SeqCst)
}

/// Marks the calling thread as renderer `number`'s page worker, unless it is
/// the test's own thread, which stays counted.
pub(crate) fn mark_worker(number: u64) {
    let _ = MARK.try_with(|m| {
        if m.get() != CALLER {
            m.set(number);
        }
    });
}

/// The allocator itself, driven directly: every alignment from 1 to 64 KiB,
/// `alloc_zeroed`, growing and shrinking `realloc` with the data checked,
/// sizes past what a layout allows, and the window's accounting (a block
/// from before the window resized in it, another window's block freed in
/// it, a block freed on another thread, another thread's allocations).
#[test]
fn the_counting_allocator_keeps_blocks_and_counts_them() {
    let _turn = serial();
    // Run after the page test, its last renderer's page worker may still
    // be exiting with that renderer's mark: measuring a new renderer, one
    // with no worker, leaves only this thread counted in the windows here.
    measure_renderer();
    mark_caller();
    let fill = |p: *mut u8, n: usize, v: u8| {
        // SAFETY: each call passes a live block of at least `n` bytes.
        unsafe { ptr::write_bytes(p, v, n) }
    };
    let all = |p: *const u8, n: usize, v: u8| {
        // SAFETY: each call passes a live block of at least `n` bytes.
        (0..n).all(|i| unsafe { *p.add(i) } == v)
    };
    let aligns = [1usize, 2, 4, 8, 16, 32, 64, 128, 4096, 1 << 16];
    let sizes = [
        1usize,
        3,
        7,
        8,
        15,
        16,
        17,
        31,
        100,
        4095,
        4096,
        65537,
        1 << 20,
    ];
    for &align in &aligns {
        for &size in &sizes {
            let layout = Layout::from_size_align(size, align).unwrap_or_else(|e| panic!("{e}"));
            // SAFETY: non-zero sizes; every block is used within its size
            // and given back with the layout it has then.
            unsafe {
                let mut p = GLOBAL.alloc(layout);
                assert!(
                    !p.is_null() && p as usize % align == 0,
                    "alloc {size}/{align}"
                );
                fill(p, size, 0xab);
                let z = GLOBAL.alloc_zeroed(layout);
                assert!(
                    !z.is_null() && z as usize % align == 0,
                    "zeroed {size}/{align}"
                );
                assert!(all(z, size, 0), "alloc_zeroed {size}/{align} not zero");
                GLOBAL.dealloc(z, layout);
                for new in [size * 3 + 5, (size / 2).max(1), size, 1, 1 << 18] {
                    let q = GLOBAL.realloc(p, layout, new);
                    assert!(
                        !q.is_null() && q as usize % align == 0,
                        "realloc {size}->{new}"
                    );
                    let kept = size.min(new);
                    assert!(
                        all(q, kept, 0xab),
                        "realloc {size}->{new}/{align} lost data"
                    );
                    fill(q, new, 0xab);
                    let grown =
                        Layout::from_size_align(new, align).unwrap_or_else(|e| panic!("{e}"));
                    p = GLOBAL.realloc(q, grown, size);
                    assert!(
                        !p.is_null() && all(p, kept, 0xab),
                        "realloc back {new}->{size}"
                    );
                    fill(p, size, 0xab);
                }
                GLOBAL.dealloc(p, layout);
            }
        }
    }
    // Sizes no layout allows once the head is added: null, never a call
    // into `System` it forbids, and the block asked to grow stays good.
    // SAFETY: as above; `realloc` is asked for sizes a layout of alignment
    // 1 or 32 allows (at most `isize::MAX` rounded up to the alignment).
    unsafe {
        let huge =
            Layout::from_size_align(isize::MAX as usize - 15, 1).unwrap_or_else(|e| panic!("{e}"));
        assert!(GLOBAL.alloc(huge).is_null() && GLOBAL.alloc_zeroed(huge).is_null());
        for (size, align, new) in [
            (8, 1, isize::MAX as usize - 4),
            (64, 32, isize::MAX as usize - 64),
        ] {
            let layout = Layout::from_size_align(size, align).unwrap_or_else(|e| panic!("{e}"));
            let p = GLOBAL.alloc(layout);
            fill(p, size, 0xcd);
            assert!(GLOBAL.realloc(p, layout, new).is_null(), "realloc to {new}");
            assert!(all(p, size, 0xcd), "a failed realloc changed the block");
            GLOBAL.dealloc(p, layout);
        }
    }
    let live = || LIVE.load(Ordering::SeqCst);
    let before: Vec<u8> = vec![1; 1000];
    let mut grown: Vec<u8> = Vec::with_capacity(500);
    grown.push(1);
    let earlier = {
        open_window();
        let v: Vec<u8> = vec![9; 10_000];
        close_window();
        v
    };
    // Another thread: frees a block of the window, and allocates its own.
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(1);
    let freer = std::thread::spawn(move || {
        let block = rx.recv().unwrap_or_default();
        let theirs: Vec<u8> = vec![3; 7777];
        drop(block);
        theirs.len()
    });
    open_window();
    let ours: Vec<u8> = vec![2; 3000];
    drop(before);
    assert_eq!(live(), 3000, "a block from before the window counted out");
    drop(earlier);
    assert_eq!(live(), 3000, "a block from another window counted out");
    grown.reserve_exact(4000);
    let adopted = grown.capacity() as isize;
    assert_eq!(
        live(),
        3000 + adopted,
        "a block from before, resized in the window"
    );
    drop(grown);
    assert_eq!(live(), 3000, "the resized block freed");
    let _ = tx.send(ours);
    let theirs = freer.join().unwrap_or_else(|_| panic!("a thread panicked"));
    let counted = close_window();
    assert_eq!(theirs, 7777);
    assert_eq!(
        LIVE.load(Ordering::SeqCst),
        0,
        "a block freed on another thread"
    );
    assert_eq!(counted.peak, 3000 + adopted as usize);
    assert_eq!(counted.allocated, 3000 + adopted as usize);
    assert!(
        counted.foreign >= 7777,
        "another thread's bytes: {counted:?}"
    );
}
