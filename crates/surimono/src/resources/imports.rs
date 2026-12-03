//! `@import` and `data:` style sheets, written into the page (Q-PKG-07).
//!
//! A `<style>` whose `@import`s a loader can serve gets their sheets in their
//! place, so a printer needs no access to them and the printer-safe pass sees
//! all of the page's CSS. The promise is the printer-safe one: Chromium prints
//! the result as it prints the page with the same files served. Each form
//! below was measured in Chromium 153 against the page with its imports
//! really served (Q-PKG-07); a form that wasn't measured, or that can't be
//! written neutrally, is left exactly as written, and the sheet counts as one
//! with CSS that wasn't read.
//!
//! An `@import url(u) layer(L) supports(S) M;` becomes its sheet wrapped as
//! CSS Cascade 5 §6.1 describes it: `@media M{@supports (S){@layer L{…}}}`,
//! each wrapper only when the import has that condition (`layer` alone is an
//! anonymous `@layer{…}`). With none, the sheet goes in as it is. A layer
//! counts in the layer order where the import was, under its conditions,
//! also when its sheet fails to load (then it is `@layer L{}`), as in
//! Chromium. What a sheet holds in place of its own `@import`s is the same
//! again, so an imported sheet's imports come first in it.
//!
//! Inlined only (anything else is left as written):
//!
//! 1. **Where the import applies.** The `@import`s of a sheet's leading run:
//!    before it, only whitespace, comments, `<!--`/`-->`, `@charset` and
//!    `@layer` statements (and other leading `@import`s). A sheet with an
//!    `@import` anywhere after that run is left as written (one after a rule
//!    Chromium keeps never applies, one after a rule it drops does, and the
//!    sheet written in would change which rule comes first). An `@import`
//!    with a block of its own is left as it is (Chromium never applies it)
//!    and doesn't end the run.
//! 2. **What the prelude is.** A URL (`url(…)` or a string), then perhaps
//!    `layer` or `layer(name)` (a name of identifiers joined by `.` with no
//!    space, none a CSS-wide keyword), then perhaps a non-empty `supports(…)`,
//!    then a media list without `layer`, `supports(`, a string or a URL in
//!    it and without an unmatched closing bracket. The media list and the
//!    `supports()` condition are copied as written.
//! 3. **Where the sheet comes from.** The URL is resolved against the
//!    importing sheet's URL (a page `<style>`'s against the page: as written,
//!    as a `<link>`'s `href` is), and only into a URL the page's own base
//!    resolves to the same address, checked against the URL parser
//!    ([`rebase`]); it reaches the loader only through the same allowlist,
//!    the same per-render caps and report as a `<link>`. A `data:` URL is
//!    decoded here ([`decode_data_url`]): only `text/css`, base64 or
//!    percent-encoded. A load the loader fails is a failed import (no rules,
//!    its layer still declared), as a failed `<link>` is removed; one refused
//!    by the allowlist, past a cap, not UTF-8, or past [`MAX_DEPTH`],
//!    [`MAX_IMPORTS`] or [`MAX_INLINED_BYTES`], leaves the sheet as written.
//!    A URL already on the chain of imports that led to it (a cycle) does too.
//! 4. **How it is decoded.** As CSS Syntax 3 §3.2 says: a UTF-8 BOM, else
//!    what the fetch says (a `data:` URL's `charset`; a loader can't say),
//!    else its own leading `@charset` (a UTF-16 label is UTF-8), else the
//!    encoding of the sheet that imports it, down to the page's (the one its
//!    `<meta>` declares where every browser finds it). What it holds is
//!    written into the page, which a printer reads as the page's encoding:
//!    an ASCII sheet reads alike in any encoding that keeps ASCII, anything
//!    else only when that encoding is UTF-8 in a page declared UTF-8. Its
//!    leading `@charset "…";` is dropped.
//! 5. **What the imported sheet holds.** No `@namespace` in it or in the
//!    sheet it goes into (its prefixes are its own). It ends cleanly: every
//!    comment, string, URL and bracket closed and its last item finished, so
//!    nothing after it in the page is read into it. No `}` at its top level,
//!    where it is part of a rule's prelude and in a block it is written into
//!    would end the block (a stray `)` or `]`, and a `}` in `(…)` or `[…]`,
//!    read alike in both: measured in Chromium 153). Its `<!--` and `-->`
//!    where a rule could start become spaces (inside a block they would
//!    start a rule). A `</` in a string, URL or comment becomes `<\/`, the
//!    same there, so it can't end the `<style>`; one anywhere else (`\</` is
//!    an identifier `<` and a `/`, `\<\/` one identifier) leaves the sheet
//!    as written, as one in a page's `<style>` with imports does, whose own
//!    text is never changed. Every relative `url()`, and every string in
//!    `image-set()`, `-webkit-image-set()` and `src()`, is rewritten to
//!    resolve against the page as it did against the sheet ([`rebase`]),
//!    except in the value of a custom property or an `@property`'s
//!    `initial-value` (where Chromium may resolve it against the sheet that
//!    uses it), where a relative URL leaves the sheet as written; so do
//!    relative URLs in a `data:` sheet, which Chromium resolves against
//!    nothing.
//!
//! A `<link>` to a `data:` sheet is one more such sheet at the page's top
//! level: decoded and written in as an import's is, under the same caps.
//!
//! The bounds are per page and every path through them is a loop of this
//! module's, never recursion a page can deepen: imports nest at most
//! [`MAX_DEPTH`] deep, at most [`MAX_IMPORTS`] are tried in a page (data:
//! ones too), each at most [`MAX_NESTING`](crate::print::MAX_NESTING)
//! brackets deep, and at most [`MAX_INLINED_BYTES`] of imported and `data:`
//! sheets are written into a page, each use counted. Each use of a loaded
//! sheet's bytes counts against the render's resource memory, as a
//! `<link>`'s does. All of it runs only once the page is finished without
//! it, in the time left (`finish_page` in `print.rs`).

use std::ops::Range;
use std::sync::Arc;

use cssparser::{Parser, ParserInput, Token};
use encoding_rs::Encoding;

use super::{Bases, Fetcher, ResourceFailureReason, ResourceKind};
use crate::error::Error;
use crate::print::{Gate, MAX_NESTING};

/// Deepest chain of imports followed: a sheet imported by a sheet imported by
/// a page `<style>` is 2. Real pages nest two or three (a bundle importing a
/// font sheet importing nothing); each level adds up to three wrapping
/// blocks, and 8 levels' 24 stay under the printer screen's
/// [`MAX_NESTING`](crate::print::MAX_NESTING) with room for the sheets' own.
pub(crate) const MAX_DEPTH: usize = 8;
/// Most `@import`s tried in one page, at any depth, `data:` ones too. A
/// framework's unbundled development sheets import a few dozen files; the
/// render's 1,000 loads stay for its scripts and links.
pub(crate) const MAX_IMPORTS: usize = 256;
/// Most bytes of imported and `data:` sheets written into one page, this many
/// included, each use counted (a page can import one sheet many times). The printer's screen and the
/// printer-safe pass hold about 60 bytes for each byte of CSS (Q-PKG-07: 4 MiB
/// imported, 281 MB peak, as for 4 MiB in a `<link>` or a `<style>`), so this
/// keeps what a page can ask of a sheet the loader serves near 500 MB; the
/// largest framework sheets are a few MiB.
pub(crate) const MAX_INLINED_BYTES: usize = 8 * 1024 * 1024;
/// Tokens read between two looks at the gate.
const GATE_TOKENS: u64 = 1 << 12;
/// What one relative URL's rebase and its check count as, in tokens: about
/// 20 URL parses, so a sheet of URLs looks at the gate every 64 of them.
const URL_TOKENS: u64 = 64;

