//! P2-DOM-26: a page's scripts see its linked style sheets, as a parser's
//! scripts do in Chromium, which makes them wait for the sheets before them
//! (HTML's "script-blocking style sheet"). The sheets come from the same
//! loads the finish pass writes in: the loader is asked for each URL once,
//! the room a sheet takes is taken once, and the page prints as it did.
//!
//! Expected values are Chromium 153.0.8010.12's for the same pages
//! (`/home/claude/evidence/p2-dom-26/`, `chrome-153.tsv`, and #221's probe
//! `script-cssom-link`), or what the page printed before this change where
//! only the order of the work changed.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use surimono::{
    Limits, Options, PageOutput, Renderer, ResourceFailureReason, ResourceKind, ResourceLoader,
};

const HEAD: &str = "<!doctype html><html><head><meta charset=utf-8><title>t</title>";

fn options(limits: Limits) -> Options {
    let font =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fonts/NotoSans-Regular.ttf");
    let bytes = std::fs::read(&font).unwrap_or_else(|e| panic!("{}: {e}", font.display()));
    Options::new().font(bytes).pool_size(1).limits(limits)
}

/// `SURIMONO_TEST_TIME_SCALE`, which a slow build (ASan's job) sets: an
/// integer of at least 1, default 1, so a typo can't run unscaled.
fn time_scale() -> u32 {
    match std::env::var("SURIMONO_TEST_TIME_SCALE") {
        Err(std::env::VarError::NotPresent) => 1,
        Err(e) => panic!("SURIMONO_TEST_TIME_SCALE: {e}"),
        Ok(s) if s.is_empty() => 1,
        Ok(s) => match s.parse::<u32>() {
            Ok(n) if n >= 1 => n,
            _ => panic!("SURIMONO_TEST_TIME_SCALE must be an integer of at least 1, not {s:?}"),
        },
    }
}

/// `d` times [`time_scale`]: a bound on how long the test's own machine
/// takes, never one of the product's limits.
fn scaled(d: Duration) -> Duration {
    d * time_scale()
}

fn roomy() -> Limits {
    Limits {
        time: scaled(Duration::from_secs(20)),
        ..Limits::default()
    }
}

type Asked = Arc<Mutex<Vec<String>>>;

/// A loader serving `files` (anything else fails), allowing every URL, that
/// waits `wait` before each answer; and the URLs it was asked for, in order.
fn loader(files: &[(&str, String)], wait: Duration) -> (ResourceLoader, Asked) {
    let asked: Asked = Arc::new(Mutex::new(Vec::new()));
    let served: HashMap<String, String> = files
        .iter()
        .map(|(u, t)| ((*u).to_owned(), t.clone()))
        .collect();
    let log = Arc::clone(&asked);
    let mut allow: Vec<String> = served.keys().cloned().collect();
    allow.push("missing.css".to_owned());
    allow.sort();
    let loader = ResourceLoader::new(allow, move |url| {
        log.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(url.to_owned());
        std::thread::sleep(wait);
        served
            .get(url)
            .map(|t| t.clone().into_bytes())
            .ok_or_else(|| "404".to_owned())
    });
    (loader, asked)
}

fn render(page: &str, files: &[(&str, String)], limits: Limits) -> (PageOutput, Vec<String>) {
    let (loader, asked) = loader(files, Duration::ZERO);
    let renderer =
        Renderer::new(options(limits).resource_loader(loader)).unwrap_or_else(|e| panic!("{e}"));
    let out = renderer
        .render_page(page)
        .unwrap_or_else(|e| panic!("{page}: {e}"));
    let asked = asked.lock().unwrap_or_else(|e| e.into_inner()).clone();
    (out, asked)
}

/// The text of the page's `<p id=o>`.
fn shown(out: &PageOutput) -> &str {
    let at = out.html.find("<p id=\"o\">").expect("the page's #o") + 10;
    let end = out.html[at..].find("</p>").expect("#o's end");
    &out.html[at..at + end]
}

const PROBE: &str = "<script>var l=document.querySelector('link');document.getElementById('o').textContent=[document.styleSheets.length,!!l.sheet,l.tagName,document.styleSheets[0]&&document.styleSheets[0].ownerNode.tagName,l.href.slice(-5),l.sheet&&l.sheet.cssRules.length].join()</script>";

