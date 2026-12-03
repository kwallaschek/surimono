//! A `<link rel="stylesheet">`'s sheet as the page's scripts see it (P2-DOM-26):
//! `link.sheet`, `document.styleSheets` and their members, given by
//! `DomRuntime::give_link_sheets` before the scripts run. Each expectation is
//! what Chromium 153.0.8010.12 printed for the same page, every request
//! answered from memory (`/home/claude/evidence/p2-dom-26/`, `chrome-153.tsv`;
//! the probe's name is quoted), or a spec section where we follow the spec.

mod common;

use std::cell::RefCell;
use std::sync::Arc;

use common::limits;
use surimono_core::{Limits, SandboxError, SettleOptions};
use surimono_dom::{Document, DomError, DomRuntime};

/// The probes' report: each sheet's owner, file name, title, disabled, media
/// and length, type, and rules (or the error reading them).
const REPORT: &str = r"<script>
function d(s){if(!s)return 'null';var r;try{r=s.cssRules.length+':'+[].map.call(s.cssRules,function(x){return x.type+'/'+x.cssText}).join(';')}catch(e){r='E:'+e.name}
var m;try{m=s.media?s.media.mediaText+'#'+s.media.length:'nomedia'}catch(e){m='E:'+e.name}
return [s.ownerNode&&s.ownerNode.tagName,s.href===null?'nohref':String(s.href).replace(/^.*\//,''),s.title,s.disabled,m,s.type,r].join(',')}
function all(){var o=[document.styleSheets.length];for(var i=0;i<document.styleSheets.length;i++)o.push(d(document.styleSheets[i]));return o.join(' || ')}
function links(){return [].map.call(document.querySelectorAll('link'),function(l){return 'L:'+d(l.sheet)}).join(' || ')}
</script>";

const A: &str = "p { color: red; }\n.x { margin: 1px; }";
const B: &str = "b { top: 0px; }";
const LATER: &str = r#"var a=all()+" ## "+links();document.addEventListener("DOMContentLoaded",function(){a+=" #DCL "+all()});window.addEventListener("load",function(){a+=" #LOAD "+all();o.textContent=a})"#;
const REPORTED: &str = r#"o.textContent=all()+" ## "+links()"#;

/// The probe page: `head`, then `<p id=o>`, `body` and `script`.
fn page(head: &str, body: &str, script: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>t</title>{REPORT}{head}</head><body><p id=o>?</p>{body}<script>{script}</script></body></html>"
    )
}

/// What the files the probes link to hold; anything else didn't load.
fn files(href: &str) -> Option<Arc<str>> {
    let name = href.rsplit('/').next().unwrap_or(href);
    match name {
        "a.css" => Some(Arc::from(A)),
        "b.css" => Some(Arc::from(B)),
        "i.css" => Some(Arc::from("@import url(\"a.css\");\nq { left: 1px; }")),
        _ => None,
    }
}

/// Runs `html` as a page, its links given by `sheet`; `#o`'s text, and the
/// hrefs asked for.
fn run_with(
    html: &str,
    limits: Limits,
    sheet: impl Fn(&str) -> Option<Arc<str>>,
) -> (Result<String, DomError>, Vec<String>) {
    let mut rt = DomRuntime::new(limits).unwrap();
    rt.load(Document::parse(html).unwrap());
    let asked = RefCell::new(Vec::new());
    rt.give_link_sheets(|href| {
        asked.borrow_mut().push(href.to_owned());
        sheet(href)
    })
    .unwrap();
    let out = rt
        .run_page(&SettleOptions::default(), |_| None)
        .and_then(|_| rt.eval::<String>("document.getElementById('o').textContent"));
    (out, asked.into_inner())
}

fn run(html: &str) -> String {
    run_with(html, limits(), files).0.unwrap()
}

#[test]
fn a_parsers_script_sees_the_linked_sheet_in_tree_order() {
    // `basic`, `script-cssom-link` of #221 grown: Chromium `2,true,…`.
    assert_eq!(
        run(&page(
            "<style>p { margin: 2px; }</style><link rel=stylesheet href=a.css>",
            "",
            REPORTED
        )),
        "2 || STYLE,nohref,,false,#0,text/css,1:1/p { margin: 2px; } || LINK,a.css,,false,#0,text/css,2:1/p { color: red; };1/.x { margin: 1px; } ## L:LINK,a.css,,false,#0,text/css,2:1/p { color: red; };1/.x { margin: 1px; }"
    );
    // `two-links`.
    assert_eq!(
        run(&page(
            "<link rel=stylesheet href=a.css><link rel=stylesheet href=b.css>",
            "",
            REPORTED
        )),
        "2 || LINK,a.css,,false,#0,text/css,2:1/p { color: red; };1/.x { margin: 1px; } || LINK,b.css,,false,#0,text/css,1:1/b { top: 0px; } ## L:LINK,a.css,,false,#0,text/css,2:1/p { color: red; };1/.x { margin: 1px; } || L:LINK,b.css,,false,#0,text/css,1:1/b { top: 0px; }"
    );
    // `titled`, `import`: an import is a rule of type 3 (its sheet isn't read).
    assert_eq!(
        run(&page(
            "<link rel=stylesheet title=main href=a.css>",
            "",
            REPORTED
        )),
        "1 || LINK,a.css,main,false,#0,text/css,2:1/p { color: red; };1/.x { margin: 1px; } ## L:LINK,a.css,main,false,#0,text/css,2:1/p { color: red; };1/.x { margin: 1px; }"
    );
    assert_eq!(
        run(&page("<link rel=stylesheet href=i.css>", "", REPORTED)),
        "1 || LINK,i.css,,false,#0,text/css,2:3/@import url(\"a.css\");;1/q { left: 1px; } ## L:LINK,i.css,,false,#0,text/css,2:3/@import url(\"a.css\");;1/q { left: 1px; }"
    );
    // `media-screen`, `defer-script`, `later-in-body` (a link after the
    // script: Chromium hasn't parsed it there; here it is in the tree, and has
    // its sheet, which Chromium has from `DOMContentLoaded` on).
    assert_eq!(
        run(&page(
            "<link rel=stylesheet media=\"screen and (min-width: 1px)\" href=a.css>",
            "",
            REPORTED
        )),
        "1 || LINK,a.css,,false,screen and (min-width: 1px)#1,text/css,2:1/p { color: red; };1/.x { margin: 1px; } ## L:LINK,a.css,,false,screen and (min-width: 1px)#1,text/css,2:1/p { color: red; };1/.x { margin: 1px; }"
    );
    assert_eq!(
        run(&format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>t</title>{REPORT}<script defer src=d.js></script><link rel=stylesheet href=a.css></head><body><p id=o>?</p><script>o.textContent=all()</script></body></html>"
        )),
        "1 || LINK,a.css,,false,#0,text/css,2:1/p { color: red; };1/.x { margin: 1px; }"
    );
}

#[test]
fn a_sheet_that_did_not_load_is_empty() {
    // `missing`, `empty-sheet`: a 404 and an empty file both give an empty,
    // readable sheet.
    assert_eq!(
        run(&page(
            "<link rel=stylesheet href=missing.css>",
            "",
            REPORTED
        )),
        "1 || LINK,missing.css,,false,#0,text/css,0: ## L:LINK,missing.css,,false,#0,text/css,0:"
    );
}

#[test]
fn links_a_browser_loads_no_sheet_for_have_none() {
    for (head, body, probe) in [
        (
            "<link rel=stylesheet href=a.css disabled>",
            "",
            "disabled-attr",
        ),
        (
            "<link rel=stylesheet type=text/plain href=a.css>",
            "",
            "type-plain-attr",
        ),
        ("<link rel=stylesheet href=\"\">", "", "empty-href"),
        ("<link rel=stylesheet href=\" \">", "", "ws-href"),
        ("<link rel=stylesheet>", "", "no-href"),
        (
            "",
            "<svg><link rel=stylesheet href=a.css /></svg>",
            "link-svg",
        ),
    ] {
        assert_eq!(run(&page(head, body, REPORTED)), "0 ## L:null", "{probe}");
    }
    // `link-in-template`, `link-in-noscript`: no link in the document at all.
    for head in [
        "<template><link rel=stylesheet href=a.css></template>",
        "<noscript><link rel=stylesheet href=a.css></noscript>",
    ] {
        assert_eq!(run(&page(head, "", REPORTED)), "0 ## ");
    }
    // `rel-upper`, `type-css-attr`, `preload-stylesheet` do have one.
    for head in [
        "<link rel=STYLESHEET href=a.css>",
        "<link rel=stylesheet type=TEXT/CSS href=a.css>",
        "<link rel=\"preload stylesheet\" as=style href=a.css>",
    ] {
        assert!(
            run(&page(head, "", REPORTED)).starts_with("1 || LINK,a.css,,false,#0,text/css,2:"),
            "{head}"
        );
    }
}

#[test]
fn a_sheet_that_did_not_block_the_scripts_is_there_by_load() {
    // `later-media-print`: null at the parser's script and at
    // `DOMContentLoaded`, a sheet at `load`.
    assert_eq!(
        run(&page(
            "<link rel=stylesheet media=print href=a.css>",
            "",
            LATER
        )),
        "0 ## L:null #DCL 0 #LOAD 1 || LINK,a.css,,false,print#1,text/css,2:1/p { color: red; };1/.x { margin: 1px; }"
    );
    // `later-alternate`, but for `disabled`: CSSOM §6.1 "add a CSS style
    // sheet" sets the disabled flag of an alternate sheet whose title isn't
    // the preferred set's; Chromium 153 says false. The spec wins (COMPAT).
    assert_eq!(
        run(&page(
            "<link rel=\"alternate stylesheet\" title=alt href=a.css>",
            "",
            LATER
        )),
        "0 ## L:null #DCL 0 #LOAD 1 || LINK,a.css,alt,true,#0,text/css,2:1/p { color: red; };1/.x { margin: 1px; }"
    );
    // `later-two-titles`: a second set's sheet isn't disabled in Chromium
    // 153, which CSSOM §6.1 would have; we follow Chromium there (COMPAT).
    assert_eq!(
        run(&page(
            "<link rel=stylesheet title=one href=a.css><style title=two>p { }</style>",
            "",
            "o.textContent=[].map.call(document.styleSheets,function(s){return s.title+':'+s.disabled}).join()"
        )),
        "one:false,two:false"
    );
}

#[test]
fn a_sheet_the_caller_gave_is_readable_whatever_its_url() {
    // `abs-same-origin`: Chromium 153 reads a same-origin sheet linked by an
    // absolute URL. With no page address (P2-MOD-05) every URL may be the
    // page's own, so a sheet the caller gave is readable, also one Chromium
    // would keep from a cross-origin page (`cross-origin`: SecurityError
    // there; COMPAT). On 5c9d3b66 these threw SecurityError.
    for href in [
        "http://probe.test/abs-same-origin/a.css",
        "//other.test/a.css",
        "https://cdn.example/a.css",
    ] {
        assert_eq!(
            run(&page(
                &format!("<link rel=stylesheet href={href}>"),
                "",
                REPORTED
            )),
            "1 || LINK,a.css,,false,#0,text/css,2:1/p { color: red; };1/.x { margin: 1px; } ## L:LINK,a.css,,false,#0,text/css,2:1/p { color: red; };1/.x { margin: 1px; }",
            "{href}"
        );
    }
    assert_eq!(
        run(&page(
            "<link rel=stylesheet href=http://other.test/a.css>",
            "",
            r#"var s=document.querySelector("link").sheet;var r=[];try{s.insertRule("a { }",0);r.push("ok")}catch(e){r.push(e.name)}try{s.deleteRule(0);r.push("ok")}catch(e){r.push(e.name)}r.push(s.rules.length);o.textContent=r.join(",")"#
        )),
        "ok,ok,2"
    );
    // `data-link`: a `data:` sheet is the page's.
    let data = "data:text/css,p%20%7B%20color:%20red;%20%7D";
    let (out, asked) = run_with(
        &page(
            &format!("<link rel=stylesheet href=\"{data}\">"),
            "",
            REPORTED,
        ),
        limits(),
        |_| Some(Arc::from("p { color: red; }")),
    );
    assert_eq!(asked, [data]);
    assert_eq!(
        out.unwrap(),
        "1 || LINK,css,p%20%7B%20color:%20red;%20%7D,,false,#0,text/css,1:1/p { color: red; } ## L:LINK,css,p%20%7B%20color:%20red;%20%7D,,false,#0,text/css,1:1/p { color: red; }"
    );
}

#[test]
fn a_sheet_is_one_object_while_its_link_is_one() {
    // `sheet-identity`, `same-twice`.
    assert_eq!(
        run(&page(
            "<link rel=stylesheet href=a.css>",
            "",
            r#"var l=document.querySelector("link");o.textContent=(l.sheet===l.sheet)+" "+(l.sheet===document.styleSheets[0])+" "+(l.sheet.cssRules===l.sheet.cssRules)+" "+(l.sheet.media===l.sheet.media)+" "+Object.prototype.toString.call(l.sheet)+" "+(l.sheet.parentStyleSheet)+" "+l.sheet.ownerRule"#
        )),
        "true true true true [object CSSStyleSheet] null null"
    );
    assert!(
        run(&page(
            "<link rel=stylesheet href=a.css><link rel=stylesheet href=a.css>",
            "",
            r#"var s=document.styleSheets;o.textContent=all()+" ## "+(s[0]===s[1])+(s[0].cssRules===s[1].cssRules)"#
        ))
        .ends_with(" ## falsefalse")
    );
    // `remove-then`, `rel-change`: out of the document, or no longer a style
    // sheet link, it has none; the old sheet keeps its rules and loses its owner.
    assert_eq!(
        run(&page(
            "<link rel=stylesheet href=a.css>",
            "",
            r#"var l=document.querySelector("link");var s=l.sheet;l.remove();o.textContent=all()+" ## "+(l.sheet===null)+" "+(s&&s.ownerNode)+" "+(s&&s.cssRules.length)"#
        )),
        "0 ## true null 2"
    );
    assert_eq!(
        run(&page(
            "<link rel=stylesheet href=a.css>",
            "",
            r#"var l=document.querySelector("link");l.rel="icon";o.textContent=all()+" ## "+(l.sheet===null)"#
        )),
        "0 ## true"
    );
}

#[test]
fn media_lists_and_disabled() {
    // `media-set`: the sheet's list changes, not the attribute.
    assert_eq!(
        run(&page(
            "<link rel=stylesheet media=screen href=a.css>",
            "",
            r#"var s=document.querySelector("link").sheet;var a=s.media.mediaText;s.media.mediaText="print";o.textContent=a+" -> "+s.media.mediaText+" attr="+document.querySelector("link").getAttribute("media")+" "+String(s.media)+" "+s.media.length+" "+s.media[0]+" "+s.media.item(0)"#
        )),
        "screen -> print attr=screen print 1 print print"
    );
    // `style-media`, `style-disabled`.
    assert_eq!(
        run(&page("<style media=print>p{}</style>", "", REPORTED)),
        "1 || STYLE,nohref,,false,print#1,text/css,1:1/p { } ## "
    );
    assert_eq!(
        run(&page(
            "<style>p{}</style>",
            "",
            r#"var s=document.styleSheets[0];var a=s.disabled;s.disabled=true;o.textContent=a+" "+s.disabled+" "+document.styleSheets.length+" "+document.querySelector("style").sheet.disabled"#
        )),
        "false true 1 true"
    );
}

#[test]
fn an_edit_to_a_linked_sheet_is_the_scripts_and_not_the_pages() {
    // `insert-rule` (Chromium keeps `h1 { color: blue; }` as written here).
    let html = page(
        "<link rel=stylesheet href=a.css>",
        "",
        r#"var s=document.querySelector("link").sheet;s.insertRule("h1 { color: blue; }",0);s.deleteRule(2);o.textContent=all()"#,
    );
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse(&html).unwrap());
    rt.give_link_sheets(files).unwrap();
    rt.run_page(&SettleOptions::default(), |_| None).unwrap();
    assert_eq!(
        rt.eval::<String>("document.getElementById('o').textContent")
            .unwrap(),
        "1 || LINK,a.css,,false,#0,text/css,2:1/h1 { color: blue; };1/p { color: red; }"
    );
    // The link is written as it was: the printer reads its sheet from the
    // caller (DESIGN.md), and a `<link>` holds no text.
    let html = rt.with_document(|d| d.to_html()).unwrap();
    assert!(
        html.contains("<link rel=\"stylesheet\" href=\"a.css\"></head>"),
        "{html}"
    );
}

