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
//! miss the peak of the page without CSS and so report too much held (9.9
//! against 9 where the exact peak of the same count gave 7.0). Now every
//! allocation is counted where it happens, and only the render's: an
//! allocation counts while a window is open, on the test's thread or on the
//! page worker of the renderer being measured, and the block carries the
//! window it was allocated in, so freeing it counts out only then. Frees of
//! what was live before the window change nothing, so the figures don't
//! depend on scheduling. What other threads allocate meanwhile is counted
//! apart: a render that moves work to another thread fails the test.
//!
//! The counting allocator needs `unsafe` (`GlobalAlloc` and the tag ahead of
//! each block): only the module [`counting`] is opted in, every block there
//! has a `SAFETY:` comment, and its own test drives the allocator directly.
//! The allocator is the process's, so the two tests here take turns.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use counting::{Counted, close_window, mark_caller, mark_worker, measure_renderer, open_window};
use surimono::{Limits, Options, Renderer, ResourceLoader};

/// Held by each test for its whole run: windows are the process's.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

#[allow(unsafe_code)]
mod counting {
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
        let _turn = super::serial();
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
            let huge = Layout::from_size_align(isize::MAX as usize - 15, 1)
                .unwrap_or_else(|e| panic!("{e}"));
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
    let number = measure_renderer();
    let loader = ResourceLoader::new(allow, move |url| {
        if url == MARK_URL {
            mark_worker(number);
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
        counting::measured(),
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
/// the second parse that settles it read every byte. Counted exactly
/// (Q-PKG-17, main at a41695b5): 20.3 for the import, 17.2 and 17.6 for the
/// links, 21.3 for the own sheet (which includes the document's). Earlier
/// figures (23 to 32 at Q-PKG-13's head, 75 to 99 on main at 7d3fe5e5) were
/// stats_alloc's `bytes_allocated` plus `bytes_reallocated`, which counts a
/// reallocation's change twice (stats_alloc adds it to `bytes_allocated` or
/// `bytes_deallocated` too); its `bytes_allocated` less `bytes_deallocated`,
/// as page_soak reads it, is right. 30 leaves at least 8.7 a byte of room,
/// less than main's test had at 40 against its doubled figures.
const ALLOCATED_PER_BYTE: usize = 30;

/// Most bytes held at once for each byte of CSS a page loads, beyond what
/// the same page holds with none. Of it, one byte is the loader's own copy
/// (the map this test serves from), one the output, one the sheet as
/// loaded, and the rest the tree it is read into or a second parse. Counted
/// exactly (Q-PKG-17, main at a41695b5): 2.4 for the import, 3.2 and 0.5 for
/// the links (4.4 for the own sheet, not bounded), the same on every run and
/// in debug and release builds. The figures count `Layout` sizes, not what
/// the system allocator rounds them to. 4 keeps the 0.8 of room main's test
/// had over the second-pass link's exact figure (sampled figures of 5.8 to
/// 8.1 against 9 then): one more copy of a loaded sheet fails it.
const HELD_PER_BYTE: usize = 4;

#[test]
fn finishing_a_page_allocates_a_bounded_multiple_of_its_css() {
    let limits = Limits {
        time: Duration::from_secs(60) * time_scale(),
        ..Limits::default()
    };
    let _turn = serial();
    // The process's one-time setup, done by its first renderer's island
    // worker (1,436,428 bytes against 393,460 for each later renderer's,
    // Q-PKG-17's review): done here by a renderer of its own, rendering one
    // page, and dropping it joins that worker, so the setup can never land
    // in a case's window as other threads' bytes, whatever the scheduling.
    // Before `mark_caller`, so nothing of it is this thread's either.
    let first = renderer(Vec::new(), limits);
    first
        .render_page(&page(""))
        .unwrap_or_else(|e| panic!("{e}"));
    drop(first);
    // libtest's thread for this test: what it allocates while a window is
    // open is the render's (the job it hands the worker, the output).
    mark_caller();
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
        // The render's own threads are this one and its page worker. Bytes
        // other threads allocate meanwhile aren't the render's, but a render
        // that moves work to another thread shows up there: as much as the
        // CSS fails, one byte a byte. The only such bytes seen are the
        // island worker's warm-up running late under load (393,460 bytes,
        // below the smallest case's 524,304). And the output alone holds
        // the CSS once, so less than that counted means the test has lost
        // the render.
        let foreign_ok = with.foreign < case.css && without.foreign < case.css;
        let counted_ok = with.allocated >= case.css;
        let spent = with.allocated.saturating_sub(without.allocated);
        let per_byte = spent as f64 / case.css as f64;
        let held = with.peak.saturating_sub(without.peak);
        let held_per_byte = held as f64 / case.css as f64;
        // The page's own sheet is held by its document while its scripts
        // run too, which isn't the finish pass's: its peak isn't bounded here.
        let held_ok = own || held <= HELD_PER_BYTE * case.css;
        report.push((
            spent <= ALLOCATED_PER_BYTE * case.css && held_ok && foreign_ok && counted_ok,
            format!(
                "{}: {} bytes of CSS: {per_byte:.1} bytes a byte allocated ({} less {}), \
                 {held_per_byte:.1} held at the peak ({} less {}); other threads {} and {}",
                case.name,
                case.css,
                with.allocated,
                without.allocated,
                with.peak,
                without.peak,
                with.foreign,
                without.foreign
            ),
        ));
    }
    let lines: Vec<&str> = report.iter().map(|(_, l)| l.as_str()).collect();
    println!("{}", lines.join("\n"));
    assert!(
        report.iter().all(|(ok, _)| *ok),
        "over {ALLOCATED_PER_BYTE} a byte allocated or {HELD_PER_BYTE} held, other threads \
         allocating as much as the CSS, or less than the CSS counted:\n{}",
        lines.join("\n")
    );
}
