use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::resources::{ResourceKind, ResourceLoader, Source};

/// A page declared UTF-8.
const UTF8: Option<&Encoding> = Some(encoding_rs::UTF_8);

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
    let out = Inliner::new(&mut fetcher, &gate, true, UTF8)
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
    let utf8 = Some(encoding_rs::UTF_8);
    let latin1 = Encoding::for_label(b"iso-8859-1");
    for (url, expected) in [
        (
            "data:text/css,.a%7Bcolor:red%7D",
            Some((".a{color:red}", None)),
        ),
        ("DATA:Text/CSS,.a{}", Some((".a{}", None))),
        ("data:text/css;base64,LmF7fQ==", Some((".a{}", None))),
        ("data:text/css;BASE64,LmF7f Q", Some((".a{}", None))),
        ("data:text/css;charset=utf-8,.a{}", Some((".a{}", utf8))),
        (
            "data:text/css;charset=\"UTF-8\",%C3%A9{}",
            Some(("é{}", utf8)),
        ),
        (
            "data:text/css;charset=iso-8859-1,.a{}",
            Some((".a{}", latin1)),
        ),
        ("data:text/css,.a{}#frag", Some((".a{}", None))),
        // A BOM outranks the `charset` parameter.
        ("data:text/css,%EF%BB%BF.a{}", Some((".a{}", utf8))),
        (
            "data:text/css;charset=iso-8859-1,%EF%BB%BF%C3%A9{}",
            Some(("é{}", utf8)),
        ),
        (
            "data:text/css;charset=iso-8859-1,%C3%A9{}",
            Some(("é{}", latin1)),
        ),
        ("data:text/css;charset=bogus,.a{}", None),
        ("data:text/css,%E9{}", None),
        ("data:text/css,%FF%FE.a", None),
        ("data:,.a{}", None),
        ("data:text/plain,.a{}", None),
        ("data:;base64,LmF7fQ==", None),
        ("data:text/css;base64,L", None),
        ("data:text/css;base64,*", None),
        ("data:text/css", None),
        ("https://x.example/a.css", None),
    ] {
        let got = decode_data_url(url);
        assert_eq!(
            got.as_ref().map(|(t, e)| (t.as_str(), *e)),
            expected,
            "{url}"
        );
    }
    // Whether the text is what Chromium reads is the inliner's to say.
    for (url, ok) in [
        ("data:text/css;charset=iso-8859-1,.a{}", true),
        ("data:text/css;charset=iso-8859-1,%C3%A9{}", false),
        ("data:text/css;charset=iso-2022-jp,.a{}", false),
        ("data:text/css;charset=utf-16,.a{}", false),
        ("data:text/css,@charset \"iso-8859-1\"; %C3%A9{}", false),
        ("data:text/css,@charset \"iso-8859-1\"; .a{}", true),
        ("data:text/css,%C3%A9{}", true),
        ("data:text/css;charset=iso-8859-1,%EF%BB%BF%C3%A9{}", true),
    ] {
        let import = format!("@import url('{url}');");
        assert_eq!(run(&[], &import, None).0.is_some(), ok, "{url}");
    }
}

#[test]
fn data_imports_need_no_loader() {
    let stop = gate_flag();
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let mut fetcher = Fetcher::new(None, 1 << 20);
    let mut inliner = Inliner::new(&mut fetcher, &gate, false, UTF8);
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
    let mut inliner = Inliner::new(&mut fetcher, &gate, true, UTF8);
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
    let result = Inliner::new(&mut fetcher, &gate, true, UTF8)
        .sheet(&format!("@import 'x/a.css'; {css}"), None);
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
    let out = Inliner::new(&mut fetcher, &gate, true, UTF8)
        .sheet("@import 'x/a.css';", None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(out, None);
    assert_eq!(
        fetcher.failures.kept[0].reason,
        ResourceFailureReason::OutOfTime
    );
}

/// As [`run`], in a page that declares `doc`.
fn run_doc(
    files: &[(&str, &str)],
    css: &str,
    base: Option<&str>,
    doc: Option<&'static Encoding>,
) -> Option<String> {
    let map: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|(u, t)| ((*u).to_owned(), t.as_bytes().to_vec()))
        .collect();
    let loader = ResourceLoader::from_map(map);
    let stop = gate_flag();
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let mut fetcher = Fetcher::new(Some(Source::Shared(&loader)), 64 << 20);
    Inliner::new(&mut fetcher, &gate, true, doc)
        .sheet(css, base)
        .unwrap_or_else(|e| panic!("{e}"))
}

