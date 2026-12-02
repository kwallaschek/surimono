//! The tree a printer's parser builds, and what can be written back from it.
//!
//! fulgur parses with blitz-html, which feeds html5ever into a blitz-dom
//! document. That document acts on each node as it joins (`style` attributes
//! and `<style>` text go to stylo, unresolvable URLs panic), so it can't be
//! built to look at it first. [`Tree::parse`] drives html5ever with the same
//! settings into a plain arena, and every decision that shapes the tree is
//! blitz-html's:
//!
//! - scripting off, so `<noscript>` holds markup;
//! - doctypes dropped, with the quirks mode still worked out;
//! - a template's contents are its children (`get_template_contents` answers
//!   with the template), which is why a printer reads `<style>` in one;
//! - no annotation-xml integration points (the hook keeps its default), so
//!   `<math><annotation-xml encoding=text/html><style>` holds markup;
//! - text appends to a text node just before it, and comments don't;
//! - the input goes in through the same reader and decoder, so the parser's
//!   buffers fall where a printer's do.
//!
//! What it writes back holds no literal U+FEFF, which keeps the printer's parse
//! the same as ours.
//!
//! The tests below compare this tree with blitz-html's own.

use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell};
use std::io::{self, Read};

use html5ever::driver::{self, ParseOpts};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tokenizer::TokenizerOpts;
use html5ever::tree_builder::{ElementFlags, NodeOrText, QuirksMode, TreeBuilderOpts, TreeSink};
use html5ever::{Attribute, LocalName, QualName, ns};

use super::Gate;
use crate::error::Error;

/// What a parse may build, as [`surimono_dom::DomLimits`] has for a document.
#[derive(Debug, Clone, Copy)]
pub(super) struct TreeLimits {
    pub(super) max_nodes: usize,
    pub(super) max_depth: usize,
    pub(super) max_attributes: usize,
}

/// An element, as the parser made it.
#[derive(Debug)]
pub(crate) struct Element {
    pub(crate) name: QualName,
    pub(crate) attrs: Vec<Attribute>,
}

impl Element {
    /// Its name, in whatever namespace: blitz-dom goes by the local name.
    pub(crate) fn local(&self) -> &str {
        self.name.local.as_ref()
    }

    pub(crate) fn is_html(&self, local: &str) -> bool {
        self.name.ns == ns!(html) && self.local() == local
    }

    /// The first attribute with this local name.
    pub(crate) fn attr(&self, local: &str) -> Option<&str> {
        let found = self.attrs.iter().find(|a| a.name.local.as_ref() == local);
        found.map(|a| a.value.as_ref())
    }
}

#[derive(Debug)]
pub(crate) enum Data {
    Document,
    Element(Element),
    Text(String),
    /// Never written back, and no text to a `<style>`.
    Comment,
}

#[derive(Debug)]
pub(crate) struct Node {
    pub(crate) parent: Option<usize>,
    pub(crate) children: Vec<usize>,
    pub(crate) data: Data,
    /// As placed, for the check while feeding; moves don't update it.
    depth: u32,
}

/// A text this long that has to grow is grown to what is left of the page
/// ([`Tree::append_text`]).
const LONG_TEXT: usize = 64 * 1024;

/// See the module docs. Node 0 is the document.
#[derive(Debug)]
pub(crate) struct Tree {
    pub(crate) nodes: Vec<Node>,
    quirks: bool,
    /// Answers for a handle that isn't an element, which html5ever never
    /// passes: its handles come from its stack of open elements.
    no_name: QualName,
}

impl Tree {
    fn new() -> Self {
        let document = Node {
            parent: None,
            children: Vec::new(),
            data: Data::Document,
            depth: 0,
        };
        Self {
            nodes: vec![document],
            quirks: false,
            no_name: QualName::new(None, ns!(html), LocalName::from("")),
        }
    }

    fn add(&mut self, data: Data) -> usize {
        self.nodes.push(Node {
            parent: None,
            children: Vec::new(),
            data,
            depth: 0,
        });
        self.nodes.len() - 1
    }

    /// Links `child` under `parent` as blitz-dom does: added to the list with
    /// `add` first, then taken off its old parent's list by id.
    fn link(&mut self, parent: usize, child: usize, add: impl FnOnce(&mut Vec<usize>)) {
        add(&mut self.nodes[parent].children);
        let depth = self.nodes[parent].depth.saturating_add(1);
        let node = &mut self.nodes[child];
        node.depth = depth;
        if let Some(old) = node.parent.replace(parent) {
            self.nodes[old].children.retain(|c| *c != child);
        }
    }