#[test]
fn a_script_sees_the_sheet_that_is_written_in_and_it_loads_once() {
    // #221's `script-cssom-link`: Chromium 153 `2,true,LINK,STYLE,a.css`
    // (and the rules: `basic`). On main: `1,false,…`.
    let page = format!(
        "{HEAD}<style>p{{margin:2px}}</style><link rel=stylesheet href=a.css><link rel=stylesheet href=a.css></head><body><p id=o>?</p>{PROBE}</body></html>"
    );
    let a = ("a.css", "p { color: red; }\n.x { margin: 1px; }".to_owned());
    let (out, asked) = render(&page, &[a], roomy());
    assert_eq!(shown(&out), "3,true,LINK,STYLE,a.css,2");
    assert_eq!(asked, ["a.css"], "one load for the scripts and the page");
    assert_eq!(out.html.matches("p { color: red; }").count(), 2);
    assert!(!out.html.contains("<link"), "{}", out.html);
    assert!(out.report.failed.is_empty(), "{:?}", out.report.failed);
}

#[test]
fn the_page_and_its_report_are_what_they_were_without_a_script() {
    // The sheets the scripts read are the ones the finish pass would load:
    // the same output (but the script's own text), and the same report, as
    // the same page with a script that reads nothing.
    let links = "<link rel=stylesheet href=a.css><link rel=stylesheet href=missing.css><link rel=stylesheet href=off.css><link rel=stylesheet href=i.css media=print><link rel=\"alternate stylesheet\" title=t href=b.css>";
    let files = [
        ("a.css", "p { color: red; }".to_owned()),
        ("b.css", "p { color: blue; }".to_owned()),
        (
            "i.css",
            "@import url(\"a.css\");\n@import url(\"c.css\");\nq { top: 1px; }".to_owned(),
        ),
        ("c.css", ".c { left: 0; }".to_owned()),
    ];
    let reading = format!(
        "{HEAD}{links}</head><body><p id=o>?</p><script>var n=0;for(var i=0;i<document.styleSheets.length;i++)n+=document.styleSheets[i].cssRules.length;addEventListener('load',function(){{document.getElementById('o').textContent=n}})</script></body></html>"
    );
    let quiet = reading.replace("cssRules.length", "href.length*0");
    let (read, read_asked) = render(&reading, &files, roomy());
    let (plain, plain_asked) = render(&quiet, &files, roomy());
    // `missing.css` is an empty sheet, `off.css` (off the list) too; the
    // print and alternate ones weren't there yet at the script.
    assert_eq!(shown(&read), "1");
    assert_eq!(shown(&plain), "0");
    assert_eq!(read.html.replace(">1<", ">0<"), plain.html);
    assert_eq!(read.report.failed, plain.report.failed);
    assert_eq!(read_asked, plain_asked);
    let mut once = read_asked.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), read_asked.len(), "{read_asked:?}");
}

#[test]
fn a_sheet_read_by_the_scripts_takes_its_room_once() {
    // Written in, a sheet takes 1 byte a byte for its load and 4 for the
    // finish pass (#225): a page whose limit has room for that and less than
    // another load still has its link written in.
    let css: String = (0..120_000).map(|i| format!(".c{i}{{top:0}}\n")).collect();
    let len = css.len();
    let page = format!(
        "{HEAD}<link rel=stylesheet href=a.css></head><body><p id=o>?</p>{PROBE}</body></html>"
    );
    let page = page.replace("l.sheet&&l.sheet.cssRules.length", "l.sheet&&l.sheet.href");
    for (room, written) in [(5 * len + len / 2, true), (5 * len - 64, false)] {
        let limits = Limits {
            memory_bytes: room,
            ..roomy()
        };
        let (out, asked) = render(&page, &[("a.css", css.clone())], limits);
        assert_eq!(asked, ["a.css"]);
        assert_eq!(
            !out.html.contains("<link"),
            written,
            "room {room} for {len}"
        );
        assert_eq!(shown(&out), "1,true,LINK,LINK,a.css,a.css");
        if !written {
            assert_eq!(out.report.failed[0].reason, ResourceFailureReason::TooLarge);
        }
    }
}

#[test]
fn a_page_without_a_script_or_a_link_asks_as_before() {
    // No script: nothing asked before the finish pass, in the same order.
    let page = format!(
        "{HEAD}<link rel=stylesheet href=b.css><link rel=stylesheet href=a.css></head><body><p id=o>x</p></body></html>"
    );
    let files = [
        ("a.css", "p{top:0}".to_owned()),
        ("b.css", "q{top:0}".to_owned()),
    ];
    let (out, asked) = render(&page, &files, roomy());
    assert_eq!(asked, ["b.css", "a.css"]);
    assert!(
        out.html
            .contains("<style rel=\"stylesheet\" href=\"b.css\">q{top:0}</style>")
    );
}

