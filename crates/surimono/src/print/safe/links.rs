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

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cssparser::{Parser, ParserInput, Token};

use super::super::{Gate, MAX_NESTING, must_go};
use super::{
    MAX_STEPS, Never, Stop, Work, javascript_url, loads_document, never_printed, own_text,
    runs_script,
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
/// the element does. And the form, dialog, popover, media and link states,
/// none of which matches a `<link>` or a `<style>` in Chromium 153 (but
/// `:read-only`, which matches both): each measured by printing a page
/// whose CSS shows `head > :state` against the same page with the link
/// written in (Q-PKG-12, `q-pkg-12-pseudo`: alike for every one, where
/// `head > link` and `head > style` differ).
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
    "disabled",
    "enabled",
    "checked",
    "indeterminate",
    "default",
    "valid",
    "invalid",
    "in-range",
    "out-of-range",
    "required",
    "optional",
    "placeholder-shown",
    "autofill",
    "-webkit-autofill",
    "user-valid",
    "user-invalid",
    "modal",
    "open",
    "popover-open",
    "fullscreen",
    "playing",
    "paused",
    "read-only",
    "read-write",
    "any-link",
    "link",
    "visited",
    "local-link",
];

/// Pseudo-classes whose argument is a selector list about the element
/// itself: its subjects are judged together with the compound around them.
const SAME_ELEMENT: &[&str] = &["is", "where", "not", "matches", "any", "-webkit-any"];

/// Of those, the ones that match only where an argument does: where no
/// argument can match an element written in, neither can the compound.
const ONE_OF: &[&str] = &["is", "where", "matches", "any", "-webkit-any"];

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

/// Deepest chain of imports read, as `resources::imports` follows them.
const MAX_IMPORT_DEPTH: usize = 8;

/// Why links stay as written when the page imports a sheet surimono doesn't
/// have: the second pass, which loads imports, may still write them in.
pub(crate) const UNREAD_IMPORT: &str = "the page imports a style sheet surimono doesn't have";

/// For a URL as written at an element: what the loader is asked for and
/// the sheet there, where surimono has it (`print.rs`).
///
/// The `bool` says the key is one shared by every link to its URL (one
/// joined to the page's `<base>`): such a key is told by its address, not
/// hashed again for each link (Q-PKG-14).
pub(crate) type Known<'k> = dyn Fn(usize, &str) -> Option<(Arc<str>, bool, Arc<str>)> + 'k;

/// Why links stay as written: for the report, for people.
pub(crate) type Why = std::borrow::Cow<'static, str>;

/// Why links stay as written when the deadline came while the guard ran.
pub(crate) const OUT_OF_TIME: &str = "the time limit came before the page's CSS was looked through";

/// Why the links of a page `tree` (after `resources::Sheets::apply`, before
/// the printer's screen), of which `written` are the ones now `<style>`s,
/// may print differently from the page, or `None` if they can't; see the
/// module docs. `keep_scripts` is [`crate::Options::keep_scripts`];
/// `known` gives, for a URL as written at an element (a link's `href`, an
/// import resolved against the sheet the element holds or links), what the
/// loader is asked for and the sheet there, where surimono has it.
///
/// Its own bounds and the deadline end it with an answer, never an error:
/// it only decides whether something is written in. A cancel is the one
/// error.
pub(crate) fn not_neutral(
    tree: &Tree,
    written: &[usize],
    keep_scripts: bool,
    known: &Known<'_>,
    gate: &Gate<'_>,
) -> Result<Option<Why>, Error> {
    // A cancel or the deadline before any work.
    match gate.check() {
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        Err(_) => return Ok(Some(OUT_OF_TIME.into())),
        Ok(()) => {}
    }
    // Its own budget: the steps left below the pass's bound.
    let mut work = Work {
        steps: MAX_STEPS - GUARD_STEPS,
        gate,
    };
    match walk(tree, written, keep_scripts, known, &mut work) {
        Ok(why) => Ok(why),
        Err(Stop::Budget) => Ok(Some("the page's CSS is too large to look through".into())),
        Err(Stop::Gate(Error::Cancelled)) => Err(Error::Cancelled),
        Err(Stop::Gate(_)) => Ok(Some(OUT_OF_TIME.into())),
    }
}

/// Most distinct names of one kind (ids, classes, attribute names) the
/// guard keeps for the page's `<link>`s and `<style>`s. Past it, every name
/// of that kind counts as on all of them: a compound naming one may match,
/// which keeps the links wherever a selector could tell. Real pages have
/// far fewer: over the 22,800 pages of the fixtures, WPT and the reviews,
/// none has more than 1 class, 3 ids or 7 attribute names on its `<link>`
/// and `<style>` elements together (Q-PKG-12, review of #221).
const MAX_NAMES: usize = 256;

