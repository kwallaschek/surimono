//! Whether a page's `<link>`s can become `<style>`s without changing how
//! Chromium prints it (Q-PKG-12).
//!
//! A `<link>` written in becomes a `<style>` with all of its attributes and
//! the sheet as its text (`resources.rs`), in its place. Chromium then
//! applies the same rules in the same order. What can still tell the two
//! apart, each looked at over every style sheet of the page (its `<style>`s,
//! in any namespace, the new ones included, and the sheets of the links
//! that stay):
//!
//! - **The element's name.** A compound selector anywhere in a selector,
//!   inside `:is()`, `:not()`, `:has()` and `:nth-child(… of …)` too, that
//!   names `link` or `style` and may match one of the elements written in:
//!   `style:nth-of-type(2)`, `link + p`, `:not(style)`.
//! - **Counts by name.** A `*-of-type` pseudo-class on a compound that may
//!   be a `link` or a `style` (any compound without another name): turning a
//!   link into a style moves both counts, for every link and style beside it.
//! - **Its text and what only a link is.** Any pseudo-class not on the short
//!   list [`INVARIANT`] in a compound that may match one written in
//!   (`:empty`, `:any-link`, and the ones not measured).
//! - **What shows.** A `<style>` whose `display` isn't `none` prints its
//!   text, where a link shows nothing: a `display` (other than `none`) or
//!   `all` declared for a selector that may match one written in
//!   (`head, style {display: block}`, `head > * {…}`, `*`), or in a
//!   `@keyframes`.
//! - **What runs.** A script Chromium runs on the output (one kept, an event
//!   handler, a `javascript:` URL, a frame's document, a declarative shadow
//!   root) can read the elements; a `Content-Security-Policy` may refuse an
//!   inline sheet it allowed linked.
//! - **What it can't read.** A link that stays and that Chromium may apply,
//!   whose sheet surimono doesn't have (off the allowlist, not UTF-8): its
//!   CSS may say any of the above.
//!
//! "May match" is judged by the compound's name, ids, classes and attribute
//! names against the elements written in, the values of attributes left
//! aside: more matches than Chromium finds, never fewer. Where the walk
//! can't tell, past [`super::MAX_STEPS`] or [`MAX_NESTING`] brackets deep, it
//! says no. Each item is read at most twice (a look ahead for its end),
//! every token counts as a step, and the gate is looked at every few
//! thousand.

use std::collections::HashSet;
use std::sync::Arc;

use cssparser::{Parser, ParserInput, Token};

use super::super::{Gate, MAX_NESTING, must_go};
use super::{
    Never, Stop, Work, javascript_url, loads_document, never_printed, own_text, runs_script,
};
use crate::error::Error;
use crate::prepass::is_island_type;
use crate::print::tree::{Element, Tree};

/// Pseudo-classes that match a `<link>` exactly when they match the
/// `<style>` it becomes, with the same attributes and in the same place:
/// structure, user action, language and direction. (`nth-child` and
/// `nth-last-child` count every element, whose number doesn't change; an
/// `of` selector in them is read as a selector.) The legacy one-colon
/// pseudo-elements are here too: a pseudo-element of either shows only if
/// the element does.
const INVARIANT: &[&str] = &[
    "root",
    "first-child",
    "last-child",
    "only-child",
    "nth-child",
    "nth-last-child",
    "hover",
    "active",
    "focus",
    "focus-visible",
    "focus-within",
    "target",
    "target-within",
    "lang",
    "dir",
    "defined",
    "scope",
    "host",
    "host-context",
    "before",
    "after",
    "first-line",
    "first-letter",
];

/// Pseudo-classes whose argument is a selector list, read as one.
const SELECTOR_ARGUMENTS: &[&str] = &[
    "is",
    "where",
    "not",
    "has",
    "matches",
    "any",
    "-webkit-any",
    "-moz-any",
];

/// The `*-of-type` pseudo-classes: they count siblings by name.
const OF_TYPE: &[&str] = &[
    "first-of-type",
    "last-of-type",
    "only-of-type",
    "nth-of-type",
    "nth-last-of-type",
];