#[test]
fn links_a_script_moves_are_the_finish_passes() {
    // A script removes the links it was given and adds others: the finish
    // pass loads what the page ends with, as before; the removed link's
    // sheet was loaded for the scripts (Chromium loaded it too), once.
    let page = format!(
        "{HEAD}<link rel=stylesheet href=a.css></head><body><p id=o>?</p><script>var s=document.querySelector('link').sheet.cssRules.length;document.querySelector('link').remove();var l=document.createElement('link');l.rel='stylesheet';l.href='b.css';document.head.appendChild(l);document.getElementById('o').textContent=s+','+(l.sheet===null)+','+document.styleSheets.length</script></body></html>"
    );
    let files = [
        ("a.css", "p{top:0}".to_owned()),
        ("b.css", "q{top:1px}".to_owned()),
    ];
    let (out, asked) = render(&page, &files, roomy());
    assert_eq!(shown(&out), "1,true,0");
    assert_eq!(asked, ["a.css", "b.css"]);
    assert!(out.html.contains("q{top:1px}") && !out.html.contains("p{top:0}"));
}

#[test]
fn many_links_hold_to_the_load_caps() {
    // 3,000 links to 1,500 sheets: past 1,000 loads the rest fail, for the
    // scripts (empty sheets) and the report alike, and the page renders.
    let mut links = String::new();
    let mut files = Vec::new();
    for i in 0..1_500 {
        links.push_str(&format!(
            "<link rel=stylesheet href=s{i}.css><link rel=stylesheet href=s{i}.css>"
        ));
        files.push((format!("s{i}.css"), format!(".s{i}{{top:0}}")));
    }
    let files: Vec<(&str, String)> = files.iter().map(|(u, t)| (u.as_str(), t.clone())).collect();
    let page = format!(
        "{HEAD}{links}</head><body><p id=o>?</p><script>var n=0,e=0;for(var i=0;i<document.styleSheets.length;i++){{var c=document.styleSheets[i].cssRules.length;n+=c;if(!c)e++}}document.getElementById('o').textContent=document.styleSheets.length+','+n+','+e</script></body></html>"
    );
    let started = Instant::now();
    let (out, asked) = render(&page, &files, roomy());
    assert_eq!(shown(&out), "3000,2000,1000");
    assert_eq!(asked.len(), 1_000);
    assert!(
        out.report
            .failed
            .iter()
            .any(|f| f.reason == ResourceFailureReason::TooManyLoads)
    );
    assert!(started.elapsed() < scaled(Duration::from_secs(60)));
}

/// When each ask of the loader started and ended, in order.
type Timed = Arc<Mutex<Vec<(Instant, Instant)>>>;

/// A loader serving `files` that waits `wait` before each answer; and when
/// each ask started and ended, as the loader saw it.
fn timed_loader(files: &[(&str, String)], wait: Duration) -> (ResourceLoader, Timed) {
    let times: Timed = Arc::new(Mutex::new(Vec::new()));
    let served: HashMap<String, String> = files
        .iter()
        .map(|(u, t)| ((*u).to_owned(), t.clone()))
        .collect();
    let log = Arc::clone(&times);
    let allow: Vec<String> = served.keys().cloned().collect();
    let loader = ResourceLoader::new(allow, move |url| {
        let start = Instant::now();
        std::thread::sleep(wait);
        let answer = served
            .get(url)
            .map(|t| t.clone().into_bytes())
            .ok_or_else(|| "404".to_owned());
        log.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((start, Instant::now()));
        answer
    });
    (loader, times)
}

