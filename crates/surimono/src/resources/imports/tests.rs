use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::resources::{ResourceKind, ResourceLoader, Source};

fn gate_flag() -> AtomicBool {
    AtomicBool::new(false)
}

/// Inlines `css` (a page `<style>`, or a sheet at `base`) with `files`
/// served, and gives the result and the fetcher's failures.
fn run(
    files: &[(&str, &str)],
    css: &str,
    base: Option<&str>,
) -> (Option<String>, Vec<(String, ResourceFailureReason)>) {
    let map: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|(u, t)| ((*u).to_owned(), t.as_bytes().to_vec()))
        .collect();
    let loader = ResourceLoader::from_map(map);
    run_with(&loader, css, base, 64 << 20)
}

fn run_with(
    loader: &ResourceLoader,
    css: &str,
    base: Option<&str>,
    room: usize,
) -> (Option<String>, Vec<(String, ResourceFailureReason)>) {
    let stop = gate_flag();
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let mut fetcher = Fetcher::new(Some(Source::Shared(loader)), room);
    let out = Inliner::new(&mut fetcher, &gate, true)
        .sheet(css, base)
        .unwrap_or_else(|e| panic!("{e}"));
    let failures = fetcher
        .failures
        .kept
        .iter()
        .map(|f| (f.url.clone(), f.reason.clone()))
        .collect();
    (out, failures)
}

fn inlined(files: &[(&str, &str)], css: &str) -> String {
    run(files, css, None)
        .0
        .unwrap_or_else(|| panic!("left as written: {css}"))
}

fn refused(files: &[(&str, &str)], css: &str) {
    assert_eq!(run(files, css, None).0, None, "{css}");
}

#[test]
fn each_condition_wraps_the_sheet() {
    let a = [("a.css", ".a{color:red}")];
    for (import, expected) in [
        ("@import url(a.css);", ".a{color:red}\n"),
        ("@import 'a.css';", ".a{color:red}\n"),
        ("@import url( \"a.css\" );", ".a{color:red}\n"),
        ("@import url(a.css) print;", "@media print{.a{color:red}\n}"),
        (
            "@import url(a.css) not print, (min-width: 1px);",
            "@media not print, (min-width: 1px){.a{color:red}\n}",
        ),
        ("@import url(a.css) layer;", "@layer{.a{color:red}\n}"),
        (
            "@import url(a.css) LAYER(x.y);",
            "@layer x.y{.a{color:red}\n}",
        ),
        (
            "@import url(a.css) layer( x );",
            "@layer x{.a{color:red}\n}",
        ),
        (
            "@import url(a.css) supports(display: grid);",
            "@supports (display: grid){.a{color:red}\n}",
        ),
        (
            "@import url(a.css) layer(l) supports(not (x: y)) screen and (color);",
            "@media screen and (color){@supports (not (x: y)){@layer l{.a{color:red}\n}}}",
        ),
        ("@import url(a.css) /* c */ ;", ".a{color:red}\n"),
        ("@import url(a.css)", ".a{color:red}\n"),
    ] {
        assert_eq!(inlined(&a, import), expected, "{import}");
    }
}

#[test]
fn leading_statements_stay_and_order_holds() {
    let files = [("a.css", ".a{}"), ("b.css", ".b{}")];
    assert_eq!(
        inlined(
            &files,
            "@charset \"utf-8\"; /*x*/ @layer p, q; @import 'a.css' layer(q); <!-- @import 'b.css'; .c{}"
        ),
        "@charset \"utf-8\"; /*x*/ @layer p, q; @layer q{.a{}\n} <!-- .b{}\n .c{}"
    );
}

#[test]
fn an_imported_sheets_imports_come_first_in_it() {
    let files = [
        ("a.css", "@import 'b.css' print; .a{}"),
        ("b.css", "@import url(c.css) layer(c); .b{}"),
        ("c.css", ".c{}"),
    ];
    assert_eq!(
        inlined(&files, "@import 'a.css' screen;"),
        "@media screen{@media print{@layer c{.c{}\n} .b{}\n} .a{}\n}"
    );
}

#[test]
fn a_diamond_is_written_twice() {
    let files = [
        ("a.css", "@import 'd.css' layer(x);"),
        ("b.css", "@import 'd.css' print;"),
        ("d.css", ".d{}"),
    ];
    assert_eq!(
        inlined(&files, "@import 'a.css'; @import 'b.css';"),
        "@layer x{.d{}\n}\n @media print{.d{}\n}\n"
    );
}

