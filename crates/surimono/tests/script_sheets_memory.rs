//! P2-DOM-26, #228's review: reading the rules of a linked sheet as large as
//! the caller's memory limit held about 56 bytes a byte of CSS outside every
//! limit (a 45 MB sheet: 1.46 GB, and an abort under a 2 GB address cap).
//!
//! P2-DOM-32: the peak is counted by the allocator, not read from `/proc`,
//! so the typed error and the peak are checked on every platform (before,
//! the test returned before rendering where `/proc` is missing: on macOS it
//! checked nothing). QuickJS allocates through Rust's global allocator.
//! Alone in its file, so the count is this test's.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use surimono::{Limits, Options, Renderer, ResourceLoader};

#[global_allocator]
static COUNTED: counting::Counted = counting::Counted;

/// Held by each test for its whole run: the peak is the process's.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A global allocator that counts the bytes live and the most live at once.
#[allow(unsafe_code)]
mod counting {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static LIVE: AtomicUsize = AtomicUsize::new(0);
    static PEAK: AtomicUsize = AtomicUsize::new(0);

    pub struct Counted;

    fn grew(bytes: usize) {
        let now = LIVE.fetch_add(bytes, Ordering::Relaxed) + bytes;
        PEAK.fetch_max(now, Ordering::Relaxed);
    }

    fn shrank(bytes: usize) {
        LIVE.fetch_sub(bytes, Ordering::Relaxed);
    }

    /// Starts a new peak from what is live now; returns that.
    pub fn reset() -> usize {
        let now = LIVE.load(Ordering::Relaxed);
        PEAK.store(now, Ordering::Relaxed);
        now
    }

    /// The most live at once since [`reset`].
    pub fn peak() -> usize {
        PEAK.load(Ordering::Relaxed)
    }

    // SAFETY: every method hands its arguments unchanged to `System`, which
    // upholds `GlobalAlloc`'s contract for them, and returns its result; the
    // counts are only read, never used to allocate.
    unsafe impl GlobalAlloc for Counted {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: the caller's guarantees for `alloc` hold for `System`.
            let p = unsafe { System.alloc(layout) };
            if !p.is_null() {
                grew(layout.size());
            }
            p
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            // SAFETY: as for `alloc`.
            let p = unsafe { System.alloc_zeroed(layout) };
            if !p.is_null() {
                grew(layout.size());
            }
            p
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: `ptr` came from this allocator, so from `System`, with
            // `layout`, as the caller guarantees.
            unsafe { System.dealloc(ptr, layout) };
            shrank(layout.size());
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            // SAFETY: as for `dealloc`, and the caller's guarantees on
            // `new_size` hold for `System`.
            let p = unsafe { System.realloc(ptr, layout, new_size) };
            if !p.is_null() {
                if new_size >= layout.size() {
                    grew(new_size - layout.size());
                } else {
                    shrank(layout.size() - new_size);
                }
            }
            p
        }
    }
}

/// The allocator counts what is allocated and freed through it.
#[test]
fn the_allocator_counts() {
    let _turn = serial();
    let before = counting::reset();
    let block = vec![1u8; 8 << 20];
    assert!(counting::peak() >= before + (8 << 20));
    let mut grown = block;
    grown.reserve_exact(24 << 20);
    assert!(counting::peak() >= before + (32 << 20));
    drop(grown);
    assert!(counting::reset() < before + (1 << 20));
}

#[test]
fn reading_a_huge_sheets_rules_stays_near_the_limit() {
    let _turn = serial();
    let font = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fonts/NotoSans-Regular.ttf"),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    // 45 MB of `a{}`: under the default 64 MiB room, so it loads.
    let sheet = "a{}".repeat(15_000_000).into_bytes();
    let loader = ResourceLoader::from_map([("a.css", sheet)]);
    let limits = Limits {
        time: Duration::from_secs(600),
        ..Limits::default()
    };
    let renderer = Renderer::new(
        Options::new()
            .font(font)
            .pool_size(1)
            .limits(limits)
            .resource_loader(loader),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let before = counting::reset();
    let result = renderer.render_page(
        "<!doctype html><link rel=stylesheet href=a.css><p id=o>?</p><script>o.textContent=document.querySelector('link').sheet.cssRules.length</script>",
    );
    let grew = counting::peak().saturating_sub(before);
    assert!(
        matches!(result, Err(surimono::Error::PageMemoryLimit)),
        "{:?}",
        result.map(|o| o.report)
    );
    // The loader's copy, the fetcher's, the answer (at most the 64 MiB heap)
    // and its copy in the heap: a few times the limit, never the 56 times
    // the sheet it was (1.46 GB).
    assert!(grew < LINK_BOUND, "peak grew {} MiB", grew >> 20);
}