#[test]
fn a_slow_loader_holds_to_the_load_time() {
    // Each answer takes at least 400 ms, so 30 take at least 12 s: past the
    // render's 10 s of loading (`MAX_LOAD_TIME`) the rest fail without the
    // loader, and the page renders. Checked against the times the loader saw,
    // not a count: a runner's sleep is never shorter than asked but can be
    // much longer (main f17d2878 on GitHub's macOS: 21 asks, about 476 ms
    // each, where the count was taken to be 25 to 29).
    const LOAD_TIME: Duration = Duration::from_secs(10);
    let mut links = String::new();
    let mut files = Vec::new();
    for i in 0..30 {
        links.push_str(&format!("<link rel=stylesheet href=s{i}.css>"));
        files.push((format!("s{i}.css"), format!(".s{i}{{top:0}}")));
    }
    let files: Vec<(&str, String)> = files.iter().map(|(u, t)| (u.as_str(), t.clone())).collect();
    let (loader, times) = timed_loader(&files, Duration::from_millis(400));
    let renderer = Renderer::new(options(roomy()).resource_loader(loader)).unwrap();
    let page = format!(
        "{HEAD}{links}</head><body><p id=o>?</p><script>var n=0;for(var i=0;i<document.styleSheets.length;i++)n+=document.styleSheets[i].cssRules.length;document.getElementById('o').textContent=n</script></body></html>"
    );
    let started = Instant::now();
    let out = renderer.render_page(&page).unwrap();
    let took = started.elapsed();
    let times = times.lock().unwrap().clone();
    let asked = times.len();
    // Not all 30: they can't fit in the load time on any machine.
    assert!((1..30).contains(&asked), "{asked}");
    // None was made past the load time. The loads' clock runs while the
    // loader answers and is held between sheets (the DOM's time between asks
    // doesn't count), so it is compared with the answers' own times: each
    // lies inside time the clock counted, so their sum before the last ask
    // is at most the clock's reading when it was made, under the load time.
    // (Real time from the first ask to the last can pass it by the DOM's
    // milliseconds between asks: #231's review saw 10.0007 s at 476 ms.)
    let before_last: Duration = times[..asked - 1].iter().map(|t| t.1 - t.0).sum();
    assert!(
        before_last < LOAD_TIME,
        "{asked} asks; the {} before the last took {before_last:?}",
        asked - 1
    );
    let last = times[asked - 1];
    // And it held to it: the next ask was refused only once the load time had
    // run out, after the last answer, so the render took at least the load
    // time (the clock starts after `started`).
    assert!(took >= LOAD_TIME, "{asked} asks, stopped after {took:?}");
    assert_eq!(shown(&out), asked.to_string());
    // Those past the time fail; one sheet surimono can't read keeps every
    // link as written (#221), as it did when the finish pass loaded them.
    let late = out
        .report
        .failed
        .iter()
        .filter(|f| f.reason == ResourceFailureReason::OutOfTime)
        .count();
    assert_eq!(late, 30 - asked, "{:?}", out.report.failed);
    assert!(
        out.report
            .failed
            .iter()
            .all(|f| f.kind == ResourceKind::Stylesheet
                && matches!(
                    f.reason,
                    ResourceFailureReason::OutOfTime | ResourceFailureReason::LeftAsWritten(_)
                )),
        "{:?}",
        out.report.failed
    );
    // Nothing waits for the loads that were refused: the render ends soon
    // after the last answer (the work left is a page of 30 links, a few
    // milliseconds, given seconds here).
    let after = (started + took).saturating_duration_since(last.1);
    assert!(
        after < scaled(Duration::from_secs(3)),
        "the render ended {after:?} after the last answer"
    );
}