/// What the CSS-wide keywords are: no layer name may be one (CSS Cascade 5
/// §6.4.2).
const CSS_WIDE: &[&str] = &[
    "initial",
    "inherit",
    "unset",
    "revert",
    "revert-layer",
    "default",
];

/// One page's imports: its caps and its loader.
pub(crate) struct Inliner<'f, 'a> {
    fetcher: &'f mut Fetcher<'a>,
    gate: &'f Gate<'f>,
    /// Whether URLs other than `data:` may be loaded.
    loads: bool,
    /// The encoding the page's `<meta>` declares where every browser finds
    /// it, or `None`: the environment encoding of the page's own sheets.
    doc: Option<&'static Encoding>,
    tried: usize,
    written: usize,
    tokens: u64,
    /// URLs rebased by the checked path ([`rebase_checked`]) so far.
    checked: usize,
    /// How many may be, if capped ([`Inliner::cap_checked`]).
    checked_cap: Option<usize>,
    /// A sheet's URLs needed more checked rebases than the cap allows.
    too_many: bool,
    /// The URL of the first import or `data:` sheet met, for the report
    /// when the time runs out (cut to [`REPORT_URL_BYTES`]).
    first_url: Option<String>,
    /// The page's `<base>`, if it has one ([`Bases`]), and the element whose
    /// sheet is being read: an import is asked for with its base applied.
    bases: Option<&'f Bases>,
    at: usize,
}

/// Most bytes of a URL kept for the report.
const REPORT_URL_BYTES: usize = 4096;

/// What a sheet's text holds, read once at its top level and in its blocks.
#[derive(Debug, Default)]
struct Read {
    /// Each top-level `@import` without a block: its whole range (to its `;`
    /// or the end) and its prelude's; and whether it is in the leading run.
    imports: Vec<(Range<usize>, Range<usize>, bool)>,
    /// Edits a sheet gets wherever it goes: its relative URLs rebased.
    urls: Vec<(Range<usize>, String)>,
    /// `<!--` and `-->` where a rule could start.
    cdo: Vec<Range<usize>>,
    /// Where a `\` goes to keep a `</` in a string, URL or comment from
    /// ending the `<style>` (`\/` is `/` in all three).
    lt: Vec<usize>,
    /// A `}` at the sheet's top level: there it is part of a rule's prelude,
    /// and inside a block it would end the block (CSS Syntax 3 §5.4.4).
    top_close: bool,
    /// Something keeps the sheet from being written anywhere else: see the
    /// module docs.
    stuck: bool,
    /// A relative URL that can't be rebased.
    bad_url: bool,
    /// More URLs to rebase by the checked path than the cap allows.
    too_many: bool,
    /// The sheet doesn't end cleanly: a comment, string, URL or bracket
    /// left open, or an item not finished.
    unclosed: bool,
    /// A top-level `@namespace`.
    namespace: bool,
    /// An `@import` after the leading run.
    late_import: bool,
}

/// An `@import`'s prelude, read.
#[derive(Debug, PartialEq, Eq)]
struct Import<'s> {
    url: String,
    layer: Option<Option<&'s str>>,
    supports: Option<&'s str>,
    media: Option<&'s str>,
}

impl<'f, 'a> Inliner<'f, 'a> {
    /// `doc` is the encoding the page declares where every browser finds it
    /// (`None` when it doesn't): the encoding a sheet with nothing better
    /// inherits (CSS Syntax 3 §3.2).
    pub(crate) fn new(
        fetcher: &'f mut Fetcher<'a>,
        gate: &'f Gate<'f>,
        loads: bool,
        doc: Option<&'static Encoding>,
    ) -> Self {
        Self {
            fetcher,
            gate,
            loads,
            doc,
            tried: 0,
            written: 0,
            tokens: 0,
            checked: 0,
            checked_cap: None,
            too_many: false,
            first_url: None,
            bases: None,
            at: 0,
        }
    }

    /// Asks the loader for imports with the page's `<base>` applied
    /// ([`Bases::key`]).
    pub(crate) fn bases(mut self, bases: Option<&'f Bases>) -> Self {
        self.bases = bases;
        self
    }

    /// The sheets read from here on are the element `id`'s: a `<style>`'s,
    /// or a `<link>`'s.
    pub(crate) fn at(&mut self, id: usize) {
        self.at = id;
    }

    /// Lets at most `cap` URLs be rebased by the checked path, at about 4
    /// µs each; past that [`Inliner::rebased`] gives `None` and
    /// [`Inliner::too_many`] says why.
    pub(crate) fn cap_checked(mut self, cap: usize) -> Self {
        self.checked_cap = Some(cap);
        self
    }

    /// Whether the last [`Inliner::rebased`] stopped at the cap.
    pub(crate) fn too_many(&self) -> bool {
        self.too_many
    }

    /// URLs rebased by the checked path so far.
    #[cfg(test)]
    pub(crate) fn checked(&self) -> usize {
        self.checked
    }

