//! P2-DOM-32: reading the rules of a page's `<style>` built every rule's
//! record and a second copy of the text outside every limit, about 56 bytes
//! a byte of short rules (#228's review: a 10 MB `<style>` whose script reads
//! `sheet.cssRules.length` peaked at 630 MB). Now the answer is written as
//! the rules are found and refused past the script's heap or the document's
//! room with a typed error, as a linked sheet's (`script_sheets_memory.rs`).
//!
//! The bytes the render holds are counted by the allocator
//! (`common/counting.rs`), so the figure is the same on Linux, on macOS and
//! under ASan, and the typed error is checked everywhere. QuickJS allocates
//! through Rust's global allocator, so the script's heap is counted too.
//! Alone in its file, so the count is this test's.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use counting::{close_window, mark_caller, mark_worker, measure_renderer, open_window, serial};
use surimono::{Limits, Options, Renderer, ResourceLoader};

#[allow(unsafe_code)]
#[path = "common/counting.rs"]
mod counting;

/// A sheet the warm-up page loads, so that its load marks the page worker.
const MARK_URL: &str = "p2-dom-32-style-mark.css";

/// The last renderer whose page worker loaded [`MARK_URL`].
static MARKED: AtomicU64 = AtomicU64::new(0);

/// The script's heap, and so the most the rules' answer may take.
const HEAP: usize = 16 << 20;

/// Most bytes the render may hold at once for each byte of the `<style>`,
/// beyond the script's heap (the caller's limit, [`HEAP`]). Counted at
/// P2-DOM-32: 2.6 a byte (48,267,857 bytes at the peak for 12,000,000 of
/// CSS), the same on every run: the page's text as the caller gave it and
/// the document's copy, a byte a byte each, and the rules' answer, which
/// stops at the heap's room. Main at bbeac03f, which built every rule's
/// record and a second copy of the text first: 27.5 a byte (346,217,579
/// bytes). 3 leaves 0.4 a byte: one more copy of the text held fails it.
const HELD_PER_BYTE: usize = 3;

#[test]
fn reading_a_huge_styles_rules_stays_near_the_limit() {
    let _turn = serial();
    mark_caller();
    let font = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fonts/NotoSans-Regular.ttf"),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    // 12 MB of `a{}` in the page's `<style>`: its rules' answer (about 3.7
    // bytes a byte) is past the heap.
    let css = 12_000_000;
    let page = format!(
        "<!doctype html><style>{}</style><p id=o>?</p><script>o.textContent=document.querySelector('style').sheet.cssRules.length</script>",
        "a{}".repeat(css / 3)
    );
    let number = measure_renderer();
    let loader = ResourceLoader::new([MARK_URL], move |url| {
        if url == MARK_URL {
            mark_worker(number);
            MARKED.store(number, Ordering::SeqCst);
        }
        Ok(Vec::new())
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
    let result = renderer.render_page(&page);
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
    // The document's copy of the page's text alone is the sheet: less
    // counted means the test lost the render; as much on other threads means
    // work moved off the counted ones.
    assert!(counted.allocated >= css && counted.foreign < css, "{line}");
    assert!(
        held <= HELD_PER_BYTE * css,
        "over {HELD_PER_BYTE} a byte: {line}"
    );
}
