//! The last step of a page: what a printer may safely be given.
//!
//! The tree is clean by the time it is serialized, but the text isn't: the
//! serializer writes comments and raw-text elements unescaped, as the standard
//! says, so a comment holding `--><script>…` or a `<style>` holding
//! `</style><noscript>…` becomes markup in whoever parses the result. And a
//! printer doesn't read a page the way the page ran: it parses with scripting
//! off, so `<noscript>` holds markup, its templates aren't fragments, and
//! `<template><noscript></template>…` opens onto real elements.
//!
//! So the only reading that counts is the printer's own, and [`finish_page`]
//! works on that tree ([`tree`]) and on nothing else. It parses the serialized
//! page as the printer will, screens what the parser produced, and writes the
//! result from the tree. That output is then parsed and screened again, until
//! a pass changes nothing: what is handed over is a fixed point, so the tree
//! the printer builds from it is one that passed every screen. Parsing can
//! still rearrange what a tree writes out (a `<form>` in a `<form>`, which no
//! parser builds but a script can), which a pass or two settles; a page that
//! doesn't settle in [`MAX_PASSES`] fails with
//! [`Error::PageFailed`](crate::Error::PageFailed).
//!
//! - **Tree:** [`MAX_NODES`] and [`MAX_DEPTH`] hold on the printer's parse, as
//!   the document's defaults do on the page's, and
//!   [`MAX_ATTRIBUTES`] per element.
//! - **Scripts and `<noscript>`:** removed here too, as they are from the tree
//!   (`cleanup.js`), in any namespace. Inside an HTML `<template>` they stay,
//!   inert in any printer. An `<svg><template>` isn't one. Island markers stay,
//!   and [`Options::keep_scripts`](crate::Options::keep_scripts) keeps scripts.
//!
//! A printer's CSS engine isn't under any limit of ours. fulgur hands the page
//! to blitz-dom and stylo, whose parse can't be interrupted, in the caller's
//! process, after surimono has returned. Scripts can write whatever they like
//! into `<style>` and `style` attributes, so everything that reaches stylo goes
//! through here first, with one budget for the whole page: `crates/dom` bounds
//! a single attribute, and many of those add up. Everywhere in the tree,
//! templates too, because blitz-dom gives a `<style>` in a template to stylo.
//! Its CSS is what blitz-dom reads: all the text under the element in any
//! namespace, with character references decoded, even in HTML's raw text.
//!
//! - **Size:** [`MAX_CSS_BYTES`] over all style text, and an attribute's own
//!   [`MAX_ATTRIBUTE_BYTES`] and [`MAX_ATTRIBUTE_TOKENS`].
//! - **Declarations:** [`MAX_BLOCK_DECLARATIONS`] per block, and [`MAX_STEPS`]
//!   over the page, where a block costs its declarations squared and `all`
//!   counts as every longhand.
//! - **Grid strings:** [`MAX_CELLS`] words per declaration and [`MAX_PAGE_CELLS`]
//!   over the page, in the strings of grid and custom properties.
//! - **Nesting:** [`MAX_NESTING`] brackets.
//! - **References:** [`MAX_VAR_CHAIN`] links between custom properties over the
//!   page, every declaration of a name counted together.
//! - **Selectors:** [`MAX_COMBINATORS`] in one.
//!
//! A page over any of those fails with
//! [`Error::PageDomLimit`](crate::Error::PageDomLimit): there is nothing
//! sensible to print from half a stylesheet.
//!
//! - **URLs:** blitz-dom panics on a URL it can't resolve in `<img src>`,
//!   `<link href>` and CSS (`docs/upstream/blitz/unresolvable-urls-panic.md`).
//!   Such a URL can't load anything in a browser either, so it goes: the
//!   attribute is removed, and in CSS it becomes `data:,`.
//!
//! All of this runs under a [`Gate`], one deadline and the cancel flag, and the
//! output under [`Limits::output_bytes`](crate::Limits::output_bytes).
//!
//! What isn't bounded here: matching selectors against the tree, which
//! happens in the printer and depends on both. Run your printer in a process of
//! its own if pages come from people you don't trust: a timeout can't stop a
//! thread, or catch what ends a process.

mod chains;
mod rules;
mod safe;
mod tree;

use std::borrow::Cow;
use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use cssparser::{Parser, ParserInput, Token};
use html_escape::decode_html_entities;
use surimono_dom::DomLimits;
use url::Url;

use crate::error::Error;
use crate::prepass::is_island_type;
use crate::resources::{
    BaseHint, Bases, Fetcher, ResourceFailureReason, ResourceKind, Sheets, key_of, known_sheet,
    plan_imports, plan_links,
};
use chains::References;
use tree::TreeLimits;
pub(crate) use tree::too_long;
pub(crate) use tree::{Data, Element, Tree};

/// Most times the output is parsed and screened again. Each level of markup
/// that only a reparse uncovers takes one; real pages take two passes.
const MAX_PASSES: usize = 4;
/// Most nodes the printer's parse may build, the document's default.
const MAX_NODES: usize = DomLimits::DEFAULT_MAX_NODES;
/// Deepest nesting of the printer's tree, the document's default.
const MAX_DEPTH: usize = DomLimits::DEFAULT_MAX_DEPTH;
/// Most attributes on one element.
const MAX_ATTRIBUTES: usize = 4_096;

/// Most bytes of style text in a page: `<style>` and `style` attributes.
/// A large framework's stylesheet is a few MiB.
const MAX_CSS_BYTES: usize = 32 * 1024 * 1024;
/// Most declarations in one block, as `crates/dom` has for an attribute.
const MAX_BLOCK_DECLARATIONS: usize = 4_096;
/// What a page's blocks may cost: `crates/dom`'s bound for one attribute, for
/// the whole page.
const MAX_STEPS: u64 = 1 << 26;
/// Longhands one `all` pushes, rounded up.
const ALL_LONGHANDS: u64 = 512;
/// Most words in the strings of one declaration: a 64 by 64 grid.
const MAX_CELLS: usize = 4_096;
/// Most words in strings of grid and custom properties in a page.
const MAX_PAGE_CELLS: usize = 65_536;
/// Deepest nesting of brackets, as `crates/dom` has for an attribute.
pub(crate) const MAX_NESTING: usize = 32;
/// Most bytes in one `style` attribute, as `crates/dom` has.
const MAX_ATTRIBUTE_BYTES: usize = 8 << 20;
/// Most tokens in one `style` attribute, as `crates/dom` has.
const MAX_ATTRIBUTE_TOKENS: usize = 1 << 16;
/// Longest chain of custom properties naming each other through `var()`. Design
/// tokens have under ten links (primitive, semantic, component, state).
const MAX_VAR_CHAIN: usize = 64;
/// Most combinators in one selector: handwritten CSS has under ten and generated
/// nesting under thirty.
const MAX_COMBINATORS: usize = 64;
/// Tokens between looks at the gate.
const GATE_TOKENS: usize = 1 << 12;

/// When post-run work has to stop: one deadline over all of it, and the
/// caller's cancel flag.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Gate<'a> {
    stop: &'a AtomicBool,
    deadline: Instant,
}

impl<'a> Gate<'a> {
    pub(crate) fn new(stop: &'a AtomicBool, time: Duration) -> Self {
        Self {
            stop,
            deadline: Instant::now() + time,
        }
    }

    /// [`Error::Cancelled`] or [`Error::PageTimeLimit`] once it is time to stop.
    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.stop.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        #[cfg(test)]
        if tests::deadline_by_count() {
            return Err(Error::PageTimeLimit);
        }
        if Instant::now() >= self.deadline {
            return Err(Error::PageTimeLimit);
        }
        Ok(())
    }
}

/// What's left of the page's budget.
#[derive(Debug, Default)]
struct Budget {
    bytes: usize,
    steps: u64,
    cells: usize,
    over: Option<&'static str>,
    /// The gate said stop.
    halted: Option<Error>,
    references: References,
}

impl Budget {
    fn over(&mut self, what: &'static str) {
        self.over.get_or_insert(what);
    }

    fn running(&self) -> bool {
        self.over.is_none() && self.halted.is_none()
    }

    /// What stopped the screen, if anything did.
    fn stopped(&mut self) -> Result<(), Error> {
        if let Some(e) = self.halted.take() {
            return Err(e);
        }
        match self.over {
            Some(what) => Err(Error::PageDomLimit {
                message: format!("the page's CSS is too much for a printer: {what}"),
            }),
            None => Ok(()),
        }
    }