/// Review of #217, B1: at a sheet's top level a `}` is part of a rule's
/// prelude (CSS Syntax 3 §5.4.4), inside the block a condition becomes it
/// ends the block. Measured in Chromium 153 (Q-PKG-07, 22 pairs): only the
/// top-level `}` reads differently; `)`, `]` and a `}` in `(…)` or `[…]` read
/// alike.
#[test]
fn a_top_level_close_brace_in_an_imported_sheet_leaves_it_as_written() {
    for sheet in [
        "} .a{color:red}",
        "@media print } .a{color:red}",
        ".a{} } .b{}",
        ".a{x:1}}",
        "@supports (display:block) } .a{}",
    ] {
        for import in [
            "@import 's.css' print;",
            "@import 's.css' layer(L);",
            "@import 's.css' supports(display:block);",
            "@import 's.css';",
        ] {
            refused(&[("s.css", sheet)], import);
        }
    }
    for sheet in [
        ") .a{color:red}",
        "] .a{}",
        ".z{x:( } )} .a{}",
        ".z ( } ) .a{}",
        ".z[ } ] .a{}",
        ".z{x:f( } )} .a{}",
        "@media print ) {.a{}}",
        ".b{} ) .a{}",
        ".z{ ) } .a{}",
    ] {
        assert_eq!(
            inlined(&[("s.css", sheet)], "@import 's.css' print;"),
            format!("@media print{{{sheet}\n}}"),
            "{sheet}"
        );
    }
    // In the page's own `<style>` it stays at the top level.
    assert_eq!(
        inlined(&[("s.css", ".s{}")], "@import 's.css'; } .a{}"),
        ".s{}\n } .a{}"
    );
}

/// Review of #217, B2: `\/` is `/` in a string, a URL and a comment, so a
/// `\` there keeps a `</` from ending the `<style>`; anywhere else it would
/// change what the CSS means (`\</x` against `\<\/x`).
#[test]
fn a_less_than_slash_is_escaped_only_where_that_means_the_same() {
    let sheet = ".a::after{content:'</p>'} /* </style> */ .b{background:url(x</y.png)} .c::after{content:\"a\\</b\"} .d{background:url(\"q</r.png\")}";
    assert_eq!(
        inlined(&[("s.css", sheet)], "@import 's.css';"),
        ".a::after{content:'<\\/p>'} /* <\\/style> */ .b{background:url(x<\\/y.png)} .c::after{content:\"a\\<\\/b\"} .d{background:url(\"q<\\/r.png\")}\n"
    );
    // A rebased URL is written with no `</` in it.
    assert_eq!(
        inlined(
            &[("css/s.css", ".b{background:url(x</y.png)}")],
            "@import 'css/s.css';"
        ),
        ".b{background:url(\"css/x<\\/y.png\")}\n"
    );
    for sheet in [
        "p:not(\\</x){color:red}",
        "a</b{}",
        "@media print{a</b{}}",
        ".a{x:f(\\</)}",
    ] {
        refused(&[("s.css", sheet)], "@import 's.css';");
    }
    // The page's own `<style>`: its text is never changed, so one whose
    // meaning would is left as written, imports and all.
    let a = [("a.css", ".a{}")];
    refused(&a, "@import \"data:text/css,\";p:not(\\</x){color:#c00}");
    refused(&a, "@import 'a.css';p:not(\\</x){color:#c00}");
    assert_eq!(
        inlined(&a, "@import 'a.css'; .x::after{content:'</p>'}"),
        ".a{}\n .x::after{content:'</p>'}"
    );
    // Conditions are copied as written: one with a `</` stays as written.
    refused(&a, "@import 'a.css' supports(content:\"</x\");");
}

/// Review of #217, B3: a relative reference rebased stays relative to the
/// same place. Every form here, against every base, either resolves as the
/// URL parser resolves it against the sheet, or is refused.
/// The sheet URLs and references the rebase tests try.
const BASES: &[&str] = &[
    "t.css",
    "c/t.css",
    "c/d/t.css",
    "/c/t.css",
    "//h.example/c/t.css",
    "//h.example",
    "../t.css",
    "../../c/t.css",
    "c/t.css?v=1#f",
    "./t.css",
    "c/./t.css",
    "c//t.css",
    "c/%2e/t.css",
    "c/../t.css",
    "?q",
    "C:/t.css",
    "c:t.css",
];

