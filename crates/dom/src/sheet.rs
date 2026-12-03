//! The little of CSSOM a page gets: `sheet`, `cssRules`, `insertRule`, `deleteRule`.
//!
//! CSS-in-JS writes rules with `insertRule` into a `<style>` whose text stays empty,
//! so nothing would reach the printer unless the output carries them. A sheet's
//! rules are read from the text with cssparser's tokens, the way the printer's
//! parser divides them, and stylo never sees them here: a stylo parse can't be
//! stopped. The script's view is in `glue_sheet.js`, in the heap. A sheet that has
//! been edited has its rules here as well, charged, and `to_html` writes those in
//! place of the element's text until its text next changes: a browser makes a new
//! sheet then, even for the same text, so what tells is a generation, not a compare.

use std::sync::Arc;

use cssparser::{Parser, ParserInput, Token};
use html5ever::ns;
use surimono_webidl::runtime::{BindingError, BindingResult, ObjectId};

use std::fmt::Write as _;

use surimono_core::SandboxError;

use crate::DomError;
use crate::document::{Document, Kind};
use crate::media::{Env, match_media};

/// What one rule is charged beyond its text.
const RULE_COST: usize = 64;
/// CSSOM's `type` of the rules whose place in a sheet is fixed.
const KIND_IMPORT: u16 = 3;
const KIND_NAMESPACE: u16 = 10;

/// A style element's edited rules.
pub(crate) struct EditedSheet {
    /// The element's generation they came from; see [`Document::style_changed`].
    generation: u32,
    /// What the rules are charged.
    cost: usize,
    rules: Vec<String>,
}

/// One top-level rule.
#[derive(Debug, PartialEq, Eq)]
struct Rule {
    /// CSSOM's `type`: 1 for a style rule, 0 for what has none.
    kind: u16,
    /// A style rule's selector, an at-rule's name and prelude.
    prelude: String,
    /// What is in the block, with `None` for a statement such as `@import`.
    body: Option<String>,
}

/// CSS Syntax ends what is open at the end of its input without an error. Written out
/// before anything else, that would swallow what follows, so `text` comes back with
/// each open comment, string, `url(` and bracket closed, and without an escape that
/// has nothing to escape. Linear, with a stack as deep as `text` is long.
fn closed(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut open: Vec<u8> = Vec::new();
    let mut i = 0;
    let mut end = bytes.len();
    let mut tail = String::new();
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                if i + 1 == bytes.len() {
                    end = i;
                }
                i += 2;
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                match text[i + 2..].find("*/") {
                    Some(at) => i += at + 4,
                    None => {
                        tail.push_str("*/");
                        break;
                    }
                }
                continue;
            }
            quote @ (b'"' | b'\'') => {
                i += 1;
                loop {
                    match bytes.get(i) {
                        None => {
                            tail.push(char::from(quote));
                            break;
                        }
                        Some(b'\\') if i + 1 == bytes.len() => {
                            end = i;
                            i += 1;
                        }
                        Some(b'\\') => i += 2,
                        // A newline ends a bad string, which is closed.
                        Some(b'\n' | b'\r' | 0x0C) => break,
                        Some(&c) => {
                            i += 1;
                            if c == quote {
                                break;
                            }
                        }
                    }
                }
                continue;
            }
            b'(' => {
                let unquoted = i >= 3
                    && text
                        .get(i - 3..i)
                        .is_some_and(|n| n.eq_ignore_ascii_case("url"))
                    && !bytes[i + 1..]
                        .iter()
                        .find(|b| !b.is_ascii_whitespace())
                        .is_some_and(|b| matches!(b, b'"' | b'\''));
                if unquoted {
                    i += 1;
                    loop {
                        match bytes.get(i) {
                            None => {
                                tail.push(')');
                                break;
                            }
                            Some(b'\\') if i + 1 == bytes.len() => {
                                end = i;
                                i += 1;
                            }
                            Some(b'\\') => i += 2,
                            Some(b')') => {
                                i += 1;
                                break;
                            }
                            Some(_) => i += 1,
                        }
                    }
                    continue;
                }
                open.push(b')');
            }
            b'[' => open.push(b']'),
            b'{' => open.push(b'}'),
            c @ (b')' | b']' | b'}') => {
                if open.last() == Some(&c) {
                    open.pop();
                }
            }
            _ => {}
        }
        i += 1;
    }
    let mut out = String::with_capacity(end + tail.len() + open.len());
    out.push_str(&text[..end]);
    out.push_str(&tail);
    out.extend(open.iter().rev().map(|&c| char::from(c)));
    out
}

