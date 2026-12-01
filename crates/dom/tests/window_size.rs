//! The window's size (P2-DOM-23): one source for every member CSSOM View
//! answers from the viewport, under every layout policy. Expected values
//! come from CSSOM View (§4.3 Screen, §5 the Window extensions, §7
//! `clientWidth` on the root, §8 VisualViewport), Media Queries 4 (§4 viewport
//! and device features), and Chromium 153.0.8010.12 measured for this task in
//! an 800 by 600 window (the probes in the pull request; `DESIGN.md`, "The
//! window's size"). Real layout's side is in `layout_real.rs` and
//! `layout_chrome.rs`.

mod common;

use common::limits;
use surimono_dom::{Document, DomError, DomRuntime, LayoutPolicy, WindowSize};

/// Everything a script reads of the window's size, joined by commas.
const READ: &str = "[innerWidth, innerHeight, outerWidth, outerHeight,
    screen.width, screen.height, screen.availWidth, screen.availHeight,
    visualViewport.width, visualViewport.height,
    document.documentElement.clientWidth, document.documentElement.clientHeight].join()";

fn runtime(html: &str) -> DomRuntime {
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse(html).unwrap());
    rt
}

const PAGE: &str = "<!doctype html><html><body><p id=a>x</p></body></html>";

fn all(w: u32, h: u32) -> String {
    [w, h]
        .repeat(6)
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn the_default_window_is_an_a4_pages_content_area() {
    let mut rt = runtime(PAGE);
    assert_eq!(rt.window_size(), WindowSize::A4_CONTENT);
    assert_eq!(rt.eval::<String>(READ).unwrap(), all(642, 971));
    // Media Queries 4 §4.1 to §4.4 at 642 by 971; `device-*` are the
    // screen's, which is the window, as in headless Chromium.
    assert_eq!(
        rt.eval::<String>(
            "['(width: 642px)', '(height: 971px)', '(min-width: 643px)', '(max-height: 970px)',
              '(orientation: portrait)', '(aspect-ratio: 642/971)', '(min-aspect-ratio: 1/1)',
              '(device-width: 642px)', '(device-height: 971px)', '(device-aspect-ratio: 642/971)',
              '(400px < width < 700px)', 'screen and (min-width: 600px)', 'print and (min-width: 600px)']
              .map(q => matchMedia(q).matches).join()"
        )
        .unwrap(),
        "true,true,false,false,true,true,false,true,true,true,true,true,false"
    );
}

#[test]
fn every_member_follows_the_size_set() {
    let mut rt = runtime(PAGE);
    rt.set_window_size(WindowSize::new(800, 600).unwrap());
    assert_eq!(rt.eval::<String>(READ).unwrap(), all(800, 600));
    // Chromium 153 at 800 by 600.
    assert_eq!(
        rt.eval::<String>(
            "['(aspect-ratio: 4/3)', '(min-device-width: 800px)', '(device-height: 600px)',
              '(orientation: landscape)', '(device-aspect-ratio: 4/3)', '(min-width: 790px)',
              '(min-width: 1000px)']
              .map(q => q + '=' + matchMedia(q).matches).join()"
        )
        .unwrap(),
        "(aspect-ratio: 4/3)=true,(min-device-width: 800px)=true,(device-height: 600px)=true,\
         (orientation: landscape)=true,(device-aspect-ratio: 4/3)=true,(min-width: 790px)=true,\
         (min-width: 1000px)=false"
    );
    // A new size from the next call on, across resets and documents.
    rt.set_window_size(WindowSize::new(1, 1).unwrap());
    assert_eq!(rt.eval::<String>(READ).unwrap(), all(1, 1));
    rt.reset().unwrap();
    rt.load(Document::parse(PAGE).unwrap());
    assert_eq!(rt.eval::<String>(READ).unwrap(), all(1, 1));
    assert_eq!(rt.window_size(), WindowSize::new(1, 1).unwrap());
}