/// The guard's own step budget, a fraction of the printer-safe pass's
/// [`super::MAX_STEPS`]: about 0.1 s in a release build (Q-PKG-12, review
/// of #221; Bulma's 678 KB sheet takes about 330,000 steps). Past it the
/// links stay as written, so the guard can't take the page's time.
const GUARD_STEPS: u64 = 1 << 22;

/// Set on a name found on an element written in.
const WRITTEN: u8 = 1;
/// Set on a name found on any `<link>` or `<style>` of the page.
const PAGE: u8 = 2;

/// The names of one kind on the page's `<link>`s and `<style>`s, by a
/// 64-bit hash of their lower case form (a collision makes a name look
/// present: more matches, never fewer), at most [`MAX_NAMES`].
#[derive(Default)]
struct Names {
    seen: HashMap<u64, u8>,
    /// Past [`MAX_NAMES`]: every name counts as present.
    full: bool,
}

impl Names {
    fn add(&mut self, name: &str, bits: u8) {
        if self.full {
            return;
        }
        let key = folded_hash(name);
        if let Some(b) = self.seen.get_mut(&key) {
            *b |= bits;
        } else if self.seen.len() >= MAX_NAMES {
            self.full = true;
            self.seen = HashMap::new();
        } else {
            self.seen.insert(key, bits);
        }
    }

    fn has(&self, name: &str, bit: u8) -> bool {
        self.full
            || self
                .seen
                .get(&folded_hash(name))
                .is_some_and(|b| b & bit != 0)
    }
}

/// FNV-1a over `name`'s bytes in ASCII lower case: no allocation.
fn folded_hash(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The ids, classes and attribute names of the page's `<link>`s and
/// `<style>`s, each marked [`WRITTEN`] where an element written in has it,
/// and [`PAGE`]. A compound naming one no element written in has can't
/// match one; one no link or style has can't move a `*-of-type` count.
#[derive(Default)]
struct Union {
    ids: Names,
    classes: Names,
    attributes: Names,
}

impl Union {
    /// Each element costs a step and each name read one more (and one per
    /// 64 bytes); a kind that is full is read no further, so the work is
    /// bounded by the elements and [`MAX_NAMES`], not by the values' size.
    fn of(tree: &Tree, written: &[usize], work: &mut Work<'_>) -> Result<Self, Stop> {
        let mut union = Self::default();
        let written: HashSet<usize> = written.iter().copied().collect();
        let elements = tree
            .elements_named("link")
            .into_iter()
            .chain(tree.elements_named("style"));
        for id in elements {
            work.step(1)?;
            let Some(e) = tree.element(id) else {
                continue;
            };
            let bits = PAGE | if written.contains(&id) { WRITTEN } else { 0 };
            for a in &e.attrs {
                let name = a.name.local.as_ref();
                work.step(1)?;
                union.attributes.add(name, bits);
                if name.eq_ignore_ascii_case("id") && !union.ids.full {
                    work.step(1 + a.value.len() as u64 / 64)?;
                    union.ids.add(&a.value, bits);
                }
                if name.eq_ignore_ascii_case("class") {
                    for class in a.value.split_ascii_whitespace() {
                        if union.classes.full {
                            break;
                        }
                        work.step(1 + class.len() as u64 / 64)?;
                        union.classes.add(class, bits);
                    }
                }
            }
        }
        Ok(union)
    }
}

fn walk(
    tree: &Tree,
    written: &[usize],
    keep_scripts: bool,
    known: &Known<'_>,
    work: &mut Work<'_>,
) -> Result<Option<Why>, Stop> {
    let union = Union::of(tree, written, work)?;
    let mut scan = Scan {
        work,
        union: &union,
        known,
        base: None,
        at: 0,
        read: HashSet::new(),
        shared: HashMap::new(),
        imports: 0,
        why: None,
    };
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
                return Ok(Some(why.into()));
            }
            scan.at = id;
            if e.local() == "style" {
                // Its URLs, imports' included, are the page's.
                scan.sheet(&own_text(tree, id), None)?;
            } else if let Some(href) = applied_link(e, scan.work)? {
                match known(id, href) {
                    // A sheet linked again says nothing new.
                    Some((key, shared, css)) => {
                        if scan.first(key, shared) {
                            scan.sheet(&css, Some(href))?;
                        }
                    }
                    None => {
                        return Ok(Some(
                            "the page links a style sheet surimono can't read".into(),
                        ));
                    }
                }
            }
            if scan.why.is_some() {
                return Ok(scan.why.take());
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
        })
        && e.attr("content").is_none_or(styles_policy);
    policy.then_some("the page's Content-Security-Policy may refuse an inline style sheet")
}

