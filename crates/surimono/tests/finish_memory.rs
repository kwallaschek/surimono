//! Q-PKG-13: what finishing a page costs in memory for each byte of CSS in
//! it, counted, not timed: the bytes allocated while a page renders (a
//! counting global allocator, which sees every thread), less what the same
//! page costs with its style sheets empty. Every byte allocated counts, so
//! a copy of a sheet, a structure read from it or a buffer grown into twice
//! its size shows here whether it is held at the peak or not, and the
//! number is the same on any machine: a page runs on a virtual clock, and
//! nothing here depends on how fast it goes. What is allocated is at least
//! what is held at any one time, so the bound holds for the peak too.
//!
//! One test in this file: the counter is the process's.

use std::alloc::System;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use stats_alloc::{INSTRUMENTED_SYSTEM, StatsAlloc};
use surimono::{Limits, Options, Renderer, ResourceLoader};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// `SURIMONO_TEST_TIME_SCALE`, which a slow build (ASan's job) sets.
fn time_scale() -> u32 {
    let scale = std::env::var("SURIMONO_TEST_TIME_SCALE").ok();
    scale.and_then(|s| s.parse().ok()).unwrap_or(1)
}

/// Ordinary rules until `bytes`: most say nothing the printer-safe pass reads
/// again, every tenth shows something in print or draws a border, as a
/// framework's sheet does.
fn sheet(bytes: usize, prefix: &str) -> String {
    let mut css = String::new();
    let mut i = 0;
    while css.len() < bytes {
        if i % 10 == 0 {
            css.push_str(&format!(
                "@media print{{.{prefix}p{i}{{display:block;border-top:1px solid #{:06x}}}}}\n",
                i * 7919 % 0xff_ffff
            ));
        } else {
            css.push_str(&format!(
                ".{prefix}{i}{{color:#{:06x};margin:{}px;padding:{}px}}\n",
                i * 7919 % 0xff_ffff,
                i % 17,
                i % 13
            ));
        }
        i += 1;
    }
    css
}

fn page(head: &str) -> String {
    let body: String = (0..40)
        .map(|i| format!("<p class=\"c{i}\">Paragraph {i}.</p>"))
        .collect();
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>t</title>{head}</head><body><h1>Report</h1>{body}</body></html>"
    )
}

fn renderer(files: Vec<(String, String)>, limits: Limits) -> Renderer {
    let font =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fonts/NotoSans-Regular.ttf");
    let font = std::fs::read(&font).unwrap_or_else(|e| panic!("{}: {e}", font.display()));
    let files: Vec<(String, Vec<u8>)> = files
        .into_iter()
        .map(|(u, t)| (u, t.into_bytes()))
        .collect();
    let options = Options::new()
        .font(font)
        .pool_size(1)
        .limits(limits)
        .resource_loader(ResourceLoader::from_map(files));
    Renderer::new(options).unwrap_or_else(|e| panic!("{e}"))
}

/// Bytes allocated so far, what reallocations added included.
fn allocated() -> isize {
    let s = GLOBAL.stats();
    s.bytes_allocated as isize + s.bytes_reallocated
}

/// Bytes live on the heap now.
fn live() -> isize {
    let s = GLOBAL.stats();
    s.bytes_allocated as isize + s.bytes_reallocated - s.bytes_deallocated as isize
}

/// What rendering `html` with `files` cost: bytes allocated, and the most
/// bytes live above what was live before, as a thread looking every
/// millisecond saw it (it can miss a peak, never see one that wasn't); the
/// render's output, and its report's failures as text.
fn cost(
    html: &str,
    files: Vec<(String, String)>,
    limits: Limits,
) -> (usize, usize, String, String) {
    let renderer = renderer(files, limits);
    // The page worker and its runtime start on the first page: not counted.
    renderer
        .render_page(&page(""))
        .unwrap_or_else(|e| panic!("{e}"));
    let before = allocated();
    let base = live();
    let done = AtomicBool::new(false);
    let (out, peak) = std::thread::scope(|scope| {
        let watch = scope.spawn(|| {
            let mut peak = 0;
            while !done.load(Ordering::Acquire) {
                peak = peak.max(live() - base);
                std::thread::sleep(Duration::from_millis(1));
            }
            peak.max(live() - base)
        });
        let out = renderer.render_page(html);
        done.store(true, Ordering::Release);
        (
            out,
            watch
                .join()
                .unwrap_or_else(|_| panic!("the watch panicked")),
        )
    });
    let out = out.unwrap_or_else(|e| panic!("{e}"));
    let spent = (allocated() - before).max(0) as usize;
    let failed = format!("{:?}", out.report.failed);
    (spent, peak.max(0) as usize, out.html, failed)
}