    /// Appends `text` to the text node `node`, if it is one. `left` is how
    /// much of the page the parser hasn't read: a long text (a sheet) that
    /// has to grow grows to what can still come where that is less than
    /// doubling, else doubles: never past twice its length, so a page of
    /// many long texts never reserves more than about twice itself (Q-PKG-13,
    /// review of #225: reserving the rest of the page for each long text
    /// took 2.3 GB of address space for a 24 MB page of 200 sheets).
    fn append_text(&mut self, node: Option<usize>, text: &str, left: usize) -> bool {
        let last = node.map(|n| &mut self.nodes[n].data);
        if let Some(Data::Text(t)) = last {
            if t.len() >= LONG_TEXT && t.capacity() - t.len() < text.len() {
                let rest = text.len().saturating_add(left).saturating_add(LONG_TEXT);
                t.reserve_exact(rest.min(t.len().max(text.len())));
            }
            t.push_str(text);
            return true;
        }
        false
    }

    /// Takes `id` and what's under it out of the tree.
    pub(crate) fn detach(&mut self, id: usize) {
        if let Some(parent) = self.nodes[id].parent.take() {
            self.nodes[parent].children.retain(|c| *c != id);
        }
    }

    /// `id`'s only child becomes a text node holding `text`.
    /// The text it had is let go (Q-PKG-13: a sheet replaced stayed held).
    pub(crate) fn set_text(&mut self, id: usize, text: String) {
        for child in std::mem::take(&mut self.nodes[id].children) {
            let old = &mut self.nodes[child];
            old.parent = None;
            if let Data::Text(t) = &mut old.data {
                *t = String::new();
            }
        }
        let new = self.add(Data::Text(text));
        self.link(id, new, |c| c.push(new));
    }

    /// Whether the page is in quirks mode: it has no doctype that says otherwise.
    pub(crate) fn quirks(&self) -> bool {
        self.quirks
    }

    /// Adds an HTML `<style>` holding `css` as child number `at` of `parent`.
    pub(crate) fn insert_style(&mut self, parent: usize, at: usize, css: String) {
        let name = QualName::new(None, ns!(html), LocalName::from("style"));
        let style = self.add(Data::Element(Element {
            name,
            attrs: Vec::new(),
        }));
        let at = at.min(self.nodes[parent].children.len());
        self.link(parent, style, |c| c.insert(at, style));
        let text = self.add(Data::Text(css));
        self.link(style, text, |c| c.push(text));
    }

