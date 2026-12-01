//! `visibilitychange` at a frame's document when it is unloaded (P2-DOM-25):
//! HTML "Page visibility" and "unload a document" (a visible document made
//! hidden fires `visibilitychange`, bubbling), and Chromium 153.0.8010.12 on
//! the same pages, which fires one at a frame's document for every path that
//! removes its `<iframe>` and when a load replaces the document. Chromium
//! fires it inside the removal, while the iframe is still connected; here it
//! fires when the removing operation returns, before the caller's script goes
//! on, so a listener sees the iframe already out (`crates/dom/DESIGN.md`,
//! "Frames"). A frame's window isn't an event target here (no realm), so
//! only the document's listeners and its `onvisibilitychange` see it.

mod common;

use common::limits;
use surimono_dom::{Document, DomRuntime};

fn eval(script: &str) -> String {
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse("<!doctype html><body></body>").unwrap());
    rt.eval::<String>(script).unwrap()
}

/// Chromium 153: `before docCapture doc:true/true/true/false/false/true/2/
/// Event/hidden/true/... onattr after:hidden mo micro`, then the iframe put
/// back has a new, visible document and its second removal fires nothing at
/// the old one. Chromium's listener also sees `f.isConnected` true,
/// `f.contentDocument === fd` and an `innerWidth` of 300 (false, null and 0
/// here), and fires `pagehide` before and `unload` after it at the frame's
/// window. The page's own document and window get nothing.
#[test]
fn removing_a_frame_fires_one_visibilitychange_at_its_document() {
    assert_eq!(
        eval(
            "const log = [];
             const f = document.createElement('iframe'); document.body.append(f);
             const fd = f.contentDocument;
             fd.addEventListener('visibilitychange', (e) => log.push('doc:' + [e.target === fd,
               e.currentTarget === fd, e.bubbles, e.cancelable, e.composed, e.isTrusted,
               e.eventPhase, e.constructor.name, fd.visibilityState, fd.hidden,
               document.visibilityState].join('/')));
             fd.addEventListener('visibilitychange', () => log.push('docCapture'), true);
             fd.onvisibilitychange = () => log.push('onattr');
             document.addEventListener('visibilitychange', () => log.push('page'));
             window.addEventListener('visibilitychange', () => log.push('pagewin'));
             new MutationObserver(() => log.push('mo')).observe(document.body, { childList: true });
             log.push('before'); f.remove(); log.push('after:' + fd.visibilityState);
             queueMicrotask(() => log.push('micro'));
             document.body.append(f); log.push('re:' + f.contentDocument.visibilityState);
             f.remove(); log.push('end'); log.join(' ')"
        ),
        "before docCapture doc:true/true/true/false/false/true/2/Event/hidden/true/visible \
         onattr after:hidden re:visible end"
    );
}

/// Microtasks queued by the listener run after the removing script, after
/// the MutationObserver's record the removal queued (Chromium 153: `b L a mo
/// lm m`, and a second `mo` this page doesn't see: a script is on the stack
/// throughout).
#[test]
fn the_event_comes_inside_the_removing_script() {
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse("<!doctype html><body></body>").unwrap());
    rt.eval::<()>(
        "globalThis.log = [];
         const f = document.createElement('iframe'); document.body.append(f);
         const fd = f.contentDocument;
         fd.addEventListener('visibilitychange', () => {
           log.push('L'); queueMicrotask(() => log.push('lm')); });
         new MutationObserver(() => log.push('mo')).observe(document.body, { childList: true });
         log.push('b'); f.remove(); log.push('a'); queueMicrotask(() => log.push('m'));",
    )
    .unwrap();
    rt.run_until_settled(&surimono_core::SettleOptions::default())
        .unwrap();
    assert_eq!(rt.eval::<String>("log.join(' ')").unwrap(), "b L a mo lm m");
}

/// Every path that removes the iframe fires one, the document hidden in the
/// listener and after (Chromium 153: `1` and `hidden` for each of these;
/// moving it, adopting it and appending it to its own parent unload it
/// too).
#[test]
fn every_removal_path_fires_one() {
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
             const fd = f.contentDocument; let n = 0, st = '';
             fd.addEventListener('visibilitychange', () => {{ n++; st = fd.visibilityState; }});
             {remove};
             [n, st, fd.visibilityState].join()"
        ));
        assert_eq!(got, "1,hidden,hidden", "{remove}");
    }
}

