//! Q-PKG-13: what finishing a page costs in memory for each byte of CSS in
//! it, counted, not timed: the bytes a page's render allocates, and the most
//! of them it holds at once, less what the same page costs with its style
//! sheets empty. Every byte allocated counts, so a copy of a sheet, a
//! structure read from it or a buffer grown into twice its size shows here,
//! and the numbers are the same on any machine and under any load: a page
//! runs on a virtual clock, and nothing here depends on how fast it goes.
//!
//! Q-PKG-17: the peak is the allocator's own, exact. The test used to look
//! at the live bytes from a thread every millisecond, which under load could
//! miss the peak of the page without CSS and so report too much held (9.8
//! against 9 where the exact figure was 8.1). Now every allocation is
//! counted where it happens, and only the render's: an allocation counts
//! while a window is open, on the test's thread or on the page worker of
//! the renderer being measured, and the block carries the window it was
//! allocated in, so freeing it counts out only then. What other threads do
//! meanwhile (an earlier renderer's workers ending, the island worker
//! freeing its warm-up) and frees of what was live before the window
//! change nothing, so the figures don't depend on scheduling.
//!
//! The counting allocator needs `unsafe` (`GlobalAlloc` and the tag ahead of
//! each block); this test module is opted in, and every block has a
//! `SAFETY:` comment. One test in this file: the allocator is the process's.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::time::Duration;

use surimono::{Limits, Options, Renderer, ResourceLoader};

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
/// In the open window: bytes other threads allocated, which a render that
/// moved its work to a thread this test doesn't know would show up in.
static FOREIGN: AtomicIsize = AtomicIsize::new(0);

/// The mark of a thread whose allocations count in every window.
const CALLER: u64 = u64::MAX;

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
        let Some(new_outer) = new_size.checked_add(head) else {
            return ptr::null_mut();
        };
        // SAFETY: `user` came from `alloc` with this layout, so its block
        // starts `head` bytes before it with layout `outer`; the new size
        // keeps the head, which `System` copies with the rest.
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
struct Counted {
    /// Bytes allocated, reallocations' growth included.
    allocated: usize,
    /// The most bytes held at once of what it allocated.
    peak: usize,
    /// Bytes other threads allocated meanwhile.
    foreign: usize,
}

