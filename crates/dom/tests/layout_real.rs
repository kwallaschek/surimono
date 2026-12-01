//! The E3-00 prototype: `getBoundingClientRect`, `offsetWidth` and
//! `offsetHeight` answered from a real layout under the internal
//! `LayoutPolicy::Real`, by each engine behind the seam: Blitz, and with the
//! `raikiri` feature Raikiri (E3-R1). Every test runs once per engine, with
//! the same expectation; a gap one engine has is a test of its own, ignored
//! for that engine.
//!
//! Expected numbers come from outside this crate: CSS 2.1's box model
//! arithmetic for boxes with fixed sizes (§8.1 box dimensions, §10.3.3 and
//! §10.6.3 for block-level boxes in normal flow, §9.4.1 for their stacking),
//! CSSOM View §6.1 and §7 for which box a member reports, and Chromium
//! 153's measurement of the fixture fonts in
//! `crates/gfx/tests/data/chrome_measure_text.json` for text.
//!
//! Every layout here runs on one thread that lives as long as the process
//! (`on_layout_thread`), as `crates/gfx/tests/fulgur_layout.rs` does and as
//! the facade's page thread is: the style engine keeps a little per-thread
//! state for as long as the thread lives.

mod common;

use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::thread;

use blitz_dom::FontContext;
use common::limits;
use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
use surimono_dom::{
    Document, DomLimits, DomRuntime, LayoutEngine, LayoutPolicy, LayoutRefusal, LayoutRefusals,
    LayoutSetup,
};

type Job = Box<dyn FnOnce() + Send>;

/// The page thread's stack in the facade: `Limits::stack_bytes` and 8 MiB
/// (`crates/surimono/src/page.rs`).
const STACK: usize = 8 * 1024 * 1024 + 512 * 1024;

/// Runs `f` on the one layout thread and returns its result; a panic in `f`
/// is raised again here.
fn on_layout_thread<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
    static WORKER: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        thread::Builder::new()
            .name("layout".into())
            .stack_size(STACK)
            .spawn(move || {
                for job in rx {
                    job();
                }
            })
            .expect("spawn the layout thread");
        Mutex::new(tx)
    });
    let (done_tx, done_rx) = mpsc::channel();
    let job: Job = Box::new(move || {
        let _ = done_tx.send(panic::catch_unwind(AssertUnwindSafe(f)));
    });
    worker
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .send(job)
        .expect("the layout thread is alive");
    match done_rx.recv().expect("the layout thread answers") {
        Ok(r) => r,
        Err(p) => panic::resume_unwind(p),
    }
}

fn font_file(name: &str) -> Vec<u8> {
    let path = format!("{}/../../fixtures/fonts/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The fixture fonts and nothing else: no system fonts.
fn fonts() -> FontContext {
    let mut ctx = FontContext {
        collection: Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        }),
        source_cache: SourceCache::new(Default::default()),
    };
    for name in ["NotoSans-Regular.ttf", "NotoSans-Bold.ttf"] {
        let blob: Blob<u8> = font_file(name).into();
        ctx.collection.register_fonts(blob, None);
    }
    ctx
}

/// The engines behind the seam in this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    Blitz,
    #[cfg(feature = "raikiri")]
    Raikiri,
}

const ENGINES: &[Which] = &[
    Which::Blitz,
    #[cfg(feature = "raikiri")]
    Which::Raikiri,
];

/// An 800 by 600 viewport: for Raikiri a page of that size with no margins,
/// as Chrome's window is in the probes.
fn setup(which: Which) -> LayoutSetup {
    let engine = match which {
        Which::Blitz => LayoutEngine::Blitz(Box::new(fonts())),
        #[cfg(feature = "raikiri")]
        Which::Raikiri => LayoutEngine::Raikiri(
            surimono_dom::RaikiriSetup::new([
                ("Noto Sans", font_file("NotoSans-Regular.ttf")),
                ("Noto Sans", font_file("NotoSans-Bold.ttf")),
            ])
            .expect("the fixture fonts make a font set"),
        ),
    };
    LayoutSetup { engine }
}

fn runtime_with(which: Which, html: &str, limits_dom: DomLimits) -> DomRuntime {
    let mut rt = DomRuntime::new(limits()).unwrap();
    rt.set_layout_policy(LayoutPolicy::Real);
    // Chrome's window in the probes.
    rt.set_window_size(surimono_dom::WindowSize::new(800, 600).unwrap());
    rt.set_layout_setup(setup(which));
    rt.load(Document::parse_with_limits(html, limits_dom).unwrap());
    rt
}

fn runtime(which: Which, html: &str) -> DomRuntime {
    runtime_with(which, html, DomLimits::default())
}

/// `x,y,width,height` of the element with id `id`. A `var`, so that one
/// runtime can take it in several scripts.
const RECT: &str = "var rect = (id) => { const r = document.getElementById(id).getBoundingClientRect(); \
     return [r.x, r.y, r.width, r.height].join(); };";

const BOXES: &str = "<!doctype html><html><head><style>\
    body { margin: 0 }\
    #a { width: 200px; height: 50px; margin: 10px 0 0 20px; padding: 5px; border: 1px solid black }\
    #b { width: 50%; height: 30px }\
    #c { display: none; width: 10px; height: 10px }\
    </style></head><body><div id=a></div><div id=b></div>\
    <div id=c><p id=d>x</p></div></body></html>";

#[test]
fn block_boxes_with_fixed_sizes_follow_css_2_box_arithmetic() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let got: String = on_layout_thread(move || {
            let mut rt = runtime(which, BOXES);
            rt.eval(&format!(
                "{RECT} const a = document.getElementById('a'), b = document.getElementById('b');
                 [rect('a'), rect('b'), a.offsetWidth, a.offsetHeight, b.offsetWidth, b.offsetHeight,
                  a.getBoundingClientRect() instanceof DOMRect].join(' ')"
            ))
            .unwrap()
        });
        // #a: border box 200 + 2*5 + 2*1 = 212 wide and 50 + 2*5 + 2*1 = 62 high
        // (CSS 2.1 §8.1), at its margins' 20 and 10 from the viewport's corner.
        // #b: 50% of the 800px containing block (§10.3.3), below #a's border
        // box at 10 + 62 = 72 (§9.4.1; #a has no bottom margin).
        assert_eq!(got, "20,10,212,62 0,72,400,30 212 62 400 30 true");
    }
}