#[test]
fn a_failed_load_keeps_its_layer() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let loader = ResourceLoader::new(["a.css", "gone.css"], move |url: &str| {
        counted.fetch_add(1, Ordering::Relaxed);
        match url {
            "a.css" => Ok(b".a{}".to_vec()),
            _ => Err("404".to_owned()),
        }
    });
    let (out, failures) = run_with(
        &loader,
        "@import 'gone.css' layer(g) print; @import 'gone.css'; @import 'a.css';",
        None,
        1 << 20,
    );
    assert_eq!(out.as_deref(), Some("@media print{@layer g{\n}}  .a{}\n"));
    // A repeated URL loads once, and its failure is reported each time.
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    let failed = (
        "gone.css".to_owned(),
        ResourceFailureReason::Failed("404".into()),
    );
    assert_eq!(failures, [failed.clone(), failed]);
}

#[test]
fn what_isnt_neutral_is_left_as_written() {
    let a = [("a.css", ".a{}")];
    for css in [
        // Not in the leading run, or something after it.
        ".x{} @import 'a.css';",
        "@import 'a.css'; .x{} @import 'a.css';",
        "a::bogus{} @import 'a.css';",
        // Preludes this doesn't read.
        "@import;",
        "@import foo;",
        "@import 'a.css' layer();",
        "@import 'a.css' layer(1x);",
        "@import 'a.css' layer(a b);",
        "@import 'a.css' layer(a .b);",
        "@import 'a.css' layer(revert);",
        "@import 'a.css' supports();",
        "@import 'a.css' supports(display:block) layer(x);",
        "@import 'a.css' screen layer;",
        "@import 'a.css' print);",
        "@import 'a.css' url(b.css);",
        "@import 'a.css' (min-width: 1px;",
        "@import '#x';",
        // Namespaces are a sheet's own.
        "@import 'a.css'; @namespace svg url(http://www.w3.org/2000/svg);",
        // Off the allowlist.
        "@import 'b.css';",
        "@import url(https://elsewhere.example/a.css);",
        // `</` would end the `<style>`.
        "@import 'a.css'; a</b{}",
    ] {
        refused(&a, css);
    }
    // A sheet that holds what can't be written elsewhere.
    for sheet in [
        "@namespace url(x); .a{}",
        ".a{color:red",
        ".a{} .b",
        ".a{content:'x",
        ".a{} /* x",
        ".a{background:url(x.png",
        ".a{} @media print",
        "@import 'b.css'; .a{} @import 'c.css';",
        ".a{} \\",
        ".a{--u: url(img.png)}",
        "@property --u{syntax:'<url>';inherits:false;initial-value:url(i.png)}",
    ] {
        let files = [("sub/a.css", sheet), ("b.css", ""), ("c.css", "")];
        refused(&files, "@import 'sub/a.css';");
    }
}

#[test]
fn an_unclosed_end_is_fine_in_the_page_itself() {
    let a = [("a.css", ".a{}")];
    assert_eq!(
        inlined(&a, "@import 'a.css'; .x{color:red"),
        ".a{}\n .x{color:red"
    );
}

#[test]
fn relative_urls_follow_the_sheet() {
    let files = [
        (
            "css/a.css",
            "@import 'b.css'; .a{background:url(img/a.png)} @font-face{font-family:F;src:url('../f.woff2') format('woff2'), local(x)} .s{background:image-set('i.png' 1x, url(j.png) 2x)} .h{mask:url(#m)} .abs{background:url(/root.png)} .q{background:url(?v=1)}",
        ),
        ("css/b.css", ".b{background:url(\"b.png\")}"),
    ];
    assert_eq!(
        inlined(&files, "@import url(css/a.css);"),
        ".b{background:url(\"css/b.png\")}\n .a{background:url(\"css/img/a.png\")} @font-face{font-family:F;src:url(\"f.woff2\") format('woff2'), local(x)} .s{background:image-set(\"css/i.png\" 1x, url(\"css/j.png\") 2x)} .h{mask:url(#m)} .abs{background:url(/root.png)} .q{background:url(\"css/a.css?v=1\")}\n"
    );
    // A custom property's absolute URL means the same anywhere.
    let files = [("a/a.css", ".a{--u:url(https://x.example/i.png)}")];
    assert_eq!(
        inlined(&files, "@import 'a/a.css';"),
        ".a{--u:url(https://x.example/i.png)}\n"
    );
}