/// Opens a window: what the render's threads allocate from now on counts.
fn open_window() {
    ALLOCATED.store(0, Ordering::SeqCst);
    LIVE.store(0, Ordering::SeqCst);
    PEAK.store(0, Ordering::SeqCst);
    FOREIGN.store(0, Ordering::SeqCst);
    WINDOW.store(WINDOWS.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
}

/// Closes the window, and returns what it counted.
fn close_window() -> Counted {
    WINDOW.store(0, Ordering::SeqCst);
    let read = |a: &AtomicIsize| a.load(Ordering::SeqCst).max(0) as usize;
    Counted {
        allocated: read(&ALLOCATED),
        peak: read(&PEAK),
        foreign: read(&FOREIGN),
    }
}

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

/// A sheet the warm-up page loads, so that its load marks the page worker.
const MARK_URL: &str = "q-pkg-17-mark.css";

/// The last renderer whose page worker loaded [`MARK_URL`].
static MARKED: AtomicU64 = AtomicU64::new(0);

/// A renderer serving `files`, as `ResourceLoader::from_map` does (a copy of
/// a file's bytes for each load), and [`MARK_URL`], whose load marks the
/// thread it runs on, the page worker, as this renderer's. Measured from
/// now on: earlier renderers' threads don't count any more.
fn renderer(files: Vec<(String, String)>, limits: Limits) -> Renderer {
    let font =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fonts/NotoSans-Regular.ttf");
    let font = std::fs::read(&font).unwrap_or_else(|e| panic!("{}: {e}", font.display()));
    let files: HashMap<String, Vec<u8>> = files
        .into_iter()
        .map(|(u, t)| (u, t.into_bytes()))
        .collect();
    let mut allow: Vec<String> = files.keys().cloned().collect();
    allow.push(MARK_URL.to_owned());
    allow.sort_unstable();
    let number = RENDERERS.fetch_add(1, Ordering::SeqCst) + 1;
    RENDERER.store(number, Ordering::SeqCst);
    let loader = ResourceLoader::new(allow, move |url| {
        if url == MARK_URL {
            // The test's own thread stays counted, whatever loads here.
            let _ = MARK.try_with(|m| {
                if m.get() != CALLER {
                    m.set(number);
                }
            });
            MARKED.store(number, Ordering::SeqCst);
            return Ok(Vec::new());
        }
        files
            .get(url)
            .cloned()
            .ok_or_else(|| "not in the loader's map".to_owned())
    });
    let options = Options::new()
        .font(font)
        .pool_size(1)
        .limits(limits)
        .resource_loader(loader);
    Renderer::new(options).unwrap_or_else(|e| panic!("{e}"))
}

/// What rendering `html` with `files` cost, counted exactly (see the
/// module's comment); the render's output, and its report's failures as
/// text.
fn cost(html: &str, files: Vec<(String, String)>, limits: Limits) -> (Counted, String, String) {
    let renderer = renderer(files, limits);
    // The page worker and its runtime start on the first page, which marks
    // the worker: not counted.
    let warm = format!("<link rel=\"stylesheet\" href=\"{MARK_URL}\">");
    renderer
        .render_page(&page(&warm))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        MARKED.load(Ordering::SeqCst),
        RENDERER.load(Ordering::SeqCst),
        "the warm-up page didn't load {MARK_URL}, so its worker isn't counted"
    );
    open_window();
    let out = renderer.render_page(html);
    let counted = close_window();
    let out = out.unwrap_or_else(|e| panic!("{e}"));
    let failed = format!("{:?}", out.report.failed);
    (counted, out.html, failed)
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
/// document's), against 75 to 99 on main at 7d3fe5e5. Those figures were
/// stats_alloc's, which counts a reallocation's growth twice; counted once
/// (Q-PKG-17, main at a41695b5): 17.2 to 21.3.
const ALLOCATED_PER_BYTE: usize = 40;

/// Most bytes held at once for each byte of CSS a page loads, beyond what
/// the same page holds with none. Measured at Q-PKG-13's head: 5.8 to 8.1
/// (valgrind's exact peak on release builds: 4.7 to 5.7 with the caller's
/// own copy and the output); main at 7d3fe5e5: 25 to 28. Of it, one byte is
/// the loader's own copy (the map this test serves from), one the output,
/// one the sheet as loaded, one the tree it is read into, and one or two a
/// second parse or a print-media rewrite of it. Those figures were sampled,
/// from stats_alloc's live count, which moves twice a reallocation's change;
/// the exact peak of what the render allocated (Q-PKG-17, main at
/// a41695b5): 2.4 for the import, 3.2 and 0.5 for the links (4.4 for the
/// own sheet), the same on every run.
const HELD_PER_BYTE: usize = 9;

/// Most bytes other threads may allocate while a render is counted: the
/// island worker and an earlier renderer's threads, ending, allocate next
/// to nothing; a render's own work is megabytes here.
const FOREIGN_MAX: usize = 64 << 10;

#[test]
fn finishing_a_page_allocates_a_bounded_multiple_of_its_css() {
    let limits = Limits {
        time: Duration::from_secs(60) * time_scale(),
        ..Limits::default()
    };
    // libtest's thread for this test: what it allocates while a window is
    // open is the render's (the job it hands the worker, the output).
    MARK.with(|m| m.set(CALLER));
    let mut report = Vec::new();
    for case in cases() {
        let empty: Vec<(String, String)> = case
            .files
            .iter()
            .map(|(u, _)| (u.clone(), String::new()))
            .collect();
        let html = page(&case.head);
        let own = case.files.is_empty();
        let (with, out, failed) = cost(&html, case.files, limits);
        assert!(
            out.contains(case.written),
            "{}: not written in: {failed}",
            case.name
        );
        let (without, _, _) = if own {
            cost(&page("<style></style>"), Vec::new(), limits)
        } else {
            cost(&html, empty, limits)
        };
        // The render's own threads are this one and its page worker. Work
        // moved to another thread would be missed here: fail instead.
        println!(
            "{}: other threads allocated {} and {} bytes meanwhile",
            case.name, with.foreign, without.foreign
        );
        for c in [with, without] {
            assert!(
                c.foreign <= FOREIGN_MAX,
                "{}: {} bytes allocated on threads this test doesn't count; \
                 if the render now uses another thread, count it",
                case.name,
                c.foreign
            );
        }
        let spent = with.allocated.saturating_sub(without.allocated);
        let per_byte = spent as f64 / case.css as f64;
        let held = with.peak.saturating_sub(without.peak);
        let held_per_byte = held as f64 / case.css as f64;
        // The page's own sheet is held by its document while its scripts
        // run too, which isn't the finish pass's: its peak isn't bounded here.
        let held_ok = own || held <= HELD_PER_BYTE * case.css;
        report.push((
            spent <= ALLOCATED_PER_BYTE * case.css && held_ok,
            format!(
                "{}: {} bytes of CSS: {per_byte:.1} bytes a byte allocated ({} less {}), \
                 {held_per_byte:.1} held at the peak ({} less {})",
                case.name, case.css, with.allocated, without.allocated, with.peak, without.peak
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
