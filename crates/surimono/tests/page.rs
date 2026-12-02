//! Page scripts through the facade: what comes out is safe to print, limits
//! are typed, and a render doesn't depend on the one before it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use surimono::{
    Error, ErrorPolicy, LayoutQueries, Limits, Options, PageOutput, Renderer,
    ResourceFailureReason, ResourceKind, ResourceLoader, SettleReason,
};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// An island renderer that writes its spec's text into the SVG.
const ECHO: &str = r#"function entry(specJson, ctx) {
  const spec = JSON.parse(specJson);
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${ctx.width}" height="${ctx.height}"><desc>${spec.text}</desc></svg>`;
}"#;

/// `SURIMONO_TEST_TIME_SCALE`, which a slow build (ASan's job) sets, for
/// limits that are about structure, not speed.
fn time_scale() -> u32 {
    let scale = std::env::var("SURIMONO_TEST_TIME_SCALE").ok();
    scale.and_then(|s| s.parse().ok()).unwrap_or(1)
}

fn options() -> Options {
    let font = repo().join("fixtures/fonts/NotoSans-Regular.ttf");
    let bytes = std::fs::read(&font).unwrap_or_else(|e| panic!("{}: {e}", font.display()));
    Options::new()
        .font(bytes)
        .bundle("echo", ECHO, "entry")
        .pool_size(2)
        .limits(Limits {
            time: Duration::from_secs(20) * time_scale(),
            ..Limits::default()
        })
}

fn renderer(options: Options) -> Renderer {
    Renderer::new(options).unwrap_or_else(|e| panic!("{e}"))
}

fn page(r: &Renderer, html: &str) -> PageOutput {
    r.render_page(html).unwrap_or_else(|e| panic!("{e}"))
}

const PAGE: &str = "<!doctype html><html><head><title>x</title></head><body><p id=a>?</p>\
    <script>document.getElementById('a').textContent = 'ran';</script></body></html>";

#[test]
fn scripts_run_only_when_asked() {
    let r = renderer(options());
    assert_eq!(r.render_islands(PAGE).ok().as_deref(), Some(PAGE));
    assert_eq!(
        page(&r, PAGE).html,
        "<!doctype html><html><head><title>x</title></head><body><p id=\"a\">ran</p></body></html>"
    );
}

#[test]
fn a_page_settles_on_the_virtual_clock() {
    let r = renderer(options());
    let started = Instant::now();
    let out = page(
        &r,
        "<body><script>
           addEventListener('load', () => setTimeout(() => {
             document.body.setAttribute('t', Date.now() - t0);
           }, 9000));
           const t0 = Date.now();
         </script>",
    );
    assert!(out.html.contains("t=\"9000\""), "{}", out.html);
    assert_eq!(out.report.settled, SettleReason::Idle);
    assert!(started.elapsed() < Duration::from_secs(8));

    let interval = page(&r, "<script>setInterval(() => {}, 100);</script>");
    assert_eq!(interval.report.settled, SettleReason::VirtualBudget);

    let busy = page(
        &r,
        "<script>for (let i = 0; i < 9; i++) {
           const f = () => { for (let k = 0; k < 500; k++) setTimeout(() => {}, 1); setTimeout(f, 1); };
           f();
         }</script>",
    );
    assert_eq!(busy.report.settled, SettleReason::TaskLimit);
}

#[test]
fn the_doctype_keeps_its_mode() {
    let r = renderer(options());
    let mode = |html: &str| {
        // The doctype goes out for a renderer that follows it; Blitz doesn't.
        let out = page(
            &r,
            &format!("{html}<body><script>document.body.id = document.compatMode;</script>"),
        );
        out.html
    };
    let standards = mode("<!DOCTYPE html>");
    assert!(
        standards.starts_with("<!doctype html><html>"),
        "{standards}"
    );
    assert!(standards.contains("id=\"CSS1Compat\""), "{standards}");
    let quirks = mode("");
    assert!(quirks.starts_with("<html>"), "{quirks}");
    assert!(quirks.contains("id=\"BackCompat\""), "{quirks}");
}

#[test]
fn what_comes_out_can_be_printed() {
    let r = renderer(options());
    let html = "<!doctype html><head><noscript><link rel=stylesheet href=no.css></noscript>
        <script type=text/plain>data</script></head>
        <body><noscript><p>Turn on JavaScript</p></noscript>
        <script>document.body.append(document.createElement('noscript'));
          const s = document.createElement('script');
          s.textContent = 'document.title = 1'; document.body.append(s);</script>
        <template><script>inert()</script></template>
        <main onclick=\"go()\">kept</main>";
    let out = page(&r, html);
    assert!(!out.html.contains("<noscript"), "{}", out.html);
    assert!(!out.html.contains("Turn on"), "{}", out.html);
    assert!(!out.html.contains("createElement"), "{}", out.html);
    assert!(!out.html.contains("data"), "{}", out.html);
    assert!(out.html.contains("<main onclick=\"go()\">kept</main>"));
    // A template's contents never print, and stay as they were.
    assert!(
        out.html
            .contains("<template><script>inert()</script></template>")
    );

    let kept = renderer(options().keep_scripts(true));
    let out = page(&kept, html);
    assert!(out.html.contains("createElement"), "{}", out.html);
    assert!(out.html.contains("text/plain"), "{}", out.html);
    assert!(!out.html.contains("<noscript"), "{}", out.html);
}

/// A page can't get its scripts past the clean-up, whatever it replaces: that
/// runs in a context of its own.
#[test]
fn a_page_cannot_get_in_the_way_of_the_cleanup() {
    let r = renderer(options());
    let out = page(
        &r,
        "<!doctype html><noscript><img src=evil.png></noscript><script>
           Node.prototype.removeChild = () => {};
           Document.prototype.querySelectorAll = () => [];
           Object.defineProperty(document, 'compatMode', { value: 'x' });
           JSON.stringify = () => '{}';
           String.prototype.trim = () => 'application/vnd.surimono+json';
         </script>",
    );
    assert_eq!(
        out.html,
        "<!doctype html><html><head></head><body></body></html>"
    );
}

/// A page can empty its own tree; there is still an answer.
#[test]
fn a_page_can_remove_everything() {
    let r = renderer(options());
    let out = page(
        &r,
        "<!doctype html><script>document.documentElement.remove();</script>",
    );
    // What a parser makes of nothing, which is what a printer will read.
    assert_eq!(
        out.html,
        "<!doctype html><html><head></head><body></body></html>"
    );
    assert_eq!(out.report.uncaught, 0);
}

#[test]
fn islands_render_after_the_scripts() {
    let r = renderer(options());
    let marker = |text: &str| {
        format!(
            "<script type=\"application/vnd.surimono+json\" data-renderer=\"echo\" \
             data-width=\"10\" data-height=\"10\">{{\"text\":\"{text}\"}}</script>"
        )
    };
    let html = format!(
        "<!doctype html><body>{}<div id=d></div><script>
           const m = document.createElement('script');
           m.type = 'APPLICATION/vnd.surimono+json; x=1';
           m.setAttribute('data-renderer', 'echo');
           m.textContent = JSON.stringify({{ text: 'from a script' }});
           document.getElementById('d').append(m);
         </script>",
        marker("in the page")
    );
    let out = page(&r, &html);
    assert_eq!(out.html.matches("<svg").count(), 2, "{}", out.html);
    assert!(
        out.html.contains("<desc>in the page</desc>"),
        "{}",
        out.html
    );
    assert!(
        out.html.contains("<desc>from a script</desc>"),
        "{}",
        out.html
    );
    assert!(!out.html.contains("vnd.surimono"), "{}", out.html);

    // A bad island follows the error policy; the page's report stays.
    let bad = "<script>console_is_missing();</script>\
        <script type=\"application/vnd.surimono+json\" data-renderer=\"none\">{}</script>";
    assert!(matches!(
        r.render_page(bad),
        Err(Error::UnknownRenderer { .. })
    ));
    let soft = renderer(options().error_policy(ErrorPolicy::Placeholder));
    let out = page(&soft, bad);
    assert!(out.html.contains("surimono-island-error"), "{}", out.html);
    assert_eq!(out.report.uncaught, 1);
}

#[test]
fn the_report_says_what_went_wrong() {
    let r = renderer(options());
    let out = page(
        &r,
        "<img src=a.png><img src='data:image/png;base64,AA=='>
         <script>boom();</script>
         <script>Promise.reject(new Error('later'));</script>
         <script src=a.js></script>
         <script>document.body.id = 'after';</script>",
    );
    let report = &out.report;
    assert_eq!(report.uncaught, 1);
    assert!(report.errors[0].contains("boom"), "{report:?}");
    assert_eq!(report.unhandled_rejections, 1);
    assert!(report.rejections[0].contains("later"), "{report:?}");
    assert_eq!(report.failed_count, 2);
    assert_eq!(report.failed[0].kind, ResourceKind::Script);
    assert_eq!(report.failed[0].url, "a.js");
    assert_eq!(report.failed[0].reason, ResourceFailureReason::NoLoader);
    assert_eq!(report.failed[1].kind, ResourceKind::Image);
    assert_eq!(report.failed[1].url, "a.png");
    assert_eq!(report.failed[1].reason, ResourceFailureReason::NotLoaded);
    assert!(out.html.contains("id=\"after\""), "{}", out.html);
}

