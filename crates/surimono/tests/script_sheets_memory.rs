//! P2-DOM-26, #228's review: reading the rules of a linked sheet as large as
//! the caller's memory limit held about 56 bytes a byte of CSS outside every
//! limit (a 45 MB sheet: 1.46 GB, and an abort under a 2 GB address cap).
//! Alone in its file, so the process's peak is this test's.

use std::path::Path;
use std::time::Duration;

use surimono::{Limits, Options, Renderer, ResourceLoader};

/// The process's peak resident memory, in KiB (Linux).
fn peak_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

#[test]
fn reading_a_huge_sheets_rules_stays_near_the_limit() {
    let Some(before) = peak_kib() else {
        return;
    };
    let font = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fonts/NotoSans-Regular.ttf"),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    // 45 MB of `a{}`: under the default 64 MiB room, so it loads.
    let sheet = "a{}".repeat(15_000_000).into_bytes();
    let loader = ResourceLoader::from_map([("a.css", sheet)]);
    let limits = Limits {
        time: Duration::from_secs(60),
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
    let result = renderer.render_page(
        "<!doctype html><link rel=stylesheet href=a.css><p id=o>?</p><script>o.textContent=document.querySelector('link').sheet.cssRules.length</script>",
    );
    assert!(
        matches!(result, Err(surimono::Error::PageMemoryLimit)),
        "{:?}",
        result.map(|o| o.report)
    );
    let grew = peak_kib().unwrap_or(0).saturating_sub(before);
    // The loader's copy, the fetcher's, the answer (at most the 64 MiB heap)
    // and its copy in the heap: a few times the limit, never the 56 times
    // the sheet it was (1.46 GB).
    assert!(grew < 500 * 1024, "peak grew {grew} KiB");
}
