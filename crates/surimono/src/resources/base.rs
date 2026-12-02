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

use std::borrow::Cow;

use super::imports::{rebase, scheme_of, trimmed};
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
    /// The page may have a `<base>`, and runs no script.
    Static,
    /// The page may run a script; `true` if the page as it came has a
    /// `<base>` element (or that couldn't be told), which a script may have
    /// removed.
    Scripted(bool),
}

/// The base each element of one parse of the page resolves against.
#[derive(Debug)]
pub(crate) struct Bases {
    /// The first `<base href>`'s value, as written.
    href: String,
    /// For each node of the tree: whether it comes after that `<base>`.
    after: Vec<bool>,
    /// Why no URL that depends on the base can be resolved, if so.
    unknown: Option<&'static str>,
}

impl Bases {
    /// The bases of `tree`, or `None` when every URL is as written (no
    /// `<base href>` and no reason to doubt it).
    pub(crate) fn of(tree: &Tree, hint: BaseHint, gate: &Gate<'_>) -> Result<Option<Self>, Error> {
        if hint == BaseHint::None {
            return Ok(None);
        }
        let mut found: Option<String> = None;
        let mut after = Vec::new();
        let mut policy = false;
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
                    found = Some(href.to_owned());
                    after = vec![false; tree.nodes.len()];
                }
                if e.is_html("meta") && base_policy(e) {
                    policy = true;
                }
            }
            stack.extend(node.children.iter().rev().copied());
        }
        let unknown = if let BaseHint::Scripted(had) = hint
            && (had || found.is_some())
        {
            Some(SCRIPTED)
        } else if found.is_none() {
            return Ok(None);
        } else if policy {
            Some("the page's Content-Security-Policy names base-uri, which may refuse its <base>")
        } else if found.as_ref().is_some_and(|h| h.len() > MAX_BASE_BYTES) {
            Some("the page's <base> is too long to resolve against")
        } else {
            None
        };
        Ok(Some(Self {
            href: found.unwrap_or_default(),
            after,
            unknown,
        }))
    }

    /// What the loader is asked for for `url`, written at the element `id`
    /// (a `<link>`'s `href`, or an `@import` of a sheet that element holds or
    /// links, already resolved against that sheet), or why it can't be
    /// known.
    pub(crate) fn key<'u>(&self, id: usize, url: &'u str) -> Result<Cow<'u, str>, &'static str> {
        if scheme_of(&trimmed(url)).is_some() {
            return Ok(Cow::Borrowed(url));
        }
        if let Some(why) = self.unknown {
            return Err(why);
        }
        if !self.after.get(id).copied().unwrap_or(false) {
            return Ok(Cow::Borrowed(url));
        }
        rebase(Some(&self.href), url, true)
            .map(Cow::Owned)
            .ok_or("its URL can't be resolved against the page's <base> as a browser would")
    }
}

/// [`Bases::key`] for a page that may have none.
pub(crate) fn key_of<'u>(
    bases: Option<&Bases>,
    id: usize,
    url: &'u str,
) -> Result<Cow<'u, str>, &'static str> {
    match bases {
        Some(bases) => bases.key(id, url),
        None => Ok(Cow::Borrowed(url)),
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