    /// The render's loads, for the page's `<link>`s.
    pub(crate) fn fetcher(&mut self) -> &mut Fetcher<'a> {
        self.fetcher
    }

    /// The URL of the first import or `data:` sheet met, if any.
    pub(crate) fn first_url(&self) -> Option<&str> {
        self.first_url.as_deref()
    }

    /// Notes `url` as the first sheet met, if none was.
    pub(crate) fn met(&mut self, url: &str) {
        if self.first_url.is_none() {
            let mut end = url.len().min(REPORT_URL_BYTES);
            while !url.is_char_boundary(end) {
                end -= 1;
            }
            self.first_url = Some(url[..end].to_owned());
        }
    }

    /// `css`, a page `<style>`'s text (`base` `None`) or a sheet a `<link>`
    /// loaded from `base`, with its relative URLs rebased and its imports
    /// written in, or `None` if it can't be. The same text back means
    /// nothing to do. Its own text is otherwise as it was, but for a link's
    /// `</`s, escaped as an imported sheet's are (in a string, URL or
    /// comment; anywhere else the sheet can't be written in: Q-PKG-12). A
    /// page's `<style>` holds none that ends it and is never changed.
    pub(crate) fn sheet(&mut self, css: &str, base: Option<&str>) -> Result<Option<String>, Error> {
        let mut chain: Vec<String> = base
            .map(|b| rebase(None, b, true))
            .into_iter()
            .flatten()
            .collect();
        // A page's sheets are the page's encoding; a link's, the one it
        // declares, else the page's (a server's charset isn't known here:
        // see `ResourceLoader`).
        let env = match base {
            Some(_) => declared_charset(css).or(self.doc),
            None => self.doc,
        };
        let text = self.inline(css, base, 0, env, base.is_some(), &mut chain)?;
        // Every `</` of a link's text was escaped or refused above; one left
        // would end the `<style>` it goes into.
        Ok(text.filter(|t| base.is_none() || !t.contains("</")))
    }

    /// The text a `<link>` to the `data:` URL `href` becomes, or `None` if it
    /// stays for the printer: one Chromium reads as something else, one that
    /// doesn't fit the render's room or [`MAX_INLINED_BYTES`], or one that
    /// can't be written in neutrally (as for an import).
    pub(crate) fn data_link(&mut self, href: &str) -> Result<Option<String>, Error> {
        self.met(href);
        self.gate.check()?;
        let Some((css, protocol)) = decode_data_url(href) else {
            return Ok(None);
        };
        if !self.fetcher.charge_for(href, css.len()) || !self.write(css.len()) {
            return Ok(None);
        }
        if !self.fetcher.charge_finish(css.len()) {
            self.fetcher.failures.add(
                ResourceKind::Stylesheet,
                href,
                ResourceFailureReason::TooLarge,
            );
            return Ok(None);
        }
        let env = protocol.or_else(|| declared_charset(&css)).or(self.doc);
        if !self.readable(&css, env) {
            return Ok(None);
        }
        let mut chain: Vec<String> = rebase(None, href, true).into_iter().collect();
        self.inline(&css, Some(href), 0, env, true, &mut chain)
    }

    /// Counts `work` tokens' worth of work outside a walk, as
    /// [`Walk::weigh`] does.
    fn weigh(&mut self, work: u64) -> Result<(), Error> {
        let before = self.tokens / GATE_TOKENS;
        self.tokens = self.tokens.saturating_add(work);
        if self.tokens / GATE_TOKENS != before {
            self.gate.check()?;
        }
        Ok(())
    }

    /// Counts `bytes` more written into the page, if they fit within
    /// [`MAX_INLINED_BYTES`].
    pub(crate) fn write(&mut self, bytes: usize) -> bool {
        match self.written.checked_add(bytes) {
            Some(total) if total <= MAX_INLINED_BYTES => {
                self.written = total;
                true
            }
            _ => false,
        }
    }

    /// Whether a sheet whose text is `text`, which Chromium decodes as
    /// `encoding` (`None`: the page's, which isn't declared), reads as this
    /// text once it is in the page. ASCII reads alike in any encoding that
    /// keeps ASCII; anything else only as UTF-8 in a page declared UTF-8.
    pub(crate) fn readable(&self, text: &str, encoding: Option<&'static Encoding>) -> bool {
        if text.is_ascii() {
            encoding.is_none_or(|e| e.is_ascii_compatible())
        } else {
            self.doc == Some(encoding_rs::UTF_8) && encoding == Some(encoding_rs::UTF_8)
        }
    }

    /// `css`, a sheet a `<link>` loaded from `base`, as the text of the
    /// `<style>` it becomes: its URLs rebased against `base`, its imports as
    /// they are (their URLs rebased too), and its `</`s in strings, URLs and
    /// comments escaped. `None` if a URL can't be rebased (one in a custom
    /// property, which Chromium may resolve against the sheet that uses it,
    /// included), if it has a `</` anywhere else (`\</` is an identifier `<`
    /// then a `/`, `\<\/` one identifier), or if it can't be read to its
    /// end ([`Read::stuck`]): then the link is left as written (Q-PKG-12).
    pub(crate) fn rebased(&mut self, css: &str, base: &str) -> Result<Option<String>, Error> {
        self.too_many = false;
        let read = self.read(css, Some(base))?;
        if read.too_many {
            self.too_many = true;
            return Ok(None);
        }
        if read.bad_url || read.stuck {
            return Ok(None);
        }
        let mut edits = read.urls;
        edits.extend(read.lt.iter().map(|&at| (at..at, "\\".to_owned())));
        for (_, prelude, _) in &read.imports {
            let Some(url) = import_url_token(&css[prelude.clone()]) else {
                continue;
            };
            let (range, value) = url;
            let new = match rebase_plain(base, &value) {
                Some(plain) => plain,
                None => {
                    if self.checked_cap.is_some_and(|cap| self.checked >= cap) {
                        self.too_many = true;
                        return Ok(None);
                    }
                    self.checked += 1;
                    self.weigh(URL_TOKENS)?;
                    let Some(new) = rebase_checked(Some(base), &value, true) else {
                        return Ok(None);
                    };
                    new
                }
            };
            if new != value {
                let at = prelude.start + range.start..prelude.start + range.end;
                edits.push((at, quoted_url(&new)));
            }
        }
        let text = apply(css, edits);
        // Every `</` was escaped or refused above.
        Ok((!text.contains("</")).then_some(text))
    }

    /// `css`, a sheet at `base` that Chromium decodes as `env` (`None`: the
    /// page's undeclared encoding), `depth` imports from the page, with its
    /// imports written in. `escape`: its own `</`s in strings, URLs and
    /// comments get a `\` (its text is new in the page).
    fn inline(
        &mut self,
        css: &str,
        base: Option<&str>,
        depth: usize,
        env: Option<&'static Encoding>,
        escape: bool,
        chain: &mut Vec<String>,
    ) -> Result<Option<String>, Error> {
        let read = self.read(css, base)?;
        let run: Vec<_> = read.imports.iter().filter(|i| i.2).collect();
        if read.stuck
            || read.bad_url
            || read.too_many
            || (depth > 0 && (read.unclosed || read.top_close))
            || read.late_import
            || (read.namespace && (depth > 0 || !run.is_empty()))
        {
            return Ok(None);
        }
        let mut edits = read.urls.clone();
        if depth > 0 {
            edits.extend(read.cdo.iter().map(|r| (r.clone(), " ".to_owned())));
        }
        if escape {
            edits.extend(read.lt.iter().map(|&at| (at..at, "\\".to_owned())));
        }
        for (range, prelude, _) in run {
            let Some(import) = parse_import(&css[prelude.clone()]) else {
                return Ok(None);
            };
            let Some(url) = rebase(base, &import.url, true) else {
                return Ok(None);
            };
            // What the loader is asked for: `url` against the page's
            // `<base>` where the element has one (Q-PKG-14). One that can't
            // be known leaves the sheet as written.
            let Ok(key) = super::base::key_of(self.bases, self.at, &url) else {
                return Ok(None);
            };
            if let Some(bases) = self.bases
                && key.joined().is_some()
                && !bases.pay(&url, |bytes| self.fetcher.charge(bytes))
            {
                return Ok(None);
            }
            self.met(&key);
            self.tried += 1;
            if self.tried > MAX_IMPORTS || depth + 1 > MAX_DEPTH || chain.contains(&url) {
                return Ok(None);
            }
            // Before each load and decode: a loader that takes its time, or
            // a long `data:` URL, never runs past the deadline or a cancel by
            // more than the one in hand.
            self.gate.check()?;
            let text = if is_data(&url) {
                let Some((text, protocol)) = decode_data_url(&url) else {
                    return Ok(None);
                };
                if !self.fetcher.charge(text.len()) {
                    return Ok(None);
                }
                Some((Arc::<str>::from(text), protocol))
            } else {
                if !self.loads || !self.fetcher.allows(&key) {
                    return Ok(None);
                }
                match self.fetcher.sheet(&key) {
                    // A loader can't say what a server's charset would be
                    // (see `ResourceLoader`).
                    Ok(text) => Some((text, None)),
                    // Chromium gets nothing either: the import applies no
                    // rules and its layer is still declared.
                    Err(ResourceFailureReason::Failed(_)) => None,
                    Err(_) => return Ok(None),
                }
            };
            let content = match text {
                None => String::new(),
                Some((text, protocol)) => {
                    if !self.write(text.len()) {
                        return Ok(None);
                    }
                    // Writing it in takes room as its load did: one that
                    // doesn't fit leaves its sheet as written (Q-PKG-13).
                    if !self.fetcher.charge_finish(text.len()) {
                        self.fetcher.failures.add(
                            ResourceKind::Stylesheet,
                            &key,
                            ResourceFailureReason::TooLarge,
                        );
                        return Ok(None);
                    }
                    // CSS Syntax 3 §3.2: what the fetch says, then
                    // `@charset`, then the importing sheet's encoding.
                    let encoding = protocol.or_else(|| declared_charset(&text)).or(env);
                    if !self.readable(&text, encoding) {
                        return Ok(None);
                    }
                    chain.push(url.clone());
                    let inner = self.inline(&text, Some(&url), depth + 1, encoding, true, chain)?;
                    chain.pop();
                    let Some(inner) = inner else {
                        return Ok(None);
                    };
                    inner
                }
            };
            let wrapped = wrap(&import, content);
            // The conditions are copied from the prelude as written: a `</`
            // in a string in `supports()` would end the `<style>`.
            if wrapped.contains("</") {
                return Ok(None);
            }
            edits.push((range.clone(), wrapped));
        }
        Ok(Some(apply(css, edits)))
    }

    /// Reads `css`; see [`Read`].
    fn read(&mut self, css: &str, base: Option<&str>) -> Result<Read, Error> {
        let mut read = Read::default();
        let mut input = ParserInput::new(css);
        let mut p = Parser::new(&mut input);
        let mut walk = Walk {
            css,
            base,
            plain_dir: base.and_then(plain_dir),
            read: &mut read,
            tokens: &mut self.tokens,
            gate: self.gate,
            halted: None,
            checked: &mut self.checked,
            checked_cap: self.checked_cap,
        };
        walk.top(&mut p);
        if let Some(e) = walk.halted.take() {
            return Err(e);
        }
        Ok(read)
    }
}

