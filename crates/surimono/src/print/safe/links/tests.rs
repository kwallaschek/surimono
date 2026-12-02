//! The guard over written-in links. Each "tells" case is a form Chromium 153
//! prints differently once a `<link>` is a `<style>` (measured in the review
//! of #217 and for Q-PKG-12 with `review-217-tools/attack.mjs`: the eight
//! repro pages in `tests/data/link/`, and the probe pages listed in the PR),
//! or one the guard can't tell from such a form; each "alike" case is one
//! measured to print alike.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::*;
use crate::print::tree::TreeLimits;

const LIMITS: TreeLimits = TreeLimits {
    max_nodes: 100_000,
    max_depth: 512,
    max_attributes: 64,
};

/// The guard's answer for `html`, where the `<style>`s with an `href` are
/// links written in, and `known` is what the sheet of a link that stays
/// holds, if anything.
fn verdict(html: &str, keep_scripts: bool, known: Option<&str>) -> Option<Why> {
    let stop = AtomicBool::new(false);
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let tree = Tree::parse(html, LIMITS, &gate).unwrap_or_else(|e| panic!("{e}"));
    let written: Vec<usize> = tree
        .elements_named("style")
        .into_iter()
        .filter(|&id| tree.element(id).is_some_and(|e| e.attr("href").is_some()))
        .collect();
    assert!(!written.is_empty(), "{html}");
    let known = |_: usize, url: &str| known.map(|css| (Arc::from(url), false, Arc::from(css)));
    not_neutral(&tree, &written, keep_scripts, &known, &gate).unwrap_or_else(|e| panic!("{e}"))
}

/// A page whose own `<style>` holds `css`, then a link written in holding
/// `sheet`, with the link's `attrs`.
fn page(css: &str, attrs: &str, sheet: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=utf-8><title>t</title><style>{css}</style>\
         <style rel=stylesheet href=l.css {attrs}>{sheet}</style></head><body><p class=a>a</p></body></html>"
    )
}

fn alike(css: &str) {
    assert_eq!(
        verdict(&page(css, "", "p{color:red}"), false, None),
        None,
        "{css}"
    );
}

fn tells(css: &str) {
    assert!(
        verdict(&page(css, "", "p{color:red}"), false, None).is_some(),
        "{css}"
    );
    // As well from the sheet written in.
    assert!(verdict(&page("", "", css), false, None).is_some(), "{css}");
}

#[test]
fn css_that_cant_see_the_element_is_alike() {
    for css in [
        "p{color:red}",
        "head > p{color:red}",
        "*{box-sizing:border-box}",
        "*,::before,::after{box-sizing:border-box}",
        ":root{--x:1}",
        "html{display:block}",
        ".x:empty{color:red}",
        "#x:empty{color:red}",
        "[type=button]:empty{color:red}",
        "p:first-of-type{color:red}",
        "li:nth-child(2n+1){color:red}",
        "head > *:first-child{color:red}",
        "a:not(.b){color:red}",
        ".d-flex{display:flex}",
        "[hidden]{display:none}",
        "head, script{display:none}",
        "@media print{p{display:block}}",
        "@supports selector(link){p{color:red}}",
        "@layer a, b; @layer a{p{color:red}}",
        "@keyframes k{from{opacity:0}50%{opacity:1}}",
        "@page :first{margin:0}",
        "@font-face{font-family:x;src:url(x.woff)}",
        ".a{color:red; &:hover{color:blue} .b{display:block}}",
        "p::before{display:block;content:'x'}",
        "*::after{display:block}",
        "a:link{color:red}",
        // Review of #221, B3: what Bootstrap, Tailwind, Pico, sanitize.css,
        // water.css and github-markdown-css hold (each library measured in
        // Chromium 153 written in: alike), and the states measured in
        // `q-pkg-12-pseudo` to match neither a link nor a style.
        "button:not(:disabled),[type=button]:not(:disabled){cursor:pointer}",
        "label:not(:last-of-type),button:not(:first-of-type){margin:0}",
        ":disabled{opacity:.5}",
        ":-moz-focusring{outline:auto}",
        ":-moz-ui-invalid{box-shadow:none}",
        "::-moz-placeholder,:-ms-input-placeholder{color:gray}",
        "a, :-moz-any(b) {display:block}",
        "nav li :where(a,[role=link]){display:inline-block}",
        ":is(a,button)[rel=prev]{display:block}",
        ":where(details > summary:first-of-type){display:list-item}",
        ":where([aria-hidden=\"false\" i][hidden]){display:initial}",
        ".markdown-body body:has(:modal){padding:0}",
        "body:has(:modal){overflow:hidden}",
        "[aria-busy=true]:not(input,select,textarea,html,form):not(:empty)::before{content:''}",
        ":checked,:indeterminate,:default,:valid,:invalid,:in-range,:out-of-range{color:red}",
        ":required,:optional,:placeholder-shown,:autofill,:user-valid,:user-invalid{color:red}",
        ":open,:popover-open,:fullscreen,:playing,:paused,:read-only,:read-write{color:red}",
        ":any-link,:link,:visited{color:red}",
        "p:not(:empty){color:red}",
        // Every argument names another element: so does the compound.
        ":is(p, div){display:block}",
    ] {
        alike(css);
    }
}

