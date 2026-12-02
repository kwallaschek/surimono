//! Helpers shared by the DOM integration tests.
#![allow(dead_code)]

use std::time::Duration;

use surimono_core::Limits;

/// The test time-scale factor: `SURIMONO_TEST_TIME_SCALE`, an integer of at
/// least 1, default 1. Slow builds (AddressSanitizer in
/// `scripts/ci/asan.sh`) set it so wall-clock limits and bounds in the
/// tests stretch with the build. It never changes the library's defaults;
/// only tests read it. A value that is not an integer of at least 1 fails
/// the test, so a typo can't silently run unscaled.
pub fn time_scale() -> u32 {
    match std::env::var("SURIMONO_TEST_TIME_SCALE") {
        Err(std::env::VarError::NotPresent) => 1,
        Ok(s) if s.is_empty() => 1,
        Ok(s) => match s.parse::<u32>() {
            Ok(n) if n >= 1 => n,
            _ => panic!("SURIMONO_TEST_TIME_SCALE must be an integer of at least 1, not {s:?}"),
        },
        Err(e) => panic!("SURIMONO_TEST_TIME_SCALE: {e}"),
    }
}

/// `d` times [`time_scale`].
pub fn scaled(d: Duration) -> Duration {
    d * time_scale()
}

/// `limits` with the time limit times [`time_scale`]. Every outcome the DOM
/// tests check is the same at any time limit; a slow build must not hit it
/// early and report `TimeLimit` instead.
pub fn scaled_limits(limits: Limits) -> Limits {
    let time = scaled(limits.time);
    limits.with_time(time)
}

/// The default sandbox limits, scaled.
pub fn limits() -> Limits {
    scaled_limits(Limits::default())
}

/// Limits for a cost test, whose answer is a ratio of two runs, not a time:
/// a time limit no build reaches, so a slow one (ASan) can't end the work
/// with `TimeLimit` before it is measured (P2-DOM-17).
pub fn cost_limits() -> Limits {
    Limits::default().with_time(Duration::from_secs(600))
}

/// Runs the process's first script, and the bindings' first install, in a
/// runtime whose time limit no machine reaches; once per process. A test
/// that installs the bindings in a call of its own under a short limit,
/// unwrapped, calls this first: the first install in a process pages in the
/// engine's code and pays its one-time setup, 83 ms of a debug build alone
/// and 250 ms with the test binary out of the page cache and four busy loops
/// on two cores, against 5 ms and 50 ms for any later one (P2-DOM-27).
pub fn warm_up() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mut rt =
            surimono_dom::DomRuntime::new(limits().with_time(scaled(Duration::from_secs(120))))
                .unwrap();
        rt.load(surimono_dom::Document::parse("<!doctype html><p>warm</p>").unwrap());
        let _: () = rt.eval("0").unwrap();
    });
}

/// Times [`install_bindings`] may meet the time limit before the test fails.
pub const INSTALL_TRIES: usize = 5;

/// Installs the bindings on `rt`'s loaded page before a call a test
/// measures: setup, but a call of its own under the runtime's limit
/// (P2-DOM-27). It takes 5 to 15 ms; on a machine with many more runnable
/// threads than cores, a thread ready to run has waited past 100 ms on the
/// fleet's machine, enough for a short limit. One that meets the limit is
/// tried again, at most [`INSTALL_TRIES`] times, and said; the call the test
/// measures never is. Any other error fails the test.
pub fn install_bindings(rt: &mut surimono_dom::DomRuntime) {
    for attempt in 1..=INSTALL_TRIES {
        let started = std::time::Instant::now();
        match rt.eval::<()>("0") {
            Ok(()) => return,
            Err(surimono_dom::DomError::Sandbox(surimono_core::SandboxError::TimeLimit))
                if attempt < INSTALL_TRIES =>
            {
                eprintln!(
                    "the bindings' install met the time limit after {:?}; again",
                    started.elapsed()
                );
            }
            Err(e) => panic!("the bindings' install, try {attempt}: {e:?}"),
        }
    }
}

/// How much longer `f(big)` takes than `f(small)`, each the fastest of five
/// runs in this process, the two sizes taking turns so that a change in the
/// machine's load reaches both. `f` times only the work it is about; a ratio
/// from one run doesn't depend on how fast the build or the machine is.
pub fn cost_ratio(small: usize, big: usize, mut f: impl FnMut(usize) -> Duration) -> f64 {
    let (mut a, mut b) = (Duration::MAX, Duration::MAX);
    for _ in 0..5 {
        a = a.min(f(small));
        b = b.min(f(big));
    }
    b.as_secs_f64() / a.as_secs_f64().max(1e-6)
}

/// `f` on a thread like a page worker's: started by
/// [`surimono_core::spawn_host_thread`], as the facade starts them, with
/// [`surimono_core::page_thread_stack`] of stack. Panics if `f` panics; a stack overflow
/// there ends the test process, which is what a regression test of one wants.
pub fn on_a_page_thread<T: Send + 'static>(
    limits: &Limits,
    f: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = surimono_core::spawn_host_thread(
        c"test-page",
        surimono_core::page_thread_stack(limits),
        move || {
            let _ = tx.send(f());
        },
    )
    .expect("a page thread");
    let got = rx.recv();
    thread.join();
    got.expect("the page thread panicked")
}

/// RUSTSEC-2026-0592: `url` up to 2.5.8 found a `blob:` URL's origin by
/// calling itself once per `blob:` prefix, so one with a few tens of
/// thousands of them overflowed the stack and aborted the process. This many
/// is ten times past where an 8.5 MiB page thread overflowed (about 34,700 in
/// a release build), and with `https://example.com/` after them the URL
/// stays under the 2 MiB a URL may have here.
pub const NESTED_BLOB_LEVELS: usize = 400_000;

/// `blob:` [`NESTED_BLOB_LEVELS`] times, then `https://example.com/`.
pub fn nested_blob_url() -> String {
    format!("{}https://example.com/", "blob:".repeat(NESTED_BLOB_LEVELS))
}
