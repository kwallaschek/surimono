//! Q-PKG-14: a stylesheet's URL is asked of the loader with the page's
//! `<base href>` applied, as Chromium fetches it; where that can't be known
//! the link stays as written.
//!
//! What each test expects is what Chromium 153.0.8010.12 fetched and printed
//! for the page named in its comment (`q-pkg-14-cases/<name>`: the page
//! served over HTTP at `/c/input.html` with every file of its folder, the
//! URLs Chromium asked the server for recorded, and the page printed against
//! surimono's output of it, 96 dpi pixels and the PDF's text compared, with
//! the harness of the #217 and #221 reviews). Each file a page may load says
//! which path it is at (`.x::after{content:"sub/a.css"}`), so the URL
//! Chromium fetched is the one whose text it printed. The loader's URLs are
//! relative to the page (`/c/`), as the CLI's `--resource` and the tests in
//! `links.rs` give them. Never surimono's own output.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use surimono::{Limits, Options, PageOutput, Renderer, ResourceFailureReason, ResourceLoader};

const HEAD: &str = "<!doctype html><html><head><meta charset=utf-8><title>t</title>";
const BODY: &str = "</head><body><p class=x>x</p></body></html>";

fn options() -> Options {
    let font =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fonts/NotoSans-Regular.ttf");
    let bytes = std::fs::read(&font).unwrap_or_else(|e| panic!("{}: {e}", font.display()));
    Options::new().font(bytes).pool_size(1).limits(Limits {
        time: Duration::from_secs(20),
        ..Limits::default()
    })
}

/// The sheet at `path`: it names itself.
fn marked(path: &str) -> String {
    format!(".x::after{{content:\"{path}\"}}")
}

/// `page` rendered with a loader that allows `allow` and serves `files`,
/// and every URL the loader was asked for, in order.
fn render_with(page: &str, allow: &[&str], files: &[(&str, String)]) -> (PageOutput, Vec<String>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let served: HashMap<String, String> = files
        .iter()
        .map(|(u, t)| ((*u).to_owned(), t.clone()))
        .collect();
    let log = Arc::clone(&asked);
    let loader = ResourceLoader::new(allow.iter().map(|a| (*a).to_owned()), move |url| {
        log.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(url.to_owned());
        served
            .get(url)
            .map(|t| t.clone().into_bytes())
            .ok_or_else(|| "404".to_owned())
    });
    let renderer =
        Renderer::new(options().resource_loader(loader)).unwrap_or_else(|e| panic!("{e}"));
    let out = renderer
        .render_page(page)
        .unwrap_or_else(|e| panic!("{page}: {e}"));
    let asked = asked.lock().unwrap_or_else(|e| e.into_inner()).clone();
    (out, asked)
}

/// [`render_with`] with every path under the page's folder (`""`) allowed,
/// each sheet marked with its path.
fn render(page: &str, paths: &[&str]) -> (PageOutput, Vec<String>) {
    let files: Vec<(&str, String)> = paths.iter().map(|p| (*p, marked(p))).collect();
    let mut allow: Vec<&str> = paths.to_vec();
    allow.push("sub/");
    allow.push("other/");
    allow.push("css/");
    render_with(page, &allow, &files)
}

/// The paths every page below may be served.
const PATHS: &[&str] = &[
    "a.css",
    "sub/a.css",
    "other/a.css",
    "css/a.css",
    "sub/css/a.css",
    "../c/sub/a.css",
    "/c/sub/a.css",
    "/c/a.css",
    "http://attack.surimono.test/c/sub/a.css",
    "http://attack.surimono.test/c/a.css",
    "//attack.surimono.test/c/sub/a.css",
    "//attack.surimono.test/c/a.css",
];

fn left(out: &PageOutput) -> Vec<(&str, &ResourceFailureReason)> {
    out.report
        .failed
        .iter()
        .filter(|f| matches!(f.reason, ResourceFailureReason::LeftAsWritten(_)))
        .map(|f| (f.url.as_str(), &f.reason))
        .collect()
}