#[test]
fn css_that_may_tell_a_link_from_a_style_is_seen() {
    for css in [
        // Review of #217 (repro `link-shift`, `link-shows-style`).
        "style:nth-of-type(2){display:block}",
        "head,style{display:block}",
        "@media print{head,style{display:block}}",
        "link + p{color:red}",
        "LINK ~ p{color:red}",
        ":not(style){color:red}",
        ":is(link){color:red}",
        "p:has(~ style){color:red}",
        ":nth-child(1 of style){color:red}",
        "head > :first-of-type{color:red}",
        ":nth-last-of-type(1){color:red}",
        ":empty{color:red}",
        ":not(:empty){color:red}",
        ":where(:empty){color:red}",
        ":is(:-moz-focusring, :empty){color:red}",
        ":not(:is(link)){color:red}",
        ":is(p, style){display:block}",
        "head > :where(*){display:block}",
        ":blank{color:red}",
        "head > *{display:block}",
        "*{all:unset}",
        "@media print{*{display:block}}",
        ":not(p){display:inline}",
        "*{display:var(--d)}",
        "@keyframes k{to{display:block}}",
        "@scope (style){p{color:red}}",
        "svg|style{color:red}",
        "p{} %{}",
        ".a{ & {display:block} }",
    ] {
        tells(css);
    }
}

#[test]
fn a_selector_sees_the_attributes_the_style_kept() {
    // `.d-flex` can't match a link without the class: alike. With it, the
    // style it became shows.
    let html = page(".d-flex{display:flex}", "class=d-flex", "p{}");
    assert!(verdict(&html, false, None).is_some());
    assert_eq!(
        verdict(&page(".d-flex:empty{}", "", "p{}"), false, None),
        None
    );
    assert!(
        verdict(
            &page(".d-flex:empty{}", "class='x D-FLEX'", "p{}"),
            false,
            None
        )
        .is_some()
    );
    assert!(verdict(&page("[data-x]:empty{}", "data-x", "p{}"), false, None).is_some());
    assert!(verdict(&page("#s:empty{}", "id=s", "p{}"), false, None).is_some());
    // A `*-of-type` count moves for every link and style beside one written
    // in: what any of them has counts, not only the one written in.
    assert_eq!(
        verdict(&page(".x:last-of-type{}", "", "p{}"), false, None),
        None
    );
    assert!(verdict(&page(".x:last-of-type{}", "class=x", "p{}"), false, None).is_some());
    let beside = page(".x:last-of-type{}", "", "p{}")
        .replace("</head>", "<link rel=stylesheet href=o.css class=x></head>");
    assert!(verdict(&beside, false, Some("p{}")).is_some());
    // A value doesn't count: more matches, never fewer.
    assert!(
        verdict(
            &page("[media=x]:empty{}", "media=print", "p{}"),
            false,
            None
        )
        .is_some()
    );
}