#[test]
fn the_size_answers_under_every_policy_and_scrolling_stays_a_query() {
    for policy in [LayoutPolicy::Zeros, LayoutPolicy::Throw, LayoutPolicy::Real] {
        let mut rt = runtime(PAGE);
        rt.set_layout_policy(policy);
        rt.set_window_size(WindowSize::new(1280, 720).unwrap());
        // Under Real with no setup there is no layout: the window.
        assert_eq!(
            rt.eval::<String>(READ).unwrap(),
            all(1280, 720),
            "{policy:?}"
        );
        assert!(
            rt.eval::<bool>("matchMedia('(min-width: 1000px)').matches")
                .unwrap(),
            "{policy:?}"
        );
    }
    // What is still measured: an element's client size, and scrolling.
    for source in ["document.getElementById('a').clientWidth", "scrollY"] {
        let mut rt = runtime(PAGE);
        rt.set_layout_policy(LayoutPolicy::Throw);
        let e = rt.eval::<()>(source).unwrap_err();
        assert!(matches!(e, DomError::LayoutQuery { .. }), "{source}: {e:?}");
    }
}

#[test]
fn screen_and_visual_viewport_are_cssom_views() {
    let mut rt = runtime(PAGE);
    rt.set_window_size(WindowSize::new(800, 600).unwrap());
    // Chromium 153: the interfaces, [SameObject], 24 bits, no zoom or scroll,
    // `long` sizes, and [Replaceable].
    assert_eq!(
        rt.eval::<String>(
            "const r = [typeof Screen, screen instanceof Screen, screen === window.screen,
                 Object.prototype.toString.call(screen), typeof VisualViewport,
                 visualViewport instanceof EventTarget, visualViewport === visualViewport,
                 visualViewport.scale, visualViewport.pageLeft, visualViewport.pageTop,
                 visualViewport.offsetLeft, visualViewport.offsetTop,
                 screen.colorDepth, screen.pixelDepth, Number.isInteger(innerWidth), devicePixelRatio];
             innerWidth = 5; r.push(innerWidth); screen = 7; r.push(screen);
             r.join()"
        )
        .unwrap(),
        "function,true,true,[object Screen],function,true,true,1,0,0,0,0,24,24,true,1,5,7"
    );
    // Illegal constructors and receivers are TypeErrors.
    assert_eq!(
        rt.eval::<String>(
            "const t = (f) => { try { f(); return 'none'; } catch (e) { return e.name; } };
             [t(() => new Screen()), t(() => new VisualViewport()),
              t(() => Object.getOwnPropertyDescriptor(Screen.prototype, 'width').get.call({})),
              t(() => Object.getOwnPropertyDescriptor(VisualViewport.prototype, 'width').get.call(screen))].join()"
        )
        .unwrap(),
        "TypeError,TypeError,TypeError,TypeError"
    );
}

#[test]
fn the_root_answers_the_viewport_and_other_elements_dont() {
    // CSSOM View §7 step 2: the root element in no-quirks mode, the body
    // element in quirks mode.
    let mut rt = runtime("<!doctype html><body><p id=a>x</p></body>");
    rt.set_window_size(WindowSize::new(800, 600).unwrap());
    assert_eq!(
        rt.eval::<String>(
            "[document.body.clientWidth, document.getElementById('a').clientWidth,
              document.createElement('html').clientWidth].join()"
        )
        .unwrap(),
        "0,0,0"
    );
    // In quirks mode the root is an ordinary element (step 3): its padding
    // box, which Chromium 153 measures as 800 by 3000 for a 3000 px page and
    // 310 by 210 for `width: 300px; height: 200px; padding: 5px`, while the
    // body stays 800 by 600. With no layout that is a layout query: 0 under
    // Zeros, the render's end under Throw.
    let quirks =
        "<html style='width: 300px; height: 200px; padding: 5px'><body><p>quirks</p></body></html>";
    let mut rt = runtime(quirks);
    rt.set_window_size(WindowSize::new(800, 600).unwrap());
    assert_eq!(
        rt.eval::<String>(
            "[document.compatMode, document.body.clientWidth, document.body.clientHeight,
              document.documentElement.clientWidth, document.documentElement.clientHeight].join()"
        )
        .unwrap(),
        "BackCompat,800,600,0,0"
    );
    let mut rt = runtime(quirks);
    rt.set_layout_policy(LayoutPolicy::Throw);
    assert_eq!(rt.eval::<u32>("document.body.clientWidth").unwrap(), 642);
    let e = rt
        .eval::<u32>("document.documentElement.clientWidth")
        .unwrap_err();
    assert!(matches!(e, DomError::LayoutQuery { .. }), "{e:?}");
    // A frameset isn't "the HTML body element".
    let mut rt = runtime("<html><frameset></frameset></html>");
    assert_eq!(
        rt.eval::<String>("String(document.body.localName + ' ' + document.body.clientWidth)")
            .unwrap(),
        "frameset 0"
    );
}