/// The page after each failure has to succeed under the same limits, so the
/// time limits scale like every limit a page must stay under. The endless
/// loops reach theirs whatever it is.
///
/// P2-RT-10: at an unscaled 200 ms that page ran out of time in 3 of 11 ASan
/// runs. What follows a page's scripts has one deadline (two fresh contexts,
/// the bindings, the clean-up, the output), about 10 ms of work in a plain
/// debug build and the first thing to pass the limit as it shrinks.
#[test]
fn limits_are_typed_and_the_renderer_carries_on() {
    let quick_time = Duration::from_millis(200) * time_scale();
    let quick = renderer(options().limits(Limits {
        time: quick_time,
        ..Limits::default()
    }));
    let small_time = Limits::default().time * time_scale();
    let small = renderer(options().limits(Limits {
        memory_bytes: 8 << 20,
        time: small_time,
        ..Limits::default()
    }));
    for (r, html, kind) in [
        (&quick, "<script>for (;;) {}</script>", "time-limit"),
        (
            &quick,
            "<script>setTimeout(() => { for (;;) {} });</script>",
            "time-limit",
        ),
        (
            &small,
            "<script>const a = []; for (;;) a.push(new Array(1e5).fill(1));</script>",
            "memory-limit",
        ),
        (
            &small,
            "<script>const f = () => f() + 1; f();</script>",
            "stack-overflow",
        ),
        (
            &small,
            "<script>let n = document.body;
               for (;;) n = n.appendChild(document.createElement('p'));</script>",
            "dom-limit",
        ),
    ] {
        match r.render_page(html) {
            Err(e) => {
                assert_eq!(e.kind(), kind, "{html}: {e}");
                assert!(e.island().is_none());
            }
            Ok(out) => panic!("{html}: expected {kind}, got {out:?}"),
        }
        // Says after which failure and how long it took: the error alone
        // doesn't.
        let started = Instant::now();
        let next = r
            .render_page("<script>document.title = 'y';</script>")
            .unwrap_or_else(|e| {
                panic!(
                    "the page after {kind} ({html}) failed after {:?} (time limits: \
                     {quick_time:?} after a time limit, {small_time:?} after the others): {e}",
                    started.elapsed()
                )
            });
        assert_eq!(next.report.uncaught, 0);
    }
    assert!(matches!(
        quick.render_page("<script>for (;;) {}</script>"),
        Err(Error::PageTimeLimit)
    ));
}

#[test]
fn a_page_of_ranges_is_limited() {
    let r = renderer(options());
    let most = surimono_dom::DomLimits::DEFAULT_MAX_RANGES;
    for wrap in ["%", "queueMicrotask(() => { % });"] {
        let make = format!("for (let i = 0; i <= {most}; i++) document.createRange();");
        let html = format!(
            "<!doctype html><script>{}</script>",
            wrap.replace('%', &make)
        );
        let e = r.render_page(&html).map(|_| ()).unwrap_err();
        assert!(matches!(e, Error::PageDomLimit { .. }), "{e}");
    }
}

#[test]
fn the_markup_itself_is_limited() {
    let r = renderer(options());
    let deep = "<div>".repeat(5_000);
    match r.render_page(&deep) {
        Err(Error::PageDomLimit { message }) => assert!(message.contains("deeper"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn layout_queries_answer_zeros_by_default() {
    let probe = "<!doctype html><div id=a></div><script>
      const a = document.getElementById('a');
      const r = a.getBoundingClientRect();
      document.body.dataset.got = JSON.stringify([
        r.width, r.right, a.offsetWidth, a.clientHeight, a.scrollTop, a.offsetParent,
        a.getClientRects().length, innerWidth,
        getComputedStyle(a).getPropertyValue('color'),
      ]);
    </script>";
    let out = page(&renderer(options()), probe);
    assert_eq!(out.report.uncaught, 0, "{:?}", out.report);
    assert!(
        // `innerWidth` isn't a layout query: it is the window's size, by
        // default A4's content area (642 CSS px wide; P2-DOM-23).
        out.html.contains("[0,0,0,0,0,null,0,642,&quot;&quot;]")
            || out.html.contains("[0,0,0,0,0,null,0,642,\"\"]"),
        "{}",
        out.html
    );
}

#[test]
fn a_layout_query_can_end_the_render() {
    let r = renderer(options().layout_queries(LayoutQueries::Throw));
    for (query, member) in [
        ("a.getBoundingClientRect()", "getBoundingClientRect"),
        ("a.offsetWidth", "offsetWidth"),
        ("getComputedStyle(a)", "getComputedStyle"),
        ("scrollY", "scrollY"),
    ] {
        // Catching it changes nothing.
        let html = format!(
            "<div id=a></div><script>
               const a = document.getElementById('a');
               try {{ {query}; }} catch (e) {{ document.title = 'caught'; }}
             </script>"
        );
        let e = r.render_page(&html).map(|_| ()).unwrap_err();
        assert!(
            matches!(&e, Error::PageLayoutQuery { member: m } if m.contains(member)),
            "{query}: {e}"
        );
        assert_eq!(e.kind(), "layout-query");
    }
    // A page that doesn't ask renders, on the same renderer.
    assert!(page(&r, "<p>x").html.contains("<p>x</p>"));
}

#[test]
fn same_input_same_output() {
    let html = "<!doctype html><body><script>
        document.body.id = Math.random();
        document.body.title = Date.now() + ':' + new Date().getTimezoneOffset();
        setTimeout(() => { document.body.className = Math.random(); }, 50);
      </script>";
    let opts = || {
        options()
            .seed(7)
            .now_ms(1_700_000_000_000)
            .utc_offset_minutes(540)
    };
    let r = renderer(opts());
    let first = page(&r, html);
    assert_eq!(page(&r, html), first);
    assert_eq!(page(&renderer(opts()), html), first, "a new renderer");
    let threads: Vec<_> = {
        let r = Arc::new(r);
        (0..6)
            .map(|_| {
                let r = Arc::clone(&r);
                std::thread::spawn(move || r.render_page(html).ok())
            })
            .collect()
    };
    for t in threads {
        assert_eq!(t.join().ok().flatten().as_ref(), Some(&first));
    }
    assert_ne!(
        page(&renderer(opts().seed(8)), html).html,
        first.html,
        "the seed reaches the page"
    );
}

#[test]
fn one_render_leaves_nothing_for_the_next() {
    let r = renderer(options().pool_size(1));
    let leaky = "<script>globalThis.left = 1; Object.prototype.polluted = 1;
        document.body.id = 'one';</script>";
    assert!(page(&r, leaky).html.contains("id=\"one\""));
    let out = page(
        &r,
        "<script>document.body.title = typeof left + typeof polluted;</script>",
    );
    assert!(out.html.contains("undefinedundefined"), "{}", out.html);
}

#[test]
fn a_cancel_ends_the_call_at_once() {
    // Pages succeed under this limit, so it scales; a cancel has to end the
    // loop below well before it either way.
    let r = renderer(options().pool_size(1).limits(Limits {
        time: Duration::from_millis(600) * time_scale(),
        ..Limits::default()
    }));
    let cancel = AtomicBool::new(true);
    assert!(matches!(
        r.render_page_cancellable(PAGE, &cancel),
        Err(Error::Cancelled)
    ));
    cancel.store(false, Ordering::Release);
    assert_eq!(
        r.render_page_cancellable(PAGE, &cancel).ok(),
        r.render_page(PAGE).ok()
    );

    let cancel = Arc::new(AtomicBool::new(false));
    let setter = {
        let cancel = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            cancel.store(true, Ordering::Release);
        })
    };
    let started = Instant::now();
    let out = r.render_page_cancellable("<script>for (;;) {}</script>", &cancel);
    let took = started.elapsed();
    let _ = setter.join();
    assert!(matches!(out, Err(Error::Cancelled)), "{out:?}");
    assert!(took < Duration::from_millis(400), "took {took:?}");
    // The same renderer works, at once, and the stop is gone with that page.
    assert_eq!(page(&r, PAGE).report.uncaught, 0);
}

/// A cancel frees the worker: with a time limit of a minute, the next page
/// on a one-worker pool would otherwise wait for it.
#[test]
fn a_cancel_stops_a_running_script_and_goes_no_further() {
    let r = renderer(options().pool_size(1).limits(Limits {
        time: Duration::from_secs(60),
        ..Limits::default()
    }));
    let cancel = Arc::new(AtomicBool::new(false));
    let setter = {
        let cancel = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            cancel.store(true, Ordering::Release);
        })
    };
    let out = r.render_page_cancellable("<script>for (;;) {}</script>", &cancel);
    let _ = setter.join();
    assert!(matches!(out, Err(Error::Cancelled)), "{out:?}");
    let started = Instant::now();
    assert!(page(&r, "<p>x").html.contains("<p>x</p>"));
    assert!(started.elapsed() < Duration::from_secs(20));
}

/// Past the deadline the parse has stopped short of the node limit, the only
/// other way this page can end.
#[test]
fn the_static_parse_has_a_limit() {
    let font = repo().join("fixtures/fonts/NotoSans-Regular.ttf");
    let font = std::fs::read(&font).unwrap_or_else(|e| panic!("{e}"));
    let r = renderer(Options::new().font(font).limits(Limits {
        time: Duration::from_millis(20),
        ..Limits::default()
    }));
    let html = "<p>x</p>".repeat(1_000_000);
    let e = r.render_page(&html).map(|_| ()).unwrap_err();
    assert!(matches!(e, Error::PageTimeLimit), "{e}");
}