#[test]
fn an_element_with_no_box_answers_zeros() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let got: String = on_layout_thread(move || {
            let mut rt = runtime(which, BOXES);
            rt.eval(&format!(
                "{RECT} const loose = document.createElement('div');
                 loose.style.cssText = 'width: 30px; height: 30px';
                 const c = document.getElementById('c');
                 [rect('c'), rect('d'), c.offsetWidth, c.offsetHeight,
                  [loose.getBoundingClientRect().width, loose.offsetWidth].join()].join(' ')"
            ))
            .unwrap()
        });
        // CSSOM View §6.1: no layout box, so a rectangle of zeros; §7: offsetWidth 0.
        // `display: none` (#c), a descendant of it (#d), and an element outside the document.
        assert_eq!(got, "0,0,0,0 0,0,0,0 0 0 0,0");
    }
}

#[test]
fn positioned_boxes_table_cells_and_fallback_content() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let got: String = on_layout_thread(move || {
            let mut rt = runtime(
                which,
                "<!doctype html><html><body style=\"margin:0\">\
                 <div style=\"position:relative;margin:30px;height:40px\">\
                 <div id=p style=\"position:absolute;left:5px;top:6px;width:7px;height:8px\"></div></div>\
                 <table style=\"border-spacing:0\"><tr><td style=\"padding:0;width:40px;height:20px\"></td>\
                 <td id=c style=\"padding:0;width:60px;height:20px\"></td></tr></table>\
                 <canvas id=v style=\"display:block;width:50px;height:20px\"><b id=f>no canvas</b></canvas>\
                 </body></html>",
            );
            rt.eval(&format!(
                "{RECT} [rect('p'), rect('c'), rect('v').split(',').slice(2).join(), rect('f')].join(' ')"
            ))
            .unwrap()
        });
        // #p: its containing block is the padding box of the positioned div, at
        // its 30px margins; `left` and `top` are from there (CSS 2.1 §10.1, §9.3.2).
        // #c: the second cell starts where the first, 40px wide, ends, in a table
        // below the div and its margins, 30 + 40 + 30 (§17.5).
        // #v: sized by CSS here (see the ignored test below for its attributes);
        // its children are fallback content with no boxes (HTML §4.12.5).
        assert_eq!(got, "35,36,7,8 40,100,60,20 50,20 0,0,0,0");
    }
}

/// `x,y,width,height` of a span in running text, then its `getClientRects`
/// count, `offsetWidth` and `offsetHeight`.
fn inline_span(which: Which) -> Vec<f64> {
    let got: String = on_layout_thread(move || {
        let mut rt = runtime(
            which,
            "<!doctype html><html><body style=\"margin:0\">\
             <p style=\"margin:0;font:12px 'Noto Sans';line-height:20px\">a <span id=s>span</span></p>\
             </body></html>",
        );
        rt.eval(
            "const s = document.getElementById('s'), r = s.getBoundingClientRect();
             [r.x, r.y, r.width, r.height, s.getClientRects().length, s.offsetWidth, s.offsetHeight].join()",
        )
        .unwrap()
    });
    got.split(',').map(|v| v.parse().unwrap()).collect()
}

/// Chromium 153.0.8010.12, the page of [`inline_span`] with
/// fixtures/fonts/NotoSans-Regular.ttf as 'Noto Sans' in an 800 by 600 window
/// (measured 11 Nov 2026 with Playwright): CSSOM View §6.1 gives an inline
/// box the union of its line boxes' fragments, to the right of "a " and as
/// high as the font's box.
const CHROME_SPAN: [f64; 7] = [9.859375, 1.0, 27.28125, 17.0, 1.0, 27.0, 17.0];

/// A gap, kept with the expectation it fails: an inline element in running
/// text has no box of its own in Blitz's layout, so the prototype answers
/// zeros for it (DESIGN.md, "What blitz-dom 0.2.4 can't answer"). The Blitz
/// engine gets no more work (DECISIONS 2026-11-14).
#[test]
#[ignore = "gap: Blitz gives an inline element no box of its own"]
fn an_inline_element_has_the_rectangle_of_its_text() {
    assert_eq!(inline_span(Which::Blitz), CHROME_SPAN);
}

/// Raikiri gives a span the union of its line fragments. Chrome snaps
/// baselines to whole pixels and Raikiri doesn't, so its inline boxes sit up
/// to half a pixel lower (crates/dom/RAIKIRI.md section 6); `offsetWidth`
/// and `offsetHeight` round alike.
#[cfg(feature = "raikiri")]
#[test]
fn raikiri_gives_an_inline_element_the_rectangle_of_its_text() {
    let got = inline_span(Which::Raikiri);
    for i in [0, 1, 2, 3] {
        assert!((got[i] - CHROME_SPAN[i]).abs() <= 0.5, "{got:?}");
    }
    assert_eq!(got[5..], CHROME_SPAN[5..], "{got:?}");
}

/// A gap: `getClientRects` is still the empty list for every element
/// (E3-R2 reads them from Raikiri's line fragments).
#[cfg(feature = "raikiri")]
#[test]
#[ignore = "gap: getClientRects is E3-R2"]
fn raikiri_gives_an_inline_element_its_line_rectangles() {
    assert_eq!(inline_span(Which::Raikiri)[4], CHROME_SPAN[4]);
}

/// A gap, kept with the expectation it fails: neither engine sizes a
/// block-level canvas by its attributes (Blitz 800 by 0, Raikiri 800 by
/// 320, crates/dom/RAIKIRI.md section 6), and Blitz makes no box for an
/// inline one. DESIGN.md, "What blitz-dom 0.2.4 can't answer", has the way
/// out, a UA rule per size the mirror copies.
#[test]
#[ignore = "gap: no engine sizes a block canvas by its width and height attributes"]
fn a_canvas_has_the_size_of_its_attributes() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let got: String = on_layout_thread(move || {
            let mut rt = runtime(
                which,
                "<!doctype html><html><body style=\"margin:0\">\
                 <canvas id=v width=50 height=20 style=\"display:block\"></canvas>\
                 <canvas id=w width=50 height=20></canvas><canvas id=d></canvas></body></html>",
            );
            rt.eval(&format!(
                "{RECT} ['v', 'w', 'd'].map((id) => rect(id).split(',').slice(2).join()).join(' ')"
            ))
            .unwrap()
        });
        // HTML §4.12.5: a canvas's natural dimensions are its bitmap's, which
        // `width` and `height` give, 300 by 150 without them.
        assert_eq!(got, "50,20 50,20 300,150");
    }
}

