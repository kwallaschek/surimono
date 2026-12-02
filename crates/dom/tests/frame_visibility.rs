//! No `visibilitychange` at a frame's document when its `<iframe>` is
//! removed (P2-DOM-25). Outside truth: HTML's removal path, "destroy a child
//! navigable" step 5 then "destroy a document and its descendants" and
//! "destroy a document", never unloads the document, so nothing fires.
//! Chromium 153.0.8010.12 disagrees (it runs `pagehide`, `visibilitychange`
//! and `unload` at a frame whose iframe is removed); the spec wins for DOM
//! behaviour (`crates/dom/DESIGN.md`, "Frames").

mod common;

use common::limits;
use surimono_dom::{Document, DomRuntime};

fn eval(script: &str) -> String {
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse("<!doctype html><body></body>").unwrap());
    rt.eval::<String>(script).unwrap()
}

/// No path that removes an `<iframe>` fires `visibilitychange` at its
/// document, through a listener or `onvisibilitychange` (HTML destroys the
/// document without unloading it; Chromium 153 fires one for each of these
/// paths). The document reads hidden afterwards, as #219 decided.
#[test]
fn removing_a_frame_fires_no_visibilitychange() {
    let paths = [
        "h.removeChild(f)",
        "h.innerHTML = ''",
        "h.textContent = ''",
        "h.replaceChildren()",
        "f.replaceWith(document.createElement('b'))",
        "{ const r = document.createRange(); r.selectNodeContents(h); r.deleteContents(); }",
        "{ const r = document.createRange(); r.selectNodeContents(h); r.extractContents(); }",
        "h.remove()",
        "h.parentNode.innerHTML = ''",
        "h.outerHTML = '<p>x</p>'",
        "document.body.append(f)",
        "document.implementation.createHTMLDocument('').adoptNode(f)",
        "h.append(f)",
        "h.insertBefore(f, f)",
        "document.documentElement.remove()",
    ];
    for remove in paths {
        let got = eval(&format!(
            "const outer = document.createElement('section'); document.body.append(outer);
             const h = document.createElement('div'); outer.append(h);
             const f = document.createElement('iframe'); h.append(f);
             const fd = f.contentDocument; let n = 0;
             fd.addEventListener('visibilitychange', () => n++);
             fd.addEventListener('visibilitychange', () => n++, true);
             fd.onvisibilitychange = () => n++;
             const g = fd.createElement('iframe'); fd.body.append(g);
             g.contentDocument.addEventListener('visibilitychange', () => n++);
             {remove};
             [n, fd.visibilityState].join()"
        ));
        assert_eq!(got, "0,hidden", "{remove}");
    }
}