/// At-rules whose block holds declarations that can't show an element:
/// skipped whole. `@keyframes` is read on its own.
const DECLARATION_AT_RULES: &[&str] = &[
    "font-face",
    "page",
    "property",
    "counter-style",
    "font-palette-values",
    "font-feature-values",
    "view-transition",
    "position-try",
    "color-profile",
];

/// Why the links of a page `tree` (after `resources::Sheets::apply`, before
/// the printer's screen), of which `written` are the ones now `<style>`s,
/// may print differently from the page, or `None` if they can't; see the
/// module docs. `keep_scripts` is [`crate::Options::keep_scripts`];
/// `known` gives the sheet of a link that stays, where surimono has it.
pub(crate) fn not_neutral(
    tree: &Tree,
    written: &[usize],
    keep_scripts: bool,
    known: &dyn Fn(&str) -> Option<Arc<str>>,
    gate: &Gate<'_>,
) -> Result<Option<&'static str>, Error> {
    let mut work = Work { steps: 0, gate };
    match walk(tree, written, keep_scripts, known, &mut work) {
        Ok(why) => Ok(why),
        Err(Stop::Budget) => Ok(Some("the page's CSS is too large to look through")),
        Err(Stop::Gate(e)) => Err(e),
    }
}

/// What the elements written in have, lower case: a compound naming an id,
/// a class or an attribute none of them has can't match one.
#[derive(Default)]
struct Union {
    ids: Vec<String>,
    classes: Vec<String>,
    attributes: Vec<String>,
}

impl Union {
    fn of(tree: &Tree, written: &[usize]) -> Self {
        let mut union = Self::default();
        let add = |list: &mut Vec<String>, value: &str| {
            let value = value.to_ascii_lowercase();
            if !list.contains(&value) {
                list.push(value);
            }
        };
        for e in written.iter().filter_map(|&id| tree.element(id)) {
            for a in &e.attrs {
                let name = a.name.local.as_ref();
                add(&mut union.attributes, name);
                if name.eq_ignore_ascii_case("id") {
                    add(&mut union.ids, &a.value);
                }
                if name.eq_ignore_ascii_case("class") {
                    for class in a.value.split_ascii_whitespace() {
                        add(&mut union.classes, class);
                    }
                }
            }
        }
        union
    }
}

fn walk(
    tree: &Tree,
    written: &[usize],
    keep_scripts: bool,
    known: &dyn Fn(&str) -> Option<Arc<str>>,
    work: &mut Work<'_>,
) -> Result<Option<&'static str>, Stop> {
    let union = Union::of(tree, written);
    let mut scan = Scan {
        work,
        union: &union,
        why: None,
    };
    let mut read = HashSet::new();
    let mut stack = vec![0];
    while let Some(id) = stack.pop() {
        scan.work.step(1)?;
        let node = &tree.nodes[id];
        if let Some(e) = tree.element(id) {
            // Nothing in a template is rendered or run.
            if must_go(e, keep_scripts) || e.is_html("template") && !shadow_root(e) {
                continue;
            }
            if let Some(why) = runs(e) {
                return Ok(Some(why));
            }
            if e.local() == "style" {
                scan.sheet(&own_text(tree, id))?;
            } else if let Some(href) = applied_link(e, scan.work)? {
                // A sheet linked again says nothing new.
                if read.contains(&href) {
                    continue;
                }
                read.insert(href);
                match known(href) {
                    Some(css) => scan.sheet(&css)?,
                    None => return Ok(Some("the page links a style sheet surimono can't read")),
                }
            }
            if scan.why.is_some() {
                return Ok(scan.why);
            }
        }
        stack.extend(node.children.iter().rev().copied());
    }
    Ok(None)
}

fn shadow_root(e: &Element) -> bool {
    e.attrs
        .iter()
        .any(|a| a.name.local.starts_with("shadowroot"))
}

/// Why Chromium may run something on the output that sees `e`, if it may.
fn runs(e: &Element) -> Option<&'static str> {
    let local = e.local();
    if local.eq_ignore_ascii_case("script")
        && !(e.is_html("script") && e.attr("type").is_some_and(is_island_type))
    {
        return Some("a script stays in the page");
    }
    if e.attrs.iter().any(|a| runs_script(a) && !on_input(a)) || loads_document(e) {
        return Some("a script or a frame's document stays in the page");
    }
    if e.is_html("template") && shadow_root(e) {
        return Some("the page has a shadow root");
    }
    let policy = local.eq_ignore_ascii_case("meta")
        && e.attrs.iter().any(|a| {
            a.name.local.as_ref().eq_ignore_ascii_case("http-equiv")
                && a.value
                    .trim()
                    .eq_ignore_ascii_case("content-security-policy")
        });
    policy.then_some("the page has a Content-Security-Policy")
}

