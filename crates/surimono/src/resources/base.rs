//! The page's `<base href>`, for the URLs its stylesheets name (Q-PKG-14).
//!
//! A [`ResourceLoader`](super::ResourceLoader) is asked for URLs as the page
//! would write them with no base: relative to the page's own address. A
//! `<link>`'s `href` and a page `<style>`'s `@import` resolve against the
//! document's base URL, which the first HTML `<base>` with an `href` in tree
//! order sets (HTML §4.2.3, "frozen base URL"). So the loader is asked for
//! such a URL with that base applied ([`Bases::key`]): `<base href="sub/">`
//! then `<link href="a.css">` asks for `sub/a.css`, as Chromium fetches it.
//!
//! What resolves where, each measured in Chromium 153 by the URLs it fetched
//! and how it printed (the pages are the tests in `tests/base.rs`):
//!
//! - A link, and a `<style>`'s URLs and imports, resolve against the base
//!   in effect when the parser inserts them: the first `<base href>` before
//!   them in tree order, else the page's own address. A `<base>` later in
//!   the page, in `<head>` or `<body>`, changes nothing before it, and a
//!   `<base>` a script changes later doesn't fetch a link again or resolve
//!   a `<style>`'s URLs again.
//! - So a `<style>` a link becomes, in the link's place, resolves its URLs
//!   against the same base as the link's `href`: the rebasing of its
//!   `url()`s and `@import`s against the `href` as written stays right
//!   ([`super::imports::rebase`]), and only what the loader is asked for
//!   changes.
//! - A `<base>` in a `<template>`, in `<noscript>` (a page runs with
//!   scripting on), in SVG, or in a comment sets nothing; one with only
//!   `target` neither; a second one with an `href` neither. Query and
//!   fragment, a file name, `..` and `%2e%2e` segments, a root-relative,
//!   scheme-relative or absolute base, and spaces around it resolve as the
//!   URL parser says.
//! - Chromium ignores a `data:` or `javascript:` base, and one refused by a
//!   CSP `base-uri`, and loads nothing for a link under a base the URL
//!   parser refuses (`http://[x/`): those links stay as written below, which
//!   prints alike.
//!
//! Left as written, with [`ResourceFailureReason::LeftAsWritten`](super::ResourceFailureReason::LeftAsWritten),
//! every link whose URL depends on the base when it can't be known how
//! Chromium resolved it:
//!
//! - the page runs a script, which may have added, moved, changed or
//!   removed a `<base>`, or inserted a link while another was in effect
//!   (surimono's DOM runs scripts once the whole page is parsed, Chromium
//!   while it parses);
//! - a `Content-Security-Policy` `<meta>` names `base-uri`, which may refuse
//!   the base;
//! - the base is longer than [`MAX_BASE_BYTES`], or a URL can't be resolved
//!   against it with the answer checked against the URL parser for every
//!   page address ([`super::imports::rebase`]): a base with a backslash or a
//!   non-ASCII character, a `data:` or `javascript:` base, or one the URL
//!   parser refuses.
//!
//! An absolute URL (with a scheme) is the same against any base, and is
//! asked for as written in every case. A page with no `<base>` is not
//! looked at at all: the loader sees what it saw before.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use super::imports::{plain_segment, rebase, scheme_of, trimmed};
use crate::error::Error;
use crate::print::{Gate, Tree};

/// Longest `<base href>` resolved against: a URL longer than this is no
/// address a printer fetches from (Chromium's own cap is 2 MiB), and each
/// link's URL is joined to it.
pub(crate) const MAX_BASE_BYTES: usize = 8 * 1024;

/// Nodes walked between two looks at the gate.
const GATE_NODES: usize = 1 << 14;

/// Why links stay as written when the page's scripts ran.
pub(crate) const SCRIPTED: &str =
    "the page has a <base> and runs a script, which may change what its links resolve against";

/// What the page is known to have, before its printer's tree is read: see
/// [`crate::print::base_hint`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BaseHint {
    /// Neither the page nor its output has the text `<base`: nothing to do.
    None,
    /// The page may have a `<base>`, and runs no script; `true` if the
    /// parser fostered its first `<base href>` out of a table, ahead of
    /// what it inserted first ([`fostered`]).
    Static(bool),
    /// The page may run a script; `true` if the page as it came has a
    /// `<base>` element (or that couldn't be told), which a script may have
    /// removed.
    Scripted(bool),
}