    /// The text under `id`, at any depth, as blitz-dom's `text_content`:
    /// borrowed where it is one text node, as a `<style>`'s nearly always is.
    pub(crate) fn text_of(&self, id: usize) -> Cow<'_, str> {
        if let [only] = self.nodes[id].children[..]
            && let Data::Text(t) = &self.nodes[only].data
        {
            return Cow::Borrowed(t);
        }
        let mut out = String::new();
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n];
            match &node.data {
                Data::Text(t) => out.push_str(t),
                Data::Element(_) => stack.extend(node.children.iter().rev().copied()),
                Data::Document | Data::Comment => {}
            }
        }
        Cow::Owned(out)
    }

    /// Every element named `local` in any namespace, in tree order.
    pub(crate) fn elements_named(&self, local: &str) -> Vec<usize> {
        let mut found = Vec::new();
        let mut stack = vec![0];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n];
            if let Data::Element(e) = &node.data
                && e.local() == local
            {
                found.push(n);
            }
            stack.extend(node.children.iter().rev().copied());
        }
        found
    }

    pub(crate) fn element(&self, id: usize) -> Option<&Element> {
        match &self.nodes[id].data {
            Data::Element(e) => Some(e),
            _ => None,
        }
    }

    pub(crate) fn element_mut(&mut self, id: usize) -> Option<&mut Element> {
        match &mut self.nodes[id].data {
            Data::Element(e) => Some(e),
            _ => None,
        }
    }

    /// Parses `html` as a printer does; see the module docs.
    pub(super) fn parse(html: &str, limits: TreeLimits, gate: &Gate<'_>) -> Result<Self, Error> {
        let watch = Watch::default();
        watch.left.set(html.len());
        let sink = Sink {
            tree: RefCell::new(Self::new()),
            watch: &watch,
        };
        let mut feed = Feed {
            rest: html.as_bytes(),
            gate,
            watch: &watch,
            limits,
            stopped: None,
        };
        let parser = driver::parse_document(sink, printer_opts()).from_utf8();
        let tree = match parser.read_from(&mut feed) {
            Ok(tree) => tree,
            Err(e) => {
                return Err(feed.stopped.take().unwrap_or_else(|| Error::PageFailed {
                    message: format!("reading the page: {e}"),
                }));
            }
        };
        gate.check()?;
        watch.check(limits)?;
        // A long text grew by doubling as it was read: held without the room
        // left over (Q-PKG-13).
        let mut tree = tree;
        for node in &mut tree.nodes {
            if let Data::Text(t) = &mut node.data
                && t.capacity() - t.len() > LONG_TEXT.max(t.len() / 8)
            {
                t.shrink_to_fit();
            }
        }
        Ok(tree)
    }

    /// Writes the tree as HTML that parses back to it: HTML §13.3 for scripting
    /// off, without comments, with what §13.3 leaves to a reparse put right.
    ///
    /// - A newline starting a `<pre>`, `<textarea>` or `<listing>` is doubled,
    ///   because the parser drops the first.
    /// - A carriage return is written as a reference, because a parser turns a
    ///   literal one into a newline.
    /// - `<plaintext>` ends the document: nothing can close it, so its text is
    ///   the last thing written.
    pub(super) fn to_html(&self, max_bytes: usize, gate: &Gate<'_>) -> Result<String, Error> {
        // Sized for what it will about be, so a long page isn't grown into
        // twice its size (Q-PKG-13): its texts, and each element's tags and
        // attributes as written unescaped.
        // Only what is in the tree: a text replaced or a node taken out
        // stays in `nodes`.
        let mut size: usize = 16;
        let mut stack = vec![0];
        while let Some(id) = stack.pop() {
            let node = &self.nodes[id];
            size = size.saturating_add(match &node.data {
                Data::Text(t) => t.len(),
                Data::Element(e) => e.attrs.iter().fold(5 + 2 * e.local().len(), |n, a| {
                    n + 4 + a.name.local.len() + a.value.len()
                }),
                Data::Document | Data::Comment => 0,
            });
            stack.extend_from_slice(&node.children);
        }
        let mut out = String::with_capacity(size.min(max_bytes.saturating_add(1)));
        self.write(&mut out, max_bytes, gate)?;
        // Held while the page is settled and checked: not with the room
        // its growth left (Q-PKG-13).
        out.shrink_to_fit();
        Ok(out)
    }

    /// Whether [`Tree::to_html`] would give `expected`, found without
    /// writing it: compared as it goes, and stopped at the first byte that
    /// differs. The same errors, wherever the output would be the same.
    pub(super) fn writes(
        &self,
        expected: &str,
        max_bytes: usize,
        gate: &Gate<'_>,
    ) -> Result<bool, Error> {
        let mut same = Matches {
            expected: expected.as_bytes(),
            at: 0,
            same: true,
        };
        self.write(&mut same, max_bytes, gate)?;
        Ok(same.same && same.at == expected.len())
    }

    fn write(&self, out: &mut impl Out, max_bytes: usize, gate: &Gate<'_>) -> Result<(), Error> {
        enum Step {
            Open(usize),
            Close(usize),
        }
        if !self.quirks {
            out.push_str("<!doctype html>");
        }
        let mut stack: Vec<Step> = self.nodes[0]
            .children
            .iter()
            .rev()
            .map(|&c| Step::Open(c))
            .collect();
        while let Some(step) = stack.pop() {
            gate.check()?;
            if out.differs() {
                return Ok(());
            }
            if out.len() > max_bytes {
                return Err(too_long(max_bytes));
            }
            let id = match step {
                Step::Close(id) => {
                    if let Some(e) = self.element(id) {
                        if e.is_html("plaintext") {
                            break;
                        }
                        out.push_str("</");
                        out.push_str(&without_mark(e.local()));
                        out.push_str(">");
                    }
                    continue;
                }
                Step::Open(id) => id,
            };
            let node = &self.nodes[id];
            match &node.data {
                Data::Document | Data::Comment => {}
                Data::Text(text) => {
                    if out.len().saturating_add(text.len()) > max_bytes {
                        return Err(too_long(max_bytes));
                    }
                    let parent = node.parent.and_then(|p| self.element(p));
                    if parent.is_some_and(holds_raw_text) {
                        out.push_str(&without_mark(text));
                    } else {
                        escape_into(text, false, out);
                    }
                }
                Data::Element(e) => {
                    out.push_str("<");
                    out.push_str(&without_mark(e.local()));
                    for a in &e.attrs {
                        out.push_str(" ");
                        if let Some(prefix) = attribute_prefix(&a.name) {
                            out.push_str(prefix);
                            out.push_str(":");
                        }
                        out.push_str(&without_mark(&a.name.local));
                        out.push_str("=\"");
                        escape_into(&a.value, true, out);
                        out.push_str("\"");
                    }
                    out.push_str(">");
                    if is_void(e) {
                        continue;
                    }
                    let first = node
                        .children
                        .iter()
                        .map(|&c| &self.nodes[c].data)
                        .find(|d| !matches!(d, Data::Comment));
                    if drops_first_newline(e)
                        && let Some(Data::Text(t)) = first
                        && t.starts_with('\n')
                    {
                        out.push_str("\n");
                    }
                    stack.push(Step::Close(id));
                    stack.extend(node.children.iter().rev().map(|&c| Step::Open(c)));
                }
            }
        }
        if out.len() > max_bytes {
            return Err(too_long(max_bytes));
        }
        Ok(())
    }
}

