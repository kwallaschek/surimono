//! What a page's `<script src>`, `<iframe src>` and `<link rel="stylesheet">`
//! may load:
//! nothing, unless the caller says so.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::{Duration, Instant};

use html5ever::{LocalName, QualName};

use crate::error::Error;
use crate::print::{Data, Element, Gate, Tree};

mod base;
mod imports;

pub(crate) use base::{BaseHint, Bases, key_of, was_fostered};
use encoding_rs::Encoding;
use imports::{Inliner, is_data};

/// Most loads one render may start; the rest fail without calling the loader.
pub(crate) const MAX_LOADS: usize = 1_000;
/// Most real time one render's loads may take, from the first. The rest fail
/// without calling the loader. Only a loader can make a render see real time.
pub(crate) const MAX_LOAD_TIME: Duration = Duration::from_secs(10);
/// Most entries in [`PageReport::failed`](crate::PageReport::failed); the rest
/// are only counted.
const MAX_KEPT_FAILURES: usize = 64;
/// Longest URL or message kept in a report.
const MAX_KEPT_BYTES: usize = 2 * 1024;

/// Loads what a page's external scripts, frames and stylesheets name, for a
/// caller that wants them.
///
/// Without one, a render opens no network connection and reads no file: every
/// `<script src>` and `<iframe src>` fails with
/// [`ResourceFailureReason::NoLoader`] in the report, and every `<link>` is
/// left for the printer.
/// surimono itself never does any I/O for a page, with or without a loader:
/// the only code that does is the function you pass in.
///
/// The URL is the attribute as written, relative to the page's own
/// address. Where a `<base href>` is in effect, a stylesheet's `href` and a
/// page `<style>`'s `@import` are resolved against it as a browser resolves
/// them, and the function is asked for the result, relative to the page's
/// address in turn: after `<base href="assets/">`, `<link href="a.css">`
/// asks for `assets/a.css`, and after `<base href="https://cdn.example/x/">`
/// for `https://cdn.example/x/a.css`. Where that can't be known (the page
/// runs a script, which may have changed its base; a
/// `Content-Security-Policy` names `base-uri`; a base a browser ignores or
/// can't resolve against), such a link is left as written for the printer,
/// with [`ResourceFailureReason::LeftAsWritten`] in the report. A page with
/// no `<base>` asks for exactly what it writes. A `<script src>` and an
/// `<iframe src>` are asked for as written, `<base>` or not. A URL reaches
/// the function only if the allowlist allows it, a resolved one too: a
/// `<base>` reaches nothing the page couldn't name itself. An allowlist entry allows a URL
/// equal to it; an entry ending in `/` also allows URLs under it, unless what
/// follows the entry has a segment of only dots and spaces (Win32 strips those
/// from a segment's end, so `.. ` is `..` there), an empty segment, a `;`, a
/// backslash, a control character, a `:` in its first segment, or an escape
/// other than of an ordinary character, query included, any of which could
/// climb out of a directory the entry stands for. Only ASCII is looked at: a
/// function that normalizes Unicode, where `．．` (full-width) and `‥` become
/// `..`, must do so before it checks. A function that reads files should
/// always check what it opens.
///
/// A stylesheet comes out as a `<style>` with the link's attributes, holding
/// what the function gave, so a printer needs no access to it, with its
/// relative `url()`s rewritten to resolve against the page as they did
/// against the sheet. An allowed stylesheet the function fails to give
/// comes out as an empty `<style>`, and into the report. That happens only
/// where a browser prints the page alike: where the page's CSS may tell a
/// `<link>` from a `<style>` or show a `<style>`'s text, where it links a
/// sheet surimono doesn't have (one off the list, or not UTF-8), keeps a
/// script a browser runs, or where the link has a `title`, `integrity` or
/// another attribute only a link means something by, a URL in its sheet
/// can't be rewritten or a browser may decode it differently in the page,
/// links stay as written, and the report says so with
/// [`ResourceFailureReason::LeftAsWritten`]. A `<link>` off the list is left
/// for the printer, as all are without a loader: what a printer may read is
/// for its own configuration.
///
/// The `@import`s of a page's `<style>` and of a stylesheet that loaded are
/// followed through the same function, allowlist, caps and report, their
/// URLs resolved against the sheet that names them, and their sheets written
/// in their place inside `@media`, `@supports` and `@layer` blocks that keep
/// their conditions, as a browser applies them. An import that fails to load
/// applies nothing (its layer still counts). Where that can't be written so
/// that a browser prints it as it prints the page (an import the allowlist
/// refuses, a cycle, more than 8 deep or 256 in a page, more than 8 MiB of
/// imported and `data:` sheets written into a page, a sheet that isn't
/// UTF-8, isn't ASCII and would be read as another encoding than UTF-8 or in
/// a page that doesn't declare UTF-8, declares a `@namespace`, a relative URL
/// in a custom property, and the other forms listed in the crate's source),
/// the sheet keeps its `@import`s as written, all of them, and a printer
/// that prints the page fetches them as a browser would: what it may fetch is
/// its own configuration, as for a `<link>`. A `data:` stylesheet, in a
/// `<link>` or an `@import`, is decoded without the function (`text/css`
/// only), also with no loader when the output is printer-safe. Imports and
/// `data:` sheets are followed only in the time the page has left once it is
/// finished without them: past the deadline it is that page, and the report
/// says so with [`ResourceFailureReason::PageTimeLimit`].
///
/// The function gives bytes only: it can't say what a server would have sent
/// with them, a content type or a charset. So every sheet it gives is taken
/// as CSS, where a browser applies one a server sends as, say, `text/plain`
/// only in a quirks-mode page and only from the page's own origin (Chromium:
/// nothing in a standards-mode page or from another origin); and a sheet
/// is read as UTF-8, its `@charset` or the encoding of the sheet or page that
/// brought it, where a server's charset would come first. Give from it only
/// what the server would send as `text/css` with no other charset, or a
/// browser may print the page differently.
///
/// Every byte of CSS in the page costs the printer-safe pass and its checks
/// about 60 bytes of memory while they run (measured: 4 MiB of CSS, about 280
/// MB at its peak; 8 MiB of imports, about 500 MB), outside
/// [`Limits::memory_bytes`](crate::Limits::memory_bytes), which bounds what
/// the function gives and the page's scripts. Following imports adds at most
/// the 8 MiB above to a page, and that is per render: renders that run at
/// once each take their own (measured in the gem with a pool of 4: one such
/// render 501 MB, two at once 863 MB).
///
/// Scripts load one at a time, in document order, on the render's worker
/// thread and before any script runs, so what they do can't depend on which
/// finished first. A `<script src>` that a script inserts loads while the page
/// runs, through the same function and allowlist, under the same caps and with
/// its failure in the same report: once nothing else is due at that moment of
/// the page's clock, the scripts asked for are loaded one at a time, in the
/// order the page asked, and then run in that order, so neither their order
/// nor the page's timers depend on how fast the function answered. A page can
/// read back what such a script holds: don't let through what a page
/// mustn't see. An `<iframe src>` loads the same way, under the same
/// allowlist, with its URL's `#fragment` taken off, and fails in the report as a
/// [`ResourceKind::Script`]. A script or a frame a script adds is loaded
/// while the page runs, under its time limit.
/// Stylesheets load the same way once the scripts have settled, so a `<link>` a
/// script added counts. On a page that runs a script, the stylesheets of the
/// page's own `<link>`s load before its first script runs instead (after its
/// scripts and frames have loaded), one at a time in document order, so its
/// scripts see them (`link.sheet`,
/// `document.styleSheets`), as a browser makes a page's scripts wait for the
/// style sheets before them; the page is finished with those same loads.
/// A `<link>` whose URL depends on a `<base>` isn't loaded for the scripts
/// (they see an empty sheet), nor is one that a browser loads no sheet for.
/// Between those loads and the finish pass's, the time the scripts take
/// doesn't count against the 10 seconds below. The function runs once per
/// URL in a render. One render makes at most 1,000 loads, takes at most 10 seconds of
/// real time from the first, and holds at most
/// [`Limits::memory_bytes`](crate::Limits::memory_bytes) of source, each use of
/// a repeated URL counted; past a cap the rest fail in the report and the page
/// goes on without them. The time cap, the page's time limit and a cancel
/// are looked at before each load, never during one, so the function must
/// bound its own wait for a single resource: past the limit a render waits
/// for the one load in hand, however long it takes. Loads made before the
/// page's first script runs, its parser's scripts and frames and, on a page
/// that runs a script, its own links' stylesheets, are under these caps and
/// a cancel only, not the page's time limit. Loads after the scripts fall
/// under the time limit for everything after them: the stylesheets of a page
/// that runs no script and of `<link>`s a script added, past it while they
/// load, fail the render with
/// [`Error::PageTimeLimit`](crate::Error::PageTimeLimit); imports, past it,
/// leave the page finished without them (see above).
///
/// ```
/// use surimono::{Options, Renderer, ResourceLoader};
///
/// # let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/fonts/NotoSans-Regular.ttf"))
/// #     .unwrap_or_else(|e| panic!("{e}"));
/// let loader = ResourceLoader::new(["assets/"], |url| match url {
///     "assets/title.js" => Ok(b"document.title = 'Q3';".to_vec()),
///     _ => Err("no such file".to_owned()),
/// });
/// let renderer = Renderer::new(Options::new().font(font).resource_loader(loader))?;
/// let page = renderer.render_page("<!doctype html><title></title><script src='assets/title.js'></script>")?;
/// assert!(page.html.contains("<title>Q3</title>"));
/// # Ok::<(), surimono::Error>(())
/// ```
#[derive(Clone)]
pub struct ResourceLoader {
    allow: Arc<[String]>,
    load: Arc<LoadFn>,
}