    fn charge_block(&mut self, declarations: u64, alls: u64) {
        let cost = declarations
            .saturating_mul(declarations.saturating_add(alls.saturating_mul(ALL_LONGHANDS)));
        self.steps = self.steps.saturating_add(cost);
        if self.steps > MAX_STEPS {
            self.over("too many repeated declarations");
        }
    }
}

/// One `{}` block's count, or the attribute that acts as one.
#[derive(Debug, Default)]
struct Block {
    declarations: u64,
    alls: u64,
    /// At the start of a declaration, where its name is.
    at_name: bool,
    /// The declaration's name is `grid…` or a custom property's.
    counts_cells: bool,
    cells: usize,
}

impl Block {
    fn new() -> Self {
        Self {
            at_name: true,
            ..Self::default()
        }
    }
}

/// The URL as it would be resolved, if it can be.
fn resolves(url: &str) -> bool {
    // A path, query and fragment of plain characters joins any base: no
    // parse for each of a sheet's URLs (Q-PKG-13: a 4 MB sheet of 100,000
    // URLs spent a fifth of its finish here, parsing the base each time).
    if plain_reference(url) {
        return true;
    }
    static BASE: OnceLock<Option<Url>> = OnceLock::new();
    let base = BASE.get_or_init(|| Url::parse("file:///").ok());
    base.as_ref().is_some_and(|base| base.join(url).is_ok())
}

/// Whether `url` is a relative reference with no scheme, no authority and
/// only characters the URL parser takes as they are or percent-encodes
/// (never a reason to fail): its path, query and fragment.
fn plain_reference(url: &str) -> bool {
    !url.starts_with("//")
        && url
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=@/%?#".contains(&b))
}

/// What a piece of CSS is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Css {
    Sheet,
    /// A `style` attribute, which is one block.
    Attribute,
    /// A media list.
    Media,
}

/// Reads tokens up to the end of this parser's block.
struct Screen<'b> {
    budget: &'b mut Budget,
    gate: &'b Gate<'b>,
    /// Tokens read, and how many are allowed.
    tokens: usize,
    max_tokens: usize,
    /// Byte ranges of `input` to replace, with their replacements.
    fixes: Vec<(Range<usize>, &'static str)>,
}

impl Screen<'_> {
    fn walk(&mut self, p: &mut Parser<'_, '_>, block: &mut Block, depth: usize) {
        // Whether the next string is an `@import`'s URL, or a `url(`'s.
        let mut url_next = false;
        while self.budget.running() {
            let start = p.position().byte_index();
            let Ok(token) = p.next_including_whitespace_and_comments() else {
                return;
            };
            self.tokens += 1;
            if self.tokens > self.max_tokens {
                self.budget.over("too many tokens in a style attribute");
            }
            if self.tokens.is_multiple_of(GATE_TOKENS) {
                self.budget.halted = self.gate.check().err();
            }
            let token = token.clone();
            let end = p.position().byte_index();
            match &token {
                Token::WhiteSpace(_) | Token::Comment(_) => continue,
                Token::Semicolon => {
                    block.declarations += 1;
                    block.at_name = true;
                    block.counts_cells = false;
                    block.cells = 0;
                    url_next = false;
                    continue;
                }
                Token::Ident(name) if block.at_name => {
                    block.at_name = false;
                    block.alls += u64::from(name.eq_ignore_ascii_case("all"));
                    block.counts_cells = name.starts_with("--")
                        || name
                            .get(..4)
                            .is_some_and(|n| n.eq_ignore_ascii_case("grid"));
                    continue;
                }
                Token::AtKeyword(name) => {
                    block.at_name = false;
                    url_next = name.eq_ignore_ascii_case("import");
                    continue;
                }
                Token::UnquotedUrl(url) if !resolves(url) => {
                    self.fixes.push((start..end, "url(data:,)"));
                }
                Token::QuotedString(s) => {
                    if url_next && !resolves(s) {
                        self.fixes.push((start..end, "\"data:,\""));
                    }
                    if block.counts_cells {
                        self.cells(block, s);
                    }
                }
                _ => {}
            }
            block.at_name = false;
            let is_url = matches!(&token, Token::Function(f) if f.eq_ignore_ascii_case("url"));
            url_next = false;
            match token {
                Token::CurlyBracketBlock => {
                    let mut inner = Block::new();
                    self.nested(p, &mut inner, depth, false);
                    self.close(&inner);
                    block.at_name = true;
                }
                Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock => {
                    self.nested(p, block, depth, is_url)
                }
                _ => {}
            }
        }
    }

    fn nested(&mut self, p: &mut Parser<'_, '_>, block: &mut Block, depth: usize, url: bool) {
        if depth >= MAX_NESTING {
            self.budget.over("nested too deeply");
            return;
        }
        let result: Result<(), cssparser::ParseError<'_, ()>> = p.parse_nested_block(|p| {
            if url {
                self.first_string_is_url(p);
            }
            self.walk(p, block, depth + 1);
            Ok(())
        });
        drop(result);
    }

    /// `url("…")`: its string, if that comes first.
    fn first_string_is_url(&mut self, p: &mut Parser<'_, '_>) {
        let state = p.state();
        let start = p.position().byte_index();
        if let Ok(Token::QuotedString(s)) = p.next() {
            if !resolves(s) {
                self.fixes
                    .push((start..p.position().byte_index(), "\"data:,\""));
            }
            return;
        }
        p.reset(&state);
    }

    fn cells(&mut self, block: &mut Block, text: &str) {
        let cells = text.split_ascii_whitespace().count();
        block.cells += cells;
        self.budget.cells += cells;
        if block.cells > MAX_CELLS || self.budget.cells > MAX_PAGE_CELLS {
            self.budget.over("too many grid cells");
        }
    }

    fn close(&mut self, block: &Block) {
        let declarations = block.declarations + 1;
        if declarations > MAX_BLOCK_DECLARATIONS as u64 {
            self.budget.over("too many declarations in a block");
        }
        self.budget.charge_block(declarations, block.alls);
    }
}

/// `css` with what mustn't reach a printer replaced, if anything had to be,
/// charged to `budget`.
fn screen_css(
    css: &str,
    kind: Css,
    budget: &mut Budget,
    gate: &Gate<'_>,
) -> Result<Option<String>, Error> {
    budget.bytes = budget.bytes.saturating_add(css.len());
    let attribute = kind == Css::Attribute;
    if budget.bytes > MAX_CSS_BYTES || (attribute && css.len() > MAX_ATTRIBUTE_BYTES) {
        budget.over("too much CSS");
        return budget.stopped().map(|()| None);
    }
    let mut input = ParserInput::new(css);
    let mut parser = Parser::new(&mut input);
    let mut screen = Screen {
        budget,
        gate,
        tokens: 0,
        max_tokens: if attribute {
            MAX_ATTRIBUTE_TOKENS
        } else {
            usize::MAX
        },
        fixes: Vec::new(),
    };
    let mut top = Block::new();
    top.at_name = attribute;
    screen.walk(&mut parser, &mut top, 0);
    if attribute {
        screen.close(&top);
    }
    let fixes = screen.fixes;
    budget.stopped()?;
    match kind {
        Css::Sheet => budget.references.read_sheet(css, gate)?,
        Css::Attribute => budget.references.read_attribute(css, gate)?,
        Css::Media => {}
    }
    if fixes.is_empty() {
        return Ok(None);
    }
    let mut out = String::with_capacity(css.len());
    let mut at = 0;
    for (range, with) in fixes {
        out.push_str(&css[at..range.start]);
        out.push_str(with);
        at = range.end;
    }
    out.push_str(&css[at..]);
    Ok(Some(out))
}

/// What one pass does to a node.
struct Visit {
    id: usize,
    depth: usize,
    /// Inside an HTML `<template>`.
    inert: bool,
}

/// Whether `element` goes, outside a template.
fn must_go(element: &tree::Element, keep_scripts: bool) -> bool {
    match element.local() {
        "noscript" => true,
        "script" => {
            let island =
                element.is_html("script") && element.attr("type").is_some_and(is_island_type);
            !keep_scripts && !island
        }
        _ => false,
    }
}

