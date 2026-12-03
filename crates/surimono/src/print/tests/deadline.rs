//! Q-PKG-17 (e): wherever the deadline falls in finishing a page, with the
//! loads a render makes, the render gives the page's one output, or the
//! time-limit error, or a result that differs from the one output and says
//! so with a `PageTimeLimit` line in its report. A successful render with
//! no such line is always the page's one output.
//!
//! The deadline is put at every one of the gate's checks in turn
//! ([`super::CHECKS_LEFT`]), on pages with an `@import` in a `<style>` and
//! in a linked sheet, a `data:` import and a `data:` link, a link the first
//! pass defers to the second, and a `<base>`; with a loader and without;
//! printer-safe on and off. The finish is driven as `page.rs` drives it
//! after the scripts: `base_hint` when there is a loader, then
//! `finish_page` with the render's `Fetcher`. Before the fix of the
//! reviewer's B1 on #230, a deadline in the second pass's first parse gave
//! the first result, the import left as written, with an empty report.

use std::borrow::Cow;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::CHECKS_LEFT;
use crate::error::Error;
use crate::print::{Finish, Gate, base_hint, finish_page};
use crate::resources::{BaseHint, Fetcher, ResourceFailureReason, ResourceLoader, Source};

/// A render's result: its output or its error, and its report's lines.
type Outcome = (Result<String, String>, Vec<String>);

const STYLE: &str = "p{margin:2px}pre{white-space:pre-wrap}";

fn page(head: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>t</title><style>{STYLE}</style>{head}</head>\
         <body><p class=\"a\">a</p><p class=\"b\">b</p><pre class=\"c\">c\n d</pre></body></html>"
    )
}

/// A page: its name, its HTML, and the files its loader serves.
type Page = (&'static str, String, Vec<(&'static str, String)>);

/// The pages.
fn pages() -> Vec<Page> {
    // More URLs than the first pass rebases by the checked path: the link
    // waits for the second pass.
    let many: String = (0..1100)
        .map(|i| format!(".u{i}{{background:url(i?{i}.png)}}"))
        .collect();
    // CSS the printer-safe pass rewrites (`@media print` to `@media all`
    // where Chrome would apply it), in the page and in an imported sheet.
    let print_rules: String = (0..12)
        .map(|i| format!("@media print{{.p{i}{{display:block;color:#{i:06x}}}}}"))
        .collect();
    vec![
        (
            "a rewritten page",
            page(&format!(
                "<style>{print_rules}</style><pre class=\"p1\">x\n y</pre>"
            )),
            Vec::new(),
        ),
        (
            "a rewritten import",
            page("<style>@import url(p.css);</style><pre class=\"p1\">x\n y</pre>"),
            vec![("p.css", print_rules)],
        ),
        (
            "a <style> import",
            page("<style>@import url(a.css) print;</style>"),
            vec![(
                "a.css",
                "@media print{.a{color:#070}}.a{background:#eef}".into(),
            )],
        ),
        (
            "a linked sheet's import",
            page("<link rel=\"stylesheet\" href=\"b.css\">"),
            vec![
                ("b.css", "@import \"c.css\";.b{color:#00c}".into()),
                ("c.css", ".c{border-top:1px solid #c00}".into()),
            ],
        ),
        (
            "a data: import",
            page(
                "<style>@import url(\"data:text/css,.a%7Bcolor:%23070%7D\");.b{color:red}</style>",
            ),
            Vec::new(),
        ),
        (
            "a data: link",
            page("<link rel=\"stylesheet\" href=\"data:text/css,.b%7Bcolor:%23070%7D\">"),
            Vec::new(),
        ),
        (
            "a link the second pass writes in",
            page(
                "<link rel=\"stylesheet\" href=\"d.css\"><link rel=\"stylesheet\" href=\"e.css\">",
            ),
            vec![
                ("d.css", many),
                ("e.css", "@media print{.a{color:#070}}".into()),
            ],
        ),
        (
            "a <base>",
            page(
                "<base href=\"sub/\"><link rel=\"stylesheet\" href=\"f.css\"><style>@import url(g.css);</style>",
            ),
            vec![
                ("sub/f.css", ".a{color:#070}".into()),
                ("sub/g.css", ".b{color:#007}".into()),
            ],
        ),
    ]
}