#[test]
fn only_a_page_that_runs_a_script_is_asked() {
    let (out, asked) = run_with(
        "<!doctype html><html><head><link rel=stylesheet href=a.css></head><body><p id=o>x</p></body></html>",
        limits(),
        files,
    );
    assert_eq!((out.unwrap().as_str(), asked.len()), ("x", 0));
    // A handler is a script.
    let (_, asked) = run_with(
        "<!doctype html><html><head><link rel=stylesheet href=a.css></head><body onload=\"o.textContent=document.styleSheets.length\"><p id=o>x</p></body></html>",
        limits(),
        files,
    );
    assert_eq!(asked, ["a.css"]);
    // Each link once, in tree order, as written.
    let (_, asked) = run_with(
        &page(
            "<link rel=stylesheet href=b.css><link rel=stylesheet href=a.css><link rel=stylesheet href=b.css><link rel=icon href=i.png><link rel=stylesheet href=c.css disabled>",
            "",
            "",
        ),
        limits(),
        files,
    );
    assert_eq!(asked, ["b.css", "a.css", "b.css"]);
}

#[test]
fn a_link_made_later_has_no_sheet() {
    // A script's link loads while the page runs in Chromium (`inserted`:
    // null, then a sheet at its `load`); here nothing loads during a run, and
    // it has none. Nor does a link that takes a dropped link's node: the
    // head's links go with `innerHTML`, and new ones are made.
    assert_eq!(
        run(&page(
            "<link rel=stylesheet href=a.css><link rel=stylesheet href=b.css>",
            "",
            r#"document.head.innerHTML="";document.head.innerHTML='<link rel=stylesheet href=a.css><link rel=stylesheet href=b.css>';var l=document.createElement("link");l.rel="stylesheet";l.href="a.css";document.head.appendChild(l);o.textContent=all()+" ## "+links()"#
        )),
        "0 ## L:null || L:null || L:null"
    );
}