#[test]
fn text_is_measured_with_the_fonts_given() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let got: String = on_layout_thread(move || {
            let mut rt = runtime(
                which,
                "<!doctype html><html><body style=\"margin:0\">\
                 <span id=t style=\"display:inline-block;white-space:pre;\
                 font:12px 'Noto Sans';line-height:20px\">Hello, world</span></body></html>",
            );
            rt.eval(&format!("{RECT} rect('t')")).unwrap()
        });
        let n: Vec<f64> = got.split(',').map(|v| v.parse().unwrap()).collect();
        // Chromium 153 measures this text in this font at 67.5725px
        // (crates/gfx/tests/data/chrome_measure_text.json, the first case). An
        // inline-block shrinks to fit its text (CSS 2.1 §10.3.9); Blitz rounds
        // that width up to a whole pixel, so the box is at most one pixel wider.
        let chrome = 67.572_494_506_835_94;
        assert!(n[2] >= chrome && n[2] < chrome + 1.0, "width {}", n[2]);
        // One line box of `line-height: 20px` (CSS 2.1 §10.8.1).
        assert_eq!((n[0], n[3]), (0.0, 20.0), "{got}");
        // The line also holds the strut of `body`'s own font (16px Noto Sans
        // here), below whose baseline the box's baseline can't sit, so the
        // box is 3 px down in Chromium 153: tests/data/chrome-layout/
        // text.chrome.json, #t, this span in a parent of that font.
        match which {
            // A gap Blitz keeps (DECISIONS 2026-11-14): the box at the top.
            Which::Blitz => assert_eq!(n[1], 0.0, "{got}"),
            // Within the half pixel of an inline box (RAIKIRI.md section 9).
            #[cfg(feature = "raikiri")]
            Which::Raikiri => assert!((n[1] - 3.0).abs() <= 0.5, "{got}"),
        }
    }
}

#[test]
fn text_wraps_at_the_box_width() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let got: String = on_layout_thread(move || {
            let mut rt = runtime(
                which,
                "<!doctype html><html><body style=\"margin:0\">\
                 <p id=n style=\"margin:0;width:100px;font:12px 'Noto Sans';line-height:20px\">\
                 Hello, world Hello, world</p>\
                 <p id=w style=\"margin:0;width:200px;font:12px 'Noto Sans';line-height:20px\">\
                 Hello, world Hello, world</p></body></html>",
            );
            rt.eval(&format!("{RECT} rect('n') + ' ' + rect('w')"))
                .unwrap()
        });
        // "Hello, world" is 67.57px in this font (Chromium 153,
        // chrome_measure_text.json), so two of them and a space are over 135px:
        // too long for one 100px line and short enough for two, and they fit one
        // 200px line. Each line box is `line-height` high (CSS 2.1 §10.8), and
        // the second paragraph starts under the first (§9.4.1).
        assert_eq!(got, "0,0,100,40 0,40,200,20");
    }
}

#[test]
fn layout_runs_when_asked_and_again_only_after_a_change() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let (got, counts): (String, Vec<u64>) = on_layout_thread(move || {
            let mut rt = runtime(which, BOXES);
            let mut counts = vec![rt.layouts_run()];
            let mut out = Vec::new();
            let mut step = |rt: &mut DomRuntime, script: &str| {
                let s: String = rt.eval(&format!("{RECT} {script}")).unwrap();
                out.push(s);
                counts.push(rt.layouts_run());
            };
            // No query, no layout.
            step(&mut rt, "document.getElementById('a').id");
            // Two queries, one layout.
            step(&mut rt, "rect('a') + ' ' + rect('b')");
            // Reads don't make it stale.
            step(
                &mut rt,
                "document.getElementById('a').getAttribute('id') + rect('a')",
            );
            // A style attribute: 100 + 2*5 + 2*1 wide; #b moves up with #a's height.
            step(
                &mut rt,
                "document.getElementById('a').style.height = '20px';
                 document.getElementById('a').style.width = '100px'; rect('a') + ' ' + rect('b')",
            );
            // A class a sheet's rule selects, the rule added through the CSSOM.
            step(
                &mut rt,
                "document.querySelector('style').sheet.insertRule('.wide { width: 300px !important }', 4);
                 rect('b')",
            );
            step(
                &mut rt,
                "document.getElementById('b').className = 'wide'; rect('b')",
            );
            // The tree: a 40px block before #a pushes both down.
            step(
                &mut rt,
                "const n = document.createElement('div'); n.style.height = '40px';
                 document.body.insertBefore(n, document.body.firstChild); rect('a') + ' ' + rect('b')",
            );
            // A sheet's text.
            step(
                &mut rt,
                "document.querySelector('style').textContent = 'body { margin: 0 } #b { height: 7px }';
                 rect('b')",
            );
            (out.join(" | "), counts)
        });
        assert_eq!(
            got,
            "a | 20,10,212,62 0,72,400,30 | a20,10,212,62 | 20,10,112,32 0,42,400,30 | \
             0,42,400,30 | 0,42,300,30 | 20,50,112,32 0,82,300,30 | 0,60,800,7"
        );
        assert_eq!(counts, [0, 0, 1, 1, 2, 3, 4, 5, 6]);
    }
}

#[test]
fn text_changes_make_the_layout_stale() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let got: String = on_layout_thread(move || {
            let mut rt = runtime(
                which,
                "<!doctype html><html><body style=\"margin:0\">\
                 <span id=t style=\"display:inline-block;white-space:pre;\
                 font:12px 'Noto Sans';line-height:20px\">Hello, world</span></body></html>",
            );
            rt.eval(
                "const t = document.getElementById('t');
                 const before = t.getBoundingClientRect().width;
                 t.firstChild.data = 'Hello, world Hello, world';
                 const after = t.getBoundingClientRect().width;
                 t.firstChild.data = 'Hello, world';
                 [after > before * 1.9, t.getBoundingClientRect().width === before].join()",
            )
            .unwrap()
        });
        // Twice the text is about twice as wide (a space more); the same text
        // again is as wide as it was.
        assert_eq!(got, "true,true");
    }
}