/// One walk over a sheet's tokens.
struct Walk<'w, 's> {
    css: &'s str,
    base: Option<&'w str>,
    /// `base`'s directory, where it is plain ([`plain_dir`]): looked at once
    /// for the sheet, not for each URL in it (Q-PKG-13).
    plain_dir: Option<&'w str>,
    read: &'w mut Read,
    tokens: &'w mut u64,
    gate: &'w Gate<'w>,
    halted: Option<Error>,
    /// URLs rebased by the checked path so far, and how many may be.
    checked: &'w mut usize,
    checked_cap: Option<usize>,
}

/// Where a token is, for the URLs in it.
#[derive(Clone, Copy, Default)]
struct Context {
    /// In a custom property's value or an `initial-value`.
    custom: bool,
    /// Its strings are URLs (in `image-set()`, `src()` or `url()`).
    strings_are_urls: bool,
}

impl Walk<'_, '_> {
    fn count(&mut self) -> bool {
        self.weigh(1)
    }

    /// Counts `work` tokens' worth of work, and looks at the gate each time
    /// the count passes a multiple of [`GATE_TOKENS`].
    fn weigh(&mut self, work: u64) -> bool {
        let before = *self.tokens / GATE_TOKENS;
        *self.tokens = self.tokens.saturating_add(work);
        if *self.tokens / GATE_TOKENS != before
            && let Err(e) = self.gate.check()
        {
            self.halted = Some(e);
        }
        // Past the cap of checked rebases the sheet's answer is known.
        self.halted.is_none() && !self.read.too_many
    }

    fn top(&mut self, p: &mut Parser<'_, '_>) {
        // The item being read: its start, its at-keyword, where its prelude
        // starts.
        let mut item: Option<(usize, Option<String>, usize)> = None;
        let mut leading = true;
        let mut custom = Fresh::default();
        loop {
            let before = p.position().byte_index();
            let Ok(token) = p.next_including_whitespace_and_comments() else {
                break;
            };
            let token = token.clone();
            let after = p.position().byte_index();
            if !self.count() {
                return;
            }
            self.less_than(&token, before, after);
            // Part of the item here; the end of a block it is written into
            // (in a `(…)` or `[…]` a `}` is the block's, as here, and a stray
            // `)` or `]` is part of the item in a block too: measured in
            // Chromium 153, Q-PKG-07).
            if matches!(token, Token::CloseCurlyBracket) {
                self.read.top_close = true;
            }
            match &token {
                Token::WhiteSpace(_) => continue,
                Token::Comment(_) => {
                    self.comment(before, after);
                    continue;
                }
                Token::CDO | Token::CDC if item.is_none() => {
                    self.read.cdo.push(before..after);
                    continue;
                }
                Token::AtKeyword(name) if item.is_none() => {
                    let name = name.to_ascii_lowercase();
                    self.read.namespace |= name == "namespace";
                    item = Some((before, Some(name), after));
                    continue;
                }
                // Outside an at-rule a `;` is part of a style rule's prelude
                // (CSS Syntax 3 §5.4.1).
                Token::Semicolon if matches!(item, Some((_, Some(_), _))) => {
                    if let Some((start, Some(at), prelude)) = item.take() {
                        self.end_item(&at, start..after, prelude..before, &mut leading);
                    }
                    custom = Fresh::default();
                    continue;
                }
                Token::CurlyBracketBlock => {
                    let started = item.take();
                    self.nested(p, Context::default(), true, 1, after);
                    // An `@import` with a block of its own: Chromium never
                    // applies it, and an invalid rule doesn't end the run.
                    if !matches!(started, Some((_, Some(at), _)) if at == "import") {
                        leading = false;
                    }
                    custom = Fresh::default();
                    if self.halted.is_some() {
                        return;
                    }
                    continue;
                }
                _ => {}
            }
            if item.is_none() {
                item = Some((before, None, before));
            }
            let context = Context {
                custom: custom.see(&token),
                strings_are_urls: false,
            };
            self.token(p, &token, before, after, context, 0);
            if self.halted.is_some() {
                return;
            }
        }
        if let Some((start, at, prelude)) = item {
            if at.as_deref() == Some("import") {
                // An `@import` the end of the sheet finishes is one.
                let end = self.css.len();
                self.end_item("import", start..end, prelude..end, &mut leading);
            } else {
                self.read.unclosed = true;
            }
        }
    }

    fn end_item(&mut self, at: &str, all: Range<usize>, prelude: Range<usize>, leading: &mut bool) {
        match at {
            "import" => {
                if !*leading {
                    self.read.late_import = true;
                }
                self.read.imports.push((all, prelude, *leading));
            }
            "charset" | "layer" => {}
            _ => *leading = false,
        }
    }

    /// A `</` in the token at `before..after`, or one it starts. In a
    /// string, a URL or a comment (bad ones too) a `\` before the `/` keeps
    /// it from ending the `<style>` and means the same (`\/` is `/`).
    /// Anywhere else nothing can be shown to mean the same: `\</x` is an
    /// identifier `<` then a `/`, and `\<\/x` one identifier `</x`. So the
    /// sheet is left as written.
    fn less_than(&mut self, token: &Token<'_>, before: usize, after: usize) {
        let text = &self.css[before..after];
        let starts = text.ends_with('<') && self.css[after..].starts_with('/');
        if !starts && !text.contains("</") {
            return;
        }
        match token {
            Token::QuotedString(_)
            | Token::UnquotedUrl(_)
            | Token::BadString(_)
            | Token::BadUrl(_)
            | Token::Comment(_)
                if !starts =>
            {
                for (i, _) in text.match_indices("</") {
                    self.read.lt.push(before + i + 1);
                }
            }
            _ => self.read.stuck = true,
        }
    }

    fn comment(&mut self, before: usize, after: usize) {
        let text = &self.css[before..after];
        if text.len() < 4 || !text.ends_with("*/") {
            self.read.unclosed = true;
        }
    }