const REFERENCES: &[&str] = &[
    "x.svg",
    ".//img/x.svg",
    ".///evil.example/x.svg",
    "q/..//img/x.svg",
    "./x:y.svg",
    "q/../x:y.svg",
    "a//b",
    "//h2.example/x",
    "/x",
    "?",
    "?q",
    "?a/../b",
    "x?y#z",
    "x#y",
    "../../../../x",
    "..",
    ".",
    "./",
    "x/..",
    "x/../..",
    "...",
    "a/./b/../c",
    "%2e%2e/x",
    ".%2E/x",
    "%2e/x",
    "%2E%2E",
    "C:/x",
    "./C:/x",
    "c|/x",
    "../C:/x",
    " x\n",
    "\tx/../y",
    "x\u{1}",
    "\u{1f}../x",
    "a\u{7f}b",
    "a b",
    "x:y.svg",
];

#[test]
fn rebasing_resolves_as_the_url_parser_does_or_refuses() {
    for (base, reference, expected) in [
        ("t.css", ".//img/x.svg", Some(".//img/x.svg")),
        (
            "t.css",
            ".///evil.example/x.svg",
            Some(".///evil.example/x.svg"),
        ),
        ("t.css", "q/..//img/x.svg", Some(".//img/x.svg")),
        ("t.css", "./x:y.svg", Some("./x:y.svg")),
        ("t.css", "q/../x:y.svg", Some("./x:y.svg")),
        ("c/t.css", ".//img/x.svg", Some("c//img/x.svg")),
        ("c/t.css", "../..//x.svg", Some("..//x.svg")),
    ] {
        assert_eq!(
            rebase(Some(base), reference, false).as_deref(),
            expected,
            "{base} {reference}"
        );
    }
    let bases = BASES.to_vec();
    let references = REFERENCES.to_vec();
    let mut kept = 0;
    for base in bases.iter().copied() {
        for reference in references.iter().copied() {
            let Some(got) = rebase(Some(base), reference, false) else {
                continue;
            };
            kept += 1;
            for page in [
                "https://p.example/",
                "https://p.example/a/",
                "https://p.example/a/b/c/d/e/f/g/h/i/j/p.html?x#y",
                "file:///",
                "file:///a/b/c/d/e/f/g/p.html",
                "http://p.example:8080/a/b/",
            ] {
                let page = url::Url::parse(page).unwrap_or_else(|e| panic!("{e}"));
                let expected = page.join(base).and_then(|s| s.join(reference));
                assert_eq!(
                    page.join(&got).ok(),
                    expected.ok(),
                    "{base:?} {reference:?} as {got:?} on {page}"
                );
            }
        }
    }
    // Most forms are rebased, not refused.
    assert!(kept > bases.len() * references.len() * 3 / 4, "{kept}");
}