#[test]
fn the_same_page_gives_the_same_numbers_twice() {
    let page = "<!doctype html><html><head><style>body { margin: 8px; font: 14px 'Noto Sans' }\
        .row { display: flex; gap: 7px } .row > div { flex: 1; padding: 3px }\
        table { border-collapse: collapse } td { padding: 2px 5px }</style></head><body>\
        <h1 id=h>Quarterly report</h1><p id=p>The quick brown fox jumps over the lazy dog, \
        and then does it again to fill a second line of this paragraph for the test.</p>\
        <div class=row id=r><div id=r1>one</div><div id=r2>two two</div><div id=r3>three</div></div>\
        <table id=t><tr><td id=c1>Revenue</td><td id=c2>1,234</td></tr></table></body></html>";
    let run = move |which: Which| {
        on_layout_thread(move || {
            let mut rt = runtime(which, page);
            let first: String = rt
                .eval(&format!(
                    "{RECT} var all = () => ['h','p','r','r1','r2','r3','t','c1','c2'].map(rect).join(' '); all()"
                ))
                .unwrap();
            // A change and its undoing lay out again, from nothing.
            let again: String = rt
                .eval(&format!(
                    "{RECT} var all = () => ['h','p','r','r1','r2','r3','t','c1','c2'].map(rect).join(' ');
                     document.body.className = 'x'; all(); document.body.className = ''; all()"
                ))
                .unwrap();
            assert_eq!(rt.layouts_run(), 3);
            (first, again)
        })
    };
    for &which in ENGINES {
        let (first, again) = run(which);
        let (second, _) = run(which);
        // For a look across processes: run twice with `--nocapture` and
        // compare; `layout_raikiri.rs`'s tests compare across processes.
        println!("numbers ({which:?}): {first}");
        assert_eq!(first, again, "{which:?}");
        assert_eq!(first, second, "{which:?}");
        // Something was laid out: nine boxes, none of them empty.
        assert_eq!(first.split(' ').count(), 9);
        assert!(!first.contains(",0,") && !first.ends_with(",0"), "{first}");
    }
}

#[test]
fn zeros_stays_the_default_and_real_needs_a_setup() {
    let got: (String, String, u64) = on_layout_thread(|| {
        let mut plain = DomRuntime::new(limits()).unwrap();
        plain.load(Document::parse(BOXES).unwrap());
        let zeros: String = plain
            .eval(&format!(
                "{RECT} rect('a') + ' ' + document.getElementById('a').offsetWidth"
            ))
            .unwrap();
        let mut bare = DomRuntime::new(limits()).unwrap();
        bare.set_layout_policy(LayoutPolicy::Real);
        bare.load(Document::parse(BOXES).unwrap());
        let unset: String = bare
            .eval(&format!(
                "{RECT} rect('a') + ' ' + document.getElementById('a').offsetWidth"
            ))
            .unwrap();
        (zeros, unset, plain.layouts_run() + bare.layouts_run())
    });
    assert_eq!(got, ("0,0,0,0 0".to_owned(), "0,0,0,0 0".to_owned(), 0));
}

#[test]
fn a_list_is_laid_out_whatever_its_start() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let got: String = on_layout_thread(move || {
            let mut rt = runtime(
                which,
                "<!doctype html><html><body style=\"margin:0\">\
                 <ol start=0 style=\"margin:0;padding:0\"><li id=a style=\"width:40px;height:10px\"></li></ol>\
                 <ol start=7 reversed style=\"margin:0;padding:0\">\
                 <li style=\"height:10px\"></li><li id=b style=\"width:30px;height:10px\"></li></ol>\
                 <ol start=-3 style=\"margin:0;padding:0\"><li id=c style=\"width:20px;height:10px\"></li></ol>\
                 </body></html>",
            );
            rt.eval(&format!(
                "{RECT} [rect('a'), rect('b'), rect('c')].join(' ')"
            ))
            .unwrap()
        });
        // List items are block boxes of the sizes given, one under the other
        // (CSS 2.1 §12.5, §9.4.1); `start` changes the markers' numbers, and a
        // marker is outside its item's principal box.
        assert_eq!(got, "0,0,40,10 0,20,30,10 0,30,20,10");
    }
}

const SMALL: &str = "<div id=a style=\"width:5px;height:5px\"></div>";

/// `x,y,width,height` of the 5 by 5 box in a page with `head` in its head and
/// `body` after the box, how many layouts ran, and how many were refused and
/// why.
fn small_box(which: Which, head: String, body: String) -> (String, u64, LayoutRefusals) {
    on_layout_thread(move || {
        let mut rt = runtime(
            which,
            &format!(
                "<!doctype html><html><head>{head}</head><body style=\"margin:0\">{SMALL}{body}</body></html>"
            ),
        );
        let rect: String = rt.eval(&format!("{RECT} rect('a')")).unwrap();
        (rect, rt.layouts_run(), rt.layout_refusals())
    })
}

/// No box, no layout, and one refusal the caller can see.
const NOT_LAID_OUT: (&str, u64, u64) = ("0,0,0,0", 0, 1);
const LAID_OUT: (&str, u64, u64) = ("0,0,5,5", 1, 0);

fn outcome(got: &(String, u64, LayoutRefusals)) -> (&str, u64, u64) {
    (got.0.as_str(), got.1, got.2.total())
}

/// The one reason a page was refused for.
fn refused_for(got: &(String, u64, LayoutRefusals)) -> Option<LayoutRefusal> {
    assert!(got.2.total() <= 1, "{got:?}");
    REASONS.iter().copied().find(|&r| got.2.count(r) == 1)
}

const REASONS: [LayoutRefusal; 8] = [
    LayoutRefusal::Nodes,
    LayoutRefusal::Text,
    LayoutRefusal::Attributes,
    LayoutRefusal::Sheets,
    LayoutRefusal::TooFar,
    LayoutRefusal::AboveTop,
    LayoutRefusal::EngineBound,
    LayoutRefusal::Cost,
];