    /// One token that isn't the end of an item, `depth` blocks in.
    fn token(
        &mut self,
        p: &mut Parser<'_, '_>,
        token: &Token<'_>,
        before: usize,
        after: usize,
        context: Context,
        depth: usize,
    ) {
        match token {
            Token::Comment(_) => self.comment(before, after),
            Token::QuotedString(value) => {
                if !closed(&self.css[before..after]) {
                    self.read.unclosed = true;
                } else if context.strings_are_urls {
                    self.url(before..after, value, context);
                }
            }
            Token::UnquotedUrl(value) => {
                if !closed(&self.css[before..after]) {
                    self.read.unclosed = true;
                } else {
                    self.url(before..after, value, context);
                }
            }
            // Chromium loads nothing from a bad URL, wherever it is read.
            Token::BadUrl(_) if !closed(&self.css[before..after]) => self.read.unclosed = true,
            Token::Delim('\\') => self.read.stuck = true,
            Token::Function(name) => {
                let urls = ["url", "src", "image-set", "-webkit-image-set"]
                    .iter()
                    .any(|n| name.eq_ignore_ascii_case(n));
                let inner = Context {
                    custom: context.custom,
                    strings_are_urls: urls,
                };
                self.nested(p, inner, false, depth + 1, after);
            }
            Token::ParenthesisBlock | Token::SquareBracketBlock => {
                let inner = Context {
                    custom: context.custom,
                    strings_are_urls: false,
                };
                self.nested(p, inner, false, depth + 1, after);
            }
            Token::CurlyBracketBlock => {
                let inner = Context {
                    custom: context.custom,
                    strings_are_urls: false,
                };
                self.nested(p, inner, true, depth + 1, after);
            }
            _ => {}
        }
    }

    /// The block whose opening token ended at `opened`: a `{}` block when
    /// `curly`, whose items end at a `;` or a block.
    fn nested(
        &mut self,
        p: &mut Parser<'_, '_>,
        context: Context,
        curly: bool,
        depth: usize,
        opened: usize,
    ) {
        if depth > MAX_NESTING {
            self.read.stuck = true;
            return;
        }
        let mut end = opened;
        let _ = p.parse_nested_block(|p| -> Result<(), cssparser::ParseError<'_, ()>> {
            let mut custom = Fresh::default();
            loop {
                let before = p.position().byte_index();
                let Ok(token) = p.next_including_whitespace_and_comments() else {
                    break;
                };
                let token = token.clone();
                let after = p.position().byte_index();
                if !self.count() {
                    break;
                }
                self.less_than(&token, before, after);
                let inner = Context {
                    custom: context.custom || (curly && custom.see(&token)),
                    strings_are_urls: context.strings_are_urls,
                };
                self.token(p, &token, before, after, inner, depth);
                if curly && matches!(token, Token::Semicolon | Token::CurlyBracketBlock) {
                    custom = Fresh::default();
                }
                if self.halted.is_some() {
                    break;
                }
            }
            end = p.position().byte_index();
            Ok(())
        });
        // Closed when the parser moved past what the block held, over its
        // closing bracket; at the end of the sheet it stays open.
        if self.halted.is_none() && p.position().byte_index() <= end {
            self.read.unclosed = true;
        }
    }

    /// A URL token at `range` whose value is `value`.
    fn url(&mut self, range: Range<usize>, value: &str, context: Context) {
        let Some(base) = self.base else {
            return;
        };
        // The plain path ([`rebase_plain`]): written as it goes, in one
        // allocation, with nothing to escape.
        if let Some(dir) = self.plain_dir
            && value.split('/').all(plain_segment)
        {
            if dir.is_empty() {
                return;
            }
            if context.custom {
                self.read.bad_url = true;
                return;
            }
            let text = &self.css[range.clone()];
            let quote = text.starts_with('"') || text.starts_with('\'');
            let mut written = String::with_capacity(dir.len() + value.len() + 7);
            written.push_str(if quote { "\"" } else { "url(\"" });
            written.push_str(dir);
            written.push_str(value);
            written.push_str(if quote { "\"" } else { "\")" });
            self.read.urls.push((range, written));
            return;
        }
        let rebased = match rebase_plain(base, value) {
            Some(plain) => Some(plain),
            None => {
                if self.checked_cap.is_some_and(|cap| *self.checked >= cap) {
                    self.read.too_many = true;
                    return;
                }
                *self.checked += 1;
                // A rebase and its check against the URL parser cost about
                // what reading this many tokens does.
                if !self.weigh(URL_TOKENS) {
                    return;
                }
                rebase_checked(Some(base), value, false)
            }
        };
        match rebased {
            Some(new) if new == value => {}
            Some(_) if context.custom => self.read.bad_url = true,
            Some(new) => {
                let text = &self.css[range.clone()];
                let written = if text.starts_with('"') || text.starts_with('\'') {
                    quoted(&new)
                } else {
                    quoted_url(&new)
                };
                self.read.urls.push((range, written));
            }
            None => self.read.bad_url = true,
        }
    }
}

/// Whether the tokens since the last `;` or block of a list start a custom
/// property's declaration (`--x:`) or an `initial-value:`.
#[derive(Default)]
struct Fresh {
    /// 0 before the first token, 1 after a matching name, 2 in its value,
    /// 3 anything else.
    state: u8,
}

impl Fresh {
    fn see(&mut self, token: &Token<'_>) -> bool {
        match (self.state, token) {
            (_, Token::WhiteSpace(_) | Token::Comment(_)) => {}
            (0, Token::Ident(name))
                if name.starts_with("--") || name.eq_ignore_ascii_case("initial-value") =>
            {
                self.state = 1
            }
            (1, Token::Colon) => self.state = 2,
            (2, _) => {}
            _ => self.state = 3,
        }
        self.state == 2
    }
}

/// Whether a string or URL token's text was closed before the end of the
/// sheet: it ends with its closing character, not escaped.
fn closed(text: &str) -> bool {
    let close = match text.as_bytes().first() {
        Some(b'"') => b'"',
        Some(b'\'') => b'\'',
        _ => b')',
    };
    let bytes = text.as_bytes();
    if bytes.len() < 2 || bytes[bytes.len() - 1] != close {
        return false;
    }
    let slashes = bytes[..bytes.len() - 1]
        .iter()
        .rev()
        .take_while(|b| **b == b'\\')
        .count();
    slashes % 2 == 0
}

/// Reads an `@import` prelude (module docs, item 2).
fn parse_import(prelude: &str) -> Option<Import<'_>> {
    let mut input = ParserInput::new(prelude);
    let mut p = Parser::new(&mut input);
    let url = match p.next().ok()?.clone() {
        Token::QuotedString(s) | Token::UnquotedUrl(s) => s.to_string(),
        Token::Function(name) if name.eq_ignore_ascii_case("url") => {
            let (s, end) = p
                .parse_nested_block(
                    |p| -> Result<(String, usize), cssparser::ParseError<'_, ()>> {
                        let s = p.expect_string()?.to_string();
                        p.expect_exhausted()?;
                        Ok((s, p.position().byte_index()))
                    },
                )
                .ok()?;
            if p.position().byte_index() <= end {
                return None;
            }
            s
        }
        _ => return None,
    };
    let mut import = Import {
        url,
        layer: None,
        supports: None,
        media: None,
    };
    let mut rest = p.position().byte_index();
    let state = p.state();
    match p.next().cloned() {
        Ok(Token::Ident(name)) if name.eq_ignore_ascii_case("layer") => {
            import.layer = Some(None);
            rest = p.position().byte_index();
        }
        Ok(Token::Function(name)) if name.eq_ignore_ascii_case("layer") => {
            import.layer = Some(Some(layer_name(&mut p, prelude)?));
            rest = p.position().byte_index();
        }
        _ => p.reset(&state),
    }
    let state = p.state();
    match p.next().cloned() {
        Ok(Token::Function(name)) if name.eq_ignore_ascii_case("supports") => {
            let start = p.position().byte_index();
            let end = p
                .parse_nested_block(|p| -> Result<usize, cssparser::ParseError<'_, ()>> {
                    while p.next_including_whitespace_and_comments().is_ok() {}
                    Ok(p.position().byte_index())
                })
                .ok()?;
            if p.position().byte_index() <= end {
                return None;
            }
            let condition = prelude[start..end].trim_matches(is_css_space);
            if condition.is_empty() || only_comments(condition) {
                return None;
            }
            import.supports = Some(condition);
            rest = p.position().byte_index();
        }
        _ => p.reset(&state),
    }
    let media = &prelude[rest..];
    if !plain_media(media) {
        return None;
    }
    let media = media.trim_matches(is_css_space);
    import.media = (!media.is_empty() && !only_comments(media)).then_some(media);
    Some(import)
}