/// Most distinct URLs one page joins to its base by the checked path
/// ([`rebase`], a URL parse per page address checked, up to tens of µs
/// with a long base); past it, links whose URL needs one stay as written.
pub(crate) const MAX_CHECKED_JOINS: usize = 256;
/// Most bytes of joined URLs one page holds (each distinct URL once, shared
/// by every link to it), charged to the render's room as they are made;
/// past it, links whose URL isn't joined yet stay as written.
pub(crate) const MAX_JOINED_BYTES: usize = 1 << 20;

/// Why a link stays when the page's joins are used up.
const TOO_MANY: &str =
    "the page's <base> has more URLs to resolve against it than one page may have";

/// What the loader is asked for for a URL: as written, or joined to the
/// page's base, shared by every link to it.
#[derive(Debug, Clone)]
pub(crate) enum Key<'u> {
    Written(&'u str),
    Joined(Arc<str>),
}

impl std::ops::Deref for Key<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        match self {
            Self::Written(url) => url,
            Self::Joined(url) => url,
        }
    }
}

impl Key<'_> {
    /// The key every link to its URL shares, if it was joined.
    pub(crate) fn joined(&self) -> Option<&Arc<str>> {
        match self {
            Self::Written(_) => None,
            Self::Joined(url) => Some(url),
        }
    }

    /// The key, to keep: a joined one is shared, not copied.
    pub(crate) fn shared(&self) -> Arc<str> {
        match self {
            Self::Written(url) => Arc::from(*url),
            Self::Joined(url) => Arc::clone(url),
        }
    }
}

/// The base each element of one parse of the page resolves against.
#[derive(Debug)]
pub(crate) struct Bases {
    /// The first `<base href>`'s value, as written.
    href: String,
    /// Its directory, where it is plain ([`plain_base_dir`]): a plain URL
    /// is joined to it as text.
    plain: Option<String>,
    /// For each node of the tree: whether it resolves against that `<base>`.
    after: Vec<bool>,
    /// Why no URL that depends on the base can be resolved, if so.
    unknown: Option<&'static str>,
    /// Each URL joined so far.
    joined: RefCell<HashMap<Box<str>, Join>>,
    /// Checked joins made, and bytes of joined URLs held.
    checked: Cell<usize>,
    bytes: Cell<usize>,
}

/// A URL joined to the base.
#[derive(Debug)]
struct Join {
    /// The joined URL, or `None`: it can't be joined.
    key: Option<Arc<str>>,
    /// Bytes it holds not yet charged to the render ([`Bases::pay`]).
    unpaid: usize,
}

impl Bases {
    /// The bases of `tree`, or `None` when every URL is as written (no
    /// `<base href>` and no reason to doubt it). Out of time it says every
    /// URL that depends on a base is unknown: only a cancel is an error.
    pub(crate) fn of(tree: &Tree, hint: BaseHint, gate: &Gate<'_>) -> Result<Option<Self>, Error> {
        if hint == BaseHint::None {
            return Ok(None);
        }
        match Self::read(tree, hint, gate) {
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Err(_) => Ok(Some(Self::new(
                String::new(),
                Vec::new(),
                Some("the time limit came before the page's <base> was read"),
            ))),
            Ok(bases) => Ok(bases),
        }
    }

    fn new(href: String, after: Vec<bool>, unknown: Option<&'static str>) -> Self {
        Self {
            plain: plain_base_dir(&href).map(str::to_owned),
            href,
            after,
            unknown,
            joined: RefCell::new(HashMap::new()),
            checked: Cell::new(0),
            bytes: Cell::new(0),
        }
    }