/// A layout can't be stopped once started, so a page with more than one
/// layout may take is not laid out and answers as with no box. The bounds
/// are in `src/layout_blitz.rs` (bytes) and `src/sheet_screen.rs` (shape).
#[test]
fn a_page_over_the_layout_bounds_is_not_laid_out() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let style = |css: String| format!("<style>{css}</style>");
        // More than 256 KiB of text that can be rendered.
        let words = format!("<p>{}</p>", "word ".repeat((256 << 10) / 5 + 1));
        assert_eq!(
            outcome(&small_box(which, String::new(), words)),
            NOT_LAID_OUT
        );
        // More than 1 MiB of sheets.
        let rules = "b { color: red }\n".repeat((1 << 20) / 17 + 1);
        assert_eq!(
            outcome(&small_box(which, style(rules), String::new())),
            NOT_LAID_OUT
        );
        // More than 8 MiB of attributes.
        let attributes = format!(
            "<i {}></i>",
            (0..4_000)
                .map(|i| format!("a{i}=\"{}\" ", "x".repeat(2_000)))
                .collect::<String>()
        )
        .repeat(2);
        assert_eq!(
            outcome(&small_box(which, String::new(), attributes)),
            NOT_LAID_OUT
        );
        // A sheet nested deeper than 32 is not laid out, whatever nests: rules,
        // parentheses or selector functions.
        for (open, close) in [("b{", "}"), ("(", ")"), (":is(", ")")] {
            let nested = |n: usize| style(format!("{}b{}{{}}", open.repeat(n), close.repeat(n)));
            assert_eq!(
                outcome(&small_box(which, nested(32), String::new())),
                LAID_OUT,
                "{open}"
            );
            assert_eq!(
                outcome(&small_box(which, nested(33), String::new())),
                NOT_LAID_OUT,
                "{open}"
            );
        }
        // A block of more than 4,096 declarations.
        let block = |n: usize| style(format!("b {{ {} }}", "--x:1;".repeat(n)));
        assert_eq!(
            outcome(&small_box(which, block(4_000), String::new())),
            LAID_OUT
        );
        assert_eq!(
            outcome(&small_box(which, block(4_096), String::new())),
            NOT_LAID_OUT
        );
        // A selector of more than 64 combinators.
        let selector = |n: usize| style(format!("b{} {{}}", " b".repeat(n)));
        assert_eq!(
            outcome(&small_box(which, selector(64), String::new())),
            LAID_OUT
        );
        assert_eq!(
            outcome(&small_box(which, selector(65), String::new())),
            NOT_LAID_OUT
        );
        // Custom properties naming each other more than 64 deep, in a sheet and
        // in a style attribute.
        let chain = |n: usize| {
            (0..n)
                .map(|i| format!("--p{i}: var(--p{});", i + 1))
                .collect::<String>()
        };
        assert_eq!(
            outcome(&small_box(
                which,
                style(format!("b {{ {} }}", chain(64))),
                String::new()
            )),
            LAID_OUT
        );
        assert_eq!(
            outcome(&small_box(
                which,
                style(format!("b {{ {} }}", chain(65))),
                String::new()
            )),
            NOT_LAID_OUT
        );
        let attribute = format!("<i style=\"{}\"></i>", chain(65));
        assert_eq!(
            outcome(&small_box(which, String::new(), attribute)),
            NOT_LAID_OUT
        );
    }
}

/// A refused page answers as with no box, as a browser's element with no box
/// does, and says why to the caller: a refusal is counted by reason
/// (`DomRuntime::layout_refusals`, `PageReport::layout_refusals`), so that it
/// can't be mistaken for boxes that are really empty. A refused layout is
/// counted once, however many queries it answers.
#[test]
fn a_refused_page_says_why() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let style = |css: String| format!("<style>{css}</style>");
        let words = format!("<p>{}</p>", "word ".repeat((256 << 10) / 5 + 1));
        let got = small_box(which, String::new(), words);
        assert_eq!(refused_for(&got), Some(LayoutRefusal::Text), "{got:?}");
        let rules = "b { color: red }\n".repeat((1 << 20) / 17 + 1);
        let got = small_box(which, style(rules), String::new());
        assert_eq!(refused_for(&got), Some(LayoutRefusal::Sheets), "{got:?}");
        let nested = style(format!("{}b{}{{}}", "(".repeat(33), ")".repeat(33)));
        let got = small_box(which, nested, String::new());
        assert_eq!(refused_for(&got), Some(LayoutRefusal::Sheets), "{got:?}");
        // The style shape bounds are one screen, for sheets and style
        // attributes alike.
        let chain = format!(
            "<i style=\"{}\"></i>",
            (0..65)
                .map(|i| format!("--p{i}: var(--p{});", i + 1))
                .collect::<String>()
        );
        let got = small_box(which, String::new(), chain);
        assert_eq!(refused_for(&got), Some(LayoutRefusal::Sheets), "{got:?}");
        let attributes = format!(
            "<i {}></i>",
            (0..4_000)
                .map(|i| format!("a{i}=\"{}\" ", "x".repeat(2_000)))
                .collect::<String>()
        )
        .repeat(2);
        let got = small_box(which, String::new(), attributes);
        assert_eq!(
            refused_for(&got),
            Some(LayoutRefusal::Attributes),
            "{got:?}"
        );
        let got = small_box(which, String::new(), String::new());
        assert_eq!(refused_for(&got), None, "{got:?}");
    }
    #[cfg(feature = "raikiri")]
    {
        let raikiri = |body: &str| small_box(Which::Raikiri, String::new(), body.to_owned());
        for (body, why) in [
            ("<p></p>".repeat(20_000), LayoutRefusal::Nodes),
            (
                "<div style=\"height:17000000px\"></div>".to_owned(),
                LayoutRefusal::TooFar,
            ),
            (
                "<div style=\"margin-top:-20000000px;height:5px\"></div>".to_owned(),
                LayoutRefusal::TooFar,
            ),
            (
                "<div style=\"position:absolute;top:-131073px;height:30px\"></div>".to_owned(),
                LayoutRefusal::AboveTop,
            ),
            // Deeper than Raikiri's 256 levels of boxes.
            (
                format!("{}x{}", "<div>".repeat(300), "</div>".repeat(300)),
                LayoutRefusal::EngineBound,
            ),
        ] {
            let got = raikiri(&body);
            assert_eq!(refused_for(&got), Some(why), "{why:?}: {got:?}");
        }
        // The cost estimate: every box costs 3 to the power of the boxes
        // sized by their content above it, and a page over 2,097,152 is not
        // laid out. 1,000 paragraphs under 6 such boxes (729,000) are; under 7
        // (2,187,000) not; in a `display: none` subtree they cost nothing.
        let nested = |levels: usize, hidden: bool| {
            format!(
                "<div style=\"display:{}\">{}{}{}</div>",
                if hidden { "none" } else { "block" },
                "<div style=\"display:inline-block;width:max-content\">".repeat(levels),
                "<p>x</p>".repeat(500),
                "</div>".repeat(levels)
            )
        };
        assert_eq!(outcome(&raikiri(&nested(6, false))), LAID_OUT);
        let got = raikiri(&nested(7, false));
        assert_eq!(refused_for(&got), Some(LayoutRefusal::Cost), "{got:?}");
        assert_eq!(outcome(&raikiri(&nested(12, true))), LAID_OUT);
        // Counted once a layout, and in the page's report.
        let html = format!(
            "<!doctype html><html><body>{}<script>\
             for (let i = 0; i < 5; i++) document.body.firstChild.getBoundingClientRect();\
             </script></body></html>",
            "<p></p>".repeat(20_000)
        );
        let report = on_layout_thread(move || {
            let mut rt = runtime(Which::Raikiri, &html);
            rt.run_page(&surimono_core::SettleOptions::default(), |_| None)
                .unwrap()
        });
        assert_eq!(report.layout_refusals.count(LayoutRefusal::Nodes), 1);
        assert_eq!(report.layout_refusals.total(), 1);
    }
}