/// Whether `a` is an event handler only a person's input fires: a click, a
/// key, a pointer, a form's change or submit, a drag or the clipboard.
/// Chromium fires none while it loads and prints a page (the probe `onclick`
/// prints alike with its link written in).
fn on_input(a: &html5ever::Attribute) -> bool {
    const EVENTS: &[&str] = &[
        "click",
        "dblclick",
        "auxclick",
        "contextmenu",
        "change",
        "input",
        "beforeinput",
        "submit",
        "reset",
        "wheel",
        "drop",
        "copy",
        "cut",
        "paste",
    ];
    const PREFIXES: &[&str] = &["mouse", "pointer", "touch", "key", "drag"];
    let name = a.name.local.to_ascii_lowercase();
    let Some(event) = name.strip_prefix("on") else {
        return false;
    };
    !javascript_url(&a.value)
        && (EVENTS.contains(&event) || PREFIXES.iter().any(|p| event.starts_with(p)))
}

/// The `href` of `e` if it is a `<link>` to a style sheet Chromium may apply
/// when it prints.
fn applied_link<'e>(e: &'e Element, work: &mut Work<'_>) -> Result<Option<&'e str>, Stop> {
    if !e.is_html("link") {
        return Ok(None);
    }
    let sheet = e.attr("rel").is_some_and(|rel| {
        rel.split_ascii_whitespace()
            .any(|t| t.eq_ignore_ascii_case("stylesheet"))
    });
    if !sheet {
        return Ok(None);
    }
    if matches!(never_printed(e, false, work)?, Some(Never::Always)) {
        return Ok(None);
    }
    Ok(Some(e.attr("href").unwrap_or("")))
}

/// What kind of block items are read in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Block {
    /// A sheet's top level, or an at-rule's there: rules.
    Rules,
    /// A style rule's: declarations and nested rules.
    Style,
    /// A `@keyframes`: frames, whose declarations may show an element.
    Keyframes,
}

/// The facts of one compound selector, as it is read.
#[derive(Default)]
struct Compound {
    /// Anything read.
    started: bool,
    /// The name it gives, if any (`*` is none).
    name: Name,
    /// An id, class or attribute none of the elements written in has.
    excluded: bool,
    /// `:root`: never a link or a style.
    root: bool,
    of_type: bool,
    /// A pseudo-class that may tell a link from a style.
    telling: bool,
    pseudo_element: bool,
    /// A token a selector can't have here: anything may be meant.
    unknown: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Name {
    #[default]
    Any,
    Link,
    Style,
    Other,
}

impl Compound {
    /// Whether it may match an element written in, as the link it was or the
    /// style it is.
    fn may_match(&self) -> bool {
        !self.root && !self.excluded && self.name != Name::Other
    }

    /// Whether matching it may differ between the link and the style.
    fn tells(&self) -> bool {
        self.unknown && self.name != Name::Other
            || self.of_type && self.name != Name::Other
            || self.may_match() && (matches!(self.name, Name::Link | Name::Style) || self.telling)
    }

    /// Whether, as a rule's subject, it may give a style written in its
    /// `display`.
    fn may_show(&self) -> bool {
        self.started
            && !self.pseudo_element
            && (self.unknown || self.may_match() && self.name != Name::Link)
    }
}

/// One page's sheets, read for the guard.
struct Scan<'w, 'g> {
    work: &'w mut Work<'g>,
    union: &'w Union,
    why: Option<&'static str>,
}

impl Scan<'_, '_> {
    fn sheet(&mut self, css: &str) -> Result<(), Stop> {
        let mut input = ParserInput::new(css);
        let mut p = Parser::new(&mut input);
        self.items(&mut p, Block::Rules, false, 0)
    }

    fn not(&mut self, why: &'static str) {
        self.why.get_or_insert(why);
    }

