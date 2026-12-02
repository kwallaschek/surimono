//! When an `<iframe>`'s `load` fires, and how often, when a script removes
//! the element or connects it again around its load (P2-DOM-25). Expected
//! values are Chromium 153.0.8010.12's, from the same pages (`T` sets the
//! title at each `load`; the title is read once the page is done), and HTML
//! §4.8.5: removing an `<iframe>` discards its browsing context, so a load
//! still due for it fires nothing, and connecting it again processes its
//! attributes again, so it loads again, once.

mod common;

use common::limits;
use surimono_dom::{Document, DomRuntime};

/// The page's title once `run_page` is done with `script`.
fn title_after(script: &str) -> String {
    let html = format!(
        "<!doctype html><title>noload</title><body><script>
         function T(s) {{ document.title = String(s); }}
         const c = (f) => {{ const d = f.contentDocument;
           return d === null ? 'null' : (d.body ? d.body.innerHTML : 'nobody'); }};
         {script}</script></body>"
    );
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse(&html).unwrap());
    let report = rt
        .run_page(&surimono_core::SettleOptions::default(), |_| None)
        .unwrap();
    assert_eq!(report.uncaught, 0, "{:?}", report.errors);
    rt.eval("document.title").unwrap()
}

/// A frame removed by an earlier frame's `load` listener, after its document
/// was parsed and before its own `load`: no `load` (it fired on main).
#[test]
fn a_frame_removed_before_its_load_gets_none() {
    assert_eq!(
        title_after(
            "let n = 0, m = 0;
             const a = document.createElement('iframe'), b = document.createElement('iframe');
             a.srcdoc = '<p>a</p>'; b.srcdoc = '<p>b</p>';
             a.onload = () => { n++; b.remove(); T([n, m, c(a), c(b)].join()); };
             b.onload = () => { m++; T([n, m, c(a), c(b)].join()); };
             document.body.append(a, b);"
        ),
        "1,0,<p>a</p>,null"
    );
}

/// The same frame connected again inside that listener loads again, and
/// fires `load` once (twice on main: the old load and the new one).
#[test]
fn a_frame_back_before_its_load_loads_once() {
    assert_eq!(
        title_after(
            "let n = 0, m = 0;
             const a = document.createElement('iframe'), b = document.createElement('iframe');
             a.srcdoc = '<p>a</p>'; b.srcdoc = '<p>b</p>';
             a.onload = () => { n++; if (n === 1) { b.remove(); document.body.append(b); }
               T([n, m, c(a), c(b)].join()); };
             b.onload = () => { m++; T([n, m, c(a), c(b)].join()); };
             document.body.append(a, b);"
        ),
        "1,1,<p>a</p>,<p>b</p>"
    );
}

/// The parser's frame, removed by the page's script and connected again by
/// a timer: one `load` (two on main). Our frame has its `srcdoc` document
/// when the script runs, Chromium's still has `about:blank` (DESIGN.md,
/// "Frames"); the load is the same.
#[test]
fn a_parsers_frame_removed_by_a_script_loads_once_when_back() {
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(
        Document::parse(
            r#"<!doctype html><title>noload</title><body><div><iframe id=f srcdoc="<p>p</p>"></iframe></div>
            <script>function T(s) { document.title = String(s); }
            const f = document.getElementById('f'); let n = 0;
            f.onload = () => { n++; T([n, f.contentDocument.body.innerHTML].join()); };
            f.remove(); setTimeout(() => document.body.append(f), 0);</script></body>"#,
        )
        .unwrap(),
    );
    rt.run_page(&surimono_core::SettleOptions::default(), |_| None)
        .unwrap();
    assert_eq!(rt.eval::<String>("document.title").unwrap(), "1,<p>p</p>");
}

/// Shapes where main already gave Chromium 153's answer, kept so: removed
/// and connected again in one task; removed for good; a second iframe after
/// a removed one (whose node may take its id); `innerHTML` dropping a frame
/// and making another, once and fifty times; `srcdoc` changed while out;
/// removed by its own `load` and connected again by a timer.
#[test]
fn removal_and_reinsertion_around_a_load() {
    let cases = [
        (
            "let n = 0; const f = document.createElement('iframe'); f.srcdoc = '<p>s</p>';
             f.onload = () => { n++; T([n, c(f)].join()); };
             document.body.append(f); f.remove(); document.body.append(f);",
            "1,<p>s</p>",
        ),
        (
            "let n = 0; const f = document.createElement('iframe'); f.srcdoc = '<p>s</p>';
             f.onload = () => { n++; T([n, c(f)].join()); };
             document.body.append(f); f.remove();",
            "noload",
        ),
        (
            "let n = 0; const f = document.createElement('iframe'); f.srcdoc = '<p>s</p>';
             f.onload = () => { n++; T([n, c(f)].join()); };
             document.body.append(f); f.remove(); setTimeout(() => document.body.append(f), 10);",
            "1,<p>s</p>",
        ),
        (
            "let n = 0, m = 0; let f = document.createElement('iframe'); f.srcdoc = '<p>a</p>';
             f.onload = () => { n++; }; document.body.append(f); f.remove(); f = null;
             const g = document.createElement('iframe'); g.srcdoc = '<p>b</p>';
             g.onload = () => { m++; T([n, m, c(g)].join()); }; document.body.append(g);",
            "0,1,<p>b</p>",
        ),
        (
            "const h = document.createElement('div'); document.body.append(h);
             h.innerHTML = '<iframe srcdoc=\"<p>a</p>\"></iframe>'; h.innerHTML = '';
             h.innerHTML = '<iframe srcdoc=\"<p>b</p>\"></iframe>';
             const g = h.firstChild; let m = 0; g.onload = () => { m++; T([m, c(g)].join()); };",
            "1,<p>b</p>",
        ),
        (
            "const h = document.createElement('div'); document.body.append(h);
             for (let i = 0; i < 50; i++) {
               h.innerHTML = '<iframe srcdoc=\"<p>' + i + '</p>\"></iframe>';
               h.innerHTML = '<span></span>'.repeat(3);
             }
             h.innerHTML = '<iframe srcdoc=\"<p>last</p>\"></iframe>';
             const g = h.firstChild; let m = 0; g.onload = () => { m++; T([m, c(g)].join()); };",
            "1,<p>last</p>",
        ),
        (
            "let n = 0; const f = document.createElement('iframe'); f.srcdoc = '<p>a</p>';
             f.onload = () => { n++; T([n, c(f)].join()); };
             document.body.append(f); f.remove(); f.srcdoc = '<p>b</p>'; document.body.append(f);",
            "1,<p>b</p>",
        ),
        (
            "let n = 0; const f = document.createElement('iframe'); f.srcdoc = '<p>s</p>';
             f.onload = () => { n++; T([n, c(f)].join());
               if (n === 1) { f.remove(); setTimeout(() => document.body.append(f), 0); } };
             document.body.append(f);",
            "2,<p>s</p>",
        ),
    ];
    for (script, chromium) in cases {
        assert_eq!(title_after(script), chromium, "{script}");
    }
}