/// Whether a CSP's `policy` has a directive that decides whether an inline
/// `<style>` applies (CSP 3 §6.1.11, §6.1.12, §6.1.3 for `default-src`,
/// which stands in for them): `style-src`, `style-src-elem` or
/// `default-src`. The others (`img-src`, `font-src`, `script-src`,
/// `style-src-attr`, ...) treat a `<link>`'s sheet and a `<style>` alike
/// (measured in Chromium 153, `q-pkg-12-csp`).
fn styles_policy(policy: &str) -> bool {
    policy.split(';').any(|directive| {
        let name = directive.split_ascii_whitespace().next().unwrap_or("");
        ["style-src", "style-src-elem", "default-src"]
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
    })
}

/// Whether `a` is an event handler only a person's input fires: a click, a
/// key, a pointer, a form's change or submit, a drag or the clipboard.
/// Chromium fires none while it loads and prints a page (the probe `onclick`
/// prints alike with its link written in).
pub(super) fn on_input(a: &html5ever::Attribute) -> bool {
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
#[derive(Default, Clone)]
struct Compound {
    /// Anything read.
    started: bool,
    /// The name it gives, if any (`*` is none).
    name: Name,
    /// An id, class or attribute none of the elements written in has, or
    /// an `:is()` none of whose arguments can match one.
    excluded: bool,
    /// An id, class or attribute no `<link>` or `<style>` of the page has.
    unlike: bool,
    /// `:root`: never a link or a style.
    root: bool,
    /// It matches nothing in Chromium: a pseudo-class only another engine
    /// knows (`:-moz-…`, `:-ms-…`, `:-o-…`), which outside `:is()` and
    /// `:where()` drops the whole rule and inside them matches nothing
    /// (measured in Chromium 153, `q-pkg-12-pseudo2`).
    never: bool,
    of_type: bool,
    /// A pseudo-class that may tell a link from a style.
    telling: bool,
    pseudo_element: bool,
    /// A token a selector can't have here: anything may be meant.
    unknown: bool,
    /// The subjects of the `:is()`, `:where()` and `:not()` in it, which are
    /// about the same element: judged together with this compound when it
    /// ends.
    inner: Vec<Compound>,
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
        !self.never && !self.root && !self.excluded && self.name != Name::Other
    }

    /// Whether matching it may differ between the link and the style, its
    /// arguments' subjects aside.
    fn tells(&self) -> bool {
        !self.never
            && (self.unknown && self.name != Name::Other
                || self.of_type && self.name != Name::Other && !self.unlike
                || self.may_match()
                    && (matches!(self.name, Name::Link | Name::Style) || self.telling))
    }

    /// Whether, as a rule's subject, it may give a style written in its
    /// `display`.
    fn may_show(&self) -> bool {
        self.started
            && !self.pseudo_element
            && !self.never
            && (self.unknown || self.may_match() && self.name != Name::Link)
    }

    /// `inner`, a subject of an argument of this compound, as the one
    /// compound the two make on the same element.
    fn with(&self, inner: &Compound) -> Compound {
        let name = match (self.name, inner.name) {
            (Name::Any, n) | (n, Name::Any) => n,
            (a, b) if a == b => a,
            // Two names: no element has both.
            _ => Name::Other,
        };
        Compound {
            started: true,
            name,
            excluded: self.excluded || inner.excluded,
            unlike: self.unlike || inner.unlike,
            root: self.root || inner.root,
            never: self.never || inner.never,
            of_type: inner.of_type,
            telling: inner.telling,
            pseudo_element: inner.pseudo_element,
            unknown: inner.unknown,
            inner: inner.inner.clone(),
        }
    }
}

/// How a selector list is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    /// A rule's prelude, up to its block.
    Rule,
    /// An argument about the same element (`:is()`): its subjects are handed
    /// back to the compound around it.
    Same,
    /// An argument about other elements (`:has()`, `:nth-child(… of …)`, a
    /// scope's root): every compound judged on its own.
    Other,
}

/// One page's sheets, read for the guard.
struct Scan<'w, 'g> {
    work: &'w mut Work<'g>,
    union: &'w Union,
    known: &'w Known<'w>,
    /// The URL the sheet being read is at, as the page would write it
    /// (`None`: the page's own).
    base: Option<String>,
    /// The element whose sheet is being read: its `<base>` is the one its
    /// imports resolve against.
    at: usize,
    /// Sheets read, by what the loader is asked for: each once; and the
    /// shared keys met, by their address (each held, so the address stays
    /// its own).
    read: HashSet<Arc<str>>,
    shared: HashMap<usize, Arc<str>>,
    /// Imports deep in the sheet being read.
    imports: usize,
    why: Option<Why>,
}