/// A cancel frees a one-worker pool: left to run, this parse takes the worker
/// for far longer than the next page is given.
#[test]
fn a_cancel_stops_the_static_parse() {
    let r = renderer(options().pool_size(1).limits(Limits {
        time: Duration::from_secs(60),
        ..Limits::default()
    }));
    let html = format!("<!doctype html><p>{}", "&lt;".repeat(2 << 20));
    let cancel = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(30));
            cancel.store(true, Ordering::Release);
        });
        let out = r.render_page_cancellable(&html, &cancel);
        assert!(matches!(out, Err(Error::Cancelled)), "{out:?}");
    });
    let started = Instant::now();
    assert!(page(&r, "<p>x").html.contains("<p>x</p>"));
    let took = started.elapsed();
    let unstopped = Instant::now();
    let parsed = surimono_dom::Document::parse(&html);
    assert!(parsed.is_ok());
    assert!(took * 4 < unstopped.elapsed(), "took {took:?}");
}

#[test]
fn frames_load_through_the_allowlist() {
    let loads = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&loads);
    let loader = ResourceLoader::new(["frames/"], move |url| {
        counted.fetch_add(1, Ordering::Relaxed);
        match url {
            "frames/a.html" => Ok(b"<p>in the frame</p>".to_vec()),
            _ => Err("no such file".to_owned()),
        }
    });
    let r = renderer(options().resource_loader(loader));
    let out = page(
        &r,
        "<!doctype html><body><iframe id=f src='frames/a.html#part'></iframe>
         <iframe src='other/secret.html'></iframe><iframe src='frames/../secret.html'></iframe>
         <script>
           addEventListener('load', () => {
             const inner = document.getElementById('f').contentDocument;
             document.body.dataset.got = inner.body.textContent;
           });
         </script>",
    );
    assert!(
        out.html.contains("data-got=\"in the frame\""),
        "{}",
        out.html
    );
    assert_eq!(loads.load(Ordering::Relaxed), 1);
    let reasons: Vec<_> = out.report.failed.iter().map(|f| &f.reason).collect();
    assert_eq!(
        reasons,
        [
            &ResourceFailureReason::NotAllowed,
            &ResourceFailureReason::NotAllowed
        ]
    );
    assert!(
        out.report
            .failed
            .iter()
            .all(|f| f.kind == ResourceKind::Script)
    );
}

/// The message a page shows without scripts never reaches a printer, which
/// parses with scripting off, nor does what it does to the page.
#[test]
fn a_noscript_message_never_prints() {
    let path = repo().join("fixtures/real-world/noscript-message/input.html");
    let html = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{e}"));
    let r = renderer(options());
    let out = page(&r, &html);
    assert!(out.html.contains("Delivery report"), "{}", out.html);
    for text in [
        "Please enable JavaScript",
        "Scripts are off",
        "<noscript",
        "display: none",
    ] {
        assert!(!out.html.contains(text), "{text}: {}", out.html);
    }
    printer_parses(&out.html);
}

#[test]
fn a_cancel_reaches_the_islands_after_a_page() {
    let r = renderer(options().bundle("spin", "function entry() { for (;;) {} }", "entry"));
    let marker =
        "<script type=\"application/vnd.surimono+json\" data-renderer=\"spin\">{}</script>";
    let html = format!("<script>document.title = 'y';</script>{marker}");
    let cancel = Arc::new(AtomicBool::new(false));
    let setter = {
        let cancel = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            cancel.store(true, Ordering::Release);
        })
    };
    let out = r.render_page_cancellable(&html, &cancel);
    let _ = setter.join();
    assert!(matches!(out, Err(Error::Cancelled)), "{out:?}");
}

#[test]
fn scripts_load_in_document_order_through_the_loader_only() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let loader = ResourceLoader::new(["js/"], move |url: &str| {
        log.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(url.to_owned());
        match url {
            "js/a.js" => Ok(b"order.push('a');".to_vec()),
            "js/b.js" => Ok(b"order.push('b');".to_vec()),
            _ => Err("no such file".to_owned()),
        }
    });
    let r = renderer(options().resource_loader(loader));
    let out = page(
        &r,
        "<script>const order = [];</script>
         <script src=js/b.js defer></script>
         <script src=js/a.js></script>
         <script src=js/b.js></script>
         <script src=js/missing.js></script>
         <script src=js/../secret.js></script>
         <script src=https://elsewhere.test/x.js></script>
         <script>addEventListener('load', () => { document.body.id = order.join(''); });</script>",
    );
    assert!(out.html.contains("id=\"abb\""), "{}", out.html);
    assert_eq!(
        *seen.lock().unwrap_or_else(|e| e.into_inner()),
        ["js/b.js", "js/a.js", "js/missing.js"],
        "tree order, once per URL, nothing refused"
    );
    let reasons: Vec<_> = out.report.failed.iter().map(|f| f.reason.clone()).collect();
    assert_eq!(
        reasons,
        [
            ResourceFailureReason::Failed("no such file".into()),
            ResourceFailureReason::NotAllowed,
            ResourceFailureReason::NotAllowed,
        ]
    );
}

#[test]
fn a_failed_script_fires_error_and_the_page_goes_on() {
    let out = page(
        &renderer(options()),
        "<script>let e = 0;</script>
         <script src=a.js onerror='e++'></script>
         <script>document.body.id = 'e' + e;</script>",
    );
    assert!(out.html.contains("id=\"e1\""), "{}", out.html);
}

#[test]
fn a_panicking_loader_is_a_report_entry() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let loader = ResourceLoader::new(["x"], move |_: &str| -> Result<Vec<u8>, String> {
        counted.fetch_add(1, Ordering::Relaxed);
        panic!("bug in the caller's loader");
    });
    let r = renderer(options().resource_loader(loader));
    let out = page(&r, "<script src=x></script>");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(out.report.failed_count, 1);
}

/// Many siblings to clear out stay within the page's limits.
#[test]
fn a_page_of_scripts_is_cleared_in_time() {
    let r = renderer(options());
    let html = "<i></i><script></script>".repeat(40_000);
    let out = page(&r, &html);
    assert!(!out.html.contains("<script"));
    assert_eq!(out.html.matches("<i>").count(), 40_000);
}

/// Each `<script src>` of a fixture's page, as written.
fn sources(input: &str) -> Vec<String> {
    input
        .split("src=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .filter(|s| s.ends_with(".js"))
        .map(str::to_owned)
        .collect()
}

/// Renders a real-world fixture page; `None` if the fixtures aren't here.
fn real_world(name: &str, keep: bool) -> Option<(String, PageOutput)> {
    real_world_with(name, keep, true)
}

/// [`real_world`], printer-safe or not.
fn real_world_with(name: &str, keep: bool, safe: bool) -> Option<(String, PageOutput)> {
    let dir = repo().join("fixtures/real-world").join(name);
    let input = std::fs::read_to_string(dir.join("input.html")).ok()?;
    let expected = std::fs::read_to_string(dir.join("reference/dom.html")).ok()?;
    let files: Vec<(String, Vec<u8>)> = sources(&input)
        .into_iter()
        .map(|url| {
            let path = dir.join(&url);
            let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            (url, bytes)
        })
        .collect();
    let time = if cfg!(debug_assertions) { 120 } else { 20 };
    let r = renderer(
        options()
            .resource_loader(ResourceLoader::from_map(files))
            .keep_scripts(keep)
            .printer_safe(safe)
            .limits(Limits {
                time: Duration::from_secs(time),
                memory_bytes: 512 << 20,
                ..Limits::default()
            }),
    );
    Some((expected, page(&r, &input)))
}

/// As crates/dom/tests/real_world.rs: whitespace between tags doesn't matter,
/// and `style` goes last in each tag on both sides, since Chrome adds it
/// lazily (see the note there).
fn normal(html: &str) -> String {
    let squeezed = html.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::with_capacity(squeezed.len());
    let mut rest = squeezed.as_str();
    while let Some(at) = rest.find(" style=\"") {
        let (head, tail) = rest.split_at(at);
        out.push_str(head);
        let body = &tail[" style=\"".len()..];
        let (Some(end), Some(close)) = (body.find('"'), tail.find('>')) else {
            out.push_str(tail);
            return out;
        };
        let attr = &tail[..end + " style=\"\"".len()];
        out.push_str(&tail[attr.len()..close]);
        out.push_str(attr);
        rest = &tail[close..];
    }
    out.push_str(rest);
    out
}

/// The whole road, facade to Chrome's DOM: same tree as the reference with the
/// scripts kept, none of them left without, and twice the same.
fn matches_chrome(name: &str) {
    let Some((expected, kept)) = real_world(name, true) else {
        eprintln!("{name}: no fixture here, skipped");
        return;
    };
    assert_eq!(kept.report.uncaught, 0, "{name}: {:?}", kept.report);
    assert_eq!(kept.report.failed_count, 0, "{name}: {:?}", kept.report);
    let (ours, chrome) = (normal(&kept.html), normal(&expected));
    let at = ours
        .bytes()
        .zip(chrome.bytes())
        .position(|(a, b)| a != b)
        .unwrap_or(ours.len().min(chrome.len()));
    let around = |h: &str| {
        h.chars()
            .skip(at.saturating_sub(80))
            .take(200)
            .collect::<String>()
    };
    assert!(
        ours == chrome,
        "{name}: differs at byte {at}:\n ours: {}\n chrome: {}",
        around(&ours),
        around(&chrome)
    );
    let Some((_, printed)) = real_world(name, false) else {
        return;
    };
    assert!(!printed.html.contains("<script"), "{name}");
    assert_eq!(
        real_world(name, false).map(|r| r.1),
        Some(printed),
        "{name}"
    );
}

#[test]
fn marked_matches_chrome() {
    matches_chrome("marked-report");
}

#[test]
fn highlight_js_matches_chrome() {
    matches_chrome("highlightjs-code");
}

/// fulgur's parse: blitz-dom with a `file:` base, as `parse_inner` sets it up
/// (fulgur 0.40.0 `src/blitz_adapter.rs`), then style resolution, on the 8 MiB
/// of a main thread. Ruby's other threads have 1 MiB: see `render_page`'s docs.
///
/// It runs on one long-lived thread (`on_printer_thread`), as
/// `crates/gfx/tests/fulgur_layout.rs` does: stylo 0.8.0 `Box::leak`s two
/// buffers into thread-locals of every thread that runs a style traversal
/// (`bloom.rs` `BLOOM_KEY`, `sharing/mod.rs` `SHARING_CACHE_KEY`), so a thread
/// per parse lost a pair each time and LeakSanitizer failed this test binary
/// (P2-PKG-04). On a live thread they stay reachable, and only one pair exists.
fn printer_parses(html: &str) {
    let html = html.to_owned();
    on_printer_thread(move || {
        let config = blitz_dom::DocumentConfig {
            base_url: Some("file:///".to_owned()),
            ..blitz_dom::DocumentConfig::default()
        };
        let mut doc = blitz_html::HtmlDocument::from_html(&html, config);
        doc.resolve(0.0);
    });
}

type PrinterJob = Box<dyn FnOnce() + Send>;

/// Runs `f` on the one printer thread, with 8 MiB of stack, and returns its
/// result; a panic in `f` is raised again here. The thread is never joined and
/// its sender lives in a static, so it waits for work until the process ends.
fn on_printer_thread<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
    use std::panic::{self, AssertUnwindSafe};
    use std::sync::mpsc;
    use std::sync::{Mutex, OnceLock};

    static WORKER: OnceLock<Mutex<mpsc::Sender<PrinterJob>>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<PrinterJob>();
        std::thread::Builder::new()
            .name("printer".into())
            .stack_size(8 << 20)
            .spawn(move || {
                for job in rx {
                    job();
                }
            })
            .unwrap_or_else(|e| panic!("could not start the printer thread: {e}"));
        Mutex::new(tx)
    });
    let (done_tx, done_rx) = mpsc::channel();
    let job: PrinterJob = Box::new(move || {
        // The thread outlives a panicking job. The receiver is gone only if
        // the calling test has already panicked, so a failed send is ignored.
        let _ = done_tx.send(panic::catch_unwind(AssertUnwindSafe(f)));
    });
    worker
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .send(job)
        .unwrap_or_else(|_| panic!("the printer thread has stopped"));
    match done_rx.recv() {
        Ok(Ok(r)) => r,
        Ok(Err(p)) => panic::resume_unwind(p),
        Err(_) => panic!("the printer thread has stopped"),
    }
}