/// Review of #217, B4: a sheet with nothing better is decoded as the sheet
/// that imports it (CSS Syntax 3 §3.2, the environment encoding), down to
/// the page's own. Non-ASCII text is written in only where all of that is
/// UTF-8 in a page declared UTF-8.
#[test]
fn an_imported_sheet_inherits_its_importers_encoding() {
    let latin = Encoding::for_label(b"windows-1252");
    let w = "@charset \"windows-1252\";\n@import 'u.css';";
    refused(
        &[("w.css", w), ("u.css", ".a::after{content:' éè'}")],
        "@import 'w.css';",
    );
    assert_eq!(
        inlined(&[("w.css", w), ("u.css", ".a{}")], "@import 'w.css';"),
        "\n.a{}\n\n"
    );
    refused(
        &[
            ("w.css", "@charset \"shift_jis\";@import 'u.css';"),
            ("u.css", ".a::after{content:'日本'}"),
        ],
        "@import 'w.css';",
    );
    // A UTF-8 sheet under a windows-1252 one says so itself.
    assert!(
        run_doc(
            &[("w.css", w), ("u.css", "@charset \"utf-8\";.é{}")],
            "@import 'w.css';",
            None,
            UTF8
        )
        .is_some()
    );
    // The page's: non-ASCII only in a page declared UTF-8.
    for doc in [None, latin] {
        assert_eq!(
            run_doc(&[("u.css", ".é{}")], "@import 'u.css';", None, doc),
            None
        );
        assert_eq!(
            run_doc(
                &[("u.css", "@charset \"utf-8\";.é{}")],
                "@import 'u.css';",
                None,
                doc
            ),
            None
        );
        assert!(run_doc(&[("u.css", ".a{}")], "@import 'u.css';", None, doc).is_some());
    }
    // A link that declares an encoding passes it on.
    assert_eq!(
        run_doc(
            &[("u.css", ".é{}")],
            "@charset \"iso-8859-1\";@import 'u.css';",
            Some("l.css"),
            UTF8
        ),
        None
    );
    // An encoding that doesn't read ASCII as ASCII reads nothing alike.
    assert_eq!(
        run_doc(
            &[("u.css", ".a{}")],
            "@import 'u.css';",
            None,
            Encoding::for_label(b"iso-2022-jp")
        ),
        None
    );
    // A data: link: its charset, then `@charset`, then the page's.
    let stop = gate_flag();
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let mut fetcher = Fetcher::new(None, 1 << 20);
    for (doc, href, ok) in [
        (UTF8, "data:text/css,.%C3%A9{}", true),
        (None, "data:text/css,.%C3%A9{}", false),
        (latin, "data:text/css,.%C3%A9{}", false),
        (UTF8, "data:text/css;charset=windows-1252,.%C3%A9{}", false),
        (
            UTF8,
            "data:text/css,@charset \"windows-1252\";.%C3%A9{}",
            false,
        ),
        (UTF8, "data:text/css;charset=windows-1252,.a{}", true),
    ] {
        let out = Inliner::new(&mut fetcher, &gate, false, doc)
            .data_link(href)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(out.is_some(), ok, "{href} {doc:?}");
    }
}