    fn read(tree: &Tree, hint: BaseHint, gate: &Gate<'_>) -> Result<Option<Self>, Error> {
        let mut found: Option<(usize, String)> = None;
        let mut after = Vec::new();
        let mut policy = false;
        let mut math = false;
        let mut stack = vec![0];
        let mut walked = 0usize;
        while let Some(n) = stack.pop() {
            walked += 1;
            if walked.is_multiple_of(GATE_NODES) {
                gate.check()?;
            }
            if found.is_some() {
                after[n] = true;
            }
            let node = &tree.nodes[n];
            if let Some(e) = tree.element(n) {
                // A template's contents and a `<noscript>`'s (text in a page
                // with scripting on) set nothing.
                if e.is_html("template") || e.is_html("noscript") {
                    continue;
                }
                if found.is_none()
                    && e.is_html("base")
                    && let Some(href) = e.attr("href")
                {
                    found = Some((n, href.to_owned()));
                    after = vec![false; tree.nodes.len()];
                }
                if e.is_html("meta") && base_policy(e) {
                    policy = true;
                }
                // Chromium reads a `base` in an `annotation-xml` as HTML's
                // (`r-math-ann`); this parse keeps it MathML's.
                if e.local() == "base" && e.name.ns == html5ever::ns!(mathml) {
                    math = true;
                }
            }
            stack.extend(node.children.iter().rev().copied());
        }
        if let Some((base, _)) = &found
            && hint == BaseHint::Static(true)
        {
            fostered(tree, *base, &mut after, gate)?;
        }
        let unknown = if let BaseHint::Scripted(had) = hint
            && (had || found.is_some())
        {
            Some(SCRIPTED)
        } else if math {
            Some("the page has a MathML <base>, which a browser may read as HTML's")
        } else if found.is_none() {
            return Ok(None);
        } else if policy {
            Some("the page's Content-Security-Policy names base-uri, which may refuse its <base>")
        } else if found
            .as_ref()
            .is_some_and(|(_, h)| h.len() > MAX_BASE_BYTES)
        {
            Some("the page's <base> is too long to resolve against")
        } else {
            None
        };
        let href = found.map(|(_, h)| h).unwrap_or_default();
        Ok(Some(Self::new(href, after, unknown)))
    }

    /// What the loader is asked for for `url`, written at the element `id`
    /// (a `<link>`'s `href`, or an `@import` of a sheet that element holds or
    /// links, already resolved against that sheet), or why it can't be
    /// known. Each distinct URL is joined once, within
    /// [`MAX_CHECKED_JOINS`] and [`MAX_JOINED_BYTES`].
    pub(crate) fn key<'u>(&self, id: usize, url: &'u str) -> Result<Key<'u>, &'static str> {
        if scheme_of(&trimmed(url)).is_some() {
            return Ok(Key::Written(url));
        }
        if let Some(why) = self.unknown {
            return Err(why);
        }
        if !self.after.get(id).copied().unwrap_or(false) {
            return Ok(Key::Written(url));
        }
        if let Some(known) = self.joined.borrow().get(url) {
            return known.key.clone().map(Key::Joined).ok_or(UNRESOLVED);
        }
        let joined = match &self.plain {
            Some(dir) if url.split('/').all(plain_segment) => format!("{dir}{url}"),
            _ => {
                if self.checked.get() >= MAX_CHECKED_JOINS {
                    return Err(TOO_MANY);
                }
                self.checked.set(self.checked.get() + 1);
                match rebase(Some(&self.href), url, true) {
                    Some(joined) => joined,
                    None => {
                        self.remember(url, None, 0);
                        return Err(UNRESOLVED);
                    }
                }
            }
        };
        let bytes = self.bytes.get() + joined.len() + url.len();
        if bytes > MAX_JOINED_BYTES {
            return Err(TOO_MANY);
        }
        self.bytes.set(bytes);
        let unpaid = joined.len() + url.len();
        let joined: Arc<str> = Arc::from(joined);
        self.remember(url, Some(Arc::clone(&joined)), unpaid);
        Ok(Key::Joined(joined))
    }

    fn remember(&self, url: &str, key: Option<Arc<str>>, unpaid: usize) {
        self.joined
            .borrow_mut()
            .insert(Box::from(url), Join { key, unpaid });
    }

    /// Whether what the join of `url` holds is paid for: `charge` is asked
    /// for it until it agrees, so every link to a URL whose charge was
    /// refused is refused alike, and a link to one paid for costs nothing.
    pub(crate) fn pay(&self, url: &str, charge: impl FnOnce(usize) -> bool) -> bool {
        let mut joined = self.joined.borrow_mut();
        let Some(join) = joined.get_mut(url).filter(|j| j.unpaid > 0) else {
            return true;
        };
        if charge(join.unpaid) {
            join.unpaid = 0;
            true
        } else {
            false
        }
    }

    /// Checked joins made so far.
    #[cfg(test)]
    pub(crate) fn checked(&self) -> usize {
        self.checked.get()
    }

    /// Bytes of joined URLs held.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes.get()
    }
}

/// Why a link whose URL can't be joined to the base stays.
const UNRESOLVED: &str = "its URL can't be resolved against the page's <base> as a browser would";

