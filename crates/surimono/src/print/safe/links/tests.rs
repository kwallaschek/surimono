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
fn verdict(html: &str, keep_scripts: bool, known: Option<&str>) -> Option<&'static str> {
    let stop = AtomicBool::new(false);
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let tree = Tree::parse(html, LIMITS, &gate).unwrap_or_else(|e| panic!("{e}"));
    let written: Vec<usize> = tree
        .elements_named("style")
        .into_iter()
        .filter(|&id| tree.element(id).is_some_and(|e| e.attr("href").is_some()))
        .collect();
    assert!(!written.is_empty(), "{html}");
    let known = |_: &str| known.map(Arc::from);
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
        "@import 'x.css'; p{}",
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
        ".x:last-of-type{color:red}",
        ":nth-last-of-type(1){color:red}",
        ":empty{color:red}",
        ":any-link{color:red}",
        "head > *{display:block}",
        "*{all:unset}",
        "@media print{*{display:block}}",
        ":not(p){display:inline}",
        // Read wide: what `:is()` holds doesn't narrow its compound.
        ":is(p, div){display:block}",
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
    let none = |_: &str| None;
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