#[test]
fn a_frames_window_is_its_iframes_size() {
    let mut rt = runtime(
        "<!doctype html><body><iframe id=a></iframe><iframe id=b width=500 height=40></iframe>\
         <iframe id=c width=' 10.5' height='12.5%'></iframe></body>",
    );
    rt.set_window_size(WindowSize::new(800, 600).unwrap());
    // Chromium 153 in an 800 by 600 window: 300 by 150 with no attributes,
    // the attributes' size, the top-level window's outer size and screen, a
    // Screen object of its own, matchMedia at the frame's size, and the
    // body of its `about:blank` (quirks mode) at it too. `c`'s percentage is
    // a gap (window.rs).
    assert_eq!(
        rt.eval::<String>(
            "[...document.querySelectorAll('iframe')].map(f => { const w = f.contentWindow;
               return [f.id, w.innerWidth, w.innerHeight, w.outerWidth, w.outerHeight,
                 w.screen.width, w.screen === screen, w.screen === w.screen, w.devicePixelRatio,
                 w.matchMedia('(width: ' + w.innerWidth + 'px)').matches,
                 w.matchMedia('(width: 800px)').matches,
                 w.document.body.clientWidth].join(); }).join(' ')"
        )
        .unwrap(),
        "a,300,150,800,600,800,false,true,1,true,false,300 \
         b,500,40,800,600,800,false,true,1,true,false,500 \
         c,11,150,800,600,800,false,true,1,true,false,11"
    );
    // A frame's size follows its attributes as they change.
    assert_eq!(
        rt.eval::<String>(
            "const f = document.getElementById('a'); f.width = '77';
             [f.contentWindow.innerWidth, f.contentWindow.matchMedia('(width: 77px)').matches].join()"
        )
        .unwrap(),
        "77,true"
    );
}

#[test]
fn hostile_sizes_are_typed_errors_and_the_largest_works() {
    for (w, h) in [
        (0, 600),
        (800, 0),
        (WindowSize::MAX + 1, 1),
        (u32::MAX, u32::MAX),
    ] {
        let e = WindowSize::new(w, h).unwrap_err();
        assert!(matches!(e, DomError::InvalidWindow { .. }), "{e:?}");
    }
    for (w, h) in [
        (f64::NAN, 1.0),
        (f64::INFINITY, 1.0),
        (1.0, f64::NEG_INFINITY),
        (1e300, 1.0),
        (-1.0, 5.0),
    ] {
        let e = WindowSize::page_area(w, h, [0.0; 4]).unwrap_err();
        assert!(matches!(e, DomError::InvalidWindow { .. }), "{e:?}");
    }
    let mut rt = runtime(PAGE);
    rt.set_window_size(WindowSize::new(WindowSize::MAX, WindowSize::MAX).unwrap());
    assert_eq!(rt.eval::<String>(READ).unwrap(), all(1_000_000, 1_000_000));
    assert_eq!(
        rt.eval::<String>(
            "['(min-width: 999999px)', '(width: 1000000px)', '(min-width: 1e7px)', '(aspect-ratio: 1/1)']
              .map(q => matchMedia(q).matches).join()"
        )
        .unwrap(),
        "true,true,false,true"
    );
    // A frame's attributes can't make a window larger than the largest.
    let mut rt = runtime("<!doctype html><iframe width=99999999999999 height=4294967296></iframe>");
    assert_eq!(
        rt.eval::<String>(
            "const w = document.querySelector('iframe').contentWindow; [w.innerWidth, w.innerHeight].join()"
        )
        .unwrap(),
        "1000000,1000000"
    );
}