type LoadFn = dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync;

impl ResourceLoader {
    /// A loader calling `load` for URLs `allow` allows. `load` returns the
    /// file's bytes, or why it can't; the message goes in the report. It must
    /// return the same bytes for the same URL, or the same input stops giving
    /// the same output.
    pub fn new<I, S, F>(allow: I, load: F) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
        F: Fn(&str) -> Result<Vec<u8>, String> + Send + Sync + 'static,
    {
        Self {
            allow: allow.into_iter().map(Into::into).collect(),
            load: Arc::new(load),
        }
    }

    /// A loader that serves these bytes and nothing else: the URLs are the
    /// allowlist, matched exactly, and no I/O happens during a render.
    pub fn from_map<I, S>(files: I) -> Self
    where
        I: IntoIterator<Item = (S, Vec<u8>)>,
        S: Into<String>,
    {
        let files: HashMap<String, Vec<u8>> =
            files.into_iter().map(|(u, b)| (u.into(), b)).collect();
        let mut allow: Vec<String> = files.keys().cloned().collect();
        // A trailing `/` would make an entry a prefix, but the map only has
        // exact URLs, and sorted the list doesn't depend on hash order.
        allow.sort_unstable();
        Self::new(allow, move |url| {
            files
                .get(url)
                .cloned()
                .ok_or_else(|| "not in the loader's map".to_owned())
        })
    }

    /// Whether the allowlist lets `url` through.
    fn allows(&self, url: &str) -> bool {
        allows(&self.allow, url)
    }
}

/// Where a render's resources come from.
#[derive(Clone, Copy)]
pub(crate) enum Source<'a> {
    /// A loader from the options, called on the worker.
    Shared(&'a ResourceLoader),
    /// A function that has to run on the caller's thread, behind `allow`.
    Caller {
        allow: &'a [String],
        ask: &'a dyn Fn(&str) -> Result<Vec<u8>, String>,
    },
}

impl Source<'_> {
    fn allows(&self, url: &str) -> bool {
        match self {
            Self::Shared(loader) => loader.allows(url),
            Self::Caller { allow, .. } => allows(allow, url),
        }
    }

    fn load(&self, url: &str) -> Result<Vec<u8>, String> {
        surimono_core::paused(|| match self {
            Self::Shared(loader) => (loader.load)(url),
            Self::Caller { ask, .. } => ask(url),
        })
    }
}

/// Whether `allow` lets `url` through; see [`ResourceLoader`].
fn allows(allow: &[String], url: &str) -> bool {
    allow.iter().any(|entry| {
        url == entry
            || (entry.ends_with('/')
                && url
                    .strip_prefix(entry.as_str())
                    .is_some_and(stays_under_the_prefix))
    })
}

impl fmt::Debug for ResourceLoader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResourceLoader")
            .field("allow", &self.allow)
            .finish_non_exhaustive()
    }
}

/// Whether `tail`, what follows an allowlist prefix, can't leave the prefix.
/// The whole tail, query and fragment too: they mean nothing to a function
/// that treats the URL as a path.
fn stays_under_the_prefix(tail: &str) -> bool {
    if tail
        .chars()
        .any(|c| c == '\\' || c == ';' || c.is_control())
    {
        return false;
    }
    let first = tail.split('/').next().unwrap_or_default();
    // A drive (`C:/windows`) replaces the root when a path is joined.
    if first.contains(':') {
        return false;
    }
    // A final empty segment is a directory; any other is an absolute path.
    let mut segments: Vec<&str> = tail.split('/').collect();
    if segments.last().is_some_and(|s| s.is_empty()) {
        segments.pop();
    }
    if segments.iter().any(|s| only_dots_and_spaces(s)) {
        return false;
    }
    !has_risky_escape(tail)
}

/// Whether a segment is nothing, or has only dots and spaces, an escaped space
/// included.
fn only_dots_and_spaces(segment: &str) -> bool {
    segment
        .replace("%20", " ")
        .chars()
        .all(|c| c == '.' || c == ' ')
}

/// Whether `text` has a `%` that isn't an escape of a letter, digit or one of
/// a few ordinary punctuation marks. So no escaped dot, slash, backslash or
/// control character, and no `%25`, which would hide any of them one level
/// down.
fn has_risky_escape(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.iter().enumerate().any(|(i, b)| {
        *b == b'%'
            && !bytes
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok())
                .is_some_and(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, b' ' | b'-' | b'_' | b'+')
                })
    })
}

/// What a page tried to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResourceKind {
    /// A `<script src>`, or an `<iframe src>`.
    Script,
    /// An `<img src>`.
    Image,
    /// A `<link rel="stylesheet" href>`.
    Stylesheet,
}

/// Why a resource didn't reach the page.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResourceFailureReason {
    /// No [`ResourceLoader`] was given: network and files are off.
    NoLoader,
    /// The loader's allowlist doesn't allow this URL.
    NotAllowed,
    /// The loader failed, with its message (cut to a few KiB).
    Failed(String),
    /// The file's bytes aren't UTF-8.
    NotUtf8,
    /// The render had made 1,000 loads.
    TooManyLoads,
    /// The render's loads had taken 10 seconds of real time.
    OutOfTime,
    /// The render's scripts and stylesheets would pass
    /// [`Limits::memory_bytes`](crate::Limits::memory_bytes): what they
    /// hold once loaded, and for a stylesheet written into the page, what
    /// finishing the page holds for it (4 bytes for each byte of CSS). A
    /// sheet that doesn't fit is left as written, for the printer to load.
    TooLarge,
    /// surimono doesn't load images: a page's `load` and `error` events never
    /// fire for one, and `src` stays for the PDF engine to load.
    NotLoaded,
    /// The page's time limit came before the style sheet could be written
    /// into the page: an `@import` or a `data:` sheet left as written, or a
    /// large linked sheet whose `<link>` stays as written, the page finished
    /// as it would be without them.
    PageTimeLimit,
    /// The stylesheet loaded, but its relative URLs couldn't be rewritten to
    /// resolve as they did against it: more of them needed a checked rewrite
    /// than one page may ask for (4,096), or the sheet is past what one page
    /// may have rewritten (8 MiB). Its `<link>` is left as written, for the
    /// printer to load.
    UrlsNotRebased,
    /// The stylesheet loaded, but its `<link>` is left as written, for the
    /// printer to load: surimono couldn't show that a browser prints the
    /// page alike with the sheet written in as a `<style>`. For example the
    /// page's CSS tells a `<link>` from a `<style>` or may show a `<style>`'s
    /// text, the page links a sheet surimono can't read or keeps a script,
    /// the link has a `title` or `integrity`, a URL in the sheet can't be
    /// rewritten (one in a custom property), or a browser may decode the
    /// sheet differently in the page.
    ///
    /// The message says why, for people: its wording may change in any
    /// release, and it is not to be matched on.
    LeftAsWritten(String),
}