#[test]
fn a_large_sheets_rules_are_read_within_the_time_limit() {
    // 400,000 rules (about 9 MB): `link.sheet` costs nothing; reading the
    // rules under a short limit stops with the limit, not a hang.
    let big: Arc<str> = Arc::from(
        (0..400_000)
            .map(|i| format!(".c{i} {{ color: red; }}\n"))
            .collect::<String>(),
    );
    let html = page(
        "<link rel=stylesheet href=big.css>",
        "",
        "o.textContent=String(document.querySelector('link').sheet!==null)",
    );
    let (out, _) = run_with(&html, limits(), |_| Some(Arc::clone(&big)));
    assert_eq!(out.unwrap(), "true");
    let html = page(
        "<link rel=stylesheet href=big.css>",
        "",
        "o.textContent=document.querySelector('link').sheet.cssRules.length",
    );
    let mut short = limits();
    short.time = std::time::Duration::from_millis(100);
    let (out, _) = run_with(&html, short, |_| Some(Arc::clone(&big)));
    assert!(
        matches!(out, Err(DomError::Sandbox(SandboxError::TimeLimit))),
        "{out:?}"
    );
}

#[test]
fn a_rules_style_reads_as_chromiums() {
    // `rule-style-read`, `rule-style-write`, `rule-style-in-style` (Chromium
    // 153; this suite's probes), and the reviewer's `r-rule-style` and
    // `r-cssom-vars` of #228: on 5c9d3b66 `rule.style` was undefined and
    // these threw TypeError. `parentRule` is null here (COMPAT).
    let sheet: Arc<str> =
        Arc::from("p { color: red !important; margin-top: 2px; }\n:root { --brand: #123456; }");
    let read = |script: &str| {
        run_with(
            &page("<link rel=stylesheet href=s.css>", "", script),
            limits(),
            |_| Some(Arc::clone(&sheet)),
        )
        .0
        .unwrap()
    };
    assert_eq!(
        read(
            r#"var r=document.styleSheets[0].cssRules;var a=r[0].style,b=r[1].style;o.textContent=[a===r[0].style,a instanceof CSSStyleDeclaration,a.length,a.item(0),a.item(1),a.getPropertyValue("color"),a.getPropertyPriority("color"),a.getPropertyPriority("margin-top"),a.marginTop,a.cssText,b.getPropertyValue("--brand"),b.length].join("|")"#
        ),
        "true|true|2|color|margin-top|red|important||2px|color: red !important; margin-top: 2px;|#123456|1"
    );
    // A theme reader walking every sheet's rules (`r-cssom-vars`).
    assert_eq!(
        read(
            r#"var v=[];[].forEach.call(document.styleSheets,function(s){[].forEach.call(s.cssRules,function(r){if(r.selectorText===':root')v.push(r.style.getPropertyValue('--brand'))})});o.textContent=v.join(',')"#
        ),
        "#123456"
    );
    // A write is the script's: it reads back, and the link prints as given.
    assert_eq!(
        run(&page(
            "<link rel=stylesheet href=a.css>",
            "",
            r#"var r=document.styleSheets[0].cssRules[0];r.style.color="blue";r.style.setProperty("top","1px");o.textContent=[r.style.color,r.style.top,r.style.length].join("|")"#
        )),
        "blue|1px|2"
    );
    assert_eq!(
        run(&page(
            "<style>p { color: red; }</style>",
            "",
            r#"var r=document.styleSheets[0].cssRules[0];o.textContent=[r.style.color,r.style.length].join("|")"#
        )),
        "red|1"
    );
}