#[test]
fn the_same_input_gives_the_same_numbers() {
    let read = || {
        let mut rt = runtime(PAGE);
        rt.eval::<String>(&format!(
            "{READ} + matchMedia('(orientation: portrait)').matches"
        ))
        .unwrap()
    };
    assert_eq!(read(), read());
}

/// CSSOM View §7 step 1 and §5: a document with no browsing context has no
/// viewport, so no box and no size. Chromium 153: `0,0,0,0` for these.
#[test]
fn a_document_with_no_browsing_context_has_no_viewport() {
    for policy in [LayoutPolicy::Zeros, LayoutPolicy::Throw] {
        let mut rt = runtime(PAGE);
        rt.set_layout_policy(policy);
        assert_eq!(
            rt.eval::<String>(
                "const d = document.implementation.createHTMLDocument('x');
                 const p = new DOMParser().parseFromString('<!doctype html><p>a', 'text/html');
                 const q = new DOMParser().parseFromString('<p>a', 'text/html');
                 const x = document.implementation.createDocument(null, 'r');
                 [d.documentElement.clientWidth, d.documentElement.clientHeight,
                  p.documentElement.clientWidth, q.body.clientWidth, x.documentElement.clientWidth].join()"
            )
            .unwrap(),
            "0,0,0,0,0",
            "{policy:?}"
        );
    }
}

/// CSSOM View §5, "if there is no viewport, return zero": a removed frame's
/// window. Chromium 153, `<iframe width=500 height=40>` kept as `w` and
/// removed: `innerWidth`, `innerHeight`, `outerWidth`, `outerHeight`,
/// `screen.width`, `screen.availHeight`, `devicePixelRatio`, the body's and
/// the root's `clientWidth`, `visualViewport` are all 0, and no query
/// matches. Inserted again, the iframe has a new window.
#[test]
fn a_removed_frame_has_no_viewport() {
    let mut rt = runtime("<!doctype html><body><iframe id=f width=500 height=40></iframe></body>");
    rt.set_window_size(WindowSize::new(800, 600).unwrap());
    assert_eq!(
        rt.eval::<String>(
            "const f = document.getElementById('f'), w = f.contentWindow, d = w.document;
             const vv = w.visualViewport, sc = w.screen;
             const read = () => [w.innerWidth, w.innerHeight, w.outerWidth, w.outerHeight,
               sc.width, sc.availHeight, w.devicePixelRatio, d.body.clientWidth,
               d.documentElement.clientWidth, vv.width, vv.height,
               w.matchMedia('(min-width: 1px)').matches, w.matchMedia('(width: 0px)').matches,
               w.matchMedia('all').matches].join();
             const before = read();
             f.remove();
             const after = read();
             document.body.append(f);
             const w2 = f.contentWindow;
             [before, after, w2 === w, w2.innerWidth, w2.document.body.clientWidth, w.innerWidth].join(' ')"
        )
        .unwrap(),
        "500,40,800,600,800,600,1,500,0,500,40,true,false,true \
         0,0,0,0,0,0,0,0,0,0,0,false,false,false false 500 500 0"
    );
}

/// A frame of width or height 0 has a window of that size (HTML §2.3.4.4
/// parses "0" as a length; Chromium 153: `0x0`, and `(width: 0px)` matches).
#[test]
fn a_frame_can_be_zero_wide() {
    let mut rt = runtime("<!doctype html><iframe width=0 height=0.4></iframe>");
    assert_eq!(
        rt.eval::<String>(
            "const w = document.querySelector('iframe').contentWindow;
             [w.innerWidth, w.innerHeight, w.matchMedia('(width: 0px)').matches,
              w.document.body.clientWidth].join()"
        )
        .unwrap(),
        "0,0,true,0"
    );
}