impl fmt::Display for ResourceFailureReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoLoader => f.write_str("no resource loader was given"),
            Self::NotAllowed => f.write_str("not in the loader's allowlist"),
            Self::Failed(message) => write!(f, "the loader failed: {message}"),
            Self::NotUtf8 => f.write_str("it isn't UTF-8"),
            Self::TooManyLoads => f.write_str("the render's cap of 1000 loads was reached"),
            Self::OutOfTime => f.write_str("the render's 10 seconds of loading were used up"),
            Self::TooLarge => f.write_str("the render's resources would pass the memory limit"),
            Self::NotLoaded => f.write_str("images aren't loaded during a render"),
            Self::PageTimeLimit => f.write_str(
                "the page's time limit came before its imports or rewritten URLs were written in",
            ),
            Self::UrlsNotRebased => f.write_str(
                "its relative URLs were too many or the sheet too large to rewrite: the link is as written",
            ),
            Self::LeftAsWritten(why) => write!(
                f,
                "the link is as written, as writing it into the page could change how the page prints: {why}"
            ),
        }
    }
}

/// A resource a page named that it didn't get.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResourceFailure {
    /// What it is.
    pub kind: ResourceKind,
    /// The URL as the loader was or would have been asked for it ([`ResourceLoader`]):
    /// as written in the document, an `@import`'s resolved against the sheet
    /// that names it, and a stylesheet's with the page's `<base>` applied;
    /// cut to a few KiB.
    pub url: String,
    /// Why it failed.
    pub reason: ResourceFailureReason,
}

/// The failures of one render: the first few, and how many there were.
#[derive(Debug, Default)]
pub(crate) struct Failures {
    pub(crate) kept: Vec<ResourceFailure>,
    pub(crate) count: u64,
}

impl Failures {
    pub(crate) fn add(&mut self, kind: ResourceKind, url: &str, reason: ResourceFailureReason) {
        self.count += 1;
        if self.kept.len() < MAX_KEPT_FAILURES {
            self.kept.push(ResourceFailure {
                kind,
                url: capped(url),
                reason,
            });
        }
    }
}

/// `text` cut to [`MAX_KEPT_BYTES`] on a character boundary.
fn capped(text: &str) -> String {
    let mut cut = text.len().min(MAX_KEPT_BYTES);
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text[..cut].to_owned()
}

/// One render's loads, holding its caps.
pub(crate) struct Fetcher<'a> {
    loader: Option<Source<'a>>,
    /// Script source bytes this render may still hold.
    room: usize,
    loads: usize,
    /// When the first load started. With a loader, this is a clock in a
    /// render that only the loader's speed can move.
    started: Option<Instant>,
    /// The loads' real time so far, while their clock is held
    /// ([`Fetcher::hold_clock`]).
    held: Option<Duration>,
    /// Each URL's result, so a URL repeated in the page loads once and a
    /// repeat costs nothing until it fits.
    loaded: HashMap<String, Result<Arc<str>, ResourceFailureReason>>,
    /// The results of URLs joined to the page's `<base>`, by the address of
    /// the key every link to the URL shares ([`base::Key`]), each with its
    /// key, so the address stays its own: a long joined URL is hashed and
    /// checked against the allowlist once, not once per link (Q-PKG-14).
    shared: HashMap<usize, Shared>,
    /// Uses of a style sheet's URL taken from `room` before the page's
    /// scripts ran, for the scripts to read it ([`Fetcher::sheet_for_scripts`]):
    /// the next use of the URL is already paid for (P2-DOM-26).
    paid: HashMap<String, usize>,
    pub(crate) failures: Failures,
}

/// What [`Fetcher`] knows of a shared key.
#[derive(Debug)]
struct Shared {
    /// Held, so no other key gets its address.
    _key: Arc<str>,
    allowed: bool,
    result: Option<Result<Arc<str>, ResourceFailureReason>>,
}

/// The address `key` is known by in [`Fetcher`]'s shared results.
fn address(key: &Arc<str>) -> usize {
    Arc::as_ptr(key).cast::<u8>() as usize
}

impl<'a> Fetcher<'a> {
    pub(crate) fn new(loader: Option<Source<'a>>, room: usize) -> Self {
        Self {
            loader,
            room,
            loads: 0,
            started: None,
            held: None,
            loaded: HashMap::new(),
            shared: HashMap::new(),
            paid: HashMap::new(),
            failures: Failures::default(),
        }
    }

    /// The source of the script at `url`, or `None` with a failure recorded.
    pub(crate) fn script(&mut self, url: &str) -> Option<String> {
        self.text(ResourceKind::Script, url)
    }

    /// Whether a loader was given, so a page's `<link>`s may be ours to resolve.
    pub(crate) fn has_loader(&self) -> bool {
        self.loader.is_some()
    }

    pub(crate) fn allows(&self, url: &str) -> bool {
        self.loader.is_some_and(|l| l.allows(url))
    }

    /// [`Fetcher::allows`] for `key`, asked once for a shared one.
    pub(crate) fn allows_key(&mut self, key: &base::Key<'_>) -> bool {
        let Some(shared) = key.joined() else {
            return self.allows(key);
        };
        if let Some(known) = self.shared.get(&address(shared)) {
            return known.allowed;
        }
        let allowed = self.allows(shared);
        self.shared.insert(
            address(shared),
            Shared {
                _key: Arc::clone(shared),
                allowed,
                result: None,
            },
        );
        allowed
    }

    /// [`Fetcher::sheet`] for `key`, found by its address for a shared one.
    pub(crate) fn sheet_key(
        &mut self,
        key: &base::Key<'_>,
    ) -> Result<Arc<str>, ResourceFailureReason> {
        let Some(shared) = key.joined() else {
            return self.sheet(key);
        };
        let known = self
            .shared
            .get(&address(shared))
            .and_then(|s| s.result.clone());
        match known {
            Some(result) => self.use_result(ResourceKind::Stylesheet, shared, result),
            None => {
                let result = self.take(ResourceKind::Stylesheet, shared);
                let first = self.loaded.get(&**shared).cloned();
                // Never marked allowed without the allowlist's answer.
                if !self.shared.contains_key(&address(shared)) {
                    let allowed = self.allows(shared);
                    self.shared.insert(
                        address(shared),
                        Shared {
                            _key: Arc::clone(shared),
                            allowed,
                            result: None,
                        },
                    );
                }
                if let Some(entry) = self.shared.get_mut(&address(shared)) {
                    entry.result = first;
                }
                result
            }
        }
    }

    /// The result known for `key`, if it was loaded: found by its address
    /// for a shared one.
    fn known(&self, key: &base::Key<'_>) -> Option<&Result<Arc<str>, ResourceFailureReason>> {
        match key.joined() {
            Some(shared) => match self.shared.get(&address(shared)) {
                Some(Shared {
                    result: Some(result),
                    ..
                }) => Some(result),
                _ => self.loaded.get(&**shared),
            },
            None => self.loaded.get(&**key),
        }
    }

