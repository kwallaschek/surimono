//! A page's CSS as the printer-safe pass ([`super::safe`]) needs it: which
//! rules there are, what each declares, and which elements a rule's selector
//! could match.
//!
//! This reads CSS the way Chrome does, since the pass has to leave Chrome's
//! rendering alone: the raw text of a `<style>`, split into rules and
//! declarations by CSS Syntax's own steps on `cssparser` tokens. Nothing is
//! resolved. Every answer is one-sided instead: [`Subject::may_match`] says no
//! only when a type, class or id in the selector's last compound rules the
//! element out, and anything this reader doesn't know (a keyframe, a
//! namespace prefix, a bracket that never closes) counts as a rule that
//! matches everything. So "no rule that may match this element declares
//! `display`" is true of the page whatever else is.
//!
//! **This reader decides what a page may show, so it never reads fewer
//! rules than Chromium applies.** Where Chromium's reading of an item
//! depends on whether its block holds declarations or rules (a `--x: {}`
//! ends at its block in a list of rules and holds it as a custom property's
//! value among declarations; a `;` ends an item among declarations and is
//! part of a style rule's prelude in a list of rules), the reader ends every
//! item at a `;` and at a block, in every context. That yields every rule
//! either reading yields: the rules after a custom property's value, and the
//! style rules a stray `;` makes Chromium drop, are rules here too, and a
//! rule read that Chromium doesn't apply only makes the pass more careful.
//! Measured as a superset in Chromium 153 for 38 prefixes in every path of
//! up to three of `@media`, `@supports`, `@layer`, `@container`, `@scope`
//! and a style rule (Q-PKG-08, probe7: tests/data/css-contexts).
//!
//! The reader also says when a page's CSS holds something it doesn't know at
//! all: an at-rule or a pseudo-class that isn't on its lists ([`Flags`]). The
//! lists are what the pass was written and measured against; a page with
//! anything else is one the pass can't speak for, and leaves alone.

use std::ops::Range;

use cssparser::{Parser, ParserInput, Token};

use super::tree::Element;
use super::{GATE_TOKENS, Gate, MAX_NESTING};
use crate::error::Error;

/// A declaration: its name in lower case, and where its value is in the text
/// it came from, `!important` included.
#[derive(Debug)]
pub(super) struct Decl {
    pub(super) name: String,
    pub(super) value: Range<usize>,
    /// It is in an at-rule's block, inside its rule or around it: it may not
    /// apply when the rule does.
    pub(super) conditional: bool,
}

/// The at-rules this reader knows: what each holds, and that none of them
/// brings in CSS from elsewhere or writes declarations into a rule that may
/// match a `<style>` or `<head>`. `@import` is known and has a flag of its
/// own. Of the later ones (Q-PKG-08): `@view-transition` holds descriptors
/// for navigations only; `@function` defines what a `--name()` in a value
/// gives, so it reaches an element only through a declaration this reader
/// sees (a `display: --f()` counts as one that shows); `@position-try` holds
/// only inset, margin, size, self-alignment and anchor properties for an
/// element that names it in `position-try-fallbacks`, none of which shows an
/// element or is a border's, and that property isn't one the newline was
/// measured under. An `attr()` in any of their blocks is seen as anywhere.
const KNOWN_AT_RULES: &[&str] = &[
    "charset",
    "container",
    "counter-style",
    "font-face",
    "font-feature-values",
    "font-palette-values",
    "function",
    "import",
    "keyframes",
    "-webkit-keyframes",
    "layer",
    "media",
    "namespace",
    "page",
    "position-try",
    "property",
    "scope",
    "starting-style",
    "supports",
    "view-transition",
    // In `@page`.
    "top-left-corner",
    "top-left",
    "top-center",
    "top-right",
    "top-right-corner",
    "bottom-left-corner",
    "bottom-left",
    "bottom-center",
    "bottom-right",
    "bottom-right-corner",
    "left-top",
    "left-middle",
    "left-bottom",
    "right-top",
    "right-middle",
    "right-bottom",
];

/// The pseudo-classes this reader knows. Each matches an element by its own
/// state or attributes, by its ancestors, or by its place among its siblings:
/// none looks at what an element holds, as `:has()` does, so nothing put into
/// `<head>` changes what any of them matches outside it.
const KNOWN_PSEUDO_CLASSES: &[&str] = &[
    "active",
    "any-link",
    "checked",
    "default",
    "defined",
    "dir",
    "disabled",
    "empty",
    "enabled",
    "first",
    "first-child",
    "first-of-type",
    "focus",
    "focus-visible",
    "focus-within",
    "fullscreen",
    "hover",
    "in-range",
    "indeterminate",
    "invalid",
    "is",
    "lang",
    "last-child",
    "last-of-type",
    "left",
    "link",
    "not",
    "nth-child",
    "nth-last-child",
    "nth-last-of-type",
    "nth-of-type",
    "only-child",
    "only-of-type",
    "open",
    "optional",
    "out-of-range",
    "placeholder-shown",
    "read-only",
    "read-write",
    "required",
    "right",
    "root",
    "scope",
    "target",
    "valid",
    "visited",
    "where",
    "-webkit-any",
    "-webkit-any-link",
    "-webkit-autofill",
    "-moz-any",
    "-moz-any-link",
    "-moz-focusring",
    "-moz-placeholder",
    "-ms-input-placeholder",
];

/// Most bytes ([`Subject::bytes`]) one rule's selector list may copy from
/// its parent's subjects for `&` (CSS Nesting 1 §4). Each copy would
/// otherwise multiply the subjects by the parent's at every level of nesting
/// (`a,b,…{&,&,…{`): past this, the rule may match anything, which only takes
/// rewrites away.
const MAX_COPIED: usize = 16 * 1024;

/// Bytes of copies a page may make for `&`, per byte of all the CSS read so
/// far (sheets and `style` attributes together), and with [`COPIES_BASE`]
/// once: sibling rules each copying their parent's subjects
/// (`*,*,…{&{}&{}…}`) can't make the reader hold more than a few times the
/// CSS, however it is split into sheets and attributes. Past it every `&`
/// the page has left may match anything.
const COPIES_PER_BYTE: usize = 4;
/// See [`COPIES_PER_BYTE`].
const COPIES_BASE: usize = 64 * 1024;

/// Pseudo-elements that put nothing after an element's content.
const LEADING_PSEUDO_ELEMENTS: &[&str] = &[
    "before",
    "first-line",
    "first-letter",
    "marker",
    "selection",
    "placeholder",
    "backdrop",
    "file-selector-button",
];

/// What the last compound of one selector asks of an element.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Subject {
    /// Nothing is known: it may match any element, and any pseudo-element.
    pub(super) any: bool,
    /// The type selector, in lower case.
    pub(super) tag: Option<String>,
    pub(super) classes: Vec<String>,
    pub(super) id: Option<String>,
    /// It selects a pseudo-element, not the element.
    pub(super) pseudo_element: bool,
    /// That pseudo-element is `::after`, or one this reader doesn't know:
    /// it may put a box after the element's content.
    pub(super) after: bool,
}

impl Subject {
    /// The bytes it takes: its own, and the heap its names hold.
    pub(super) fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.tag.as_ref().map_or(0, String::capacity)
            + self.id.as_ref().map_or(0, String::capacity)
            + self.classes.capacity() * std::mem::size_of::<String>()
            + self.classes.iter().map(String::capacity).sum::<usize>()
    }

    fn anything() -> Self {
        Self {
            any: true,
            pseudo_element: true,
            after: true,
            ..Self::default()
        }
    }

    /// Whether the selector could match `element`, or a pseudo-element of it.
    /// Names compare without case: more matches than Chrome finds, in quirks
    /// mode exactly as many.
    pub(super) fn may_match(&self, element: &Element) -> bool {
        if self.any {
            return true;
        }
        if let Some(tag) = &self.tag
            && !element.local().eq_ignore_ascii_case(tag)
        {
            return false;
        }
        if let Some(id) = &self.id
            && !element
                .attr("id")
                .is_some_and(|i| i.eq_ignore_ascii_case(id))
        {
            return false;
        }
        let class = element.attr("class").unwrap_or("");
        self.classes.iter().all(|wanted| {
            class
                .split_ascii_whitespace()
                .any(|c| c.eq_ignore_ascii_case(wanted))
        })
    }

    /// The most [`Subject::may_match`] can cost on `element`, in the printer-safe
    /// pass's steps: one, one for every 16 attributes each lookup of an
    /// attribute goes through, one for every 64 bytes of an id it compares, and
    /// for each class it asks for, one for every 16 bytes of the element's
    /// `class`, which it reads again for each. Worked out before the match,
    /// so the work is counted before it is done.
    pub(super) fn cost(&self, element: &Element) -> u64 {
        if self.any {
            return 1;
        }
        let lookups = u64::from(self.id.is_some()) + u64::from(!self.classes.is_empty());
        let class = if self.classes.is_empty() {
            0
        } else {
            element.attr("class").map_or(0, str::len) as u64
        };
        let id = self.id.as_ref().map_or(0, String::len) as u64;
        let attributes = element.attrs.len() as u64;
        (self.classes.len() as u64)
            .saturating_mul(1 + class / 16)
            .saturating_add(1 + lookups * (attributes / 16) + id / 64)
    }
}