impl Rule {
    /// CSSOM "serialize a CSS rule", as far as text allows: nothing inside a
    /// block is parsed, so it stays as written.
    fn text(&self) -> String {
        match self.body.as_deref().map(closed).as_deref() {
            None => format!("{};", closed(&self.prelude)),
            Some("") => format!("{} {{ }}", self.prelude),
            Some(b) if b.ends_with(';') || b.ends_with('}') || b.ends_with("*/") => {
                format!("{} {{ {b} }}", self.prelude)
            }
            Some(b) => format!("{} {{ {b}; }}", self.prelude),
        }
    }
}

/// CSSOM's `type` for an at-rule, or `None` for a name CSS doesn't have, which a
/// parser drops.
fn at_rule_kind(name: &str) -> Option<u16> {
    Some(match name.to_ascii_lowercase().as_str() {
        "import" => 3,
        "media" => 4,
        "font-face" => 5,
        "page" => 6,
        "keyframes" | "-webkit-keyframes" => 7,
        "namespace" => 10,
        "counter-style" => 11,
        "supports" => 12,
        "font-feature-values" => 14,
        "container"
        | "layer"
        | "property"
        | "scope"
        | "starting-style"
        | "font-palette-values"
        | "position-try"
        | "view-transition" => 0,
        _ => return None,
    })
}

/// CSS Cascade and Namespaces: `@import` is a statement that comes before all but
/// other imports and `@layer` statements, and `@namespace` a statement after imports
/// and before all else. What is out of place is dropped.
#[cfg(test)]
fn in_order(rules: Vec<Rule>) -> Vec<Rule> {
    let mut order = Order::default();
    rules.into_iter().filter(|r| order.keeps(r)).collect()
}

/// [`in_order`] one rule at a time.
#[derive(Default)]
struct Order {
    imports_over: bool,
    namespaces_over: bool,
}

impl Order {
    fn keeps(&mut self, rule: &Rule) -> bool {
        let keep = match rule.kind {
            KIND_IMPORT => !self.imports_over,
            KIND_NAMESPACE => !self.namespaces_over,
            _ => true,
        };
        match rule.kind {
            KIND_IMPORT => {}
            KIND_NAMESPACE => self.imports_over = true,
            0 if rule.body.is_none() => {}
            _ => {
                self.imports_over = true;
                self.namespaces_over = true;
            }
        }
        keep
    }
}

/// Whether an at-rule of `kind` may take the shape it has: a statement for `@import`
/// and `@namespace`, a block for the rest, and `@layer`, of type 0, either.
fn shape_fits(kind: u16, name_is_layer: bool, has_block: bool) -> bool {
    match kind {
        KIND_IMPORT | KIND_NAMESPACE => !has_block,
        _ => has_block || name_is_layer,
    }
}

/// The rules of `text`, in order. What isn't a rule is dropped, as a parser does.
/// Unbounded: for tests; the page's paths go through [`top_level_rules`] with an
/// [`Order`], stoppably and charged.
#[cfg(test)]
fn parse_rules(text: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    let _ = top_level_rules(text, &mut |_| Ok(()), &mut |r| {
        rules.push(r);
        Ok(())
    });
    in_order(rules)
}

/// The top-level rules of `text`, each given to `each` as it is found, with
/// `poll` asked before each for the bytes read so far, so a long sheet's
/// parse can be stopped; either one's error ends it.
fn top_level_rules(
    text: &str,
    poll: &mut dyn FnMut(usize) -> BindingResult<()>,
    each: &mut dyn FnMut(Rule) -> BindingResult<()>,
) -> BindingResult<()> {
    let mut input = ParserInput::new(text);
    let mut parser = Parser::new(&mut input);
    loop {
        poll(parser.position().byte_index())?;
        let start = parser.position();
        let mut kind = Some(1);
        let mut first = true;
        // How much of what follows `start` is the prelude, in bytes.
        let mut prelude_len = None;
        let mut body = None;
        let mut layer = false;
        let mut semicolon = false;
        loop {
            // Where a token starts is only known once it is read: after a
            // `(`, a `[` or a function, the parser is still inside the
            // brackets until the next read skips to their end. So the prelude
            // is measured back from the end of the `;` or `{` that ends it,
            // each one byte.
            let token = match parser.next_including_whitespace_and_comments() {
                Ok(t) => t.clone(),
                Err(_) => {
                    // The end of the input ends a statement.
                    if kind != Some(1) && !first {
                        prelude_len = Some(parser.slice_from(start).len());
                    }
                    break;
                }
            };
            match token {
                Token::WhiteSpace(_) | Token::Comment(_) | Token::CDO | Token::CDC if first => {}
                Token::AtKeyword(name) if first => {
                    first = false;
                    layer = name.eq_ignore_ascii_case("layer");
                    kind = at_rule_kind(&name);
                }
                Token::Semicolon if kind != Some(1) => {
                    prelude_len = Some(parser.slice_from(start).len() - 1);
                    break;
                }
                Token::Semicolon => {
                    first = false;
                    semicolon = true;
                }
                Token::CurlyBracketBlock => {
                    prelude_len = Some(parser.slice_from(start).len() - 1);
                    let mut from = None;
                    let parsed: Result<(), cssparser::ParseError<'_, ()>> = parser
                        .parse_nested_block(|p| {
                            let begin = p.position();
                            while p.next_including_whitespace_and_comments().is_ok() {}
                            from = Some(p.slice_from(begin).trim().to_owned());
                            Ok(())
                        });
                    if parsed.is_ok() {
                        body = from;
                    }
                    break;
                }
                _ => first = false,
            }
        }
        let Some(len) = prelude_len else {
            return Ok(());
        };
        let prelude = clean(&parser.slice_from(start)[..len]);
        let fits = |k: u16| {
            if k == 1 {
                body.is_some() && !semicolon
            } else {
                shape_fits(k, layer, body.is_some())
            }
        };
        if !prelude.is_empty()
            && let Some(kind) = kind.filter(|&k| fits(k))
        {
            each(Rule {
                kind,
                prelude,
                body,
            })?;
        }
    }
}

