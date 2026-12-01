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
    // CSSOM View §7: the root element, and the body element in quirks mode.
    // Chromium 153 in quirks mode: both are the viewport's.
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
    let mut rt = runtime("<html><body><p>quirks</p></body></html>");
    rt.set_window_size(WindowSize::new(800, 600).unwrap());
    assert_eq!(
        rt.eval::<String>(
            "[document.compatMode, document.body.clientWidth, document.body.clientHeight,
              document.documentElement.clientWidth, document.documentElement.clientHeight].join()"
        )
        .unwrap(),
        "BackCompat,800,600,800,600"
    );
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
    // Screen object of its own, matchMedia at the frame's size and the
    // frame's root at it too. `c`'s percentage is a gap (window.rs).
    assert_eq!(
        rt.eval::<String>(
            "[...document.querySelectorAll('iframe')].map(f => { const w = f.contentWindow;
               return [f.id, w.innerWidth, w.innerHeight, w.outerWidth, w.outerHeight,
                 w.screen.width, w.screen === screen, w.screen === w.screen, w.devicePixelRatio,
                 w.matchMedia('(width: ' + w.innerWidth + 'px)').matches,
                 w.matchMedia('(width: 800px)').matches,
                 w.document.documentElement.clientWidth].join(); }).join(' ')"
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