/// Where a rule is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    /// A style sheet: the `<style>` at this node.
    Sheet(usize),
    /// The `style` attribute of the element at this node.
    Attribute(usize),
}

/// A style rule, or a `style` attribute, which acts as one.
#[derive(Debug)]
pub(super) struct Rule {
    pub(super) origin: Origin,
    /// Its selector's place in [`Rules::arena`]. Empty for an attribute.
    pub(super) prelude: Range<usize>,
    /// Directly in a sheet: in no at-rule and no other rule.
    pub(super) plain: bool,
    /// One per selector in its list. For an attribute, none: it is its element's.
    pub(super) subjects: Vec<Subject>,
    pub(super) decls: Vec<Decl>,
    /// It is in a `@keyframes` block: what it declares reaches an element
    /// only through an animation ([`Rules::settle`]).
    pub(super) keyframe: bool,
    /// It is in a `@starting-style` block: what it declares reaches an
    /// element only through a transition ([`Rules::settle`]).
    pub(super) starting: bool,
}

impl Rule {
    /// Whether it could apply to `element` at node `id`.
    pub(super) fn may_match(&self, id: usize, element: &Element) -> bool {
        match self.origin {
            Origin::Attribute(node) => node == id,
            Origin::Sheet(_) => self.subjects.iter().any(|s| s.may_match(element)),
        }
    }

    /// The most [`Rule::may_match`] can cost on `element`: what each of its
    /// subjects can, together. See [`Subject::cost`].
    pub(super) fn cost(&self, element: &Element) -> u64 {
        match self.origin {
            Origin::Attribute(_) => 1,
            Origin::Sheet(_) => self
                .subjects
                .iter()
                .fold(1, |sum, s| sum.saturating_add(s.cost(element))),
        }
    }
}

/// Words that change what the pass may assume, wherever they are in the CSS.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Flags {
    /// `@import`: CSS this reader can't see.
    pub(super) import: bool,
    /// `:has(`: a selector that looks at what follows or is inside.
    pub(super) has: bool,
    /// `revert-layer`: a value that asks what a lower layer said.
    pub(super) revert_layer: bool,
    /// An at-rule that isn't in [`KNOWN_AT_RULES`].
    pub(super) unknown_at_rule: bool,
    /// A pseudo-class in a selector that isn't in [`KNOWN_PSEUDO_CLASSES`].
    pub(super) unknown_pseudo_class: bool,
    /// A property with `animation` in its name is declared somewhere
    /// (`animation`, `animation-name`, `-webkit-animation`, ...).
    pub(super) animation: bool,
    /// A property with `transition` in its name is declared somewhere.
    pub(super) transition: bool,
}

/// Whether a declaration named `name` is one the printer-safe pass reads
/// rule by rule ([`super::safe`]'s `sheet` and the border copies): `display`,
/// `all`, `content`, `white-space` and the border properties. A rule that
/// declares none of them is never looked at again once read: what it says
/// about the page as a whole is in [`Rules::flags`] and
/// [`Rules::unmeasured`], so it isn't kept (Q-PKG-13: a page's rules held
/// about 13 bytes per byte of CSS, all kept).
fn read_later(name: &str) -> bool {
    matches!(name, "display" | "all" | "content" | "white-space")
        || (!name.starts_with("--") && name.contains("border"))
}

/// Every rule of a page that declares a property [`read_later`] names, with
/// only those declarations: the rest are read once, into [`Rules::flags`]
/// and [`Rules::unmeasured`], and dropped.
#[derive(Debug, Default)]
pub(super) struct Rules {
    /// The selectors and declaration values of [`Rules::rules`], each copied
    /// once from the CSS they were read in.
    arena: String,
    pub(super) rules: Vec<Rule>,
    pub(super) flags: Flags,
    /// A declaration whose property isn't custom and isn't on
    /// [`super::safe::NEWLINE_PROPERTIES`], in any rule.
    pub(super) unmeasured: bool,
    /// Keep every rule and declaration, as read: for the reader's own tests.
    #[cfg(test)]
    every: bool,
    /// The CSS nests deeper than a printer may be given, so it wasn't read to
    /// the end: nothing can be said about it.
    pub(super) unread: bool,
    tokens: usize,
    /// Bytes the page may still copy for `&` ([`COPIES_PER_BYTE`]), once
    /// something was read.
    copies: Option<usize>,
}

impl Rules {
    /// Every rule and declaration kept, as read.
    #[cfg(test)]
    pub(super) fn every() -> Self {
        Self {
            every: true,
            ..Self::default()
        }
    }

    /// Reads the text of the `<style>` at `node`.
    pub(super) fn read_sheet(
        &mut self,
        node: usize,
        css: &str,
        gate: &Gate<'_>,
    ) -> Result<(), Error> {
        self.read(Origin::Sheet(node), css, gate)
    }

    /// Reads the `style` attribute of the element at `node`.
    pub(super) fn read_attribute(
        &mut self,
        node: usize,
        css: &str,
        gate: &Gate<'_>,
    ) -> Result<(), Error> {
        self.read(Origin::Attribute(node), css, gate)
    }

    fn read(&mut self, origin: Origin, css: &str, gate: &Gate<'_>) -> Result<(), Error> {
        let mut found = Found {
            #[cfg(test)]
            every: self.every,
            ..Found::default()
        };
        let mut copies = self
            .copies
            .unwrap_or(COPIES_BASE)
            .saturating_add(css.len().saturating_mul(COPIES_PER_BYTE));
        let halted = {
            let mut walk = Walk {
                found: &mut found,
                flags: &mut self.flags,
                unmeasured: &mut self.unmeasured,
                tokens: &mut self.tokens,
                unread: &mut self.unread,
                gate,
                halted: None,
                css,
                copies: &mut copies,
                attribute: matches!(origin, Origin::Attribute(_)),
            };
            let mut input = ParserInput::new(css);
            let mut parser = Parser::new(&mut input);
            let top = match origin {
                Origin::Sheet(_) => Context::default(),
                Origin::Attribute(_) => Context {
                    owner: Some(walk.found.open_attribute()),
                    ..Context::default()
                },
            };
            walk.block(&mut parser, top, 0);
            // What a stop left open, innermost first.
            walk.close(0);
            walk.halted
        };
        self.copies = Some(copies);
        if let Some(e) = halted {
            return Err(e);
        }
        // Closed innermost first; kept in the order they opened, as read.
        let mut kept = found.kept;
        kept.sort_by_key(|(order, _)| *order);
        self.rules.reserve_exact(kept.len());
        for (_, r) in kept {
            let prelude = self.copy(&css[r.prelude]);
            let decls = r
                .decls
                .into_iter()
                .map(|d| Decl {
                    value: self.copy(&css[d.value]),
                    ..d
                })
                .collect();
            self.rules.push(Rule {
                origin,
                prelude,
                plain: r.plain,
                subjects: r.subjects.unwrap_or_default(),
                decls,
                keyframe: r.keyframe,
                starting: r.starting,
            });
        }
        Ok(())
    }

    /// Copies `text` into [`Rules::arena`], and says where it is.
    fn copy(&mut self, text: &str) -> Range<usize> {
        let start = self.arena.len();
        self.arena.push_str(text);
        start..self.arena.len()
    }

    /// The text of `decl`'s value, a declaration of `rule`.
    pub(super) fn value(&self, _rule: &Rule, decl: &Decl) -> &str {
        &self.arena[decl.value.clone()]
    }

    /// The text of `rule`'s selector.
    pub(super) fn selector(&self, rule: &Rule) -> &str {
        &self.arena[rule.prelude.clone()]
    }

    /// Bytes held: the rules, their subjects (the names' heap included) and
    /// declarations, and the arena.
    #[cfg(test)]
    pub(super) fn held(&self) -> usize {
        let rule = |r: &Rule| {
            r.subjects.capacity() * std::mem::size_of::<Subject>()
                + r.subjects
                    .iter()
                    .map(|s| s.bytes() - std::mem::size_of::<Subject>())
                    .sum::<usize>()
                + r.decls.capacity() * std::mem::size_of::<Decl>()
                + r.decls.iter().map(|d| d.name.capacity()).sum::<usize>()
        };
        self.rules.capacity() * std::mem::size_of::<Rule>()
            + self.rules.iter().map(rule).sum::<usize>()
            + self.arena.capacity()
    }

    /// How many tokens were read: what reading cost.
    pub(super) fn tokens(&self) -> usize {
        self.tokens
    }

    /// Once every sheet and `style` attribute was read: with no animation
    /// declared anywhere, no element has an animation name (Chromium 153
    /// gives none of [`super::safe`]'s known elements one of its own,
    /// measured), so the rules of a `@keyframes` block, which reach an
    /// element only through one (CSS Animations 1 §3), match nothing.
    ///
    /// The same with no transition declared anywhere for the rules of a
    /// `@starting-style` block, which give an element the style a transition
    /// starts from and nothing else (CSS Transitions 2 §3.3; Chromium 153,
    /// measured: `@starting-style { style { display: block } }` shows no
    /// `<style>`, and does once `transition: display 100s allow-discrete` is
    /// declared). A `@starting-style` straight in a style rule leaves its
    /// declarations to that rule, as before.
    pub(super) fn settle(&mut self) {
        let (animation, transition) = (self.flags.animation, self.flags.transition);
        for rule in &mut self.rules {
            if (rule.keyframe && !animation) || (rule.starting && !transition) {
                rule.subjects.clear();
            }
        }
    }
}