/// One finish of `html` with the deadline after `checks` of the gate's
/// checks (`None`: the clock alone), and how many were left.
fn run(
    html: &str,
    loader: Option<&ResourceLoader>,
    safe: bool,
    checks: Option<u64>,
) -> (Outcome, Option<u64>) {
    CHECKS_LEFT.with(|c| c.set(checks));
    let stop = AtomicBool::new(false);
    let gate = Gate::new(&stop, Duration::from_secs(600));
    let mut fetcher = Fetcher::new(loader.map(Source::Shared), 64 << 20);
    let result = (|| {
        gate.check()?;
        let base = if fetcher.has_loader() {
            base_hint(html, html, &gate)?
        } else {
            BaseHint::None
        };
        let finish = Finish {
            keep_scripts: false,
            max_bytes: 64 << 20,
            printer_safe: safe,
            base,
        };
        let loads = (fetcher.has_loader() || safe).then_some(&mut fetcher);
        finish_page(Cow::from(html), finish, loads, &gate)
    })();
    let left = CHECKS_LEFT.with(|c| c.replace(None));
    let lines = fetcher
        .failures
        .kept
        .iter()
        .map(|f| format!("{:?} {} {:?}", f.kind, f.url, f.reason))
        .collect();
    let result = result.map_err(|e| match e {
        Error::PageTimeLimit => "time-limit".to_owned(),
        e => format!("{e:?}"),
    });
    ((result, lines), left)
}

#[test]
fn no_deadline_changes_a_render_unreported() {
    let time = format!("{:?}", ResourceFailureReason::PageTimeLimit);
    let mut swept = 0;
    for (name, html, files) in pages() {
        // A page whose sheets come from the loader is the same as a page
        // with no `<link>` without one: only the `data:` pages run both ways.
        let loaders: &[bool] = if files.is_empty() {
            &[true, false]
        } else {
            &[true]
        };
        let loader = ResourceLoader::from_map(files.into_iter().map(|(u, t)| (u, t.into_bytes())));
        for (safe, with_loader) in [true, false]
            .into_iter()
            .flat_map(|safe| loaders.iter().map(move |&l| (safe, l)))
        {
            let loader = with_loader.then_some(&loader);
            let mode = format!("{name}, printer-safe {safe}, loader {with_loader}");
            let (full, left) = run(&html, loader, safe, Some(u64::MAX));
            let checks = u64::MAX - left.unwrap_or(u64::MAX);
            let (out, lines) = &full;
            let out = out.as_ref().unwrap_or_else(|e| panic!("{mode}: {e}"));
            // Nothing in the one output is the time limit's.
            assert!(
                !lines.iter().any(|l| l.ends_with(&time)),
                "{mode}: {lines:?}"
            );
            for n in 0..=checks {
                let (got, _) = run(&html, loader, safe, Some(n));
                swept += 1;
                if got == full || got.0.as_ref().err().map(String::as_str) == Some("time-limit") {
                    continue;
                }
                assert!(
                    got.0.is_ok() && got.1.iter().any(|l| l.ends_with(&time)),
                    "{mode}: a deadline at check {n} of {checks} gave another result with \
                     nothing in its report to say so:\n{got:?}\nthe page's one output:\n{out}\n{lines:?}"
                );
            }
        }
    }
    println!("{swept} deadline positions");
}

/// The pages above put the deadline where it matters: with a loader the
/// second pass writes every import and link in, and the printer-safe pass
/// rewrites the first two pages: in the first pass, and in the second.
#[test]
fn the_pages_reach_the_second_pass() {
    for (i, (name, html, files)) in pages().into_iter().enumerate() {
        let loader = ResourceLoader::from_map(files.into_iter().map(|(u, t)| (u, t.into_bytes())));
        let ((out, lines), _) = run(&html, Some(&loader), true, None);
        let out = out.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!out.contains("@import"), "{name}: {out}\n{lines:?}");
        assert!(!out.contains("<link"), "{name}: {out}\n{lines:?}");
        if i < 2 {
            let ((plain, _), _) = run(&html, Some(&loader), false, None);
            let plain = plain.unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(
                out.contains("@media all{.p1{"),
                "{name}: not rewritten: {out}"
            );
            assert!(plain.contains("@media print{.p1{"), "{name}: {plain}");
        }
    }
}
