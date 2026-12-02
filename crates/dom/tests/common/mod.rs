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

/// Times [`again_if_starved`] tries a call again where the caller's wait for
/// a CPU can't be read, whatever made it meet the time limit.
pub const INSTALL_TRIES: usize = 5;

/// Times [`again_if_starved`] tries a call again that met the time limit only
/// because the caller waited for a CPU past it. More than [`INSTALL_TRIES`]:
/// such a try says nothing of the product, and on the fleet's machine, with
/// four layouts given up on and a busy loop on its two cores, five in a row
/// were starved (P2-DOM-27 review).
pub const STARVED_TRIES: usize = 20;

/// Installs the bindings on `rt`'s loaded page before a call a test
/// measures: setup, but a call of its own under the runtime's limit
/// (P2-DOM-27). It takes 5 to 15 ms; on a machine with many more runnable
/// threads than cores, a thread ready to run has waited past 100 ms on the
/// fleet's machine, enough for a short limit. One that meets the limit while
/// the caller waited for a CPU is tried again ([`again_if_starved`]); the
/// call the test measures never is. Any other error fails the test.
pub fn install_bindings(rt: &mut surimono_dom::DomRuntime) {
    let limit = rt.sandbox().limits().time;
    if let Err(e) = again_if_starved(limit, || rt.eval::<()>("0")) {
        panic!("the bindings' install: {e:?}");
    }
}

/// The calling thread's wait for a CPU so far: the time it was ready to run
/// but not running, the second field of Linux's `/proc/thread-self/schedstat`
/// (ns). `None` where that can't be read (not Linux, or a kernel without
/// schedstats).
fn run_queue_wait() -> Option<Duration> {
    let s = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let ns: u64 = s.split_whitespace().nth(1)?.parse().ok()?;
    Some(Duration::from_nanos(ns))
}

/// Times a call for a wall-clock bound on what the product does, without the
/// time the calling thread waited for a CPU (P2-DOM-27). On a shared machine
/// with many more runnable threads than cores (the fleet's 2-core machine at a
/// load of 5 to 14) the caller can wait hundreds of ms for a CPU, past any
/// bound, with the product's own part of the call 20 to 40 ms: the bound then
/// measures the scheduler. Only that wait comes off, not the time the call
/// sleeps: the call sleeps by design while it waits on a layout, and a product
/// that overslept its deadline must still fail. Where the wait can't be read
/// (macOS, a kernel without schedstats), the plain wall-clock time.
///
/// Read on the thread that makes the call: the wait is that thread's.
#[derive(Clone, Copy)]
pub struct CallClock {
    started: std::time::Instant,
    waited: Option<Duration>,
}

/// A call's time: wall-clock, and the caller's wait for a CPU through it.
#[derive(Clone, Copy)]
pub struct Took {
    /// Wall-clock time.
    pub wall: Duration,
    /// The calling thread's run-queue wait through the call, if known.
    pub waited: Option<Duration>,
}

impl CallClock {
    /// Starts timing on this thread.
    pub fn start() -> Self {
        let waited = run_queue_wait();
        Self {
            started: std::time::Instant::now(),
            waited,
        }
    }

    /// The call's time so far. Call it on the thread that started the clock.
    pub fn took(&self) -> Took {
        let wall = self.started.elapsed();
        let waited = match (self.waited, run_queue_wait()) {
            (Some(before), Some(after)) => Some(after.saturating_sub(before)),
            _ => None,
        };
        Took { wall, waited }
    }
}

impl Took {
    /// What a bound is checked against: the wall-clock time less the
    /// caller's run-queue wait, or the wall-clock time where that is
    /// unknown.
    pub fn own(&self) -> Duration {
        self.wall.saturating_sub(self.waited.unwrap_or_default())
    }
}

impl std::fmt::Debug for Took {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.waited {
            Some(w) => write!(
                f,
                "{:?} ({:?} wall, {w:?} waiting for a CPU)",
                self.own(),
                self.wall
            ),
            None => write!(f, "{:?} (wall; the CPU wait unknown)", self.wall),
        }
    }
}

/// Runs `call`, a call of its own under a runtime's time limit `limit` that a
/// test needs to succeed (setup, or a check after the limit), and tries it
/// again when it met the time limit with its own part ([`Took::own`]) under
/// the limit: the caller waited for a CPU past it, which says nothing of the
/// product. At most [`STARVED_TRIES`] times; where the wait can't be read, at
/// most [`INSTALL_TRIES`] times whatever the call's own part. A call that met
/// the limit on its own time is returned as it is, for the test to fail on.
pub fn again_if_starved<T>(
    limit: Duration,
    mut call: impl FnMut() -> Result<T, surimono_dom::DomError>,
) -> Result<T, surimono_dom::DomError> {
    let mut attempt = 1;
    loop {
        let clock = CallClock::start();
        let got = call();
        let took = clock.took();
        let again = match took.waited {
            Some(_) => attempt < STARVED_TRIES && took.own() < limit,
            None => attempt < INSTALL_TRIES,
        };
        match got {
            Err(surimono_dom::DomError::Sandbox(surimono_core::SandboxError::TimeLimit))
                if again =>
            {
                eprintln!("a call met its time limit of {limit:?} after {took:?}; again");
                attempt += 1;
            }
            got => return got,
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