/// A fixture page printer-safe and not: the two differ by the sheet the pass
/// adds and by nothing else. Returns the plain page, the safe one, and the
/// sheet's rules. `None` if the fixtures aren't here.
fn safe_and_plain(name: &str) -> Option<(String, String, Vec<String>)> {
    let (_, plain) = real_world_with(name, false, false)?;
    let (_, safe) = real_world_with(name, false, true)?;
    assert_eq!(safe.report, plain.report, "{name}");
    // Twice the same, and the same from a new renderer.
    assert_eq!(
        real_world_with(name, false, true).map(|r| r.1.html),
        Some(safe.html.clone()),
        "{name}"
    );
    let (plain, safe) = (plain.html, safe.html);
    let Some(from) = safe.find("<style>@") else {
        return Some((plain, safe, Vec::new()));
    };
    let to = from + safe[from..].find("</style>").unwrap_or(0) + "</style>".len();
    let sheet = &safe[from + "<style>".len()..to - "</style>".len()];
    let rules = sheet
        .strip_prefix("@namespace s url(http://www.w3.org/2000/svg);")
        .unwrap_or(sheet)
        .strip_prefix("@layer{")
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or_else(|| panic!("{name}: {sheet}"))
        .split_inclusive('}')
        .map(str::to_owned)
        .collect();
    let without = format!("{}{}", &safe[..from], &safe[to..]);
    assert_eq!(without, plain, "{name}: only a sheet is added");
    Some((plain, safe, rules))
}

/// `html` laid out by the printer: Blitz 0.2.4 as fulgur 0.40 sets it up, on
/// a viewport as wide and high as an A4 page at 96 dpi.
fn printer_document(html: &str) -> blitz_html::HtmlDocument {
    let config = blitz_dom::DocumentConfig {
        base_url: Some("file:///".to_owned()),
        ..blitz_dom::DocumentConfig::default()
    };
    let mut doc = blitz_html::HtmlDocument::from_html(html, config);
    let mut viewport = doc.viewport().clone();
    viewport.window_size = (794, 1123);
    doc.set_viewport(viewport);
    doc.resolve(0.0);
    doc
}

/// The elements named `name` in a printer's tree, in tree order.
fn printer_nodes<'d>(doc: &'d blitz_html::HtmlDocument, name: &str) -> Vec<&'d blitz_dom::Node> {
    let (mut found, mut stack) = (Vec::new(), vec![0]);
    while let Some(id) = stack.pop() {
        let node = doc.get_node(id).unwrap_or_else(|| panic!("node {id}"));
        if let blitz_dom::NodeData::Element(e) = &node.data
            && e.name.local.as_ref() == name
        {
            found.push(node);
        }
        stack.extend(node.children.iter().rev().copied());
    }
    found
}

/// How big the printer lays out each `<svg>` of `html`.
fn printed_svg_sizes(html: &str) -> Vec<(f32, f32)> {
    let html = html.to_owned();
    on_printer_thread(move || {
        let doc = printer_document(&html);
        printer_nodes(&doc, "svg")
            .iter()
            .map(|n| (n.final_layout.size.width, n.final_layout.size.height))
            .collect()
    })
}

/// The top and bottom border colours the printer computes for each `<div>`
/// of `html` with a class.
fn printed_border_colours(html: &str) -> Vec<(String, String)> {
    let html = html.to_owned();
    on_printer_thread(move || {
        let doc = printer_document(&html);
        printer_nodes(&doc, "div")
            .iter()
            .filter(|n| n.attr(blitz_dom::local_name!("class")).is_some())
            .filter_map(|n| n.primary_styles())
            .map(|s| {
                (
                    format!("{:?}", s.clone_border_top_color()),
                    format!("{:?}", s.clone_border_bottom_color()),
                )
            })
            .collect()
    })
}

/// `d3-charts` fails in fulgur 0.40 for one thing: its charts are block-level
/// `<svg>`s, which Blitz stretches to the page. Printer-safe, they are the
/// size their attributes say, which is what Chrome prints.
#[test]
fn d3_charts_keep_their_size_in_the_printer() {
    let Some((plain, safe, rules)) = safe_and_plain("d3-charts") else {
        eprintln!("d3-charts: no fixture here, skipped");
        return;
    };
    assert_eq!(
        rules,
        [
            "s|svg[width=\"640\"]:not(s|svg *){width:640px}",
            "s|svg[height=\"208\"]:not(s|svg *){height:208px}"
        ]
    );
    assert_eq!(printed_svg_sizes(&safe), [(640.0, 208.0); 3]);
    // The gap this closes: without the sheet they are as wide as the page.
    for (width, _) in printed_svg_sizes(&plain) {
        assert_eq!(width, 794.0);
    }
}

/// `noscript-message` fails in fulgur 0.40 for one thing: its rows have a
/// bottom border only, which fulgur paints in `border-top-color`.
#[test]
fn a_reports_rows_print_their_border_colour() {
    let Some((plain, safe, rules)) = safe_and_plain("noscript-message") else {
        eprintln!("noscript-message: no fixture here, skipped");
        return;
    };
    assert_eq!(rules, [".row{border-top-color:#d9e2ec}"]);
    let colours = printed_border_colours(&safe);
    assert_eq!(colours.len(), 3, "{colours:?}");
    for (top, bottom) in &colours {
        assert_eq!(top, bottom, "the colour fulgur paints with is the border's");
    }
    for (top, bottom) in printed_border_colours(&plain) {
        assert_ne!(top, bottom, "the gap: {top}");
    }
}

/// A Markdown renderer ends every code block with a newline. Chrome doesn't
/// render it, and it is all that goes.
#[test]
fn a_code_blocks_last_newline_is_left_out() {
    let Some((_, plain)) = real_world_with("marked-report", false, false) else {
        eprintln!("marked-report: no fixture here, skipped");
        return;
    };
    // The page has Japanese text, so the added sheet holds Chrome's
    // `text-autospace` (and nothing else here); the rest is the newline.
    let sheet = "<style>@layer{:root{text-autospace:no-autospace}}</style>";
    let safe = real_world_with("marked-report", false, true).map(|r| {
        assert_eq!(r.1.html.matches(sheet).count(), 1, "{}", r.1.html);
        r.1.html.replacen(sheet, "", 1)
    });
    assert!(plain.html.contains("\n</code></pre>"), "{}", plain.html);
    assert_eq!(
        safe,
        Some(plain.html.replace("\n</code></pre>", "</code></pre>"))
    );
}