    /// Whether `name` is in `list`, in any case, counting the compare.
    fn listed(&mut self, list: &[String], name: &str) -> Result<bool, Stop> {
        self.work.step(1 + list.len() as u64 / 8)?;
        Ok(list.iter().any(|v| v.eq_ignore_ascii_case(name)))
    }

    /// The items of a block of `kind` (`shows`: its declarations are a rule
    /// whose subject may match a style written in).
    fn items(
        &mut self,
        p: &mut Parser<'_, '_>,
        kind: Block,
        shows: bool,
        depth: usize,
    ) -> Result<(), Stop> {
        if depth > MAX_NESTING {
            self.not("the page's CSS nests too deep to look through");
            return Ok(());
        }
        loop {
            if self.why.is_some() {
                return Ok(());
            }
            let start = p.state();
            let Ok(token) = p.next() else {
                return Ok(());
            };
            self.work.step(1)?;
            match token.clone() {
                Token::Semicolon | Token::CDO | Token::CDC => continue,
                Token::AtKeyword(name) => {
                    let name = name.to_ascii_lowercase();
                    self.at_rule(p, &name, kind, shows, depth)?;
                    continue;
                }
                _ => {}
            }
            p.reset(&start);
            let rule = self.ends_in_block(p)?;
            p.reset(&start);
            match (kind, rule) {
                (Block::Keyframes, true) => {
                    self.skip_to_block(p)?;
                    nested(p, |p| self.items(p, Block::Style, true, depth + 1))?;
                }
                (_, true) => {
                    // It reads the `{` (or the end, which the look ahead
                    // rules out) unless it stopped with an answer.
                    let subject = self.selectors(p, depth, true)?;
                    if self.why.is_some() {
                        return Ok(());
                    }
                    nested(p, |p| self.items(p, Block::Style, subject, depth + 1))?;
                }
                (Block::Style, false) => self.declaration(p, shows)?,
                (_, false) => self.skip_to_block(p)?,
            }
        }
    }

    fn at_rule(
        &mut self,
        p: &mut Parser<'_, '_>,
        name: &str,
        kind: Block,
        shows: bool,
        depth: usize,
    ) -> Result<(), Stop> {
        // Its prelude, to its `;` or block; `@scope` has selectors in it.
        let mut block = false;
        loop {
            let Ok(token) = p.next() else {
                break;
            };
            self.work.step(1)?;
            match token {
                Token::Semicolon => break,
                Token::CurlyBracketBlock => {
                    block = true;
                    break;
                }
                Token::ParenthesisBlock if name == "scope" => {
                    nested(p, |p| self.selectors(p, depth + 1, false).map(|_| ()))?;
                }
                _ => {}
            }
        }
        if !block {
            return Ok(());
        }
        if DECLARATION_AT_RULES.contains(&name) {
            return Ok(());
        }
        let (inner, shows) = match name {
            "keyframes" | "-webkit-keyframes" | "-moz-keyframes" => (Block::Keyframes, true),
            // A scope's own declarations go to its root, which may be anything.
            "scope" => (Block::Style, true),
            _ if kind == Block::Style => (Block::Style, shows),
            _ => (Block::Rules, false),
        };
        nested(p, |p| self.items(p, inner, shows, depth + 1))
    }

    /// Whether the item at the parser ends in a `{}` block rather than at a
    /// `;` or the end.
    fn ends_in_block(&mut self, p: &mut Parser<'_, '_>) -> Result<bool, Stop> {
        loop {
            let Ok(token) = p.next() else {
                return Ok(false);
            };
            self.work.step(1)?;
            match token {
                Token::Semicolon => return Ok(false),
                Token::CurlyBracketBlock => return Ok(true),
                _ => {}
            }
        }
    }

    fn skip_to_block(&mut self, p: &mut Parser<'_, '_>) -> Result<(), Stop> {
        self.ends_in_block(p).map(|_| ())
    }