/// A frame's window has its own `visualViewport` (Chromium 153: 500 by 40,
/// scale 1, not the page's), and its members are [Replaceable] as the
/// page's are (Chromium 153 in strict mode: `5,6,7,8,9`).
#[test]
fn a_frames_window_has_its_own_visual_viewport_and_replaceable_members() {
    let mut rt = runtime("<!doctype html><iframe width=500 height=40></iframe>");
    rt.set_window_size(WindowSize::new(800, 600).unwrap());
    assert_eq!(
        rt.eval::<String>(
            "'use strict';
             const w = document.querySelector('iframe').contentWindow, vv = w.visualViewport;
             const a = [vv.width, vv.height, vv.scale, vv === visualViewport, vv === w.visualViewport].join();
             w.innerWidth = 5; w.screen = 6; w.devicePixelRatio = 7; w.visualViewport = 8; w.outerWidth = 9;
             a + ' ' + [w.innerWidth, w.screen, w.devicePixelRatio, w.visualViewport, w.outerWidth].join()"
        )
        .unwrap(),
        "500,40,1,false,true 5,6,7,8,9"
    );
}

/// HTML §4.8.5: every path that removes an iframe discards its browsing
/// context, so the window kept from it has no viewport and the iframe,
/// inserted again, has a new one, whether or not anything read it in
/// between. Chromium 153, an `<iframe width=500 height=40>` in a `div`
/// removed by each path and appended to the body again: the kept window's
/// `innerWidth` 0, `contentWindow` null while out, a new window of 500, the
/// kept one still 0, for every path here.
#[test]
fn every_removal_path_discards_the_frame() {
    let paths = [
        ("removeChild", "h.removeChild(f)"),
        ("innerHTML", "h.innerHTML = ''"),
        ("outerHTML", "h.outerHTML = '<p>x</p>'"),
        ("textContent", "h.textContent = ''"),
        ("replaceChildren", "h.replaceChildren()"),
        ("replaceWith", "f.replaceWith(document.createElement('b'))"),
        (
            "deleteContents",
            "{ const r = document.createRange(); r.selectNodeContents(h); r.deleteContents(); }",
        ),
        (
            "extractContents",
            "{ const r = document.createRange(); r.selectNodeContents(h); r.extractContents(); }",
        ),
        ("parentInnerHTML", "h.parentNode.innerHTML = ''"),
        (
            "adoptNode",
            "document.implementation.createHTMLDocument('').adoptNode(f)",
        ),
    ];
    for (name, remove) in paths {
        for look in [false, true] {
            let mut rt = runtime("<!doctype html><body></body>");
            let got = rt
                .eval::<String>(&format!(
                    "const outer = document.createElement('section'); document.body.append(outer);
                     const h = document.createElement('div'); outer.append(h);
                     const f = document.createElement('iframe'); f.width = 500; f.height = 40; h.append(f);
                     const w = f.contentWindow;
                     {remove};
                     const gone = w.innerWidth;
                     const out = {look} ? String(f.contentWindow) : 'null';
                     document.body.append(f);
                     [gone, out, f.contentWindow === w, f.contentWindow.innerWidth, w.innerWidth].join()"
                ))
                .unwrap();
            assert_eq!(got, "0,null,false,500,0", "{name}, read between: {look}");
        }
    }
}

/// A frame inside a removed frame loses its browsing context too
/// (Chromium 153: its kept window 0, `contentWindow` and `contentDocument`
/// null).
#[test]
fn a_frame_in_a_removed_frame_is_discarded_with_it() {
    let mut rt = runtime("<!doctype html><body></body>");
    assert_eq!(
        rt.eval::<String>(
            "const f = document.createElement('iframe'); document.body.append(f);
             const inner = f.contentDocument.createElement('iframe'); inner.width = 200;
             f.contentDocument.body.append(inner);
             const iw = inner.contentWindow;
             const before = [iw.innerWidth, inner.contentWindow === iw];
             f.remove();
             [before, iw.innerWidth, String(inner.contentWindow), String(inner.contentDocument)].join()"
        )
        .unwrap(),
        "200,true,0,null,null"
    );
}

/// The steps (`Document::list_steps`, a count of work, not a time) `work`
/// takes on a page with `frames` frames 21 levels deep, made first in another
/// element, so that the child lists `work` passes are the same length
/// whatever the frames. Frame work counts there too: every entry of the
/// document's frame table touched is a step (`src/frame_table.rs`).
fn steps_with_frames(frames: usize, work: &str) -> u64 {
    steps_with(frames, false, work)
}