#[test]
fn rebase_joins_as_the_page_would() {
    for (base, reference, expected) in [
        (None, "a.css", Some("a.css")),
        (Some("css/a.css"), "b.css", Some("css/b.css")),
        (Some("css/a.css"), "../b.css", Some("b.css")),
        (Some("css/a.css"), "../../b.css", Some("../b.css")),
        (Some("css/x/a.css"), "./y/../../b.css", Some("css/b.css")),
        (Some("css/a.css"), "..", Some("./")),
        (Some("css/a.css"), "x/.", Some("css/x/")),
        (
            Some("css/a.css"),
            "%2E%2e/b.css?x/../y",
            Some("b.css?x/../y"),
        ),
        (Some("css/a.css?v=2#f"), "b.css", Some("css/b.css")),
        (Some("css/a.css"), "/b.css", Some("/b.css")),
        (
            Some("css/a.css"),
            "//cdn.example/b.css",
            Some("//cdn.example/b.css"),
        ),
        (Some("css/a.css"), "?x", Some("css/a.css?x")),
        (Some("a.css"), "b.css", Some("b.css")),
        (Some("/assets/a.css"), "b.css", Some("/assets/b.css")),
        (Some("/assets/a.css"), "../../b.css", Some("/b.css")),
        (Some("/assets/x/a.css"), "../b.css", Some("/assets/b.css")),
        (
            Some("//cdn.example/x/a.css"),
            "/b.css",
            Some("//cdn.example/b.css"),
        ),
        (
            Some("//cdn.example/x/a.css"),
            "b.css",
            Some("//cdn.example/x/b.css"),
        ),
        (Some("//cdn.example"), "b.css", Some("//cdn.example/b.css")),
        (
            Some("https://cdn.example/x/a.css"),
            "../b.css",
            Some("https://cdn.example/b.css"),
        ),
        (
            Some("https://cdn.example/x/a.css"),
            "//o.example/b",
            Some("https://o.example/b"),
        ),
        (
            Some("css/a.css"),
            "https://o.example/b.css",
            Some("https://o.example/b.css"),
        ),
        (Some("css/a.css"), " b.css\n", Some("css/b.css")),
        (Some("css/a.css"), "#x", Some("#x")),
        (Some("css/a.css"), "", None),
        (Some("css/a.css"), "a\\b.css", None),
        (Some("css/.."), "b.css", None),
        (Some("css/%2E%2e"), "b.css", None),
        (Some("css/a.css"), "é.css", None),
        (Some("data:text/css,x"), "b.css", None),
        (
            Some("data:text/css,x"),
            "https://o.example/b.css",
            Some("https://o.example/b.css"),
        ),
        (Some("mailto:x"), "b.css", None),
    ] {
        assert_eq!(
            rebase(base, reference, false).as_deref(),
            expected,
            "{base:?} {reference:?}"
        );
    }
    assert_eq!(rebase(Some("a.css"), "#x", true), None);
}

#[test]
fn data_urls_decode_as_chromium_reads_them() {
    for (url, expected) in [
        ("data:text/css,.a%7Bcolor:red%7D", Some(".a{color:red}")),
        ("DATA:Text/CSS,.a{}", Some(".a{}")),
        ("data:text/css;base64,LmF7fQ==", Some(".a{}")),
        ("data:text/css;BASE64,LmF7f Q", Some(".a{}")),
        ("data:text/css;charset=utf-8,.a{}", Some(".a{}")),
        ("data:text/css;charset=\"UTF-8\",%C3%A9{}", Some("é{}")),
        ("data:text/css;charset=iso-8859-1,.a{}", Some(".a{}")),
        ("data:text/css,.a{}#frag", Some(".a{}")),
        ("data:text/css,%EF%BB%BF.a{}", Some(".a{}")),
        ("data:text/css;charset=iso-8859-1,%C3%A9{}", None),
        ("data:text/css;charset=iso-2022-jp,.a{}", None),
        ("data:text/css;charset=bogus,.a{}", None),
        ("data:text/css,%E9{}", None),
        ("data:text/css,%FF%FE.a", None),
        ("data:,.a{}", None),
        ("data:text/plain,.a{}", None),
        ("data:;base64,LmF7fQ==", None),
        ("data:text/css;base64,L", None),
        ("data:text/css;base64,*", None),
        ("data:text/css", None),
        ("data:text/css,@charset \"iso-8859-1\"; %C3%A9{}", None),
        (
            "data:text/css,@charset \"iso-8859-1\"; .a{}",
            Some("@charset \"iso-8859-1\"; .a{}"),
        ),
        ("https://x.example/a.css", None),
    ] {
        assert_eq!(decode_data_url(url).as_deref(), expected, "{url}");
    }
}