#[test]
fn what_runs_or_cant_be_read_keeps_the_links() {
    let html = |extra: &str| page("p{}", "", "p{}").replace("<body>", &format!("<body>{extra}"));
    assert_eq!(
        verdict(&html("<script>x()</script>"), false, None),
        None,
        "removed"
    );
    assert!(
        verdict(&html("<script>x()</script>"), true, None).is_some(),
        "kept"
    );
    assert_eq!(
        verdict(
            &html("<script type=application/vnd.surimono+json>{}</script>"),
            true,
            None
        ),
        None,
        "an island isn't run"
    );
    // A handler only input fires doesn't run when Chromium prints.
    assert_eq!(
        verdict(&html("<p onclick=x() OnMouseOver=y()>"), false, None),
        None
    );
    assert!(verdict(&html("<p onclick='javascript:x()'>"), false, None).is_some());
    assert!(verdict(&html("<body onload=x()>"), false, None).is_some());
    assert!(verdict(&html("<img src=x onerror=x()>"), false, None).is_some());
    assert!(verdict(&html("<p onanimationend=x()>"), false, None).is_some());
    assert!(verdict(&html("<a href='javascript:x()'>"), false, None).is_some());
    assert!(verdict(&html("<iframe src=f.html></iframe>"), false, None).is_some());
    assert!(
        verdict(
            &html("<div><template shadowrootmode=open><p></template></div>"),
            false,
            None
        )
        .is_some()
    );
    assert!(
        verdict(
            &html("<meta http-equiv=Content-Security-Policy content=\"style-src 'self'\">"),
            false,
            None
        )
        .is_some()
    );
    // Nothing in a template runs or applies.
    assert_eq!(
        verdict(
            &html(
                "<template><script>x()</script><style>head,style{display:block}</style></template>"
            ),
            false,
            None
        ),
        None
    );
    // A link that stays: its sheet is read, or the page can't be shown alike.
    let link = html("<link rel=stylesheet href=other.css>");
    assert!(verdict(&link, false, None).is_some());
    assert_eq!(verdict(&link, false, Some("p{color:red}")), None);
    assert!(verdict(&link, false, Some("link + p{color:red}")).is_some());
    // One Chrome never applies doesn't count.
    assert_eq!(
        verdict(
            &html("<link rel=stylesheet href=other.css disabled>"),
            false,
            None
        ),
        None
    );
    assert_eq!(
        verdict(&html("<link rel=icon href=i.png>"), false, None),
        None
    );
}

/// Hostile CSS: the walk stops at its bounds with an answer, in time.
#[test]
fn the_walk_is_bounded() {
    let deep = format!("{}p{}{{}}", ":is(".repeat(200), ")".repeat(200));
    assert!(verdict(&page(&deep, "", "p{}"), false, None).is_some());
    let deep = format!("{}{}", "@media all{".repeat(200), "}".repeat(200));
    assert!(verdict(&page(&deep, "", "p{}"), false, None).is_some());

    // The step budget: a walk that starts near it stops with Budget.
    let stop = AtomicBool::new(false);
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let html = page(&"p{color:red}".repeat(10_000), "", "p{}");
    let tree = Tree::parse(&html, LIMITS, &gate).unwrap_or_else(|e| panic!("{e}"));
    let written = vec![tree.elements_named("style")[1]];
    let mut work = Work {
        steps: crate::print::safe::MAX_STEPS - 1_000,
        gate: &gate,
    };
    let none = |_: usize, _: &str| None;
    assert!(matches!(
        walk(&tree, &written, false, &none, &mut work),
        Err(Stop::Budget)
    ));
    // A large sheet of the simplest kind costs a few steps per rule.
    let mut work = Work {
        steps: 0,
        gate: &gate,
    };
    assert!(matches!(
        walk(&tree, &written, false, &none, &mut work),
        Ok(None)
    ));
    assert!(work.steps < 10_000 * 16, "{}", work.steps);

    // A cancel ends it with the gate's error.
    let stopped = AtomicBool::new(true);
    let gate = Gate::new(&stopped, Duration::from_secs(600));
    assert!(matches!(
        not_neutral(&tree, &written, false, &none, &gate),
        Err(Error::Cancelled)
    ));
}

/// Any text is a typed answer: no panic, whatever the tokens (a `{` where a
/// name should be, blocks left open, brackets in brackets).
#[test]
fn hostile_css_gets_an_answer() {
    const PIECES: &[&str] = &[
        "p",
        "style",
        "link",
        ":",
        "::",
        ".",
        "#x",
        "[",
        "]",
        "(",
        ")",
        "{",
        "}",
        ";",
        ",",
        " ",
        ">",
        "+",
        "~",
        "|",
        "*",
        "&",
        "@media",
        "@scope",
        "@keyframes",
        "@page",
        ":is(",
        ":nth-child(",
        " of ",
        ":empty",
        "display:block",
        "all:x",
        "\\",
        "\"",
        "'",
        "/*",
        "*/",
        "<!--",
        "-->",
        "%",
        "!important",
        "url(",
        "--x:",
        "@import",
        "\n",
    ];
    for css in [
        "p:{",
        "p::{}",
        ".{}",
        "[{]",
        ":is({)",
        "@scope ({){}",
        ":nth-child(of {)",
        "p:",
        "::",
        "@media{",
        "a{b{c{",
        "[a|",
        "[*|",
        "[|",
    ] {
        let _ = verdict(&page(css, "", "p{}"), false, None);
        let _ = verdict(&page("", "", css), false, None);
    }
    let mut seed: u64 = 0x5eed;
    for _ in 0..2_000 {
        let mut css = String::new();
        for _ in 0..24 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            css.push_str(PIECES[(seed >> 33) as usize % PIECES.len()]);
        }
        let _ = verdict(&page(&css, "", "p{}"), false, None);
    }
}