fn is_css_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

/// Whether `text` holds only whitespace and comments.
fn only_comments(text: &str) -> bool {
    let mut input = ParserInput::new(text);
    let mut p = Parser::new(&mut input);
    while let Ok(t) = p.next_including_whitespace_and_comments() {
        if !matches!(t, Token::WhiteSpace(_) | Token::Comment(_)) {
            return false;
        }
    }
    true
}

/// `layer(…)`'s name, the parser just past the function token.
fn layer_name<'s>(p: &mut Parser<'_, '_>, prelude: &'s str) -> Option<&'s str> {
    let range = p
        .parse_nested_block(|p| -> Result<Range<usize>, cssparser::ParseError<'_, ()>> {
            let mut start = None;
            let mut end = 0;
            // 0: want an identifier; 1: after one; 2: after a `.`; 3: done.
            let mut state = 0;
            loop {
                let before = p.position().byte_index();
                let Ok(token) = p.next_including_whitespace_and_comments().cloned() else {
                    break;
                };
                let after = p.position().byte_index();
                state = match (state, token) {
                    (0 | 3, Token::WhiteSpace(_)) => state,
                    (1, Token::WhiteSpace(_)) => 3,
                    (0 | 2, Token::Ident(name))
                        if !CSS_WIDE.iter().any(|k| name.eq_ignore_ascii_case(k)) =>
                    {
                        start.get_or_insert(before);
                        end = after;
                        1
                    }
                    (1, Token::Delim('.')) => 2,
                    _ => return Err(p.new_custom_error(())),
                };
            }
            match (state, start) {
                (1 | 3, Some(start)) => Ok(start..end),
                _ => Err(p.new_custom_error(())),
            }
        })
        .ok()?;
    // Closed: the parser moved over a `)` past the name.
    if p.position().byte_index() <= range.end
        || !prelude[range.end..p.position().byte_index()].ends_with(')')
    {
        return None;
    }
    Some(&prelude[range])
}

/// Whether a media list can be copied into `@media` as written.
fn plain_media(media: &str) -> bool {
    let mut input = ParserInput::new(media);
    let mut p = Parser::new(&mut input);
    plain_tokens(&mut p, 0)
}

fn plain_tokens(p: &mut Parser<'_, '_>, depth: usize) -> bool {
    if depth > MAX_NESTING {
        return false;
    }
    while let Ok(token) = p.next_including_whitespace_and_comments() {
        match token {
            Token::Ident(name) if name.eq_ignore_ascii_case("layer") => return false,
            Token::Function(name)
                if name.eq_ignore_ascii_case("layer") || name.eq_ignore_ascii_case("supports") =>
            {
                return false;
            }
            Token::Function(name) if name.eq_ignore_ascii_case("url") => return false,
            Token::BadString(_)
            | Token::BadUrl(_)
            | Token::QuotedString(_)
            | Token::UnquotedUrl(_)
            | Token::CloseParenthesis
            | Token::CloseSquareBracket
            | Token::CloseCurlyBracket
            | Token::Semicolon
            | Token::CurlyBracketBlock
            | Token::Delim('\\') => return false,
            Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock => {
                let ok = p
                    .parse_nested_block(|p| -> Result<bool, cssparser::ParseError<'_, ()>> {
                        Ok(plain_tokens(p, depth + 1))
                    })
                    .unwrap_or(false);
                if !ok {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// The URL token in an `@import` prelude: its range in the prelude and value.
fn import_url_token(prelude: &str) -> Option<(Range<usize>, String)> {
    let mut input = ParserInput::new(prelude);
    let mut p = Parser::new(&mut input);
    loop {
        let before = p.position().byte_index();
        let token = p.next_including_whitespace_and_comments().ok()?.clone();
        match token {
            Token::WhiteSpace(_) | Token::Comment(_) => continue,
            Token::QuotedString(s) | Token::UnquotedUrl(s) => {
                let after = p.position().byte_index();
                return closed(&prelude[before..after]).then(|| (before..after, s.to_string()));
            }
            Token::Function(name) if name.eq_ignore_ascii_case("url") => {
                let s = p
                    .parse_nested_block(|p| -> Result<String, cssparser::ParseError<'_, ()>> {
                        let s = p.expect_string()?.to_string();
                        p.expect_exhausted()?;
                        Ok(s)
                    })
                    .ok()?;
                let after = p.position().byte_index();
                return Some((before..after, s));
            }
            _ => return None,
        }
    }
}

/// The import's sheet `content` in the import's conditions.
/// `content`, an imported sheet as written in, without its `@charset`,
/// in the blocks its import's conditions make. Written into `content`'s own
/// buffer: a sheet the size of the page's cap isn't copied again (Q-PKG-13).
fn wrap(import: &Import<'_>, mut content: String) -> String {
    let mut open = String::new();
    let mut close = 0;
    if let Some(media) = import.media {
        open.push_str("@media ");
        open.push_str(media);
        open.push('{');
        close += 1;
    }
    if let Some(condition) = import.supports {
        open.push_str("@supports (");
        open.push_str(condition);
        open.push_str("){");
        close += 1;
    }
    match import.layer {
        None => {}
        Some(None) => {
            open.push_str("@layer{");
            close += 1;
        }
        Some(Some(name)) => {
            open.push_str("@layer ");
            open.push_str(name);
            open.push('{');
            close += 1;
        }
    }
    let charset = content.len() - without_charset(&content).len();
    if close == 0 && charset == content.len() {
        return String::new();
    }
    content.reserve_exact((open.len() + 1 + close).saturating_sub(charset));
    content.replace_range(..charset, &open);
    // A sheet that ends in a comment or a statement is closed off from what
    // follows by a newline either way.
    content.push('\n');
    content.push_str(&"}".repeat(close));
    content
}

/// `css` with `edits` (non-overlapping ranges) applied.
fn apply(css: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(r, _)| r.start);
    // Sized for what it becomes (an import's whole sheet goes in here), not
    // grown into twice that (Q-PKG-13).
    let size = edits.iter().fold(css.len(), |size, (range, text)| {
        size.saturating_add(text.len()).saturating_sub(range.len())
    });
    let mut out = String::with_capacity(size);
    let mut at = 0;
    for (range, text) in edits {
        if range.start < at {
            continue;
        }
        out.push_str(&css[at..range.start]);
        out.push_str(&text);
        at = range.end;
    }
    out.push_str(&css[at..]);
    out
}

/// A CSS string holding `value`, with no `</` in its text.
fn quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    let mut after_lt = false;
    for c in value.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '/' if after_lt => out.push_str("\\/"),
            '\n' => out.push_str("\\a "),
            c => out.push(c),
        }
        after_lt = c == '<';
    }
    out.push('"');
    out
}

