//! Q-PKG-12: a `<link rel="stylesheet">` is written into the page as a
//! `<style>` only where Chromium prints the result as it prints the page;
//! anywhere else it stays exactly as written.
//!
//! The pages in `tests/data/link/` are the eight the review of #217 found
//! printing differently on main (each folder: `input.html` and the files a
//! browser and the loader are served). What each test asserts is what
//! Chromium 153 does with the page, measured by printing the page with its
//! files served over HTTP and surimono's output of it, and comparing 96 dpi
//! pixels and the PDF's text (`review-217-tools/attack.mjs`, the reviewer's
//! harness; the PR lists the runs). The expected values are from those
//! prints or the spec section named, never from surimono's own output.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use surimono::{
    Error, Limits, Options, PageOutput, Renderer, ResourceFailureReason, ResourceLoader,
};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `SURIMONO_TEST_TIME_SCALE`, which a slow build (ASan's job) sets.
fn time_scale() -> u32 {
    let scale = std::env::var("SURIMONO_TEST_TIME_SCALE").ok();
    scale.and_then(|s| s.parse().ok()).unwrap_or(1)
}

fn options() -> Options {
    let font = repo().join("fixtures/fonts/NotoSans-Regular.ttf");
    let bytes = std::fs::read(&font).unwrap_or_else(|e| panic!("{}: {e}", font.display()));
    Options::new().font(bytes).pool_size(1).limits(Limits {
        time: Duration::from_secs(20) * time_scale(),
        ..Limits::default()
    })
}

/// Every file under `dir` but its pages, by its path relative to `dir`.
fn files(dir: &Path, under: &Path, out: &mut Vec<(String, Vec<u8>)>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, under, out);
        } else if path.extension().is_none_or(|e| e != "html") {
            let name = path
                .strip_prefix(under)
                .unwrap_or_else(|e| panic!("{e}"))
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{e}"));
            out.push((name, bytes));
        }
    }
}

/// The page in `tests/data/link/<case>`, rendered with scripts and a loader
/// that serves its files, printer-safe or not; and the page as written.
fn render(case: &str, printer_safe: bool) -> (PageOutput, String) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/link")
        .join(case);
    let html =
        std::fs::read_to_string(dir.join("input.html")).unwrap_or_else(|e| panic!("{case}: {e}"));
    let mut served = Vec::new();
    files(&dir, &dir, &mut served);
    // `resources.txt`, if there, lists what the loader is given (`url=path`
    // lines); a browser is served every file.
    if let Ok(list) = std::fs::read_to_string(dir.join("resources.txt")) {
        let given: Vec<&str> = list.lines().filter_map(|l| l.split('=').next()).collect();
        served.retain(|(name, _)| given.contains(&name.as_str()));
    }
    let options = options()
        .printer_safe(printer_safe)
        .resource_loader(ResourceLoader::from_map(served));
    let renderer = Renderer::new(options).unwrap_or_else(|e| panic!("{e}"));
    let out = renderer
        .render_page(&html)
        .unwrap_or_else(|e| panic!("{case}: {e}"));
    (out, html)
}

fn left(out: &PageOutput, href: &str) -> bool {
    out.report
        .failed
        .iter()
        .any(|f| f.url == href && matches!(f.reason, ResourceFailureReason::LeftAsWritten(_)))
}