/// The error for a page past [`Limits::output_bytes`](crate::Limits::output_bytes).
pub(crate) fn too_long(max_bytes: usize) -> Error {
    Error::PageDomLimit {
        message: format!("the page's HTML is over the output limit of {max_bytes} bytes"),
    }
}

/// The settings of blitz-html 0.2.0's `parse_into_mutator`.
fn printer_opts() -> ParseOpts {
    ParseOpts {
        tokenizer: TokenizerOpts::default(),
        tree_builder: TreeBuilderOpts {
            exact_errors: false,
            scripting_enabled: false,
            iframe_srcdoc: false,
            drop_doctype: true,
            quirks_mode: QuirksMode::NoQuirks,
        },
    }
}

/// `text` with no U+FEFF, for where a reference can't stand in for one.
fn without_mark(text: &str) -> Cow<'_, str> {
    if text.contains('\u{feff}') {
        Cow::Owned(text.replace('\u{feff}', ""))
    } else {
        Cow::Borrowed(text)
    }
}

/// The prefix of an attribute's serialized name (HTML §13.3, "serializing HTML
/// fragments"): by its namespace, none for no namespace and for `xmlns`
/// itself, `xml`, `xmlns` or `xlink` for those, and its own otherwise. Never
/// an empty one: html5ever 0.35 gives `xmlns` on a foreign element the prefix
/// `Some("")`, which written as it is would print `:xmlns`.
fn attribute_prefix(name: &QualName) -> Option<&str> {
    if name.ns == ns!() {
        None
    } else if name.ns == ns!(xml) {
        Some("xml")
    } else if name.ns == ns!(xmlns) {
        (name.local != *"xmlns").then_some("xmlns")
    } else if name.ns == ns!(xlink) {
        Some("xlink")
    } else {
        name.prefix.as_deref().filter(|p| !p.is_empty())
    }
}

/// HTML §13.3's list, without `noscript`: scripting is off.
fn holds_raw_text(e: &Element) -> bool {
    e.name.ns == ns!(html)
        && matches!(
            e.local(),
            "style" | "script" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext"
        )
}

fn is_void(e: &Element) -> bool {
    e.name.ns == ns!(html)
        && matches!(
            e.local(),
            "area"
                | "base"
                | "basefont"
                | "bgsound"
                | "br"
                | "col"
                | "embed"
                | "frame"
                | "hr"
                | "img"
                | "input"
                | "keygen"
                | "link"
                | "meta"
                | "param"
                | "source"
                | "track"
                | "wbr"
        )
}

fn drops_first_newline(e: &Element) -> bool {
    e.name.ns == ns!(html) && matches!(e.local(), "pre" | "textarea" | "listing")
}

/// What [`Tree::write`] writes to: a `String`, or [`Matches`].
trait Out {
    fn push_str(&mut self, text: &str);
    fn len(&self) -> usize;
    /// Nothing more needs writing: it already differs.
    fn differs(&self) -> bool {
        false
    }
}

impl Out for String {
    fn push_str(&mut self, text: &str) {
        String::push_str(self, text);
    }

    fn len(&self) -> usize {
        String::len(self)
    }
}

/// Compares what is written with `expected`, holding none of it.
struct Matches<'e> {
    expected: &'e [u8],
    at: usize,
    same: bool,
}

impl Out for Matches<'_> {
    fn push_str(&mut self, text: &str) {
        let end = self.at.saturating_add(text.len());
        self.same &= self.expected.get(self.at..end) == Some(text.as_bytes());
        self.at = end;
    }

    fn len(&self) -> usize {
        self.at
    }

    fn differs(&self) -> bool {
        !self.same
    }
}

fn escape_into(text: &str, attribute: bool, out: &mut impl Out) {
    let mut start = 0;
    for (i, c) in text.char_indices() {
        let with = match c {
            '&' => "&amp;",
            '\u{a0}' => "&nbsp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '\r' => "&#13;",
            '\u{feff}' => "&#xfeff;",
            '"' if attribute => "&quot;",
            _ => continue,
        };
        out.push_str(&text[start..i]);
        out.push_str(with);
        start = i + c.len_utf8();
    }
    out.push_str(&text[start..]);
}