#[test]
fn data_imports_need_no_loader() {
    let stop = gate_flag();
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let mut fetcher = Fetcher::new(None, 1 << 20);
    let mut inliner = Inliner::new(&mut fetcher, &gate, false);
    let out = inliner
        .sheet(
            "@import url(\"data:text/css,@import 'data:text/css,.b{}' print; .a%7B%7D\") layer(x);",
            None,
        )
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        out.as_deref(),
        Some("@layer x{@media print{.b{}\n} .a{}\n}")
    );
    // Relative URLs in a `data:` sheet resolve against nothing in Chromium.
    let out = inliner
        .sheet(
            "@import url('data:text/css,.a{background:url(i.png)}');",
            None,
        )
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(out, None);
    // And anything else needs a loader.
    let out = inliner
        .sheet("@import 'a.css';", None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(out, None);
    assert_eq!(fetcher.failures.count, 0);
}

#[test]
fn encodings_other_than_utf8_are_left_as_written() {
    refused(
        &[("a.css", "@charset \"iso-8859-1\"; .é{}")],
        "@import 'a.css';",
    );
    refused(
        &[("a.css", "@charset \"iso-2022-jp\"; .a{}")],
        "@import 'a.css';",
    );
    assert_eq!(
        inlined(
            &[("a.css", "@charset \"iso-8859-1\"; .a{}")],
            "@import 'a.css';"
        ),
        " .a{}\n"
    );
    assert_eq!(
        inlined(&[("a.css", "@charset \"utf-8\"; .é{}")], "@import 'a.css';"),
        " .é{}\n"
    );
    // Not UTF-8 at all: the loader's bytes fail, and the import stays.
    let loader = ResourceLoader::from_map([("a.css", vec![b'.', 0xE9, b'{', b'}'])]);
    let (out, failures) = run_with(&loader, "@import 'a.css';", None, 1 << 20);
    assert_eq!(out, None);
    assert_eq!(
        failures,
        [("a.css".to_owned(), ResourceFailureReason::NotUtf8)]
    );
    // A BOM goes, as the fetcher takes it off.
    assert_eq!(
        inlined(&[("a.css", "\u{feff}.a{}")], "@import 'a.css';"),
        ".a{}\n"
    );
}

#[test]
fn cycles_are_refused() {
    refused(&[("a.css", "@import 'a.css';")], "@import 'a.css';");
    refused(
        &[("a.css", "@import 'b.css';"), ("b.css", "@import 'a.css';")],
        "@import 'a.css';",
    );
    // A sheet that imports itself is a cycle from its own link too.
    let files = [("css/a.css", "@import 'a.css';")];
    assert_eq!(run(&files, "@import 'a.css';", Some("css/a.css")).0, None);
}

/// A loader that serves `x.css?N` as an import of `x.css?N+1`, and counts.
fn chain_loader(calls: Arc<AtomicUsize>) -> ResourceLoader {
    ResourceLoader::new(["x/"], move |url: &str| {
        calls.fetch_add(1, Ordering::Relaxed);
        let n: usize = url
            .rsplit('?')
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        Ok(format!("@import 'x.css?{}'; .l{n}{{}}", n + 1).into_bytes())
    })
}

#[test]
fn depth_is_bounded() {
    let calls = Arc::new(AtomicUsize::new(0));
    let loader = chain_loader(Arc::clone(&calls));
    let (out, _) = run_with(&loader, "@import 'x/x.css?1';", None, 1 << 20);
    assert_eq!(out, None);
    assert_eq!(calls.load(Ordering::Relaxed), MAX_DEPTH);

    // As deep as allowed: the last sheet imports nothing.
    let loader = ResourceLoader::new(["x/"], |url: &str| {
        let n: usize = url
            .rsplit('?')
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        Ok(if n < MAX_DEPTH {
            format!("@import 'x.css?{}' layer(l{n}); .l{n}{{}}", n + 1)
        } else {
            ".last{}".to_owned()
        }
        .into_bytes())
    });
    let (out, _) = run_with(&loader, "@import 'x/x.css?1';", None, 1 << 20);
    let out = out.unwrap_or_else(|| panic!("{MAX_DEPTH} deep is inlined"));
    assert!(out.contains(".last{}"), "{out}");
    assert_eq!(out.matches("@layer").count(), MAX_DEPTH - 1);
}