/// A prelude with no surrounding space or comments or `<!--`.
fn clean(text: &str) -> String {
    let mut s = text.trim();
    loop {
        if let Some(r) = s.strip_prefix("<!--").or_else(|| s.strip_prefix("-->")) {
            s = r.trim_start();
        } else if let Some(r) = s.strip_prefix("/*") {
            s = r.split_once("*/").map_or("", |(_, b)| b).trim_start();
        } else {
            return s.to_owned();
        }
    }
}

/// `text` with each NUL made U+FFFD, as CSS Syntax's preprocessing does, copied only
/// if it has one.
fn without_nul(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains('\0') {
        std::borrow::Cow::Owned(text.replace('\0', "\u{fffd}"))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// CSSOM "parse a CSS rule": `\0kind\0prelude\0text`, or `None` unless `text` is
/// exactly one rule. Stops at a second rule, so a long `text` makes one rule's
/// record at most.
pub(crate) fn one_rule(text: &str) -> Option<String> {
    let text = without_nul(text);
    let mut order = Order::default();
    let mut found = None;
    let mut two = false;
    let _ = top_level_rules(&text, &mut |_| Ok(()), &mut |rule| {
        if !order.keeps(&rule) {
            return Ok(());
        }
        if found.is_some() {
            two = true;
            return Err(BindingError::TypeError(String::new()));
        }
        found = Some(rule);
        Ok(())
    });
    let rule = found.filter(|_| !two)?;
    Some(format!(
        "\0{}\0{}\0{}",
        rule.kind,
        rule.prelude,
        rule.text()
    ))
}

/// Why [`Document::write_rules`] stopped.
enum Stopped {
    /// The answer would pass what it may take.
    Room,
    /// The time limit, or another error of the poll.
    Poll(BindingError),
}

/// A `<link rel="stylesheet">`'s sheet, given before the page's scripts run
/// (HTML §4.2.4 "link type stylesheet", P2-DOM-26). Chromium makes a parser's
/// script wait for the style sheets pending before it ("script-blocking style
/// sheet"), so the script sees them; surimono's DOM has the whole page before
/// any script, so every link the parser made has its sheet from the start.
pub(crate) struct LinkSheet {
    /// What the caller's loader gave: empty for a sheet that didn't load,
    /// which Chromium 153 makes an empty sheet of (a 404, a `text/plain`
    /// answer).
    text: Arc<str>,
    /// It blocked the parser's scripts: no `alternate`, and a `media` that
    /// matches the window. The others load while the page does, and are there
    /// by `load` (Chromium 153: null at the parser's scripts and at
    /// `DOMContentLoaded`, a sheet at `load`). Read when a script first asks,
    /// under its time limit, so a page whose scripts don't ask pays nothing.
    blocking: Option<bool>,
    /// What it is charged.
    cost: usize,
}

/// What a linked sheet's record is charged; its text is the caller's,
/// shared, and charged to the caller's limits.
const LINK_SHEET_COST: usize = 64;

fn no_element() -> BindingError {
    BindingError::TypeError("not a style element".to_owned())
}

impl Document {
    /// What a sheet is read from: the text of the element's own Text children, as
    /// HTML's "child text content" says.
    pub(crate) fn style_text(&self, id: usize) -> String {
        let mut out = String::new();
        for &c in self.children(id) {
            if self.kind(c) == Some(Kind::Text) {
                out.push_str(self.char_data(c));
            }
        }
        out
    }

    /// A style element's sheet generation, tracked from now on. Each change of its
    /// children or of their text makes it a new sheet, so a page with no sheet read
    /// pays one `is_empty` per mutation.
    pub(crate) fn style_generation(&mut self, this: ObjectId) -> BindingResult<u32> {
        let id = self.node_of(this)?;
        Ok(*self.style_generations.entry(id).or_insert(1))
    }

    /// The text under style element `parent`, if it is one a sheet was read from,
    /// has changed. `parent` is any node.
    pub(crate) fn style_changed(&mut self, parent: usize) {
        if !self.style_generations.is_empty()
            && let Some(g) = self.style_generations.get_mut(&parent)
        {
            *g = g.wrapping_add(1);
            self.sheet_texts = self.sheet_texts.wrapping_add(1);
        }
    }

    /// For the glue's cache of `document.styleSheets`: a number that changes
    /// with every change a live list sees and every new text of a style
    /// element a sheet was read from, so a loop over the list isn't quadratic.
    pub(crate) fn sheets_version(&mut self) -> BindingResult<f64> {
        let v = self.version.wrapping_add(self.sheet_texts) & ((1 << 52) - 1);
        // Below 2^52: exact as a double.
        Ok(v as f64)
    }

    /// Makes the rules of style element `id` editable here, from its text.
    fn edited(&mut self, id: usize) -> BindingResult<()> {
        let generation = self.style_generations.get(&id).copied().unwrap_or(0);
        if self
            .sheets
            .get(&id)
            .is_some_and(|s| s.generation == generation)
        {
            return Ok(());
        }
        self.sheets_forget(id);
        // Each rule's text as it is found, stopped once they pass the room
        // they are charged to, and at the time limit.
        let text = self.style_text(id);
        let room = self.text_room();
        let mut rules = Vec::new();
        let mut order = Order::default();
        let mut cost = 0usize;
        let mut read = 0usize;
        let doc = &*self;
        let parsed = top_level_rules(
            &text,
            &mut |at| {
                let work = at.saturating_sub(read) / 64 + 1;
                read = at;
                doc.poll_by(work)
            },
            &mut |rule| {
                if order.keeps(&rule) {
                    let t = rule.text();
                    cost = cost.saturating_add(t.len() + RULE_COST);
                    if cost > room {
                        return Err(BindingError::TypeError(String::new()));
                    }
                    rules.push(t);
                }
                Ok(())
            },
        );
        drop(text);
        if cost > room {
            drop(rules);
            // Fails, with the document's text limit as the call's fault.
            let _ = self.charge_record(cost);
            return Err(no_element());
        }
        parsed?;
        if self.charge_record(cost).is_none() {
            return Err(no_element());
        }
        self.sheets.insert(
            id,
            EditedSheet {
                generation,
                cost,
                rules,
            },
        );
        Ok(())
    }

    fn sheets_forget(&mut self, id: usize) {
        if let Some(old) = self.sheets.remove(&id) {
            self.credit_record(old.cost);
        }
    }

    /// `insertRule`, once the glue has checked it. `text` is a rule's own.
    pub(crate) fn sheet_insert(
        &mut self,
        this: ObjectId,
        index: u32,
        text: String,
    ) -> BindingResult<()> {
        let id = self.node_of(this)?;
        self.edited(id)?;
        let cost = text.len() + RULE_COST;
        if self.charge_record(cost).is_none() {
            return Err(no_element());
        }
        let sheet = self.sheets.get_mut(&id).ok_or_else(no_element)?;
        let at = (index as usize).min(sheet.rules.len());
        sheet.rules.insert(at, text);
        self.layout_epoch += 1;
        sheet.cost += cost;
        Ok(())
    }

    /// `deleteRule`.
    pub(crate) fn sheet_delete(&mut self, this: ObjectId, index: u32) -> BindingResult<()> {
        let id = self.node_of(this)?;
        self.edited(id)?;
        self.layout_epoch += 1;
        let sheet = self.sheets.get_mut(&id).ok_or_else(no_element)?;
        if (index as usize) < sheet.rules.len() {
            let gone = sheet.rules.remove(index as usize);
            let cost = gone.len() + RULE_COST;
            sheet.cost -= cost;
            self.credit_record(cost);
        }
        Ok(())
    }

    /// The `<link>`s whose sheets a page's scripts may read, in tree order,
    /// each with its `href`: HTML `link` elements in the document (not in a
    /// `<template>`; in `<noscript>` the parser makes none) whose `rel` has
    /// `stylesheet`, with an `href` that isn't empty or only spaces, no
    /// `disabled` and a `type` of CSS (Chromium 153 gives these no sheet:
    /// `disabled-attr`, `empty-href`, `ws-href`, `type-plain-attr`). None on a
    /// page that runs no script: no `<script>`, HTML or SVG, and no attribute
    /// starting `on`, so a page without one costs a walk and nothing else.
    pub(crate) fn link_sheet_requests(&self) -> Vec<(usize, String)> {
        let mut links = Vec::new();
        let mut scripted = false;
        let mut stack = vec![self.root()];
        while let Some(n) = stack.pop() {
            let Some(name) = self.element_name(n) else {
                stack.extend(self.children(n).iter().rev().copied());
                continue;
            };
            let html = name.ns == ns!(html);
            let local = name.local.as_ref();
            if html && local == "template" {
                continue;
            }
            stack.extend(self.children(n).iter().rev().copied());
            if local == "script" && (html || name.ns == ns!(svg)) {
                scripted = true;
            }
            if !scripted
                && self.node(n).attrs().is_some_and(|attrs| {
                    attrs.iter().any(|a| {
                        a.name.local.len() > 2
                            && a.name.local.as_bytes()[..2].eq_ignore_ascii_case(b"on")
                    })
                })
            {
                scripted = true;
            }
            if html
                && local == "link"
                && let Some(href) = self.link_sheet_href(n)
            {
                links.push((n, href));
            }
        }
        if scripted { links } else { Vec::new() }
    }

    /// The `href` of `<link>` `id` if it is one whose sheet loads: see
    /// [`Document::link_sheet_requests`].
    fn link_sheet_href(&self, id: usize) -> Option<String> {
        self.link_loads(id)
            .then(|| self.attribute(id, "href"))
            .flatten()
    }

    /// Whether `<link>` `id` is now one whose sheet loads (HTML §4.2.4):
    /// `rel` has `stylesheet`, no `disabled`, a CSS `type`, an `href` that
    /// isn't empty or only spaces. Reads the attributes where they are.
    fn link_loads(&self, id: usize) -> bool {
        let value = |name: &str| self.find_attribute(id, name).map(|a| a.value.as_str());
        value("rel").is_some_and(|rel| {
            rel.split_ascii_whitespace()
                .any(|t| t.eq_ignore_ascii_case("stylesheet"))
        }) && value("disabled").is_none()
            && value("type").is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("text/css"))
            && value("href")
                .is_some_and(|h| !h.trim_matches(|c: char| c.is_ascii_whitespace()).is_empty())
    }

    /// Gives `<link>` `id` its sheet, `text`, or an empty one for `None` (it
    /// didn't load). Whether it blocked the scripts is read now: its `media`
    /// against the window. Charged; past the document's room it gets
    /// none.
    pub(crate) fn set_link_sheet(&mut self, id: usize, text: Option<Arc<str>>) {
        let cost = LINK_SHEET_COST;
        if self.charge_record(cost).is_none() {
            return;
        }
        let sheet = LinkSheet {
            text: text.unwrap_or_else(|| Arc::from("")),
            blocking: None,
            cost,
        };
        if let Some(old) = self.link_sheets.insert(id, sheet) {
            self.credit_record(old.cost);
        }
    }

    /// Forgets the sheet of `id`, a node that goes: its id may be reused.
    pub(crate) fn forget_link_sheet(&mut self, id: usize) {
        if !self.link_sheets.is_empty()
            && let Some(old) = self.link_sheets.remove(&id)
        {
            self.credit_record(old.cost);
        }
    }

    /// For the glue: 0 if `<link>` `this` was given no sheet or is no longer
    /// a style sheet link ([`Document::link_loads`]), else 1, plus 2 if
    /// it blocked the scripts: read the first time, from its `rel` and its
    /// `media` against the window (a `media` past `media.rs`'s cap is `not
    /// all`, as in `matchMedia`).
    pub(crate) fn link_sheet_state(&mut self, this: ObjectId) -> BindingResult<u32> {
        let id = self.node_of(this)?;
        let Some(known) = self.link_sheets.get(&id).map(|s| s.blocking) else {
            return Ok(0);
        };
        // No longer a style sheet link: no sheet (Chromium 153: `rel-change`).
        if !self.link_loads(id) {
            return Ok(0);
        }
        let blocking = match known {
            Some(b) => b,
            None => {
                let alternate = self.attribute(id, "rel").is_some_and(|rel| {
                    rel.split_ascii_whitespace()
                        .any(|t| t.eq_ignore_ascii_case("alternate"))
                });
                let media = self.attribute(id, "media").unwrap_or_default();
                let env = Env {
                    width: f64::from(self.window.width()),
                    height: f64::from(self.window.height()),
                    dpr: 1.0,
                };
                let b = !alternate && match_media(&media, &env).matches;
                if let Some(s) = self.link_sheets.get_mut(&id) {
                    s.blocking = Some(b);
                }
                b
            }
        };
        Ok(1 | if blocking { 2 } else { 0 })
    }

    /// The rules of `<link>` `this`'s sheet for the glue, read where the text
    /// is held: see [`Document::write_rules`]. A linked sheet may be as large
    /// as the caller's memory limit, and its rules about 1.1 times that on real
    /// sheets, 3.5 times on a sheet of `a{}`s.
    pub(crate) fn link_sheet_rules(&mut self, this: ObjectId) -> BindingResult<String> {
        let id = self.node_of(this)?;
        let Some(text) = self.link_sheets.get(&id).map(|s| Arc::clone(&s.text)) else {
            return Ok(String::from("\0\x30"));
        };
        let room = self.text_room().min(self.script_memory);
        let written = self.write_rules(&text, room);
        self.rules_answer(written)
    }

    /// The rules of style element `this`'s sheet for the glue, from its text now
    /// (HTML's "child text content"): see [`Document::write_rules`]. The text is
    /// the page's and charged already; it is read where it is when the element
    /// has one Text child and no NUL, and otherwise copied, the copy charged
    /// while it lives.
    pub(crate) fn style_sheet_rules(&mut self, this: ObjectId) -> BindingResult<String> {
        let id = self.node_of(this)?;
        let mut texts = self
            .children(id)
            .iter()
            .copied()
            .filter(|&c| self.kind(c) == Some(Kind::Text));
        let one = match (texts.next(), texts.next()) {
            (None, _) => return Ok(String::from("\0\x30")),
            (Some(c), None) if !self.char_data(c).contains('\0') => Some(c),
            _ => None,
        };
        let copy = match one {
            Some(_) => None,
            None => {
                let text = without_nul(&self.style_text(id)).into_owned();
                if text.len() > self.text_room() {
                    return Err(self.fail(DomError::Sandbox(SandboxError::MemoryLimit)));
                }
                // Within the room just checked, so it can't fail.
                let _ = self.charge_record(text.len());
                Some(text)
            }
        };
        let room = self.text_room().min(self.script_memory);
        let written = match (&copy, one) {
            (Some(text), _) => self.write_rules(text, room),
            (None, Some(c)) => self.write_rules(self.char_data(c), room),
            (None, None) => Ok(String::from("\0\x30")),
        };
        if let Some(text) = copy {
            self.credit_record(text.len());
        }
        self.rules_answer(written)
    }

    /// What the glue gets from [`Document::write_rules`]: a memory-limit error,
    /// which the script can't catch, once the answer passes its room.
    fn rules_answer(&mut self, written: Result<String, Stopped>) -> BindingResult<String> {
        match written {
            Ok(out) => Ok(out),
            Err(Stopped::Room) => Err(self.fail(DomError::Sandbox(SandboxError::MemoryLimit))),
            Err(Stopped::Poll(e)) => Err(e),
        }
    }

    /// The rules of a sheet's `text` as the glue reads them, each written out
    /// as it is found: `\0kind\0n\0text` per rule, `n` the prelude's length in
    /// UTF-16 units (the prelude starts the text), then `\0` and the number of
    /// rules. One rule's records at a time beside the answer, which stops at
    /// `room` bytes, what the script's heap or the document's room can take
    /// (#228's review: building them all first held about 56 bytes a byte of
    /// CSS outside every limit). Polls the time limit as it reads.
    fn write_rules(&self, text: &str, room: usize) -> Result<String, Stopped> {
        let mut out = String::new();
        let mut order = Order::default();
        let mut count = 0usize;
        let mut read = 0usize;
        let mut over = false;
        let parsed = top_level_rules(
            text,
            &mut |at| {
                let work = at.saturating_sub(read) / 64 + 1;
                read = at;
                self.poll_by(work)
            },
            &mut |rule| {
                if !order.keeps(&rule) {
                    return Ok(());
                }
                let written = rule.text();
                let prelude = rule.prelude.encode_utf16().count();
                if out.len() + written.len() + 16 > room {
                    over = true;
                    return Err(BindingError::TypeError(String::new()));
                }
                // Writing to a String can't fail.
                let _ = write!(out, "\0{}\0{prelude}\0", rule.kind);
                if written.contains('\0') {
                    out.push_str(&written.replace('\0', "\u{fffd}"));
                } else {
                    out.push_str(&written);
                }
                count += 1;
                Ok(())
            },
        );
        if over {
            return Err(Stopped::Room);
        }
        parsed.map_err(Stopped::Poll)?;
        let _ = write!(out, "\0{count}");
        Ok(out)
    }

    /// What `to_html` writes in a style element whose rules were edited, if nothing
    /// has changed its text since.
    pub(crate) fn edited_sheet_text(&self, id: usize) -> Option<String> {
        if self.sheets.is_empty() {
            return None;
        }
        let sheet = self.sheets.get(&id)?;
        let now = self.style_generations.get(&id).copied().unwrap_or(0);
        (sheet.generation == now).then(|| sheet.rules.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(u16, String)> {
        parse_rules(text)
            .into_iter()
            .map(|r| (r.kind, r.text()))
            .collect()
    }

    #[test]
    fn rules_divide_as_a_parser_divides_them() {
        assert_eq!(
            kinds(
                "@import 'u'; a{color:red}\n/* c */ b , i { top: 0; } @media print { x { y: z } }"
            ),
            vec![
                (3, "@import 'u';".to_owned()),
                (1, "a { color:red; }".to_owned()),
                (1, "b , i { top: 0; }".to_owned()),
                (4, "@media print { x { y: z } }".to_owned()),
            ]
        );
    }

    /// CSS Syntax 3 §5.4.3 "consume a qualified rule": everything up to the
    /// `{}` block is the prelude, and a `()`, `[]` or function in it is one
    /// component whatever follows it. CSSOM §6.4.3: `selectorText` is that
    /// selector, and the rule's text starts with it.
    #[test]
    fn a_prelude_ends_at_its_block_whatever_comes_before_it() {
        for (text, prelude) in [
            (".a:not(.b){color:red}", ".a:not(.b)"),
            (".a:not(.b) {color:red}", ".a:not(.b)"),
            ("a[href=\"x\"]{color:red}", "a[href=\"x\"]"),
            ("a[b]{color:red}", "a[b]"),
            ("p:nth-child(2n+1){color:red}", "p:nth-child(2n+1)"),
            (
                "u:is(i):not(:where(b)){color:red}",
                "u:is(i):not(:where(b))",
            ),
            ("a[title=\"{\"]{color:red}", "a[title=\"{\"]"),
            ("a[title=')']{color:red}", "a[title=')']"),
            ("a\\{b{color:red}", "a\\{b"),
            ("a:not(/*{*/b){color:red}", "a:not(/*{*/b)"),
        ] {
            let rules = parse_rules(text);
            assert_eq!(rules.len(), 1, "{text}");
            assert_eq!(rules[0].kind, 1, "{text}");
            assert_eq!(rules[0].prelude, prelude, "{text}");
            assert_eq!(
                rules[0].text(),
                format!("{prelude} {{ color:red; }}"),
                "{text}"
            );
        }
    }

    /// The same for at-rules (CSS Syntax 3 §5.4.2), minified: a statement ends at
    /// its `;` and a block rule's prelude at its `{`, also right after a `)`.
    #[test]
    fn an_at_rule_ends_where_it_ends_whatever_comes_before() {
        assert_eq!(
            kinds(
                "@import url(\"a.css\");@import url(\"b.css\") screen and (min-width:1px);\
                 @namespace svg url(\"http://www.w3.org/2000/svg\");\
                 @media (min-width:1px){a{b:c}}@supports (display:grid){d{e:f}}\
                 @media screen and (max-width:9px){g:not(h){i:j}}@page :left{margin-left:4cm}\
                 @keyframes k{from{top:0}to{top:1px}}@font-face{font-family:x}"
            ),
            vec![
                (3, "@import url(\"a.css\");".to_owned()),
                (
                    3,
                    "@import url(\"b.css\") screen and (min-width:1px);".to_owned()
                ),
                (
                    10,
                    "@namespace svg url(\"http://www.w3.org/2000/svg\");".to_owned()
                ),
                (4, "@media (min-width:1px) { a{b:c} }".to_owned()),
                (12, "@supports (display:grid) { d{e:f} }".to_owned()),
                (
                    4,
                    "@media screen and (max-width:9px) { g:not(h){i:j} }".to_owned()
                ),
                (6, "@page :left { margin-left:4cm; }".to_owned()),
                (7, "@keyframes k { from{top:0}to{top:1px} }".to_owned()),
                (5, "@font-face { font-family:x; }".to_owned()),
            ]
        );
        // A statement the input ends in, after a bracket.
        assert_eq!(
            kinds("@import url(\"a.css\")"),
            vec![(3, "@import url(\"a.css\");".to_owned())]
        );
    }

    /// CSSOM §6.4.2 "parse a CSS rule" of a rule's own text gives the rule back:
    /// what `insertRule(rule.cssText)` relies on.
    #[test]
    fn a_rules_text_parses_to_the_same_rule() {
        let sheet = ".a:not(.b){color:red}a[href=\"x\"]>b{top:0;left:0}@media (min-width:1px){c:is(d){e:f}}\
                     @import url(\"late.css\");g{h:url(i.png)}j::before{content:\"}{\"}";
        let rules = parse_rules(sheet);
        assert_eq!(rules.len(), 5, "the late @import is dropped");
        for rule in rules {
            let again = parse_rules(&rule.text());
            assert_eq!(again.len(), 1, "{}", rule.text());
            assert_eq!(
                (again[0].kind, &again[0].prelude),
                (rule.kind, &rule.prelude),
                "{}",
                rule.text()
            );
            assert_eq!(again[0].text(), rule.text());
        }
    }

    #[test]
    fn braces_in_strings_and_comments_dont_count() {
        assert_eq!(
            kinds("a::before { content: '}'; /* } */ top: 0 } b {}"),
            vec![
                (1, "a::before { content: '}'; /* } */ top: 0; }".to_owned()),
                (1, "b { }".to_owned()),
            ]
        );
    }

    #[test]
    fn what_isnt_a_rule_is_dropped() {
        assert!(kinds("").is_empty());
        assert!(kinds("nonsense").is_empty());
        assert!(kinds("{ a: b }").is_empty());
        assert!(kinds("@nonsense x { y }").is_empty());
        assert_eq!(kinds("a { b: c").len(), 1);
    }

    #[test]
    fn what_is_left_open_is_closed() {
        for (text, want) in [
            ("b{/*", "b { /**/ }"),
            ("b{top:0px/* c", "b { top:0px/* c*/ }"),
            ("b{content:\"x", "b { content:\"x\"; }"),
            ("b{content:'x\\", "b { content:'x'; }"),
            ("b{top:(1", "b { top:(1); }"),
            ("b{top:[(1", "b { top:[(1)]; }"),
            ("b{background:url(x", "b { background:url(x); }"),
            ("b{background:url( 'x", "b { background:url( 'x'); }"),
            (
                "@media print { a { top: 0px",
                "@media print { a { top: 0px} }",
            ),
            ("@import 'u", "@import 'u';"),
            ("b{top:0px\\", "b { top:0px; }"),
        ] {
            assert_eq!(parse_rules(text)[0].text(), want, "{text}");
        }
    }

    /// A rule that left something open is last in its own text, and with it
    /// closed nothing after it in a sheet is swallowed.
    #[test]
    fn nothing_after_a_closed_rule_is_swallowed() {
        for open in ["b{/*", "b{content:\"x", "b{top:(1", "b{top:url(x"] {
            let first = parse_rules(open)[0].text();
            let joined = format!("{first}\nc {{ top: 0px; }}");
            assert_eq!(kinds(&joined).len(), 2, "{open}: {joined}");
        }
    }

    #[test]
    fn closing_keeps_what_is_closed_already() {
        for text in [
            "a: b; /* c */ d: url(x) \"e\" (f) [g]",
            "a: '/*'; b: \"(\"",
            "url(/*)",
        ] {
            assert_eq!(closed(text), text);
        }
    }

    #[test]
    fn what_a_parser_drops_is_dropped() {
        let got = kinds("a;b{} c{} @media x; d{} @import 'u'; @namespace x 'y'; @import 'v' { }");
        let names: Vec<&str> = got.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(names, ["c { }", "d { }"]);
        let got = kinds("@layer a; @import 'u'; @namespace x 'y'; @import 'v'; b{}");
        let names: Vec<&str> = got.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(
            names,
            ["@layer a;", "@import 'u';", "@namespace x 'y';", "b { }"]
        );
    }

    #[test]
    fn deep_nesting_doesnt_recurse() {
        let deep = format!("a {{ b: {} }}", "(".repeat(1 << 20));
        assert_eq!(kinds(&deep).len(), 1);
        let curly = format!("a {}", "{".repeat(1 << 20));
        assert_eq!(kinds(&curly).len(), 1);
    }

    /// P2-DOM-26, #228's review: giving the sheets reads nothing of a link
    /// but its node: `media` is read when a script first asks.
    #[test]
    fn a_sheet_is_given_without_reading_its_media() {
        let mut doc =
            Document::parse("<link rel=stylesheet media=print href=a.css><script>1</script>")
                .unwrap();
        let links = doc.link_sheet_requests();
        assert_eq!(links.len(), 1);
        doc.set_link_sheet(links[0].0, Some(Arc::from("a{}")));
        assert!(doc.link_sheets.values().all(|s| s.blocking.is_none()));
    }

    #[test]
    fn one_rule_means_one() {
        assert!(one_rule("a {}").is_some());
        assert!(one_rule("a {} b {}").is_none());
        assert!(one_rule("").is_none());
        assert!(one_rule("a").is_none());
        // What a parser drops doesn't count (as `parse_rules` filtered it).
        assert_eq!(
            one_rule("a {} @import 'u';").as_deref(),
            Some("\x001\x00a\x00a { }")
        );
        assert_eq!(
            one_rule("a\0b {}").as_deref(),
            Some("\x001\x00a\u{fffd}b\x00a\u{fffd}b { }")
        );
    }

    /// P2-DOM-32: `insertRule` of a long text stops at its second rule
    /// instead of making every rule's record first.
    #[test]
    fn one_rule_stops_at_the_second() {
        let text = format!("a {{}}{}", "b{}".repeat(1 << 20));
        let mut seen = 0usize;
        let mut order = Order::default();
        let _ = top_level_rules(&text, &mut |_| Ok(()), &mut |r| {
            if order.keeps(&r) {
                seen += 1;
            }
            if seen == 2 {
                return Err(BindingError::TypeError(String::new()));
            }
            Ok(())
        });
        assert_eq!(seen, 2);
        assert!(one_rule(&text).is_none());
    }
}