/// A link after a `<base href>`: Chromium fetched the `href` resolved
/// against the base, and printed that sheet. Each row is a page of
/// `q-pkg-14-cases` (`bb-*` the base's forms, `bh-*` the link's): its base,
/// its link, and the URL Chromium fetched, relative to the page. surimono
/// asks the loader for that URL and writes that sheet in. (On main the
/// loader is asked for the `href` as written: `a.css`.)
#[test]
fn a_link_after_a_base_loads_what_chromium_loads() {
    for (case, base, href, fetched) in [
        ("bb-before", "sub/", "a.css", "sub/a.css"),
        (
            "bb-abs",
            "http://attack.surimono.test/c/sub/",
            "a.css",
            "http://attack.surimono.test/c/sub/a.css",
        ),
        (
            "bb-schemerel",
            "//attack.surimono.test/c/sub/",
            "a.css",
            "//attack.surimono.test/c/sub/a.css",
        ),
        ("bb-root", "/c/sub/", "a.css", "/c/sub/a.css"),
        ("bb-up", "../c/sub/", "a.css", "../c/sub/a.css"),
        ("bb-query", "sub/?q=1#f", "a.css", "sub/a.css"),
        ("bb-filename", "sub/page.html", "a.css", "sub/a.css"),
        ("bb-dotdot", "sub/../other/", "a.css", "other/a.css"),
        ("bb-pct-dots", "sub/%2e%2e/other/", "a.css", "other/a.css"),
        ("bb-space", " sub/ \n", "a.css", "sub/a.css"),
        ("bh-up", "sub/", "../a.css", "a.css"),
        ("bu-link-dir", "sub/", "css/a.css", "sub/css/a.css"),
    ] {
        let page =
            format!("{HEAD}<base href=\"{base}\"><link rel=stylesheet href=\"{href}\">{BODY}");
        let (out, asked) = render(&page, PATHS);
        assert_eq!(asked, [fetched], "{case}");
        let style = format!(
            r#"<style rel="stylesheet" href="{href}">{}</style>"#,
            marked(fetched)
        );
        assert!(out.html.contains(&style), "{case}: {}", out.html);
        assert_eq!(
            out.report.failed_count, 0,
            "{case}: {:?}",
            out.report.failed
        );
    }
}

/// Which `<base>` counts (HTML §4.2.3: the first `base` element with an
/// `href` in tree order). Chromium 153: `bb-two`, `bb-nohref-first` and
/// `bb-target` fetch `sub/a.css`; a `<base>` in a `<template>`
/// (`bb-template`), a `<noscript>` (`bb-noscript`, scripting is on), an
/// `<svg>` (`bb-svg`) or a comment (`bb-comment`) sets nothing, so the real
/// one after it counts. (On main, `a.css` each time.)
#[test]
fn the_first_base_with_an_href_counts() {
    for (case, before) in [
        (
            "bb-two",
            "<base target=x><base href=\"sub/\"><base href=\"other/\">",
        ),
        ("bb-nohref-first", "<base><base href=\"sub/\">"),
        ("bb-target", "<base target=_blank><base href=\"sub/\">"),
        (
            "bb-template",
            "<template><base href=\"other/\"></template><base href=\"sub/\">",
        ),
        (
            "bb-noscript",
            "<noscript><base href=\"other/\"></noscript><base href=\"sub/\">",
        ),
        (
            "bb-comment",
            "<!--<base href=\"other/\">--><base href=\"sub/\">",
        ),
    ] {
        let page = format!("{HEAD}{before}<link rel=stylesheet href=a.css>{BODY}");
        let (out, asked) = render(&page, PATHS);
        assert_eq!(asked, ["sub/a.css"], "{case}");
        assert!(
            out.html.contains(&marked("sub/a.css")),
            "{case}: {}",
            out.html
        );
    }
    // `bb-svg`: an SVG `<base>` in the body, then the real one.
    let page = format!(
        "{HEAD}</head><body><svg><base href=\"other/\"></base></svg><base href=\"sub/\">\
         <link rel=stylesheet href=a.css><p class=x>x</p></body></html>"
    );
    let (_, asked) = render(&page, PATHS);
    assert_eq!(asked, ["sub/a.css"]);
    // A `<base` in a script's text is no `<base>`: the script doesn't keep
    // the link (Chromium 153 fetches `a.css` and prints it).
    let page = format!(
        "{HEAD}<script>var s = '<base href=\"sub/\">';</script><link rel=stylesheet href=a.css>{BODY}"
    );
    let (out, asked) = render(&page, PATHS);
    assert_eq!(asked, ["a.css"]);
    assert!(out.html.contains(&marked("a.css")), "{}", out.html);
}