/// Clears `after` for what may have been inserted before the `<base>` at
/// `base` though it comes after it in tree order, on a page whose parser
/// fostered that `<base>` out of a table ([`was_fostered`] on the page as it
/// came): it lands just before the table, so a link or a `<style>` in the
/// table, which the parser inserted first and Chromium resolved against
/// the page's address, comes after it (`r-foster`, `r-foster-caption`,
/// `r2-foster-style-import`). Every element in that table, the first after
/// the base, is then asked for as written, as before bases were followed:
/// which of them the parser met first can't be told from the output's tree.
fn fostered(tree: &Tree, base: usize, after: &mut [bool], gate: &Gate<'_>) -> Result<(), Error> {
    let Some(parent) = tree.nodes[base].parent else {
        return Ok(());
    };
    let siblings = &tree.nodes[parent].children;
    let Some(at) = siblings.iter().position(|&c| c == base) else {
        return Ok(());
    };
    let mut walked = 0usize;
    for &sibling in &siblings[at + 1..] {
        if !tree.element(sibling).is_some_and(|e| e.is_html("table")) {
            continue;
        }
        let mut stack = vec![sibling];
        while let Some(n) = stack.pop() {
            walked += 1;
            if walked.is_multiple_of(GATE_NODES) {
                gate.check()?;
            }
            if let Some(slot) = after.get_mut(n) {
                *slot = false;
            }
            stack.extend(tree.nodes[n].children.iter().copied());
        }
        // Only the table it was fostered out of, the first after it: a later
        // one the parser made after the base (`df-table-after-base-later`).
        break;
    }
    Ok(())
}

/// Whether the parser fostered the first `<base href>` of `tree`, a parse
/// of the page as it came, out of a table: it is before a sibling table
/// it was made after (the parse's nodes are numbered as they are made).
pub(crate) fn was_fostered(tree: &Tree) -> bool {
    let mut stack = vec![0];
    while let Some(n) = stack.pop() {
        if let Some(e) = tree.element(n) {
            if e.is_html("template") || e.is_html("noscript") {
                continue;
            }
            if e.is_html("base") && e.attr("href").is_some() {
                let Some(parent) = tree.nodes[n].parent else {
                    return false;
                };
                let siblings = &tree.nodes[parent].children;
                let at = siblings
                    .iter()
                    .position(|&c| c == n)
                    .unwrap_or(siblings.len());
                return siblings
                    .iter()
                    .skip(at + 1)
                    .any(|&s| s < n && tree.element(s).is_some_and(|e| e.is_html("table")));
            }
        }
        stack.extend(tree.nodes[n].children.iter().rev().copied());
    }
    false
}

/// The directory of a base of plain segments ([`plain_segment`]): an
/// optional leading `/` or some `../`, plain directories, and a plain file
/// name or none. A plain URL joined to it as text is what the checked path
/// gives: no dot segment, `:`, `?`, `#`, `%` or `\` in either.
fn plain_base_dir(base: &str) -> Option<&str> {
    let cut = base.rfind('/').map_or(0, |i| i + 1);
    let (dir, file) = base.split_at(cut);
    if !(file.is_empty() || plain_segment(file)) {
        return None;
    }
    let mut rest = dir;
    if let Some(r) = rest.strip_prefix('/') {
        // `//` starts a host: `//cdn.example` + `a.css` is not
        // `//a.css` (review of #226, B3).
        if r.starts_with('/') {
            return None;
        }
        rest = r;
    } else {
        while let Some(r) = rest.strip_prefix("../") {
            rest = r;
        }
    }
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    (rest.is_empty() || rest.split('/').all(plain_segment)).then_some(dir)
}

/// [`Bases::key`] for a page that may have none.
pub(crate) fn key_of<'u>(
    bases: Option<&Bases>,
    id: usize,
    url: &'u str,
) -> Result<Key<'u>, &'static str> {
    match bases {
        Some(bases) => bases.key(id, url),
        None => Ok(Key::Written(url)),
    }
}