/// How the parse is going, for the loop that feeds it.
#[derive(Default)]
struct Watch {
    /// Bytes of the page not given to the parser yet.
    left: Cell<usize>,
    created: Cell<usize>,
    deepest: Cell<u32>,
    attributes: Cell<usize>,
}

impl Watch {
    fn check(&self, limits: TreeLimits) -> Result<(), Error> {
        let message = if self.created.get() > limits.max_nodes {
            format!("the page would parse to over {} nodes", limits.max_nodes)
        } else if self.deepest.get() as usize > limits.max_depth {
            format!("the page would nest over {} levels", limits.max_depth)
        } else if self.attributes.get() > limits.max_attributes {
            format!(
                "an element would have over {} attributes",
                limits.max_attributes
            )
        } else {
            return Ok(());
        };
        Err(Error::PageDomLimit { message })
    }
}

/// The page's bytes as a reader, as blitz-html reads them from a slice. Between
/// reads it looks at the gate and the limits; html5ever checks each attribute
/// against the tag's others, so cost grows with a tag's length, but no one read
/// takes long, and a tag that never ends is stopped here.
struct Feed<'a> {
    rest: &'a [u8],
    gate: &'a Gate<'a>,
    watch: &'a Watch,
    limits: TreeLimits,
    /// Why it stopped, which `io::Error` can't carry.
    stopped: Option<Error>,
}

impl Read for Feed<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let go_on = self
            .gate
            .check()
            .and_then(|()| self.watch.check(self.limits));
        if let Err(e) = go_on {
            self.stopped = Some(e);
            return Err(io::Error::other("stopped"));
        }
        let read = self.rest.read(buffer);
        self.watch.left.set(self.rest.len());
        read
    }
}

/// blitz-html's sink, with an arena in place of the document.
struct Sink<'w> {
    tree: RefCell<Tree>,
    watch: &'w Watch,
}

impl Sink<'_> {
    fn note_attributes(&self, count: usize) {
        self.watch
            .attributes
            .set(self.watch.attributes.get().max(count));
    }

    fn created(&self) {
        self.watch.created.set(self.watch.created.get() + 1);
    }

    fn placed(&self, tree: &Tree, id: usize) {
        let deepest = self.watch.deepest.get().max(tree.nodes[id].depth);
        self.watch.deepest.set(deepest);
    }
}

impl TreeSink for Sink<'_> {
    type Output = Tree;
    type Handle = usize;
    type ElemName<'a>
        = Ref<'a, QualName>
    where
        Self: 'a;

    fn finish(self) -> Tree {
        self.tree.into_inner()
    }

    fn parse_error(&self, _msg: std::borrow::Cow<'static, str>) {}

    fn get_document(&self) -> usize {
        0
    }

    fn elem_name<'a>(&'a self, target: &'a usize) -> Ref<'a, QualName> {
        Ref::map(self.tree.borrow(), |tree| {
            tree.element(*target).map_or(&tree.no_name, |e| &e.name)
        })
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, _: ElementFlags) -> usize {
        self.created();
        self.note_attributes(attrs.len());
        self.tree
            .borrow_mut()
            .add(Data::Element(Element { name, attrs }))
    }

    fn create_comment(&self, _text: StrTendril) -> usize {
        self.created();
        self.tree.borrow_mut().add(Data::Comment)
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> usize {
        self.created();
        self.tree.borrow_mut().add(Data::Comment)
    }

    fn append(&self, parent: &usize, child: NodeOrText<usize>) {
        let mut tree = self.tree.borrow_mut();
        let id = match child {
            NodeOrText::AppendNode(id) => id,
            NodeOrText::AppendText(text) => {
                let last = tree.nodes[*parent].children.last().copied();
                if tree.append_text(last, &text, self.watch.left.get()) {
                    return;
                }
                tree.add(Data::Text(text.to_string()))
            }
        };
        tree.link(*parent, id, |c| c.push(id));
        self.placed(&tree, id);
    }

    fn append_before_sibling(&self, sibling: &usize, new_node: NodeOrText<usize>) {
        let mut tree = self.tree.borrow_mut();
        let Some(parent) = tree.nodes[*sibling].parent else {
            return;
        };
        let at = tree.nodes[parent]
            .children
            .iter()
            .position(|c| c == sibling);
        let at = at.unwrap_or(tree.nodes[parent].children.len());
        let id = match new_node {
            NodeOrText::AppendNode(id) => id,
            NodeOrText::AppendText(text) => {
                let before = at.checked_sub(1).map(|i| tree.nodes[parent].children[i]);
                if tree.append_text(before, &text, self.watch.left.get()) {
                    return;
                }
                tree.add(Data::Text(text.to_string()))
            }
        };
        tree.link(parent, id, |c| c.insert(at, id));
        self.placed(&tree, id);
    }

    fn append_based_on_parent_node(
        &self,
        element: &usize,
        prev_element: &usize,
        child: NodeOrText<usize>,
    ) {
        let has_parent = self.tree.borrow().nodes[*element].parent.is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}

    /// As blitz-html: the template itself.
    fn get_template_contents(&self, target: &usize) -> usize {
        *target
    }

    fn same_node(&self, x: &usize, y: &usize) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.tree.borrow_mut().quirks = mode == QuirksMode::Quirks;
    }

    fn add_attrs_if_missing(&self, target: &usize, attrs: Vec<Attribute>) {
        let mut tree = self.tree.borrow_mut();
        let Some(element) = tree.element_mut(*target) else {
            return;
        };
        for attr in attrs {
            if !element.attrs.iter().any(|a| a.name == attr.name) {
                element.attrs.push(attr);
            }
        }
        let count = element.attrs.len();
        self.note_attributes(count);
    }

    fn remove_from_parent(&self, target: &usize) {
        self.tree.borrow_mut().detach(*target);
    }

    fn reparent_children(&self, node: &usize, new_parent: &usize) {
        let mut tree = self.tree.borrow_mut();
        let children = std::mem::take(&mut tree.nodes[*node].children);
        for child in children {
            tree.link(*new_parent, child, |c| c.push(child));
        }
    }
}