/// A link before the `<base>` resolves against the page, one after it
/// against the base, wherever the base is (`bb-body`,
/// `bh-before-after-same`, `bb-after`: Chromium 153 fetched `/c/a.css`,
/// then `/c/sub/…`). (On main, the second is asked for as written.)
#[test]
fn a_base_counts_from_where_it_is() {
    let page = format!(
        "{HEAD}<link rel=stylesheet href=a.css></head><body><base href=\"sub/\">\
         <link rel=stylesheet href=css/a.css><p class=x>x</p></body></html>"
    );
    let (out, asked) = render(&page, PATHS);
    assert_eq!(asked, ["a.css", "sub/css/a.css"]);
    assert!(out.html.contains(&marked("a.css")), "{}", out.html);
    assert!(out.html.contains(&marked("sub/css/a.css")), "{}", out.html);
    let page = format!(
        "{HEAD}<link rel=stylesheet href=a.css><base href=\"sub/\"><link rel=stylesheet href=a.css>{BODY}"
    );
    let (_, asked) = render(&page, PATHS);
    assert_eq!(asked, ["a.css", "sub/a.css"]);
}

/// A page `<style>`'s `@import` resolves against the base before it, as its
/// `url()`s do (`bu-page-import`: Chromium 153 fetched `/c/sub/b.css`;
/// `bu-page-import-before`: `/c/b.css`; `bu-page-url-body`: a `<style>`
/// before the base fetched `/c/i.svg`, one after it `/c/sub/i.svg`). The
/// page's own `url()`s are never rewritten. (On main the import after the
/// base is asked for as `b.css`.)
#[test]
fn a_styles_imports_resolve_against_the_base_before_it() {
    let page = format!(
        "{HEAD}<style>@import \"b.css\";.y{{background:url(i.svg)}}</style><base href=\"sub/\">\
         <style>@import \"c.css\";.w{{background:url(i.svg)}}</style>{BODY}"
    );
    let files = [
        ("b.css", marked("b.css")),
        ("sub/c.css", ".z{color:red}".to_owned()),
    ];
    let (out, asked) = render_with(&page, &["b.css", "c.css", "sub/c.css"], &files);
    assert_eq!(asked, ["b.css", "sub/c.css"]);
    assert!(
        out.html.contains(&format!(
            "<style>{}\n.y{{background:url(i.svg)}}</style>",
            marked("b.css")
        )),
        "{}",
        out.html
    );
    assert!(
        out.html
            .contains("<style>.z{color:red}\n.w{background:url(i.svg)}</style>"),
        "{}",
        out.html
    );
}