/// The answer for `html` where `known` maps URLs as the page writes them
/// (a link's `href`, an import resolved against the page) to their sheets.
fn with_sheets(html: &str, known: &[(&str, &str)]) -> Option<Why> {
    let stop = AtomicBool::new(false);
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let tree = Tree::parse(html, LIMITS, &gate).unwrap_or_else(|e| panic!("{e}"));
    let written: Vec<usize> = tree
        .elements_named("style")
        .into_iter()
        .filter(|&id| tree.element(id).is_some_and(|e| e.attr("href").is_some()))
        .collect();
    let known = |_: usize, url: &str| {
        known
            .iter()
            .find(|(u, _)| *u == url)
            .map(|(_, css)| (Arc::from(url), false, Arc::from(*css)))
    };
    not_neutral(&tree, &written, false, &known, &gate).unwrap_or_else(|e| panic!("{e}"))
}

/// Review of #221, B1: the sheets `@import`s load are read wherever they
/// are met (a page's `<style>`, a sheet written in, a link that stays, an
/// imported sheet), resolved as the second pass asks the loader for them;
/// one surimono doesn't have keeps the links (the six `imp-*` pages print
/// differently with the link written in, measured in Chromium 153).
#[test]
fn imported_sheets_are_read() {
    let shows = "head,style{display:block;font-size:12px}";
    let html = page("@import \"b.css\";", "", ".x{color:red}");
    // The report names the import as written (review of #221).
    assert_eq!(
        with_sheets(&html, &[]).as_deref(),
        Some(format!("{UNREAD_IMPORT}: \"b.css\"").as_str())
    );
    assert!(with_sheets(&html, &[("b.css", shows)]).is_some());
    assert_eq!(with_sheets(&html, &[("b.css", ".b{color:red}")]), None);
    // From the sheet written in, whose URLs are already the page's.
    let html = page("", "", "@import \"css/b.css\";.x{}");
    assert!(with_sheets(&html, &[("css/b.css", shows)]).is_some());
    assert_eq!(with_sheets(&html, &[("css/b.css", "p{}")]), None);
    // From a link that stays: resolved against its `href`, and one import
    // deeper from there.
    let html =
        page("", "", ".x{}").replace("</head>", "<link rel=stylesheet href=css/c.css></head>");
    let chain = [
        ("css/c.css", "@import url(d/e.css);"),
        ("css/d/e.css", "@import '../f.css';"),
        ("css/f.css", shows),
    ];
    assert!(with_sheets(&html, &chain).is_some());
    assert!(with_sheets(&html, &chain[..2]).is_some_and(|w| w.starts_with(UNREAD_IMPORT)));
    // A cycle is read once; a chain past 8 imports isn't followed.
    let cycle = [("css/c.css", "@import 'c.css'; p{}")];
    assert_eq!(with_sheets(&html, &cycle), None);
    let deep: Vec<(String, String)> = (0..12)
        .map(|i| {
            (
                format!("css/s{i}.css"),
                format!("@import 's{}.css';", i + 1),
            )
        })
        .collect();
    let mut deep: Vec<(&str, &str)> = deep.iter().map(|(u, c)| (u.as_str(), c.as_str())).collect();
    deep.push(("css/c.css", "@import 's0.css';"));
    deep.push(("css/s12.css", "p{}"));
    assert!(with_sheets(&html, &deep).is_some_and(|w| w.starts_with(UNREAD_IMPORT)));
    // A `data:` import is the caller's `known` too; a URL that can't be
    // resolved alike isn't read.
    let html = page("@import 'http://[';", "", "p{}");
    assert!(with_sheets(&html, &[]).is_some_and(|w| w.starts_with(UNREAD_IMPORT)));
}