#[test]
fn reading_a_sheet_past_the_scripts_room_is_a_memory_limit() {
    // #228's review: reading the rules of a sheet as large as the caller's
    // memory limit held about 56 bytes a byte outside any limit (45 MB:
    // 1.46 GB, an abort under an address cap). The answer is written as the
    // rules are found and refused once it would pass the script's heap.
    let big: Arc<str> = Arc::from("a{}".repeat(4_000_000));
    let mut small = limits();
    small.memory_bytes = 8 << 20;
    // Room to reach the heap at any build's speed: the outcome is a memory
    // limit, not the time.
    small.time = common::scaled(std::time::Duration::from_secs(60));
    let html = page(
        "<link rel=stylesheet href=big.css>",
        "",
        "o.textContent=document.querySelector('link').sheet.cssRules.length",
    );
    let (out, _) = run_with(&html, small, |_| Some(Arc::clone(&big)));
    assert!(
        matches!(out, Err(DomError::Sandbox(SandboxError::MemoryLimit))),
        "{out:?}"
    );
    // A sheet of a few MB of real rules reads at the default limits.
    let real: Arc<str> = Arc::from(
        (0..60_000)
            .map(|i| format!(".c{i} {{ color: red; margin: 0 auto; }}\n"))
            .collect::<String>(),
    );
    assert!(real.len() > 2 << 20);
    let (out, _) = run_with(&html, limits(), |_| Some(Arc::clone(&real)));
    assert_eq!(out.unwrap(), "60000");
}

#[test]
fn a_linked_rules_selector_can_be_written() {
    // P2-DOM-32: on #228's head, setting `selectorText` on a rule of a sheet
    // whose rules were never all made threw a TypeError. Chromium 153 gives
    // `.y { margin: 1px; }` (CSSOM §6.4.3).
    assert_eq!(
        run(&page(
            "<link rel=stylesheet href=a.css>",
            "",
            r#"var r=document.styleSheets[0].cssRules[1];r.selectorText=".y";o.textContent=[r.selectorText,r.cssText,document.styleSheets[0].cssRules.length].join("|")"#
        )),
        ".y|.y { margin: 1px; }|2"
    );
}