    /// A declaration in a block whose subject may be a style written in
    /// (`shows`): a `display` other than `none`, or an `all`, may show it.
    fn declaration(&mut self, p: &mut Parser<'_, '_>, shows: bool) -> Result<(), Stop> {
        let name = match p.next() {
            Ok(Token::Ident(name)) => Some(name.clone()),
            Ok(Token::Semicolon) | Err(_) => return Ok(()),
            Ok(_) => None,
        };
        self.work.step(1)?;
        let display = name
            .as_ref()
            .is_some_and(|n| n.eq_ignore_ascii_case("display"));
        let all = name.as_ref().is_some_and(|n| n.eq_ignore_ascii_case("all"));
        let mut value = Vec::new();
        let mut colon = false;
        loop {
            let Ok(token) = p.next() else {
                break;
            };
            self.work.step(1)?;
            match token {
                Token::Semicolon => break,
                Token::Colon if !colon => colon = true,
                t if display && value.len() < 4 => value.push(t.clone()),
                _ => value.push(Token::Delim('?')),
            }
        }
        let none = matches!(
            value.as_slice(),
            [Token::Ident(v)] if v.eq_ignore_ascii_case("none")
        ) || matches!(
            value.as_slice(),
            [Token::Ident(v), Token::Delim('!'), Token::Ident(i)]
                if v.eq_ignore_ascii_case("none") && i.eq_ignore_ascii_case("important")
        );
        if shows && colon && (all || display && !none) {
            self.not("the page's CSS may show a <style>");
        }
        Ok(())
    }

    /// A selector list, up to a `{}` block (whose token it reads, so that
    /// the caller can read the block) or the end of a nested block. Notes
    /// what tells a link from a style; says whether a subject may show a
    /// style written in. `top`: a rule's prelude, with a block after it.
    fn selectors(&mut self, p: &mut Parser<'_, '_>, depth: usize, top: bool) -> Result<bool, Stop> {
        if depth > MAX_NESTING {
            self.not("the page's CSS nests too deep to look through");
            return Ok(true);
        }
        let mut compound = Compound::default();
        let mut shows = false;
        // Whether the last compound ended in this selector may show.
        let mut subject = false;
        let mut dot = false;
        loop {
            let token = match p.next_including_whitespace_and_comments() {
                Ok(t) => t.clone(),
                Err(_) => break,
            };
            self.work.step(1)?;
            if dot {
                dot = false;
                if let Token::Ident(class) = &token {
                    let union = self.union;
                    compound.excluded |= !self.listed(&union.classes, class)?;
                    compound.started = true;
                    continue;
                }
                compound.unknown = true;
            }
            match token {
                Token::CurlyBracketBlock if top => break,
                Token::Semicolon if top => break,
                Token::Comment(_) => {}
                Token::WhiteSpace(_) | Token::Delim('>' | '+' | '~') => {
                    if let Some(may) = self.end(&mut compound) {
                        subject = may;
                    }
                }
                Token::Comma => {
                    shows |= self.end(&mut compound).unwrap_or(subject);
                    subject = false;
                }
                Token::Ident(name) => {
                    compound.started = true;
                    compound.name = if name.eq_ignore_ascii_case("link") {
                        Name::Link
                    } else if name.eq_ignore_ascii_case("style") {
                        Name::Style
                    } else {
                        Name::Other
                    };
                }
                Token::Delim('*') => {
                    compound.started = true;
                    compound.name = Name::Any;
                }
                // A namespace prefix: the name follows.
                Token::Delim('|') => compound.name = Name::Any,
                Token::Delim('&') => compound.started = true,
                Token::Delim('.') => dot = true,
                Token::IDHash(id) | Token::Hash(id) => {
                    let union = self.union;
                    compound.excluded |= !self.listed(&union.ids, &id)?;
                    compound.started = true;
                }
                Token::SquareBracketBlock => {
                    compound.started = true;
                    let mut name = None;
                    nested(p, |p| {
                        name = attribute_name(p);
                        Ok(())
                    })?;
                    match name {
                        Some(name) => {
                            let union = self.union;
                            compound.excluded |= !self.listed(&union.attributes, &name)?;
                        }
                        None => compound.unknown = true,
                    }
                }
                Token::Colon => {
                    compound.started = true;
                    self.pseudo(p, &mut compound, depth)?;
                }
                _ => {
                    compound.started = true;
                    compound.unknown = true;
                }
            }
            if self.why.is_some() {
                return Ok(true);
            }
        }
        shows |= self.end(&mut compound).unwrap_or(subject);
        Ok(shows)
    }