/// A rule while its text is read.
struct Open {
    /// How many rules of the text opened before it.
    order: usize,
    prelude: Range<usize>,
    plain: bool,
    /// Its subjects, once worked out ([`Walk::subjects_of`]): only for a
    /// rule that is kept or whose nested rules copy them for `&`, so a rule
    /// dropped as it closes costs no allocation for its selector (Q-PKG-13).
    subjects: Option<Vec<Subject>>,
    /// The rule it is nested in, whose subjects a `&` copies.
    parent: Option<usize>,
    /// Its selector isn't read: it may match anything.
    loose: bool,
    /// The [`Subject::bytes`] of its subjects together.
    bytes: usize,
    decls: Vec<Decl>,
    keyframe: bool,
    starting: bool,
}

/// The rules of one text while it is read: those open, innermost last (a
/// rule's index is its place here, and stays so while it is open), and
/// those closed that are kept, each with the order it opened in.
#[derive(Default)]
struct Found {
    rules: Vec<Open>,
    kept: Vec<(usize, Open)>,
    opened: usize,
    #[cfg(test)]
    every: bool,
}

impl Found {
    fn open(
        &mut self,
        prelude: Range<usize>,
        parent: Option<usize>,
        loose: bool,
        plain: bool,
    ) -> usize {
        self.rules.push(Open {
            order: self.opened,
            prelude,
            plain,
            subjects: None,
            parent,
            loose,
            bytes: 0,
            decls: Vec::new(),
            keyframe: false,
            starting: false,
        });
        self.opened += 1;
        self.rules.len() - 1
    }

    /// The rule a `style` attribute is, which has no selector.
    fn open_attribute(&mut self) -> usize {
        let index = self.open(0..0, None, false, false);
        self.rules[index].subjects = Some(Vec::new());
        index
    }

    /// Whether a closed rule is kept: it declares what [`read_later`]
    /// names (only those declarations are pushed).
    fn keeps(&self, rule: &Open) -> bool {
        #[cfg(test)]
        if self.every {
            return true;
        }
        !rule.decls.is_empty()
    }
}

/// A name in ASCII lower case, held in place when it is short: one is read
/// for every declaration and at-rule, and isn't worth an allocation each
/// (Q-PKG-13).
struct Lower {
    short: [u8; 32],
    len: usize,
    long: Option<String>,
}

impl Lower {
    fn new(name: &str) -> Self {
        let mut lower = Self {
            short: [0; 32],
            len: name.len(),
            long: None,
        };
        match lower.short.get_mut(..name.len()) {
            Some(short) => {
                short.copy_from_slice(name.as_bytes());
                short.make_ascii_lowercase();
            }
            None => lower.long = Some(name.to_ascii_lowercase()),
        }
        lower
    }

    fn as_str(&self) -> &str {
        match &self.long {
            Some(long) => long,
            // A whole `str` with its ASCII lowered: still UTF-8, so the
            // fallback is never taken.
            None => std::str::from_utf8(&self.short[..self.len]).unwrap_or(""),
        }
    }
}

/// Where in a sheet a block is.
#[derive(Debug, Default, Clone, Copy)]
struct Context {
    /// The style rule declarations here belong to.
    owner: Option<usize>,
    /// In an at-rule's block.
    in_at: bool,
    /// Rules here aren't matched by their selectors: keyframes, and the blocks
    /// of at-rules this reader doesn't know.
    loose: bool,
    /// In a `@keyframes` block, at any depth.
    keyframes: bool,
    /// In a `@starting-style` block, at any depth.
    starting: bool,
}

/// What a block's content has shown of the item being read: a declaration, or
/// a rule's prelude.
#[derive(Default)]
struct Item {
    /// Where its first token starts.
    start: Option<usize>,
    /// Its first token, if that's a name: an identifier's, in lower case.
    ident: Option<Lower>,
    /// Its first token, if that's an at-keyword, in lower case.
    at: Option<Lower>,
    /// A colon came second, and the value starts here.
    value: Option<usize>,
    count: usize,
}

impl Item {
    fn note(&mut self, start: usize) {
        self.count += 1;
        self.start.get_or_insert(start);
    }
}

struct Walk<'w, 'g> {
    found: &'w mut Found,
    flags: &'w mut Flags,
    unmeasured: &'w mut bool,
    tokens: &'w mut usize,
    unread: &'w mut bool,
    gate: &'w Gate<'g>,
    halted: Option<Error>,
    css: &'w str,
    /// Bytes the page may still copy for `&` ([`COPIES_PER_BYTE`]).
    copies: &'w mut usize,
    /// The text is a `style` attribute's.
    attribute: bool,
}

impl Walk<'_, '_> {
    /// Closes the rule at `index` and every rule still open inside it,
    /// innermost first: each is kept if it declares what [`read_later`]
    /// names, its subjects worked out while the rules around it are still
    /// open.
    fn close(&mut self, index: usize) {
        while self.found.rules.len() > index {
            let last = self.found.rules.len() - 1;
            let kept = self.found.keeps(&self.found.rules[last]);
            if kept {
                self.subjects_of(last);
            }
            let Some(mut rule) = self.found.rules.pop() else {
                return;
            };
            if kept {
                rule.decls.shrink_to_fit();
                self.found.kept.push((rule.order, rule));
            }
        }
    }

    /// Works out the subjects of the open rule at `index`, if they aren't.
    fn subjects_of(&mut self, index: usize) {
        let rule = &self.found.rules[index];
        if rule.subjects.is_some() {
            return;
        }
        // A rule in a `style` attribute: Chromium applies none (measured,
        // Q-PKG-08 probe1), and it is held against its own element only
        // ([`Rule::may_match`]), so its selector isn't read.
        let subjects = if rule.loose || self.attribute {
            vec![Subject::anything()]
        } else {
            let (prelude, parent) = (rule.prelude.clone(), rule.parent);
            self.subjects(prelude, parent)
        };
        let rule = &mut self.found.rules[index];
        rule.bytes = subjects.iter().map(Subject::bytes).sum();
        rule.subjects = Some(subjects);
    }

    /// Counts a token, and says whether reading has to stop.
    fn stop(&mut self) -> bool {
        *self.tokens += 1;
        if self.tokens.is_multiple_of(GATE_TOKENS) && self.halted.is_none() {
            self.halted = self.gate.check().err();
        }
        self.halted.is_some() || *self.unread
    }

    fn word(&mut self, name: &str) {
        self.flags.revert_layer |= name.eq_ignore_ascii_case("revert-layer");
    }

    fn at_keyword(&mut self, name: &str) {
        let name = Lower::new(name);
        let name = name.as_str();
        self.flags.import |= name == "import";
        self.flags.unknown_at_rule |= !KNOWN_AT_RULES.contains(&name);
    }

    /// Looks at the pseudo-classes of the selectors at `prelude`, at any depth.
    fn pseudo_classes(&mut self, prelude: Range<usize>) {
        let css = self.css;
        let mut input = ParserInput::new(&css[prelude]);
        let mut p = Parser::new(&mut input);
        self.pseudo_classes_in(&mut p, 0);
    }

    fn pseudo_classes_in(&mut self, p: &mut Parser<'_, '_>, depth: usize) {
        // Colons just before this token: one for a pseudo-class.
        let mut colons = 0;
        while let Ok(token) = p.next_including_whitespace_and_comments() {
            let token = token.clone();
            if self.stop() {
                return;
            }
            match &token {
                Token::Colon => {
                    colons += 1;
                    continue;
                }
                Token::Ident(name) | Token::Function(name) if colons == 1 => {
                    let name = Lower::new(name);
                    let name = name.as_str();
                    let known = KNOWN_PSEUDO_CLASSES.contains(&name) || old_pseudo_element(name);
                    self.flags.unknown_pseudo_class |= !known;
                }
                _ => {}
            }
            colons = 0;
            if opens(&token) {
                self.nested(p, depth, |w, p| w.pseudo_classes_in(p, depth + 1));
            }
        }
    }

    fn function(&mut self, name: &str) {
        self.flags.has |= name.eq_ignore_ascii_case("has");
    }