#[test]
fn a_large_sheet_is_read_or_ends_at_a_limit() {
    // 12 MB of rules: the scripts read them under the default limits, or the
    // render ends with a typed error; never a crash or a hang.
    let css: String = (0..500_000)
        .map(|i| format!(".c{i} {{ top: 0; }}\n"))
        .collect();
    let page = format!(
        "{HEAD}<link rel=stylesheet href=a.css></head><body><p id=o>?</p>{PROBE}</body></html>"
    );
    let (loader, _) = loader(&[("a.css", css)], Duration::ZERO);
    let renderer = Renderer::new(options(Limits::default()).resource_loader(loader)).unwrap();
    let started = Instant::now();
    match renderer.render_page(&page) {
        Ok(out) => assert_eq!(shown(&out), "1,true,LINK,LINK,a.css,500000"),
        Err(e) => assert!(
            matches!(
                e,
                surimono::Error::PageTimeLimit | surimono::Error::PageMemoryLimit
            ),
            "{e}"
        ),
    }
    assert!(
        started.elapsed() < scaled(Duration::from_secs(30)),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn imports_are_rules_and_are_followed_as_before() {
    // `import`: an `@import` is a rule of type 3 to the script; the finish
    // pass follows the chain as before.
    let page = format!(
        "{HEAD}<link rel=stylesheet href=i0.css></head><body><p id=o>?</p><script>var r=document.styleSheets[0].cssRules;document.getElementById('o').textContent=r.length+','+r[0].type+','+r[0].cssText</script></body></html>"
    );
    let mut files = Vec::new();
    for i in 0..6 {
        files.push((
            format!("i{i}.css"),
            format!("@import url(\"i{}.css\");\n.i{i} {{ top: 0; }}", i + 1),
        ));
    }
    files.push(("i6.css".to_owned(), ".end { top: 0; }".to_owned()));
    let files: Vec<(&str, String)> = files.iter().map(|(u, t)| (u.as_str(), t.clone())).collect();
    let (out, asked) = render(&page, &files, roomy());
    assert_eq!(shown(&out), "2,3,@import url(\"i1.css\");");
    assert_eq!(asked.len(), 7, "{asked:?}");
    assert!(out.html.contains(".end { top: 0; }"), "{}", out.html);
}

#[test]
fn a_cancel_while_sheets_load_ends_the_render() {
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let raised = Arc::clone(&flag);
    let asked = Arc::new(Mutex::new(0usize));
    let count = Arc::clone(&asked);
    let loader = ResourceLoader::new(["s/"], move |_| {
        *count.lock().unwrap() += 1;
        raised.store(true, std::sync::atomic::Ordering::Release);
        std::thread::sleep(Duration::from_millis(40));
        Ok(b"p{top:0}".to_vec())
    });
    let renderer = Renderer::new(options(roomy()).resource_loader(loader)).unwrap();
    let links: String = (0..50)
        .map(|i| format!("<link rel=stylesheet href=s/{i}.css>"))
        .collect();
    let page = format!("{HEAD}{links}</head><body><script>1</script></body></html>");
    let result = renderer.render_page_cancellable(&page, &flag);
    assert!(
        matches!(result, Err(surimono::Error::Cancelled)),
        "{result:?}"
    );
    // The worker sees the cancel at its next link: 50 links would take 2 s.
    std::thread::sleep(Duration::from_millis(500));
    let asked = *asked.lock().unwrap();
    assert!(asked < 10, "{asked}");
}

#[test]
fn a_base_in_a_comment_is_no_base() {
    // #228's review: `<!-- <base href=x/> -->` gave the scripts an empty
    // sheet, as the page's text has `<base`; Chromium 153 shows the sheet's 2
    // rules (`base-in-comment`), and the finish pass writes it in.
    let page = format!(
        "{HEAD}<!-- <base href=\"x/\"> --><link rel=stylesheet href=a.css></head><body><p id=o>?</p><script>document.getElementById('o').textContent=document.styleSheets[0].cssRules.length</script></body></html>"
    );
    let a = ("a.css", "p { color: red; }\n.x { margin: 1px; }".to_owned());
    let (out, asked) = render(&page, &[a], roomy());
    assert_eq!(shown(&out), "2");
    assert_eq!(asked, ["a.css"]);
    // A real `<base>` on a page that runs a script still keeps the link's
    // URL from the loader (#226), and the scripts see an empty sheet.
    let page = page.replace("<!-- <base href=\"x/\"> -->", "<base href=\"x/\">");
    let (out, asked) = render(&page, &[("x/a.css", "p{top:0}".to_owned())], roomy());
    assert_eq!(shown(&out), "0");
    assert!(asked.is_empty(), "{asked:?}");
}

#[test]
fn a_data_sheet_for_the_scripts_is_charged_once() {
    // #228's review: a `data:` sheet decoded for the scripts took no room. It
    // takes its bytes once: the finish pass's write of it doesn't take them
    // again, so a limit with room for the write (1 + 4 bytes a byte, #225)
    // still writes it in; a sheet past the room is an empty sheet to them.
    let page_of = |rules: usize| {
        let css: String = (0..rules).map(|i| format!(".d{i}{{top:0}}\n")).collect();
        let href = format!(
            "data:text/css,{}",
            css.replace('\n', "%0A")
                .replace('{', "%7B")
                .replace('}', "%7D")
        );
        let page = format!(
            "{HEAD}<link rel=stylesheet href=\"{href}\"></head><body><p id=o>?</p><script>document.getElementById('o').textContent=document.styleSheets[0].cssRules.length</script></body></html>"
        );
        (css.len(), page)
    };
    let render_at = |room: usize, page: &str| {
        let limits = Limits {
            memory_bytes: room,
            ..roomy()
        };
        let renderer = Renderer::new(options(limits)).unwrap();
        renderer
            .render_page(page)
            .unwrap_or_else(|e| panic!("{room}: {e}"))
    };
    // About 0.9 MB: room for the scripts' copy and the write, not for a
    // second charge of its bytes.
    let (len, page) = page_of(60_000);
    let out = render_at(5 * len + len / 2 + (2 << 20), &page);
    assert_eq!(shown(&out), "60000");
    assert!(out.html.contains(".d59999{top:0}"));
    // About 6.6 MB against a 5 MiB limit: the scripts see an empty sheet.
    let (len, page) = page_of(450_000);
    assert!(len > 5 << 20);
    let out = render_at(5 << 20, &page);
    assert_eq!(shown(&out), "0");
}

#[test]
fn many_links_cost_the_scripts_little() {
    // #228's review: one `document.styleSheets.length` over 10,000 links took
    // 2.3 s more than main (each sheet read `link.href`), past the default
    // time limit; main rendered. The `href` is read when asked for.
    let links: String = (0..10_000)
        .map(|i| format!("<link rel=stylesheet href=s{i}.css>"))
        .collect();
    let page = format!(
        "{HEAD}{links}</head><body><p id=o>?</p><script>document.getElementById('o').textContent=document.styleSheets.length+','+document.styleSheets[9999].href</script></body></html>"
    );
    // The default time limit is the bound here, unscaled: a product limit,
    // which ASan's job met at 9da0aa42 too.
    let renderer = Renderer::new(options(Limits::default())).unwrap();
    let out = renderer
        .render_page(&page)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(shown(&out), "10000,s9999.css");
}

#[test]
fn a_sheet_too_large_to_read_ends_in_a_typed_error() {
    // #228's review: reading the rules of a 45 MB sheet of `a{}`s took 1.46
    // GB and, under an address cap, aborted the process. The answer the
    // script would get is past its heap: a typed error, in a fraction of
    // the time limit.
    let page = format!(
        "{HEAD}<link rel=stylesheet href=a.css></head><body><p id=o>?</p><script>document.getElementById('o').textContent=document.querySelector('link').sheet.cssRules.length</script></body></html>"
    );
    let (loader, _) = loader(&[("a.css", "a{}".repeat(15_000_000))], Duration::ZERO);
    let limits = Limits {
        time: scaled(Duration::from_secs(60)),
        ..Limits::default()
    };
    let renderer = Renderer::new(options(limits).resource_loader(loader)).unwrap();
    let started = Instant::now();
    let result = renderer.render_page(&page);
    assert!(
        matches!(result, Err(surimono::Error::PageMemoryLimit)),
        "{:?}",
        result.map(|o| o.report)
    );
    assert!(
        started.elapsed() < scaled(Duration::from_secs(30)),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn sheets_loaded_for_the_scripts_are_not_under_the_page_time_limit() {
    // `ResourceLoader`'s doc (#228's review): the links of a page that runs a
    // script load before it, as its parser scripts do, under the loads' caps
    // and not the page's time limit. 12 links at no less than 100 ms each,
    // 1.2 s, against a 1 s limit: room under the 10 s of loading for a runner
    // whose sleeps take 8 times what they are asked (GitHub's macOS took 1.2
    // times). A slow build stretches the limit and the loads alike.
    let n = 12 * time_scale() as usize;
    let mut links = String::new();
    let mut files = Vec::new();
    for i in 0..n {
        links.push_str(&format!("<link rel=stylesheet href=s{i}.css>"));
        files.push((format!("s{i}.css"), format!(".s{i}{{top:0}}")));
    }
    let files: Vec<(&str, String)> = files.iter().map(|(u, t)| (u.as_str(), t.clone())).collect();
    let (loader, asked) = loader(&files, Duration::from_millis(100));
    let limits = Limits {
        time: scaled(Duration::from_secs(1)),
        ..Limits::default()
    };
    let renderer = Renderer::new(options(limits).resource_loader(loader)).unwrap();
    let page = format!(
        "{HEAD}{links}</head><body><p id=o>?</p><script>document.getElementById('o').textContent=document.styleSheets.length</script></body></html>"
    );
    let out = renderer
        .render_page(&page)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(shown(&out), n.to_string());
    assert_eq!(asked.lock().unwrap().len(), n);
}