/// The `style` attributes on `id`, and the URLs a printer would panic on.
fn screen_attributes(
    tree: &mut Tree,
    id: usize,
    budget: &mut Budget,
    gate: &Gate<'_>,
) -> Result<(), Error> {
    let Some(element) = tree.element_mut(id) else {
        return Ok(());
    };
    let has_media = matches!(element.local(), "link" | "style");
    for a in &mut element.attrs {
        let kind = match a.name.local.as_ref() {
            "style" => Css::Attribute,
            "media" if has_media => Css::Media,
            _ => continue,
        };
        // A malformed media query is `not all` (Media Queries 4 §3.1).
        if kind == Css::Media && a.value.contains([';', '{', '}']) {
            a.value = "not all".into();
        }
        if let Some(fixed) = screen_css(&a.value, kind, budget, gate)? {
            a.value = fixed.as_str().into();
        }
    }
    let url_attribute = match element.local() {
        "img" => "src",
        "link" => "href",
        _ => return Ok(()),
    };
    element
        .attrs
        .retain(|a| a.name.local.as_ref() != url_attribute || resolves(&a.value));
    Ok(())
}

/// The CSS of the `<style>` at `id`, as blitz-dom will read it.
fn screen_style(
    tree: &mut Tree,
    id: usize,
    budget: &mut Budget,
    gate: &Gate<'_>,
) -> Result<(), Error> {
    // Read where it is (Q-PKG-13): a copy is made only for a new text.
    let text = tree.text_of(id);
    if text.len() > MAX_CSS_BYTES {
        budget.over("too much CSS");
        return budget.stopped();
    }
    let css = decode_html_entities(&text);
    let fixed = screen_css(&css, Css::Sheet, budget, gate)?;
    let foreign = tree
        .element(id)
        .is_some_and(|e| e.name.ns != html5ever::ns!(html));
    let new = if fixed.is_some() || (foreign && css.contains("</")) {
        // Decoded, it may hold what would end the element; `\/` is `/` in CSS.
        let css = fixed.map_or(css, Cow::Owned);
        Some(css.replace("</", "<\\/"))
    } else {
        None
    };
    if let Some(new) = new {
        tree.set_text(id, new);
    }
    Ok(())
}

/// One pass over the tree; see the module docs.
fn screen_tree(tree: &mut Tree, keep_scripts: bool, gate: &Gate<'_>) -> Result<(), Error> {
    let mut budget = Budget::default();
    let mut stack = vec![Visit {
        id: 0,
        depth: 0,
        inert: false,
    }];
    while let Some(Visit { id, depth, inert }) = stack.pop() {
        gate.check()?;
        if depth > MAX_DEPTH {
            return Err(Error::PageDomLimit {
                message: format!("the page would nest over {MAX_DEPTH} levels"),
            });
        }
        let mut inside = inert;
        if let Some(element) = tree.element(id) {
            if !inert && must_go(element, keep_scripts) {
                tree.detach(id);
                continue;
            }
            inside |= element.is_html("template");
            let is_style = element.local() == "style";
            screen_attributes(tree, id, &mut budget, gate)?;
            if is_style {
                screen_style(tree, id, &mut budget, gate)?;
            }
        }
        stack.extend(tree.nodes[id].children.iter().rev().map(|&id| Visit {
            id,
            depth: depth + 1,
            inert: inside,
        }));
    }
    gate.check()?;
    if budget.references.longest_chain() > MAX_VAR_CHAIN {
        budget.over("too long a chain of var() references");
    }
    if budget.references.combinators > MAX_COMBINATORS {
        budget.over("too many combinators in a selector");
    }
    budget.stopped()
}

/// How [`finish_page`] goes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Finish {
    /// [`Options::keep_scripts`](crate::Options::keep_scripts).
    pub(crate) keep_scripts: bool,
    /// [`Limits::output_bytes`](crate::Limits::output_bytes).
    pub(crate) max_bytes: usize,
    /// [`Options::printer_safe`](crate::Options::printer_safe).
    pub(crate) printer_safe: bool,
    /// Whether the page may have a `<base>` ([`base_hint`]).
    pub(crate) base: BaseHint,
}

/// A serialized page as a printer may have it; see the module docs. With a
/// fetcher, `<link>`s become `<style>`s and `@import`s are written in first,
/// on the printer's tree, so what they load meets every screen.
///
/// The page is first finished as it was before imports were followed: its
/// loaded `<link>`s written in ([`plan_links`]), settled, and in its
/// printer-safe form. That is the result unless the imports and `data:`
/// sheets ([`plan_imports`]) can all be written in, in the time that is
/// left: planned, screened, settled and made printer-safe again. Anything
/// that keeps them out leaves that first result: a limit, markup that
/// doesn't settle, CSS that may show a `<style>` whose text they change
/// ([`safe::may_show`]: Chrome would print the new text), or the deadline,
/// and then the report says so with a `PageTimeLimit` line, under the first
/// import's URL and each link that waited for this pass. A deadline that
/// comes before the pass has met any of them leaves nothing true to name:
/// that is the page's time-limit error, as at every other step (Q-PKG-17
/// (e)), so a render with no such line is always the page's one output.
/// An import is otherwise an improvement, never the reason a page fails,
/// and costs a page no time before that first result.
pub(crate) fn finish_page(
    html: Cow<'_, str>,
    finish: Finish,
    mut fetcher: Option<&mut Fetcher<'_>>,
    gate: &Gate<'_>,
) -> Result<String, Error> {
    if html.len() > finish.max_bytes {
        return Err(too_long(finish.max_bytes));
    }
    let limits = TreeLimits {
        max_nodes: MAX_NODES,
        max_depth: MAX_DEPTH,
        max_attributes: MAX_ATTRIBUTES,
    };
    let screen = |tree: &mut Tree| screen_tree(tree, finish.keep_scripts, gate);
    let pass = |tree: &mut Tree| -> Result<String, Error> {
        screen(tree)?;
        tree.to_html(finish.max_bytes, gate)
    };
    let loads = fetcher.as_ref().is_some_and(|f| f.has_loader());
    // The page's `<base>` (Q-PKG-14), read from the first parse; every
    // later parse is of the same text, so its node ids are the same.
    let mut bases = None;
    let (sheets, mut tree) = match fetcher.as_deref_mut() {
        Some(fetcher) if loads => {
            let tree = Tree::parse(&html, limits, gate)?;
            let doc = safe::declared_encoding(&tree);
            bases = Bases::of(&tree, finish.base, gate)?;
            (plan_links(&tree, fetcher, gate, doc, bases.as_ref())?, tree)
        }
        _ => (Sheets::default(), Tree::parse(&html, limits, gate)?),
    };
    // What the loader is asked for for a URL written at an element, and the
    // sheet there if surimono has it, for the guard.
    let known_at = |fetcher: &Fetcher<'_>, id: usize, url: &str| {
        let key = key_of(bases.as_ref(), id, url).ok()?;
        let css = known_sheet(fetcher, &key)?;
        Some((key.shared(), key.joined().is_some(), css))
    };
    sheets.apply(&mut tree, None);
    // Q-PKG-12: the links written in, only where the page prints alike
    // ([`safe::links`]); otherwise every link stays as written. Imports
    // aren't loaded yet, so a page with one is left to the second pass.
    let mut first_why = None;
    let written = sheets.written(None);
    if let Some(fetcher) = fetcher.as_deref_mut()
        && !written.is_empty()
    {
        let known = |id: usize, url: &str| known_at(fetcher, id, url);
        first_why = safe::links::not_neutral(&tree, &written, finish.keep_scripts, &known, gate)?;
        if first_why.is_some() {
            tree = Tree::parse(&html, limits, gate)?;
        }
    }
    let settle = |mut out: String| -> Result<String, Error> {
        for _ in 0..MAX_PASSES {
            // Compared as it is written, not written out: a page that has
            // settled, nearly every one, costs no second copy (Q-PKG-13).
            let mut tree = Tree::parse(&out, limits, gate)?;
            screen(&mut tree)?;
            if tree.writes(&out, finish.max_bytes, gate)? {
                return Ok(out);
            }
            out = tree.to_html(finish.max_bytes, gate)?;
        }
        Err(Error::PageFailed {
            message: format!("the page's markup still changed after {MAX_PASSES} parses"),
        })
    };
    let finished = |out: String| -> Result<String, Error> {
        if finish.printer_safe
            && let Some(safe) = printer_safe(&out, limits, finish.max_bytes, gate, screen)?
        {
            return Ok(safe);
        }
        Ok(out)
    };
    // Links kept for any reason but an import not loaded yet stay kept: the
    // same CSS would keep them in the second pass, and keep its imports out
    // (`safe::may_show` with a link left).
    let retry = first_why
        .as_ref()
        .is_none_or(|why| why.starts_with(safe::links::UNREAD_IMPORT));
    // The page as it came is read again only by a second pass: otherwise it
    // goes now, before the first result is written (Q-PKG-13).
    let again = fetcher.is_some() && retry && sheets.may_import(&html);
    let html = again.then_some(html);
    let first = pass(&mut tree)?;
    drop(tree);
    let plain = finished(settle(first)?)?;
    let Some(fetcher) = fetcher else {
        return Ok(plain);
    };
    let Some(html) = html else {
        if let Some(why) = first_why {
            for url in sheets.candidates() {
                fetcher
                    .failures
                    .add(ResourceKind::Stylesheet, url, kept_because(&why));
            }
        }
        return Ok(plain);
    };
    // Then with the imports and the deferred links (and, if the first pass
    // kept them, every link), in the time that is left.
    let mut first_url = None;
    let mut refused = Vec::new();
    let mut second_why = None;
    let mut with_imports = || -> Result<Option<String>, Error> {
        let mut tree = Tree::parse(&html, limits, gate)?;
        let doc = safe::declared_encoding(&tree);
        let imports = plan_imports(
            &tree,
            &sheets,
            fetcher,
            gate,
            loads,
            doc,
            &mut first_url,
            &mut refused,
            bases.as_ref(),
        )?;
        if imports.is_empty() && first_why.is_none() {
            return Ok(None);
        }
        let written = sheets.written(Some(&imports));
        let styles = imports.page_styles();
        sheets.apply(&mut tree, Some(imports));
        let known = |id: usize, url: &str| known_at(fetcher, id, url);
        if !written.is_empty() {
            second_why =
                safe::links::not_neutral(&tree, &written, finish.keep_scripts, &known, gate)?;
            if second_why.is_some() {
                return Ok(None);
            }
        }
        screen_tree(&mut tree, finish.keep_scripts, gate)?;
        if !styles.is_empty() && safe::may_show(&tree, &styles, gate)? {
            second_why = Some("the page's CSS may show a <style> its imports would change".into());
            return Ok(None);
        }
        let first = tree.to_html(finish.max_bytes, gate)?;
        drop(tree);
        let page = finished(settle(first)?)?;
        // The printer-safe pass ends at the deadline with an error, which
        // leaves the first result; checked here too, so nothing finished
        // after the deadline goes out in its place.
        gate.check()?;
        Ok(Some(page))
    };
    let result = with_imports();
    let timed_out = match result {
        Ok(Some(page)) => return Ok(page),
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        Err(Error::PageTimeLimit) => true,
        Ok(None) => second_why.as_deref() == Some(safe::links::OUT_OF_TIME),
        Err(_) => false,
    };
    // The first result goes out. The links it keeps (all of them if the
    // first pass kept them, else those waiting for this pass) each get a
    // line; out of time, so does the first import met, and if that leaves
    // no line saying so, the render ends with the time-limit error.
    let mut reported = false;
    let kept = if first_why.is_some() {
        sheets.candidates()
    } else {
        sheets.deferred_urls()
    };
    if timed_out
        && let Some(url) = &first_url
        && !kept.contains(&url.as_str())
    {
        fetcher.failures.add(
            ResourceKind::Stylesheet,
            url,
            ResourceFailureReason::PageTimeLimit,
        );
        reported = true;
    }
    let reason = if timed_out {
        ResourceFailureReason::PageTimeLimit
    } else {
        kept_because(
            second_why
                .as_deref()
                .or(first_why.as_deref())
                .unwrap_or("the second pass couldn't write it in"),
        )
    };
    for url in kept.iter().filter(|u| !refused.iter().any(|r| r == *u)) {
        fetcher
            .failures
            .add(ResourceKind::Stylesheet, url, reason.clone());
        reported = true;
    }
    // Out of time before this pass met an import or a link (its first parse
    // of the page, say): the first result lacks what the page's one output
    // has, and no line could say which. Q-PKG-17 (e), the reviewer's B1.
    if timed_out && !reported {
        return Err(Error::PageTimeLimit);
    }
    Ok(plain)
}