    fn nested(
        &mut self,
        p: &mut Parser<'_, '_>,
        depth: usize,
        inner: impl FnOnce(&mut Self, &mut Parser<'_, '_>),
    ) {
        if depth >= MAX_NESTING {
            *self.unread = true;
            return;
        }
        let read: Result<(), cssparser::ParseError<'_, ()>> = p.parse_nested_block(|p| {
            inner(self, p);
            Ok(())
        });
        drop(read);
    }

    /// What's in a bracket or a function: only its words count.
    fn scan(&mut self, p: &mut Parser<'_, '_>, depth: usize) {
        while let Ok(token) = p.next_including_whitespace_and_comments() {
            let token = token.clone();
            if self.stop() {
                return;
            }
            match &token {
                Token::Ident(name) => self.word(name),
                Token::AtKeyword(name) => self.at_keyword(name),
                Token::Function(name) => self.function(name),
                _ => {}
            }
            if opens(&token) {
                self.nested(p, depth, |w, p| w.scan(p, depth + 1));
            }
        }
    }

    /// A block's content, or a sheet's: declarations and rules, told apart as
    /// CSS Syntax does. What ends at a `;` is a declaration if it starts with
    /// a name and a colon. What ends at a `{}` is a rule, unless it is a custom
    /// property's value.
    fn block(&mut self, p: &mut Parser<'_, '_>, context: Context, depth: usize) {
        let mut item = Item::default();
        loop {
            let before = p.position().byte_index();
            let Ok(token) = p.next_including_whitespace_and_comments() else {
                break;
            };
            let token = token.clone();
            if self.stop() {
                return;
            }
            let after = p.position().byte_index();
            match &token {
                Token::WhiteSpace(_) | Token::Comment(_) => continue,
                Token::Semicolon => {
                    self.declaration(&item, before, context);
                    item = Item::default();
                    continue;
                }
                // Every block ends the item, even one that may be a custom
                // property's value: read so, the block's rules and the ones
                // after it are rules too, which is never fewer than Chromium
                // applies (see the module docs).
                Token::CurlyBracketBlock => {
                    let prelude = item.start.unwrap_or(before)..before;
                    let inner = match item.at.as_ref().map(Lower::as_str) {
                        Some(name) => {
                            if name == "scope" {
                                self.pseudo_classes(prelude);
                            }
                            self.at_rule(name, context)
                        }
                        None => {
                            self.pseudo_classes(prelude.clone());
                            self.rule(prelude, context)
                        }
                    };
                    self.nested(p, depth, |w, p| w.block(p, inner, depth + 1));
                    // The rule its block belongs to is read.
                    if let Some(owner) = inner.owner
                        && inner.owner != context.owner
                    {
                        self.close(owner);
                    }
                    item = Item::default();
                    continue;
                }
                Token::Ident(name) => {
                    self.word(name);
                    if item.count == 0 {
                        item.ident = Some(Lower::new(name));
                    }
                }
                Token::AtKeyword(name) => {
                    self.at_keyword(name);
                    if item.count == 0 {
                        item.at = Some(Lower::new(name));
                    }
                }
                Token::Colon if item.count == 1 && item.ident.is_some() => {
                    item.value = Some(after);
                }
                Token::Function(name) => self.function(name),
                _ => {}
            }
            item.note(before);
            if opens(&token) {
                self.nested(p, depth, |w, p| w.scan(p, depth + 1));
            }
        }
        self.declaration(
            &item,
            self.css.len().min(p.position().byte_index()),
            context,
        );
    }

    fn declaration(&mut self, item: &Item, end: usize, context: Context) {
        let (Some(name), Some(start), Some(owner)) = (&item.ident, item.value, context.owner)
        else {
            // With no rule around it, it is an at-rule's descriptor, and no
            // element's property.
            return;
        };
        let name = name.as_str();
        self.flags.animation |= name.contains("animation");
        self.flags.transition |= name.contains("transition");
        *self.unmeasured |= !name.starts_with("--")
            && super::safe::NEWLINE_PROPERTIES
                .binary_search(&name)
                .is_err();
        // Only what is read again is kept ([`read_later`]).
        #[cfg(test)]
        let every = self.found.every;
        #[cfg(not(test))]
        let every = false;
        if !every && !read_later(name) {
            return;
        }
        self.found.rules[owner].decls.push(Decl {
            name: name.to_owned(),
            value: start..end.max(start),
            conditional: context.in_at,
        });
    }

    /// The context inside the block of the at-rule `name`.
    fn at_rule(&mut self, name: &str, context: Context) -> Context {
        let groups = matches!(
            name,
            "media" | "supports" | "layer" | "container" | "starting-style" | "document"
        );
        if name == "scope" {
            // Declarations straight in `@scope` are its roots', whichever
            // elements those are.
            let owner = self.found.open(0..0, None, true, false);
            self.found.rules[owner].keyframe = context.keyframes;
            self.found.rules[owner].starting = context.starting;
            return Context {
                owner: Some(owner),
                in_at: true,
                loose: true,
                keyframes: context.keyframes,
                starting: context.starting,
            };
        }
        Context {
            owner: context.owner,
            in_at: true,
            loose: context.loose || !groups,
            keyframes: context.keyframes || name == "keyframes" || name == "-webkit-keyframes",
            starting: context.starting || name == "starting-style",
        }
    }

    /// Opens the rule whose selector is at `prelude`, and gives the context
    /// inside its block.
    fn rule(&mut self, prelude: Range<usize>, context: Context) -> Context {
        let nested = context.owner.is_some();
        let plain = !nested && !context.in_at;
        // Its subjects are worked out only if it is kept or a nested rule
        // copies them ([`Walk::subjects_of`]).
        let owner = self
            .found
            .open(prelude, context.owner, context.loose, plain);
        self.found.rules[owner].keyframe = context.keyframes;
        self.found.rules[owner].starting = context.starting;
        Context {
            owner: Some(owner),
            ..context
        }
    }

    /// One [`Subject`] per selector in the list at `prelude`, the selector of
    /// a rule in the block of the rule `parent`, if any (CSS Nesting 1).
    ///
    /// A nested selector is relative to its parent's (§2: `b` and `> b` mean
    /// `& b` and `& > b`), so what it matches is still told by its own last
    /// compound. Where that compound holds `&`, it matches only what the
    /// parent's selector matches (§4), so it takes the parent's subjects,
    /// with any pseudo-element of its own; whatever else the compound asks
    /// is left out, which only lets it match more. A `&` in a rule with no
    /// parent stays unknown.
    fn subjects(&mut self, prelude: Range<usize>, parent: Option<usize>) -> Vec<Subject> {
        let text = &self.css[prelude];
        let mut input = ParserInput::new(text);
        let mut p = Parser::new(&mut input);
        let mut all = Vec::new();
        // What copying the parent's subjects for `&` has cost this list.
        let mut copied = 0;
        let mut fell_back = false;
        // The tokens of the compound being read, brackets as one token each.
        let mut compound: Vec<Token<'_>> = Vec::new();
        let mut broken = false;
        let mut gap = false;
        loop {
            let token = p.next_including_whitespace_and_comments().cloned();
            if self.stop() {
                return vec![Subject::anything()];
            }
            match token {
                Err(_) | Ok(Token::Comma) => {
                    let amp = |t: &Token<'_>| matches!(t, Token::Delim('&'));
                    match parent {
                        _ if broken => all.push(Subject::anything()),
                        Some(parent) if compound.iter().any(amp) => {
                            compound.retain(|t| !amp(t));
                            let own = if compound.is_empty() {
                                Subject::default()
                            } else {
                                subject(&compound)
                            };
                            self.subjects_of(parent);
                            let from = &self.found.rules[parent];
                            if own.any
                                || copied + from.bytes > MAX_COPIED
                                || from.bytes > *self.copies
                            {
                                // Past the bound the rule may match anything:
                                // the strict answer, once.
                                if !fell_back {
                                    all.push(Subject::anything());
                                    fell_back = true;
                                }
                            } else {
                                copied += from.bytes;
                                *self.copies -= from.bytes;
                                let copy = from.subjects.iter().flatten();
                                all.extend(copy.map(|s| Subject {
                                    pseudo_element: s.pseudo_element || own.pseudo_element,
                                    after: s.after || own.after,
                                    ..s.clone()
                                }));
                            }
                        }
                        _ => all.push(subject(&compound)),
                    }
                    compound.clear();
                    (broken, gap) = (false, false);
                    if token.is_err() {
                        break;
                    }
                }
                Ok(Token::Comment(_)) => {}
                Ok(Token::WhiteSpace(_)) => gap = !compound.is_empty(),
                Ok(Token::Delim('>' | '+' | '~')) => {
                    compound.clear();
                    gap = false;
                }
                Ok(other) => {
                    if gap {
                        compound.clear();
                    }
                    gap = false;
                    // What's in a bracket only narrows what the compound
                    // matches. A bracket that can't be read leaves it unknown.
                    broken |= matches!(
                        other,
                        Token::BadString(_)
                            | Token::BadUrl(_)
                            | Token::CloseParenthesis
                            | Token::CloseSquareBracket
                            | Token::CloseCurlyBracket
                            | Token::CurlyBracketBlock
                    );
                    compound.push(other);
                }
            }
        }
        all.shrink_to_fit();
        all
    }
}

fn opens(token: &Token<'_>) -> bool {
    matches!(
        token,
        Token::Function(_)
            | Token::ParenthesisBlock
            | Token::SquareBracketBlock
            | Token::CurlyBracketBlock
    )
}

