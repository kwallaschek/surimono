//! Leak test for id handles: many renders in one process, each parsing a
//! document, creating and dropping thousands of wrappers and nodes, and
//! memory must stay flat after warm-up.
//!
//! Same method as `crates/islands/tests/soak.rs`: the pass/fail signal is
//! live heap bytes, counted by a global allocator wrapper (`stats_alloc`);
//! QuickJS allocates through `std::alloc` too, so a leak in the bindings,
//! blitz-dom or the JavaScript heap shows up byte for byte. Resident memory
//! is printed only.
//!
//! The 2,000-render soak is `#[ignore]`d and runs in release with the other
//! soaks (`scripts/ci/soak.sh`: `--ignored soak`); a 300-render version
//! runs with the ordinary tests.

mod common;

use std::alloc::System;

use stats_alloc::{INSTRUMENTED_SYSTEM, StatsAlloc};
use surimono_core::SandboxError;
use surimono_dom::{Document, DomError, DomRuntime};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// Largest growth of live heap bytes allowed from the end of warm-up to the
/// end, as in the islands soak.
const MAX_LIVE_GROWTH: i64 = 64 * 1024;

/// A page per render, different each time so blitz-dom's atoms and id map
/// see new strings.
fn page(i: usize) -> String {
    let mut rows = String::new();
    for r in 0..40 {
        rows.push_str(&format!(
            r#"<tr id="r{r}"><td class="k">k{i}-{r}</td><td>{}</td></tr>"#,
            (i * 31 + r * 7) % 1000
        ));
    }
    format!(
        r#"<!doctype html><html><head><title>p{i}</title></head><body>
<h1 id="title">Report {i}</h1><table id="t">{rows}</table><div id="out"></div></body></html>"#
    )
}

/// Wraps every row repeatedly, reads through wrappers, builds a list of new
/// nodes and drops it again, and replaces the table's content (the nodes
/// wrappers reference stay alive, detached, until the document drops). Every
/// 50th render also ends in an exception on purpose, so that error path is
/// soaked too.
const SCRIPT: &str = r#"
(function (i) {
  let sum = 0;
  for (let pass = 0; pass < 5; pass++) {
    for (let r = 0; r < 40; r++) {
      const row = document.getElementById('r' + r);
      sum += row.textContent.length + row.parentNode.nodeName.length;
    }
  }
  const out = document.getElementById('out');
  for (let round = 0; round < 3; round++) {
    const ul = document.createElement('ul');
    for (let k = 0; k < 100; k++) {
      const li = document.createElement('li');
      li.appendChild(document.createTextNode('item ' + k + ' of ' + i));
      ul.appendChild(li);
    }
    out.appendChild(ul);
    sum += out.textContent.length;
    const range = document.createRange();
    range.selectNodeContents(ul);
    sum += String(range).length + range.cloneContents().childNodes.length;
    range.setStart(ul.firstChild.firstChild, 1);
    sum += range.extractContents().childNodes.length;
    out.textContent = '';
  }
  // Other documents, with names new to each render: they live in the render's
  // slab and go with it.
  for (let round = 0; round < 2; round++) {
    const impl = document.implementation;
    const html = impl.createHTMLDocument('t' + i);
    const xml = impl.createDocument('urn:' + i, 'p:a' + i, impl.createDocumentType('d' + i, 'p', 's'));
    const blank = new Document();
    const e = blank.createElementNS('urn:' + i, 'q:e' + i);
    e.appendChild(xml.createCDATASection('c' + i));
    e.appendChild(xml.createProcessingInstruction('t' + i, 'd'));
    blank.appendChild(e);
    const attr = html.createAttributeNS('urn:' + i, 'q:n' + i);
    attr.value = 'v' + i;
    html.body.setAttributeNodeNS(attr);
    html.body.removeAttributeNode(attr);
    html.body.appendChild(html.importNode(e, true));
    out.appendChild(html.adoptNode(html.body.firstChild));
    sum += document.cloneNode(true).body.childNodes.length;
    sum += e.lookupNamespaceURI('q').length + xml.getElementsByTagNameNS('*', 'a' + i).length;
    const parsed = new DOMParser().parseFromString('<a xmlns="urn:' + i + '"><b c="' + i + '"/></a>', 'text/xml');
    sum += new XMLSerializer().serializeToString(parsed).length;
    const frame = out.appendChild(document.createElement('iframe'));
    sum += frame.contentDocument.body.childNodes.length + frame.contentWindow.document.URL.length;
    // A frame listened to for `visibilitychange` (P2-DOM-25): watched, its
    // way marked, then unloaded by the removal, which fires the event.
    frame.contentDocument.addEventListener('visibilitychange', () => { sum++; });
    frame.remove();
    out.textContent = '';
  }
  // Scripts a script inserts (P2-DOM-19): inline ones run at once, from an
  // element and from a contextual fragment; one to fetch is asked for and
  // never given (no resolver here), and goes with the render.
  for (let k = 0; k < 5; k++) {
    const s = document.createElement('script');
    s.text = 'globalThis.inserted = (globalThis.inserted || 0) + 1';
    out.appendChild(s);
    out.appendChild(document.createRange().createContextualFragment(
      '<script>globalThis.inserted += ' + i + ' % 2<\/script>'));
  }
  const fetched = document.createElement('script');
  fetched.src = 's' + i + '.js';
  out.appendChild(fetched);
  sum += globalThis.inserted;
  out.textContent = '';
  // Stylo interns these names and URLs while it checks each value.
  const styled = document.getElementById('r4').style;
  for (let k = 0; k < 20; k++) {
    styled.fontFamily = 'f' + i + '-' + k + ', serif';
    styled.backgroundImage = 'url(u' + i + '-' + k + '.png)';
    styled.cssText += ' animation-name: a' + i + '-' + k + ';';
    sum += styled.length;
  }
  // P2-DOM-20a: media query lists and their listeners, CSS.supports (stylo
  // interns what it parses, selectors too), CSS.escape, crypto, and idle
  // callbacks queued and dropped with the context.
  for (let k = 0; k < 10; k++) {
    const m = matchMedia('(min-width: ' + (i + k) + 'px), (foo-' + i + ': ' + k + ')');
    m.addListener(() => {});
    sum += m.media.length + (m.matches ? 1 : 0);
    sum += CSS.supports('animation-name', 'a' + i + '-' + k) ? 1 : 0;
    sum += CSS.supports('selector(.c' + i + '-' + k + ' > #d' + k + ')') ? 1 : 0;
    sum += CSS.escape('1-' + i + ' ' + k).length;
    sum += crypto.getRandomValues(new Uint8Array(16))[0] + crypto.randomUUID().length;
    requestIdleCallback((d) => { globalThis.idle = d.timeRemaining(); }, { timeout: k });
  }
  const kept = document.getElementById('r3');
  document.getElementById('t').textContent = 'cleared ' + i;
  if (i % 50 === 49) document.body.appendChild(kept).appendChild(document);
  document.getElementById('title').textContent = 'sum ' + sum;
  return document.body.textContent.length;
})
"#;