#[test]
fn imports_per_page_are_bounded() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let loader = ResourceLoader::new(["x/"], move |_| {
        counted.fetch_add(1, Ordering::Relaxed);
        Ok(b".a{}".to_vec())
    });
    let ok: String = (0..MAX_IMPORTS)
        .map(|i| format!("@import 'x/{i}.css';"))
        .collect();
    assert!(run_with(&loader, &ok, None, 64 << 20).0.is_some());
    let over: String = (0..100_000)
        .map(|i| format!("@import 'x/{i}.css';"))
        .collect();
    calls.store(0, Ordering::Relaxed);
    let (out, _) = run_with(&loader, &over, None, 64 << 20);
    assert_eq!(out, None);
    assert_eq!(calls.load(Ordering::Relaxed), MAX_IMPORTS);
    // One URL 100,000 times: the count holds, whatever the cache.
    let same = "@import 'x/a.css';".repeat(100_000);
    let (out, _) = run_with(&loader, &same, None, 64 << 20);
    assert_eq!(out, None);
}

#[test]
fn imported_bytes_are_bounded() {
    // Each use of a sheet is charged: 200 uses of 1 MiB don't fit in 64 MiB.
    let loader = ResourceLoader::new(["x/"], |_| Ok(vec![b' '; 1 << 20]));
    let css = "@import 'x/a.css';".repeat(200);
    let (out, failures) = run_with(&loader, &css, None, 8 << 20);
    assert_eq!(out, None);
    assert!(
        failures
            .iter()
            .any(|(_, r)| *r == ResourceFailureReason::TooLarge),
        "{failures:?}"
    );
    // Past MAX_INLINED_BYTES even with room to spare.
    let (out, _) = run_with(&loader, &"@import 'x/a.css';".repeat(9), None, 1 << 30);
    assert_eq!(out, None);
    let (out, _) = run_with(&loader, &"@import 'x/a.css';".repeat(7), None, 1 << 30);
    assert!(out.is_some());
}

#[test]
fn every_load_counts_against_the_renders_cap() {
    let loader = ResourceLoader::new(["x/"], |_| Ok(b".a{}".to_vec()));
    let stop = gate_flag();
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let mut fetcher = Fetcher::new(Some(Source::Shared(&loader)), 1 << 20);
    for i in 0..crate::resources::MAX_LOADS - 1 {
        assert!(fetcher.script(&format!("x/s{i}.js")).is_some());
    }
    let mut inliner = Inliner::new(&mut fetcher, &gate, true);
    let out = inliner
        .sheet("@import 'x/a.css'; @import 'x/b.css';", None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(out, None);
    assert_eq!(
        fetcher.failures.kept[0].reason,
        ResourceFailureReason::TooManyLoads
    );
    assert_eq!(fetcher.failures.kept[0].kind, ResourceKind::Stylesheet);
}

#[test]
fn a_slow_or_cancelled_render_stops() {
    let stop = AtomicBool::new(false);
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let seen = Arc::new(Mutex::new(0));
    let s = Arc::clone(&seen);
    let loader = ResourceLoader::new(["x/"], move |_| {
        *s.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        Ok(b".a{}".to_vec())
    });
    let mut fetcher = Fetcher::new(Some(Source::Shared(&loader)), 1 << 20);
    stop.store(true, Ordering::Release);
    let css = ".a{}".repeat(10_000);
    let result =
        Inliner::new(&mut fetcher, &gate, true).sheet(&format!("@import 'x/a.css'; {css}"), None);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
}

#[test]
fn nesting_is_bounded_without_recursion_a_page_can_deepen() {
    let deep = format!("{}{}", "(".repeat(100_000), ")".repeat(100_000));
    refused(&[("a.css", &format!(".a{{x:{deep}}}"))], "@import 'a.css';");
    let deep_media = format!("@import 'a.css' {deep};");
    refused(&[("a.css", ".a{}")], &deep_media);
}

#[test]
fn huge_sheets_are_read_once_per_use() {
    let big = ".a{color:red}".repeat(200_000);
    let files = [("a.css", big.as_str())];
    let out = inlined(&files, "@import 'a.css' print;");
    assert_eq!(out.len(), big.len() + "@media print{\n}".len());
}

#[test]
fn a_slow_loader_runs_out_of_the_renders_load_time() {
    let loader = ResourceLoader::new(["x/"], |_| Ok(b".a{}".to_vec()));
    let stop = gate_flag();
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let mut fetcher = Fetcher::new(Some(Source::Shared(&loader)), 1 << 20);
    assert!(fetcher.script("x/first.js").is_some());
    // As if the loads so far had taken the render's 10 seconds.
    fetcher.started = std::time::Instant::now().checked_sub(crate::resources::MAX_LOAD_TIME);
    assert!(fetcher.started.is_some(), "the clock is older than the cap");
    let out = Inliner::new(&mut fetcher, &gate, true)
        .sheet("@import 'x/a.css';", None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(out, None);
    assert_eq!(
        fetcher.failures.kept[0].reason,
        ResourceFailureReason::OutOfTime
    );
}