/// Review of #221: only a policy that rules on inline style sheets keeps
/// the links (measured in Chromium 153, `q-pkg-12-csp`: `img-src`,
/// `font-src`, `script-src` and `style-src-attr` print alike written in;
/// `style-src 'self'` and `default-src 'self'` don't).
#[test]
fn only_a_style_policy_keeps_the_links() {
    let html = |content: &str| {
        page("p{}", "", "p{}").replace(
            "<title>",
            &format!("<meta http-equiv=Content-Security-Policy content=\"{content}\"><title>"),
        )
    };
    for harmless in [
        "img-src 'self'",
        "font-src 'none'",
        "script-src 'none'; img-src *",
        "style-src-attr 'none'",
    ] {
        assert_eq!(with_sheets(&html(harmless), &[]), None, "{harmless}");
    }
    for ruling in [
        "style-src 'self'",
        "img-src *; default-src 'self'",
        "STYLE-SRC-ELEM 'none'",
    ] {
        assert!(with_sheets(&html(ruling), &[]).is_some(), "{ruling}");
    }
}

/// Review of #221, B2: the attributes of the links written in are read in
/// linear time, counted and under the gate. 200,000 classes on one link
/// took 40 s (quadratic) and couldn't be cancelled.
#[test]
fn many_attribute_values_cost_little_and_can_be_cancelled() {
    let classes: String = (0..200_000).map(|i| format!("c{i} ")).collect();
    let html = page(".c199999:empty{}", &format!("class=\"{classes}\""), "p{}");
    let started = std::time::Instant::now();
    assert!(with_sheets(&html, &[]).is_some(), "the last class is seen");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    let stop = AtomicBool::new(true);
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let parsing = AtomicBool::new(false);
    let quick = Gate::new(&parsing, Duration::from_secs(600));
    let tree = Tree::parse(&html, LIMITS, &quick).unwrap_or_else(|e| panic!("{e}"));
    let written = vec![tree.elements_named("style")[1]];
    let none = |_: usize, _: &str| None;
    let started = std::time::Instant::now();
    assert!(matches!(
        not_neutral(&tree, &written, false, &none, &gate),
        Err(Error::Cancelled)
    ));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    // Past the deadline the answer is "keep the links", never an error.
    let running = AtomicBool::new(false);
    let late = Gate::new(&running, Duration::ZERO);
    assert!(matches!(
        not_neutral(&tree, &written, false, &none, &late),
        Ok(Some(_))
    ));
}

/// Review of #221, B2 (second round): what a page's `<link>`s and
/// `<style>`s carry costs the guard steps bounded by the elements and
/// [`MAX_NAMES`], not by the values. A link with 1,000,000 classes and
/// 1,000 links with 2,000 classes each failed with a time-limit error at
/// 23816871 (2.4 s and 3.8 s of a 2 s limit, release), and counted a step
/// per class. Counted in steps, not time, so a slow build can't flake it.
#[test]
fn the_names_on_links_cost_steps_bounded_by_the_cap() {
    let stop = AtomicBool::new(false);
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let none = |_: usize, _: &str| None;
    let classes = |n: usize| -> String { (0..n).map(|i| format!("c{i} ")).collect() };
    let one = page(
        ".c999999:empty{}",
        &format!("class=\"{}\"", classes(1_000_000)),
        "p{}",
    );
    let many = {
        let links: String = (0..1_000)
            .map(|i| {
                format!(
                    "<style rel=stylesheet href=l{i}.css class=\"{}\">p{{}}</style>",
                    classes(2_000)
                )
            })
            .collect();
        page("p{}", "", "p{}").replace("</head>", &format!("{links}</head>"))
    };
    let limits = TreeLimits {
        max_nodes: 100_000,
        max_depth: 512,
        max_attributes: 64,
    };
    for (html, bound) in [(&one, 2_000u64), (&many, 20_000)] {
        let tree = Tree::parse(html, limits, &gate).unwrap_or_else(|e| panic!("{e}"));
        let written: Vec<usize> = tree
            .elements_named("style")
            .into_iter()
            .filter(|&id| tree.element(id).is_some_and(|e| e.attr("href").is_some()))
            .collect();
        let mut work = Work {
            steps: 0,
            gate: &gate,
        };
        let union = Union::of(&tree, &written, &mut work).unwrap_or_else(|_| panic!("stopped"));
        assert!(work.steps < bound, "{} steps", work.steps);
        assert!(union.classes.full, "past the cap: every class may match");
        // So a compound naming a class may match, and the guard keeps the
        // links where a selector could tell; it answers well within its own
        // budget.
        let mut work = Work {
            steps: 0,
            gate: &gate,
        };
        let why = walk(&tree, &written, false, &none, &mut work);
        if std::ptr::eq(html, &one) {
            assert!(matches!(why, Ok(Some(_))), "kept: `.c…:empty` may tell");
        } else {
            assert!(matches!(why, Ok(None)), "nothing in `p{{}}` can tell");
        }
        assert!(work.steps < GUARD_STEPS / 4, "{} steps", work.steps);
    }
}