struct Case {
    name: &'static str,
    head: String,
    files: Vec<(String, String)>,
    /// Bytes of CSS the page has, own or loaded.
    css: usize,
    /// What has to be in the output: the CSS written in.
    written: &'static str,
}

fn cases() -> Vec<Case> {
    let a = sheet(1 << 20, "a");
    let b = sheet(3 << 19, "b");
    let c = sheet(1 << 19, "c");
    let own = sheet(1 << 20, "o");
    vec![
        Case {
            name: "an import",
            head: "<style>@import \"a.css\";</style><style>@media print{h1{color:red}}</style>"
                .into(),
            css: a.len(),
            files: vec![("a.css".into(), a)],
            written: ".a1{",
        },
        Case {
            name: "a link the second pass writes in",
            head:
                "<link rel=\"stylesheet\" href=\"b.css\"><style>@media print{h1{color:red}}</style>"
                    .into(),
            css: b.len(),
            files: vec![("b.css".into(), b)],
            written: ".b1{",
        },
        Case {
            name: "a link the first pass writes in",
            head:
                "<link rel=\"stylesheet\" href=\"c.css\"><style>@media print{h1{color:red}}</style>"
                    .into(),
            css: c.len(),
            files: vec![("c.css".into(), c)],
            written: ".c1{",
        },
        Case {
            name: "the page's own sheet",
            head: format!("<style>{own}</style>"),
            css: own.len(),
            files: Vec::new(),
            written: ".o1{",
        },
    ]
}

/// Most bytes allocated for each byte of a page's CSS, beyond what the same
/// page costs with none. The output holds the CSS once, and the screen and
/// the second parse that settles it read every byte; measured at Q-PKG-13's
/// head: 23 to 32 bytes allocated per byte (the own sheet's includes the
/// document's), against 75 to 99 on main at 7d3fe5e5.
const ALLOCATED_PER_BYTE: usize = 40;

/// Most bytes held at once for each byte of CSS a page loads, beyond what
/// the same page holds with none. Measured at Q-PKG-13's head: 5.8 to 8.1
/// (valgrind's exact peak on release builds: 4.7 to 5.7 with the caller's
/// own copy and the output); main at 7d3fe5e5: 25 to 28. Of it, one byte is
/// the loader's own copy (the map this test serves from), one the output,
/// one the sheet as loaded, one the tree it is read into, and one or two a
/// second parse or a print-media rewrite of it.
const HELD_PER_BYTE: usize = 9;

#[test]
fn finishing_a_page_allocates_a_bounded_multiple_of_its_css() {
    let limits = Limits {
        time: Duration::from_secs(60) * time_scale(),
        ..Limits::default()
    };
    let mut report = Vec::new();
    for case in cases() {
        let empty: Vec<(String, String)> = case
            .files
            .iter()
            .map(|(u, _)| (u.clone(), String::new()))
            .collect();
        let html = page(&case.head);
        let own = case.files.is_empty();
        let (with, peak, out, failed) = cost(&html, case.files, limits);
        assert!(
            out.contains(case.written),
            "{}: not written in: {failed}",
            case.name
        );
        let (without, peak_without, _, _) = if own {
            cost(&page("<style></style>"), Vec::new(), limits)
        } else {
            cost(&html, empty, limits)
        };
        let spent = with.saturating_sub(without);
        let per_byte = spent as f64 / case.css as f64;
        let held = peak.saturating_sub(peak_without);
        let held_per_byte = held as f64 / case.css as f64;
        // The page's own sheet is held by its document while its scripts
        // run too, which isn't the finish pass's: its peak isn't bounded here.
        let held_ok = own || held <= HELD_PER_BYTE * case.css;
        report.push((
            spent <= ALLOCATED_PER_BYTE * case.css && held_ok,
            format!(
                "{}: {} bytes of CSS: {per_byte:.1} bytes a byte allocated, {held_per_byte:.1} held at the peak seen",
                case.name, case.css
            ),
        ));
    }
    let lines: Vec<&str> = report.iter().map(|(_, l)| l.as_str()).collect();
    println!("{}", lines.join("\n"));
    assert!(
        report.iter().all(|(ok, _)| *ok),
        "over {ALLOCATED_PER_BYTE} a byte allocated or {HELD_PER_BYTE} held:\n{}",
        lines.join("\n")
    );
}