    /// The style sheet at `url`, for the page's scripts to read before the
    /// page is finished (P2-DOM-26), or `None` where it didn't load. The same
    /// load as the finish pass's: a URL is loaded once, and the use is taken
    /// from the room now and not again when the finish pass asks for it. A
    /// URL the allowlist refuses isn't loaded, and nothing is reported here:
    /// what the finish pass makes of the URL is reported as before.
    pub(crate) fn sheet_for_scripts(&mut self, url: &str) -> Option<Arc<str>> {
        if !self.allows(url) {
            return None;
        }
        let result = match self.loaded.get(url) {
            Some(known) => known.clone(),
            None => {
                let fresh = self.load(url);
                self.loaded.insert(url.to_owned(), fresh.clone());
                fresh
            }
        };
        let source = result.ok()?;
        self.room = self.room.checked_sub(source.len())?;
        *self.paid.entry(url.to_owned()).or_default() += 1;
        Some(source)
    }

    /// Whether a load has started the loads' clock.
    pub(crate) fn clock_started(&self) -> bool {
        self.started.is_some() || self.held.is_some()
    }

    /// Holds the loads' clock until the next load: the sheets loaded for the
    /// page's scripts before they run count, the scripts' own run doesn't, so
    /// the finish pass's loads have the time they had when they were the
    /// first (P2-DOM-26).
    pub(crate) fn hold_clock(&mut self) {
        if let Some(started) = self.started.take() {
            self.held = Some(started.elapsed());
        }
    }

    /// The text at `url`, or `None` with a failure recorded under `kind`.
    pub(crate) fn text(&mut self, kind: ResourceKind, url: &str) -> Option<String> {
        self.take(kind, url)
            .ok()
            .map(|source| source.as_ref().to_owned())
    }

    /// The style sheet at `url`, or why not, with the failure recorded.
    pub(crate) fn sheet(&mut self, url: &str) -> Result<Arc<str>, ResourceFailureReason> {
        self.take(ResourceKind::Stylesheet, url)
    }

    /// Takes what finishing the page holds for `bytes` of CSS written in
    /// ([`FINISH_BYTES_PER_BYTE`]) from what this render may hold, if it
    /// fits.
    pub(crate) fn charge_finish(&mut self, bytes: usize) -> bool {
        self.charge(bytes.saturating_mul(FINISH_BYTES_PER_BYTE))
    }

    /// Takes `bytes` for the `data:` sheet `url` from the room now, for the
    /// page's scripts, and marks the finish pass's next charge for it as paid.
    pub(crate) fn prepay(&mut self, url: &str, bytes: usize) -> bool {
        if !self.charge(bytes) {
            return false;
        }
        *self.paid.entry(url.to_owned()).or_default() += 1;
        true
    }

    /// [`Fetcher::charge`] for the `data:` sheet `url`, free once if the
    /// scripts' copy paid for it ([`Fetcher::prepay`]).
    pub(crate) fn charge_for(&mut self, url: &str, bytes: usize) -> bool {
        if let Some(paid) = self.paid.get_mut(url).filter(|p| **p > 0) {
            *paid -= 1;
            return true;
        }
        self.charge(bytes)
    }

    /// Takes `bytes` from what this render's resources may hold, if they fit.
    pub(crate) fn charge(&mut self, bytes: usize) -> bool {
        match self.room.checked_sub(bytes) {
            Some(left) => {
                self.room = left;
                true
            }
            None => false,
        }
    }

    /// The source at `url`, shared with the cache: a style sheet is read
    /// where it is (Q-PKG-13); a script's caller copies it.
    fn take(&mut self, kind: ResourceKind, url: &str) -> Result<Arc<str>, ResourceFailureReason> {
        let result = match self.loaded.get(url) {
            Some(known) => known.clone(),
            None => {
                let fresh = self.load(url);
                self.loaded.insert(url.to_owned(), fresh.clone());
                fresh
            }
        };
        self.use_result(kind, url, result)
    }

    /// One use of `url`'s `result`: its room taken, or its failure recorded.
    fn use_result(
        &mut self,
        kind: ResourceKind,
        url: &str,
        result: Result<Arc<str>, ResourceFailureReason>,
    ) -> Result<Arc<str>, ResourceFailureReason> {
        let result = result.and_then(|source| {
            // Paid for already, when the page's scripts were given it.
            if kind == ResourceKind::Stylesheet
                && let Some(paid) = self.paid.get_mut(url).filter(|p| **p > 0)
            {
                *paid -= 1;
                return Ok(source);
            }
            // Every use of a repeated URL is another copy held until it runs,
            // made only once it fits.
            self.room = self
                .room
                .checked_sub(source.len())
                .ok_or(ResourceFailureReason::TooLarge)?;
            Ok(source)
        });
        if let Err(reason) = &result {
            self.failures.add(kind, url, reason.clone());
        }
        result
    }

    fn load(&mut self, url: &str) -> Result<Arc<str>, ResourceFailureReason> {
        let loader = self.loader.ok_or(ResourceFailureReason::NoLoader)?;
        if !loader.allows(url) {
            return Err(ResourceFailureReason::NotAllowed);
        }
        if self.loads == MAX_LOADS {
            return Err(ResourceFailureReason::TooManyLoads);
        }
        if let Some(held) = self.held.take() {
            let now = Instant::now();
            self.started = Some(now.checked_sub(held).unwrap_or(now));
        }
        if self.started.is_some_and(|s| s.elapsed() >= MAX_LOAD_TIME) {
            return Err(ResourceFailureReason::OutOfTime);
        }
        self.started.get_or_insert_with(Instant::now);
        self.loads += 1;
        let bytes = catch_unwind(AssertUnwindSafe(|| loader.load(url)))
            .unwrap_or_else(|_| Err("it panicked".to_owned()))
            .map_err(|message| ResourceFailureReason::Failed(capped(&message)))?;
        if bytes.len() > self.room {
            return Err(ResourceFailureReason::TooLarge);
        }
        let source = String::from_utf8(bytes).map_err(|_| ResourceFailureReason::NotUtf8)?;
        Ok(Arc::from(
            source.strip_prefix('\u{feff}').unwrap_or(&source),
        ))
    }
}

/// Most URLs of a page's linked sheets rebased by the checked path
/// ([`imports`]'s `rebase_checked`, about 4 µs each with its check against
/// the URL parser) before the page is finished: about 16 ms. Plain
/// references take the cheap path and don't count. Past it a sheet stays a
/// `<link>` as written, and the report says so: rebasing is never the
/// reason a page that rendered fails.
const MAX_CHECKED_URLS: usize = 4_096;
/// Most bytes of linked sheets the first pass writes in, and most URLs it
/// rebases by the checked path (about 4 ms): a page's first pass stays
/// within a few percent of what it took before links were rebased (reading
/// 1 MiB of CSS takes about 8 ms). The rest are the second pass's, and
/// stay `<link>`s until it is done.
const MAX_EARLY_BYTES: usize = 1 << 20;

/// What finishing a page holds for each byte of CSS it writes in, beyond the
/// byte its load already took from the render's room (Q-PKG-13, measured
/// with valgrind's heap profilers on pages of 4 and 8 MB of links and
/// imports: the tree it is read into, the output, and the screens' reading
/// of it at once, 2 to 3 bytes a byte at the peak, rounded up). Each sheet
/// written in takes this from [`Limits::memory_bytes`](crate::Limits::memory_bytes)
/// as its load did; one that doesn't fit stays as written, with
/// [`ResourceFailureReason::TooLarge`] in the report.
pub(crate) const FINISH_BYTES_PER_BYTE: usize = 4;
const MAX_EARLY_CHECKED_URLS: usize = 1_024;