/// What the page's own CSS says still wins in the printer, as it does in
/// Chrome over the attributes: the sheet ranks below every author rule.
#[test]
fn author_rules_outrank_the_added_sheet_in_the_printer() {
    let safe = renderer(options());
    let plain = renderer(options().printer_safe(false));
    let svg = "<svg width=\"640\" height=\"208\" viewBox=\"0 0 640 208\"><rect/></svg>";
    // The sizes with the sheet, and without it.
    let sizes = |css: &str| {
        let html = format!(
            "<!doctype html><html><head><title>t</title><style>body {{ margin: 0 }} \
             svg {{ display: block }} {css}</style></head>\
             <body><div class=\"box\">{svg}</div><script>document.title = 'ran';</script></body></html>"
        );
        let out = page(&safe, &html).html;
        assert!(out.contains("<style>@namespace s"), "{out}");
        assert!(!out.contains("style=\""), "{out}");
        let without = page(&plain, &html).html;
        (printed_svg_sizes(&out)[0], printed_svg_sizes(&without)[0])
    };
    let (with, without) = sizes("");
    assert_eq!(with, (640.0, 208.0));
    assert_eq!(without.0, 794.0, "the gap: as wide as the page");
    // The reviewer's counter-example to an inline style: with the common
    // reset in a 200 px box, `height: auto` wins in Chrome (200 by 65). An
    // inline style would make it 208 high; the sheet leaves it as it was.
    let (with, without) = sizes("svg { max-width: 100%; height: auto } .box { width: 200px }");
    assert_eq!(with, without);
    assert_eq!(with.0, 200.0);
    assert_ne!(with.1, 208.0);
    // Whatever an author rule says, in a layer or not, however weak.
    for (css, size) in [
        ("svg { width: 300px }", (300.0, 208.0)),
        (":where(svg) { height: 100px }", (640.0, 100.0)),
        (
            "@layer base { svg { width: 320px; height: 104px } }",
            (320.0, 104.0),
        ),
        ("* { width: 50px; height: 60px }", (50.0, 60.0)),
        // Print media resolved for print, as Chrome prints: the print rule's
        // width, the attribute's height, and no screen rule.
        (
            "@media print { svg { width: 10px } } @media screen { svg { height: 20px } }",
            (10.0, 208.0),
        ),
    ] {
        assert_eq!(sizes(css).0, size, "{css}");
    }
}

/// The option, and what it does to a page with nothing to rewrite: nothing.
#[test]
fn printer_safe_output_can_be_turned_off() {
    let html = "<!doctype html><html><head><title>t</title><style>svg { display: block }</style>\
        </head><body><pre><code>a\n</code></pre><svg width=\"10\" height=\"20\"></svg>\
        <script>document.title = 'ran';</script></body></html>";
    let safe = page(&renderer(options()), html).html;
    let plain = page(&renderer(options().printer_safe(false)), html).html;
    assert_eq!(
        plain,
        "<!doctype html><html><head><title>ran</title><style>svg { display: block }</style>\
         </head><body><pre><code>a\n</code></pre><svg width=\"10\" height=\"20\"></svg>\
         </body></html>"
    );
    assert_eq!(
        safe,
        "<!doctype html><html><head><title>ran</title><style>@namespace s \
         url(http://www.w3.org/2000/svg);@layer{s|svg[width=\"10\"]:not(s|svg *){width:10px}\
         s|svg[height=\"20\"]:not(s|svg *){height:20px}}</style>\
         <style>svg { display: block }</style>\
         </head><body><pre><code>a</code></pre><svg width=\"10\" height=\"20\"></svg>\
         </body></html>"
    );
    assert_eq!(
        page(&renderer(options().printer_safe(true)), html).html,
        safe
    );
    for same in [
        PAGE,
        "<p>x",
        "<!doctype html><title>t</title><table><tr><td>a</table>",
    ] {
        let safe = page(&renderer(options()), same);
        assert_eq!(page(&renderer(options().printer_safe(false)), same), safe);
    }
    // With its scripts kept, a page is its DOM: a script can see everything.
    let kept = |safe| {
        page(
            &renderer(options().keep_scripts(true).printer_safe(safe)),
            html,
        )
    };
    assert_eq!(kept(true), kept(false));
}

/// The printer thread is one thread, kept for the whole run: every parse
/// reuses it, which is what keeps stylo's per-thread buffers reachable.
#[test]
fn printer_parses_share_one_thread() {
    let first = on_printer_thread(|| std::thread::current().id());
    printer_parses("<!doctype html><style>p { color: red }</style><p>x</p>");
    let second = on_printer_thread(|| std::thread::current().id());
    assert_eq!(first, second);
    assert_ne!(first, std::thread::current().id());
    assert_eq!(
        on_printer_thread(|| std::thread::current().name().map(str::to_owned)),
        Some("printer".to_owned())
    );
}

/// How many `script` and `noscript` elements a printer's tree holds outside an
/// HTML template, whose contents stay inert. Text doesn't count, in or out of one.
fn live_scripts(html: &str) -> usize {
    let config = blitz_dom::DocumentConfig {
        base_url: Some("file:///".to_owned()),
        ..blitz_dom::DocumentConfig::default()
    };
    let doc = blitz_html::HtmlDocument::from_html(html, config);
    let (mut live, mut stack) = (0, vec![0]);
    while let Some(id) = stack.pop() {
        let node = doc.get_node(id).unwrap_or_else(|| panic!("node {id}"));
        if let blitz_dom::NodeData::Element(e) = &node.data {
            let name = e.name.local.as_ref();
            if name == "template" && e.name.ns.as_ref() == "http://www.w3.org/1999/xhtml" {
                continue;
            }
            live += usize::from(matches!(name, "script" | "noscript"));
        }
        stack.extend(node.children.iter().copied());
    }
    live
}

/// How many `name` elements a printer's tree holds, templates included: blitz-dom
/// gives a template's `style` to stylo.
fn printer_elements(html: &str, name: &str) -> usize {
    let config = blitz_dom::DocumentConfig {
        base_url: Some("file:///".to_owned()),
        ..blitz_dom::DocumentConfig::default()
    };
    let doc = blitz_html::HtmlDocument::from_html(html, config);
    let (mut found, mut stack) = (0, vec![0]);
    while let Some(id) = stack.pop() {
        let node = doc.get_node(id).unwrap_or_else(|| panic!("node {id}"));
        if let blitz_dom::NodeData::Element(e) = &node.data {
            found += usize::from(e.name.local.as_ref() == name);
        }
        stack.extend(node.children.iter().copied());
    }
    found
}

/// `<!doctype html><body>` with `markup` written into a comment by a script,
/// so it reaches the output whatever the page's own parser makes of it.
fn through_a_comment(markup: &str) -> String {
    let text = serde_json::Value::from(format!("-->{markup}<!--"));
    format!(
        "<!doctype html><body><script>\
         document.body.appendChild(document.createComment({text}));</script>"
    )
}

/// Each case from the review of #143: all reach a printer's parser as markup
/// only that parser reads as such.
#[test]
fn what_counts_is_what_the_printers_parser_makes_of_it() {
    let r = renderer(options());
    let plain = "<!doctype html><body><template><noscript></template>\
        <script>alert(1)</script><noscript>NS</noscript></noscript>x";
    let from_script = "<!doctype html><body><template id=t></template><script>
        const n = document.createElement('noscript');
        n.textContent = '</template><script>alert(1)<\\/script>';
        document.getElementById('t').content.append(n);
    </script>";
    let mut pages = vec![plain.to_owned(), from_script.to_owned()];
    for markup in [
        "<svg><template><script>alert(1)</script><noscript>NS</noscript></template></svg>",
        "<math><annotation-xml encoding=text/html><style><script>alert(1)</script></style>\
         </annotation-xml></math>",
        "<template><noscript></template><script>alert(1)</script></noscript>",
    ] {
        pages.push(through_a_comment(markup));
    }
    for html in pages {
        let out = page(&r, &html);
        assert_eq!(live_scripts(&out.html), 0, "{html}: {}", out.html);
        printer_parses(&out.html);
    }
}

#[test]
fn what_only_a_printer_reads_as_css_is_screened() {
    let r = renderer(options());
    // In template contents, scripting is off for the serializer (HTML §13.3), so
    // the noscript's text is escaped: text in any printer, never a sheet.
    let html = "<!doctype html><body><template><noscript></template>\
         <style>@import 'http://[';</style></noscript>";
    // The count sees a template's contents, so a zero below means something.
    assert_eq!(
        printer_elements("<template><style>p{}</style></template>", "style"),
        1
    );
    let out = page(&r, html);
    assert_eq!(
        printer_elements(&out.html, "style"),
        0,
        "{html}: {}",
        out.html
    );
    assert_eq!(printer_elements(&out.html, "script"), 0, "{}", out.html);
    assert!(
        out.html
            .contains("<noscript>&lt;/template&gt;&lt;style&gt;"),
        "{}",
        out.html
    );
    printer_parses(&out.html);
    for html in [
        // Static, in HTML's raw text: blitz-dom decodes it all the same.
        "<!doctype html><style>@import &quot;http://[&quot;;</style>".to_owned(),
        through_a_comment("<svg><style>@import &quot;http://[&quot;;</style></svg>"),
        // Not a parser's `style`, but blitz-dom goes by the local name.
        through_a_comment("<math><style>@import 'http://[';</style></math>"),
        "<!doctype html><body><script>
           const i = document.createElement('image');
           i.setAttribute('src', 'http://[');
           document.body.append(i);
         </script>"
            .to_owned(),
    ] {
        let out = page(&r, &html);
        assert!(!out.html.contains("http://["), "{html}: {}", out.html);
        printer_parses(&out.html);
    }
    let css = format!(
        "a{{{}{}}}",
        "--x:1;".repeat(4_000),
        "all:inherit;".repeat(2_000)
    );
    let html = format!(
        "<!doctype html><body><template><noscript></template><style>{css}</style></noscript>"
    );
    let out = page(&r, &html);
    assert_eq!(printer_elements(&out.html, "style"), 0, "{}", out.html);
    printer_parses(&out.html);
    let html = through_a_comment(&format!(
        "<svg><style>{}</style></svg>",
        css.replace(';', "&#59 ")
    ));
    let e = r.render_page(&html).map(|_| ()).unwrap_err();
    assert!(matches!(e, Error::PageDomLimit { .. }), "{e}");
}