/// Whether `e`, a `<meta>`, is a Content-Security-Policy with a `base-uri`
/// directive (CSP 3 §6.3.1), in any case.
fn base_policy(e: &crate::print::Element) -> bool {
    let csp = e.attrs.iter().any(|a| {
        a.name.local.as_ref().eq_ignore_ascii_case("http-equiv")
            && a.value
                .trim()
                .eq_ignore_ascii_case("content-security-policy")
    });
    csp && e.attr("content").is_some_and(|policy| {
        policy.split(';').any(|d| {
            d.split_ascii_whitespace()
                .next()
                .is_some_and(|n| n.eq_ignore_ascii_case("base-uri"))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page's bases with one element after `href` (node 1).
    fn after(href: &str) -> Bases {
        Bases::new(href.to_owned(), vec![false, true], None)
    }

    /// The plain path gives what the checked path gives (and so what the URL
    /// parser gives for every page address: `rebase`'s check).
    #[test]
    fn a_plain_base_joins_as_the_checked_path_does() {
        for base in [
            "sub/",
            "sub",
            "/c/sub/",
            "../../c/sub/x.html",
            "a/b/c/",
            "/",
            "../",
        ] {
            assert!(plain_base_dir(base).is_some(), "{base}");
            for url in ["a.css", "css/a.css", "x-y_z~!$&'()*+,;=@.css"] {
                let plain = after(base).key(1, url).map(|k| k.to_string());
                assert_eq!(plain.ok(), rebase(Some(base), url, true), "{base} {url}");
            }
        }
        // B3 of #226's review: `//host` is a host, not a directory.
        assert_eq!(
            after("//attack.surimono.test")
                .key(1, "c/sub/a.css")
                .map(|k| k.to_string()),
            Ok("//attack.surimono.test/c/sub/a.css".to_owned())
        );
        assert!(after("//").key(1, "a.css").is_err());
        for base in [
            "//h/x/",
            "//",
            "//h",
            "//cdn.example",
            "///x/",
            "\\\\h/",
            "/\\h/",
            "\\/h/",
            " //h/",
            "\t//h/",
            "/\t/h",
            "\u{1}//h/",
            "sub/?q",
            "sub/#f",
            "./sub/",
            "sub//",
            "a:b/",
            "sub\\",
            " sub/",
            "%2e/",
        ] {
            assert!(plain_base_dir(base).is_none(), "{base}");
        }
    }

    /// B2 of #226's review: 20,000 links under a long base cost a bounded
    /// number of joins and bytes, whatever their URLs: one join per distinct
    /// URL, at most `MAX_CHECKED_JOINS` checked ones, at most
    /// `MAX_JOINED_BYTES` held; past them the links stay as written.
    #[test]
    fn links_under_a_long_base_take_a_bounded_number_of_joins() {
        let long = "segment/".repeat(940);
        // The same URL 20,000 times: one join.
        let bases = after(&long);
        for _ in 0..20_000 {
            assert!(bases.key(1, "a.css").is_ok());
        }
        assert_eq!(bases.bytes(), long.len() + 2 * "a.css".len());
        // Paid once: a refused charge is asked again, a paid one never.
        let mut asked = Vec::new();
        assert!(!bases.pay("a.css", |b| {
            asked.push(b);
            false
        }));
        assert!(bases.pay("a.css", |b| {
            asked.push(b);
            true
        }));
        assert!(bases.pay("a.css", |b| {
            asked.push(b);
            false
        }));
        assert_eq!(asked, [bases.bytes(), bases.bytes()]);
        // 20,000 distinct URLs, plain: joined until the bytes run out.
        let bases = after(&long);
        let ok = (0..20_000)
            .filter(|i| bases.key(1, &format!("{i}.css")).is_ok())
            .count();
        assert!(bases.bytes() <= MAX_JOINED_BYTES);
        // About 7.5 KB a URL: 139 of them fit in 1 MiB.
        assert!((130..=140).contains(&ok), "{ok}");
        assert_eq!(bases.checked(), 0);
        // A base that isn't plain: at most `MAX_CHECKED_JOINS` checked.
        let bases = after(&format!("{long}?q"));
        let ok = (0..20_000)
            .filter(|i| bases.key(1, &format!("{i}.css")).is_ok())
            .count();
        assert!(ok <= MAX_CHECKED_JOINS);
        assert_eq!(bases.checked(), MAX_CHECKED_JOINS);
        // Elements before the base, absolute URLs and a repeat cost nothing.
        assert!(matches!(bases.key(0, "x.css"), Ok(Key::Written("x.css"))));
        assert!(matches!(
            bases.key(1, "https://h/x.css"),
            Ok(Key::Written(_))
        ));
        assert!(bases.key(1, "0.css").is_err());
        assert_eq!(bases.checked(), MAX_CHECKED_JOINS);
    }
}