/// What a page's style sheets become, worked out on the printer's tree before
/// it changes: its `<link>`s as before imports were followed
/// ([`plan_links`]), then its imports ([`plan_imports`]).
///
/// A `<link>` that is written in becomes a `<style>` with all of its
/// attributes, so that a selector that reads them sees the same; what tells
/// the two apart (the element's name, its text, `:empty`, the `*-of-type`
/// counts) is for the guard in `print/safe/links.rs` to look at, page by
/// page, before any of it is written.
#[derive(Debug, Default)]
pub(crate) struct Sheets {
    /// Each `<link>` that becomes a `<style>`, with its text.
    links: Vec<Written>,
    /// Each loaded link's text as loaded, for the second pass: those that
    /// may hold an import, and those it writes in (deferred).
    loaded: Vec<Loaded>,
}

/// A `<link>` written in as a `<style>`.
#[derive(Debug)]
struct Written {
    id: usize,
    /// What the loader was asked for: the `href` with the page's `<base>`
    /// applied ([`Bases::key`]), shared with every link to it; the report
    /// names it.
    key: Arc<str>,
    /// What the `<style>` holds: empty for a sheet the loader failed,
    /// which Chromium gets nothing of either.
    text: String,
    /// The loader failed: its report says so already.
    failed: bool,
}

/// A link's sheet as loaded, kept for the second pass.
#[derive(Debug)]
struct Loaded {
    id: usize,
    /// The `href` as written: the sheet's URLs are rebased against it, as
    /// the `<style>` it becomes resolves them against the same base.
    href: String,
    /// What the loader was asked for ([`Written::key`]).
    key: Arc<str>,
    css: Arc<str>,
    /// It stays a `<link>` until the second pass writes it in.
    deferred: bool,
    /// Writing it in was charged when it was planned: only then may the
    /// second pass write it in.
    charged: bool,
}

/// What a page's imports and `data:` sheets add to [`Sheets`].
#[derive(Debug, Default)]
pub(crate) struct Imports {
    /// Each page `<style>` whose `@import`s are written in: its whole new
    /// text.
    styles: Vec<(usize, String)>,
    /// Each `<style>` a link became in the first pass whose `@import`s are
    /// written in: its whole new text.
    link_styles: Vec<(usize, String)>,
    /// Each deferred `<link>` written in now: its id, loader key and text.
    links: Vec<(usize, Arc<str>, String)>,
    /// Each `<link>` to a `data:` sheet that becomes a `<style>` holding
    /// this text.
    data: Vec<(usize, String)>,
}

impl Imports {
    /// Whether anything is written in.
    pub(crate) fn is_empty(&self) -> bool {
        self.styles.is_empty()
            && self.link_styles.is_empty()
            && self.links.is_empty()
            && self.data.is_empty()
    }

    /// The page's own `<style>` elements whose text the imports change.
    pub(crate) fn page_styles(&self) -> Vec<usize> {
        self.styles.iter().map(|(id, _)| *id).collect()
    }
}

impl Sheets {
    /// Whether the page or a sheet a link loaded may hold an `@import` or a
    /// `data:` sheet, or a link waits for the second pass, by their bytes in
    /// any case: a page with none is done without another parse.
    /// (`@\69mport` isn't seen, and stays as written.)
    pub(crate) fn may_import(&self, html: &str) -> bool {
        has_import(html, true)
            || self
                .loaded
                .iter()
                .any(|l| l.deferred || has_import(&l.css, false))
    }

    /// The URLs of the links that wait for the second pass, in tree order,
    /// as the loader was asked for them.
    pub(crate) fn deferred_urls(&self) -> Vec<&str> {
        self.loaded
            .iter()
            .filter(|l| l.deferred)
            .map(|l| &*l.key)
            .collect()
    }

    /// The `<link>`s [`Sheets::apply`] turns into `<style>`s, with `imports`
    /// if given.
    pub(crate) fn written(&self, imports: Option<&Imports>) -> Vec<usize> {
        let mut ids: Vec<usize> = self.links.iter().map(|l| l.id).collect();
        if let Some(imports) = imports {
            ids.extend(imports.links.iter().map(|(id, _, _)| *id));
            ids.extend(imports.data.iter().map(|(id, _)| *id));
        }
        ids
    }

    /// The URLs of the links written in that loaded, then of those that wait
    /// for the second pass: each left as written gets a line in the report
    /// when the guard keeps them all.
    pub(crate) fn candidates(&self) -> Vec<&str> {
        self.links
            .iter()
            .filter(|l| !l.failed)
            .map(|l| &*l.key)
            .chain(self.loaded.iter().filter(|l| l.deferred).map(|l| &*l.key))
            .collect()
    }

    /// Writes the plan into `tree`, the same parse it was made on, with
    /// `imports` if given. Every text was escaped where that means the same,
    /// or not planned ([`imports`]).
    /// The imports' texts move into the tree (Q-PKG-13: they were the
    /// largest copy left).
    pub(crate) fn apply(&self, tree: &mut Tree, imports: Option<Imports>) {
        let mut to_style = |id: usize, css: Cow<'_, str>| {
            if let Some(element) = tree.element_mut(id) {
                element.name =
                    QualName::new(None, element.name.ns.clone(), LocalName::from("style"));
            }
            if css.is_empty() {
                for child in std::mem::take(&mut tree.nodes[id].children) {
                    tree.nodes[child].parent = None;
                }
            } else {
                tree.set_text(id, css.into_owned());
            }
        };
        for link in &self.links {
            to_style(link.id, Cow::Borrowed(&link.text));
        }
        let Some(imports) = imports else {
            return;
        };
        for (id, css) in imports.data {
            to_style(id, Cow::Owned(css));
        }
        for (id, _, css) in imports.links {
            to_style(id, Cow::Owned(css));
        }
        for (id, css) in imports.styles.into_iter().chain(imports.link_styles) {
            tree.set_text(id, css);
        }
    }
}

/// What the page's scripts get for the `<link rel="stylesheet">` to `href`
/// (P2-DOM-26): the sheet the finish pass would write in, from the same
/// load ([`Fetcher::sheet_for_scripts`]), or `None`, which they see as an
/// empty sheet, as Chromium has for a sheet that failed to load. A `data:`
/// sheet is decoded here, as the finish pass decodes it, without the
/// loader (`text/css` only). On a page with a `<base>` (`base`), a URL that
/// depends on it isn't asked for: the finish pass leaves such a link as
/// written on a page that runs a script (#226), so the loader is asked for
/// nothing it isn't asked for today.
pub(crate) fn sheet_for_scripts(
    fetcher: &mut Fetcher<'_>,
    href: &str,
    base: bool,
) -> Option<Arc<str>> {
    if is_data(&imports::trimmed(href)) {
        // Charged as a load is, once: the finish pass's write of it doesn't
        // charge it again ([`Fetcher::charge_for`]).
        let (css, _) = imports::decode_data_url(href)?;
        return fetcher.prepay(href, css.len()).then(|| Arc::from(css));
    }
    if base && imports::scheme_of(&imports::trimmed(href)).is_none() {
        return None;
    }
    fetcher.sheet_for_scripts(href)
}

/// Whether `text` may hold an `@import` (or, with `data`, a `data:` URL),
/// by its bytes in any case: one pass, a compare only at each `@` and `:`.
fn has_import(text: &str, data: bool) -> bool {
    let b = text.as_bytes();
    b.iter().enumerate().any(|(i, &c)| match c {
        b'@' => b
            .get(i + 1..i + 7)
            .is_some_and(|w| w.eq_ignore_ascii_case(b"import")),
        b':' if data => i >= 4 && b[i - 4..i].eq_ignore_ascii_case(b"data"),
        _ => false,
    })
}