/// Markup past the depth limit fails with `PageDomLimit`, however it got there.
#[test]
fn markup_only_a_printer_reads_is_limited_too() {
    let r = renderer(options());
    let deep = "<div>".repeat(20_000);
    // Text in template contents (HTML §13.3 escapes it there): no tree to limit.
    let out = page(
        &r,
        &format!("<!doctype html><body><template><noscript></template>{deep}</noscript>"),
    );
    assert_eq!(printer_elements(&out.html, "div"), 0);
    assert_eq!(
        printer_elements("<template><div><div></div></div></template>", "div"),
        2
    );
    printer_parses(&out.html);
    let e = r
        .render_page(&through_a_comment(&format!(
            "<template><noscript></template>{deep}</noscript>"
        )))
        .map(|_| ())
        .unwrap_err();
    assert!(matches!(e, Error::PageDomLimit { .. }), "{e}");
    // The deepest a page may be still reaches the printer, and survives it.
    let html = format!("<!doctype html><body>{}", "<div>".repeat(400));
    printer_parses(&page(&r, &html).html);
}

#[test]
fn the_output_stops_at_its_limit() {
    let set = |n: usize| {
        format!(
            "<!doctype html><body><script>
               const s = '<'.repeat({n});
               for (let i = 0; i < 14; i++)
                 document.body.appendChild(document.createElement('p')).textContent = s;
             </script>"
        )
    };
    // 16 MiB of text per node, past what a page may hold: ends in the script.
    let r = renderer(options());
    let started = Instant::now();
    let e = r.render_page(&set(16 << 20)).map(|_| ()).unwrap_err();
    assert!(matches!(e, Error::PageDomLimit { .. }), "{e}");
    assert!(started.elapsed() < Duration::from_secs(60));
    // Text that fits and escapes to four times the limit.
    let r = renderer(options().limits(Limits {
        output_bytes: 4 << 20,
        time: Duration::from_secs(30),
        ..Limits::default()
    }));
    let e = r.render_page(&set(160 << 10)).map(|_| ()).unwrap_err();
    assert!(matches!(e, Error::PageDomLimit { .. }), "{e}");
    assert!(e.to_string().contains("output limit"), "{e}");
    // Under it, a page is as it was.
    let html = page(&r, "<!doctype html><p>x").html;
    assert!(html.contains("<p>x</p>"), "{html}");
}

#[test]
fn what_follows_the_scripts_has_a_deadline() {
    // Much quicker to write than to read: the parse has to stop part way.
    let font = repo().join("fixtures/fonts/NotoSans-Regular.ttf");
    let font = std::fs::read(&font).unwrap_or_else(|e| panic!("{e}"));
    let r = renderer(Options::new().font(font).pool_size(1).limits(Limits {
        time: Duration::from_millis(300),
        output_bytes: 256 << 20,
        ..Limits::default()
    }));
    let html = "<!doctype html><body><script>
        const s = '<'.repeat(4 << 20);
        for (let i = 0; i < 4; i++)
          document.body.appendChild(document.createElement('p')).textContent = s;
      </script>";
    let started = Instant::now();
    let e = r.render_page(html).map(|_| ()).unwrap_err();
    assert!(matches!(e, Error::PageTimeLimit), "{e}");
    assert!(started.elapsed() < Duration::from_secs(10));
}

/// Serialized comments and raw text aren't escaped, so text can become markup
/// after clean-up has looked at the tree (review of #130).
#[test]
fn text_cant_put_scripts_back() {
    let r = renderer(options());
    for script in [
        "document.body.appendChild(document.createComment(\
         '--><script>alert(1)<\\/script><noscript>NS</noscript><!--'))",
        "document.head.appendChild(document.createElement('style')).textContent = \
         '</style><script>alert(2)<\\/script><noscript>NS</noscript>'",
        "document.body.appendChild(document.createElement('iframe')).textContent = \
         '</iframe><script>alert(3)<\\/script><noscript>NS</noscript>'",
        "document.body.appendChild(document.createElement('xmp')).textContent = \
         '</xmp><script>alert(4)<\\/script><noscript>NS</noscript>'",
        "const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
         svg.appendChild(document.createElement('style')).textContent = \
         '<script>alert(5)<\\/script><noscript>NS</noscript>';
         document.body.appendChild(svg)",
        "const x = 'http://www.w3.org/1999/xhtml';
         document.body.appendChild(document.createElementNS(x, 'SCRIPT')).textContent = 'alert(6)';
         document.body.appendChild(document.createElementNS(x, 'NOSCRIPT')).textContent = 'NS';",
    ] {
        let html = format!("<!doctype html><body><script>{script}</script>");
        let out = page(&r, &html);
        assert_eq!(out.report.uncaught, 0, "{script}: {:?}", out.report);
        let lower = out.html.to_ascii_lowercase();
        assert!(!lower.contains("alert("), "{script}: {}", out.html);
        assert!(!lower.contains("<noscript"), "{script}: {}", out.html);
    }
}

#[test]
fn text_cant_outgrow_the_documents_limits() {
    let r = renderer(options());
    let html = "<!doctype html><body><script>
        document.body.appendChild(document.createComment('-->' + '<div>'.repeat(20000) + '<!--'));
        </script>";
    let e = r.render_page(html).map(|_| ()).unwrap_err();
    assert!(matches!(e, Error::PageDomLimit { .. }), "{e}");
}

#[test]
fn what_a_script_writes_cant_crash_the_printer() {
    let r = renderer(options());
    let out = page(
        &r,
        r#"<!doctype html><head><style id=s></style><body><p id=a>x</p>
        <script>
          document.getElementById('s').textContent = '@import "http://["; @font-face { src: url("http://[") }';
          document.getElementById('a').style.setProperty('background-image', 'url("http://[")');
          const i = document.createElement('img');
          i.setAttribute('src', 'http://[');
          document.body.append(i);
          const l = document.createElement('link');
          l.rel = 'stylesheet'; l.setAttribute('href', 'http://[');
          document.head.append(l);
        </script>"#,
    );
    assert!(!out.html.contains("http://["), "{}", out.html);
    printer_parses(&out.html);
}

#[test]
fn more_css_than_a_printer_can_take_is_a_typed_error() {
    let r = renderer(options());
    let e = r
        .render_page(
            "<!doctype html><body><script>
              const s = document.createElement('style');
              s.textContent = 'a{' + '--x:1;'.repeat(3000) + 'all:inherit;'.repeat(1000) + '}';
              document.head.append(s);
            </script>",
        )
        .map(|_| ())
        .unwrap_err();
    assert!(matches!(e, Error::PageDomLimit { .. }), "{e}");
}

