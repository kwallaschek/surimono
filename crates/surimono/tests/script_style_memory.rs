//! P2-DOM-32: reading the rules of a page's `<style>` built every rule's
//! record and a second copy of the text outside every limit, about 56 bytes
//! a byte of short rules (#228's review: a 10 MB `<style>` whose script reads
//! `sheet.cssRules.length` peaked at 630 MB). Now the answer is written as
//! the rules are found and refused past the script's heap or the document's
//! room, with a typed error.
//!
//! The peak is counted by the allocator, not read from the process's
//! resident memory, so it is checked on every platform (QuickJS allocates
//! through Rust's global allocator) and means the same under a sanitizer.
//! Alone in its file, so the count is this test's.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use surimono::{Limits, Options, Renderer};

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
fn reading_a_huge_styles_rules_stays_near_the_limit() {
    let _turn = serial();
    let font = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fonts/NotoSans-Regular.ttf"),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    // 20 MB of `a{}` in a `<style>`, under the default 64 MiB of page text:
    // its rules' answer (about 3.7 bytes a byte) would pass the room left.
    let page = format!(
        "<!doctype html><style>{}</style><p id=o>?</p><script>o.textContent=document.querySelector('style').sheet.cssRules.length</script>",
        "a{}".repeat(6_700_000)
    );
    let limits = Limits {
        time: Duration::from_secs(600),
        ..Limits::default()
    };
    let renderer = Renderer::new(Options::new().font(font).pool_size(1).limits(limits))
        .unwrap_or_else(|e| panic!("{e}"));
    let before = counting::reset();
    let result = renderer.render_page(&page);
    let grew = counting::peak().saturating_sub(before);
    assert!(
        matches!(result, Err(surimono::Error::PageMemoryLimit)),
        "{:?}",
        result.map(|o| o.report)
    );
    // The page's text and its copies, the heap (at most 64 MiB) and the
    // answer refused at its room: a few times the limit, never the 56 times
    // the sheet it was (main f17d2878: GROWS_ON_MAIN).
    assert!(grew < PEAK_BOUND, "peak grew {} MiB", grew >> 20);
}