/// Whether the `<link>` `e` to `href` is one whose `<style>`, with the same
/// attributes, Chromium applies exactly as it applies the link (Q-PKG-12):
/// `rel` is `stylesheet` and nothing else (no alternate), and it has no
/// attribute that means something only to a link or to a style sheet set:
/// no `title`, `disabled`, `integrity` (a sheet the hash doesn't match isn't
/// applied), `style` (its box, were it shown), event handler, a `type` other
/// than none or `text/css`, or `crossorigin` on a URL that may be another
/// origin's (a CORS load the server may refuse). Anything else a `<style>`
/// keeps means the same on it; `charset` is read with the encoding.
fn fits(e: &Element, href: &str) -> Option<&'static str> {
    let rel = e.attr("rel").unwrap_or("");
    let mut tokens = rel.split_ascii_whitespace();
    if tokens.clone().next().is_none() || !tokens.all(|t| t.eq_ignore_ascii_case("stylesheet")) {
        return Some("its rel isn't only stylesheet");
    }
    let absolute = imports::scheme_of(href).is_some()
        || href
            .trim_start_matches(|c: char| c <= ' ')
            .get(..2)
            .is_some_and(|s| s.chars().all(|c| c == '/' || c == '\\'));
    for a in &e.attrs {
        let name = a.name.local.as_ref();
        let is = |n: &str| name.eq_ignore_ascii_case(n);
        let why = if a.name.ns != html5ever::ns!() {
            "it has an attribute in a namespace"
        } else if is("title") {
            "it has a title, which names a style sheet set"
        } else if is("disabled") {
            "it is disabled"
        } else if is("integrity") {
            "it has an integrity hash"
        } else if is("style") {
            "it has a style attribute"
        } else if name
            .get(..2)
            .is_some_and(|on| on.eq_ignore_ascii_case("on"))
        {
            "it has an event handler"
        } else if is("type") && !(a.value.is_empty() || a.value.eq_ignore_ascii_case("text/css")) {
            "its type isn't text/css"
        } else if is("crossorigin") && absolute {
            "it is a CORS load from what may be another origin"
        } else {
            continue;
        };
        return Some(why);
    }
    None
}

/// Whether the sheet `css` that the link `e` loaded reads, once it is the
/// text of a `<style>` in the page, as Chromium reads it at the link (CSS
/// Syntax 3 §3.2: a BOM, which the loader's bytes lose, then what the
/// server said, which a loader can't say, then its `@charset`, then the
/// link's `charset`, then the page's encoding `doc`): ASCII in any encoding
/// that keeps ASCII, anything else only as UTF-8 in a page declared UTF-8.
/// And the sheets it imports are read in the encoding it is read in, which
/// in a `<style>` is the page's: so one read in another may import nothing.
fn decodes_alike(
    inliner: &Inliner<'_, '_>,
    e: &Element,
    css: &str,
    doc: Option<&'static Encoding>,
) -> Option<&'static str> {
    const WHY: &str = "a browser may decode its sheet differently in the page";
    let declared = imports::declared_charset(css);
    let attribute = e.attr("charset");
    if attribute.is_some() && declared.is_none() && !css.is_ascii() {
        return Some(WHY);
    }
    let env = declared
        .or_else(|| attribute.and_then(|l| Encoding::for_label(l.trim().as_bytes())))
        .or(doc);
    if !inliner.readable(css, env) {
        return Some(WHY);
    }
    (env != doc && (has_import(css, false) || css.contains('\\')))
        .then_some("its sheet's imports would be decoded in the page's encoding, not its own")
}

/// What each `<link rel="stylesheet">` in `tree`, the page as a printer reads
/// it, becomes in the first pass: a `<style>` holding what `fetcher` gave
/// for it, with its relative URLs rewritten to resolve against the page as
/// they did against it, in tree order, or an empty `<style>` when the
/// loader failed. Links a page's scripts added count. Links off the
/// allowlist and `data:` links stay. So does every link whose `<style>`
/// Chromium may read differently ([`fits`], [`decodes_alike`], a URL that
/// can't be rebased, a `</` outside a string, URL or comment), with
/// [`ResourceFailureReason::LeftAsWritten`] in the report, and those past
/// the first pass's budget, for the second. `doc` is the encoding the page
/// declares. `bases` is the page's `<base>`, if it has one: the loader is
/// asked for each `href` with it applied, and a link whose URL can't be
/// resolved against it stays as written ([`Bases::key`]).
pub(crate) fn plan_links(
    tree: &Tree,
    fetcher: &mut Fetcher<'_>,
    gate: &Gate<'_>,
    doc: Option<&'static Encoding>,
    bases: Option<&Bases>,
) -> Result<Sheets, Error> {
    let mut sheets = Sheets::default();
    let mut inliner = Inliner::new(fetcher, gate, true, doc).cap_checked(MAX_EARLY_CHECKED_URLS);
    let mut walked = 0usize;
    // Bytes of the deferred links planned so far, against the second pass's
    // written cap ([`imports::MAX_INLINED_BYTES`]): one past it is never
    // written in, so it takes no room for that (review of #225).
    let mut deferred = 0usize;
    for (id, href) in stylesheet_links(tree) {
        gate.check()?;
        if is_data(href) {
            continue;
        }
        let found = match key_of(bases, id, href) {
            Ok(key) => key,
            Err(why) => {
                // An empty `href` loads nothing in a browser either.
                if !href.trim_matches(|c: char| c <= ' ').is_empty() {
                    left(
                        inliner.fetcher(),
                        href,
                        ResourceFailureReason::LeftAsWritten(why.to_owned()),
                    );
                }
                continue;
            }
        };
        // A URL joined to the base takes room as a load does (Q-PKG-14):
        // one that doesn't fit stays as written, at every link to it.
        if let Some(bases) = bases
            && found.joined().is_some()
            && !bases.pay(href, |bytes| inliner.fetcher().charge(bytes))
        {
            left(inliner.fetcher(), href, ResourceFailureReason::TooLarge);
            continue;
        }
        let key: &str = &found;
        if !inliner.fetcher().allows_key(&found) {
            continue;
        }
        let Some(element) = tree.element(id) else {
            continue;
        };
        let unfit = fits(element, key);
        let css = match inliner.fetcher().sheet_key(&found) {
            Ok(css) => css,
            // Chromium gets nothing either; an empty `<style>` is as empty
            // as the link, so `:empty` says what it said.
            Err(ResourceFailureReason::Failed(_)) if unfit.is_none() => {
                sheets.links.push(Written {
                    id,
                    key: found.shared(),
                    text: String::new(),
                    failed: true,
                });
                continue;
            }
            // Not ours to give: the printer loads it as a browser would.
            Err(_) => continue,
        };
        if let Some(why) = unfit.or_else(|| decodes_alike(&inliner, element, &css, doc)) {
            left(
                inliner.fetcher(),
                key,
                ResourceFailureReason::LeftAsWritten(why.to_owned()),
            );
            continue;
        }
        // Within the first pass's budget, written in here; past it, in the
        // second pass, which a time-out leaves out.
        let early = walked.saturating_add(css.len()) <= MAX_EARLY_BYTES;
        let rebased = if early {
            walked += css.len();
            inliner.rebased(&css, href)?
        } else {
            None
        };
        // Writing it in takes room too: a link that doesn't fit stays.
        let rebased = match rebased {
            Some(text) if !inliner.fetcher().charge_finish(text.len()) => {
                left(inliner.fetcher(), key, ResourceFailureReason::TooLarge);
                continue;
            }
            rebased => rebased,
        };
        match rebased {
            Some(text) => {
                if css.contains('@') {
                    sheets.loaded.push(Loaded {
                        id,
                        href: href.to_owned(),
                        key: found.shared(),
                        css,
                        deferred: false,
                        charged: false,
                    });
                }
                sheets.links.push(Written {
                    id,
                    key: found.shared(),
                    text,
                    failed: false,
                });
            }
            // The second pass writes it in if it fits its cap: its room is
            // taken now, in tree order with the others', so a later link's
            // load can't take it.
            None if (!early || inliner.too_many())
                && deferred.saturating_add(css.len()) <= imports::MAX_INLINED_BYTES
                && !inliner.fetcher().charge_finish(css.len()) =>
            {
                left(inliner.fetcher(), key, ResourceFailureReason::TooLarge);
            }
            None if !early || inliner.too_many() => {
                // Charged above if it fits the cap; past it, the second
                // pass leaves it as written.
                let charged = deferred.saturating_add(css.len()) <= imports::MAX_INLINED_BYTES;
                if charged {
                    deferred += css.len();
                }
                sheets.loaded.push(Loaded {
                    id,
                    href: href.to_owned(),
                    key: found.shared(),
                    css,
                    deferred: true,
                    charged,
                });
            }
            None => left(
                inliner.fetcher(),
                key,
                ResourceFailureReason::LeftAsWritten(UNREBASED.to_owned()),
            ),
        }
    }
    Ok(sheets)
}