/// What [`finish_page`] needs to know of the page's `<base>` (Q-PKG-14):
/// nothing when neither the page as it came, `source`, nor its output so
/// far, `out`, has a `<base` tag in any case, which costs a scan of each
/// and keeps every other page as it was; otherwise whether the page may run
/// a script ([`safe::may_run_script`] on a printer's parse of `source`),
/// and whether it has a `<base>` element; a `<base` only in a script's or a
/// comment's text is none. A parse that fails on a limit counts as a page
/// that runs one and has one: its links then stay as written. A cancel and
/// the deadline are errors: an answer the clock picked would make the
/// render's output depend on the machine's speed (Q-PKG-17 (e)); before the
/// scripts, `page.rs` asks this too, with a gate of its own.
pub(crate) fn base_hint(source: &str, out: &str, gate: &Gate<'_>) -> Result<BaseHint, Error> {
    if !has_base_tag(source) && !has_base_tag(out) {
        return Ok(BaseHint::None);
    }
    let limits = TreeLimits {
        max_nodes: MAX_NODES,
        max_depth: MAX_DEPTH,
        max_attributes: MAX_ATTRIBUTES,
    };
    match Tree::parse(source, limits, gate) {
        Ok(tree) => {
            let had = tree
                .nodes
                .iter()
                .any(|n| matches!(&n.data, Data::Element(e) if e.is_html("base")));
            Ok(if safe::may_run_script(&tree) {
                BaseHint::Scripted(had)
            } else if had || has_base_tag(out) {
                BaseHint::Static(crate::resources::was_fostered(&tree))
            } else {
                BaseHint::None
            })
        }
        Err(e @ (Error::Cancelled | Error::PageTimeLimit)) => Err(e),
        Err(_) => Ok(BaseHint::Scripted(true)),
    }
}