/// Each repro page: in Chromium 153 the page and the output print alike only
/// with the link left as a link (with it written in, they print
/// differently: the review of #217, and main 013f9007 in this task's runs).
/// So the link stays exactly as written, in both kinds of output, and the
/// report says so.
#[test]
fn the_reviews_links_stay_as_written() {
    for (case, link, href, why) in [
        // Chromium reads `u.css`, imported by `w.css`, as windows-1252, the
        // encoding `w.css` declares (CSS Syntax 3 §3.2, step 4): `Ã©Ã¨`. From
        // a `<style>` it would be the page's UTF-8: `éè`.
        (
            "charset-inherit-link",
            r#"<link rel="stylesheet" href="w.css">"#,
            "w.css",
            "éè",
        ),
        // `\</x` is an identifier `<` then a `/`: the selector is invalid and
        // `a` stays black; escaped to `\<\/x` it would be valid and red.
        (
            "esc-lt-link",
            r#"<link rel="stylesheet" href="i.css">"#,
            "i.css",
            "<\\/",
        ),
        // `style:nth-of-type(2)` shows `BBB{}`; with the link a `<style>`, it
        // would show `AAA{}`.
        (
            "link-shift",
            r#"<link rel="stylesheet" href="l.css">"#,
            "l.css",
            "<style rel",
        ),
        // A link never shows text; a `<style>` shown by the page's CSS does.
        (
            "link-shows-style",
            r#"<link rel="stylesheet" href="s.css">"#,
            "s.css",
            "head,style{display:block}</style>",
        ),
        (
            "link-shows-style-print",
            r#"<link rel="stylesheet" href="s.css">"#,
            "s.css",
            "p{color:#c00}",
        ),
        // `--bg:url(img/x.svg)` resolves against the sheet where it is
        // declared in Chromium: `css/img/x.svg`, green. Written into the page
        // it would be the page's `img/x.svg`, red.
        (
            "rw-custom-prop",
            r#"<link rel="stylesheet" href="css/c.css">"#,
            "css/c.css",
            "--bg",
        ),
        // `s.css` shows the `<style>`s: their text, `@import "a.css";`
        // among it, is what Chromium prints.
        (
            "show-in-link",
            r#"<link rel="stylesheet" href="s.css">"#,
            "s.css",
            ".a::after",
        ),
    ] {
        for safe in [true, false] {
            let (out, _) = render(case, safe);
            assert!(out.html.contains(link), "{case}: {}", out.html);
            assert!(!out.html.contains(why), "{case}: {}", out.html);
            assert!(left(&out, href), "{case}: {:?}", out.report.failed);
        }
    }
    // The page's own `@import`, which its CSS shows, stays as written too.
    let (out, _) = render("show-in-link", true);
    assert!(
        out.html.contains(r#"<style>@import "a.css";</style>"#),
        "{}",
        out.html
    );
}

/// Item 6: the script ran in surimono before any link was written in, and
/// printer-safe output has no script left, so what it showed is what it
/// read then. A `<style>` that a script filled through the CSSOM is written
/// with its rules as its text, so that a printer gets them: where the page's
/// CSS shows `<style>`s, Chromium prints that element empty, and the output
/// prints its rules (a limit of the output, not of links: COMPAT). What
/// holds: the `@import` the shown `<style>` holds stays as written, which
/// is the text Chromium shows.
#[test]
fn an_import_a_shown_style_holds_stays_as_written() {
    let (out, _) = render("show-script-cssom", true);
    assert!(
        out.html.contains(r#"<style>@import "a.css";</style>"#),
        "{}",
        out.html
    );
    assert!(!out.html.contains("<script"), "{}", out.html);
}

/// A plain page: its link is written in, with its attributes, and Chromium
/// prints it alike (probe `plain-ok`, and the 234 pages of the reviewer's
/// set that stayed alike).
#[test]
fn a_plain_link_is_written_in() {
    let loader = ResourceLoader::from_map([
        (
            "css/a.css",
            b".a{background:url(img/x.svg) no-repeat}".to_vec(),
        ),
        ("css/gone.css", b"p{}".to_vec()),
    ]);
    let r = Renderer::new(options().resource_loader(loader)).unwrap_or_else(|e| panic!("{e}"));
    let out = r
        .render_page(
            "<!doctype html><meta charset=utf-8><title>t</title>\
             <link rel=stylesheet href=css/a.css class=k data-turbo-track=reload>\
             <style>.k ~ p { color: red }</style><p class=a>a",
        )
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        out.html.contains(
            r#"<style rel="stylesheet" href="css/a.css" class="k" data-turbo-track="reload">.a{background:url("css/img/x.svg") no-repeat}</style>"#
        ),
        "{}",
        out.html
    );
    assert_eq!(out.report.failed_count, 0, "{:?}", out.report.failed);
}

/// What only a link has, or a link Chromium doesn't apply as a style, keeps
/// the link (probes `titled`, `alternate`, `disabled`, `type-plain`,
/// `integrity`, `charset-attr`, `in-template`: each prints alike only so).
#[test]
fn a_link_attribute_a_style_cant_carry_keeps_the_link() {
    for (attributes, body) in [
        ("title=x", ""),
        ("rel=\"alternate stylesheet\"", ""),
        ("disabled", ""),
        ("type=text/plain", ""),
        ("integrity=\"sha256-AAAA\"", ""),
        ("style=\"display:block\"", ""),
        ("onload=\"x()\"", ""),
        ("crossorigin", ""),
    ] {
        let href = if attributes == "crossorigin" {
            "https://cdn.example/a.css"
        } else {
            "a.css"
        };
        let loader = ResourceLoader::from_map([(href, b".a{color:red}".to_vec())]);
        let r = Renderer::new(options().resource_loader(loader)).unwrap_or_else(|e| panic!("{e}"));
        let rel = if attributes.starts_with("rel=") {
            ""
        } else {
            "rel=stylesheet"
        };
        let out = r
            .render_page(&format!(
                "<!doctype html><title>t</title><link {rel} {attributes} href={href}>{body}<p class=a>a"
            ))
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(out.html.contains("<link"), "{attributes}: {}", out.html);
        assert!(!out.html.contains("<style"), "{attributes}: {}", out.html);
    }
    // One in a template loads nothing in Chromium and isn't written in.
    let loader = ResourceLoader::from_map([("a.css", b".a{color:red}".to_vec())]);
    let r = Renderer::new(options().resource_loader(loader)).unwrap_or_else(|e| panic!("{e}"));
    let out = r
        .render_page("<!doctype html><template><link rel=stylesheet href=a.css></template>")
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(out.html.contains("<template><link"), "{}", out.html);
    assert_eq!(out.report.failed_count, 0);
}

/// A large linked sheet past the first pass's 1 MiB with an `@import` whose
/// load the loader turns into a cancel: the second pass stops there with
/// the typed error, at once.
#[test]
fn a_cancel_in_the_deferred_link_work_is_typed() {
    let big: String = (0..60_000)
        .map(|i| format!(".p{i}{{background:url(img/p{i}.png)}}"))
        .collect();
    let deferred = format!("@import 'cancel.css';{big}");
    let r = Renderer::new(options()).unwrap_or_else(|e| panic!("{e}"));
    let cancel = AtomicBool::new(false);
    let mut load = |url: &str| match url {
        "css/big.css" => Ok(deferred.clone().into_bytes()),
        "css/cancel.css" => {
            cancel.store(true, Ordering::Release);
            Ok(b".c{}".to_vec())
        }
        _ => Err("no".to_owned()),
    };
    let started = Instant::now();
    let out = r.render_page_loading(
        "<!doctype html><title>t</title><link rel=stylesheet href=css/big.css><p>x",
        &["css/".to_owned()],
        &mut load,
        &cancel,
    );
    assert!(matches!(out, Err(Error::Cancelled)), "{out:?}");
    assert!(
        started.elapsed() < Duration::from_secs(10) * time_scale(),
        "{:?}",
        started.elapsed()
    );
}

/// The same page out of time in the deferred link work: the import's load
/// takes past the deadline. The page comes out as it was with the link
/// still a link, byte for byte as main writes a link left alone, and the
/// report has one line for it; and a second deferred link after it is as
/// written too, with its own line. Never half rebased.
#[test]
fn a_deadline_in_the_deferred_link_work_leaves_each_link_whole() {
    let big = |n: &str| -> String {
        (0..40_000)
            .map(|i| format!(".{n}{i}{{background:url(img/{n}{i}.png)}}"))
            .collect()
    };
    let time = Duration::from_secs(2) * time_scale();
    let first = format!("@import 'slow.css';{}", big("p"));
    let second = big("q");
    let loader = ResourceLoader::new(["css/"], move |url: &str| match url {
        "css/big.css" => Ok(first.clone().into_bytes()),
        "css/big2.css" => Ok(second.clone().into_bytes()),
        "css/slow.css" => {
            std::thread::sleep(time + Duration::from_millis(500));
            Ok(b".s{}".to_vec())
        }
        _ => Err("no".to_owned()),
    });
    let r = Renderer::new(options().resource_loader(loader).limits(Limits {
        time,
        ..Limits::default()
    }))
    .unwrap_or_else(|e| panic!("{e}"));
    let out = r
        .render_page(
            "<!doctype html><title>t</title><link rel=stylesheet href=css/big.css>\
             <link rel=stylesheet href=css/big2.css><p>x",
        )
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        out.html.contains(
            r#"<link rel="stylesheet" href="css/big.css"><link rel="stylesheet" href="css/big2.css">"#
        ),
        "{}",
        &out.html[..out.html.len().min(2_000)]
    );
    assert!(!out.html.contains("img/p1.png"), "nothing of it written in");
    let lines: Vec<_> = out
        .report
        .failed
        .iter()
        .map(|f| (f.url.as_str(), f.reason.clone()))
        .collect();
    assert_eq!(
        lines,
        [
            ("css/big.css", ResourceFailureReason::PageTimeLimit),
            ("css/big2.css", ResourceFailureReason::PageTimeLimit),
        ]
    );
}