    /// Ends the compound being read; whether, as a subject, it may show a
    /// style written in, if anything was read.
    fn end(&mut self, compound: &mut Compound) -> Option<bool> {
        let done = std::mem::take(compound);
        if !done.started {
            return None;
        }
        if done.tells() {
            self.not("the page's CSS may tell a <link> from a <style>");
        }
        Some(done.may_show())
    }

    /// What follows a `:` in a compound.
    fn pseudo(
        &mut self,
        p: &mut Parser<'_, '_>,
        compound: &mut Compound,
        depth: usize,
    ) -> Result<(), Stop> {
        // Only a name, a function or a second `:` is read here: anything
        // else (a `{` above all) is left for the caller.
        let start = p.state();
        let token = match p.next_including_whitespace_and_comments() {
            Ok(t @ (Token::Ident(_) | Token::Function(_) | Token::Colon)) => t.clone(),
            _ => {
                p.reset(&start);
                compound.unknown = true;
                return Ok(());
            }
        };
        self.work.step(1)?;
        match token {
            Token::Colon => {
                // A pseudo-element, whose arguments name no element here.
                compound.pseudo_element = true;
                let start = p.state();
                if !matches!(
                    p.next_including_whitespace_and_comments(),
                    Ok(Token::Ident(_) | Token::Function(_))
                ) {
                    p.reset(&start);
                    compound.unknown = true;
                }
            }
            Token::Ident(name) => {
                let name = name.to_ascii_lowercase();
                if name == "root" {
                    compound.root = true;
                } else if OF_TYPE.contains(&name.as_str()) {
                    compound.of_type = true;
                } else if matches!(
                    name.as_str(),
                    "before" | "after" | "first-line" | "first-letter"
                ) {
                    compound.pseudo_element = true;
                } else if !INVARIANT.contains(&name.as_str()) {
                    compound.telling = true;
                }
            }
            Token::Function(name) => {
                let name = name.to_ascii_lowercase();
                if SELECTOR_ARGUMENTS.contains(&name.as_str()) {
                    nested(p, |p| self.selectors(p, depth + 1, false).map(|_| ()))?;
                } else if matches!(name.as_str(), "nth-child" | "nth-last-child") {
                    nested(p, |p| {
                        // `An+B`, then perhaps `of` and a selector list.
                        loop {
                            match p.next() {
                                Ok(Token::Ident(word)) if word.eq_ignore_ascii_case("of") => {
                                    return self.selectors(p, depth + 1, false).map(|_| ());
                                }
                                Ok(_) => self.work.step(1)?,
                                Err(_) => return Ok(()),
                            }
                        }
                    })?;
                } else if OF_TYPE.contains(&name.as_str()) {
                    compound.of_type = true;
                } else if !INVARIANT.contains(&name.as_str()) {
                    compound.telling = true;
                }
                // Any other function's block is skipped by the next token.
            }
            _ => compound.unknown = true,
        }
        Ok(())
    }
}

/// Reads the block whose opening token the parser just returned with `f`,
/// handing back a [`Stop`] from it.
fn nested(
    p: &mut Parser<'_, '_>,
    f: impl FnOnce(&mut Parser<'_, '_>) -> Result<(), Stop>,
) -> Result<(), Stop> {
    let mut stop = None;
    let _ = p.parse_nested_block(|p| -> Result<(), cssparser::ParseError<'_, ()>> {
        if let Err(s) = f(p) {
            stop = Some(s);
        }
        Ok(())
    });
    stop.map_or(Ok(()), Err)
}

/// The attribute name in an attribute selector's brackets, without its
/// namespace prefix, or `None` if it isn't one.
fn attribute_name(p: &mut Parser<'_, '_>) -> Option<String> {
    let mut name = None;
    loop {
        match p.next() {
            Ok(Token::Ident(ident)) => name = Some(ident.to_string()),
            Ok(Token::Delim('*')) => name = None,
            Ok(Token::Delim('|')) => {
                // `ns|name`, `*|name`, `|name`; `|=` is an operator, after a name.
                if let Ok(Token::Ident(ident)) = p.next() {
                    return Some(ident.to_string());
                }
                return name;
            }
            _ => return name,
        }
    }
}

#[cfg(test)]
mod tests;