/// What can't be rendered doesn't count as text: a page with an inlined
/// library is the kind of page layout is for. Long attribute values are
/// copied in part, and count in part.
#[test]
fn unrendered_text_and_long_attributes_dont_stop_a_layout() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let source = format!("var x = '{}';", "word ".repeat((300 << 10) / 5));
        for unrendered in [
            format!("<script type=\"text/plain\">{source}</script>"),
            format!("<title>{source}</title>"),
            format!("<noscript>{source}</noscript>"),
            format!("<style>/* {source} */</style>"),
        ] {
            assert_eq!(
                outcome(&small_box(which, unrendered.clone(), String::new())),
                LAID_OUT,
                "{}",
                &unrendered[..12]
            );
        }
        let script = format!("<script type=\"text/plain\">{source}</script>");
        assert_eq!(outcome(&small_box(which, String::new(), script)), LAID_OUT);
        let data = format!(
            "<img src=\"data:image/png;base64,{}\"><i data-x=\"{}\"></i>",
            "A".repeat(300 << 10),
            "é".repeat(200 << 10)
        );
        assert_eq!(outcome(&small_box(which, String::new(), data)), LAID_OUT);
        // A long class list is whole: the last of its 300 classes still matches.
        let classes: String = (0..300).map(|i| format!("class-number-{i} ")).collect();
        let got: String = on_layout_thread(move || {
            let mut rt = runtime(
                which,
                &format!(
                    "<!doctype html><html><head><style>.class-number-299 {{ width: 9px; height: 9px }}</style></head>\
                 <body style=\"margin:0\"><div id=a class=\"{classes}\"></div></body></html>"
                ),
            );
            rt.eval(&format!("{RECT} rect('a')")).unwrap()
        });
        assert_eq!(got, "0,0,9,9");
    }
}

/// What blitz-dom's own document behaviour does with these is in DESIGN.md
/// ("Staying out of blitz-dom's document behaviour"): the layout's copy must
/// not walk into any of it.
#[test]
fn urls_and_imports_the_page_carries_are_never_followed() {
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let got: String = on_layout_thread(move || {
            let mut rt = runtime(
                which,
                "<!doctype html><html><head><link rel=stylesheet href=\"a.css\">\
                 <style>@import \"http://[\"; @import url(b.css); #a { width: 40px; height: 10px; \
                 background: url(c.png) }</style></head><body style=\"margin:0\">\
                 <img src=\"d.png\" width=20 height=10><input type=button value=x>\
                 <div id=a></div></body></html>",
            );
            rt.eval(&format!("{RECT} rect('a').split(',').slice(2).join()"))
                .unwrap()
        });
        assert_eq!(got, "40,10");
    }
}

/// `x,y,width,height` of a box under `depth` nested divs.
fn deep_box(which: Which, depth: usize) -> String {
    on_layout_thread(move || {
        let mut html = String::from("<!doctype html><html><body style=\"margin:0\">");
        for _ in 0..depth {
            html.push_str("<div>");
        }
        html.push_str("<p id=a style=\"margin:0;width:10px;height:10px\"></p>");
        let mut rt = runtime(which, &html);
        rt.eval(&format!("{RECT} rect('a')")).unwrap()
    })
}

#[test]
fn the_deepest_tree_the_default_limits_allow_lays_out() {
    let depth = DomLimits::default().max_depth - 4;
    assert_eq!(deep_box(Which::Blitz, depth), "0,0,10,10");
}

/// Raikiri lays out 256 levels under `body` and no more
/// (`raikiri_dom::layout::MAX_LAYOUT_DEPTH`), half of what the page may hold:
/// a deeper page is not laid out, and answers as with no box, as a page over
/// any other bound does.
#[cfg(feature = "raikiri")]
#[test]
fn raikiri_lays_out_as_deep_as_it_can_and_refuses_deeper() {
    assert_eq!(deep_box(Which::Raikiri, 254), "0,0,10,10");
    let depth = DomLimits::default().max_depth - 4;
    assert_eq!(deep_box(Which::Raikiri, depth), "0,0,0,0");
}

/// Raikiri takes twice Blitz's memory a node, so its engine lays out at most
/// 20,000 nodes (`MAX_LAYOUT_NODES` in `src/layout_raikiri.rs`): a page of
/// more is not laid out, and answers as with no box. (The bound is on memory;
/// it doesn't bound a layout's time.)
#[cfg(feature = "raikiri")]
#[test]
fn raikiri_refuses_a_page_of_more_nodes_than_one_layout_takes() {
    let boxes = |n: usize| "<p></p>".repeat(n);
    assert_eq!(
        outcome(&small_box(Which::Raikiri, String::new(), boxes(19_900))),
        LAID_OUT
    );
    assert_eq!(
        outcome(&small_box(Which::Raikiri, String::new(), boxes(20_000))),
        NOT_LAID_OUT
    );
}