#[test]
fn style_attributes_print_as_the_page_left_them() {
    let r = renderer(options());
    let out = page(
        &r,
        r#"<!doctype html><body><p id=a style="color: red">x</p><svg style="fill: blue"></svg>
        <script>document.getElementById('a').style.marginTop = '1px';</script>"#,
    );
    assert!(
        out.html
            .contains(r#"<p id="a" style="color: red; margin-top: 1px;">"#),
        "{}",
        out.html
    );
    assert!(
        out.html.contains(r#"<svg style="fill: blue">"#),
        "{}",
        out.html
    );
}

#[test]
fn a_stylesheet_comes_out_as_a_style_element() {
    let loader = || {
        ResourceLoader::new(["/css/"], |url: &str| match url {
            "/css/a.css" => Ok(b"p{color:red}/*</style><b>*/".to_vec()),
            _ => Err("no such file".to_owned()),
        })
    };
    let r = renderer(options().resource_loader(loader()));
    let links = r#"<!doctype html><link rel="stylesheet" href="/css/a.css" media="print">
        <link rel="stylesheet" href="/css/none.css">
        <link rel="icon" href="/i.png"><body><script>
          const l = document.createElement('link');
          l.rel = 'stylesheet'; l.href = '/css/gone.css';
          document.head.append(l);
        </script>"#;
    let out = page(&r, links);
    // Q-PKG-12: the `<style>` keeps the link's attributes, so a selector
    // that reads them matches it as it matched the link; Chromium 153
    // prints both alike (the PR's probe pages). The `</` in a comment is
    // escaped, which means the same there. With no CSS left unread, the
    // printer-safe output resolves its print media.
    assert!(
        out.html.contains(
            r#"<style rel="stylesheet" href="/css/a.css" media="all">p{color:red}/*<\/style><b>*/</style>"#
        ),
        "{}",
        out.html
    );
    assert!(out.html.contains("i.png"), "{}", out.html);
    // A sheet the loader can't give is a sheet Chromium can't load either:
    // an empty `<style>`, as empty as the link was.
    assert!(
        out.html
            .contains(r#"<style rel="stylesheet" href="/css/none.css"></style>"#),
        "{}",
        out.html
    );
    assert!(
        out.html
            .contains(r#"<style rel="stylesheet" href="/css/gone.css"></style>"#),
        "{}",
        out.html
    );
    let urls: Vec<_> = out.report.failed.iter().map(|f| f.url.as_str()).collect();
    assert_eq!(urls, ["/css/none.css", "/css/gone.css"]);
    assert!(
        out.report
            .failed
            .iter()
            .all(|f| f.kind == ResourceKind::Stylesheet)
    );
    // Off the list isn't surimono's to load or to take away; and its CSS,
    // which a browser applies, may tell a link from a style: every link
    // stays as written, and the report says which surimono had.
    let off = links.replace(
        "<link rel=\"icon\"",
        "<link rel=\"stylesheet\" href=\"https://x.example/b.css\"><link rel=\"icon\"",
    );
    let out = page(&r, &off);
    assert!(out.html.contains("https://x.example/b.css"), "{}", out.html);
    assert!(!out.html.contains("<style"), "{}", out.html);
    let failed: Vec<_> = out
        .report
        .failed
        .iter()
        .map(|f| (f.url.as_str(), f.reason.clone()))
        .collect();
    assert_eq!(
        failed,
        [
            (
                "/css/none.css",
                ResourceFailureReason::Failed("no such file".into())
            ),
            (
                "/css/gone.css",
                ResourceFailureReason::Failed("no such file".into())
            ),
            (
                "/css/a.css",
                ResourceFailureReason::LeftAsWritten(
                    "the page links a style sheet surimono can't read".into()
                )
            ),
        ]
    );
    // Without a loader they stay for the printer.
    let out = page(&renderer(options()), "<link rel=stylesheet href=a.css>");
    assert!(out.html.contains("href=\"a.css\""), "{}", out.html);
}

#[test]
fn a_load_function_runs_on_the_calling_thread() {
    let r = renderer(options());
    let me = std::thread::current().id();
    let mut asked = Vec::new();
    let mut load = |url: &str| {
        assert_eq!(std::thread::current().id(), me);
        asked.push(url.to_owned());
        match url {
            "/a.js" => Ok(b"document.title = 'loaded';".to_vec()),
            "/a.css" => Ok(b"p{color:red}".to_vec()),
            _ => Err("no".to_owned()),
        }
    };
    let cancel = AtomicBool::new(false);
    let out = r
        .render_page_loading(
            "<title>x</title><link rel=stylesheet href=/a.css>
             <script src=/a.js></script><script src=/b.js></script>
             <script src=https://elsewhere.example/c.js></script>",
            &["/".to_owned()],
            &mut load,
            &cancel,
        )
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(out.html.contains("<title>loaded</title>"), "{}", out.html);
    assert!(
        out.html
            .contains(r#"<style rel="stylesheet" href="/a.css">p{color:red}</style>"#),
        "{}",
        out.html
    );
    // The page runs scripts, so its linked sheet is loaded before them, for
    // them to read (P2-DOM-26), and not again when the page is finished.
    assert_eq!(asked, ["/a.css", "/a.js", "/b.js"]);
    assert_eq!(out.report.failed_count, 2);
}

/// `createElementNS` keeps the case; the printer's parser and these checks
/// don't care.
#[test]
fn a_stylesheet_is_found_in_any_case() {
    let loader = ResourceLoader::from_map([("a.css", b"p{color:red}".to_vec())]);
    let r = renderer(options().resource_loader(loader));
    let out = page(
        &r,
        "<!doctype html><body><script>
           const l = document.createElementNS('http://www.w3.org/1999/xhtml', 'LINK');
           l.setAttribute('rel', 'stylesheet');
           l.setAttribute('href', 'a.css');
           document.body.append(l);
         </script>",
    );
    assert!(
        out.html
            .contains(r#"<style rel="stylesheet" href="a.css">p{color:red}</style>"#),
        "{}",
        out.html
    );
}

#[test]
fn links_to_one_big_file_are_charged_and_the_rest_stay_as_written() {
    let loader = ResourceLoader::from_map([("x/a.css", vec![b' '; 1 << 20])]);
    // `options()`'s time, scaled for slow builds: `..Limits::default()`
    // alone set the default 2 s, and under ASan (time scale 4) the second
    // pass, which writes in the three sheets past the first pass's 1 MiB,
    // ran out of it once on main (1fe58164): one more line in the report,
    // `PageTimeLimit` for `x/a.css`. What this test is about is the room,
    // not the speed.
    let r = renderer(options().resource_loader(loader).limits(Limits {
        memory_bytes: 10 << 20,
        time: Duration::from_secs(20) * time_scale(),
        ..Limits::default()
    }));
    let html = format!(
        "<!doctype html><body>{}",
        "<link rel=stylesheet href=x/a.css>".repeat(2_000)
    );
    let out = page(&r, &html);
    let mut reasons = std::collections::BTreeMap::new();
    for f in &out.report.failed {
        *reasons
            .entry(format!("{:?} {}", f.reason, f.url))
            .or_insert(0) += 1;
    }
    let why = format!(
        "{} failed in all; the first 64: {reasons:?}",
        out.report.failed_count
    );
    // Q-PKG-13: each use is a load (1 MiB) and, written in, 4 MiB more for
    // finishing the page: room for two in 10 MiB, and no room left to load
    // a third.
    assert_eq!(
        out.html.matches("<style ").count(),
        2,
        "room for two; {why}"
    );
    // Q-PKG-12: the rest stay as written, for the printer (the loader
    // gave them, so their CSS is known and was looked through once).
    assert_eq!(out.html.matches("<link ").count(), 1_998, "{why}");
    assert_eq!(out.report.failed_count, 1_998, "{why}");
    let reason = &out.report.failed[0];
    assert_eq!(reason.kind, ResourceKind::Stylesheet);
    assert_eq!(reason.reason, ResourceFailureReason::TooLarge);
}

#[test]
fn a_cancel_ends_a_page_at_its_next_load() {
    let r = renderer(options());
    let cancel = AtomicBool::new(false);
    let mut calls = 0;
    let mut load = |_: &str| {
        calls += 1;
        cancel.store(true, Ordering::Release);
        Ok(Vec::new())
    };
    let out = r.render_page_loading(
        "<script src=/a.js></script><script src=/b.js></script>",
        &["/".to_owned()],
        &mut load,
        &cancel,
    );
    assert!(matches!(out, Err(Error::Cancelled)), "{out:?}");
    assert_eq!(calls, 1);
}

/// Q-PKG-07: an `@import` loads through the loader, resolved against the
/// sheet that names it, and is written in with its conditions, so the print
/// media of what it brings is resolved too.
#[test]
fn imports_are_written_in_with_their_conditions() {
    let loader = ResourceLoader::new(["css/"], |url: &str| match url {
        "css/main.css" => {
            Ok(b"@import 'parts/p.css' layer(p); .m{background:url(img/m.png)}".to_vec())
        }
        "css/parts/p.css" => {
            Ok(b"@import '../q.css' print; @media print{.p{color:green}}".to_vec())
        }
        "css/q.css" => Ok(b".q{color:green}".to_vec()),
        _ => Err("no such file".to_owned()),
    });
    let r = renderer(options().resource_loader(loader));
    let out = page(
        &r,
        "<!doctype html><title>t</title><link rel=stylesheet href=css/main.css><p class=p>x",
    );
    assert!(
        out.html.contains(
            "<style rel=\"stylesheet\" href=\"css/main.css\">@layer p{@media all{.q{color:green}\n} @media all{.p{color:green}}\n} .m{background:url(\"css/img/m.png\")}</style>"
        ),
        "{}",
        out.html
    );
    assert_eq!(out.report.failed_count, 0);
    // Plain output gets the sheets too, with its media as written.
    let plain = renderer(
        options()
            .printer_safe(false)
            .resource_loader(ResourceLoader::from_map([("a.css", b".a{}".to_vec())])),
    );
    let out = page(&plain, "<style>@import 'a.css' print;</style>");
    assert!(
        out.html.contains("<style>@media print{.a{}\n}</style>"),
        "{}",
        out.html
    );
}

#[test]
fn a_data_sheet_needs_no_loader_when_the_output_is_printer_safe() {
    let html = "<!doctype html><title>t</title><link rel=stylesheet href=\"data:text/css,@media%20print%7B.a%7Bcolor:green%7D%7D\"><style>@import url('data:text/css;base64,LmJ7fQ==') screen;</style>";
    let out = page(&renderer(options()), html);
    assert!(
        out.html.contains(">@media all{.a{color:green}}</style>"),
        "{}",
        out.html
    );
    assert!(
        out.html.contains("<style>@media not all{.b{}\n}</style>"),
        "{}",
        out.html
    );
    // The plain output with no loader is the DOM.
    let out = page(&renderer(options().printer_safe(false)), html);
    assert!(
        out.html.contains("<link rel=\"stylesheet\""),
        "{}",
        out.html
    );
    assert!(out.html.contains("@import url('data:"), "{}", out.html);
}

#[test]
fn imports_stay_where_the_css_may_show_their_style() {
    let loader = ResourceLoader::from_map([(
        "a.css",
        b"head, style { display: block } @media print { .a { color: green } }".to_vec(),
    )]);
    let r = renderer(options().resource_loader(loader));
    let out = page(
        &r,
        "<!doctype html><title>t</title><style>@import 'a.css';</style>",
    );
    assert!(
        out.html.contains("<style>@import 'a.css';</style>"),
        "{}",
        out.html
    );
}

#[test]
fn imports_past_the_bounds_leave_the_page_as_it_was() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let loader = ResourceLoader::new(["x/"], move |url: &str| {
        counted.fetch_add(1, Ordering::Relaxed);
        Ok(format!("@import '{url}?';").into_bytes())
    });
    let r = renderer(options().resource_loader(loader));
    let html = format!(
        "<!doctype html><title>t</title><style>{}</style><style>@import 'x/a.css';</style>",
        "@import 'x/b.css';".repeat(100_000)
    );
    let out = page(&r, &html);
    assert_eq!(out.html.matches("@import 'x/b.css';").count(), 100_000);
    assert!(
        out.html.contains("<style>@import 'x/a.css';</style>"),
        "{}",
        &out.html[out.html.len() - 200..]
    );
    // Each chain stops 8 deep (each sheet imports a new URL under it), and
    // the first sheet that can't be written in ends its `<style>`'s tries.
    assert_eq!(calls.load(Ordering::Relaxed), 2 * 8);
}

/// Review of #217, B5: the imports get only the time the page has left once
/// it is finished as it was before they were followed. Out of time, the page
/// is that, and the report says why its import stayed.
#[test]
fn imports_out_of_time_leave_the_page_as_it_was() {
    let time = Duration::from_secs(1) * time_scale();
    let loader = ResourceLoader::new(["x/"], move |url: &str| {
        if url == "x/slow.css" {
            std::thread::sleep(time + Duration::from_millis(500));
        }
        Ok(b".a{color:green}".to_vec())
    });
    let r = renderer(options().resource_loader(loader).limits(Limits {
        time,
        ..Limits::default()
    }));
    let out = page(
        &r,
        "<!doctype html><title>t</title><link rel=stylesheet href=x/fast.css><style>@import 'x/slow.css' print;</style><p class=a>x",
    );
    // Q-PKG-12, review of #221 (B1): the import that didn't load in time may
    // show `<style>`s (Chromium prints their text then, and none for a
    // link), so the link stays as written too, and both are reported.
    assert!(
        out.html.contains(
            "<link rel=\"stylesheet\" href=\"x/fast.css\"><style>@import 'x/slow.css' print;</style>"
        ),
        "{}",
        out.html
    );
    let lines: Vec<_> = out
        .report
        .failed
        .iter()
        .map(|f| (f.url.as_str(), f.kind, f.reason.clone()))
        .collect();
    assert_eq!(
        lines,
        [
            (
                "x/slow.css",
                ResourceKind::Stylesheet,
                ResourceFailureReason::PageTimeLimit
            ),
            (
                "x/fast.css",
                ResourceKind::Stylesheet,
                ResourceFailureReason::PageTimeLimit
            ),
        ]
    );
}

/// Review of #217, B2: a page's own `<style>` text means what it meant.
/// `\</x` is an identifier `<` then `/x`; `\<\/x` would be one identifier.
#[test]
fn a_pages_own_style_text_is_never_escaped() {
    let r = renderer(options().resource_loader(ResourceLoader::from_map([(
        "a.css",
        b".a::after{content:'</p>'}".to_vec(),
    )])));
    for (style, kept) in [
        (
            "@import \"data:text/css,\";p:not(\\</x){color:#c00}",
            "@import \"data:text/css,\";p:not(\\</x){color:#c00}",
        ),
        (
            "@import 'a.css';p:not(\\</x){color:#c00}",
            "@import 'a.css';p:not(\\</x){color:#c00}",
        ),
        (
            "@import 'a.css';.b::after{content:'</b>'}",
            ".a::after{content:'<\\/p>'}\n.b::after{content:'</b>'}",
        ),
    ] {
        let out = page(
            &r,
            &format!(
                "<!doctype html><meta charset=utf-8><title>t</title><style>{style}</style><p>a"
            ),
        );
        assert!(
            out.html.contains(&format!("<style>{kept}</style>")),
            "{style}: {}",
            out.html
        );
    }
}

/// Review of #217, B7: a slow loader's imports stop at the page's time limit,
/// as its links do: the page is what it is without them, at the limit plus
/// the load in hand.
#[test]
fn slow_import_loads_stop_at_the_time_limit() {
    let time = Duration::from_secs(1) * time_scale();
    let each = Duration::from_millis(30);
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let loader = ResourceLoader::new(["x/"], move |_: &str| {
        counted.fetch_add(1, Ordering::Relaxed);
        std::thread::sleep(each);
        Ok(b".a{color:red}".to_vec())
    });
    let r = renderer(options().resource_loader(loader).limits(Limits {
        time,
        ..Limits::default()
    }));
    let imports: String = (0..200).map(|i| format!("@import 'x/{i}.css';")).collect();
    let started = Instant::now();
    let out = page(
        &r,
        &format!("<!doctype html><title>t</title><style>{imports}</style><p>x"),
    );
    let took = started.elapsed();
    assert!(out.html.contains(&imports), "the imports stay as written");
    assert_eq!(
        out.report.failed[0].reason,
        ResourceFailureReason::PageTimeLimit
    );
    let most = (time.as_millis() / each.as_millis()) as usize + 1;
    assert!(calls.load(Ordering::Relaxed) <= most, "{calls:?} loads");
    assert!(
        took < time + each + Duration::from_secs(1) * time_scale(),
        "{took:?}"
    );
}

/// Review of #217: a linked sheet's plain relative URLs are rebased on the
/// cheap path; one whose URLs all need the checked path past the page's cap
/// stays as before links were rebased, and the report says so.
#[test]
fn a_linked_sheet_with_too_many_checked_urls_stays_as_written() {
    let plain: String = (0..20_000)
        .map(|i| format!(".p{i}{{background:url(img/p{i}.png)}}"))
        .collect();
    let dotted: String = (0..5_000)
        .map(|i| format!(".d{i}{{background:url(./img/d{i}.png)}}"))
        .collect();
    let r = renderer(options().resource_loader(ResourceLoader::from_map([
        ("css/plain.css", plain.into_bytes()),
        ("css/dotted.css", dotted.clone().into_bytes()),
    ])));
    let out = page(
        &r,
        "<!doctype html><title>t</title><link rel=stylesheet href=css/plain.css><link rel=stylesheet href=css/dotted.css><p>x",
    );
    assert!(
        out.html
            .contains(".p19999{background:url(\"css/img/p19999.png\")}")
    );
    // Q-PKG-12: past the cap the sheet's link stays as written, for the
    // printer to resolve its URLs against the sheet.
    assert!(!out.html.contains(&dotted), "not written in");
    assert!(
        out.html
            .contains(r#"<link rel="stylesheet" href="css/dotted.css">"#),
        "{}",
        out.html
    );
    assert_eq!(out.report.failed_count, 1, "{:?}", out.report.failed);
    assert_eq!(out.report.failed[0].url, "css/dotted.css");
    assert_eq!(
        out.report.failed[0].reason,
        ResourceFailureReason::UrlsNotRebased
    );
}

/// Review of #217: a linked sheet past the first pass's budget (1 MiB) is
/// rebased in the second pass, in the time the page has left; out of time,
/// the page is what it was before links' URLs were rebased, and the report
/// says so.
#[test]
fn a_large_linked_sheets_urls_are_rebased_in_the_time_left() {
    let big: String = (0..60_000)
        .map(|i| format!(".p{i}{{background:url(img/p{i}.png)}}"))
        .collect();
    assert!(big.len() > 1 << 20);
    let loader = || ResourceLoader::from_map([("css/big.css", big.clone().into_bytes())]);
    let html = "<!doctype html><title>t</title><link rel=stylesheet href=css/big.css><p>x";
    // Review of #217: this half is about what the rebase writes, not its
    // speed (a 2 MB rewrite took 1.4 to 1.9 s in a debug build under load),
    // so it gets time to spare on any runner.
    let generous = renderer(options().resource_loader(loader()).limits(Limits {
        time: Duration::from_secs(30) * time_scale(),
        ..Limits::default()
    }));
    let out = page(&generous, html);
    assert!(
        out.html
            .contains(".p59999{background:url(\"css/img/p59999.png\")}")
    );
    assert_eq!(out.report.failed_count, 0, "{:?}", out.report.failed);
    // With a deadline the first pass may only just meet, the page is
    // either rebased or reported as out of time, never both or neither
    // (and where even the first pass misses it, it fails as before). Out
    // of time, the link stays as written (Q-PKG-12).
    let quick = renderer(options().resource_loader(loader()).limits(Limits {
        time: Duration::from_millis(150) * time_scale(),
        ..Limits::default()
    }));
    if let Ok(out) = quick.render_page(html) {
        let rebased = out.html.contains("url(\"css/img/p59999.png\")");
        assert!(
            rebased
                || out
                    .html
                    .contains(r#"<link rel="stylesheet" href="css/big.css">"#),
            "{}",
            &out.html[..out.html.len().min(500)]
        );
        let reported =
            out.report.failed.iter().any(|f| {
                f.reason == ResourceFailureReason::PageTimeLimit && f.url == "css/big.css"
            });
        assert!(
            rebased != reported,
            "rebased {rebased}, reported {reported}"
        );
    }
}