/// Review of #217, B6: every byte this writes into a page counts against
/// [`MAX_INLINED_BYTES`], `data:` links' too: up to it exactly, and no more.
#[test]
fn written_bytes_stop_at_exactly_the_cap() {
    let mib = 1 << 20;
    let loader = ResourceLoader::new(["x/"], move |url: &str| {
        Ok(vec![b' '; if url == "x/one.css" { 1 } else { mib }])
    });
    let eight = "@import 'x/a.css';".repeat(MAX_INLINED_BYTES / mib);
    assert!(run_with(&loader, &eight, None, 1 << 30).0.is_some());
    let over = format!("{eight}@import 'x/one.css';");
    assert_eq!(run_with(&loader, &over, None, 1 << 30).0, None);

    // `data:` links and imports share the cap.
    let stop = gate_flag();
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let mut fetcher = Fetcher::new(None, 1 << 30);
    let mut inliner = Inliner::new(&mut fetcher, &gate, false, UTF8);
    let half = format!("data:text/css,{}", "a".repeat(MAX_INLINED_BYTES / 2));
    let link = |i: &mut Inliner<'_, '_>, href: &str| {
        i.data_link(href)
            .unwrap_or_else(|e| panic!("{e}"))
            .is_some()
    };
    assert!(link(&mut inliner, &half));
    assert!(link(&mut inliner, &half));
    assert!(!link(&mut inliner, "data:text/css,a"));
    let out = inliner
        .sheet("@import url('data:text/css,a');", None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(out, None);
    // An empty one still fits.
    assert!(link(&mut inliner, "data:text/css,"));
}

/// A loader that takes `each` per call and counts its calls.
fn slow_loader(calls: Arc<AtomicUsize>, each: Duration) -> ResourceLoader {
    ResourceLoader::new(["x/"], move |_: &str| {
        calls.fetch_add(1, Ordering::Relaxed);
        std::thread::sleep(each);
        Ok(b".a{}".to_vec())
    })
}

/// Review of #217, B7: each import's load (and each `data:` decode) waits
/// for the gate, so a slow loader stops at the page's deadline: at most
/// the loads that start before it, plus none after.
#[test]
fn import_loads_stop_at_the_deadline() {
    let each = Duration::from_millis(30);
    let limit = Duration::from_secs(1);
    let calls = Arc::new(AtomicUsize::new(0));
    let loader = slow_loader(Arc::clone(&calls), each);
    let stop = gate_flag();
    let started = std::time::Instant::now();
    let gate = Gate::new(&stop, limit);
    let mut fetcher = Fetcher::new(Some(Source::Shared(&loader)), 64 << 20);
    let css: String = (0..200).map(|i| format!("@import 'x/{i}.css';")).collect();
    let result = Inliner::new(&mut fetcher, &gate, true, UTF8).sheet(&css, None);
    let took = started.elapsed();
    assert!(matches!(result, Err(Error::PageTimeLimit)), "{result:?}");
    // Each load takes at least `each`, and none starts past the deadline.
    let most = (limit.as_millis() / each.as_millis()) as usize + 1;
    let n = calls.load(Ordering::Relaxed);
    assert!(n <= most, "{n} loads");
    assert!(took < limit + each + Duration::from_millis(500), "{took:?}");

    // `data:` imports too: no decode starts past the deadline.
    let gone = Gate::new(&stop, Duration::ZERO);
    let mut fetcher = Fetcher::new(None, 64 << 20);
    let result =
        Inliner::new(&mut fetcher, &gone, false, UTF8).sheet("@import 'data:text/css,.a{}';", None);
    assert!(matches!(result, Err(Error::PageTimeLimit)), "{result:?}");
    let result = Inliner::new(&mut fetcher, &gone, false, UTF8).data_link("data:text/css,.a{}");
    assert!(matches!(result, Err(Error::PageTimeLimit)), "{result:?}");
}

#[test]
fn a_cancel_stops_import_loads_at_the_next_one() {
    let calls = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let (counted, raise) = (Arc::clone(&calls), Arc::clone(&stop));
    let loader = ResourceLoader::new(["x/"], move |_: &str| {
        if counted.fetch_add(1, Ordering::Relaxed) + 1 == 5 {
            raise.store(true, Ordering::Release);
        }
        Ok(b".a{}".to_vec())
    });
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let mut fetcher = Fetcher::new(Some(Source::Shared(&loader)), 64 << 20);
    let css: String = (0..200).map(|i| format!("@import 'x/{i}.css';")).collect();
    let result = Inliner::new(&mut fetcher, &gate, true, UTF8).sheet(&css, None);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!(calls.load(Ordering::Relaxed), 5);
}

/// A sheet of URLs that need the checked path looks at the gate between
/// them, not only every 4,096 tokens: 200 stop at a past deadline.
#[test]
fn rebasing_many_urls_looks_at_the_gate() {
    let stop = gate_flag();
    let gone = Gate::new(&stop, Duration::ZERO);
    let loader = ResourceLoader::from_map(Vec::<(String, Vec<u8>)>::new());
    let mut fetcher = Fetcher::new(Some(Source::Shared(&loader)), 64 << 20);
    let css: String = (0..200)
        .map(|i| format!(".a{i}{{background:url(./i{i}.png)}}"))
        .collect();
    let result = Inliner::new(&mut fetcher, &gone, true, UTF8).rebased(&css, "css/a.css");
    assert!(matches!(result, Err(Error::PageTimeLimit)), "{result:?}");
}

/// Review of #217, the cost of rebasing: the plain path gives exactly what
/// the checked path gives wherever it applies, over the forms the checked
/// path was proven on and plain ones.
#[test]
fn the_plain_path_rebases_as_the_checked_path_does() {
    let plain_bases = [
        "t.css",
        "css/t.css",
        "a/b/c/t.css",
        "/t.css",
        "/c/t.css",
        "../t.css",
        "../../lib/katex-0.19.1/katex.min.css",
        "c-1/t_2.css",
        "c@x/t;v=1.css",
        "a.b/t.css",
    ];
    let plain_references = [
        "x.png",
        "img/x.png",
        "fonts/KaTeX_Main-Regular.woff2",
        "a.b.c",
        "...x",
        "x...",
        "a/b/c/d.svg",
        "x;y=1",
        "x@2x.png",
        "x(1).png",
        "~x",
    ];
    let mut applied = 0;
    for base in BASES.iter().chain(&plain_bases) {
        for reference in REFERENCES.iter().chain(&plain_references) {
            if let Some(plain) = rebase_plain(base, reference) {
                applied += 1;
                assert_eq!(
                    Some(plain),
                    rebase_checked(Some(base), reference, false),
                    "{base:?} {reference:?}"
                );
                assert_eq!(
                    rebase_plain(base, reference),
                    rebase(Some(base), reference, false)
                );
            }
        }
    }
    for base in plain_bases {
        for reference in plain_references {
            assert!(
                rebase_plain(base, reference).is_some(),
                "{base} {reference}"
            );
        }
    }
    assert!(
        applied >= plain_bases.len() * plain_references.len(),
        "{applied}"
    );
    // What the plain path leaves to the checked one.
    for (base, reference) in [
        ("t.css", "./x.png"),
        ("t.css", "../x.png"),
        ("t.css", "a//x.png"),
        ("t.css", "x:y.png"),
        ("t.css", "x?y"),
        ("t.css", "x#y"),
        ("t.css", "%2e%2e/x"),
        ("t.css", " x"),
        ("t.css", "a b"),
        ("t.css", "x\\y"),
        ("t.css", "/x"),
        ("t.css", "//h/x"),
        ("t.css", "..."),
        ("c/./t.css", "x"),
        ("c/../t.css", "x"),
        ("//h/t.css", "x"),
        ("https://h/t.css", "x"),
        ("c/.../t.css", "x"),
        ("C:/t.css", "x"),
        ("c//t.css", "x"),
        ("c/t.css?v", "x"),
        ("/../t.css", "x"),
    ] {
        assert_eq!(
            rebase_plain(base, reference),
            None,
            "{base:?} {reference:?}"
        );
    }
}

/// The plain path costs no URL parse; the checked path is counted and
/// capped, and past the cap a sheet's URLs are left to the caller.
#[test]
fn checked_rebases_are_counted_and_capped() {
    let stop = gate_flag();
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let loader = ResourceLoader::from_map(Vec::<(String, Vec<u8>)>::new());
    let mut fetcher = Fetcher::new(Some(Source::Shared(&loader)), 64 << 20);
    let mut inliner = Inliner::new(&mut fetcher, &gate, true, None).cap_checked(100);
    let plain: String = (0..10_000)
        .map(|i| format!(".a{i}{{background:url(img/i{i}.png)}}"))
        .collect();
    let out = inliner
        .rebased(&plain, "css/u.css")
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("rebased"));
    assert!(out.contains("url(\"css/img/i9999.png\")"));
    assert_eq!(inliner.checked(), 0);
    assert!(!inliner.too_many());
    let dotted: String = (0..300)
        .map(|i| format!(".a{i}{{background:url(./i{i}.png)}}"))
        .collect();
    let out = inliner
        .rebased(&dotted, "css/u.css")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(out, None);
    assert!(inliner.too_many());
    assert_eq!(inliner.checked(), 100);
    // The same for imports' URLs.
    let mut inliner = Inliner::new(&mut fetcher, &gate, true, None).cap_checked(2);
    let out = inliner
        .rebased(
            "@import './a.css'; @import './b.css'; @import './c.css';",
            "css/u.css",
        )
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        (out, inliner.too_many(), inliner.checked()),
        (None, true, 2)
    );
}

/// A page under a Windows drive letter (`file:///C:/…`) reads a segment like
/// `C:` or `c|` as a drive: a join that holds on every other page address
/// may not hold there, and is refused (review of #226, from its fuzzing
/// against the `url` crate: the key `/C:/a:b/C:` gives `file:///C:/a:b/C:`,
/// the sheet's own resolution `file:///C:/C:/a:b/C:`).
#[test]
fn a_join_is_checked_on_a_drive_letter_page_too() {
    let page = url::Url::parse("file:///C:/p.html").unwrap_or_else(|e| panic!("{e}"));
    for (base, reference) in [
        ("/x#y/a:b/x.css", "../../C:/a:b/C:"),
        ("a/b.css", "../c|/x.png"),
        ("C:/s.css", "../../x.png"),
    ] {
        let expected = page.join(base).and_then(|b| b.join(reference));
        if let Some(rebased) = rebase(Some(base), reference, false) {
            assert_eq!(
                page.join(&rebased).ok(),
                expected.ok(),
                "{base} {reference}"
            );
        }
    }
    assert_eq!(
        rebase(Some("/x#y/a:b/x.css"), "../../C:/a:b/C:", false),
        None
    );
}