/// Pages a layout engine might trip on. Each is laid out or refused and the
/// queries answer with finite numbers; none ends the script's call with a
/// fault. Among them pages with lengths past the 10,000,000 px Raikiri lays
/// out to, which are refused
/// (`raikiri_refuses_a_page_with_a_box_past_what_it_lays_out`).
#[cfg(feature = "raikiri")]
#[test]
fn raikiri_answers_for_odd_pages_without_a_fault() {
    for body in [
        "",
        "<div id=a style=\"transform:scale(0);width:5px;height:5px\"></div>",
        "<div id=a style=\"transform:matrix(1e30,1e30,1e30,1e30,1e30,1e30);height:5px\"></div>",
        "<div style=\"height:17000000px\"></div><div id=a style=\"height:5px\"></div>",
        "<div style=\"height:1e12px\"></div><div id=a style=\"height:5px\"></div>",
        "<div style=\"columns:2\"><div id=a style=\"position:relative;top:3px;transform:rotate(45deg)\">x</div></div>",
        "<table><caption id=a>c</caption><tr style=\"break-before:page\"><td>x</td></tr></table>",
        "<svg id=a width=1e9 height=-5></svg>",
        "<div id=a style=\"display:contents\"><span style=\"position:fixed\">x</span></div>",
        "<p id=a style=\"font-size:0\">x</p>",
        "<p id=a style=\"margin:-1e7px;padding:1e7px\">x</p>",
        "<style>html { display: none }</style><p id=a>x</p>",
        "<style>body { display: contents } html { columns: 3; position: fixed }</style><p id=a>x</p>",
    ] {
        let html = format!("<!doctype html><html><body style=\"margin:0\">{body}</body></html>");
        let got: String = on_layout_thread(move || {
            let mut rt = runtime(Which::Raikiri, &html);
            rt.eval(
                "const e = document.getElementById('a') || document.body, r = e.getBoundingClientRect();
                 const all = [r.x, r.y, r.width, r.height, e.offsetLeft, e.offsetTop, e.offsetWidth, e.offsetHeight];
                 document.documentElement.remove();
                 all.push(e.getBoundingClientRect().width, e.offsetTop);
                 all.map(String).join()",
            )
            .unwrap_or_else(|e| format!("{e:?}"))
        });
        // An SVG element has no offsets: `undefined`.
        let finite = |v: &str| v == "undefined" || v.parse::<f64>().is_ok_and(f64::is_finite);
        assert!(got.split(',').all(finite), "{body}: {got}");
    }
}

/// Raikiri keeps every length and position within 10,000,000 px of zero
/// without saying so: a box of 17,000,000 px ends at 10,000,000 and the next
/// one begins there (Chromium 153 has it at 17,000,000:
/// tests/data/chrome-layout/too-long). Numbers past that can't be the
/// page's, so a page with a box that reaches it, down, right or left, or a
/// length Raikiri clamps, is not laid out, and answers as with no box. Up,
/// the engine's page begins 131,072 px above the page area: a box that
/// begins at or above that line was cut there, and its page isn't laid out
/// either (`above-cut`, `above-far` and their like in layout_chrome.rs).
#[cfg(feature = "raikiri")]
#[test]
fn raikiri_refuses_a_page_with_a_box_past_what_it_lays_out() {
    let after = |style: &str| format!("<div style=\"{style}\"></div>");
    for fits in [
        "height:9000000px",
        "width:9999990px",
        "position:absolute;top:-100000px;height:5px",
        "position:absolute;top:-131071px;height:30px",
        // A maximum the clamp changes nothing of, and a hidden huge box.
        "max-width:99999999px;max-height:99999999px;height:5px",
        "display:none;height:99999999px",
        // Wholly above the line: laid out, and the box has none.
        "position:relative;top:-200000px;height:5px",
    ] {
        assert_eq!(
            outcome(&small_box(Which::Raikiri, String::new(), after(fits))),
            LAID_OUT,
            "{fits}"
        );
    }
    // A pseudo-element of an element with no box has none either, however
    // long (CSS Display 3 §2.5: `display: none` generates no boxes for the
    // element or its descendants, its pseudo-elements among them).
    for hidden in ["#h::before", "#h::after", "#h > i::before"] {
        let head = format!(
            "<style>{hidden} {{ content: 'x'; display: block; height: 99999999px; margin-top: -20000000px }}</style>"
        );
        assert_eq!(
            outcome(&small_box(
                Which::Raikiri,
                head,
                "<div id=h style=\"display:none\"><i></i></div>".to_owned()
            )),
            LAID_OUT,
            "{hidden}"
        );
    }
    let head = "<style>#h::before { content: 'x'; display: block; height: 99999999px }</style>";
    assert_eq!(
        outcome(&small_box(
            Which::Raikiri,
            head.to_owned(),
            "<div id=h></div>".to_owned()
        )),
        NOT_LAID_OUT
    );
    for reaches in [
        "height:10000000px",
        "height:17000000px",
        "height:1e12px",
        "width:1e9px",
        "height:6000000px;margin-bottom:5000000px",
        "position:absolute;left:-10000000px;width:5px;height:5px",
        "position:absolute;top:-10000000px;width:5px;height:5px",
        "position:absolute;top:-131072px;height:30px",
        "position:absolute;top:-131073px;height:30px",
        "margin-top:-20000000px;height:15000000px",
        "position:relative;top:-20000000px;height:5px",
    ] {
        assert_eq!(
            outcome(&small_box(Which::Raikiri, String::new(), after(reaches))),
            NOT_LAID_OUT,
            "{reaches}"
        );
    }
}

fn resident_kib() -> u64 {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split(' ').nth(1).and_then(|p| p.parse::<u64>().ok()))
        .map_or(0, |pages| pages * 4)
}

/// A report page: `rows` flex rows of a label and a figure, five nodes a row.
fn report(rows: usize) -> String {
    let mut html = String::from(
        "<!doctype html><html><head><style>body { margin: 0; font: 12px 'Noto Sans' }\
         .row { display: flex; padding: 2px 4px; border-bottom: 1px solid #ccc }\
         .l { flex: 1 } .v { width: 80px; text-align: right; font-weight: bold }\
         .row:nth-child(even) { background: #f6f6f6 }</style></head><body>",
    );
    for i in 0..rows {
        html.push_str(&format!(
            "<div class=row><span class=l>Item number {i}</span>\
             <span class=v style=\"color:#333\">{},{:03}</span></div>",
            i % 97,
            (i * 37) % 1000
        ));
    }
    html
}