/// [`steps_with_frames`], each frame's document listened to for
/// `visibilitychange` if `watched`.
fn steps_with(frames: usize, watched: bool, work: &str) -> u64 {
    let mut rt = runtime("<!doctype html><body><main></main><aside></aside></body>");
    rt.eval::<()>(&format!(
        "const main = document.querySelector('main');
         let x = ''; for (let i = 0; i < 20; i++) x = '<div>' + x + '</div>';
         for (let i = 0; i < {frames}; i++) {{
           const d = document.createElement('div'); d.innerHTML = x;
           let e = d; while (e.firstChild) e = e.firstChild;
           const f = document.createElement('iframe'); e.append(f); main.append(d);
           const fd = f.contentDocument;
           if ({watched}) fd.addEventListener('visibilitychange', () => {{}});
         }}"
    ))
    .unwrap();
    let before = rt.with_document(Document::list_steps).unwrap();
    rt.eval::<()>(&format!(
        "const aside = document.querySelector('aside'); {work}"
    ))
    .unwrap();
    rt.with_document(Document::list_steps).unwrap() - before
}

/// What a removal costs doesn't depend on the frames the page has (#218
/// review, D1): 1,000 unrelated elements appended and removed with 200
/// frames and with 2,000 take the same steps. Removal does no frame work, and
/// a walk of the page's frames at each removal (#218 before its review)
/// fails here by count, well inside the time limit of a debug build.
#[test]
fn removing_a_node_costs_the_same_whatever_the_frames() {
    let churn = "for (let i = 0; i < 1000; i++) { const p = document.createElement('p');
                   aside.append(p); p.remove(); }";
    let (few, many) = (
        steps_with_frames(200, churn),
        steps_with_frames(2000, churn),
    );
    assert_eq!(few, many, "200 frames: {few} steps, 2,000 frames: {many}");
}

/// What an insertion costs doesn't depend on the frames the page has
/// either (P2-DOM-24): single elements, a 1,000-node subtree inserted again
/// and again, and `innerHTML` take the same steps with one frame and with 200
/// as with none, which is what they took before frames had any insertion
/// work. An insertion discards the frames of the `<iframe>`s it connects in
/// the walk the script steps make anyway; a second walk of what is inserted,
/// while the page has a frame (#218 as merged), fails here by count. 200
/// frames, not 2,000: the count needs no more, and making 2,000 took most of
/// a debug build's time limit on CI's runner with the Raikiri feature.
#[test]
fn inserting_nodes_costs_the_same_whatever_the_frames() {
    let work = "for (let i = 0; i < 2000; i++) aside.append(document.createElement('p'));
                const sub = document.createElement('div');
                for (let i = 0; i < 111; i++) {
                  const d = document.createElement('div');
                  for (let j = 0; j < 8; j++) d.append(document.createElement('span'));
                  sub.append(d);
                }
                for (let i = 0; i < 20; i++) { aside.append(sub); sub.remove(); }
                for (let i = 0; i < 5; i++) aside.innerHTML = '<div><b></b></div>'.repeat(500);";
    let none = steps_with_frames(0, work);
    for frames in [1, 200] {
        let with = steps_with_frames(frames, work);
        assert_eq!(none, with, "no frame: {none} steps, {frames}: {with}");
    }
}

/// An `<iframe>` connected again costs one step for its frame, and no more
/// than that whatever else the page has (the entry it discards).
#[test]
fn connecting_an_iframe_again_touches_its_own_entry_only() {
    let again = "const f = document.createElement('iframe'); aside.append(f); f.contentDocument;
                 const d = document.createElement('div'); d.append(f);
                 for (let i = 0; i < 100; i++) { aside.append(d); d.remove(); }";
    let (one, many) = (steps_with_frames(1, again), steps_with_frames(200, again));
    assert_eq!(one, many, "1 frame: {one} steps, 200 frames: {many}");
}

