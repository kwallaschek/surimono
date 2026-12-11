//! `document.styleSheets`, `sheet`, `cssRules`, `insertRule` and `deleteRule`
//! against CSSOM §6, and that what a script inserts reaches the printed page, as it
//! reaches the print of a browser. `cssText` here is what Chromium 153 gives for
//! style rules, so each is written already in its form; at-rules and the output are
//! our own text, where DESIGN.md says how they differ.

mod common;

use common::limits;
use surimono_core::SandboxError;
use surimono_dom::{Document, DomError, DomLimits, DomRuntime};

const PAGE: &str = "<!doctype html><html><head><style id=s>a { color: red } b { top: 0px; }</style></head><body></body></html>";

fn runtime(page: &str) -> DomRuntime {
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse(page).unwrap());
    rt
}

fn run(script: &str) -> String {
    runtime(PAGE)
        .eval(&format!(
            "const s = document.getElementById('s'), sheet = s.sheet;
             const thrown = (f) => {{ try {{ f(); return 'none'; }} catch (e) {{ return e.name; }} }};
             {script}"
        ))
        .unwrap()
}

#[test]
fn a_sheet_is_read_from_its_text() {
    assert_eq!(
        run("const r = sheet.cssRules;
             [sheet instanceof CSSStyleSheet, sheet instanceof StyleSheet, sheet.type, sheet.href, sheet.ownerNode === s,
              sheet.ownerRule, sheet.parentStyleSheet, r instanceof CSSRuleList, r.length, r === sheet.cssRules,
              sheet.rules === r, r[0] instanceof CSSStyleRule, r[0] instanceof CSSRule, r[0].type, r[0].selectorText,
              r[0].cssText, r.item(1).cssText, r[0] === r[0], r[0].parentStyleSheet === sheet, r[0].parentRule,
              r[2], r.item(2), [...r].length, Object.keys(r).join()].join('|')"),
        "true|true|text/css||true|||true|2|true|true|true|true|1|a|a { color: red; }|b { top: 0px; }|true|true|||\
         |2|0,1"
    );
    assert_eq!(
        run("const list = document.styleSheets;
             const a = [list instanceof StyleSheetList, list === document.styleSheets, list.length, list[0] === sheet, list.item(0) === sheet, list.item(1)];
             const n = document.createElement('style');
             const out = n.sheet;
             document.head.append(n);
             a.push(out, n.sheet instanceof CSSStyleSheet, list.length, list[1] === n.sheet, n.sheet.cssRules.length);
             n.remove();
             a.push(list.length, n.sheet);
             a.join()"),
        "true,true,1,true,true,,,true,2,true,0,1,"
    );
}

#[test]
fn rules_go_in_and_out() {
    assert_eq!(
        run("const r = sheet.cssRules;
             const a = [sheet.insertRule('i { top: 1px; }'), sheet.insertRule('u { left: 0px; }', 3), sheet.insertRule('@media print { p { x: y } }', 2)];
             a.push([...r].map((x) => x.type + ':' + x.cssText).join('/'));
             const gone = r[0];
             sheet.deleteRule(0);
             a.push(r.length, gone.parentStyleSheet, gone.cssText);
             sheet.removeRule();
             a.push(sheet.addRule('q', 'top: 0px'), r[r.length - 1].cssText, sheet.addRule('o', 'top: 1', 0), r[0].selectorText);
             a.join('|')"),
        "0|3|2|1:i { top: 1px; }/1:a { color: red; }/4:@media print { p { x: y } }/1:b { top: 0px; }/1:u { left: 0px; }\
         |4||i { top: 1px; }|-1|q { top: 0px; }|-1|o"
    );
    assert_eq!(
        run("const dom = thrown;
             [dom(() => sheet.insertRule('x {}', 3)), dom(() => sheet.deleteRule(2)), dom(() => sheet.insertRule('')),
              dom(() => sheet.insertRule('nothing')), dom(() => sheet.insertRule('a {} b {}')), dom(() => sheet.insertRule('@nonsense y {}')),
              dom(() => sheet.insertRule('@import \"x\";', 1)), dom(() => sheet.insertRule()), sheet.cssRules.length].join()"),
        "IndexSizeError,IndexSizeError,SyntaxError,SyntaxError,SyntaxError,SyntaxError,HierarchyRequestError,TypeError,2"
    );
}

#[test]
fn a_selector_can_be_changed() {
    assert_eq!(
        run("const r = sheet.cssRules[0];
             r.selectorText = 'x y';
             const one = r.cssText;
             r.selectorText = '';
             [one, r.selectorText].join('|')"),
        "x y { color: red; }|x y"
    );
}

#[test]
fn a_new_text_makes_a_new_sheet() {
    assert_eq!(
        run(
            "sheet.insertRule('i {}');
             s.textContent = 'z {}';
             [s.sheet === sheet, s.sheet.cssRules.length, s.sheet.cssRules[0].selectorText].join()"
        ),
        "false,1,z"
    );
}

fn printed(script: &str) -> String {
    let mut rt = runtime(PAGE);
    let () = rt
        .eval(&format!(
            "const s = document.getElementById('s'); {script}; undefined"
        ))
        .unwrap();
    rt.take().unwrap().to_html()
}

/// This is what the task is for: a rule that stays in the CSSOM isn't on the page.
#[test]
fn inserted_rules_reach_the_output() {
    let html = printed("s.sheet.insertRule('.css-1 { color: blue; }', 2)");
    assert!(
        html.contains(
            "<style id=\"s\">a { color: red; }\nb { top: 0px; }\n.css-1 { color: blue; }</style>"
        ),
        "{html}"
    );
    let html = printed("s.sheet.deleteRule(0)");
    assert!(
        html.contains("<style id=\"s\">b { top: 0px; }</style>"),
        "{html}"
    );
    let html = printed(
        "const e = document.createElement('style');
         document.head.append(e);
         e.sheet.insertRule('.emotion { top: 0 }')",
    );
    assert!(
        html.contains("<style>.emotion { top: 0; }</style>"),
        "{html}"
    );
}

#[test]
fn a_script_still_sees_the_text() {
    assert_eq!(
        run("sheet.insertRule('i {}');
             [s.textContent, s.innerHTML, s.outerHTML].join('|')"),
        "a { color: red } b { top: 0px; }|a { color: red } b { top: 0px; }|<style id=\"s\">a { color: red } b { top: 0px; }</style>"
    );
}

#[test]
fn a_sheet_a_script_left_alone_prints_as_written() {
    let html = printed("s.sheet.cssRules.length");
    assert!(
        html.contains("<style id=\"s\">a { color: red } b { top: 0px; }</style>"),
        "{html}"
    );
}

#[test]
fn a_changed_text_beats_old_edits_in_the_output() {
    let html = printed("s.sheet.insertRule('i {}'); s.textContent = 'z {}'");
    assert!(html.contains("<style id=\"s\">z {}</style>"), "{html}");
}

/// Review of #163: nothing has to read `sheet` for the old one to be out.
#[test]
fn a_replaced_sheet_is_out_at_once() {
    let html = printed(
        "const old = s.sheet;
         s.textContent = 'z {}';
         old.insertRule('i {}', 0);
         old.deleteRule(0)",
    );
    assert!(html.contains("<style id=\"s\">z {}</style>"), "{html}");
    assert_eq!(
        run("const old = sheet;
             s.textContent = 'q {}';
             [old.ownerNode, s.sheet.ownerNode === s].join()"),
        ",true"
    );
}

/// Chrome: back to the same text is a new sheet, with what the text says.
#[test]
fn the_same_text_again_is_a_new_sheet() {
    assert_eq!(
        run("s.textContent = 'p {}';
             const one = s.sheet;
             one.insertRule('a {}', 0);
             s.textContent = 'q {}';
             s.sheet;
             s.textContent = 'p {}';
             [s.sheet === one, s.sheet.cssRules.length].join()"),
        "false,1"
    );
    let html = printed(
        "s.textContent = 'p {}';
         s.sheet.insertRule('a {}', 0);
         s.textContent = 'q {}';
         s.sheet;
         s.textContent = 'p {}'",
    );
    assert!(html.contains("<style id=\"s\">p {}</style>"), "{html}");
}

/// Every way the text changes makes a new sheet.
#[test]
fn each_path_to_the_text_counts() {
    assert_eq!(
        run("const o = [];
             const check = (f) => { const was = s.sheet; f(); o.push(s.sheet !== was); };
             check(() => { s.firstChild.data = 'x {}'; });
             check(() => { s.append('y {}'); });
             check(() => { s.firstChild.remove(); });
             check(() => { s.innerHTML = 'z {}'; });
             check(() => { s.replaceChildren(); });
             check(() => { s.textContent = 'w {}'; });
             check(() => { s.firstChild.appendData(' '); });
             o.join()"),
        "true,true,true,true,true,true,true"
    );
}

/// HTML's "child text content": an element's text isn't the sheet's.
#[test]
fn only_a_styles_own_text_is_read() {
    assert_eq!(
        run("const n = document.createElement('style');
             n.append('a {}', document.createElement('b'));
             n.lastChild.textContent = 'c {}';
             document.head.append(n);
             String(n.sheet.cssRules.length)"),
        "1"
    );
}

/// Chromium 153: writing `type` or `media` makes a new sheet, even the same value.
#[test]
fn a_type_or_media_write_makes_a_new_sheet() {
    assert_eq!(
        run("const o = [];
             const was = s.sheet;
             s.type = 'text/css';
             o.push(s.sheet === was);
             s.type = 'text/plain';
             o.push(s.sheet);
             s.type = '';
             o.push(!!s.sheet);
             const again = s.sheet;
             s.media = 'print';
             o.push(s.sheet === again);
             o.join()"),
        "false,,true,false"
    );
    let html =
        printed("const old = s.sheet; old.insertRule('i {}', 0); s.type = 'text/css'; s.sheet");
    assert!(!html.contains("i { }"), "{html}");
}

#[test]
fn a_type_that_isnt_css_has_no_sheet() {
    assert_eq!(
        run("const n = document.createElement('style');
             n.type = 'text/plain';
             n.textContent = 'a {}';
             document.head.append(n);
             const u = document.createElement('style');
             u.type = 'TEXT/CSS';
             document.head.append(u);
             [n.sheet, !!u.sheet, document.styleSheets.length].join()"),
        ",true,2"
    );
}

/// Review of #163: what the tokenizer left open must not swallow the next rule.
#[test]
fn an_unterminated_rule_keeps_the_next_one() {
    for open in [
        "b{/*",
        "b{content:\"x",
        "b{top:(1",
        "b{background:url(x",
        "b{content:'x\\\\",
    ] {
        let html = printed(&format!(
            "s.textContent = '';
             s.sheet.insertRule({open:?});
             s.sheet.insertRule('c {{ top: 0px; }}', 1)"
        ));
        let at = html.find("<style").unwrap();
        let tail = &html[at..];
        assert!(tail.contains("\nc { top: 0px; }</style>"), "{open}: {tail}");
    }
}

#[test]
fn a_statement_keeps_its_place() {
    assert_eq!(
        run("const n = document.createElement('style');
             document.head.append(n);
             const r = n.sheet;
             r.insertRule('@import \"u\"');
             const a = [thrown(() => sheet.insertRule('@namespace x \"y\";', 1)), thrown(() => sheet.insertRule('@import \"u\";', 1)),
                        thrown(() => sheet.insertRule('a;b {}')), thrown(() => sheet.insertRule('@media x;')), r.cssRules[0].type];
             a.join()"),
        "InvalidStateError,HierarchyRequestError,SyntaxError,SyntaxError,3"
    );
}

#[test]
fn a_replaced_sheet_is_nothing_to_the_page() {
    let html = printed(
        "const old = s.sheet;
         s.textContent = 'z {}';
         s.sheet;
         old.insertRule('i {}');
         old.deleteRule(0)",
    );
    assert!(html.contains("<style id=\"s\">z {}</style>"), "{html}");
}

#[test]
fn rules_are_charged() {
    let l = DomLimits {
        max_text_bytes: 1024 * 1024,
        ..DomLimits::default()
    };
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse_with_limits(PAGE, l).unwrap());
    let e = rt
        .eval::<()>(
            "const r = document.getElementById('s').sheet;
             const big = 'x { y: ' + 'z'.repeat(4096) + ' }';
             for (;;) r.insertRule(big);",
        )
        .unwrap_err();
    assert!(matches!(e, DomError::TextLimit { .. }), "{e:?}");
}

#[test]
fn deleting_gives_the_charge_back() {
    let mut rt = runtime(PAGE);
    let () = rt
        .eval(
            "const r = document.getElementById('s').sheet;
             for (let i = 0; i < 300; i++) { r.insertRule('x { y: 0 }'); r.deleteRule(0); }
             undefined",
        )
        .unwrap();
    rt.take().unwrap().check_consistency().unwrap();
}

/// Bulk text in one rule, deep brackets and a long selector: all linear, and a loop
/// of them ends with the limit.
#[test]
fn hostile_rules_cost_little_and_end_with_the_limit() {
    let l = common::scaled_limits(
        surimono_core::Limits::default().with_time(std::time::Duration::from_millis(400)),
    );
    for script in [
        "const t = 'a {' + '('.repeat(1 << 20); const r = s.sheet; for (;;) { try { r.insertRule(t, 0); } catch (e) {} r.deleteRule(0); }",
        "s.textContent = 'a{}'.repeat(1 << 16); for (;;) { s.textContent += ' '; s.sheet.cssRules.length; }",
        "const r = s.sheet; for (;;) r.insertRule('x {}', 0);",
    ] {
        let mut rt = DomRuntime::new(l).unwrap();
        rt.load(Document::parse(PAGE).unwrap());
        let e = rt
            .eval::<()>(&format!("const s = document.getElementById('s'); {script}"))
            .unwrap_err();
        assert!(
            matches!(
                e,
                DomError::Sandbox(SandboxError::TimeLimit | SandboxError::MemoryLimit)
            ),
            "{script}: {e:?}"
        );
    }
}

#[test]
fn replacing_built_ins_changes_nothing() {
    assert_eq!(
        run("const r = sheet.cssRules;
             String.prototype.indexOf = String.prototype.slice = () => { throw 'string'; };
             delete Node.prototype.textContent;
             delete HTMLCollection.prototype.length;
             Object.defineProperty(Object.prototype, 'n', { set() { throw 'object'; } });
             sheet.insertRule('i {}');
             delete Object.prototype.n;
             String(r.length)"),
        "3"
    );
}

/// `Object.keys` of the list is as for `NodeList`; the target can't be reached.
#[test]
fn a_rule_list_is_read_only() {
    assert_eq!(
        run("'use strict';
             const r = sheet.cssRules;
             [Reflect.set(r, 0, 1), Reflect.defineProperty(r, 0, { value: 1 }), Reflect.deleteProperty(r, 0),
              Object.getOwnPropertyDescriptor(r, 0).writable, 0 in r, 5 in r].join()"),
        "false,false,false,false,true,false"
    );
}

const MINIFIED: &str = "<!doctype html><html><head><style id=s>\
    .a:not(.b){color:red}a[href=\"x\"]{top:0}p:nth-child(2n+1){left:0}\
    @media (min-width:1px){u:is(i){right:0}}@supports (display:grid){q{bottom:0}}z{}</style>\
    </head><body></body></html>";

const RULES: &str = "[...document.getElementById('s').sheet.cssRules]\
    .map((r) => [r.type, r.selectorText === undefined ? '' : r.selectorText, r.cssText].join('|')).join('\\n')";

/// CSSOM §6.4.3: `selectorText` is the rule's selector. Minified CSS has no
/// space before a rule's block, also after a `)` or a `]`.
#[test]
fn a_minified_sheets_selectors_are_whole() {
    let mut rt = runtime(MINIFIED);
    let got: String = rt
        .eval(
            "[...document.getElementById('s').sheet.cssRules].map((r) => r.selectorText || r.type).join(' ; ')",
        )
        .unwrap();
    assert_eq!(
        got,
        ".a:not(.b) ; a[href=\"x\"] ; p:nth-child(2n+1) ; 4 ; 12 ; z"
    );
}

/// What the task of this file is for, on the CSS that build tools write: after
/// one `insertRule` the page is printed from the rules, and the printed sheet
/// must still be the same rules, each whole and none swallowing the next.
#[test]
fn a_minified_sheet_with_an_inserted_rule_prints_the_same_rules() {
    let mut rt = runtime(MINIFIED);
    let before: String = rt
        .eval(&format!(
            "document.getElementById('s').sheet.insertRule('.css-1:not(.x){{color:blue}}', 6); {RULES}"
        ))
        .unwrap();
    assert_eq!(before.lines().count(), 7, "{before}");
    let html = rt.take().unwrap().to_html();
    // Every selector is in the output as it was written.
    for selector in [
        ".a:not(.b) {",
        "a[href=\"x\"] {",
        "p:nth-child(2n+1) {",
        "@media (min-width:1px) {",
        "u:is(i){",
        "@supports (display:grid) {",
        "z {",
        ".css-1:not(.x) {",
    ] {
        assert!(html.contains(selector), "{selector} in {html}");
    }
    // Read back, the printed sheet is the same seven rules.
    let mut printed = DomRuntime::new(limits()).unwrap();
    printed.load(Document::parse(&html).unwrap());
    let after: String = printed.eval(RULES).unwrap();
    assert_eq!(after, before);
}

/// The same through `selectorText`, which reads the rule's text back in.
#[test]
fn a_selector_with_brackets_can_be_written() {
    let mut rt = runtime(MINIFIED);
    let got: String = rt
        .eval(
            "const r = document.getElementById('s').sheet.cssRules[0];
             r.selectorText = '.c:not(.d)';
             [r.selectorText, r.cssText.startsWith('.c:not(.d) {'),
              document.getElementById('s').sheet.cssRules[1].selectorText].join(' ; ')",
        )
        .unwrap();
    assert_eq!(got, ".c:not(.d) ; true ; a[href=\"x\"]");
}

/// A runtime over `page`, parsed with `dom`, under `limits`.
fn runtime_with(page: &str, limits: surimono_core::Limits, dom: DomLimits) -> DomRuntime {
    let mut rt = DomRuntime::new(limits).unwrap();
    rt.load(Document::parse_with_limits(page, dom).unwrap());
    rt
}

/// P2-DOM-32: a `<style>`'s rules were read into a list of every rule and a
/// second copy of the text, about 56 bytes a byte of short rules outside every
/// limit (#228's review: a 10 MB `<style>` read for `cssRules.length` peaked
/// at 630 MB), and made a record in the heap per rule. Now as a linked sheet's
/// (#228): one string written as the rules are found, refused past the
/// script's heap with a memory-limit error, stopped at the time limit, and a
/// record made per rule asked for.
#[test]
fn a_style_elements_rules_are_read_within_the_limits() {
    let length = "String(document.querySelector('style').sheet.cssRules.length)";
    // A million rules (3 MB of `a{}`) read within the default 64 MiB heap;
    // before, a record each passed it.
    let page = format!("<!doctype html><style>{}</style>", "a{}".repeat(1_000_000));
    let roomy = common::scaled_limits(limits().with_time(std::time::Duration::from_secs(60)));
    let mut rt = runtime_with(&page, roomy, DomLimits::default());
    assert_eq!(rt.eval::<String>(length).unwrap(), "1000000");
    // Rules as they were: the first, the last, and one in the middle.
    assert_eq!(
        rt.eval::<String>(
            "const r = document.querySelector('style').sheet.cssRules;
             [r[0].cssText, r[499999].selectorText, r[999999].type, r[1000000]].join('|')"
        )
        .unwrap(),
        "a { }|a|1|"
    );
    // Past the heap: a typed memory limit, not an answer built outside it.
    let page = format!("<!doctype html><style>{}</style>", "a{}".repeat(4_000_000));
    let mut small = roomy;
    small.memory_bytes = 8 << 20;
    let mut rt = runtime_with(&page, small, DomLimits::default());
    let e = rt.eval::<String>(length).unwrap_err();
    assert!(
        matches!(e, DomError::Sandbox(SandboxError::MemoryLimit)),
        "{e:?}"
    );
    // A script can't catch it.
    let mut rt = runtime_with(&page, small, DomLimits::default());
    let e = rt
        .eval::<String>(&format!("try {{ {length} }} catch (e) {{ 'caught' }}"))
        .unwrap_err();
    assert!(
        matches!(e, DomError::Sandbox(SandboxError::MemoryLimit)),
        "{e:?}"
    );
    // And past the document's room for text, which bounds the answer too.
    let page = format!("<!doctype html><style>{}</style>", "a{}".repeat(300_000));
    let tight = DomLimits {
        max_text_bytes: 2 << 20,
        ..DomLimits::default()
    };
    let mut rt = runtime_with(&page, roomy, tight);
    let e = rt.eval::<String>(length).unwrap_err();
    assert!(
        matches!(e, DomError::Sandbox(SandboxError::MemoryLimit)),
        "{e:?}"
    );
    // The parse stops at the time limit.
    let rules: String = (0..400_000)
        .map(|i| format!(".c{i} {{ color: red; }}\n"))
        .collect();
    let page = format!("<!doctype html><style>{rules}</style>");
    let mut short = limits();
    short.time = std::time::Duration::from_millis(100);
    let mut rt = runtime_with(&page, short, DomLimits::default());
    let e = rt.eval::<String>(length).unwrap_err();
    assert!(
        matches!(e, DomError::Sandbox(SandboxError::TimeLimit)),
        "{e:?}"
    );
}

/// A `<style>` with more than one Text child, or a NUL, is read from a copy
/// of its text, which the room has to hold while it lives.
#[test]
fn a_style_elements_rules_from_several_texts_or_a_nul() {
    let mut rt = runtime("<!doctype html><style id=s>a { top: 0 }</style>");
    assert_eq!(
        rt.eval::<String>(
            "const s = document.getElementById('s');
             s.appendChild(document.createTextNode(' b { left: 0 } c\\0d { x: y }'));
             const r = s.sheet.cssRules;
             [r.length, r[0].cssText, r[1].cssText, r[2].selectorText === 'c\\ufffdd'].join('|')"
        )
        .unwrap(),
        "3|a { top: 0; }|b { left: 0; }|true"
    );
}

/// P2-DOM-32: `rule.style` was a `CSSStyleDeclaration` on an element in no
/// tree, a node a rule (about 3 KB and 27 µs, #228's review), counted against
/// the node limit: a page near it ended in the DOM limit when a script read
/// its rules' styles. It is a record of the declarations' text now, charged
/// as text, and reads and writes as it did (Chromium 153's answers are in
/// `link_sheets.rs`, `a_rules_style_reads_as_chromiums`).
#[test]
fn a_rules_style_is_no_node() {
    let rules: String = (0..2_000)
        .map(|i| format!(".c{i} {{ color: red; margin-top: {i}px }}\n"))
        .collect();
    let page = format!("<!doctype html><style id=s>{rules}</style><p>x</p>");
    let few = DomLimits {
        max_nodes: 64,
        ..DomLimits::default()
    };
    let mut rt = runtime_with(&page, limits(), few);
    assert_eq!(
        rt.eval::<String>(
            "const r = document.getElementById('s').sheet.cssRules;
             let n = 0;
             for (const x of r) n += parseInt(x.style.marginTop, 10);
             const a = r[5].style;
             [n, a === r[5].style, a instanceof CSSStyleDeclaration, a.length, a.item(0), a.item(1),
              a.cssText, a.color, a.getPropertyValue('margin-top'), a.parentRule].join('|')"
        )
        .unwrap(),
        "1999000|true|true|2|color|margin-top|color: red; margin-top: 5px;|red|5px|"
    );
    // A write is the script's: it reads back; the rule's text and the page
    // stay as they were.
    assert_eq!(
        rt.eval::<String>(
            "const b = r[7].style;
             b.color = 'blue';
             b.setProperty('top', '1px', 'important');
             const removed = b.removeProperty('margin-top');
             const once = [b.cssText, removed, b.getPropertyPriority('top'), r[7].cssText].join('|');
             b.cssText = 'left: 2px';
             b.width = 'nonsense';
             [once, b.cssText, b.length].join('|')"
        )
        .unwrap(),
        "color: blue; top: 1px !important;|7px|important|.c7 { color: red; margin-top: 7px; }|left: 2px;|1"
    );
    let html = rt.take().unwrap().to_html();
    assert!(
        html.contains(".c7 { color: red; margin-top: 7px }"),
        "{html}"
    );
}

/// A rule's style is charged to the document's text room, its declarations
/// and its entry: reading many ends in the text limit, as a node a rule did
/// (and nothing a script can catch leaves it uncharged).
#[test]
fn a_rules_style_is_charged() {
    // 20,000 rules of 11 bytes: the rules' answer (about 21 bytes a rule)
    // fits the room, their styles (64 bytes and the declarations each) don't.
    let rules = "a{top:1px}\n".repeat(20_000);
    let page = format!("<!doctype html><style id=s>{rules}</style>");
    let tight = DomLimits {
        max_text_bytes: 800_000,
        ..DomLimits::default()
    };
    let mut rt = runtime_with(&page, limits(), tight);
    assert_eq!(
        rt.eval::<String>(
            "const r = document.getElementById('s').sheet.cssRules; r.length + '|' + r[0].style.top"
        )
        .unwrap(),
        "20000|1px"
    );
    let e = rt
        .eval::<()>("try { for (const x of r) x.style.top; } catch (e) {}")
        .unwrap_err();
    assert!(matches!(e, DomError::TextLimit { .. }), "{e:?}");
}

/// A write past what a `style` attribute may hold is refused as it is on an
/// element.
#[test]
fn a_rules_style_holds_to_the_style_limits() {
    let mut rt = runtime(PAGE);
    let huge = "const v = 'margin: ' + '1px '.repeat(70000);";
    let e = rt
        .eval::<()>(&format!(
            "{huge} document.getElementById('s').sheet.cssRules[0].style.cssText = v;"
        ))
        .unwrap_err();
    let mut rt = runtime(PAGE);
    let on_element = rt
        .eval::<()>(&format!("{huge} document.body.style.cssText = v;"))
        .unwrap_err();
    assert_eq!(format!("{e:?}"), format!("{on_element:?}"));
    assert!(matches!(e, DomError::StyleLimit { .. }), "{e:?}");
}