/// The numbers in DESIGN.md, "Layout queries (phase 3)". Run with
/// `--release -- --ignored --nocapture layout_cost`. 3,990 rows are the most
/// Raikiri's engine lays out (19,955 nodes of its 20,000); it refuses the
/// 9,500, which print a bottom of 0.
#[test]
#[ignore = "a measurement, printed; run on a release build"]
fn layout_cost() {
    on_layout_thread(|| {
        for (which, rows) in ENGINES
            .iter()
            .flat_map(|&w| [20usize, 2_000, 3_990, 9_500].map(|r| (w, r)))
        {
            let html = report(rows);
            let mut rt =
                DomRuntime::new(limits().with_time(std::time::Duration::from_secs(120))).unwrap();
            rt.set_layout_policy(LayoutPolicy::Real);
            // Chrome's window in the probes.
            rt.set_window_size(surimono_dom::WindowSize::new(800, 600).unwrap());
            rt.set_layout_setup(setup(which));
            let doc = Document::parse(&html).unwrap();
            let nodes = doc.node_count();
            rt.load(doc);
            // The glue's install, kept out of the first measurement.
            let _: String = rt.eval("document.body.id").unwrap();
            let before = resident_kib();
            let mut times = Vec::new();
            for script in [
                // The first layout.
                "document.body.lastChild.getBoundingClientRect().bottom",
                // Answered from it.
                "document.body.lastChild.getBoundingClientRect().bottom",
                // One attribute, then all of it again.
                "document.body.firstChild.className = 'row x'; document.body.lastChild.getBoundingClientRect().bottom",
                "document.body.firstChild.className = 'row'; document.body.lastChild.getBoundingClientRect().bottom",
            ] {
                let start = std::time::Instant::now();
                let bottom: f64 = rt.eval(script).unwrap();
                times.push(format!(
                    "{:.2} ms (bottom {bottom})",
                    start.elapsed().as_secs_f64() * 1e3
                ));
            }
            println!(
                "{which:?}: {rows} rows, {nodes} nodes: {}; resident +{} KiB with the layout alive",
                times.join(", "),
                resident_kib().saturating_sub(before)
            );
        }
    });
}

/// What a style sheet costs stylo by the byte, for `MAX_SHEET_BYTES`. Run
/// with `--release -- --ignored --nocapture sheet_parse_cost`.
#[test]
#[ignore = "a measurement, printed; run on a release build"]
fn sheet_parse_cost() {
    on_layout_thread(|| {
        let mut css = String::new();
        let mut i = 0;
        while css.len() < 1 << 20 {
            css.push_str(&format!(
                ".c{i} > .d{i}:not(.e{i}) {{ margin: {i}px auto; color: rgb({}, 2, 3); \
                 transform: translate(1px, {i}px) rotate(3deg); grid-template-columns: repeat(3, 1fr) }}\n",
                i % 255
            ));
            i += 1;
        }
        css.truncate(1 << 20);
        for (which, with) in ENGINES.iter().flat_map(|&w| [false, true].map(|b| (w, b))) {
            let html = format!(
                "<!doctype html><html><head><style>{}</style></head>\
                 <body><div id=a style=\"width:5px;height:5px\"></div></body></html>",
                if with { css.as_str() } else { "" }
            );
            let mut rt = runtime(which, &html);
            let _: String = rt.eval("document.body.id").unwrap();
            let start = std::time::Instant::now();
            let w: f64 = rt
                .eval("document.getElementById('a').getBoundingClientRect().width")
                .unwrap();
            println!(
                "{which:?}: {} of sheet, {i} rules: first layout {:.2} ms (width {w})",
                if with { "1 MiB" } else { "0 bytes" },
                start.elapsed().as_secs_f64() * 1e3
            );
        }
    });
}

/// P2-DOM-23: under real layout the window a script reads is the viewport the
/// layout runs in, one size for both. CSSOM View §5 (`innerWidth` and
/// `innerHeight` are the viewport's size), §4.3 and §8 (`screen` and
/// `visualViewport`, the window here), §7 (the root's `clientWidth` is the
/// viewport's), CSS Values 4 §6.1.2 (`100vw` is the initial containing
/// block's width) and CSS 2.1 §10.3.3 (a block with `margin: 0` is as wide as
/// its containing block), Media Queries 4 §4.1 and §4.2.
#[test]
fn the_window_a_script_reads_is_the_viewport_laid_out_in() {
    const PAGE: &str = "<!doctype html><html><head><style>html, body { margin: 0 }\
        #v { width: 100vw; height: 100vh }</style></head><body><div id=v></div></body></html>";
    const READ: &str = "{ const v = document.getElementById('v').getBoundingClientRect();
        [innerWidth, innerHeight, outerWidth, outerHeight, screen.width, screen.height,
         visualViewport.width, visualViewport.height,
         document.documentElement.clientWidth, document.documentElement.clientHeight,
         v.width, v.height, document.body.getBoundingClientRect().width,
         matchMedia('(width: ' + innerWidth + 'px) and (height: ' + innerHeight + 'px)').matches,
         matchMedia('(orientation: portrait)').matches].join() }";
    for &which in ENGINES {
        eprintln!("engine: {which:?}");
        let got: Vec<String> = on_layout_thread(move || {
            let mut rt = runtime(which, PAGE);
            let at_800 = rt.eval(READ).unwrap();
            // The default, and a size set between calls: the next call lays
            // out again in it.
            rt.set_window_size(surimono_dom::WindowSize::default());
            let at_default = rt.eval(READ).unwrap();
            rt.set_window_size(surimono_dom::WindowSize::new(300, 2000).unwrap());
            vec![at_800, at_default, rt.eval(READ).unwrap()]
        });
        assert_eq!(
            got,
            [
                "800,600,800,600,800,600,800,600,800,600,800,600,800,true,false",
                "642,971,642,971,642,971,642,971,642,971,642,971,642,true,true",
                "300,2000,300,2000,300,2000,300,2000,300,2000,300,2000,300,true,true",
            ]
        );
    }
}

/// CSSOM View §7 `clientWidth`, first step: the root element with no box
/// answers 0, not the viewport. Raikiri, the engine phase 3 measures with.
#[cfg(feature = "raikiri")]
#[test]
fn a_root_with_no_box_has_no_client_size() {
    let got: String = on_layout_thread(|| {
        let mut rt = runtime(
            Which::Raikiri,
            "<!doctype html><html style='display: none'><body>x</body></html>",
        );
        rt.eval("[document.documentElement.clientWidth, document.documentElement.clientHeight, innerWidth].join()")
            .unwrap()
    });
    assert_eq!(got, "0,0,800");
}