/// Frames a script listens to for `visibilitychange` (P2-DOM-25) don't
/// make other removals and insertions cost more with more of them: with one
/// such frame and with 200, the same steps. A removal looks its own top node
/// up once (`Document::frames_leaving`); a check of the watched frames at
/// each removal fails here by count.
#[test]
fn listening_to_frames_costs_the_same_whatever_their_number() {
    let work = "for (let i = 0; i < 1000; i++) { const p = document.createElement('p');
                  aside.append(p); p.remove(); }
                const sub = document.createElement('div');
                for (let i = 0; i < 100; i++) sub.append(document.createElement('span'));
                for (let i = 0; i < 20; i++) { aside.append(sub); sub.remove(); }
                for (let i = 0; i < 5; i++) aside.innerHTML = '<div><b></b></div>'.repeat(100);";
    let (one, many) = (steps_with(1, true, work), steps_with(200, true, work));
    assert_eq!(one, many, "1 watched frame: {one} steps, 200: {many}");
}

/// Removing a watched frame walks its own way to the page, not the others':
/// a frame listened to, removed and connected again 100 times, costs the
/// same with one other watched frame and with 200.
#[test]
fn unloading_a_watched_frame_touches_its_own_way_only() {
    let again = "const f = document.createElement('iframe'); aside.append(f);
                 let n = 0;
                 for (let i = 0; i < 100; i++) {
                   f.contentDocument.addEventListener('visibilitychange', () => n++);
                   f.remove(); aside.append(f);
                 }
                 if (n !== 100) throw new Error(String(n));";
    let (one, many) = (steps_with(1, true, again), steps_with(200, true, again));
    assert_eq!(one, many, "1 watched frame: {one} steps, 200: {many}");
}

/// HTML "Page visibility", as Chromium 153's headless print has it: the
/// page and a frame in it are visible; a document with no browsing context
/// (`createHTMLDocument`, `DOMParser`) keeps its initial "hidden", and a removed
/// frame's document is hidden, as unloading leaves it. Both members are
/// enumerable, configurable getters on `Document.prototype` with no setter.
#[test]
fn the_page_and_its_frames_are_visible() {
    let mut rt = runtime("<!doctype html><body><iframe id=f></iframe></body>");
    assert_eq!(
        rt.eval::<String>(
            "const f = document.getElementById('f'), fd = f.contentDocument;
             const v = (d) => [d.hidden, d.visibilityState].join(' ');
             const out = [v(document), v(fd), v(document.implementation.createHTMLDocument('')),
               v(new DOMParser().parseFromString('<p>', 'text/html'))];
             f.remove();
             out.push(v(fd));
             for (const n of ['hidden', 'visibilityState']) {
               const d = Object.getOwnPropertyDescriptor(Document.prototype, n);
               // Not `d.get.name`: getters are named '' (P2-DOM-22).
               out.push([typeof d.get, d.set, d.enumerable, d.configurable].join(' '));
             }
             out.join('|')"
        )
        .unwrap(),
        "false visible|false visible|true hidden|true hidden|true hidden|\
         function  true true|function  true true"
    );
}

/// What bounds the frames a page makes: each `contentDocument` read of a
/// connected iframe makes a document whose nodes count against the page's
/// node limit until the render ends (a discarded frame's too), so making and
/// dropping frames for ever ends in `NodeLimit`, not a crash or a hang.
#[test]
fn frames_made_for_ever_end_in_a_typed_error() {
    // A small node limit, so that the bound is reached well inside the time
    // limit on a loaded machine.
    let small = surimono_dom::DomLimits {
        max_nodes: 5_000,
        ..surimono_dom::DomLimits::default()
    };
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.load(Document::parse_with_limits("<!doctype html><body></body>", small).unwrap());
    let e = rt
        .eval::<()>(
            "for (;;) { const f = document.createElement('iframe'); document.body.append(f);
               f.contentDocument; f.remove(); }",
        )
        .unwrap_err();
    assert!(
        matches!(
            e,
            DomError::NodeLimit { .. }
                | DomError::Sandbox(surimono_core::SandboxError::MemoryLimit)
        ),
        "{e:?}"
    );
}