/// A linked sheet's `@import`s and `url()`s resolve against the sheet's
/// URL, the base applied (`bu-import`: Chromium 153 fetched
/// `/c/sub/a.css`, `/c/sub/b.css`, `/c/sub/c/d.css` and `/c/sub/c/i.svg`;
/// `bu-import-dir`: `/c/sub/css/a.css`, `/c/sub/c/d.css`, `/c/sub/c/i.svg`).
/// The `<style>` the link becomes stays where the link was, after the base,
/// so its `url()`s are written relative to the base, as the link's `href`
/// is: `c/i.svg`. Both print alike with surimono's output. (On main the
/// loader is asked for `a.css` and `css/a.css`.)
#[test]
fn a_linked_sheets_imports_and_urls_follow_it_under_a_base() {
    let files = [
        ("sub/a.css", "@import \"b.css\";".to_owned()),
        ("sub/b.css", "@import \"c/d.css\";".to_owned()),
        ("sub/c/d.css", ".y{background:url(i.svg)}".to_owned()),
        ("sub/css/a.css", "@import \"../c/d.css\";".to_owned()),
    ];
    let page = format!("{HEAD}<base href=\"sub/\"><link rel=stylesheet href=a.css>{BODY}");
    let (out, asked) = render_with(&page, &["sub/"], &files);
    assert_eq!(asked, ["sub/a.css", "sub/b.css", "sub/c/d.css"]);
    assert!(
        out.html
            .contains(r#"<style rel="stylesheet" href="a.css">.y{background:url("c/i.svg")}"#),
        "{}",
        out.html
    );
    let page = format!("{HEAD}<base href=\"sub/\"><link rel=stylesheet href=css/a.css>{BODY}");
    let (out, asked) = render_with(&page, &["sub/"], &files);
    assert_eq!(asked, ["sub/css/a.css", "sub/c/d.css"]);
    assert!(
        out.html
            .contains(r#"<style rel="stylesheet" href="css/a.css">.y{background:url("c/i.svg")}"#),
        "{}",
        out.html
    );
}

/// Where Chromium's base can't be known, or isn't the one the page names, a
/// link whose URL depends on it stays as written: Chromium then fetches for
/// the output what it fetches for the page, and they print alike (each
/// measured so). An absolute `href` doesn't depend on the base and is
/// loaded as written, but stays a link too: the guard can't read the sheet
/// left, which may show any `<style>`. (On main, `a.css` is asked for and written in each time,
/// which prints differently where Chromium fetched another sheet.)
///
/// - `bs-plain`, `bs-change-before`, `bs-remove-before`: a page that runs a
///   script (Chromium fetched `sub/a.css`, `other/a.css`, `a.css`);
/// - `bb-csp`, `bb-csp-self`: a CSP `base-uri` (`a.css`, `sub/a.css`);
/// - `bb-data`, `bb-js`: Chromium ignores the base (`a.css`);
/// - `bb-invalid`, `bb-invalid2`: Chromium applied no sheet;
/// - `bb-backslash`: Chromium fetched `sub/a.css`, the `\` read as `/`.
#[test]
fn where_the_base_cant_be_known_the_link_stays() {
    for (case, head) in [
        ("bs-plain", "<base href=\"sub/\"><script>1</script>"),
        (
            "bs-change-before",
            "<base href=\"sub/\"><script>document.querySelector('base').setAttribute('href','other/')</script>",
        ),
        (
            "bs-remove-before",
            "<base href=\"sub/\"><script>document.querySelector('base').remove()</script>",
        ),
        (
            "bb-csp",
            "<meta http-equiv=Content-Security-Policy content=\"base-uri 'none'\"><base href=\"sub/\">",
        ),
        (
            "bb-csp-self",
            "<meta http-equiv=Content-Security-Policy content=\"base-uri 'self'\"><base href=\"sub/\">",
        ),
        ("bb-data", "<base href=\"data:text/html,x/\">"),
        ("bb-js", "<base href=\"javascript:void(0)/\">"),
        ("bb-invalid", "<base href=\"http://[x/\">"),
        ("bb-invalid2", "<base href=\"http://a b/\">"),
        ("bb-backslash", "<base href=\"sub\\\">"),
    ] {
        let page = format!(
            "{HEAD}{head}<link rel=stylesheet href=a.css>\
             <link rel=stylesheet href=\"http://attack.surimono.test/c/a.css\">{BODY}"
        );
        let (out, asked) = render(&page, PATHS);
        assert!(
            asked.iter().all(|u| u.starts_with("http://")),
            "{case}: {asked:?}"
        );
        assert!(
            out.html
                .contains("<link rel=\"stylesheet\" href=\"a.css\">"),
            "{case}: {}",
            out.html
        );
        assert!(
            left(&out).iter().any(|(u, _)| *u == "a.css"),
            "{case}: {:?}",
            out.report.failed
        );
    }
}

/// The report names the URL the loader was asked for: with the base
/// applied. (On main, the `href` as written: `a.css`.)
#[test]
fn the_report_names_the_url_asked_for() {
    let page = format!("{HEAD}<base href=\"sub/\"><link rel=stylesheet href=a.css>{BODY}");
    let (out, asked) = render_with(&page, &["sub/"], &[]);
    assert_eq!(asked, ["sub/a.css"]);
    assert_eq!(out.report.failed.len(), 1, "{:?}", out.report.failed);
    assert_eq!(out.report.failed[0].url, "sub/a.css");
}

/// A base reaches nothing the allowlist refuses: every URL it makes goes
/// through the same allowlist as one the page writes itself. Each page also
/// has a link the base does make allowed, so each fails on main, where that
/// one is asked for as written and refused.
#[test]
fn a_hostile_base_reaches_nothing_the_allowlist_refuses() {
    let ok = "<link rel=stylesheet href=ok.css>";
    for (case, base, links) in [
        ("climb", "assets/x/", "../../secret.css ../../../etc/passwd"),
        ("file", "file:///etc/", "passwd shadow"),
        ("pct", "assets/x/y/%2e%2e/", "%2e%2e/%2e%2e/secret.css"),
        ("ctrl", "assets/x/", "%00/../../a.css \u{1}../a.css"),
    ] {
        let mut page = format!("{HEAD}<base href=\"{base}\">{ok}");
        for l in links.split(' ') {
            page.push_str(&format!("<link rel=stylesheet href=\"{l}\">"));
        }
        page.push_str(BODY);
        let ok_url = if case == "file" {
            "file:///etc/ok.css"
        } else {
            "assets/x/ok.css"
        };
        let allow = ["assets/x/", "file:///etc/ok.css"];
        let files = [(ok_url, marked("ok"))];
        let (_, asked) = render_with(&page, &allow, &files);
        assert_eq!(asked, [ok_url], "{case}");
    }
    // A backslash or a control character in the base itself: nothing is
    // resolved against it, and the page renders.
    for base in ["assets\\x\\", "assets/\u{1}/", "assets/\t../../"] {
        let page = format!("{HEAD}<base href=\"{base}\">{ok}{BODY}");
        let (out, asked) = render_with(&page, &["assets/"], &[]);
        assert!(
            asked
                .iter()
                .all(|u| u.starts_with("assets/") && !u.contains("..")),
            "{base:?}: {asked:?}"
        );
        assert!(out.html.contains("<link"), "{base:?}");
    }
}

/// Bounds: a base longer than 8 KiB, and 10,000 `<base>` elements, end in a
/// typed result, quickly, and ask the loader for nothing outside the list;
/// the first `<base>` still counts. (On main the 10,000 page asks for
/// `ok.css`.)
#[test]
fn many_or_long_bases_end_quickly() {
    let long = format!("{}/", "a".repeat(1 << 20));
    let page = format!("{HEAD}<base href=\"{long}\"><link rel=stylesheet href=ok.css>{BODY}");
    let start = Instant::now();
    let (out, asked) = render_with(&page, &["a"], &[]);
    assert!(asked.is_empty(), "{asked:?}");
    assert!(left(&out).iter().any(|(u, _)| *u == "ok.css"));
    let mut page = format!("{HEAD}<base href=\"sub/\">");
    for i in 0..10_000 {
        page.push_str(&format!("<base href=\"x{i}/\">"));
    }
    page.push_str("<link rel=stylesheet href=ok.css>");
    page.push_str(BODY);
    let (_, asked) = render_with(&page, &["sub/"], &[("sub/ok.css", marked("ok"))]);
    assert_eq!(asked, ["sub/ok.css"]);
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
}

/// A page with styles and a link on both sides of its base renders
/// byte-identically twice, asking for each sheet where Chromium 153 fetched
/// it (`bu-page-import`, `bu-page-import-before`, `bu-import`). (On main,
/// `a.css` and `b.css` only.)
#[test]
fn a_page_with_a_base_renders_alike_twice() {
    let page = format!(
        "{HEAD}<style>@import \"b.css\";</style><base href=\"sub/\"><link rel=stylesheet href=a.css>\
         <style>@import \"b.css\";</style>{BODY}"
    );
    let files = [
        ("b.css", marked("b.css")),
        ("sub/b.css", marked("sub/b.css")),
        (
            "sub/a.css",
            "@import \"b.css\";.y{background:url(i.svg)}".to_owned(),
        ),
    ];
    let (a, mut asked) = render_with(&page, &["b.css", "sub/"], &files);
    let (b, _) = render_with(&page, &["b.css", "sub/"], &files);
    assert_eq!(a.html, b.html);
    asked.sort();
    assert_eq!(asked, ["b.css", "sub/a.css", "sub/b.css"]);
}

/// A `<base>` the parser fosters out of a table lands before it, but the
/// parser inserted what came before it in the table first, and Chromium
/// resolved that against the page's address (#226's review: `r-foster`,
/// `r-foster-caption`, `r2-foster-style-import`: Chromium 153 fetched
/// `/c/a.css` and `/c/b.css`). Those are asked for as written, as on main;
/// the page's tree, where the base is first, can't tell, the page as it came
/// can. A base that was already before the table still counts for what is in
/// it (`bf-before-table`: Chromium 153 fetched `/c/sub/a.css`).
#[test]
fn a_fostered_base_doesnt_count_for_what_came_before_it() {
    for (case, body) in [
        (
            "r-foster",
            "<table><tr><td><link rel=stylesheet href=\"a.css\">cell</td></tr><base href=\"sub/\"></table>",
        ),
        (
            "r-foster-caption",
            "<table><caption><link rel=stylesheet href=\"a.css\">cap</caption><base href=\"sub/\"></table>",
        ),
    ] {
        let page = format!("{HEAD}</head><body>{body}<p class=x>x</p></body></html>");
        let (out, asked) = render(&page, PATHS);
        assert_eq!(asked, ["a.css"], "{case}");
        assert!(out.html.contains(&marked("a.css")), "{case}: {}", out.html);
    }
    let page = format!(
        "{HEAD}</head><body><table><style>@import \"b.css\";</style><tr><td>cell</td></tr>\
         <base href=\"sub/\"></table><p class=x>x</p></body></html>"
    );
    let files = [
        ("b.css", marked("b.css")),
        ("sub/b.css", marked("sub/b.css")),
    ];
    let (out, asked) = render_with(&page, &["b.css", "sub/"], &files);
    assert_eq!(asked, ["b.css"], "r2-foster-style-import");
    assert!(out.html.contains(&marked("b.css")), "{}", out.html);
    let page = format!(
        "{HEAD}</head><body><base href=\"sub/\"><table><tr><td>\
         <link rel=stylesheet href=\"a.css\">cell</td></tr></table><p class=x>x</p></body></html>"
    );
    let (_, asked) = render(&page, PATHS);
    assert_eq!(asked, ["sub/a.css"], "bf-before-table");
}

/// A `base` in MathML's `annotation-xml` is HTML's to Chromium and MathML's
/// to the printer's parse: links stay as written (#226's review: `r-math-ann`
/// and `r2-math-ann-link` print alike only so; on main `a.css` is written
/// in).
#[test]
fn a_mathml_base_keeps_the_links() {
    for (case, inner) in [
        ("r-math-ann", ""),
        ("r2-math-ann-link", "<link rel=stylesheet href=\"b.css\">"),
    ] {
        let page = format!(
            "{HEAD}</head><body><math><annotation-xml encoding=\"text/html\"><base href=\"sub/\">{inner}\
             </annotation-xml></math><link rel=stylesheet href=\"a.css\"><p class=x>x</p></body></html>"
        );
        let (out, asked) = render(&page, PATHS);
        assert!(asked.is_empty(), "{case}: {asked:?}");
        assert!(
            out.html
                .contains("<link rel=\"stylesheet\" href=\"a.css\">"),
            "{case}: {}",
            out.html
        );
    }
}

/// #226's review, B2: 20,000 links under a 7.5 KB relative base render, with
/// the default limits (main: 0.20 s; the first head of this branch failed
/// with a time-limit error), the same URL or 50 distinct ones. How much
/// work they take is bounded by counts (`base.rs`'s
/// `links_under_a_long_base_take_a_bounded_number_of_joins`), not here.
#[test]
fn twenty_thousand_links_under_a_long_base_render() {
    let base = format!("{}/", "s".repeat(29)).repeat(250);
    for distinct in [1, 50] {
        let mut page = format!("{HEAD}<base href=\"{base}\">");
        for i in 0..20_000 {
            page.push_str(&format!("<link rel=stylesheet href=a{}.css>", i % distinct));
        }
        page.push_str(BODY);
        let keys: Vec<String> = (0..distinct).map(|i| format!("{base}a{i}.css")).collect();
        let files: Vec<(&str, String)> = keys
            .iter()
            .map(|k| (k.as_str(), ".x{}".to_owned()))
            .collect();
        let allow: Vec<&str> = keys.iter().map(String::as_str).collect();
        let font =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fonts/NotoSans-Regular.ttf");
        let bytes = std::fs::read(&font).unwrap_or_else(|e| panic!("{e}"));
        let scale: u32 = std::env::var("SURIMONO_TEST_TIME_SCALE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1);
        let limits = Limits {
            time: Limits::default().time * scale,
            ..Limits::default()
        };
        let asked = Arc::new(Mutex::new(0usize));
        let log = Arc::clone(&asked);
        let served: HashMap<String, String> = files
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect();
        let loader = ResourceLoader::new(allow.iter().map(|a| (*a).to_owned()), move |url| {
            *log.lock().unwrap_or_else(|e| e.into_inner()) += 1;
            served
                .get(url)
                .map(|t| t.clone().into_bytes())
                .ok_or_else(|| "404".to_owned())
        });
        let renderer = Renderer::new(
            Options::new()
                .font(bytes)
                .pool_size(1)
                .limits(limits)
                .resource_loader(loader),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let out = renderer
            .render_page(&page)
            .unwrap_or_else(|e| panic!("{distinct}: {e}"));
        assert_eq!(*asked.lock().unwrap_or_else(|e| e.into_inner()), distinct);
        assert!(out.html.contains(".x{}"), "{distinct}");
    }
}

/// #226's delta review, B3: a scheme-relative base with no path names a
/// host, not a directory. `dp-dslash-host`: Chromium 153 fetched
/// `/c/sub/a.css` on the base's host for `<base href="//attack.surimono.test">`
/// and `c/sub/a.css`, so the loader is asked for
/// `//attack.surimono.test/c/sub/a.css` (a4e3b746 asked for `//c/sub/a.css`,
/// host `c`). `dp-dslash`: under `<base href="//">` Chromium applies no
/// sheet; the link stays as written (a4e3b746 asked for `//a.css`).
#[test]
fn a_scheme_relative_base_names_a_host() {
    let page = format!(
        "{HEAD}<base href=\"//attack.surimono.test\"><link rel=stylesheet href=\"c/sub/a.css\">{BODY}"
    );
    let files = [
        ("//attack.surimono.test/c/sub/a.css", marked("sub/a.css")),
        ("//c/sub/a.css", marked("wrong host")),
    ];
    let (out, asked) = render_with(
        &page,
        &["//attack.surimono.test/c/sub/a.css", "//c/sub/a.css"],
        &files,
    );
    assert_eq!(asked, ["//attack.surimono.test/c/sub/a.css"]);
    assert!(out.html.contains(&marked("sub/a.css")), "{}", out.html);
    let page = format!("{HEAD}<base href=\"//\"><link rel=stylesheet href=a.css>{BODY}");
    let files = [
        ("//a.css", marked("wrong host")),
        ("a.css", marked("a.css")),
    ];
    let (out, asked) = render_with(&page, &["//a.css", "a.css"], &files);
    assert!(asked.is_empty(), "{asked:?}");
    assert!(
        out.html
            .contains("<link rel=\"stylesheet\" href=\"a.css\">"),
        "{}",
        out.html
    );
}

/// Only the table a `<base>` was fostered out of is asked for as written: a
/// table the parser made after the base resolves against it
/// (`df-table-after-base-later`, #226's delta review: Chromium 153 fetched
/// `/c/sub/a.css`).
#[test]
fn a_table_after_a_fostered_base_resolves_against_it() {
    let page = format!(
        "{HEAD}</head><body><table><tr><td>c</td></tr><base href=\"sub/\"></table>\
         <table><tr><td><link rel=stylesheet href=\"a.css\">d</td></tr></table>\
         <p class=x>x</p></body></html>"
    );
    let (out, asked) = render(&page, PATHS);
    assert_eq!(asked, ["sub/a.css"]);
    assert!(out.html.contains(&marked("sub/a.css")), "{}", out.html);
}