/// Why a link whose URLs can't all be rebased stays.
const UNREBASED: &str = "a URL in its sheet can't be rewritten to resolve as it did against the sheet, or it has a `</` outside a string, URL or comment";

/// Records that the link to `href` stays as written, and why.
fn left(fetcher: &mut Fetcher<'_>, href: &str, reason: ResourceFailureReason) {
    fetcher.failures.add(ResourceKind::Stylesheet, href, reason);
}

/// The imports of the page's sheets written in where they can be
/// ([`imports`]): each `<link>` to a `data:` sheet that can be written in,
/// each deferred link, then each HTML `<style>` outside a `<template>`, a
/// page's or one a link of `sheets` becomes, with its `@import`s written in.
/// `doc` is the encoding the page declares. `first_url` gets the URL of the
/// first import, `data:` sheet or deferred link met, also when it fails;
/// `refused` the URL of each deferred link left as written with its report.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_imports(
    tree: &Tree,
    sheets: &Sheets,
    fetcher: &mut Fetcher<'_>,
    gate: &Gate<'_>,
    loads: bool,
    doc: Option<&'static Encoding>,
    first_url: &mut Option<String>,
    refused: &mut Vec<String>,
    bases: Option<&Bases>,
) -> Result<Imports, Error> {
    let mut imports = Imports::default();
    let mut inliner = Inliner::new(fetcher, gate, loads, doc)
        .cap_checked(MAX_CHECKED_URLS)
        .bases(bases);
    let result = (|| -> Result<(), Error> {
        for (id, href) in stylesheet_links(tree) {
            gate.check()?;
            if !is_data(href) || tree.element(id).is_none_or(|e| fits(e, href).is_some()) {
                continue;
            }
            if let Some(css) = inliner.data_link(href)? {
                imports.data.push((id, css));
            }
        }
        for link in &sheets.loaded {
            gate.check()?;
            let (id, href, css) = (link.id, link.href.as_str(), &*link.css);
            let key: &str = &link.key;
            inliner.at(id);
            let mut text = None;
            if link.deferred {
                inliner.met(key);
                // The room writing it in takes was taken in the first pass,
                // if it fit the cap then. Its text is rewritten here: it
                // counts as written.
                if !link.charged || !inliner.write(css.len()) {
                    left(
                        inliner.fetcher(),
                        key,
                        ResourceFailureReason::UrlsNotRebased,
                    );
                    refused.push(key.to_owned());
                    continue;
                }
                match inliner.rebased(css, href)? {
                    Some(rebased) => text = Some(rebased),
                    None => {
                        let reason = if inliner.too_many() {
                            ResourceFailureReason::UrlsNotRebased
                        } else {
                            ResourceFailureReason::LeftAsWritten(UNREBASED.to_owned())
                        };
                        left(inliner.fetcher(), key, reason);
                        refused.push(key.to_owned());
                        continue;
                    }
                }
            }
            if css.contains('@')
                && let Some(full) = inliner.sheet(css, Some(href))?
            {
                text = Some(full);
            }
            let Some(text) = text else {
                continue;
            };
            if link.deferred {
                imports.links.push((id, Arc::clone(&link.key), text));
            } else if sheets.links.iter().any(|l| l.id == id && l.text != text) {
                imports.link_styles.push((id, text));
            }
        }
        let links: Vec<usize> = sheets.links.iter().map(|l| l.id).collect();
        for id in tree.elements_named("style") {
            gate.check()?;
            if links.contains(&id)
                || !tree.element(id).is_some_and(|e| e.is_html("style"))
                || in_template(tree, id)
            {
                continue;
            }
            let mut css = String::new();
            let mut text_only = true;
            for &child in &tree.nodes[id].children {
                match &tree.nodes[child].data {
                    Data::Text(t) => css.push_str(t),
                    _ => text_only = false,
                }
            }
            if !text_only || !css.contains('@') {
                continue;
            }
            inliner.at(id);
            if let Some(full) = inliner.sheet(&css, None)?.filter(|f| *f != css) {
                imports.styles.push((id, not_empty(full)));
            }
        }
        Ok(())
    })();
    *first_url = inliner.first_url().map(str::to_owned);
    result.map(|()| imports)
}

/// The URL, as the page would write it, of the sheet an `@import` of `url`
/// in a sheet at `base` (`None`: in the page) loads, as the second pass
/// asks the loader for it, or `None` where that can't be known.
pub(crate) fn import_target(base: Option<&str>, url: &str) -> Option<String> {
    imports::rebase(base, url, true)
}

/// The text of the style sheet a `<link>` to `href` that stays as written
/// applies, where surimono has it: what the loader gave for it in this
/// render (nothing, where it failed), or a `data:` URL's `text/css`. For the
/// guard over a page's links.
pub(crate) fn known_sheet(fetcher: &Fetcher<'_>, href: &base::Key<'_>) -> Option<Arc<str>> {
    if is_data(href) {
        return imports::decode_data_url(href).map(|(css, _)| Arc::from(css));
    }
    match fetcher.known(href)? {
        Ok(css) => Some(Arc::clone(css)),
        // The loader failed: Chromium gets nothing either (a server's 404).
        Err(ResourceFailureReason::Failed(_)) => Some(Arc::from("")),
        Err(_) => None,
    }
}
/// Each HTML `<link rel="stylesheet">` with an `href` outside a
/// `<template>` (where Chromium loads none), in tree order. One in another
/// namespace loads nothing either.
fn stylesheet_links(tree: &Tree) -> Vec<(usize, &str)> {
    tree.elements_named("link")
        .into_iter()
        .filter_map(|id| {
            let link = tree.element(id).filter(|l| l.is_html("link"))?;
            if in_template(tree, id) {
                return None;
            }
            let is_sheet = link.attr("rel").is_some_and(|rel| {
                rel.split_ascii_whitespace()
                    .any(|t| t.eq_ignore_ascii_case("stylesheet"))
            });
            Some((id, link.attr("href").filter(|_| is_sheet)?))
        })
        .collect()
}

/// `css`, or a comment if it is empty: a `<style>` with an `@import` that
/// applied nothing still has text, so `:empty` says what it said.
fn not_empty(css: String) -> String {
    if css.is_empty() {
        "/**/".to_owned()
    } else {
        css
    }
}

