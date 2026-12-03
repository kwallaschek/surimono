//! P2-DOM-26, #228's review: reading the rules of a linked sheet as large as
//! the caller's memory limit held about 56 bytes a byte of CSS outside every
//! limit (a 45 MB sheet: 1.46 GB, and an abort under a 2 GB address cap).
//! Since #228 the answer is written as the rules are found and refused past
//! the script's heap with a typed error.
//!
//! P2-DOM-32: the bytes the render holds are counted by the allocator
//! (`common/counting.rs`, shared with `finish_memory.rs`), not read from
//! `/proc`: the test returned before rendering where `/proc` is missing (it
//! checked nothing on macOS), and under AddressSanitizer the resident peak
//! includes the sanitizer's own memory (main's ASan job at 9da0aa42: 934 MB
//! against a 500 MB bound). The counts are of the sizes asked for, so the
//! figure is the same on Linux, on macOS and under ASan, and the typed error
//! is checked everywhere. QuickJS allocates through Rust's global allocator,
//! so the script's heap is counted too.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use counting::{close_window, mark_caller, mark_worker, measure_renderer, open_window, serial};
use surimono::{Limits, Options, Renderer, ResourceLoader};

#[allow(unsafe_code)]
#[path = "common/counting.rs"]
mod counting;

/// A sheet the warm-up page loads, so that its load marks the page worker.
const MARK_URL: &str = "p2-dom-32-mark.css";

/// The last renderer whose page worker loaded [`MARK_URL`].
static MARKED: AtomicU64 = AtomicU64::new(0);

/// The script's heap, and so the most the rules' answer may take.
const HEAP: usize = 16 << 20;

/// Most bytes the render may hold at once for each byte of the sheet, beyond
/// the script's heap (the caller's limit, [`HEAP`]). Counted at P2-DOM-32
/// on main 9da0aa42: 1.2 a byte (31,539,531 bytes at the peak for 12,000,000
/// of CSS), the same on every run: the loader's copy of the sheet, and the
/// rules' answer, which stops at the heap's room. With #228's first head's
/// list of every rule's record put back (5c9d3b66), MUTANT a byte. 2 leaves
/// 0.8 a byte: one more copy of the sheet held fails it.
const HELD_PER_BYTE: usize = 2;

#[test]
fn reading_a_huge_sheets_rules_stays_near_the_limit() {
    let _turn = serial();
    mark_caller();
    let font = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fonts/NotoSans-Regular.ttf"),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    // 12 MB of `a{}`: under the 16 MiB room, so it loads; its rules' answer
    // (about 3.7 bytes a byte) is past the heap.
    let sheet: Vec<u8> = "a{}".repeat(4_000_000).into_bytes();
    let css = sheet.len();
    let number = measure_renderer();
    let loader = ResourceLoader::new(["a.css", MARK_URL], move |url| {
        if url == MARK_URL {
            mark_worker(number);
            MARKED.store(number, Ordering::SeqCst);
            return Ok(Vec::new());
        }
        Ok(sheet.clone())
    });
    let limits = Limits {
        memory_bytes: HEAP,
        // The outcome is the memory limit at any build's speed.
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
    // The page worker and its runtime start on the first page, which marks
    // the worker: not counted.
    renderer
        .render_page(&format!(
            "<!doctype html><link rel=stylesheet href={MARK_URL}><script>1</script>"
        ))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        MARKED.load(Ordering::SeqCst),
        number,
        "the warm-up page didn't load {MARK_URL}, so its worker isn't counted"
    );
    open_window();
    let result = renderer.render_page(
        "<!doctype html><link rel=stylesheet href=a.css><p id=o>?</p><script>o.textContent=document.querySelector('link').sheet.cssRules.length</script>",
    );
    let counted = close_window();
    // On every platform: a typed error the script couldn't catch.
    assert!(
        matches!(result, Err(surimono::Error::PageMemoryLimit)),
        "{:?}",
        result.map(|o| o.report)
    );
    let held = counted.peak.saturating_sub(HEAP);
    let line = format!(
        "{css} bytes of CSS: held {} at the peak, {:.1} a byte beyond the {HEAP}-byte heap; \
         allocated {}; other threads {}",
        counted.peak,
        held as f64 / css as f64,
        counted.allocated,
        counted.foreign
    );
    println!("{line}");
    // The loader's copy alone is the sheet: less counted means the test lost
    // the render; as much on other threads means work moved off the counted
    // ones.
    assert!(counted.allocated >= css && counted.foreign < css, "{line}");
    assert!(
        held <= HELD_PER_BYTE * css,
        "over {HELD_PER_BYTE} a byte: {line}"
    );
}
