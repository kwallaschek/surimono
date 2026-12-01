//! `visibilitychange` at a frame's document (P2-DOM-25). Outside truth:
//! HTML "unload a document" step 10 (a document whose page is showing is
//! made hidden, which fires `visibilitychange` at it, bubbling), reached when
//! a load replaces the document; and HTML's removal path, "destroy a child
//! navigable" step 5 then "destroy a document and its descendants" and
//! "destroy a document", which never unloads, so a removed frame fires
//! nothing. Chromium 153.0.8010.12 disagrees on removal (it runs `pagehide`,
//! `visibilitychange` and `unload` at a frame whose iframe is removed); the
//! spec wins for DOM behaviour (`crates/dom/DESIGN.md`, "Frames"). On a load
//! the two agree, and Chromium's measured order is pinned.

mod common;

use common::limits;
use surimono_dom::{Document, DomRuntime};

fn eval(script: &str) -> String {
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse("<!doctype html><body></body>").unwrap());
    rt.eval::<String>(script).unwrap()
}

fn page_log(html: &str) -> String {
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse(html).unwrap());
    let report = rt
        .run_page(&surimono_core::SettleOptions::default(), |_| None)
        .unwrap();
    assert_eq!(report.uncaught, 0, "{:?}", report.errors);
    rt.eval::<String>("log.join(' ')").unwrap()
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

/// A load that replaces a frame's document unloads it: the initial
/// `about:blank` a script listened to gets one `visibilitychange`, hidden
/// in the listener, before the iframe's `load` (Chromium 153: `blank:hidden
/// load`). Whether that document's page is showing, which step 10 asks, isn't
/// shown from the spec here; this follows Chromium's measured behaviour.
#[test]
fn a_load_unloads_the_initial_document_it_replaces() {
    assert_eq!(
        page_log(
            "<!doctype html><body><script>
             globalThis.log = [];
             const f = document.createElement('iframe'); f.srcdoc = '<p>x';
             document.body.append(f);
             const fd = f.contentDocument;
             fd.addEventListener('visibilitychange', (e) => log.push('blank:' + [fd.visibilityState,
               e.bubbles, e.cancelable, e.isTrusted, e.target === fd].join('/')));
             f.onload = () => log.push('load:' + (f.contentDocument === fd) + '/'
               + f.contentDocument.visibilityState);
             </script></body>"
        ),
        "blank:hidden/true/false/true/true load:false/visible"
    );
}

/// A loaded frame's document replaced by a new `srcdoc` (page showing, so
/// step 10 applies) fires once, and the frame inside it after it (Chromium
/// 153: `old:hidden/true load2`, `outer:hidden inner:hidden load2`;
/// Chromium's listener still sees the old document as the iframe's, ours
/// the new one).
#[test]
fn a_reload_unloads_the_document_and_the_frames_inside_it() {
    assert_eq!(
        page_log(
            "<!doctype html><body><script>
             globalThis.log = [];
             const f = document.createElement('iframe'); f.srcdoc = '<p>a'; let n = 0;
             f.onload = () => {
               n++; const d = f.contentDocument;
               if (n === 1) {
                 const g = d.createElement('iframe'); d.body.append(g); const gd = g.contentDocument;
                 gd.addEventListener('visibilitychange', () => log.push('inner:' + gd.visibilityState));
                 d.addEventListener('visibilitychange', () => log.push('outer:' + d.visibilityState));
                 f.srcdoc = '<p>b';
               } else log.push('load2:' + d.body.innerHTML);
             };
             document.body.append(f);
             </script></body>"
        ),
        "outer:hidden inner:hidden load2:<p>b</p>"
    );
}

/// A document that was no longer showing when the load came isn't unloaded
/// again: the frame removed (and its document destroyed) before the load
/// replaced nothing of it; the iframe put back gets a new document.
#[test]
fn a_destroyed_document_isnt_unloaded_by_a_later_load() {
    assert_eq!(
        page_log(
            "<!doctype html><body><script>
             globalThis.log = [];
             const f = document.createElement('iframe'); f.srcdoc = '<p>x';
             document.body.append(f);
             const fd = f.contentDocument;
             fd.addEventListener('visibilitychange', () => log.push('fired'));
             f.remove(); document.body.append(f);
             f.onload = () => log.push('load:' + fd.visibilityState);
             </script></body>"
        ),
        "load:hidden"
    );
}