/// A frame and the frame inside it: the outer document's event first, then
/// the inner one's (Chromium 153: `outer`, then `inner`); a frame inside a
/// frame removed on its own fires at its own document only. In Chromium the
/// inner document is still visible while the outer one's listener runs;
/// here both are hidden by then.
#[test]
fn nested_frames_fire_outer_first() {
    assert_eq!(
        eval(
            "const log = [];
             const f = document.createElement('iframe'); document.body.append(f);
             const fd = f.contentDocument;
             const g = fd.createElement('iframe'); fd.body.append(g); const gd = g.contentDocument;
             fd.addEventListener('visibilitychange', () => log.push('outer:' + fd.visibilityState));
             gd.addEventListener('visibilitychange', () => log.push('inner:' + gd.visibilityState));
             f.remove(); log.push('|');
             document.body.append(f); const fd2 = f.contentDocument;
             const g2 = fd2.createElement('iframe'); fd2.body.append(g2); const gd2 = g2.contentDocument;
             gd2.addEventListener('visibilitychange', () => log.push('inner2:' + gd2.visibilityState));
             fd2.addEventListener('visibilitychange', () => log.push('outer2'));
             g2.remove(); log.push('|2'); f.remove(); log.join(' ')"
        ),
        "outer:hidden inner:hidden | inner2:hidden |2 outer2"
    );
}

/// Two frames removed by one operation fire in tree order (Chromium 153: `A
/// B`); a throwing listener is reported and the next one runs, and the
/// microtasks wait for the removing script (Chromium 153: `b L1 onerror L2 a
/// m1 m2`).
#[test]
fn order_and_a_throwing_listener() {
    assert_eq!(
        eval(
            "const log = [];
             const a = document.createElement('iframe'), b = document.createElement('iframe');
             const d = document.createElement('div'); document.body.append(d); d.append(a, b);
             a.contentDocument.addEventListener('visibilitychange', () => log.push('A'));
             b.contentDocument.addEventListener('visibilitychange', () => log.push('B'));
             d.remove(); log.join(' ')"
        ),
        "A B"
    );
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse("<!doctype html><body></body>").unwrap());
    rt.eval::<()>(
        "globalThis.log = [];
         const f = document.createElement('iframe'); document.body.append(f);
         const fd = f.contentDocument;
         window.onerror = () => { log.push('onerror'); };
         fd.addEventListener('visibilitychange', () => {
           queueMicrotask(() => log.push('m1')); log.push('L1'); throw new Error('x'); });
         fd.addEventListener('visibilitychange', () => log.push('L2'));
         log.push('b'); f.remove(); log.push('a'); queueMicrotask(() => log.push('m2'));",
    )
    .unwrap();
    rt.run_until_settled(&surimono_core::SettleOptions::default())
        .unwrap();
    assert_eq!(
        rt.eval::<String>("log.join(' ')").unwrap(),
        "b L1 onerror L2 a m1 m2"
    );
}

/// A load that gives the iframe another document unloads the one it had:
/// the initial `about:blank` a script listened to gets its event before the
/// iframe's `load` (Chromium 153: `blank:hidden load`).
#[test]
fn a_load_unloads_the_document_it_replaces() {
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(
        Document::parse(
            "<!doctype html><body><script>
             globalThis.log = [];
             const f = document.createElement('iframe'); f.srcdoc = '<p>x';
             document.body.append(f);
             const fd = f.contentDocument;
             fd.addEventListener('visibilitychange', () => log.push('blank:' + fd.visibilityState));
             f.onload = () => log.push('load:' + (f.contentDocument === fd) + '/'
               + f.contentDocument.visibilityState);
             </script></body>",
        )
        .unwrap(),
    );
    rt.run_page(&surimono_core::SettleOptions::default(), |_| None)
        .unwrap();
    assert_eq!(
        rt.eval::<String>("log.join(' ')").unwrap(),
        "blank:hidden load:false/visible"
    );
}

/// Nothing fires where nothing becomes hidden: a listener added after the
/// removal, on the page's document, on a document with no browsing context,
/// or on a frame document already replaced; a frame removed while nothing
/// listened. Only a script's listener counts: removing the listener before
/// the removal leaves nothing to see.
#[test]
fn nothing_fires_where_nothing_was_visible() {
    assert_eq!(
        eval(
            "let n = 0; const count = () => n++;
             const f = document.createElement('iframe'); document.body.append(f);
             const fd = f.contentDocument; f.remove();
             fd.addEventListener('visibilitychange', count);
             document.body.append(f); f.remove();
             document.addEventListener('visibilitychange', count);
             const x = document.implementation.createHTMLDocument('');
             x.addEventListener('visibilitychange', count);
             const p = new DOMParser().parseFromString('<p>', 'text/html');
             p.onvisibilitychange = count;
             const g = document.createElement('iframe'); document.body.append(g);
             const gd = g.contentDocument; gd.addEventListener('visibilitychange', count);
             gd.removeEventListener('visibilitychange', count);
             g.remove();
             document.body.append(x.adoptNode(x.createElement('div')));
             document.body.innerHTML = ''; String(n)"
        ),
        "0"
    );
}