/// Whether `html` has `<base` in any case followed by what ends a tag name
/// (so not `<basefont`): every `<base>` element a parser makes has one.
pub(crate) fn has_base_tag(html: &str) -> bool {
    let b = html.as_bytes();
    // `match_indices` on a `char` finds each `<` with `memchr`: a scan of a
    // page costs well under a millisecond per MiB.
    html.match_indices('<').any(|(i, _)| {
        b.get(i + 1..i + 5)
            .is_some_and(|w| w.eq_ignore_ascii_case(b"base"))
            && b.get(i + 5)
                .is_none_or(|&c| matches!(c, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ' | b'/' | b'>'))
    })
}

/// The report's reason for a link the guard kept for `why`.
fn kept_because(why: &str) -> ResourceFailureReason {
    if why == safe::links::OUT_OF_TIME {
        ResourceFailureReason::PageTimeLimit
    } else {
        ResourceFailureReason::LeftAsWritten(why.to_owned())
    }
}

/// `out`, a page that has settled, in its printer-safe form ([`safe`]), or
/// `None` if nothing in it is rewritten.
///
/// The rewrite works on the printer's parse of the settled page, and what it
/// writes has to be settled too: parsed and screened once more, it must come
/// out the same, so the printer still gets a tree that passed every screen. A
/// rewrite that doesn't, or that takes the page over a limit, is dropped, and
/// the page goes out as it was: those are counted, the same on every machine.
/// So is one a browser could decode differently from the page when nothing
/// outside it says the encoding (assumption 7 of [`safe`]). The deadline
/// everything after the scripts shares, and a cancel, end the render here as
/// they do anywhere: a rewrite dropped for time would make the output depend
/// on how fast the machine was, the page printing one way on a quiet machine
/// and another on a loaded one, with nothing in the report to say so
/// (Q-PKG-17 (e)).
fn printer_safe(
    out: &str,
    limits: TreeLimits,
    max_bytes: usize,
    gate: &Gate<'_>,
    screen: impl Fn(&mut Tree) -> Result<(), Error>,
) -> Result<Option<String>, Error> {
    // Nothing a rewrite starts from: most pages stop here.
    let media = out
        .as_bytes()
        .windows(5)
        .any(|w| w.eq_ignore_ascii_case(b"media"));
    let wide = !out.is_ascii() && out.chars().any(safe::wide);
    if !media && !wide && !["<svg", "<pre", "border-"].iter().any(|s| out.contains(s)) {
        return Ok(None);
    }
    let rewritten = || -> Result<Option<String>, Error> {
        let mut tree = Tree::parse(out, limits, gate)?;
        // Assumption 7 of `safe`: read from a file or served with no charset,
        // the output decodes as the page does. A late `<meta>` can name an
        // encoding that doesn't read ASCII as ASCII (`replacement`,
        // ISO-2022-JP), so this holds for ASCII output too. An ESC (U+001B)
        // switches ISO-2022-JP's state, declared or detected, and what follows
        // it pairs by bytes any rewrite can move: no rewrite.
        if out.contains('\u{1b}') {
            return Ok(None);
        }
        let charset = safe::charset(&tree);
        if charset == safe::Charset::Late {
            return Ok(None);
        }
        if !safe::rewrite(&mut tree, out.is_ascii(), gate)? {
            return Ok(None);
        }
        let written = tree.to_html(max_bytes, gate)?;
        drop(tree);
        // Linear in bytes the parse above already read, so cheaper than it
        // and bounded as it is (by `max_bytes`); not counted in the pass's
        // steps, as the parse and the serialization aren't.
        if charset == safe::Charset::Undeclared && !safe::detected_alike(out, &written) {
            return Ok(None);
        }
        let mut again = Tree::parse(&written, limits, gate)?;
        screen(&mut again)?;
        Ok(again.writes(&written, max_bytes, gate)?.then_some(written))
    };
    match rewritten() {
        Ok(safe) => Ok(safe),
        Err(e @ (Error::Cancelled | Error::PageTimeLimit)) => Err(e),
        // Over a limit with what the pass added, which is counted: the page
        // rendered, and an improvement that didn't fit isn't a failure.
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod deadline;

    /// The plain path of [`resolves`] answers as the URL parser does, over
    /// every string of up to three characters of its alphabet and a few
    /// others, and some longer ones.
    #[test]
    fn a_plain_reference_resolves_as_parsed() {
        let base = Url::parse("file:///").unwrap_or_else(|e| panic!("{e}"));
        let alphabet: Vec<char> = "aZ09-._~!$&'()*+,;=@/%?#:\\ []|^{}\u{e9}".chars().collect();
        let mut all = vec![String::new()];
        for _ in 0..3 {
            let longer: Vec<String> = all
                .iter()
                .flat_map(|s| alphabet.iter().map(move |c| format!("{s}{c}")))
                .collect();
            all.extend(longer);
        }
        all.extend(
            [
                "img/a.png",
                "../x/%zz",
                "a?b#c",
                "//host/x",
                "a:b",
                "%41%",
                "@x",
                "=;,",
            ]
            .map(str::to_owned),
        );
        for url in &all {
            assert_eq!(resolves(url), base.join(url).is_ok(), "{url:?}");
            if plain_reference(url) {
                assert!(base.join(url).is_ok(), "{url:?}");
            }
        }
    }

    const WIDE: usize = usize::MAX / 8;

    fn finish(html: &str, keep_scripts: bool, max_bytes: usize) -> Result<String, Error> {
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(600));
        let finish = Finish {
            keep_scripts,
            max_bytes,
            printer_safe: false,
            base: BaseHint::None,
        };
        finish_page(Cow::from(html), finish, None, &gate)
    }

    fn document(body: &str) -> String {
        format!("<!doctype html><html><head></head><body>{body}</body></html>")
    }

    fn screened(body: &str) -> Result<String, Error> {
        finish(&document(body), false, WIDE)
    }

    /// What's in `<body>` after the page's checks.
    fn ok(body: &str) -> String {
        let out = screened(body).unwrap_or_else(|e| panic!("{e}"));
        let inner = out
            .strip_prefix("<!doctype html><html><head></head><body>")
            .and_then(|o| o.strip_suffix("</body></html>"));
        inner.unwrap_or(&out).to_owned()
    }

    fn over(body: &str) {
        match screened(body) {
            Err(Error::PageDomLimit { message }) => assert!(message.contains("CSS"), "{message}"),
            other => panic!("expected PageDomLimit, got {other:?}"),
        }
    }

    #[test]
    fn ordinary_css_goes_through_untouched() {
        for html in [
            "<p>x</p>",
            "<style>p { color: red; background: url(a.png) } @media print { b { all: unset } }</style>",
            "<style>@import \"a.css\"; @import url(b.css);</style>",
            "<style>a::before { content: \"&lt;\" }</style>",
            "<p style=\"color: red; width: calc(1px + (2px * 3))\">x</p>",
            "<div style=\"grid-template-areas: 'a b' 'c d'\"></div>",
            "<img src=\"a.png\"><link rel=\"icon\" href=\"/x.png\">",
        ] {
            assert_eq!(ok(html), html);
        }
    }

    #[test]
    fn urls_a_printer_cant_resolve_go() {
        for (html, want) in [
            (
                "<style>@import \"http://[\";p{color:red}</style>",
                "<style>@import \"data:,\";p{color:red}</style>",
            ),
            (
                "<style>@import url(http://[);</style>",
                "<style>@import url(data:,);</style>",
            ),
            (
                "<style>@font-face{src:url(\"http://[\")}</style>",
                "<style>@font-face{src:url(\"data:,\")}</style>",
            ),
            (
                "<p style=\"background:url(http://[)\">x</p>",
                "<p style=\"background:url(data:,)\">x</p>",
            ),
            ("<img src=\"http://[\">", "<img>"),
            (
                "<link rel=\"stylesheet\" href=\"http://[\">",
                "<link rel=\"stylesheet\">",
            ),
            ("<img src=\"http://&#91;\">", "<img>"),
            // The parser's `image` is `img`.
            ("<image src=\"http://[\">", "<img>"),
            (
                "<svg><link href=\"http://[\"></svg>",
                "<svg><link></link></svg>",
            ),
            // blitz-dom decodes style text, even in HTML's raw text.
            (
                "<style>@import &quot;http://[&quot;;</style>",
                "<style>@import \"data:,\";</style>",
            ),
            // A printer's templates are real children.
            (
                "<template><style>@import 'http://[';</style></template>",
                "<template><style>@import \"data:,\";</style></template>",
            ),
            (
                "<template><img src=\"http://[\"></template>",
                "<template><img></template>",
            ),
            // An SVG style is markup: the parser decodes it, and it is escaped
            // going back.
            (
                "<svg><style>@import &quot;http://[&quot;;</style></svg>",
                "<svg><style>@import \"data:,\";</style></svg>",
            ),
            // All the text under it, as text_content.
            (
                "<svg><style>@import <a>'http://['</a>;</style></svg>",
                "<svg><style>@import \"data:,\";</style></svg>",
            ),
        ] {
            assert_eq!(ok(html), want, "{html}");
        }
    }

    #[test]
    fn decoded_style_text_cant_end_its_element() {
        let out =
            ok("<style>@import &quot;http://[&quot;;a{b:&lt;/style&gt;&lt;script&gt;}</style>");
        assert_eq!(
            out,
            "<style>@import \"data:,\";a{b:<\\/style><script>}</style>"
        );
    }

    #[test]
    fn a_page_cant_outspend_the_budget() {
        over(&format!(
            "<style>{}</style>",
            "a{}".repeat(MAX_CSS_BYTES / 3 + 1)
        ));
        let attr = format!("<p style=\"{}\"></p>", "color:red;".repeat(1000));
        over(&attr.repeat(MAX_CSS_BYTES / 10_000 + 1));
        over(&format!(
            "<style>a{{{}}}</style>",
            "--x:1;".repeat(MAX_BLOCK_DECLARATIONS + 1)
        ));
        // 60 KB of custom properties and `all`, the shape from crates/dom.
        over(&format!(
            "<style>a{{{}{}}}</style>",
            "--x:1;".repeat(3_000),
            "all:inherit;".repeat(1_000)
        ));
        // Blocks that fit, adding up.
        let rule = format!("a{{{}}}", "--x:1;".repeat(4_000));
        over(&format!("<style>{}</style>", rule.repeat(5)));
        over(&format!(
            "<p style=\"{}\"></p>",
            "(".repeat(MAX_NESTING + 2)
        ));
        over(&format!("<style>{}</style>", "a{".repeat(MAX_NESTING + 2)));
        let grid = format!("'{}'", "a ".repeat(MAX_CELLS + 1));
        over(&format!("<p style=\"grid-template-areas:{grid}\"></p>"));
        // Carried in a custom property for a var() to fetch.
        over(&format!("<style>a{{--g:{grid}}}</style>"));
        let cells = format!("<p style=\"--g:'{}'\"></p>", "a ".repeat(MAX_CELLS));
        over(&cells.repeat(MAX_PAGE_CELLS / MAX_CELLS + 1));
        // One attribute's own limits, as crates/dom has them.
        over(&format!(
            "<p style=\"color:{}\"></p>",
            "a,".repeat(MAX_ATTRIBUTE_TOKENS)
        ));
        over(&format!(
            "<p style=\"background:url({})\"></p>",
            "a".repeat(MAX_ATTRIBUTE_BYTES + 1)
        ));
    }

    #[test]
    fn the_budget_reads_the_printers_css() {
        // References the parser decodes in SVG, and blitz-dom in HTML, where
        // it wants the `;`.
        let semi = "--x:1&#59 ".repeat(3_000) + &"all:inherit&#59 ".repeat(1_000);
        over(&format!("<svg><style>a{{{semi}}}</style></svg>"));
        let semi = "--x:1&#59;".repeat(3_000) + &"all:inherit&#59;".repeat(1_000);
        over(&format!("<style>a{{{semi}}}</style>"));
        // In a `<noscript>`, which is markup to a printer.
        let css = format!("{}{}", "--x:1;".repeat(3_000), "all:inherit;".repeat(1_000));
        over(&format!(
            "<template><noscript></template><style>a{{{css}}}</style></noscript>"
        ));
    }

    #[test]
    fn scripts_and_noscript_go_however_they_got_here() {
        const ISLAND: &str =
            "<script type=\"application/vnd.surimono+json\" data-renderer=\"t\">{}</script>";
        for (html, want) in [
            // As a comment's text ended early by what it held.
            ("<!----><script>alert(1)</script><!---->", ""),
            ("<!----><noscript>NS</noscript><!---->", ""),
            // As a raw-text element's.
            ("<style></style><script>x</script>", "<style></style>"),
            ("<xmp></xmp><noscript>x</noscript>", "<xmp></xmp>"),
            ("<iframe></iframe><script>x</script>", "<iframe></iframe>"),
            // An HTML style in SVG reparses as foreign content.
            (
                "<svg><style><script>x</script></style></svg>",
                "<svg><style></style></svg>",
            ),
            // Upper case is the same element to a parser.
            ("<SCRIPT>x</SCRIPT><NOSCRIPT>y</NOSCRIPT>z", "z"),
            (ISLAND, ISLAND),
            // A marker whose text closes the script: what follows is no marker.
            (
                "<script type=\"application/vnd.surimono+json\">{}</script><script>x</script>",
                "<script type=\"application/vnd.surimono+json\">{}</script>",
            ),
            // A noscript as a printer reads it, opened in a template.
            (
                "<template><noscript></template><script>alert(1)</script>\
                 <noscript>NS</noscript></noscript>x",
                "<template><noscript></noscript></template>x",
            ),
            // No template in SVG: a real script in a real tree.
            (
                "<svg><template><script>alert(1)</script><noscript>NS</noscript></template></svg>",
                "<svg><template></template></svg>",
            ),
            // No integration point in blitz-html: a style holding markup.
            (
                "<math><annotation-xml encoding=text/html><style><script>alert(1)</script></style>\
                 </annotation-xml></math>",
                "<math><annotation-xml encoding=\"text/html\"><style></style></annotation-xml></math>",
            ),
            // A nested foreign script, with its own namespace.
            ("<svg><script>alert(1)</script></svg>", "<svg></svg>"),
            ("<svg><noscript>a</noscript></svg>", "<svg></svg>"),
        ] {
            assert_eq!(ok(html), want, "{html}");
        }
        let inert =
            "<template><script>x</script><noscript>y</noscript></template><script>z</script>";
        assert_eq!(
            ok(inert),
            "<template><script>x</script><noscript>y</noscript></template>"
        );
        let kept = finish(
            &document("<script>x</script><noscript>y</noscript>"),
            true,
            WIDE,
        );
        assert_eq!(
            kept.ok().as_deref(),
            Some("<!doctype html><html><head></head><body><script>x</script></body></html>")
        );
    }

    #[test]
    fn limits_hold_on_the_printers_parse() {
        let limit = |body: &str| match screened(body) {
            Err(Error::PageDomLimit { .. }) => {}
            other => panic!("expected PageDomLimit, got {other:?}"),
        };
        // Past the document's depth in what the page's own parse called text.
        limit(&format!(
            "<template><noscript></template>{}</noscript>",
            "<div>".repeat(20_000)
        ));
        limit(&"<div>".repeat(MAX_DEPTH + 1));
        limit(&"<br>".repeat(MAX_NODES + 1));
        // Moved deep by the parser after it was placed.
        limit(&format!("{}{}", "<b>".repeat(600), "<p>x</b>"));
        limit(&format!(
            "<p {}></p>",
            (0..=MAX_ATTRIBUTES)
                .map(|i| format!("a{i}"))
                .collect::<Vec<_>>()
                .join(" ")
        ));
        assert_eq!(
            ok(&"<div>".repeat(MAX_DEPTH - 4)).matches("</div>").count(),
            MAX_DEPTH - 4
        );
    }

    #[test]
    fn the_output_is_a_fixed_point() {
        for (html, want) in [
            // The parser drops a first newline.
            ("<pre>\n\nx</pre>", "<pre>\n\nx</pre>"),
            ("<textarea>\n\nx</textarea>", "<textarea>\n\nx</textarea>"),
            // A literal one would come back a newline.
            ("<p>a&#13;b</p>", "<p>a&#13;b</p>"),
            ("<p title=\"a&#13;b\"></p>", "<p title=\"a&#13;b\"></p>"),
            // Nothing can close it.
            ("<p>a</p><plaintext>x</b>", "<p>a</p><plaintext>x</b>"),
            // Past a comment, which goes.
            ("<pre><!--c-->\nx</pre>", "<pre>\n\nx</pre>"),
            // Names the parser adjusts in foreign content.
            (
                "<svg xmlns:xlink=\"a\" xlink:href=\"b\" xml:lang=\"c\" viewBox=\"0 0 1 1\"></svg>",
                "<svg xmlns:xlink=\"a\" xlink:href=\"b\" xml:lang=\"c\" viewBox=\"0 0 1 1\"></svg>",
            ),
            // What no parser builds but a tree can hold.
            (
                "<form><div></form><form>x</form>",
                "<form><div>x</div></form>",
            ),
        ] {
            let out = finish(&document(html), false, WIDE).unwrap_or_else(|e| panic!("{e}"));
            assert!(out.contains(want), "{html}: {out}");
            let again = finish(&out, false, WIDE).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(again, out, "{html}");
        }
    }

    #[test]
    fn no_literal_feff_stays_in_the_output() {
        let mark = '\u{feff}';
        for html in [
            format!("<p>a{mark}b</p>"),
            format!("<p title=\"a{mark}b\" a{mark}b=\"c\"></p>"),
            format!("<a{mark}b>x</a{mark}b>"),
            format!("<style>p{mark}{{color:red}}</style>"),
            format!("<xmp>a{mark}b</xmp>"),
            format!("<svg><style>p{mark}{{color:red}}</style></svg>"),
        ] {
            let out = finish(&document(&html), false, WIDE).unwrap_or_else(|e| panic!("{e}"));
            assert!(!out.contains(mark), "{html}: {out}");
            assert_eq!(
                finish(&out, false, WIDE).as_ref().ok(),
                Some(&out),
                "{html}"
            );
        }
        assert_eq!(ok(&format!("<p>a{mark}b</p>")), "<p>a&#xfeff;b</p>");
    }

    #[test]
    fn a_media_list_holds_no_rule() {
        for (html, want) in [
            (
                "<link rel=\"a\" media=\"print\">",
                "<link rel=\"a\" media=\"print\">",
            ),
            (
                "<style media=\"print\"></style>",
                "<style media=\"print\"></style>",
            ),
            (
                "<link rel=\"a\" media=\"a{b:c}\">",
                "<link rel=\"a\" media=\"not all\">",
            ),
            (
                "<link rel=\"a\" media=\"a;b\">",
                "<link rel=\"a\" media=\"not all\">",
            ),
            (
                "<style media=\"}\"></style>",
                "<style media=\"not all\"></style>",
            ),
            // Other elements' `media` is no CSS to a printer.
            ("<source media=\"a;b\">", "<source media=\"a;b\">"),
        ] {
            assert_eq!(ok(html), want, "{html}");
        }
        over(&format!(
            "<link rel=\"a\" media=\"{}\">",
            "(".repeat(MAX_NESTING + 2)
        ));
    }

    #[test]
    fn text_in_a_foreign_style_is_normalized() {
        for (html, want) in [
            (
                "<svg><style>a{b:&lt;/style&gt;}</style></svg>",
                "<svg><style>a{b:&lt;\\/style&gt;}</style></svg>",
            ),
            (
                "<math><style>a{b:&lt;/c}</style></math>",
                "<math><style>a{b:&lt;\\/c}</style></math>",
            ),
        ] {
            assert_eq!(ok(html), want, "{html}");
        }
        // HTML's raw text stays as it was.
        assert_eq!(ok("<style>a{b:</c}</style>"), "<style>a{b:</c}</style>");
    }

    fn chain(links: usize) -> String {
        let declarations: String = (0..links)
            .map(|i| format!("--v{}:var(--v{i});", i + 1))
            .collect();
        format!("<style>:root{{--v0:1;{declarations}}}</style>")
    }

    #[test]
    fn references_chain_only_so_far() {
        assert_eq!(ok(&chain(MAX_VAR_CHAIN)), chain(MAX_VAR_CHAIN));
        over(&chain(MAX_VAR_CHAIN + 1));
        // Across elements: a name is one name.
        let split: String = (0..=MAX_VAR_CHAIN)
            .map(|i| format!("<p style=\"--v{}:var(--v{i})\"></p>", i + 1))
            .collect();
        over(&split);
        // Inside a fallback, a bracket or a block of the value.
        for value in ["var(--x,var(--v{i}))", "(;var(--v{i}))", "{a:var(--v{i})}"] {
            let links: String = (0..=MAX_VAR_CHAIN)
                .map(|i| format!("--v{}:{};", i + 1, value.replace("{i}", &i.to_string())))
                .collect();
            over(&format!("<style>a{{{links}}}</style>"));
        }
        // A `{}` in a value doesn't end the declaration, at any level.
        for value in ["{}var(--v{i})", "[{}var(--v{i})]", "({})var(--v{i})"] {
            let links: String = (0..=MAX_VAR_CHAIN)
                .map(|i| format!("--v{}:{};", i + 1, value.replace("{i}", &i.to_string())))
                .collect();
            over(&format!("<style>a{{{links}}}</style>"));
        }
        // A selector that looks like a name is a selector.
        for shape in [
            "--s,a{{{}}}",
            "@media all{{--s,a{{{}}}}}",
            "a{{--s,b{{{}}}}}",
        ] {
            let links: String = (0..=MAX_VAR_CHAIN)
                .map(|i| {
                    let link = format!("--v{}:var(--v{i})", i + 1);
                    shape
                        .replace("{{{}}}", &format!("{{{link}}}"))
                        .replace("{{", "{")
                        .replace("}}", "}")
                })
                .collect();
            over(&format!("<style>{links}</style>"));
        }
        // A cycle counts each of its links.
        let size = MAX_VAR_CHAIN + 2;
        let ring: String = (0..size)
            .map(|i| format!("--v{i}:var(--v{});", (i + 1) % size))
            .collect();
        over(&format!("<style>a{{{ring}}}</style>"));
        // But not against what only uses it: these chains are two links long.
        let users: String = (0..MAX_VAR_CHAIN * 2)
            .map(|i| format!("--d{i}:var(--x);"))
            .collect();
        for shared in ["a{--x:var(--x,red)}", ".a{--x:var(--on)}.b{--on:var(--x)}"] {
            let html = format!("<style>{shared}:root{{{users}}}</style>");
            assert_eq!(ok(&html), html);
        }
        // Many references aren't a chain, and leaves aren't links.
        let names: String = (0..4000).map(|i| format!("--a{i}:var(--b);")).collect();
        let many = format!(
            "<style>a{{{names}{}}}</style>",
            "color:var(--c);".repeat(50)
        );
        assert_eq!(ok(&many), many);
        let own = "<style>a{--a:var(--a,red)}</style>";
        assert_eq!(ok(own), own);
    }

    #[test]
    fn selectors_have_only_so_many_combinators() {
        let rule = |n: usize, with: &str| format!("a{}{{}}", with.repeat(n));
        for with in [" b", ">b", " > b", "+b", "~b"] {
            let fits = format!("<style>{}</style>", rule(MAX_COMBINATORS, with));
            assert_eq!(ok(&fits), fits);
            over(&format!(
                "<style>{}</style>",
                rule(MAX_COMBINATORS + 1, with)
            ));
        }
        // In a nested rule, and past a list inside a pseudo-class.
        let long = rule(MAX_COMBINATORS + 1, " b");
        over(&format!("<style>@media print{{{long}}}</style>"));
        over(&format!("<style>a{{{long}}}</style>"));
        over(&format!("<style>a:is(b,c){long}</style>"));
        // An unclosed bracket is one rule a browser drops, however long.
        let typo = format!(
            "<style>.a:not(.b {{color:red}}{}</style>",
            ".c .d {color:red}".repeat(MAX_COMBINATORS)
        );
        assert!(ok(&typo).contains(".a:not(.b"));
        // With no block, it's no rule.
        let unfinished = format!("<style>a{}</style>", " b".repeat(MAX_COMBINATORS + 1));
        assert_eq!(ok(&unfinished), unfinished);
        // An entry that isn't one leaves the rest of a forgiving list.
        let chain = format!(".a{}", "+.a".repeat(MAX_COMBINATORS + 5));
        for selector in [
            format!(":is({chain})"),
            format!(":is({chain},{{}})"),
            format!(":is({chain},;)"),
            format!(":where({chain},{{}})"),
            format!("{chain}+:is(.c,{{}})"),
            format!(":is({{}},.c)+{chain}"),
            format!("x{{{chain}+:is(.c,;)"),
            format!("@media print{{{chain}+:is(.c,{{}})"),
        ] {
            let closers = selector.matches("x{").count() + selector.matches("@media").count();
            let rest = "}".repeat(closers);
            over(&format!("<style>{selector}{{color:red}}{rest}</style>"));
        }
        // A list in a pseudo-class is no chain.
        let items = format!(
            "<style>:is({}a){{}}</style>",
            "a, ".repeat(MAX_COMBINATORS * 2)
        );
        assert_eq!(ok(&items), items);
        // A comma starts another selector, and a declaration's spaces are none.
        let list = format!("<style>{}a{{}}</style>", "a b,".repeat(MAX_COMBINATORS * 2));
        assert_eq!(ok(&list), list);
        let spaces = "1px ".repeat(MAX_COMBINATORS * 2);
        let declaration = format!("<style>a{{margin:{spaces}}}</style>");
        assert_eq!(ok(&declaration), declaration);
    }

    /// Q-PKG-14: only a page with a `<base` tag is parsed again; one that
    /// runs a script counts as one whose base may have moved (HTML §4.2.3
    /// for what a `base` element is; `<basefont>` is another element).
    #[test]
    fn a_base_hint_reads_only_pages_with_a_base_tag() {
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(60));
        let hint = |source: &str| base_hint(source, "", &gate).unwrap_or_else(|e| panic!("{e}"));
        for none in ["", "<basefont>", "<p>base</p>", "<bases>", "&lt;base>"] {
            assert_eq!(hint(none), BaseHint::None, "{none}");
        }
        for plain in [
            "<base href=a/>",
            "<BASE\thref=a/>",
            "<base/>",
            "<p onclick=x><base>",
        ] {
            assert_eq!(hint(plain), BaseHint::Static(false), "{plain}");
        }
        for scripted in [
            "<base><script>1</script>",
            "<base><svg><script>1</script></svg>",
            "<base><body onload=x>",
            "<base><iframe srcdoc=x></iframe>",
            "<base><iframe src=x></iframe>",
            "<base><a href=' javascript:x'>",
            "<base><noscript><script>1</script></noscript>",
            "<base><frameset><frame src=x></frameset>",
        ] {
            assert_eq!(hint(scripted), BaseHint::Scripted(true), "{scripted}");
        }
        assert_eq!(
            base_hint("<p>", "<base href=a/>", &gate).ok(),
            Some(BaseHint::Static(false))
        );
        // A `<base` in a script's or a comment's text is no element.
        assert_eq!(hint("<script>'<base>'</script>"), BaseHint::Scripted(false));
        assert_eq!(hint("<!--<base>-->"), BaseHint::None);
        assert_eq!(
            hint("<base><script type=application/vnd.surimono+json>{}</script>"),
            BaseHint::Static(false)
        );
    }

    #[test]
    fn no_doctype_stays_no_doctype() {
        let out = finish("<p>x", false, WIDE).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(out, "<html><head></head><body><p>x</p></body></html>");
    }

    #[test]
    fn comments_go() {
        assert_eq!(
            ok("a<!-- x -->b<svg><style>c<!--d-->e</style></svg>"),
            "ab<svg><style>ce</style></svg>"
        );
    }

    #[test]
    fn the_output_limit_is_a_typed_error() {
        let html = document(&"<p>x</p>".repeat(100));
        for max in [10, 50, 500] {
            match finish(&html, false, max) {
                Err(Error::PageDomLimit { message }) => {
                    assert!(message.contains("output limit"), "{message}");
                }
                other => panic!("{other:?}"),
            }
        }
        // A small input that a parse would write out as much longer.
        let cap = html.len() + 8;
        assert!(finish(&html, false, cap).is_ok());
    }

    thread_local! {
        /// For [`Gate::check`] in this thread: how many more checks pass
        /// before the deadline counts as come, and stays come; `None` for
        /// the clock alone. A deadline at a chosen step, the same on every
        /// run and every machine (Q-PKG-17 (e)).
        static CHECKS_LEFT: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    }

    /// Whether a deadline set by [`CHECKS_LEFT`] has come; counts a check.
    pub(super) fn deadline_by_count() -> bool {
        CHECKS_LEFT.with(|c| match c.get() {
            Some(0) => true,
            Some(n) => {
                c.set(Some(n - 1));
                false
            }
            None => false,
        })
    }

    /// Q-PKG-17 (e): wherever the deadline falls, finishing a page gives its
    /// one output or the time-limit error. The printer-safe pass used to drop
    /// its rewrite at the deadline and the page went out without it, with
    /// nothing in the report: under load, one render in a hundred or so of
    /// a library's page went out with `@media print` where the others had
    /// `@media all`. The deadline is put at every one of the gate's checks
    /// in turn, the printer-safe pass's included, so nothing here depends on
    /// time.
    #[test]
    fn no_deadline_changes_the_output() {
        let rules: String = (0..40)
            .map(|i| {
                format!(
                    "@media print{{.p{i}{{display:block}}}}.s{i}{{margin:{}px}}",
                    i % 9
                )
            })
            .collect();
        let body: String = (0..40)
            .map(|i| format!("<pre class=\"p{i}\">a\n b</pre><p class=\"s{i}\">t</p>"))
            .collect();
        let html = format!(
            "<!doctype html><html><head><style>{rules}</style></head><body>{body}</body></html>"
        );
        let finishing = Finish {
            keep_scripts: false,
            max_bytes: WIDE,
            printer_safe: true,
            base: BaseHint::None,
        };
        let stop = AtomicBool::new(false);
        let wide = Gate::new(&stop, Duration::from_secs(600));
        let run = |checks: Option<u64>| {
            CHECKS_LEFT.with(|c| c.set(checks));
            let out = finish_page(Cow::from(&*html), finishing, None, &wide);
            let left = CHECKS_LEFT.with(|c| c.replace(None));
            (out, left)
        };
        let (full, left) = run(Some(u64::MAX));
        let full = full.unwrap_or_else(|e| panic!("{e}"));
        assert!(full.contains("@media all{.p0{"), "not rewritten");
        let checks = u64::MAX - left.unwrap_or(u64::MAX);
        // Every node of every parse and write is a check: a few hundred.
        assert!(checks > 100, "{checks} checks");
        for n in 0..=checks {
            match run(Some(n)).0 {
                Ok(out) => assert!(
                    out == full,
                    "a deadline at check {n} of {checks} gave another output"
                ),
                Err(Error::PageTimeLimit) => {}
                Err(e) => panic!("a deadline at check {n}: {e}"),
            }
        }
        // Past the last check, the page as always.
        assert_eq!(run(Some(checks)).0.ok().as_ref(), Some(&full));
    }

    #[test]
    fn the_gate_stops_every_step() {
        let html = document(&"<p style=\"color:red\">x</p>".repeat(1000));
        let finishing = Finish {
            keep_scripts: false,
            max_bytes: WIDE,
            printer_safe: true,
            base: BaseHint::None,
        };
        let stop = AtomicBool::new(true);
        let gate = Gate::new(&stop, Duration::from_secs(60));
        assert!(matches!(
            finish_page(Cow::from(&*html), finishing, None, &gate),
            Err(Error::Cancelled)
        ));
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::ZERO);
        assert!(matches!(
            finish_page(Cow::from(&*html), finishing, None, &gate),
            Err(Error::PageTimeLimit)
        ));
        // A tag that never ends is stopped between chunks.
        let tag = format!("<p {}", "a".repeat(1 << 20));
        assert!(matches!(
            finish_page(Cow::from(&*tag), finishing, None, &gate),
            Err(Error::PageTimeLimit)
        ));
        // CSS: past its first look at the gate, a stop still gets through.
        let gate = Gate::new(&stop, Duration::from_millis(0));
        let mut budget = Budget::default();
        let long = "a ".repeat(GATE_TOKENS);
        assert!(matches!(
            screen_css(&long, Css::Sheet, &mut budget, &gate),
            Err(Error::PageTimeLimit)
        ));
        // And past the screen, in what reads rules, at any depth.
        let sheet = wrapped(MAX_NESTING - 2, GATE_TOKENS);
        let attribute = format!("--a:{}", "b ".repeat(GATE_TOKENS));
        assert!(matches!(
            References::default().read_sheet(&sheet, &gate),
            Err(Error::PageTimeLimit)
        ));
        let cancelled = AtomicBool::new(true);
        let gate = Gate::new(&cancelled, Duration::from_secs(60));
        assert!(matches!(
            References::default().read_sheet(&sheet, &gate),
            Err(Error::Cancelled)
        ));
        assert!(matches!(
            References::default().read_attribute(&attribute, &gate),
            Err(Error::Cancelled)
        ));
    }

    /// A rule holding `words`, under `depth` declarations that turn out to be
    /// rules.
    fn wrapped(depth: usize, words: usize) -> String {
        format!(
            "a{{{}{}{}}}",
            "b:{".repeat(depth),
            " a".repeat(words),
            "}".repeat(depth)
        )
    }

    #[test]
    fn nested_rules_are_read_once() {
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(600));
        let words = 20_000;
        let mut flat = References::default();
        assert!(flat.read_sheet(&wrapped(0, words), &gate).is_ok());
        let mut deep = References::default();
        assert!(
            deep.read_sheet(&wrapped(MAX_NESTING - 2, words), &gate)
                .is_ok()
        );
        assert!(
            deep.tokens < flat.tokens + 100,
            "{} {}",
            deep.tokens,
            flat.tokens
        );
    }

    #[test]
    fn strings_elsewhere_arent_cells() {
        let text = format!("<p style=\"content:'{}'\"></p>", "a ".repeat(MAX_CELLS + 1));
        assert_eq!(ok(&text), text);
    }

    #[test]
    fn a_style_element_over_several_chunks_is_read_whole() {
        // Longer than the parser's chunks, with the bad URL at the end.
        let css = format!("{}@import \"http://[\";", "p{color:red}".repeat(100_000));
        let out = ok(&format!("<style>{css}</style>"));
        assert!(
            out.ends_with("@import \"data:,\";</style>"),
            "{}",
            &out[out.len() - 80..]
        );
        assert_eq!(out.len(), css.len() + "<style></style>".len() - 2);
    }

    /// Markup that has to come out the same from any number of checks, and
    /// clean to the printer, whatever order it's in.
    #[test]
    fn scrambled_markup_settles_and_stays_clean() {
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        for _ in 0..1_500 {
            let html = tree::tests::scrambled(&mut seed);
            let Ok(out) = finish(&html, false, WIDE) else {
                continue;
            };
            assert_eq!(
                finish(&out, false, WIDE).as_ref().ok(),
                Some(&out),
                "{html}"
            );
            let limits = TreeLimits {
                max_nodes: MAX_NODES,
                max_depth: MAX_DEPTH,
                max_attributes: MAX_ATTRIBUTES,
            };
            let stop = AtomicBool::new(false);
            let gate = Gate::new(&stop, Duration::from_secs(60));
            let tree = Tree::parse(&out, limits, &gate).unwrap_or_else(|e| panic!("{e}"));
            let mut stack = vec![(0, false)];
            while let Some((id, inert)) = stack.pop() {
                let mut inside = inert;
                if let Some(e) = tree.element(id) {
                    assert!(
                        inert || !matches!(e.local(), "script" | "noscript"),
                        "{html}: {out}"
                    );
                    inside |= e.is_html("template");
                }
                stack.extend(tree.nodes[id].children.iter().map(|&c| (c, inside)));
            }
        }
    }
}