/// The four pseudo-elements CSS 2 wrote with one colon.
fn old_pseudo_element(name: &str) -> bool {
    ["before", "after", "first-line", "first-letter"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

/// What a compound selector's tokens ask of an element.
fn subject(compound: &[Token<'_>]) -> Subject {
    let mut s = Subject::default();
    let mut tokens = compound.iter().peekable();
    match tokens.peek() {
        None => return Subject::anything(),
        Some(Token::Ident(tag)) => {
            s.tag = Some(tag.to_ascii_lowercase());
            tokens.next();
        }
        Some(Token::Delim('*')) => {
            tokens.next();
        }
        _ => {}
    }
    while let Some(token) = tokens.next() {
        match token {
            Token::IDHash(id) => s.id = Some(id.to_string()),
            Token::Delim('.') => match tokens.next() {
                Some(Token::Ident(class)) => s.classes.push(class.to_string()),
                _ => return Subject::anything(),
            },
            Token::SquareBracketBlock => {}
            Token::Colon => match tokens.next() {
                Some(Token::Colon) => {
                    let leading = match tokens.next() {
                        Some(Token::Ident(name) | Token::Function(name)) => LEADING_PSEUDO_ELEMENTS
                            .iter()
                            .any(|known| name.eq_ignore_ascii_case(known)),
                        _ => return Subject::anything(),
                    };
                    s.pseudo_element = true;
                    s.after |= !leading;
                }
                Some(Token::Ident(name)) if old_pseudo_element(name) => {
                    s.pseudo_element = true;
                    s.after |= name.eq_ignore_ascii_case("after");
                }
                // `:root` is the `html` element here, and no other.
                Some(Token::Ident(name)) if name.eq_ignore_ascii_case("root") => {
                    if s.tag.as_deref().is_some_and(|t| t != "html") {
                        return Subject::anything();
                    }
                    s.tag = Some("html".to_owned());
                }
                Some(Token::Ident(_) | Token::Function(_)) => {}
                _ => return Subject::anything(),
            },
            // A namespace prefix, a nesting selector, or nothing a selector has.
            _ => return Subject::anything(),
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use super::*;

    fn read(css: &str) -> Rules {
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(60));
        let mut rules = Rules::every();
        rules
            .read_sheet(1, css, &gate)
            .unwrap_or_else(|e| panic!("{e}"));
        rules
    }

    fn names(rules: &Rules) -> Vec<(String, Vec<String>)> {
        rules
            .rules
            .iter()
            .map(|r| {
                (
                    rules.selector(r).trim().to_owned(),
                    r.decls.iter().map(|d| d.name.clone()).collect(),
                )
            })
            .collect()
    }

    fn pair(selector: &str, decls: &[&str]) -> (String, Vec<String>) {
        (
            selector.to_owned(),
            decls.iter().map(|d| (*d).to_owned()).collect(),
        )
    }

    #[test]
    fn rules_and_declarations_are_told_apart_as_css_syntax_does() {
        let rules = read(
            "@charset \"x\"; a:hover, .b > c { COLOR: red; --x: {a:b}; width : 1px }\n\
             @media print { d { e: f; g:hover { h: i } j: k } }\n\
             l { m: n;; o:p }",
        );
        assert_eq!(
            names(&rules),
            [
                pair("a:hover, .b > c", &["color", "width"]),
                // A custom property's `{}` read as a rule too: never fewer
                // rules than Chromium applies.
                pair("--x:", &["a"]),
                pair("d", &["e", "j"]),
                pair("g:hover", &["h"]),
                pair("l", &["m", "o"]),
            ]
        );
        let first = &rules.rules[0];
        assert_eq!(rules.value(first, &first.decls[0]).trim(), "red");
        assert_eq!(rules.value(first, &first.decls[1]).trim(), "1px");
        assert!(first.plain && !rules.rules[1].plain && !rules.rules[2].plain);
        assert!(!rules.rules[3].plain && rules.rules[4].plain);
    }

    #[test]
    fn a_descriptor_is_no_elements_property() {
        let rules = read(
            "@font-face { font-family: x; display: block }\n\
             @page { margin: 1in; @top-left { content: 'x' } }\n\
             display: block; p { color: red }",
        );
        assert_eq!(names(&rules), [pair("p", &["color"])]);
    }

    #[test]
    fn what_an_at_rule_holds_in_a_style_rule_is_that_rules() {
        let rules = read("p { @media print { display: none } @supports (x:y) { all: unset } }");
        assert_eq!(names(&rules), [pair("p", &["display", "all"])]);
    }

    fn subjects(css: &str) -> Vec<Subject> {
        let rules = read(css);
        rules
            .rules
            .iter()
            .flat_map(|r| r.subjects.clone())
            .collect()
    }

    fn known(tag: Option<&str>, classes: &[&str], id: Option<&str>) -> Subject {
        Subject {
            tag: tag.map(str::to_owned),
            classes: classes.iter().map(|c| (*c).to_owned()).collect(),
            id: id.map(str::to_owned),
            ..Subject::default()
        }
    }

    #[test]
    fn a_selectors_last_compound_says_what_it_can_match() {
        assert_eq!(
            subjects("div p.a.b#c:hover[x=\"y z\"]:not(.d, e) , ul>LI , *.x , a + b~ c {}"),
            [
                known(Some("p"), &["a", "b"], Some("c")),
                known(Some("li"), &[], None),
                known(None, &["x"], None),
                known(Some("c"), &[], None),
            ]
        );
        assert_eq!(subjects(":root{}"), [known(Some("html"), &[], None)]);
        assert_eq!(subjects(".a\\:b{}"), [known(None, &["a:b"], None)]);
        let after = Subject {
            pseudo_element: true,
            after: true,
            ..known(Some("pre"), &[], None)
        };
        assert_eq!(subjects("pre::after{} pre:AFTER{}"), [after.clone(), after]);
        let before = Subject {
            pseudo_element: true,
            ..known(None, &["q"], None)
        };
        assert_eq!(subjects(".q::before{}"), [before]);
        // One this reader doesn't know may put a box after the content too.
        let unknown = Subject {
            pseudo_element: true,
            after: true,
            ..known(None, &["q"], None)
        };
        assert_eq!(
            subjects(".q::scroll-marker{} .q::-webkit-x{}"),
            [unknown.clone(), unknown]
        );
    }

    #[test]
    fn what_isnt_understood_matches_everything() {
        for css in [
            "svg|a {}",
            "*|a {}",
            ".a& {}",
            "&.a {}",
            "a b% {}",
            "{}",
            "a, {}",
            "@keyframes k { from {} }",
            "@unknown { a {} }",
            "@scope (.x) { color: red }",
            "a:: {}",
            "a b) {}",
        ] {
            let all = subjects(css);
            assert!(all.iter().any(|s| s.any), "{css}: {all:?}");
        }
        assert!(subjects("@media print { a {} }").iter().all(|s| !s.any));
    }

    #[test]
    fn a_nested_selector_is_matched_by_its_last_compound() {
        // CSS Nesting 1 §2: `b` and `> b` in `p` are `p b` and `p > b`.
        assert_eq!(
            subjects("p { .x {} > b {} + i.y {} @media print { u {} } }"),
            [
                known(Some("p"), &[], None),
                known(None, &["x"], None),
                known(Some("b"), &[], None),
                known(Some("i"), &["y"], None),
                known(Some("u"), &[], None),
            ]
        );
        // §4: a compound with `&` matches what the parent's selector does.
        let p = known(Some("p"), &[], None);
        let q = known(None, &["q"], None);
        assert_eq!(
            subjects("p, .q { &:hover {} b & {} &.z {} }"),
            [
                p.clone(),
                q.clone(),
                p.clone(),
                q.clone(),
                p.clone(),
                q.clone(),
                p.clone(),
                q.clone()
            ]
        );
        let after = Subject {
            pseudo_element: true,
            after: true,
            ..p.clone()
        };
        assert_eq!(subjects("p { &::after {} }"), [p.clone(), after.clone()]);
        assert_eq!(
            subjects("p { a { & + & {} } }"),
            [
                p.clone(),
                known(Some("a"), &[], None),
                known(Some("a"), &[], None)
            ]
        );
        // What the reader can't tell stays unknown.
        for css in ["p { svg|a {} }", "p { &|a {} }", "@scope (a) { b {} }"] {
            assert!(subjects(css).iter().any(|s| s.any), "{css}");
        }
        // Declarations after a nested rule are the parent's again.
        let rules = read("p { b { color: red } display: block }");
        assert_eq!(
            names(&rules),
            [pair("p", &["display"]), pair("b", &["color"])]
        );
    }

    /// What `rules` holds, in bytes: each rule with its subjects (their
    /// names' heap included) and declarations, and the texts.
    fn held(rules: &Rules) -> usize {
        rules.held()
    }

    /// Most bytes the reader may hold per byte of CSS in the hostile shapes,
    /// and with [`COPIES_BASE`] and this more.
    const HELD_PER_BYTE: usize = 80;
    const HELD_BASE: usize = 256 * 1024;

    /// The #209 reviews' hostile shapes: `&` lists nested deep, one wide
    /// list, and many sibling `&{}` under a parent with many selectors. What
    /// the reader holds stays within a small multiple of the CSS, in bytes,
    /// with no wall time involved.
    #[test]
    fn copies_for_ampersands_are_bounded() {
        let amps = |n: usize| vec!["&"; n].join(",");
        let mut shapes = Vec::new();
        for depth in [6, 7, 12] {
            shapes.push(format!(
                "a,b,c,d,e,f,g,h,i,j{{{}color:red{}}}",
                format!("{}{{", amps(10)).repeat(depth),
                "}".repeat(depth)
            ));
        }
        shapes.push(format!(
            "{}{{{}{{color:red}}}}",
            vec!["a"; 3_000].join(","),
            amps(3_000)
        ));
        for siblings in [10_000, 40_000, 160_000] {
            shapes.push(format!(
                "{}{{{}}}",
                vec!["a"; 85].join(","),
                "&{}".repeat(siblings)
            ));
            shapes.push(format!(
                "{}{{{}}}",
                vec!["*"; 256].join(","),
                "&{}".repeat(siblings)
            ));
            shapes.push(format!(
                "{}{{{}}}",
                vec![".abcdefgh"; 40].join(","),
                "&::after{}".repeat(siblings / 3)
            ));
        }
        // The six shapes of #213's review (Q-PKG-11), each near 480 KB.
        // chain: `&,b` 30 deep.
        shapes.push(format!(
            "a{{{}color:red{}}}",
            "&,b{".repeat(30),
            "}".repeat(31)
        ));
        // is-amp: `:is(&,…)` with 20,000 items.
        shapes.push(format!(
            "{}{{:is({}){{color:red}}}}",
            vec!["a"; 85].join(","),
            amps(20_000)
        ));
        let parents = |p: &str, n: usize| vec![p; n].join(",");
        // mixed: `&{}` under `@media{@layer{}}`.
        shapes.push(format!(
            "{}{{@media all{{@layer l{{{}}}}}}}",
            parents("a", 85),
            "&{}".repeat(160_000)
        ));
        // scope: `&{}` in `@scope`.
        shapes.push(format!(
            "{}{{@scope (b){{{}}}}}",
            parents("a", 85),
            "&{}".repeat(160_000)
        ));
        // attrsel: `a[x=y]` parents.
        shapes.push(format!(
            "{}{{{}}}",
            parents("a[x=y]", 85),
            "&{}".repeat(160_000)
        ));
        // longcls: long compound class parents.
        let long = format!(".{}", vec!["c0123456789"; 30].join("."));
        shapes.push(format!(
            "{}{{{}}}",
            parents(&long, 40),
            "&{}".repeat(160_000)
        ));
        // One page of many small sheets, or of many `style` attributes, gets
        // the allowance once (the #209 review: 1,500 to 15,000 of them).
        let small = format!("{}{{{}}}", vec!["*"; 128].join(","), "&{}".repeat(7));
        for (sheets, attributes) in [(1_500, 0), (0, 1_500), (3_000, 0), (750, 750)] {
            let stop = AtomicBool::new(false);
            let gate = Gate::new(&stop, Duration::from_secs(600));
            let mut rules = Rules::every();
            for node in 0..sheets {
                rules
                    .read_sheet(node, &small, &gate)
                    .unwrap_or_else(|e| panic!("{e}"));
            }
            for node in 0..attributes {
                rules
                    .read_attribute(node, &small, &gate)
                    .unwrap_or_else(|e| panic!("{e}"));
            }
            let total = small.len() * (sheets + attributes);
            let bound = HELD_BASE + COPIES_BASE + total * HELD_PER_BYTE;
            let held = held(&rules);
            assert!(held <= bound, "{sheets}+{attributes}: {held} > {bound}");
        }
        for css in &shapes {
            let rules = read(css);
            let bound = HELD_BASE + COPIES_BASE + css.len() * HELD_PER_BYTE;
            let held = held(&rules);
            assert!(held <= bound, "{}: {held} > {bound}", &css[..40]);
        }
        // The deep ones, past the bound: the strict answer.
        for (depth, css) in [6, 7, 12].iter().zip(&shapes) {
            let rules = read(css);
            assert!(rules.rules[*depth].subjects.iter().any(|s| s.any));
        }
        let wide = read(&shapes[3]);
        assert_eq!(wide.rules[1].subjects, [Subject::anything()]);
        // Siblings: the first copy exact, the last past the sheet's budget.
        let siblings = read(&shapes[4]);
        assert_eq!(siblings.rules[1].subjects.len(), 85);
        let last = siblings.rules.last().map(|r| r.subjects.clone());
        assert_eq!(last, Some(vec![Subject::anything()]));
    }

    #[test]
    fn a_copy_past_the_bound_is_the_strict_answer() {
        // Within the bound, the parent's subjects exactly.
        let small = read(".a, #b { &, & > i, x& {} }");
        assert_eq!(
            small.rules[1].subjects,
            [
                known(None, &["a"], None),
                known(None, &[], Some("b")),
                known(Some("i"), &[], None),
                known(None, &["a"], None),
                known(None, &[], Some("b")),
            ]
        );
        // A parent heavier than the bound: anything, and nothing narrower
        // in its place.
        let heavy = format!(".{} {{ & {{}} p, & {{}} }}", "x".repeat(MAX_COPIED));
        assert!(read(&heavy).rules[0].subjects[0].bytes() > MAX_COPIED);
        let rules = read(&heavy);
        assert_eq!(rules.rules[1].subjects, [Subject::anything()]);
        assert!(rules.rules[2].subjects.contains(&Subject::anything()));
        assert!(
            rules.rules[2]
                .subjects
                .contains(&known(Some("p"), &[], None))
        );
    }

    /// The #209 review, P1, and its siblings: Chromium 153 applies the
    /// rule `.p{color:…}` (or `&{color:…}` in a style rule) after each of
    /// these, as measured (Q-PKG-08, probe5: 28 prefixes in eight contexts,
    /// these the cases where it applies). The reader must see that rule.
    #[test]
    fn every_rule_chromium_applies_after_a_stray_prefix_is_read() {
        for css in [
            "--x: {} .p{color:rgb(1,2,3)}",
            "@media all{--x: {} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){--x: {} .p{color:rgb(1,2,3)}}",
            "@layer l{--x: {} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{--x: {} .p{color:rgb(1,2,3)}}}",
            "--x:foo{} .p{color:rgb(1,2,3)}",
            "@media all{--x:foo{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){--x:foo{} .p{color:rgb(1,2,3)}}",
            "@layer l{--x:foo{} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{--x:foo{} .p{color:rgb(1,2,3)}}}",
            "--x : {} .p{color:rgb(1,2,3)}",
            "@media all{--x : {} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){--x : {} .p{color:rgb(1,2,3)}}",
            "@layer l{--x : {} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{--x : {} .p{color:rgb(1,2,3)}}}",
            "@scope (body){--x: {}; .p{color:rgb(1,2,3)}}",
            ".p{--x: {}; &{color:rgb(1,2,3)}}",
            ".p{@media all{--x: {}; &{color:rgb(1,2,3)}}}",
            "@scope (body){--x: 1; .p{color:rgb(1,2,3)}}",
            ".p{--x: 1; &{color:rgb(1,2,3)}}",
            ".p{@media all{--x: 1; &{color:rgb(1,2,3)}}}",
            "@scope (body){color: red; .p{color:rgb(1,2,3)}}",
            ".p{color: red; &{color:rgb(1,2,3)}}",
            ".p{@media all{color: red; &{color:rgb(1,2,3)}}}",
            "color: red{} .p{color:rgb(1,2,3)}",
            "@media all{color: red{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){color: red{} .p{color:rgb(1,2,3)}}",
            "@layer l{color: red{} .p{color:rgb(1,2,3)}}",
            "@scope (body){color: red{} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{color: red{} .p{color:rgb(1,2,3)}}}",
            ".p{color: red{} &{color:rgb(1,2,3)}}",
            ".p{@media all{color: red{} &{color:rgb(1,2,3)}}}",
            "a:hover{} .p{color:rgb(1,2,3)}",
            "@media all{a:hover{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){a:hover{} .p{color:rgb(1,2,3)}}",
            "@layer l{a:hover{} .p{color:rgb(1,2,3)}}",
            "@scope (body){a:hover{} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{a:hover{} .p{color:rgb(1,2,3)}}}",
            ".p{a:hover{} &{color:rgb(1,2,3)}}",
            ".p{@media all{a:hover{} &{color:rgb(1,2,3)}}}",
            "--x:{} y{} .p{color:rgb(1,2,3)}",
            "@media all{--x:{} y{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){--x:{} y{} .p{color:rgb(1,2,3)}}",
            "@layer l{--x:{} y{} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{--x:{} y{} .p{color:rgb(1,2,3)}}}",
            "x:y;z{} .p{color:rgb(1,2,3)}",
            "@media all{x:y;z{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){x:y;z{} .p{color:rgb(1,2,3)}}",
            "@layer l{x:y;z{} .p{color:rgb(1,2,3)}}",
            "@scope (body){x:y;z{} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{x:y;z{} .p{color:rgb(1,2,3)}}}",
            ".p{x:y;z{} &{color:rgb(1,2,3)}}",
            ".p{@media all{x:y;z{} &{color:rgb(1,2,3)}}}",
            "@scope (body){; .p{color:rgb(1,2,3)}}",
            ".p{; &{color:rgb(1,2,3)}}",
            ".p{@media all{; &{color:rgb(1,2,3)}}}",
            "@scope (body){color:red !important; .p{color:rgb(1,2,3)}}",
            "!important{} .p{color:rgb(1,2,3)}",
            "@media all{!important{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){!important{} .p{color:rgb(1,2,3)}}",
            "@layer l{!important{} .p{color:rgb(1,2,3)}}",
            "@scope (body){!important{} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{!important{} .p{color:rgb(1,2,3)}}}",
            ".p{!important{} &{color:rgb(1,2,3)}}",
            ".p{@media all{!important{} &{color:rgb(1,2,3)}}}",
            "@media all{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){} .p{color:rgb(1,2,3)}}",
            "@layer l{} .p{color:rgb(1,2,3)}}",
            "@scope (body){} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{} .p{color:rgb(1,2,3)}}}",
            ".p{} &{color:rgb(1,2,3)}}",
            ".p{@media all{} &{color:rgb(1,2,3)}}}",
            "(a){} .p{color:rgb(1,2,3)}",
            "@media all{(a){} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){(a){} .p{color:rgb(1,2,3)}}",
            "@layer l{(a){} .p{color:rgb(1,2,3)}}",
            "@scope (body){(a){} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{(a){} .p{color:rgb(1,2,3)}}}",
            ".p{(a){} &{color:rgb(1,2,3)}}",
            ".p{@media all{(a){} &{color:rgb(1,2,3)}}}",
            "@x; .p{color:rgb(1,2,3)}",
            "@media all{@x; .p{color:rgb(1,2,3)}}",
            "@supports (color:red){@x; .p{color:rgb(1,2,3)}}",
            "@layer l{@x; .p{color:rgb(1,2,3)}}",
            "@scope (body){@x; .p{color:rgb(1,2,3)}}",
            "@media all{@media all{@x; .p{color:rgb(1,2,3)}}}",
            ".p{@x; &{color:rgb(1,2,3)}}",
            ".p{@media all{@x; &{color:rgb(1,2,3)}}}",
            "@x{} .p{color:rgb(1,2,3)}",
            "@media all{@x{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){@x{} .p{color:rgb(1,2,3)}}",
            "@layer l{@x{} .p{color:rgb(1,2,3)}}",
            "@scope (body){@x{} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{@x{} .p{color:rgb(1,2,3)}}}",
            ".p{@x{} &{color:rgb(1,2,3)}}",
            ".p{@media all{@x{} &{color:rgb(1,2,3)}}}",
            "<!-- .p{color:rgb(1,2,3)}",
            "--x:{a:b} .p{color:rgb(1,2,3)}",
            "@media all{--x:{a:b} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){--x:{a:b} .p{color:rgb(1,2,3)}}",
            "@layer l{--x:{a:b} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{--x:{a:b} .p{color:rgb(1,2,3)}}}",
            "--x:{} --y:{} .p{color:rgb(1,2,3)}",
            "@media all{--x:{} --y:{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){--x:{} --y:{} .p{color:rgb(1,2,3)}}",
            "@layer l{--x:{} --y:{} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{--x:{} --y:{} .p{color:rgb(1,2,3)}}}",
            "x:{} .p{color:rgb(1,2,3)}",
            "@media all{x:{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){x:{} .p{color:rgb(1,2,3)}}",
            "@layer l{x:{} .p{color:rgb(1,2,3)}}",
            "@scope (body){x:{} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{x:{} .p{color:rgb(1,2,3)}}}",
            ".p{x:{} &{color:rgb(1,2,3)}}",
            ".p{@media all{x:{} &{color:rgb(1,2,3)}}}",
            "url(x){} .p{color:rgb(1,2,3)}",
            "@media all{url(x){} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){url(x){} .p{color:rgb(1,2,3)}}",
            "@layer l{url(x){} .p{color:rgb(1,2,3)}}",
            "@scope (body){url(x){} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{url(x){} .p{color:rgb(1,2,3)}}}",
            ".p{url(x){} &{color:rgb(1,2,3)}}",
            ".p{@media all{url(x){} &{color:rgb(1,2,3)}}}",
            "'a'{} .p{color:rgb(1,2,3)}",
            "@media all{'a'{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){'a'{} .p{color:rgb(1,2,3)}}",
            "@layer l{'a'{} .p{color:rgb(1,2,3)}}",
            "@scope (body){'a'{} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{'a'{} .p{color:rgb(1,2,3)}}}",
            ".p{'a'{} &{color:rgb(1,2,3)}}",
            ".p{@media all{'a'{} &{color:rgb(1,2,3)}}}",
            "1{} .p{color:rgb(1,2,3)}",
            "@media all{1{} .p{color:rgb(1,2,3)}}",
            "@supports (color:red){1{} .p{color:rgb(1,2,3)}}",
            "@layer l{1{} .p{color:rgb(1,2,3)}}",
            "@scope (body){1{} .p{color:rgb(1,2,3)}}",
            "@media all{@media all{1{} .p{color:rgb(1,2,3)}}}",
            ".p{1{} &{color:rgb(1,2,3)}}",
            ".p{@media all{1{} &{color:rgb(1,2,3)}}}",
        ] {
            let rules = read(css);
            let seen = rules.rules.iter().any(|r| {
                r.decls.iter().any(|d| d.name == "color")
                    && r.subjects
                        .iter()
                        .any(|s| s.any || (s.tag.is_none() && s.classes == ["p"]))
            });
            assert!(seen, "{css}: {:?}", names(&rules));
        }
        // In a style rule Chromium holds the `{}` and what follows to the
        // `;` as a custom property's value; the reader reads the rules in it
        // as well, a superset.
        let both = read(".p { --x: {} b { display: block } }");
        assert_eq!(
            names(&both),
            [pair(".p", &[]), pair("--x:", &[]), pair("b", &["display"])]
        );
    }

    /// Where a stray closing bracket ends what, as `resources/imports.rs`
    /// reads it (Chromium 153, Q-PKG-07): at the top level a `}`, `)` or `]`
    /// is part of a rule's prelude and the next rule applies; in a block a
    /// `}` ends the block, a `)` or `]` doesn't; in a `(…)` or `[…]` a `}` is
    /// the bracket's. The reader reads every rule Chromium applies after one.
    #[test]
    fn rules_after_a_stray_closing_bracket_are_read() {
        for css in [
            "} .a{color:red} .p{color:rgb(1,2,3)}",
            ") .a{color:red} .p{color:rgb(1,2,3)}",
            "] .a{color:red} .p{color:rgb(1,2,3)}",
            "@media print } .a{color:red} .p{color:rgb(1,2,3)}",
            "@media all{.a{} } .p{color:rgb(1,2,3)}",
            "@media all{) .a{} .p{color:rgb(1,2,3)}}",
            "@media all{] .a{} .p{color:rgb(1,2,3)}}",
            ".z{x:( } )} .p{color:rgb(1,2,3)}",
            ".z[ } ] .a{} .p{color:rgb(1,2,3)}",
            "@media all{.z{x:f( } )} .p{color:rgb(1,2,3)}}",
        ] {
            let rules = read(css);
            let seen = rules.rules.iter().any(|r| {
                r.decls.iter().any(|d| d.name == "color")
                    && r.subjects
                        .iter()
                        .any(|s| s.any || (s.tag.is_none() && s.classes == ["p"]))
            });
            assert!(seen, "{css}: {:?}", names(&rules));
        }
    }

    /// Never fewer rules than Chromium applies (module docs): for each of
    /// 38 prefixes in each of 259 paths of up to three wrappers (`@media`,
    /// `@supports`, `@layer`, `@scope`, `@container`, a style rule, mixed),
    /// wherever Chromium 153 applied the rule after the prefix, the reader
    /// reads that rule (`tests/data/css-contexts/probe7.tsv`).
    #[test]
    fn the_rules_read_are_a_superset_of_those_chromium_applies() {
        let data = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/css-contexts/probe7.tsv"
        ));
        let (mut rule, mut wrappers, mut prefixes) = ("", Vec::new(), Vec::new());
        let mut checked = 0;
        for line in data.lines().filter(|l| !l.starts_with('#')) {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[..] {
                ["rule", r] => rule = r,
                ["wrapper", name, format] => wrappers.push((name, format)),
                ["prefix", _, css] => prefixes.push(css),
                ["path", path, _, bits] => {
                    assert_eq!(bits.len(), prefixes.len(), "{path}");
                    let names: Vec<&str> = if path == "top" {
                        Vec::new()
                    } else {
                        path.split('/').collect()
                    };
                    for (prefix, bit) in prefixes.iter().zip(bits.chars()) {
                        if bit != '1' {
                            continue;
                        }
                        let mut css = format!("{prefix} {rule}");
                        for name in names.iter().rev() {
                            let format = wrappers
                                .iter()
                                .find(|(n, _)| n == name)
                                .map(|(_, f)| *f)
                                .unwrap_or_else(|| panic!("{name}"));
                            css = format.replacen("%s", &css, 1);
                        }
                        let rules = read(&css);
                        let seen = rules.rules.iter().any(|r| {
                            r.decls.iter().any(|d| d.name == "color")
                                && r.subjects
                                    .iter()
                                    .any(|s| s.any || (s.tag.is_none() && s.classes == ["p"]))
                        });
                        assert!(seen, "{css}: {:?}", names_of(&rules));
                        checked += 1;
                    }
                }
                _ => panic!("{line}"),
            }
        }
        assert_eq!(checked, 5_534);
    }

    fn names_of(rules: &Rules) -> Vec<(String, Vec<String>)> {
        names(rules)
    }

    #[test]
    fn keyframes_match_nothing_without_an_animation() {
        let settled = |css: &str| {
            let mut rules = read(css);
            rules.settle();
            rules
        };
        let quiet = settled("@keyframes k { from { display: block } } p { color: red }");
        assert!(quiet.rules[0].keyframe && quiet.rules[0].subjects.is_empty());
        assert_eq!(quiet.rules[1].subjects, [known(Some("p"), &[], None)]);
        let nested =
            settled("@media print { @keyframes k { @media all { .x { display: block } } } }");
        assert!(nested.rules.iter().all(|r| r.subjects.is_empty()));
        for animated in [
            "@keyframes k { from { display: block } } p { animation: k 1s }",
            "@keyframes k { from { display: block } } p { ANIMATION-NAME: k }",
            "@-webkit-keyframes k { from { display: block } } p { -webkit-animation: k 1s }",
        ] {
            let rules = settled(animated);
            assert!(rules.rules[0].subjects.iter().any(|s| s.any), "{animated}");
        }
        let mut attribute = Rules::default();
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(60));
        attribute
            .read_sheet(1, "@keyframes k { to { display: block } }", &gate)
            .unwrap_or_else(|e| panic!("{e}"));
        attribute
            .read_attribute(2, "animation: k 1s", &gate)
            .unwrap_or_else(|e| panic!("{e}"));
        attribute.settle();
        assert!(attribute.rules[0].subjects.iter().any(|s| s.any));
    }

    #[test]
    fn a_starting_style_matches_nothing_without_a_transition() {
        let settled = |css: &str| {
            let mut rules = read(css);
            rules.settle();
            rules
        };
        let quiet = settled("@starting-style { p { display: block } @media print { b {} } } i {}");
        assert!(quiet.rules[0].starting && quiet.rules[0].subjects.is_empty());
        assert!(quiet.rules[1].subjects.is_empty());
        assert_eq!(quiet.rules[2].subjects, [known(Some("i"), &[], None)]);
        // Straight in a style rule, its declarations are that rule's.
        let nested = settled("p { @starting-style { display: block } }");
        assert_eq!(names(&nested), [pair("p", &["display"])]);
        assert_eq!(nested.rules[0].subjects, [known(Some("p"), &[], None)]);
        for moving in [
            "@starting-style { p { display: block } } q { transition: all 1s }",
            "@starting-style { p { display: block } } q { Transition-Behavior: allow-discrete }",
        ] {
            let rules = settled(moving);
            assert_eq!(
                rules.rules[0].subjects,
                [known(Some("p"), &[], None)],
                "{moving}"
            );
        }
    }

    #[test]
    fn words_are_found_wherever_they_are() {
        let flags = |css: &str| read(css).flags;
        assert!(flags("@import 'x';").import);
        assert!(flags("@media print { @IMPORT url(x); }").import);
        assert!(flags("a:is(b, :has(c)) {}").has);
        assert!(flags("a { color: red; width: REVERT-LAYER }").revert_layer);
        assert!(flags("a { --x: { y: revert-layer } }").revert_layer);
        let none = flags("a:not(.has) { content: \":has( revert-layer @import\" } /* :has( */");
        assert!(!none.import && !none.has && !none.revert_layer);
        assert!(!none.unknown_at_rule && !none.unknown_pseudo_class);
    }

    #[test]
    fn what_the_reader_doesnt_know_is_flagged() {
        let flags = |css: &str| read(css).flags;
        for css in [
            "@apply --mixin;",
            "a { @apply --mixin; }",
            "@mixin --m() { color: red }",
            "@media print { @whatever { a {} } }",
            "@position-trying --x { top: 0 }",
        ] {
            assert!(flags(css).unknown_at_rule, "{css}");
        }
        for css in [
            "@charset 'x'; @namespace s url(x); @layer a, b; @media print { a {} }",
            "@page :first { margin: 0; @top-center { content: 'x' } }",
            "@font-face { font-family: x } @keyframes k { from {} } @-webkit-keyframes k { to {} }",
            "@supports (display: grid) { a {} } @container (min-width: 1px) { a {} }",
            "@property --x { syntax: '*'; inherits: false } @scope (.a) to (.b) { c {} }",
            "@function --f(--x) { result: var(--x); @media print { result: 1 } }",
            "@position-try --x { top: anchor(bottom); width: 10px }",
            "@view-transition { navigation: auto }",
        ] {
            assert!(!flags(css).unknown_at_rule, "{css}");
        }
        for css in [
            "a:has-slotted {}",
            "a:host(.b) c {}",
            "a:is(b, :nth-child(2 of :state(x))) {}",
            "a:not(:unknown) {}",
            "@scope (a:popover-open) { b {} }",
            "a { &:future-thing {} }",
            "@media print { a:target-within {} }",
        ] {
            assert!(flags(css).unknown_pseudo_class, "{css}");
        }
        for css in [
            "a:hover, b:not(.c):nth-child(2n + 1)::after, d:is(e, f:FIRST-CHILD) {}",
            "a::-webkit-scrollbar, b::unknown-element, c:before, d::part(x) {}",
            "a { color: red; background: url(x:y) } @media (orientation: portrait) { a {} }",
            "a:-webkit-any-link, input:-moz-placeholder, :root, :lang(ja), :where(:focus-within) {}",
            "a { b: c:d; } [x|y=\"a:b\"] {}",
        ] {
            assert!(!flags(css).unknown_pseudo_class, "{css}");
        }
    }

    #[test]
    fn a_declaration_knows_whether_it_is_conditional() {
        let rules = read("a { b: c; @media print { d: e } f: g } @media print { h { i: j } }");
        let all: Vec<_> = rules
            .rules
            .iter()
            .flat_map(|r| r.decls.iter().map(|d| (d.name.as_str(), d.conditional)))
            .collect();
        assert_eq!(all, [("b", false), ("d", true), ("f", false), ("i", true)]);
    }

    #[test]
    fn css_nested_too_deeply_is_left_unread() {
        let deep = format!("a {{ b: {}x{} }}", "(".repeat(40), ")".repeat(40));
        assert!(read(&deep).unread);
        assert!(!read("a { b: ((x)) }").unread);
    }

    /// The rules kept are exactly those [`read_later`] picks from every rule
    /// read, with the same selectors, subjects and declarations, in the same
    /// order: over the mainstream sheets of `tests/data/libs`, the
    /// print-media pages and a few shapes of nesting, `@scope` and
    /// attributes.
    #[test]
    fn the_rules_kept_are_every_rule_read_later() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data");
        let mut sheets: Vec<String> = Vec::new();
        let mut stack = vec![std::path::PathBuf::from(dir)];
        while let Some(path) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&path) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "css" || e == "html")
                    && let Ok(text) = std::fs::read_to_string(&path)
                {
                    sheets.push(text);
                }
            }
        }
        assert!(sheets.len() > 20, "{}", sheets.len());
        sheets.extend(
            [
                "a { color: red; & b { display: block; border: 0 } c { margin: 0 } }",
                "@scope (a) { display: block; b { content: 'x' } } p::after { content: '' }",
                "@media print { pre { white-space: pre; padding: 0 } } i { --border: x }",
                "@keyframes k { to { display: block } } q { all: unset; color: red }",
                "x { border-left-color: red } y { BORDER-BOTTOM: 1px solid; width: 1px }",
            ]
            .map(str::to_owned),
        );
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(60));
        let mut kept = 0;
        for css in &sheets {
            let (mut every, mut later) = (Rules::every(), Rules::default());
            for rules in [&mut every, &mut later] {
                rules
                    .read_sheet(1, css, &gate)
                    .unwrap_or_else(|e| panic!("{e}"));
                rules
                    .read_attribute(2, "display: none; color: red", &gate)
                    .unwrap_or_else(|e| panic!("{e}"));
                rules.settle();
            }
            let view = |rules: &Rules, keep: bool| -> Vec<String> {
                rules
                    .rules
                    .iter()
                    .filter_map(|r| {
                        let decls: Vec<String> = r
                            .decls
                            .iter()
                            .filter(|d| !keep || read_later(&d.name))
                            .map(|d| format!("{}:{}:{}", d.name, rules.value(r, d), d.conditional))
                            .collect();
                        (!decls.is_empty()).then(|| {
                            format!(
                                "{:?} {} {} {} {} {:?} {decls:?}",
                                r.origin,
                                rules.selector(r),
                                r.plain,
                                r.keyframe,
                                r.starting,
                                r.subjects
                            )
                        })
                    })
                    .collect()
            };
            let expected = view(&every, true);
            assert_eq!(view(&later, false), expected);
            kept += expected.len();
            let unmeasured = every.rules.iter().flat_map(|r| &r.decls).any(|d| {
                !d.name.starts_with("--")
                    && super::super::safe::NEWLINE_PROPERTIES
                        .binary_search(&d.name.as_str())
                        .is_err()
            });
            assert_eq!(later.unmeasured, unmeasured);
            assert_eq!(format!("{:?}", later.flags), format!("{:?}", every.flags));
            assert_eq!(later.unread, every.unread);
            assert!(later.held() <= every.held());
        }
        assert!(kept > 1_000, "{kept}");
    }

    #[test]
    fn an_attribute_is_one_rule_of_its_element() {
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(60));
        let mut rules = Rules::every();
        rules
            .read_attribute(7, "color: red; DISPLAY: none", &gate)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(rules.rules.len(), 1);
        assert_eq!(rules.rules[0].origin, Origin::Attribute(7));
        let names: Vec<_> = rules.rules[0].decls.iter().map(|d| &d.name).collect();
        assert_eq!(names, ["color", "display"]);
    }
}