impl Scan<'_, '_> {
    fn sheet(&mut self, css: &str, base: Option<&str>) -> Result<(), Stop> {
        let saved = std::mem::replace(&mut self.base, base.map(str::to_owned));
        let mut input = ParserInput::new(css);
        let mut p = Parser::new(&mut input);
        let read = self.items(&mut p, Block::Rules, false, 0);
        self.base = saved;
        read
    }

    /// Whether the sheet at `key` is met for the first time.
    fn first(&mut self, key: Arc<str>, shared: bool) -> bool {
        if !shared {
            return self.read.insert(key);
        }
        let at = Arc::as_ptr(&key).cast::<u8>() as usize;
        if self.shared.contains_key(&at) {
            return false;
        }
        self.shared.insert(at, Arc::clone(&key));
        self.read.insert(key)
    }

    fn not(&mut self, why: impl Into<Why>) {
        if self.why.is_none() {
            self.why = Some(why.into());
        }
    }

    /// Whether `name` is in `names`, on an element written in (`bit`
    /// [`WRITTEN`]) or on any link or style ([`PAGE`]).
    fn listed(&mut self, names: &Names, name: &str, bit: u8) -> Result<bool, Stop> {
        self.work.step(1 + name.len() as u64 / 64)?;
        Ok(names.has(name, bit))
    }