fn quoted_url(value: &str) -> String {
    format!("url({})", quoted(value))
}

/// The sheet without a leading `@charset "…";`, which Chromium reads only
/// at its first byte and which is no rule anywhere else.
fn without_charset(css: &str) -> &str {
    if let Some(rest) = css.strip_prefix("@charset \"")
        && let Some(end) = rest.find("\";")
    {
        return &rest[end + 2..];
    }
    css
}

/// The encoding a sheet's leading `@charset "…";` names, as CSS Syntax 3
/// §3.2 reads it: in its first 1,024 bytes, the label with no `"` in it; a
/// UTF-16 label is UTF-8; an unknown one is none.
pub(crate) fn declared_charset(text: &str) -> Option<&'static Encoding> {
    let head = &text.as_bytes()[..text.len().min(1024)];
    let rest = head.strip_prefix(b"@charset \"")?;
    let end = rest.iter().position(|&b| b == b'"')?;
    if rest.get(end + 1) != Some(&b';') {
        return None;
    }
    let encoding = Encoding::for_label(&rest[..end])?;
    Some(
        if encoding == encoding_rs::UTF_16LE || encoding == encoding_rs::UTF_16BE {
            encoding_rs::UTF_8
        } else {
            encoding
        },
    )
}

/// A URL as the URL parser takes it in: leading and trailing C0 controls and
/// spaces off, tabs and newlines out.
pub(crate) fn trimmed(url: &str) -> String {
    url.trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect()
}

pub(crate) fn scheme_of(url: &str) -> Option<&str> {
    let colon = url.find(':')?;
    let scheme = &url[..colon];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
    .then_some(scheme)
}

pub(crate) fn is_data(url: &str) -> bool {
    scheme_of(url).is_some_and(|s| s.eq_ignore_ascii_case("data"))
}

/// A URL that, resolved against the page's base, gives what `reference`
/// gives resolved against the sheet at `base` (itself resolved against the
/// page's base), or `None` where that can't be known. `base` is `None` for a
/// sheet in the page. `import` says `reference` is an `@import`'s, where a
/// fragment alone would import the sheet itself.
///
/// RFC 3986 §5.2 with the URL Standard's input rules: a relative path
/// reference joined to a relative base resolves the same once, as the page's
/// base takes both, as long as no dot segment in the base's last segment is
/// removed before the join. So the reference is joined to the base's
/// directory as text, dot segments kept for the page's base to remove.
/// Refused: a backslash or non-ASCII character in either (the special
/// schemes read `\` as `/`, and a query's encoding follows the document's),
/// an empty reference, a base whose last segment is only dots, and a
/// relative reference against a base with no hierarchy (`data:`).
pub(crate) fn rebase(base: Option<&str>, reference: &str, import: bool) -> Option<String> {
    if let Some(plain) = base.and_then(|b| rebase_plain(b, reference)) {
        return Some(plain);
    }
    rebase_checked(base, reference, import)
}

/// What a segment of a plain path may hold: ASCII letters and digits and
/// `-._~!$&'()*+,;=@`, which the URL parser keeps as they are in a path; not
/// empty and not only dots.
pub(crate) fn plain_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.bytes().all(|b| b == b'.')
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=@".contains(&b))
}

/// [`rebase`]'s answer without the URL parser, for the common case: a
/// reference of plain segments ([`plain_segment`]: no dot segment, no
/// empty one, no `:`, `?`, `#`, `%`, `\`, space or control character, so
/// nothing the URL parser strips, escapes or reads as more than a path)
/// against a sheet URL of plain segments, after a `/` or some `../`. Then
/// the reference joined to the sheet's directory as text is what the
/// checked path gives ([`rebase_checked`]): RFC 3986 §5.2 merges the two
/// paths, and there is no dot segment to remove but the sheet's leading
/// `..`s, which the page's base removes alike either way. `None` when this
/// isn't such a case.
fn rebase_plain(base: &str, reference: &str) -> Option<String> {
    if !reference.split('/').all(plain_segment) {
        return None;
    }
    let dir = plain_dir(base)?;
    Some(format!("{dir}{reference}"))
}

/// The directory of `base`, a plain sheet path, that a plain reference is
/// written after ([`rebase_plain`]), or `None` if `base` isn't plain.
fn plain_dir(base: &str) -> Option<&str> {
    let mut rest = base.strip_prefix('/').unwrap_or(base);
    if rest.len() == base.len() {
        while let Some(after) = rest.strip_prefix("../") {
            rest = after;
        }
    }
    if !rest.split('/').all(plain_segment) {
        return None;
    }
    Some(&base[..base.rfind('/').map_or(0, |i| i + 1)])
}

/// [`rebase`], every case, with the result checked against the URL parser
/// ([`resolves_alike`]).
fn rebase_checked(base: Option<&str>, reference: &str, import: bool) -> Option<String> {
    let reference = trimmed(reference);
    if reference.is_empty() || reference.contains('\\') {
        return None;
    }
    if scheme_of(&reference).is_some() {
        return Some(reference);
    }
    if reference.starts_with('#') {
        // In CSS a fragment alone names something in the document, wherever
        // the sheet came from (CSS Values 4 §4.5.1).
        return (!import).then_some(reference);
    }
    let Some(base) = base else {
        return Some(reference);
    };
    let base = trimmed(base);
    if !base.is_ascii() || !reference.is_ascii() || base.contains('\\') {
        return None;
    }
    if let Some(scheme) = scheme_of(&base) {
        // An absolute base: the URL parser joins them.
        let parsed = url::Url::parse(&base).ok()?;
        if parsed.cannot_be_a_base() || !base[scheme.len() + 1..].starts_with("//") {
            return None;
        }
        return parsed.join(&reference).ok().map(String::from);
    }
    let joined = join_relative(&base, &reference)?;
    resolves_alike(&base, &reference, &joined).then_some(joined)
}

/// Whether `rebased`, resolved against a page's URL, is what `reference`
/// is resolved against `sheet` resolved against the same page URL, for
/// every page URL, by the URL parser (the URL Standard's; `sheet` and
/// `reference` are relative). Dot segments make each a function of how
/// deep the page's directory is, `k`: its first `k - u` segments, then a
/// tail, with `u` how far the path climbs (0 when it starts at the root or
/// names a host). So two agree for every `k` when they agree for a `k` past
/// both climbs, with segments of distinct names: checked there for `https:`
/// and `file:` (whose paths keep Windows drive letters), and at the root of
/// each for their own rules there.
fn resolves_alike(sheet: &str, reference: &str, rebased: &str) -> bool {
    let segments = sheet.split('/').count() + reference.split('/').count();
    if segments > 256 {
        return false;
    }
    let mut dirs = String::new();
    for i in 0..segments + 2 {
        dirs.push_str(&format!("d{i}/"));
    }
    // Not checked: a page at a non-special URL (`foo://h/`), where `..`
    // past the root gives `foo://h` against `foo://h/` (review of #217:
    // 3 of 889 forms); nothing a printer fetches from.
    let mut pages = vec![
        format!("https://h.invalid/{dirs}p.html?q#f"),
        format!("file:///{dirs}p.html?q#f"),
        "https://h.invalid/p.html".to_owned(),
        "file:///p.html".to_owned(),
    ];
    // A file page under a Windows drive letter reads a segment like `C:` or
    // `c|` as a drive (URL Standard, "file path state"), which only a `:` or
    // a `|` can make: checked on such pages too when one is there (review
    // of #226: 8,614 of 3,000,000 fuzzed forms differed there).
    if [sheet, reference, rebased]
        .iter()
        .any(|s| s.contains([':', '|']))
    {
        pages.push(format!("file:///C:/{dirs}p.html?q#f"));
        pages.push("file:///C:/p.html".to_owned());
    }
    pages.iter().all(|page| {
        let Ok(page) = url::Url::parse(page) else {
            return false;
        };
        let expected = page.join(sheet).and_then(|s| s.join(reference));
        matches!((expected, page.join(rebased)), (Ok(e), Ok(g)) if e == g)
    })
}