/// Whether `id` is inside an HTML `<template>`, where no sheet applies.
fn in_template(tree: &Tree, id: usize) -> bool {
    let mut at = tree.nodes[id].parent;
    while let Some(n) = at {
        if tree.element(n).is_some_and(|e| e.is_html("template")) {
            return true;
        }
        at = tree.nodes[n].parent;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn serve() -> ResourceLoader {
        ResourceLoader::new(["https://cdn.example/lib/", "exact.js"], |url| {
            Ok(url.as_bytes().to_vec())
        })
    }

    #[test]
    fn the_allowlist_matches_exactly_or_under_a_slash() {
        let l = serve();
        for ok in [
            "exact.js",
            "https://cdn.example/lib/a.js",
            "https://cdn.example/lib/x/y.js?v=1#z",
            "https://cdn.example/lib/a..b.js",
            "https://cdn.example/lib/a%20b.js",
            "https://cdn.example/lib/dir/",
        ] {
            assert!(l.allows(ok), "{ok}");
        }
        let assets = ResourceLoader::new(["assets/"], |_| Ok(Vec::new()));
        for no in [
            "assets//etc/passwd",
            "assets/%252e%252e/secret",
            "assets/a/..;/..;/secret",
            "assets/%00/x",
            "assets/%0a/x",
            "assets/x?/../../secret",
            "assets/x#/../../secret",
            "assets/C:/windows/x",
            "assets/.. /secret",
            "assets/..%20/secret",
            "assets/.../secret",
            "assets/ /secret",
            "assets/%20/secret",
            "assets/x/.. ",
        ] {
            assert!(!assets.allows(no), "{no}");
        }
        for no in [
            "https://cdn.example/lib//evil.test/a.js",
            "https://cdn.example/lib/a.js?next=../../b",
            "exact.js/",
            "exact.js?v=2",
            "https://cdn.example/lib",
            "https://cdn.example/libx/a.js",
            "https://cdn.example.evil.test/lib/a.js",
            "https://cdn.example/lib/../secret.js",
            "https://cdn.example/lib/a/../../secret.js",
            "https://cdn.example/lib/./a.js",
            "https://cdn.example/lib/%2e%2e/secret.js",
            "https://cdn.example/lib/%2E./secret.js",
            "https://cdn.example/lib/..%2Fsecret.js",
            "https://cdn.example/lib/..%5csecret.js",
            "https://cdn.example/lib/..\\secret.js",
            "https://cdn.example/lib/a\n.js",
            "/etc/passwd",
            "",
        ] {
            assert!(!l.allows(no), "{no:?}");
        }
    }

    #[test]
    fn without_a_loader_nothing_loads() {
        let mut f = Fetcher::new(None, 1 << 20);
        assert_eq!(f.script("a.js"), None);
        assert_eq!(f.failures.count, 1);
        assert_eq!(f.failures.kept[0].kind, ResourceKind::Script);
        assert_eq!(f.failures.kept[0].reason, ResourceFailureReason::NoLoader);
    }

    #[test]
    fn a_refused_url_never_reaches_the_function() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let l = ResourceLoader::new(["ok/"], move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
            Ok(Vec::new())
        });
        let mut f = Fetcher::new(Some(Source::Shared(&l)), 1 << 20);
        assert_eq!(f.script("no.js"), None);
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        assert_eq!(f.failures.kept[0].reason, ResourceFailureReason::NotAllowed);
        assert_eq!(f.script("ok/a.js").as_deref(), Some(""));
        assert_eq!(f.script("ok/a.js").as_deref(), Some(""));
        assert_eq!(calls.load(Ordering::Relaxed), 1, "once per URL");
    }

    #[test]
    fn failures_and_bad_bytes_are_typed() {
        let l = ResourceLoader::new(["x/"], |url| match url {
            "x/fail" => Err("gone".to_owned()),
            "x/panic" => panic!("loader bug"),
            "x/latin1" => Ok(vec![0xE9]),
            "x/bom" => Ok(b"\xEF\xBB\xBFa".to_vec()),
            _ => Ok(vec![b'y'; 100]),
        });
        let mut f = Fetcher::new(Some(Source::Shared(&l)), 150);
        assert_eq!(f.script("x/bom").as_deref(), Some("a"));
        for url in ["x/fail", "x/panic", "x/latin1"] {
            assert_eq!(f.script(url), None, "{url}");
        }
        assert_eq!(
            f.failures
                .kept
                .iter()
                .map(|e| e.reason.clone())
                .collect::<Vec<_>>(),
            [
                ResourceFailureReason::Failed("gone".into()),
                ResourceFailureReason::Failed("it panicked".into()),
                ResourceFailureReason::NotUtf8,
            ]
        );
        // The second copy of a repeated URL doesn't fit the budget.
        assert!(f.script("x/big").is_some());
        assert_eq!(f.script("x/big"), None);
        assert_eq!(f.failures.count, 4);
        assert_eq!(f.failures.kept[3].reason, ResourceFailureReason::TooLarge);
    }

    #[test]
    fn caps_stop_loading_and_the_page_goes_on() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let l = ResourceLoader::new(["x/"], move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
            Ok(Vec::new())
        });
        let mut f = Fetcher::new(Some(Source::Shared(&l)), 1 << 20);
        for i in 0..MAX_LOADS + 5 {
            let _ = f.script(&format!("x/{i}"));
        }
        assert_eq!(calls.load(Ordering::Relaxed), MAX_LOADS);
        assert_eq!(f.failures.count, 5);
        assert_eq!(
            f.failures.kept[0].reason,
            ResourceFailureReason::TooManyLoads
        );

        let mut f = Fetcher::new(Some(Source::Shared(&l)), 1 << 20);
        assert!(f.script("x/a").is_some());
        f.started = Instant::now().checked_sub(MAX_LOAD_TIME);
        assert!(f.started.is_some(), "the clock is older than the cap");
        assert_eq!(f.script("x/b"), None);
        assert_eq!(f.failures.kept[0].reason, ResourceFailureReason::OutOfTime);
    }

    #[test]
    fn a_repeat_that_cant_fit_costs_nothing() {
        // 50,000 uses of an 8 MiB file: copied before the check, 400 GB.
        let l = ResourceLoader::new(["x/"], |_| Ok(vec![b'a'; 8 << 20]));
        let mut f = Fetcher::new(Some(Source::Shared(&l)), 9 << 20);
        assert!(f.text(ResourceKind::Stylesheet, "x/a").is_some());
        let started = Instant::now();
        for _ in 0..50_000 {
            assert_eq!(f.text(ResourceKind::Stylesheet, "x/a"), None);
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(f.failures.count, 50_000);
        assert_eq!(f.failures.kept[0].reason, ResourceFailureReason::TooLarge);
    }

    #[test]
    fn reports_stay_small() {
        let mut f = Fetcher::new(None, 0);
        let long = "é".repeat(10_000);
        for _ in 0..1000 {
            let _ = f.script(&long);
        }
        assert_eq!(f.failures.count, 1000);
        assert_eq!(f.failures.kept.len(), MAX_KEPT_FAILURES);
        assert!(f.failures.kept[0].url.len() <= MAX_KEPT_BYTES);
    }

    #[test]
    fn a_page_with_no_import_or_data_sheet_is_seen_by_its_bytes() {
        let none = Sheets::default();
        for html in [
            "<style>@IMPORT 'a.css'</style>",
            "<link href=DATA:text/css,x>",
            "<style>@import url(a.css)",
        ] {
            assert!(none.may_import(html), "{html}");
        }
        for html in [
            "",
            "<style>@media print{}</style>",
            "data",
            "@impor",
            "dat:",
        ] {
            assert!(!none.may_import(html), "{html}");
        }
        let link = Sheets {
            loaded: vec![Loaded {
                id: 1,
                href: "a.css".into(),
                key: Arc::from("a.css"),
                css: "@Import 'b.css';".into(),
                deferred: false,
                charged: false,
            }],
            ..Sheets::default()
        };
        assert!(link.may_import(""));
    }

    #[test]
    fn from_map_serves_its_urls_and_no_others() {
        let l = ResourceLoader::from_map([("a.js", b"1".to_vec())]);
        let mut f = Fetcher::new(Some(Source::Shared(&l)), 1 << 20);
        assert_eq!(f.script("a.js").as_deref(), Some("1"));
        assert_eq!(f.script("b.js"), None);
        assert_eq!(f.failures.kept[0].reason, ResourceFailureReason::NotAllowed);
        assert!(format!("{l:?}").contains("a.js"));
    }
}