    /// The sheet an `@import` of `url` loads, read where it is met: one that
    /// surimono doesn't have may say anything.
    fn import(&mut self, url: &str) -> Result<(), Stop> {
        let unread = || {
            let mut end = url.len().min(256);
            while !url.is_char_boundary(end) {
                end -= 1;
            }
            format!("{UNREAD_IMPORT}: {:?}", &url[..end])
        };
        let Some(target) = crate::resources::import_target(self.base.as_deref(), url) else {
            self.not(unread());
            return Ok(());
        };
        let Some((key, shared, css)) = (self.known)(self.at, &target) else {
            self.not(unread());
            return Ok(());
        };
        if !self.first(key, shared) {
            return Ok(());
        }
        if self.imports >= MAX_IMPORT_DEPTH {
            self.not(unread());
            return Ok(());
        }
        self.imports += 1;
        let read = self.sheet(&css, Some(&target));
        self.imports -= 1;
        read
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
                    self.ends_in_block(p)?;
                    nested(p, |p| self.items(p, Block::Style, true, depth + 1))?;
                }
                (_, true) => {
                    // It reads the `{` (or the end, which the look ahead
                    // rules out) unless it stopped with an answer.
                    let (subject, _) = self.selectors(p, depth, List::Rule)?;
                    if self.why.is_some() {
                        return Ok(());
                    }
                    nested(p, |p| self.items(p, Block::Style, subject, depth + 1))?;
                }
                (Block::Style, false) => self.declaration(p, shows)?,
                (_, false) => {
                    self.ends_in_block(p)?;
                }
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
        // Its prelude, to its `;` or block; `@scope` has selectors in it,
        // `@import` a URL.
        let mut block = false;
        let mut url = None;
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
                Token::QuotedString(s) | Token::UnquotedUrl(s) if name == "import" => {
                    url.get_or_insert_with(|| s.to_string());
                }
                Token::Function(f) if name == "import" && f.eq_ignore_ascii_case("url") => {
                    let mut inside = None;
                    nested(p, |p| {
                        if let Ok(Token::QuotedString(s)) = p.next() {
                            inside = Some(s.to_string());
                        }
                        Ok(())
                    })?;
                    if url.is_none() {
                        url = inside;
                    }
                }
                Token::ParenthesisBlock if name == "scope" => {
                    nested(p, |p| self.selectors(p, depth + 1, List::Other).map(|_| ()))?;
                }
                _ => {}
            }
        }
        if name == "import" {
            match url {
                Some(url) => self.import(&url)?,
                None => self.not(format!("{UNREAD_IMPORT}: (an @import with no URL)")),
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
    /// `;` or the end, reading to there.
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
                // Only a `display`'s value is looked at: nothing is held
                // for any other (Q-PKG-13: a `Vec` for each declaration of
                // a page's CSS).
                t if display && value.len() < 4 => value.push(t.clone()),
                _ if display => value.push(Token::Delim('?')),
                _ => {}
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
            self.not("the page's CSS may show a <style>'s text");
        }
        Ok(())
    }

    /// A selector list: a rule's prelude up to its `{}` block (whose token it
    /// reads, so that the caller can read the block), or an argument to the
    /// end of its block. Notes what tells a link from a style. Gives whether
    /// a subject may show a style written in, and for [`List::Same`] the
    /// subjects, unjudged.
    fn selectors(
        &mut self,
        p: &mut Parser<'_, '_>,
        depth: usize,
        list: List,
    ) -> Result<(bool, Vec<Compound>), Stop> {
        if depth > MAX_NESTING {
            self.not("the page's CSS nests too deep to look through");
            return Ok((true, Vec::new()));
        }
        let top = list == List::Rule;
        let mut compound = Compound::default();
        let mut shows = false;
        let mut subjects = Vec::new();
        // The last compound ended in this selector, if any.
        let mut last: Option<Compound> = None;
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
                    compound.excluded |= !self.listed(&union.classes, class, WRITTEN)?;
                    compound.unlike |= !self.listed(&union.classes, class, PAGE)?;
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
                    // Not a subject: about another element.
                    if compound.started {
                        self.judge(&compound)?;
                        last = Some(std::mem::take(&mut compound));
                    }
                }
                Token::Comma => {
                    let subject = if compound.started {
                        Some(std::mem::take(&mut compound))
                    } else {
                        last.take()
                    };
                    if let Some(subject) = subject {
                        self.subject(subject, list, &mut shows, &mut subjects)?;
                    }
                    last = None;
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
                    compound.excluded |= !self.listed(&union.ids, &id, WRITTEN)?;
                    compound.unlike |= !self.listed(&union.ids, &id, PAGE)?;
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
                            compound.excluded |= !self.listed(&union.attributes, &name, WRITTEN)?;
                            compound.unlike |= !self.listed(&union.attributes, &name, PAGE)?;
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
                return Ok((true, subjects));
            }
        }
        let subject = if compound.started {
            Some(compound)
        } else {
            last.take()
        };
        if let Some(subject) = subject {
            self.subject(subject, list, &mut shows, &mut subjects)?;
        }
        Ok((shows, subjects))
    }

    /// A complex selector's subject (a [`List::Rule`]'s or an argument's).
    fn subject(
        &mut self,
        subject: Compound,
        list: List,
        shows: &mut bool,
        subjects: &mut Vec<Compound>,
    ) -> Result<(), Stop> {
        // A subject ended by a combinator was judged then; judging again
        // finds nothing new.
        *shows |= subject.may_show();
        if list == List::Same {
            subjects.push(subject);
            Ok(())
        } else {
            self.judge(&subject)
        }
    }

    /// Judges a compound that has ended: itself, then each subject of its
    /// arguments as one compound with it.
    fn judge(&mut self, compound: &Compound) -> Result<(), Stop> {
        self.work.step(1 + compound.inner.len() as u64)?;
        if compound.tells() {
            self.not("the page's CSS may tell a <link> from a <style>");
            return Ok(());
        }
        for inner in &compound.inner {
            self.judge(&compound.with(inner))?;
            if self.why.is_some() {
                return Ok(());
            }
        }
        Ok(())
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
        let name = match &token {
            Token::Ident(n) | Token::Function(n) => n.to_ascii_lowercase(),
            _ => String::new(),
        };
        let foreign = ["-moz-", "-ms-", "-o-"].iter().any(|x| name.starts_with(x));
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
            // Its block, if a function, is skipped by the next token.
            _ if foreign => compound.never = true,
            Token::Ident(_) => {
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
            Token::Function(_) => {
                if SAME_ELEMENT.contains(&name.as_str()) {
                    let mut subjects = Vec::new();
                    nested(p, |p| {
                        subjects = self.selectors(p, depth + 1, List::Same)?.1;
                        Ok(())
                    })?;
                    if ONE_OF.contains(&name.as_str()) && subjects.iter().all(|s| !s.may_match()) {
                        compound.excluded = true;
                    }
                    compound.inner.extend(subjects);
                } else if name == "has" {
                    nested(p, |p| self.selectors(p, depth + 1, List::Other).map(|_| ()))?;
                } else if matches!(name.as_str(), "nth-child" | "nth-last-child") {
                    // `An+B`, then perhaps `of` and a selector list matched
                    // against the siblings.
                    nested(p, |p| {
                        loop {
                            match p.next() {
                                Ok(Token::Ident(word)) if word.eq_ignore_ascii_case("of") => {
                                    return self.selectors(p, depth + 1, List::Other).map(|_| ());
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