/// [`rebase`] of a relative `reference` against a relative `base`, before
/// it is checked.
fn join_relative(base: &str, reference: &str) -> Option<String> {
    let cut = base.find(['?', '#']).unwrap_or(base.len());
    let (path_part, _) = base.split_at(cut);
    let last = path_part.rsplit('/').next().unwrap_or_default();
    let dots = last.to_ascii_lowercase().replace("%2e", ".");
    if !last.is_empty() && dots.chars().all(|c| c == '.') {
        return None;
    }
    if reference.starts_with("//") {
        return Some(reference.to_owned());
    }
    if reference.starts_with('?') {
        return Some(format!("{path_part}{reference}"));
    }
    if let Some(rest) = path_part.strip_prefix("//") {
        // A network-path base: its host stays, and its path is at least `/`.
        let host_end = rest.find('/').map_or(path_part.len(), |i| i + 2);
        let (authority, path) = path_part.split_at(host_end);
        if reference.starts_with('/') {
            return Some(format!("{authority}{reference}"));
        }
        let dir = &path[..path.rfind('/').map_or(0, |i| i + 1)];
        let dir = if dir.is_empty() { "/" } else { dir };
        return Some(format!("{authority}{dir}{reference}"));
    }
    if reference.starts_with('/') {
        return Some(reference.to_owned());
    }
    let dir = &path_part[..path_part.rfind('/').map_or(0, |i| i + 1)];
    Some(tidy(&format!("{dir}{reference}")))
}

/// A relative path reference with its dot segments taken out where that
/// doesn't climb above where it starts, as the URL parser would take them
/// out once it is joined to any base: `css/more/../../a.css` is `a.css`, and
/// `../a.css` stays. `%2e` is a dot to the URL parser too.
fn tidy(url: &str) -> String {
    let cut = url.find(['?', '#']).unwrap_or(url.len());
    let (path, rest) = url.split_at(cut);
    let dots = |s: &str| -> usize {
        let s = s.to_ascii_lowercase().replace("%2e", ".");
        match s.as_str() {
            "." => 1,
            ".." => 2,
            _ => 0,
        }
    };
    let root = path.starts_with('/');
    let segments: Vec<&str> = path.split('/').collect();
    let mut out: Vec<&str> = Vec::with_capacity(segments.len());
    let last = segments.len() - 1;
    for (i, segment) in segments.iter().enumerate() {
        match dots(segment) {
            1 => {}
            // A path from the root stays at the root.
            2 if root && out.len() == 1 => {}
            2 if out.last().is_some_and(|s| dots(s) != 2) => {
                out.pop();
            }
            2 => out.push(".."),
            _ => {
                out.push(segment);
                continue;
            }
        }
        // A path that ends in a dot segment names a directory.
        if i == last {
            out.push("");
        }
    }
    let path = out.join("/");
    let first = path.split('/').next().unwrap_or_default();
    let path = match path.as_str() {
        "" => "./".to_owned(),
        "/" if !root => "./".to_owned(),
        _ if root && !path.starts_with('/') => format!("/{path}"),
        // Still a path: an empty first segment would start a path from the
        // root (or a host, `//`), and one with a `:` would be a scheme.
        _ if !root && (first.is_empty() || first.contains(':')) => format!("./{path}"),
        _ => path,
    };
    format!("{path}{rest}")
}

/// The text of a `data:` URL holding a style sheet, as Chromium reads one
/// (Fetch, "data: URL processor"; Chromium 153 applies only `text/css`), and
/// the encoding its fetch says (a UTF-8 BOM, else its `charset` parameter),
/// or `None`: another type, a body that doesn't decode, bytes that aren't
/// UTF-8, or a `charset` that names no encoding. Whether Chromium reads the
/// bytes as this text is the caller's to decide ([`Inliner`]).
pub(crate) fn decode_data_url(url: &str) -> Option<(String, Option<&'static Encoding>)> {
    let url = trimmed(url);
    let rest = url.get(5..).filter(|_| is_data(&url))?;
    let rest = &rest[..rest.find('#').unwrap_or(rest.len())];
    let comma = rest.find(',')?;
    let mut mime = rest[..comma].trim_matches(|c: char| c.is_ascii_whitespace());
    let body = percent_decode(&rest[comma + 1..]);
    let mut base64 = false;
    if let Some(head) = strip_base64(mime) {
        mime = head;
        base64 = true;
    }
    let bytes = if base64 {
        forgiving_base64(&body)?
    } else {
        body
    };
    let mut parts = mime.split(';');
    let essence = parts
        .next()?
        .trim_matches(|c: char| c.is_ascii_whitespace());
    if !essence.eq_ignore_ascii_case("text/css") {
        return None;
    }
    let mut charset = None;
    for param in parts {
        let (name, value) = param.split_once('=')?;
        let name = name.trim_start_matches(|c: char| c.is_ascii_whitespace());
        if !name.bytes().all(token_byte) || name.is_empty() {
            return None;
        }
        let value = value
            .strip_prefix('"')
            .map_or(Some(value), |v| v.strip_suffix('"'))?;
        if !value.bytes().all(token_byte) || value.is_empty() {
            return None;
        }
        if name.eq_ignore_ascii_case("charset") {
            if charset.is_some() {
                return None;
            }
            charset = Some(value);
        }
    }
    let (bytes, bom) = match bytes.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (rest.to_vec(), true),
        None => (bytes, false),
    };
    if bytes.starts_with(b"\xFE\xFF") || bytes.starts_with(b"\xFF\xFE") {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    // A BOM outranks everything else (Encoding, "decode").
    let protocol = match (bom, charset) {
        (true, _) => Some(encoding_rs::UTF_8),
        (false, Some(label)) => Some(Encoding::for_label(label.as_bytes())?),
        (false, None) => None,
    };
    Some((text, protocol))
}

fn token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// The type before `;base64` at its end (spaces allowed before `base64`),
/// if it has one.
fn strip_base64(mime: &str) -> Option<&str> {
    let lower = mime.to_ascii_lowercase();
    let head = lower.strip_suffix("base64")?;
    let head = head.trim_end_matches(' ');
    let head = head.strip_suffix(';')?;
    Some(&mime[..head.len()])
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(h), Some(l)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// Infra's forgiving-base64 decode.
fn forgiving_base64(data: &[u8]) -> Option<Vec<u8>> {
    let mut chars: Vec<u8> = data
        .iter()
        .copied()
        .filter(|b| !matches!(b, b'\t' | b'\n' | b'\x0c' | b'\r' | b' '))
        .collect();
    if chars.len() % 4 == 0 {
        if chars.ends_with(b"==") {
            chars.truncate(chars.len() - 2);
        } else if chars.ends_with(b"=") {
            chars.truncate(chars.len() - 1);
        }
    }
    if chars.len() % 4 == 1 {
        return None;
    }
    let value = |b: u8| -> Option<u32> {
        Some(match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(chars.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0;
    for b in chars {
        buffer = (buffer << 6) | value(b)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests;