#[cfg(test)]
pub(super) mod tests {

    /// A long text never grows past twice its length, however much of the
    /// page is left to read (the review of #225: 200 sheets of 100 KB in a
    /// 24 MB page each reserved the rest of the page).
    #[test]
    fn a_long_text_grows_to_at_most_twice_its_length() {
        let mut tree = Tree::new();
        let node = tree.add(Data::Text(String::new()));
        let chunk = "x".repeat(4096);
        let mut left = 24 << 20;
        for _ in 0..100 {
            assert!(tree.append_text(Some(node), &chunk, left));
            left -= chunk.len();
            let Data::Text(t) = &tree.nodes[node].data else {
                panic!("not a text");
            };
            assert!(
                t.capacity() <= 2 * t.len().max(LONG_TEXT) + chunk.len(),
                "{} bytes reserved for {}",
                t.capacity(),
                t.len()
            );
        }
        // Near the end of the page it grows once to what is left.
        let mut tree = Tree::new();
        let node = tree.add(Data::Text("y".repeat(LONG_TEXT * 4)));
        assert!(tree.append_text(Some(node), &chunk, 1000));
        let Data::Text(t) = &tree.nodes[node].data else {
            panic!("not a text");
        };
        assert!(t.capacity() <= LONG_TEXT * 4 + chunk.len() + 1000 + LONG_TEXT);
    }

    use std::fmt::Write;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use blitz_dom::{BaseDocument, DocumentConfig, NodeData};
    use blitz_html::HtmlDocument;

    use super::*;

    const WIDE: TreeLimits = TreeLimits {
        max_nodes: usize::MAX,
        max_depth: usize::MAX,
        max_attributes: usize::MAX,
    };

    fn attr_line(out: &mut String, prefix: &str, local: &str, value: &str) {
        let _ = writeln!(out, "  @{prefix}:{local}={value:?}");
    }

    /// One line per node, sorted attributes, for either tree.
    fn dump_ours(tree: &Tree) -> String {
        let mut out = String::new();
        let mut stack = vec![(0, 0)];
        while let Some((id, depth)) = stack.pop() {
            let node = &tree.nodes[id];
            let _ = write!(out, "{depth} ");
            match &node.data {
                Data::Document => out.push_str("document\n"),
                Data::Comment => out.push_str("comment\n"),
                Data::Text(t) => {
                    let _ = writeln!(out, "{t:?}");
                }
                Data::Element(e) => {
                    let _ = writeln!(out, "{:?} {}", e.name.ns, e.name.local);
                    let mut attrs: Vec<_> = e.attrs.iter().collect();
                    attrs.sort_by_key(|a| (a.name.prefix.clone(), a.name.local.clone()));
                    for a in attrs {
                        let prefix = a.name.prefix.as_deref().unwrap_or("");
                        attr_line(&mut out, prefix, &a.name.local, &a.value);
                    }
                }
            }
            stack.extend(node.children.iter().rev().map(|&c| (c, depth + 1)));
        }
        out
    }

