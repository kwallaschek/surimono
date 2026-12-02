//! A process forked from one that has laid pages out with Raikiri lays its
//! own out (P2-DOM-27 review). The layout threads' count, the threads given up
//! on and the reaper that joins them are the process's own: a child starts
//! with none, whatever the parent held at the fork, gives back the slots of
//! the layouts it gives up on, and lays an ordinary page out after more of them
//! than there are slots. Before, a child forked after the parent's reaper had
//! started had no reaper but thought it had, kept every slot it gave up on,
//! and after four ended every layout with the time limit (or, with no
//! deadline, waited for good).
//!
//! The forking needs `unsafe` (libc's `fork`, `waitpid`, `kill`, `_exit`);
//! this test module is opted in, and every block has a `SAFETY:` comment, as
//! in the facade's `crates/surimono/tests/fork.rs`. One test in the binary, so
//! no other test's thread is mid-work at a fork.
#![cfg(all(feature = "raikiri", target_os = "linux"))]
#![allow(unsafe_code)]

mod common;

use std::time::{Duration, Instant};

use surimono_core::SandboxError;
use surimono_dom::{
    Document, DomError, DomRuntime, LayoutEngine, LayoutPolicy, LayoutSetup, RaikiriSetup,
    layout_threads,
};

/// The page thread's stack in the facade.
const STACK: usize = 8 * 1024 * 1024 + 512 * 1024;

/// Most layout threads, running or given up on, alive at once
/// (`MAX_LAYOUT_THREADS` in `src/layout_raikiri.rs`).
const MAX_LAYOUT_THREADS: usize = 4;