fn live_bytes() -> i64 {
    let s = GLOBAL.stats();
    s.bytes_allocated as i64 - s.bytes_deallocated as i64
}

fn rss_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
}

/// One render as production will run it: a fresh document, the sandbox
/// reset (fresh JS state), the script, the document taken back and dropped.
fn render(rt: &mut DomRuntime, i: usize) {
    rt.reset().unwrap();
    rt.load(Document::parse(&page(i)).unwrap());
    let r = rt.eval::<i32>(&format!("({SCRIPT})({i})"));
    let doc = rt.take().unwrap();
    if i % 50 == 49 {
        assert!(
            matches!(r, Err(DomError::Sandbox(SandboxError::Exception { .. }))),
            "render {i}: {r:?}"
        );
    } else {
        let len = r.unwrap_or_else(|e| panic!("render {i}: {e:?}"));
        assert!(len > 0, "render {i}");
        let html = doc.to_html();
        assert!(html.contains(&format!("cleared {i}")), "render {i}");
        assert!(!html.contains("<li>"), "render {i}");
    }
    drop(doc);
}

fn run_soak(name: &str, renders: usize, sample_every: usize, warm_up: usize) {
    let mut rt = DomRuntime::new(common::limits()).unwrap();
    let start_rss = rss_kib();
    let started = std::time::Instant::now();
    let mut samples = Vec::new();
    for i in 0..renders {
        render(&mut rt, i);
        if (i + 1) % sample_every == 0 {
            samples.push((i + 1, live_bytes(), rss_kib().unwrap_or(0)));
        }
    }
    let elapsed = started.elapsed();
    eprintln!(
        "{name}: {renders} renders in {elapsed:?} ({:?} per render)",
        elapsed / renders as u32
    );
    eprintln!("{name}: resident memory before start {start_rss:?} KiB");
    for (n, live, rss) in &samples {
        eprintln!(
            "{name}: after {n:>5} renders  live heap {live:>10} bytes  resident {rss:>8} KiB"
        );
    }
    let at = |n: usize| samples.iter().find(|s| s.0 == n).unwrap().1;
    let warm = at(warm_up);
    let end = at(renders);
    let highest = samples
        .iter()
        .filter(|s| s.0 >= warm_up)
        .map(|s| s.1)
        .max()
        .unwrap();
    eprintln!(
        "{name}: live heap from render {warm_up} to {renders}: {warm} -> {end} bytes ({:+} bytes, highest {highest}), limit +{MAX_LIVE_GROWTH}",
        end - warm
    );
    assert!(
        end - warm < MAX_LIVE_GROWTH && highest - warm < MAX_LIVE_GROWTH,
        "{name}: live heap grew from {warm} to {end} bytes (highest {highest}) after warm-up"
    );
}

/// The two tests share the process-wide byte counter; run them one at a time.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn handles_300_renders_flat_memory() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    run_soak("dom-handles-short", 300, 50, 100);
}

#[test]
#[ignore = "soak: 2,000 DOM renders; run in release with `--ignored soak`"]
fn soak_dom_handles_2000_renders_flat_memory() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    run_soak("soak-dom-handles", 2_000, 250, 500);
}

/// Not a soak, but the release check the soak job gives: with the default
/// limits, 32 scripts a script inserted, one inside another, run, so the
/// nesting cap comes before the stack limit (DESIGN.md, "A script a script
/// inserts"). Release only: a debug build reaches the stack limit near 25.
#[cfg(not(debug_assertions))]
#[test]
#[ignore = "release check, run by scripts/ci/soak.sh"]
fn soak_nesting_32_deep_fits_the_default_stack() {
    let mut rt = DomRuntime::new(surimono_core::Limits::default()).unwrap();
    rt.load(Document::parse("<!doctype html><title></title>").unwrap());
    let n = rt
        .eval::<i32>(
            "globalThis.n = 0; globalThis.go = function () { var s = document.createElement('script');
             s.textContent = 'n++; if (n < 32) go()'; document.body.appendChild(s) }; go(); n",
        )
        .unwrap();
    assert_eq!(n, 32);
}