    fn dump_blitz(doc: &BaseDocument) -> String {
        let mut out = String::new();
        let mut stack = vec![(0, 0)];
        while let Some((id, depth)) = stack.pop() {
            let node = doc.get_node(id).unwrap_or_else(|| panic!("node {id}"));
            let _ = write!(out, "{depth} ");
            match &node.data {
                NodeData::Document => out.push_str("document\n"),
                NodeData::Comment => out.push_str("comment\n"),
                NodeData::Text(t) => {
                    let _ = writeln!(out, "{:?}", t.content);
                }
                NodeData::Element(e) | NodeData::AnonymousBlock(e) => {
                    let _ = writeln!(out, "{:?} {}", e.name.ns, e.name.local);
                    let mut attrs: Vec<_> = e.attrs().iter().collect();
                    attrs.sort_by_key(|a| (a.name.prefix.clone(), a.name.local.clone()));
                    for a in attrs {
                        let prefix = a.name.prefix.as_deref().unwrap_or("");
                        attr_line(&mut out, prefix, &a.name.local, &a.value);
                    }
                }
            }
            stack.extend(node.children.iter().rev().map(|&c| (c, depth + 1)));
        }
        out
    }

    fn ours(html: &str) -> Tree {
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(60));
        Tree::parse(html, WIDE, &gate).unwrap_or_else(|e| panic!("{e}"))
    }

    fn assert_same_tree(html: &str) {
        let config = DocumentConfig {
            base_url: Some("file:///".to_owned()),
            ..DocumentConfig::default()
        };
        let doc = HtmlDocument::from_html(html, config);
        assert_eq!(dump_ours(&ours(html)), dump_blitz(&doc), "{html}");
    }

    #[test]
    fn the_tree_is_blitz_htmls() {
        for html in [
            "<!doctype html><title>t</title><p>x",
            "<p>no doctype",
            "<!doctype html><template><noscript></template><p>x</p></noscript>y",
            "<!doctype html><head><noscript><link rel=x><meta name=y></noscript></head>",
            "<!doctype html><svg><template><p></template></svg>",
            "<!doctype html><svg><style>a&amp;b</style><title><p>x</p></title></svg>",
            "<!doctype html><svg viewBox=\"0 0 1 1\" xlink:href=\"a\" xml:lang=\"en\"><foreignObject><p>x</foreignObject></svg>",
            "<!doctype html><math><annotation-xml encoding=text/html><style><b>x</b></style></annotation-xml></math>",
            "<!doctype html><math><mtext><p>x</mtext><mi><style>y</style></mi></math>",
            "<!doctype html><table><tr><td>a<table>b</table>c<tr>d</table>e",
            "<!doctype html><table>x<b>y<td>z</b></table>",
            "<!doctype html><b><p>x</b>y</p><a href=1>a<a href=2>b",
            "<!doctype html><a><table><a>x</a></table>",
            "<!doctype html><b><i><u><p>a</b>b</i>c</u>d</p>",
            "<!doctype html><select><option>a<optgroup><xmp>b</xmp></select>",
            "<!doctype html><form><div></form><form>x</form>",
            "<!doctype html><html a=1><body b=2><html c=3 a=4><body d=5 b=6>",
            "<!doctype html><frameset><frame><noframes>x</noframes></frameset>",
            "<!doctype html><pre>\n\nx</pre><textarea>\n\ny</textarea><listing>\nz</listing>",
            "<!doctype html><plaintext>x</plaintext><b>y",
            "<!doctype html><script><!--<script>x</script>y--></script>z",
            "<!doctype html><style>a</style</style>b",
            "<!doctype html><p a<b=c \"=d =e>x</p>",
            "<!doctype html><br/></br></p><image src=a><isindex>",
            "<!doctype html><template><tr><td>a</template><template><col></template>",
            "<!doctype html><template shadowrootmode=open><p>x</p></template>",
            "<?pi x><!doctype html><!--a--><html><!--b--><head><!--c-->x<!--d-->y",
            "<table><p>quirks keeps p open<table>",
        ] {
            assert_same_tree(html);
        }
    }

    /// Takes `html` to just around where a reader's buffer ends.
    fn pad_to_a_read(html: &mut String, how: u64) {
        let filler = if how % 2 == 0 { 'x' } else { 'あ' };
        let target = 4_090 + (how >> 1) % 9;
        while html.len() < target as usize {
            html.push(filler);
        }
    }

    #[test]
    fn the_tree_is_blitz_htmls_wherever_a_read_ends() {
        for filler in ['x', 'é', 'あ', '😀'] {
            for extra in 0..filler.len_utf8() + 3 {
                let mut html = String::from("<!doctype html><p>");
                while html.len() + filler.len_utf8() <= 4_096 {
                    html.push(filler);
                }
                html.push_str(&"a".repeat(extra));
                html.push('\u{feff}');
                html.push_str("<b title=\"\u{feff}\">x\u{feff}</b>あ");
                assert_same_tree(&html);
            }
        }
    }

    fn step(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    /// A page of markup likely to confuse parsers, from `seed`.
    pub(in crate::print) fn scrambled(seed: &mut u64) -> String {
        const PIECES: &[&str] = &[
            "<table>",
            "</table>",
            "<tr>",
            "<td>",
            "<caption>",
            "<select>",
            "<option>",
            "<a>",
            "<b>",
            "</b>",
            "<i>",
            "<p>",
            "</p>",
            "<div>",
            "</div>",
            "<svg>",
            "</svg>",
            "<math>",
            "</math>",
            "<mtext>",
            "<mi>",
            "<annotation-xml encoding=text/html>",
            "</annotation-xml>",
            "<foreignObject>",
            "</foreignObject>",
            "<desc>",
            "<title>",
            "</title>",
            "<template>",
            "</template>",
            "<noscript>",
            "</noscript>",
            "<style>",
            "</style>",
            "<script>",
            "</script>",
            "<textarea>",
            "</textarea>",
            "<xmp>",
            "</xmp>",
            "<iframe>",
            "</iframe>",
            "<noembed>",
            "</noembed>",
            "<noframes>",
            "</noframes>",
            "<plaintext>",
            "<frameset>",
            "<form>",
            "</form>",
            "<!--",
            "-->",
            "--!>",
            "<!",
            "<?",
            "<head>",
            "<body>",
            "</body>",
            "<html>",
            "</html>",
            "<pre>\n\n",
            "<br>",
            "</br>",
            "<image src=a>",
            "<img src=a>",
            "text",
            " ",
            "&amp;",
            "&lt;script&gt;",
            "\"",
            "'",
            ">",
            "<",
            "</",
            "\n",
            "&#13;",
            "\u{feff}",
        ];
        let mut html = String::from(if step(seed) % 2 == 0 {
            "<!doctype html>"
        } else {
            ""
        });
        let pad_at = step(seed) % 120;
        for i in 0..(step(seed) % 40) {
            html.push_str(PIECES[(step(seed) % PIECES.len() as u64) as usize]);
            if i == pad_at {
                pad_to_a_read(&mut html, step(seed));
            }
        }
        html
    }

    #[test]
    fn scrambled_markup_makes_the_same_tree() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        for _ in 0..1_500 {
            assert_same_tree(&scrambled(&mut seed));
        }
    }

    fn written(html: &str) -> String {
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(60));
        ours(html)
            .to_html(usize::MAX, &gate)
            .unwrap_or_else(|e| panic!("{e}"))
    }

    /// HTML §13.3, an attribute's serialized name: by its namespace, so the
    /// `xmlns` html5ever gives the prefix `Some("")` is written with no colon,
    /// and `xmlns:xlink`, `xlink:href` and `xml:lang` keep theirs (P2-DOM-13).
    #[test]
    fn foreign_attributes_are_written_by_namespace() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" \
            xmlns:xlink=\"http://www.w3.org/1999/xlink\" xml:lang=\"en\">\
            <use xlink:href=\"#a\"></use></svg>\
            <math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mi>x</mi></math>";
        // A standards-mode page is written with its doctype.
        let page = format!("<!doctype html><html><head></head><body>{svg}</body></html>");
        let out = written(&page);
        assert_eq!(out, page);
        // What is written parses to the same tree, so the printer reads it.
        assert_eq!(written(&out), out);
        assert_same_tree(&out);
    }

    /// The page a printer gets: an `xmlns` from the markup and one a script
    /// set (KaTeX's `setAttribute`) are both written `xmlns="…"`.
    #[test]
    fn a_printed_page_writes_xmlns_with_no_colon() {
        let font = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/fonts/NotoSans-Regular.ttf");
        let bytes = std::fs::read(&font).unwrap_or_else(|e| panic!("{}: {e}", font.display()));
        let renderer = crate::Renderer::new(crate::Options::new().font(bytes))
            .unwrap_or_else(|e| panic!("{e}"));
        let page = "<!doctype html><html><head></head><body>\
            <svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\"><rect width=\"1\" height=\"1\"></rect></svg>\
            <script>const m = document.createElementNS('http://www.w3.org/1998/Math/MathML', 'math');\
            m.setAttribute('xmlns', 'http://www.w3.org/1998/Math/MathML'); m.textContent = 'x';\
            document.body.append(m);</script></body></html>";
        let out = renderer
            .render_page(page)
            .unwrap_or_else(|e| panic!("{e}"))
            .html;
        assert!(
            out.contains("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\">"),
            "{out}"
        );
        assert!(
            out.contains("<math xmlns=\"http://www.w3.org/1998/Math/MathML\">x</math>"),
            "{out}"
        );
        assert!(!out.contains(":xmlns"), "{out}");
    }
}