/// A link that stays (here: titled) whose load failed applies nothing in
/// Chromium either, so it doesn't keep the other links (probe `titled`,
/// with `b.css` missing, prints alike).
#[test]
fn a_failed_link_that_stays_says_nothing() {
    let loader = ResourceLoader::new(["css/"], |url: &str| match url {
        "css/a.css" => Ok(b".a{color:red}".to_vec()),
        _ => Err("no such file".to_owned()),
    });
    let r = Renderer::new(options().resource_loader(loader)).unwrap_or_else(|e| panic!("{e}"));
    let out = r
        .render_page(
            "<!doctype html><title>t</title><link rel=stylesheet title=x href=css/b.css>\
             <link rel=stylesheet href=css/a.css><p class=a>a",
        )
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        out.html
            .contains(r#"<link rel="stylesheet" title="x" href="css/b.css"><style rel="stylesheet" href="css/a.css">.a{color:red}</style>"#),
        "{}",
        out.html
    );
}

/// Review of #221, B1: a sheet an `@import` loads is read by the guard
/// wherever it is met, and one surimono doesn't have keeps the links. In
/// each page `b.css` shows the `<style>`s (`head,style{display:block}`);
/// Chromium 153 prints the page's `<style>` texts and nothing for the link,
/// while with `a.css` written in it prints `.x{color:red}` too. Without the
/// `-off`, the loader has `b.css`; with it, it doesn't (the browser does).
#[test]
fn an_import_that_may_show_a_style_keeps_the_links() {
    for case in [
        "imp-page-show",
        "imp-page-show-off",
        "imp-link-show",
        "imp-link-show-off",
        "imp-other-link-show",
        "imp-other-link-show-off",
    ] {
        for safe in [true, false] {
            let (out, _) = render(case, safe);
            assert!(
                out.html.contains(r#"<link rel="stylesheet" href="a.css">"#),
                "{case} {safe}: {}",
                out.html
            );
            assert!(
                !out.html.contains("<style rel"),
                "{case} {safe}: {}",
                out.html
            );
            assert!(!out.html.contains(".x{color:red}</style>"), "{case}");
            assert!(left(&out, "a.css"), "{case}: {:?}", out.report.failed);
        }
    }
}

/// Review of #221, B3: the stock CSS of the libraries the guard kept at
/// 26e7e2da is written in. Each page (the body the reviewer used: a heading,
/// a paragraph with a link and code, a table, a button, a list and a code
/// block) prints alike in Chromium 153 with the sheet written in (the
/// reviewer's `review-221-libs` run on main and this PR's run; listed in
/// the PR). The sheets are in `tests/data/libs/<package>-<version>/`, as
/// the npm package has them, each folder with the package's licence file
/// (MIT; sanitize.css CC0-1.0) and a `SOURCE.txt`.
#[test]
fn mainstream_css_is_written_in() {
    let body = r##"<main class="container markdown-body"><h1>Title</h1><p class="lead">Para <a href="#">link</a> <code>code</code></p><table class="table"><tr><th>a</th><td>1</td></tr></table><button class="btn btn-primary button">B</button><ul><li>i</li></ul><pre><code class="hljs">x=1</code></pre></main>"##;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/libs");
    let mut names = Vec::new();
    for lib in std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{e}"))
        .flatten()
    {
        for file in std::fs::read_dir(lib.path())
            .unwrap_or_else(|e| panic!("{e}"))
            .flatten()
        {
            if file.path().extension().is_some_and(|x| x == "css") {
                names.push(file.path());
            }
        }
    }
    names.sort();
    assert_eq!(names.len(), 9);
    for path in names {
        let css = std::fs::read(&path).unwrap_or_else(|e| panic!("{e}"));
        let loader = ResourceLoader::from_map([("css/lib.css", css)]);
        let r = Renderer::new(options().resource_loader(loader)).unwrap_or_else(|e| panic!("{e}"));
        let html = format!(
            r#"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>t</title><link rel="stylesheet" href="css/lib.css"></head><body>{body}</body></html>"#
        );
        let out = r.render_page(&html).unwrap_or_else(|e| panic!("{e}"));
        assert!(
            out.html
                .contains(r#"<style rel="stylesheet" href="css/lib.css">"#),
            "{}: {:?}",
            path.display(),
            out.report.failed
        );
        assert_eq!(out.report.failed_count, 0, "{}", path.display());
    }
}

/// Review of #221, B2 (second round): pages main renders whose `<link>`s
/// carry many names render here too, with the links kept or written in as
/// the capped guard decides and a reason in the report when kept. At
/// 23816871 the first failed with a time-limit error (the guard's sets took
/// the page's time). The guard's cost is held in steps by the unit test
/// `the_names_on_links_cost_steps_bounded_by_the_cap`; here the limit is
/// generous for a debug build, times `time_scale()`.
#[test]
fn links_with_many_names_render() {
    let classes = |n: usize| -> String { (0..n).map(|i| format!("c{i} ")).collect() };
    let loader = || ResourceLoader::from_map([("a.css", b".x{color:red}".to_vec())]);
    let r = Renderer::new(options().resource_loader(loader()).limits(Limits {
        time: Duration::from_secs(60) * time_scale(),
        ..Limits::default()
    }))
    .unwrap_or_else(|e| panic!("{e}"));
    let one = format!(
        "<!doctype html><title>t</title><link rel=stylesheet href=a.css class=\"{}\"><p class=x>x",
        classes(1_000_000)
    );
    let out = r.render_page(&one).unwrap_or_else(|e| panic!("{e}"));
    // `.x` names a class: past the cap every class may be on the link, and
    // nothing in `.x{color:red}` can tell a link from a style.
    assert!(
        out.html
            .contains("<style rel=\"stylesheet\" href=\"a.css\"")
    );
    assert_eq!(out.report.failed_count, 0, "{:?}", out.report.failed);
    let kept = format!(
        "<!doctype html><title>t</title><style>.c5:empty{{}}</style><link rel=stylesheet href=a.css class=\"{}\"><p class=x>x",
        classes(1_000_000)
    );
    let out = r.render_page(&kept).unwrap_or_else(|e| panic!("{e}"));
    assert!(out.html.contains("<link rel=\"stylesheet\" href=\"a.css\""));
    assert!(left(&out, "a.css"), "{:?}", out.report.failed);
}

/// Q-PKG-13: writing a sheet into the page takes room from
/// `Limits::memory_bytes` (4 bytes for each byte of CSS) as its load did.
/// Past it the sheet stays as written, the link a link and the import an
/// `@import`, each with `TooLarge` in the report, and the page renders: never
/// an allocation failure, and never the reason a page fails. With the
/// default limit the same page has both written in.
#[test]
fn a_sheet_past_the_memory_limit_stays_as_written() {
    let sheet = |n: &str| -> String {
        (0..30_000)
            .map(|i| format!(".{n}{i}{{color:#{:06x};margin:{}px}}\n", i * 7919, i % 17))
            .collect()
    };
    let (linked, imported) = (sheet("l"), sheet("m"));
    assert!(linked.len() > 800_000 && imported.len() > 800_000);
    let page = "<!doctype html><title>t</title><style>@import 'css/m.css';</style>\
                <link rel=stylesheet href=css/l.css><p class=l1>x";
    let render = |memory_bytes: usize| {
        let (linked, imported) = (linked.clone(), imported.clone());
        let loader = ResourceLoader::new(["css/"], move |url: &str| match url {
            "css/l.css" => Ok(linked.clone().into_bytes()),
            "css/m.css" => Ok(imported.clone().into_bytes()),
            _ => Err("no".to_owned()),
        });
        let limits = Limits {
            memory_bytes,
            time: Duration::from_secs(20) * time_scale(),
            ..Limits::default()
        };
        let r = Renderer::new(options().resource_loader(loader).limits(limits))
            .unwrap_or_else(|e| panic!("{e}"));
        r.render_page(page).unwrap_or_else(|e| panic!("{e}"))
    };
    let roomy = render(Limits::DEFAULT_MEMORY_BYTES);
    assert!(roomy.report.failed.is_empty(), "{:?}", roomy.report.failed);
    assert!(roomy.html.contains(".l1{") && roomy.html.contains(".m1{"));
    assert!(!roomy.html.contains("<link"));
    // Room for both loads, not for writing them in: the loads take about
    // 1.8 MB of the 4 MiB, writing either in 3.6 MB more.
    let tight = render(4 << 20);
    assert!(
        tight
            .html
            .contains(r#"<link rel="stylesheet" href="css/l.css">"#),
        "{}",
        &tight.html[..tight.html.len().min(2_000)]
    );
    assert!(tight.html.contains("@import 'css/m.css';"));
    assert!(!tight.html.contains(".l1{") && !tight.html.contains(".m1{"));
    let lines: Vec<_> = tight
        .report
        .failed
        .iter()
        .map(|f| (f.url.as_str(), f.reason.clone()))
        .collect();
    assert!(
        lines.contains(&("css/l.css", ResourceFailureReason::TooLarge)),
        "{lines:?}"
    );
    assert!(
        lines.contains(&("css/m.css", ResourceFailureReason::TooLarge)),
        "{lines:?}"
    );
}

/// Review of #225: a deferred link past the second pass's 8 MiB written cap
/// is never written in, so it takes no room for that, and the loads after it
/// aren't refused for room it would have taken. Fifteen links of 1 MiB at
/// the default limits all load, as on main (the head of #225 reported the
/// last three `TooLarge`).
#[test]
fn links_past_the_written_cap_take_no_room_for_it() {
    let sheet = |n: usize| -> String {
        let mut css = String::new();
        let mut i = 0;
        while css.len() < (1 << 20) - 64 {
            css.push_str(&format!(
                ".s{n}_{i}{{color:#{:06x};margin:{}px}}\n",
                i * 7919,
                i % 17
            ));
            i += 1;
        }
        css
    };
    let files: Vec<(String, Vec<u8>)> = (0..15)
        .map(|n| (format!("css/s{n}.css"), sheet(n).into_bytes()))
        .collect();
    let r = Renderer::new(
        options()
            .resource_loader(ResourceLoader::from_map(files))
            .limits(Limits {
                time: Duration::from_secs(60) * time_scale(),
                ..Limits::default()
            }),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let links: String = (0..15)
        .map(|n| format!("<link rel=stylesheet href=css/s{n}.css>"))
        .collect();
    let out = r
        .render_page(&format!("<!doctype html><title>t</title>{links}<p>x"))
        .unwrap_or_else(|e| panic!("{e}"));
    let too_large: Vec<_> = out
        .report
        .failed
        .iter()
        .filter(|f| f.reason == ResourceFailureReason::TooLarge)
        .map(|f| f.url.as_str())
        .collect();
    assert!(too_large.is_empty(), "{too_large:?}");
}