fn font(name: &str) -> Vec<u8> {
    let path = format!("{}/../../fixtures/fonts/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn runtime(limit: Duration) -> DomRuntime {
    let mut rt = DomRuntime::new(common::limits().with_time(limit)).unwrap();
    rt.set_layout_policy(LayoutPolicy::Real);
    rt.set_window_size(surimono_dom::WindowSize::new(800, 600).unwrap());
    rt.set_layout_setup(LayoutSetup {
        engine: LayoutEngine::Raikiri(
            RaikiriSetup::new([
                ("Noto Sans", font("NotoSans-Regular.ttf")),
                ("Noto Sans", font("NotoSans-Bold.ttf")),
            ])
            .unwrap(),
        ),
    });
    rt
}

/// A runtime whose limit no machine reaches, for the pages that must lay out.
fn relaxed() -> DomRuntime {
    runtime(common::scaled(Duration::from_secs(120)))
}

/// A runtime whose layouts of [`slow_page`] end with the time limit.
fn hostile() -> DomRuntime {
    runtime(common::scaled(Duration::from_millis(50)))
}

const HEAD: &str = "<!doctype html><html><head><style>body { margin: 0; font: 12px 'Noto Sans' }</style></head><body>";

/// A text of `words` words, one a line in a 1 px column: a layout that
/// outlasts 50 ms many times over in a debug build.
fn slow_page(words: usize) -> String {
    format!(
        "{HEAD}<p style=\"width:1px\">{}</p><div id=e style=\"width:5px;height:5px\"></div></body></html>",
        "a ".repeat(words)
    )
}

/// Words in the slow page: about 7 s of a debug build's layout on the
/// fleet's machine (`layout_time`'s slow page), so the parent's are still
/// running at the fork.
const SLOW_WORDS: usize = 60_000;

fn ordinary_page() -> String {
    format!("{HEAD}<div id=e style=\"width:5px;height:5px\"></div></body></html>")
}

const QUERY: &str = "const r = document.getElementById('e').getBoundingClientRect(); [r.x, r.y, r.width, r.height].join()";

fn layout(rt: &mut DomRuntime, html: &str) -> Result<String, DomError> {
    rt.reset()?;
    rt.load(Document::parse(html).unwrap());
    common::install_bindings(rt);
    rt.eval(QUERY)
}

/// Gives up on `n` layouts of the slow page.
fn give_up(n: usize) {
    let mut rt = hostile();
    let slow = slow_page(SLOW_WORDS);
    for i in 0..n {
        let got = layout(&mut rt, &slow);
        assert!(
            matches!(got, Err(DomError::Sandbox(SandboxError::TimeLimit))),
            "hostile {i}: {got:?}"
        );
    }
}

/// Waits until no layout given up on still runs in this process.
fn drained(within: Duration) -> Result<(), String> {
    let start = Instant::now();
    while layout_threads() > 0 {
        if start.elapsed() > within {
            return Err(format!(
                "{} layout threads after {within:?}",
                layout_threads()
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

/// Threads of this process with this name, as the kernel lists them.
fn named(name: &str) -> usize {
    std::fs::read_dir("/proc/self/task").map_or(0, |tasks| {
        tasks
            .filter_map(|t| std::fs::read_to_string(t.ok()?.path().join("comm")).ok())
            .filter(|comm| comm.trim_end() == name)
            .count()
    })
}

fn on_big_stack<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

/// In the forked child: no slot taken whatever the parent held, more layouts
/// given up on than there are slots, every one of them given back, and an
/// ordinary page laid out after. `Err` says what went wrong.
fn child() -> Result<(), String> {
    if layout_threads() != 0 {
        return Err(format!(
            "the child starts with {} slots taken",
            layout_threads()
        ));
    }
    on_big_stack(|| {
        give_up(MAX_LAYOUT_THREADS + 2);
        if named("surimono-reaper") != 1 {
            return Err(format!("{} reapers in the child", named("surimono-reaper")));
        }
        drained(common::scaled(Duration::from_secs(120)))?;
        match layout(&mut relaxed(), &ordinary_page()) {
            Ok(got) if got == "0,0,5,5" => Ok(()),
            got => Err(format!("the child's ordinary page: {got:?}")),
        }
    })
}

/// Forks; the child runs [`child`] and exits with 0 if it passed. The parent
/// waits for it, kills it once it has hung, and fails with its message.
fn fork_and_check(when: &str) {
    // Forced before the fork: a child reading the environment could block on
    // the lock of a thread that isn't there.
    let hang = common::scaled(Duration::from_secs(300));
    let _ = common::limits();
    let (read, write) = {
        let mut fds = [0; 2];
        // SAFETY: `fds` is a valid array of two ints for pipe to fill.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        (fds[0], fds[1])
    };
    // SAFETY: the child runs only Rust code of this test and the libraries
    // under it, reports through the pipe and leaves with `_exit`, never
    // returning into the test harness. A lock another thread held at the fork
    // would hang the child, not corrupt memory, and the parent kills a child
    // that hangs.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork failed");
    if pid == 0 {
        let message = match std::panic::catch_unwind(child) {
            Ok(Ok(())) => String::new(),
            Ok(Err(m)) => m,
            Err(_) => "the child panicked".to_owned(),
        };
        let code = i32::from(!message.is_empty());
        // SAFETY: writes the message's bytes, which live across the call, to
        // the pipe's write end, which this process owns.
        let _ = unsafe { libc::write(write, message.as_ptr().cast(), message.len()) };
        // SAFETY: ends the forked child without running the parent's
        // atexit handlers or the harness's code.
        unsafe { libc::_exit(code) };
    }
    // SAFETY: closes the parent's copy of the write end, which it owns.
    unsafe { libc::close(write) };
    let start = Instant::now();
    let mut status = 0;
    loop {
        // SAFETY: waits on our own child, without blocking.
        let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if r == pid {
            break;
        }
        assert!(r == 0, "waitpid failed");
        if start.elapsed() > hang {
            // SAFETY: kills and reaps our own hung child.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, &mut status, 0);
            }
            panic!("{when}: the child hung for {hang:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut buf = vec![0u8; 4096];
    // SAFETY: reads into `buf`, valid for its length, from the read end,
    // which this process owns; then closes it.
    let n = unsafe { libc::read(read, buf.as_mut_ptr().cast(), buf.len()) };
    // SAFETY: as above.
    unsafe { libc::close(read) };
    let message = String::from_utf8_lossy(&buf[..usize::try_from(n).unwrap_or(0)]).into_owned();
    assert!(
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
        "{when}: the child failed (status {status:#x}): {message}"
    );
}

#[test]
fn a_forked_child_has_layout_slots_of_its_own() {
    // The process's first glue and layout, where no limit is near.
    let got = on_big_stack(|| layout(&mut relaxed(), &ordinary_page()));
    assert_eq!(got.as_deref(), Ok("0,0,5,5"));

    // The parent has given up on a layout (so its reaper runs) and nothing
    // runs at the fork: the case that broke.
    on_big_stack(|| give_up(1));
    drained(common::scaled(Duration::from_secs(120))).unwrap();
    assert_eq!(named("surimono-reaper"), 1);
    fork_and_check("forked after the parent's reaper started");

    // Every slot of the parent held by a layout given up on, still running at
    // the fork: none of them is the child's.
    on_big_stack(|| give_up(MAX_LAYOUT_THREADS));
    let running = named("surimono-layout");
    assert!(running >= 1, "no layout of the parent runs at the fork");
    fork_and_check("forked while the parent's layouts ran");
    eprintln!("{running} layouts of the parent ran at the second fork");

    // The parent's own count is untouched by its children.
    drained(common::scaled(Duration::from_secs(120))).unwrap();
    let got = on_big_stack(|| layout(&mut relaxed(), &ordinary_page()));
    assert_eq!(got.as_deref(), Ok("0,0,5,5"));
}
