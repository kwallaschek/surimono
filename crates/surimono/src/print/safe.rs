//! Printer-safe output: the page rewritten into forms stock fulgur prints the
//! way Chrome prints the original.
//!
//! fulgur 0.40 and 0.41 (blitz-dom 0.2.4) print some ordinary pages wrong
//! although their DOM is right: a block-level `<svg>` loses its `width` and
//! `height`, a border on one side prints in the text colour, and a `<pre>`
//! ending in a newline is a line too tall. Each has an equivalent form that
//! prints right. This pass writes those forms into the page's own output, so
//! they reach every fulgur user with no change to the printer.
//!
//! **The rule that decides what is rewritten:** Chrome must render the
//! rewritten page exactly like the original, under any author style sheet and
//! under paged media. The pass has no style engine (a stylo run can't be
//! stopped, and nothing here may run unbounded), so it can't ask what Chrome
//! would compute. It works the other way round: each rewrite has a list of
//! everything it assumes about the page, and every item is either checked on
//! the printer's tree and the CSS's tokens ([`super::rules`]) or the page is
//! left alone. The checks are allow-lists wherever a list is possible: a page
//! is rewritten when all it uses is on the lists of what the pass was
//! measured against in Chromium, not when it merely avoids what is known to
//! break.
//!
//! # What every rewrite assumes
//!
//! 1. **Chrome builds the tree the printer builds.** The pass reads
//!    html5ever's tree as blitz-html sets it up, and Chrome's parser differs
//!    from it: a `<template shadowrootmode>` becomes a shadow root (whose
//!    `:host` and `::slotted()` rules outrank any document rule, and whose
//!    content can follow a slotted node), `<noscript>` holds text, `<select>`
//!    keeps more of its content, and MathML's `annotation-xml` can hold HTML.
//!    And both keep elements in an `<svg>`'s `<style>`, which Chrome applies
//!    by its own text children only: a sheet with an element in it reads one
//!    way to Chrome and another to anything that takes all the text under it,
//!    as blitz-dom does (a `/*` in the element hides what follows from one).
//!    Checked: every HTML element is on [`KNOWN_HTML`] or is a custom element,
//!    no `<template>` has a `shadowroot…` attribute, no `annotation-xml`, and
//!    no `<style>`, in any namespace, has a child that isn't text. The pass
//!    reads a sheet as Chrome does, from its own text children ([`own_text`]).
//! 2. **Nothing can look.** No script is left in the page, in any form Chrome
//!    runs when it prints: no `<script>` (an island marker is data), no event
//!    handler (an attribute named `on…`, in any case and any namespace), no
//!    `srcdoc`, no attribute whose value is a `javascript:` URL as the URL
//!    parser reads one ([`javascript_url`]), and no `<iframe>`, `<object>` or
//!    `<embed>` that loads a document, whose scripts may reach this one. With
//!    [`Options::keep_scripts`](crate::Options::keep_scripts) nothing is
//!    rewritten.
//! 3. **All of the page's CSS is in the page and was read to the end**: no
//!    linked style sheet, no `@import`, no at-rule the reader doesn't know
//!    (one that could write declarations into a rule), nothing nested deeper
//!    than a printer may be given. A [`ResourceLoader`](crate::ResourceLoader)
//!    brings linked sheets into the page, and the sheets `@import`s name
//!    where they can be written in neutrally (`resources/imports.rs`; an
//!    `@import` left as written is CSS that wasn't read), and a `data:`
//!    sheet is written in with no loader. For print media alone, CSS Chrome
//!    never applies in print counts as read (assumption 19).
//! 4. **The page is in standards mode**, for border colours and newlines:
//!    what they were measured in. (Sizes were measured in quirks mode too.)
//! 5. **The work is bounded**: [`MAX_STEPS`] steps, counted the same on every
//!    machine before the work they stand for is done, and the deadline
//!    everything after the scripts shares. A step is a node, an attribute, a
//!    token, or up to 64 bytes of text read (16 of a `class` held against a
//!    selector, which reads it once per class it names). Past the steps, the
//!    page goes out as it was; the deadline and a cancel end the render, as
//!    a rewrite dropped for time would make the output depend on the
//!    machine's speed (Q-PKG-17 (e)).
//!
//! # The sheet two of the rewrites travel in
//!
//! Sizes and border colours are rules in one new `<style>` in `<head>`: in an
//! anonymous cascade layer, after the leading `<meta>`, `<title>` and `<base>`
//! elements, so before every author sheet. The first layer is the lowest: a
//! declaration there loses to every author declaration, layered or not,
//! `!important` or not. It assumes:
//!
//! 6. **No selector can tell that `<head>` has one more element.** `<head>`
//!    and what's in it are never rendered: no rule that may match `<head>`
//!    declares a `display` other than `none` or `revert`, or an `all` other
//!    than `all: revert` (the user agent's `none`). A rule in `@keyframes`
//!    with no animation declared anywhere, or in `@starting-style` with no
//!    transition, matches nothing ([`super::rules`]). And nothing rendered
//!    is matched by what `<head>` holds: every pseudo-class in the page's
//!    selectors is on the reader's list of those that go by an element's own
//!    state, its ancestors and its siblings (`:has()` is not on it), and
//!    `<head>` already has an element, so `head:empty` says what it said.
//! 7. **A browser decodes the output as it decodes the page.** Every rewrite
//!    moves bytes, not only the sheet, so this is checked on the whole
//!    output ([`charset`], [`detected_alike`]), for every rewrite. Read as
//!    UTF-8, as both are wherever they come with a UTF-8 charset (a Rails
//!    response's `Content-Type`), or as a string (Puppeteer's and
//!    Playwright's `setContent`, fulgur), nothing can differ: a string has
//!    no other encoding, and a `<meta>` doesn't change it. Read as bytes with
//!    no charset, from a file or served as plain `text/html`, Chromium 153
//!    goes by a `<meta>` its prescan finds and otherwise by what its
//!    detector makes of the first [`DETECTOR_BYTES`], and either can move
//!    (measured, Q-PKG-10). Read so, the output decodes as UTF-8 wherever
//!    the page does. Where the page can't (served as `text/html` with no
//!    charset and no `<meta>`: Chromium takes no UTF-8 from its detector over
//!    HTTP, so non-ASCII text is mojibake there in any case), the output is
//!    mojibake too, but not always the same: the detector's guess there
//!    (windows-1252, or GBK for text dense in emoji or Greek) moves with
//!    ASCII bytes alone, which every rewrite moves (37 of 1,626 pairs).
//!    So an output keeps its rewrites only when:
//!    - it holds no ESC (U+001B): ISO-2022-JP, declared or detected,
//!      switches state there and pairs what follows by bytes a rewrite can
//!      move;
//!    - and its `<meta>` declaring the encoding is in `<head>` after nothing
//!      but [`PRESCAN_HEAD`] elements, which the prescan reads to wherever it
//!      is (the sheet then goes after it when it is among the leading
//!      `<meta>`, `<title>` and `<base>`, and before it otherwise). A `<meta>`
//!      counts as the prescan takes it ([`meta_charset`]): a label the
//!      Encoding Standard knows, `http-equiv` exactly `content-type`,
//!      `charset=` in its `content`; one it skips is skipped here. One that
//!      may declare an encoding after a `<template>` or in `<body>` is read
//!      only within the first 1,024 bytes, which a rewrite can move it
//!      across: no rewrite at all, ASCII or not, as the encoding it names
//!      need not read ASCII as ASCII (`replacement`, ISO-2022-JP). The page
//!      itself is decoded by whether its `<meta>` falls inside those bytes,
//!      so on such a page every rewrite is refused, even the print media one
//!      that moved the `<meta>` the right way before;
//!    - or, with no such `<meta>`, the detector reads the output as UTF-8
//!      wherever it reads the page so ([`detected_alike`]): both short
//!      enough for it to read to their end, with a non-ASCII byte in both or
//!      in neither (from a file it then reads either as UTF-8 whatever those
//!      bytes are: 1,303 pairs, 12 scripts, a rewrite's silenced sheet taking
//!      some of them away), or what it reads of each holding no non-ASCII
//!      byte, or at least [`DETECTOR_SAMPLE`] of them, in both. So a page
//!      with no `<meta charset>` whose page and output are both at most
//!      258,048 bytes ([`DETECTOR_WHOLE`]), the Rails layout among them,
//!      keeps every rewrite unless its only non-ASCII text is in a sheet the
//!      rewrite silences. Once the page *or the output* is longer, the
//!      rewrites stay only if the first [`DETECTOR_BYTES`] of the page and of
//!      the output both hold no non-ASCII byte, or both hold at least 1,024:
//!      so a page a little under the mark whose rewrites carry its output
//!      over it is refused when it has 1 to 1,023 non-ASCII bytes (the
//!      #207 review's 257,950-byte page with one `é`), as is a longer page
//!      with 1 to 1,023 in its first [`DETECTOR_BYTES`]. An
//!      all-ASCII page with no `<meta>` stays ASCII and keeps them all: with
//!      no non-ASCII byte the detector isn't asked, and the default
//!      (windows-1252, under a Japanese locale too) reads ASCII as ASCII
//!      (measured).
//!
//!    A page that declares an encoding other than UTF-8 while handed over as
//!    a string (`<meta charset="shift_jis">` in a UTF-8 Ruby String) keeps
//!    its `<meta>` as written: read as UTF-8 it prints right, read from a
//!    file it is mis-decoded as Shift_JIS with the rewrites as without them.
//! 8. **Chrome and the printer read the sheet alike**: it holds no `&`, `<`
//!    or `\`, which blitz-dom decodes and Chrome doesn't.
//!
//! # Size of a block `<svg>`
//!
//! blitz-dom ignores `width` and `height` on an `<svg>` that isn't inline.
//! Chrome maps both attributes of an outermost `<svg>` to presentational
//! hints: declarations just below the author origin. The pass adds a rule per
//! attribute value, `svg[width="640"] { width: 640px }`. It assumes:
//!
//! 9. **Every element the rule matches has that hint, with that value.** Then
//!    the rule only repeats, as the lowest thing in the author origin, what
//!    the hint beneath it says: whatever wins the cascade wins it as before,
//!    and `revert` and `revert-layer` land on the same value. This doesn't
//!    depend on what any property means, so no property is checked. The
//!    selector is namespaced (a MathML element can be named `svg`) and leaves
//!    out an `<svg>` inside another, whose attributes are no hints; the value
//!    is one of SVG's plain lengths (digits, a fraction, an absolute unit or
//!    none); with assumption 1 the element is in the document's own tree.
//! 10. **The attribute isn't animated**: no SMIL element in the page.
//!
//! An inline `style` would outrank author rules the attribute loses to, which
//! is why this isn't one.
//!
//! # Colour of a border on one side
//!
//! fulgur paints all four sides in `border-top-color`. For each rule with a
//! `border-bottom`, `-left` or `-right` that paints, the pass adds
//! `border-top-color` with that side's colour, under the same selector. The
//! copy can only take effect where no author declaration sets the top
//! border's colour. It assumes:
//!
//! 11. **Where it takes effect, no top border paints.** Every border style on
//!     the page comes from a shorthand that sets the colour too, so a top
//!     border that paints has an author colour above the layer. Checked: every
//!     property with `border` in its name is on [`BORDER_PROPERTIES`] (no
//!     style longhand, no logical property, no `-webkit-border-…` alias), and
//!     nothing declares `all`.
//! 12. **The element has no border of the user agent's or of an attribute's.**
//!     The selector can only match elements on [`BORDERLESS`] whose attributes
//!     are all on [`PLAIN_ATTRIBUTES`] (so no `popover`), and no table part
//!     has an attribute off it (so no `border`, `rules` or `frame`).
//! 13. **Nothing reads the colour another way**: no border declaration says
//!     `inherit` or `revert` (the user agent's table rows inherit theirs), and
//!     nothing says `revert-layer`.
//! 14. **The colour is the one that prints.** All one-sided borders of the
//!     page are plain rules of sheets that always apply, unconditional, with
//!     a literal colour and no `!important`, so the copies cascade among
//!     themselves as the originals do. Otherwise none is copied.
//!
//! # Newline ending a `<pre>`
//!
//! parley gives a layout ending in a newline one more line, and blitz-dom
//! keeps it. Chrome ends the last line at that newline and starts no other,
//! so the newline goes. No selector sees a text node, and the node isn't
//! emptied. It assumes:
//!
//! 15. **The newline ends a line that has content**: it follows a visible
//!     character in the same text node. After an empty line it *is* the line.
//! 16. **Nothing follows it in the `<pre>`**: the text is the last thing in
//!     it, through elements on [`PLAIN_INLINE`] only (`<q>` adds a quote),
//!     and no `::after` (or pseudo-element the reader doesn't know) with
//!     `content` may match an element on that path.
//! 17. **The `<pre>` is a block container, and the path is made of inline
//!     boxes laid out left to right.** No rule that may match the `<pre>`
//!     declares a `display` off [`BLOCK_DISPLAYS`], none that may match a
//!     path element one off [`PATH_DISPLAYS`]. Chrome lays an inline's end
//!     edge out after the break once bidi is involved, so: the `<pre>` and
//!     the path have only attributes on [`PATH_ATTRIBUTES`] (no `dir`), no
//!     ancestor has a `dir` other than `ltr`, the page has no `<bdi>` or
//!     `<bdo>`, and the `<pre>` holds no right-to-left character or bidi
//!     control.
//! 18. **The page's CSS is CSS the newline was measured under.** Every
//!     property declared anywhere in the page (an inherited one reaches the
//!     `<pre>` from anywhere) is on [`NEWLINE_PROPERTIES`]: each was printed
//!     by Chromium 153 on the `<pre>`, on its inline elements and on `<body>`,
//!     with the newline and without, pixel for pixel the same. `direction`,
//!     `unicode-bidi`, `writing-mode`, `white-space-collapse` and the rest
//!     aren't on it; `white-space` is, with the six values measured.
//!
//! # Print media
//!
//! Chrome prints with the media type `print`; fulgur 0.40 and 0.41 lay out
//! with `screen`, and blitz-dom applies a `<style>` whatever its `media`
//! attribute says (it honours a `<link>`'s and an `@import`'s). So every
//! media query that the type decides is rewritten to give, under any type,
//! its answer under `print`: `print` becomes `all`, `screen` `not all`,
//! token by token in each query of every `@media` prelude, `@import` media
//! list and HTML `<style>` `media` attribute ([`media`] has the table and
//! the spec sections). What a query asks of the page (its width,
//! orientation and the rest) stays for the printer to answer: Chrome's own
//! answer comes from the print settings of whoever prints (Playwright's
//! default Letter paper gives 816 by 1056 px whatever the `@page` size),
//! which the page doesn't carry. Each edit is neutral in Chrome's print by
//! itself, where nothing can see the text or the attribute it changes. It
//! assumes:
//!
//! 19. **Chrome builds this tree, nothing can look, and all of the page's
//!     CSS that applies in print was read** (assumptions 1 to 3): with no
//!     script, `matchMedia` and `beforeprint` change nothing; with a `<link>`
//!     to a sheet or an `@import` Chrome may apply in print, or an at-rule
//!     the reader doesn't know, nothing is rewritten, media included, as CSS
//!     that wasn't read may show a `<style>` or select on its `media`. A
//!     sheet Chrome never applies in print takes no part in its cascade
//!     there, so it can do neither: a `<link>` in a `<template>`, `disabled`,
//!     without `stylesheet` among its `rel` tokens, with a `type` measured
//!     not to be CSS, with a `media` that resolves to `not all`, or an
//!     alternate sheet where nothing may name a set: no `title` on a
//!     `<style>` in any namespace or on a `<link>` that isn't an HTML
//!     alternate one, no `<meta>` naming `Default-Style` anywhere
//!     ([`never_printed`], [`names_a_set`]); an `@import` nested in
//!     a block, after a rule plainly valid, with a media list that resolves
//!     to `not all`, or in a `<style>` whose `media` does
//!     ([`media::imports`]). Each form measured in Chromium 153 (Q-PKG-08).
//!     With such CSS the other rewrites stay out (they hold on screen too,
//!     where it may apply).
//! 20. **Nothing reads a `media` attribute.** A square bracket or an
//!     `attr()` naming `media` anywhere in the page's CSS, `style` attributes
//!     included, and the attributes stay as they are.
//! 21. **A `<style>` whose text changes can't be shown.** No rule or `style`
//!     attribute that may match it declares a `display` other than `none` or
//!     `revert`, or an `all` other than `revert` (assumption 6 has the
//!     rules that match nothing); otherwise its text stays as it was. The same holds for a
//!     `<style>` that never applies in print, whose rules give way to a
//!     comment: a sheet whose media doesn't match takes no part in Chrome's
//!     cascade, so only its text could be seen.
//!
//! # Spacing between ideographs and Latin text
//!
//! CSS Text 4 makes `text-autospace: normal` the initial value, which puts a
//! small space between an ideograph and a Latin letter or digit ("2026年").
//! Raikiri does this; Chromium 153 doesn't: its initial value is
//! `no-autospace` (measured, `getComputedStyle`). On a page whose text holds
//! an ideograph or kana, the added sheet says `:root { text-autospace:
//! no-autospace }`. It assumes:
//!
//! 22. **The rule says what Chrome's initial value says.** It is the lowest
//!     author declaration, on the root, of Chrome's own initial value, for an
//!     inherited property: any author declaration wins over it, and
//!     `inherit`, `initial`, `unset`, `revert` and `revert-layer` all land on
//!     `no-autospace` with it as without it. Measured: the five Japanese
//!     island pages print pixel for pixel the same in Chromium 153 with and
//!     without it, and in fulgur 0.40, which doesn't know the property.
//!     This holds only while Chromium's initial value is `no-autospace`: a
//!     Chromium that makes CSS Text 4's `normal` the initial value would print
//!     every page with such text differently with the rule, so the value is
//!     to be measured again at each Chromium pin.

use std::borrow::Cow;
use std::collections::BTreeSet;

use cssparser::{Parser, ParserInput, Token};
use encoding_rs::Encoding;
use html5ever::ns;

use super::rules::{Origin, Rule, Rules, Subject};
use super::tree::{Data, Element, Tree};
use super::{Error, Gate};
use crate::prepass::is_island_type;

pub(super) mod links;
mod media;

/// Most rules the added style sheet may hold.
const MAX_RULES: usize = 256;
/// Most bytes of it.
const MAX_SHEET_BYTES: usize = 32 * 1024;
/// Most steps the pass takes: nodes walked, CSS tokens read, and elements
/// held against rules. A page of a few megabytes takes under a million.
const MAX_STEPS: u64 = 1 << 24;

/// The HTML elements the pass knows: Chrome's parser and html5ever's build the
/// same tree from them. Not here, among others: `select`, `option`,
/// `optgroup` and `datalist` (Chrome keeps more of a `<select>`), `noscript`,
/// `rb` and `rtc`, `slot`, frames, and the raw-text relics. A custom element
/// (a hyphen in its name) is known too: no parser treats one specially.
const KNOWN_HTML: &[&str] = &[
    "a",
    "abbr",
    "address",
    "area",
    "article",
    "aside",
    "audio",
    "b",
    "base",
    "bdi",
    "bdo",
    "big",
    "blockquote",
    "body",
    "br",
    "button",
    "canvas",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "colgroup",
    "data",
    "dd",
    "del",
    "details",
    "dfn",
    "dialog",
    "div",
    "dl",
    "dt",
    "em",
    "embed",
    "fieldset",
    "figcaption",
    "figure",
    "font",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "i",
    "iframe",
    "img",
    "input",
    "ins",
    "kbd",
    "label",
    "legend",
    "li",
    "link",
    "main",
    "map",
    "mark",
    "menu",
    "meta",
    "meter",
    "nav",
    "nobr",
    "object",
    "ol",
    "output",
    "p",
    "param",
    "picture",
    "pre",
    "progress",
    "q",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "script",
    "search",
    "section",
    "small",
    "source",
    "span",
    "strike",
    "strong",
    "style",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "time",
    "title",
    "tr",
    "track",
    "tt",
    "u",
    "ul",
    "var",
    "video",
    "wbr",
];

/// HTML elements Chrome's own style sheet gives no border, in any state.
const BORDERLESS: &[&str] = &[
    "a",
    "abbr",
    "address",
    "article",
    "aside",
    "b",
    "big",
    "blockquote",
    "body",
    "br",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "html",
    "i",
    "ins",
    "kbd",
    "label",
    "li",
    "main",
    "mark",
    "nav",
    "ol",
    "p",
    "pre",
    "s",
    "samp",
    "section",
    "small",
    "span",
    "strong",
    "sub",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "u",
    "ul",
    "var",
    "wbr",
];

/// The parts of a table: a `border`, `rules` or `frame` on one gives others a
/// border.
const TABLE_PARTS: &[&str] = &[
    "table", "caption", "colgroup", "col", "thead", "tbody", "tfoot", "tr", "td", "th",
];

/// Attributes that give no element a border, of its own or of the user
/// agent's: with `data-…`, `aria-…` and the names only a framework writes
/// (see [`plain_attribute`]), all an element may have for a border colour to
/// be copied onto it.
const PLAIN_ATTRIBUTES: &[&str] = &[
    "abbr",
    "align",
    "bgcolor",
    "cellpadding",
    "cellspacing",
    "cite",
    "class",
    "colspan",
    "datetime",
    "dir",
    "download",
    "for",
    "headers",
    "height",
    "hidden",
    "href",
    "id",
    "lang",
    "name",
    "nowrap",
    "open",
    "rel",
    "reversed",
    "role",
    "rowspan",
    "scope",
    "span",
    "start",
    "style",
    "summary",
    "tabindex",
    "target",
    "title",
    "translate",
    "type",
    "valign",
    "value",
    "width",
];

/// All a `<pre>` whose newline goes, and the elements its last text is in, may
/// have: nothing that sets a direction, or anything else, as a hint.
const PATH_ATTRIBUTES: &[&str] = &[
    "class", "href", "id", "name", "rel", "role", "style", "tabindex", "target", "title",
];

/// Inline HTML elements a `<pre>`'s last text may be in: they add nothing
/// after their content and hold only what's in the tree.
const PLAIN_INLINE: &[&str] = &[
    "a", "abbr", "b", "cite", "code", "data", "del", "dfn", "em", "font", "i", "ins", "kbd",
    "mark", "s", "samp", "small", "span", "strong", "sub", "sup", "time", "tt", "u", "var",
];

/// SMIL elements: an animated `width` isn't the attribute's.
const SMIL: &[&str] = &[
    "animate",
    "set",
    "animatemotion",
    "animatetransform",
    "animatecolor",
    "discard",
];

/// `display` values that make a `<pre>` a block container, or nothing.
const BLOCK_DISPLAYS: &[&str] = &[
    "block",
    "flow-root",
    "inline-block",
    "list-item",
    "flex",
    "grid",
    "inline-flex",
    "inline-grid",
    "none",
];

/// `display` values an element between a `<pre>` and its last text may have.
const PATH_DISPLAYS: &[&str] = &["inline", "inline-block", "block", "contents", "none"];

/// `white-space` values the newline was measured under.
const WHITE_SPACES: &[&str] = &[
    "normal",
    "pre",
    "pre-wrap",
    "pre-line",
    "break-spaces",
    "nowrap",
];

/// The properties with `border` in their name under which a border colour may
/// be copied: none sets a border's style without its colour, and none is a
/// logical or legacy name for one.
const BORDER_PROPERTIES: &[&str] = &[
    "border",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-left-radius",
    "border-bottom-right-radius",
    "border-bottom-width",
    "border-collapse",
    "border-color",
    "border-image",
    "border-left",
    "border-left-color",
    "border-left-width",
    "border-radius",
    "border-right",
    "border-right-color",
    "border-right-width",
    "border-spacing",
    "border-top",
    "border-top-color",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-top-width",
    "border-width",
];

/// The properties a `<pre>`'s last newline was measured under (assumption
/// 18), sorted. Each was printed by Chromium 153 with a sample value on the
/// `<pre>`, on the inline elements its last text is in (which had padding, a
/// border and a margin), on `<body>` and on all of them, with the newline
/// and without: the same pixels. `display` and `white-space` are here for
/// the values on their own lists. Not here, among others: `direction`,
/// `unicode-bidi`, `writing-mode`, `white-space-collapse`, `text-wrap-mode`,
/// `line-clamp`, and anything prefixed that isn't listed.
pub(super) const NEWLINE_PROPERTIES: &[&str] = &[
    "-moz-osx-font-smoothing",
    "-webkit-appearance",
    "-webkit-border-radius",
    "-webkit-box-decoration-break",
    "-webkit-box-shadow",
    "-webkit-box-sizing",
    "-webkit-font-smoothing",
    "-webkit-overflow-scrolling",
    "-webkit-print-color-adjust",
    "-webkit-tap-highlight-color",
    "-webkit-text-size-adjust",
    "-webkit-transform",
    "-webkit-transition",
    "-webkit-user-select",
    "accent-color",
    "align-content",
    "align-items",
    "align-self",
    "animation",
    "appearance",
    "aspect-ratio",
    "background",
    "background-attachment",
    "background-clip",
    "background-color",
    "background-image",
    "background-origin",
    "background-position",
    "background-repeat",
    "background-size",
    "block-size",
    "border",
    "border-block",
    "border-block-end",
    "border-block-start",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-left-radius",
    "border-bottom-right-radius",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "border-color",
    "border-image",
    "border-inline",
    "border-inline-end",
    "border-inline-start",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-radius",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-spacing",
    "border-style",
    "border-top",
    "border-top-color",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-top-style",
    "border-top-width",
    "border-width",
    "bottom",
    "box-decoration-break",
    "box-shadow",
    "box-sizing",
    "break-after",
    "break-before",
    "break-inside",
    "caption-side",
    "caret-color",
    "clear",
    "clip-path",
    "color",
    "color-scheme",
    "column-count",
    "column-gap",
    "column-rule",
    "column-width",
    "columns",
    "contain",
    "content",
    "content-visibility",
    "counter-increment",
    "counter-reset",
    "cursor",
    "display",
    "empty-cells",
    "filter",
    "flex",
    "flex-basis",
    "flex-direction",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "float",
    "font",
    "font-family",
    "font-feature-settings",
    "font-kerning",
    "font-optical-sizing",
    "font-size",
    "font-size-adjust",
    "font-stretch",
    "font-style",
    "font-synthesis",
    "font-variant",
    "font-variant-ligatures",
    "font-variant-numeric",
    "font-variation-settings",
    "font-weight",
    "gap",
    "grid-area",
    "grid-column",
    "grid-template-columns",
    "height",
    "hyphens",
    "image-rendering",
    "inline-size",
    "inset",
    "isolation",
    "justify-content",
    "justify-items",
    "justify-self",
    "left",
    "letter-spacing",
    "line-break",
    "line-height",
    "list-style",
    "list-style-position",
    "list-style-type",
    "margin",
    "margin-block",
    "margin-block-end",
    "margin-block-start",
    "margin-bottom",
    "margin-inline",
    "margin-inline-end",
    "margin-inline-start",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-block-size",
    "max-height",
    "max-inline-size",
    "max-width",
    "min-block-size",
    "min-height",
    "min-inline-size",
    "min-width",
    "mix-blend-mode",
    "object-fit",
    "object-position",
    "opacity",
    "order",
    "orphans",
    "outline",
    "outline-color",
    "outline-offset",
    "outline-style",
    "outline-width",
    "overflow",
    "overflow-wrap",
    "overflow-x",
    "overflow-y",
    "padding",
    "padding-block",
    "padding-block-end",
    "padding-block-start",
    "padding-bottom",
    "padding-inline",
    "padding-inline-end",
    "padding-inline-start",
    "padding-left",
    "padding-right",
    "padding-top",
    "page-break-after",
    "page-break-before",
    "page-break-inside",
    "place-items",
    "pointer-events",
    "position",
    "print-color-adjust",
    "quotes",
    "resize",
    "right",
    "scroll-behavior",
    "tab-size",
    "table-layout",
    "text-align",
    "text-align-last",
    "text-decoration",
    "text-decoration-color",
    "text-decoration-line",
    "text-decoration-skip-ink",
    "text-decoration-style",
    "text-decoration-thickness",
    "text-emphasis",
    "text-indent",
    "text-overflow",
    "text-rendering",
    "text-shadow",
    "text-size-adjust",
    "text-spacing-trim",
    "text-transform",
    "text-underline-offset",
    "text-underline-position",
    "text-wrap",
    "top",
    "transform",
    "transform-origin",
    "transition",
    "user-select",
    "vertical-align",
    "visibility",
    "white-space",
    "widows",
    "width",
    "will-change",
    "word-break",
    "word-spacing",
    "word-wrap",
    "z-index",
    "zoom",
];

/// Units an SVG length and a CSS length share, with the same meaning.
const ABSOLUTE_UNITS: &[&str] = &["px", "in", "cm", "mm", "pt", "pc"];

/// Why the pass stops before its end.
enum Stop {
    /// It took [`MAX_STEPS`]: the page goes out as it was.
    Budget,
    /// The gate: a cancel, or the deadline.
    Gate(Error),
}

/// What the pass has cost so far, and the gate it runs under.
struct Work<'g> {
    steps: u64,
    gate: &'g Gate<'g>,
}

impl Work<'_> {
    /// Counts `n` steps. Looks at the gate every few thousand.
    fn step(&mut self, n: u64) -> Result<(), Stop> {
        let before = self.steps;
        self.steps = self.steps.saturating_add(n);
        if self.steps > MAX_STEPS {
            return Err(Stop::Budget);
        }
        if before >> 12 != self.steps >> 12 || before == 0 {
            self.gate.check().map_err(Stop::Gate)?;
        }
        Ok(())
    }
}

/// A `<pre>` whose text ends in a newline Chrome doesn't render, as far as
/// the tree says.
struct Pre {
    /// The `<pre>`, then the elements its last text is in, outermost first.
    path: Vec<usize>,
    /// That text node.
    text: usize,
}

/// What one walk over the tree finds.
#[derive(Default)]
struct Facts {
    head: Option<usize>,
    /// A `<link>` to a style sheet: CSS that isn't in the page.
    links: bool,
    /// A `<link>` to a style sheet Chrome may apply in print
    /// ([`never_printed`]): CSS that isn't in the page and may matter there.
    printed_links: bool,
    /// An alternate style sheet's `<link>` that Chrome leaves out unless the
    /// page names a style sheet set ([`names_a_set`]).
    alternates: bool,
    /// Something names a style sheet set: a `title` on a `<style>` or on a
    /// `<link>` that isn't an alternate, or a `Default-Style` `<meta>`.
    sets: bool,
    smil: bool,
    /// A table part has an attribute that may give its cells a border.
    table_attributes: bool,
    /// `<style>` elements, in any namespace and in templates: a printer reads
    /// them all, and Chrome some.
    styles: Vec<usize>,
    /// Elements with a `style` attribute.
    styled: Vec<usize>,
    /// Elements that may have a border of the user agent's, or an attribute's.
    bordered: Vec<usize>,
    /// `width` and `height` values of outermost `<svg>` elements, each once,
    /// in document order.
    sizes: Vec<(&'static str, String)>,
    pres: Vec<Pre>,
    /// HTML `<style>` elements with a `media` attribute. (A `<link>` to a
    /// style sheet is CSS that wasn't read: with one, nothing is rewritten.)
    media: Vec<usize>,
}

fn is_svg(e: &Element) -> bool {
    e.name.ns == ns!(svg)
}

fn html_named(e: &Element, names: &[&str]) -> bool {
    e.name.ns == ns!(html) && names.contains(&e.local())
}

/// Whether an attribute is one that styles nothing: on `names`, or a name no
/// browser gives a meaning (`data-…`, `aria-…`, and what frameworks write:
/// `x-data`, `v-if`, `@click`, `:class`, `hx-get`). HTML's own hyphenated
/// attributes are the two listed.
fn plain_attribute(name: &str, names: &[&str]) -> bool {
    names.contains(&name)
        || name.contains([':', '@', '.'])
        || (name.contains('-') && !matches!(name, "http-equiv" | "accept-charset"))
}

fn plain_attributes(e: &Element, names: &[&str]) -> bool {
    e.attrs
        .iter()
        .all(|a| a.name.ns == ns!() && plain_attribute(a.name.local.as_ref(), names))
}

/// Whether Chrome may run a script for an attribute when it loads the page:
/// an event handler (a name that starts with `on`, in any case and any
/// namespace: more than HTML and SVG define, which costs nothing), a
/// `srcdoc`, whose document may hold scripts, or a `javascript:` URL in any
/// attribute (which attributes hold URLs differs by element and namespace).
fn runs_script(a: &html5ever::Attribute) -> bool {
    let name = a.name.local.as_ref();
    name.get(..2)
        .is_some_and(|on| on.eq_ignore_ascii_case("on"))
        || name.eq_ignore_ascii_case("srcdoc")
        || javascript_url(&a.value)
}

/// Whether `value` is a `javascript:` URL as the URL parser reads it: with
/// the C0 controls and spaces at either end stripped, every tab and newline
/// removed, and the scheme in any case. So ` JAVASCRIPT:x` and `java\tscript:x`
/// are, and `javascript` alone isn't.
fn javascript_url(value: &str) -> bool {
    let mut rest = value
        .trim_start_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'));
    "javascript:"
        .chars()
        .all(|wanted| rest.next().is_some_and(|c| c.eq_ignore_ascii_case(&wanted)))
}

/// Whether Chromium may run a script while it loads and prints the page
/// `tree` (a printer's parse of the page as it came, so the markup in a
/// `<noscript>` counts too): a `<script>` other than an island's, an event
/// handler a person's input doesn't fire, a `srcdoc`, a `javascript:` URL,
/// or a frame's document, which may reach the page from the same origin.
/// More than Chromium runs, never less (Q-PKG-14: such a page may have
/// moved its `<base>`).
pub(crate) fn may_run_script(tree: &Tree) -> bool {
    tree.nodes.iter().any(|node| {
        let Data::Element(e) = &node.data else {
            return false;
        };
        (e.local().eq_ignore_ascii_case("script")
            && !(e.is_html("script") && e.attr("type").is_some_and(is_island_type)))
            || e.attrs
                .iter()
                .any(|a| runs_script(a) && !links::on_input(a))
            || loads_document(e)
            || e.is_html("frame")
    })
}

/// Whether `e` loads a document of its own from a URL, whose scripts may reach
/// this one when it is served from the same origin: an `<iframe>`, `<object>`
/// or `<embed>` with a `src` or `data`. (A `srcdoc` is a script already.)
fn loads_document(e: &Element) -> bool {
    html_named(e, &["iframe", "object", "embed"])
        && e.attrs
            .iter()
            .any(|a| matches!(a.name.local.as_ref(), "src" | "data"))
}

/// The text of the `<style>` at `id` as Chrome applies it: its own text
/// children, together. None of the text in an element under it, which the
/// pass leaves alone anyway (assumption 1).
fn own_text(tree: &Tree, id: usize) -> Cow<'_, str> {
    let mut texts =
        tree.nodes[id]
            .children
            .iter()
            .filter_map(|&child| match &tree.nodes[child].data {
                Data::Text(t) => Some(t.as_str()),
                _ => None,
            });
    // One text, as nearly always: read where it is (Q-PKG-13).
    match (texts.next(), texts.clone().next()) {
        (None, _) => Cow::Borrowed(""),
        (Some(only), None) => Cow::Borrowed(only),
        (Some(first), Some(_)) => {
            let mut text = first.to_owned();
            texts.for_each(|t| text.push_str(t));
            Cow::Owned(text)
        }
    }
}

/// Whether `c` is laid out right to left, or steers what is: Hebrew, Arabic
/// and the other right-to-left scripts, and the bidi controls.
fn right_to_left(c: char) -> bool {
    matches!(
        c,
        '\u{590}'..='\u{8ff}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}'
            | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}'
    )
}

/// The newline ending `pre`, if the tree has nothing against dropping it:
/// assumptions 15, 16 and 17, as far as they are the tree's.
fn pre_newline(tree: &Tree, pre: usize, work: &mut Work<'_>) -> Result<Option<Pre>, Stop> {
    let mut path = vec![pre];
    let mut at = pre;
    let text = loop {
        work.step(1)?;
        if !tree
            .element(at)
            .is_some_and(|e| plain_attributes(e, PATH_ATTRIBUTES))
        {
            return Ok(None);
        }
        let last = tree.nodes[at]
            .children
            .iter()
            .rev()
            .copied()
            .find(|&c| !matches!(tree.nodes[c].data, Data::Comment));
        let Some(last) = last else {
            return Ok(None);
        };
        match &tree.nodes[last].data {
            Data::Text(_) => break last,
            Data::Element(e) if html_named(e, PLAIN_INLINE) => {
                path.push(last);
                at = last;
            }
            _ => return Ok(None),
        }
    };
    let Data::Text(content) = &tree.nodes[text].data else {
        return Ok(None);
    };
    let mut end = content.chars().rev();
    if end.next() != Some('\n') || !end.next().is_some_and(visible) {
        return Ok(None);
    }
    // Everything the `<pre>` holds is in its lines.
    let mut stack = vec![pre];
    while let Some(id) = stack.pop() {
        let node = &tree.nodes[id];
        if let Data::Text(t) = &node.data {
            work.step(1 + t.len() as u64 / 64)?;
            if t.chars().any(right_to_left) {
                return Ok(None);
            }
        }
        work.step(1)?;
        stack.extend(node.children.iter().copied());
    }
    Ok(Some(Pre { path, text }))
}

/// What a node is in, for the walk.
#[derive(Clone, Copy, Default)]
struct Around {
    /// An HTML `<template>`: nothing here is rendered by Chrome.
    inert: bool,
    /// An `<svg>`.
    svg: bool,
    /// An element with a `dir` that isn't `ltr`.
    directed: bool,
}

/// Walks the tree. `None` if it holds something the pass doesn't know
/// (assumptions 1 and 2): then nothing is rewritten.
fn facts(tree: &Tree, work: &mut Work<'_>) -> Result<Option<Facts>, Stop> {
    let mut facts = Facts {
        head: head_of(tree),
        ..Facts::default()
    };
    // `<bdi>` and `<bdo>` set a direction with no attribute.
    let mut bidi = false;
    let mut pres = Vec::new();
    // The sizes collected so far, to look one up in a few steps.
    let mut seen = BTreeSet::new();
    let mut stack = vec![(0, Around::default())];
    while let Some((id, around)) = stack.pop() {
        work.step(1)?;
        let node = &tree.nodes[id];
        let mut inside = around;
        if let Some(e) = tree.element(id) {
            let local = e.local();
            let html_element = e.name.ns == ns!(html);
            let values: u64 = e.attrs.iter().map(|a| a.value.len() as u64 / 64).sum();
            work.step((e.attrs.len() as u64).saturating_add(values))?;
            let known = if html_element {
                KNOWN_HTML.contains(&local) || local.contains('-')
            } else {
                !local.eq_ignore_ascii_case("annotation-xml")
            };
            let shadow = e.is_html("template")
                && e.attrs
                    .iter()
                    .any(|a| a.name.local.starts_with("shadowroot"));
            // Assumption 2: anything Chrome runs when it prints.
            let script = (local.eq_ignore_ascii_case("script")
                && !(e.is_html("script") && e.attr("type").is_some_and(is_island_type)))
                || e.attrs.iter().any(runs_script)
                || loads_document(e);
            // Assumption 1: a sheet with more in it than its own text.
            let split_sheet = local == "style"
                && node
                    .children
                    .iter()
                    .any(|&c| !matches!(tree.nodes[c].data, Data::Text(_)));
            if !known || shadow || script || split_sheet {
                return Ok(None);
            }
            inside.inert |= e.is_html("template");
            inside.directed |= e
                .attr("dir")
                .is_some_and(|d| !d.eq_ignore_ascii_case("ltr"));
            bidi |= html_named(e, &["bdi", "bdo"]);
            if local.eq_ignore_ascii_case("link")
                && e.attr("rel")
                    .is_some_and(|r| r.to_ascii_lowercase().contains("stylesheet"))
            {
                facts.links = true;
                match never_printed(e, around.inert, work)? {
                    Some(Never::Always) => {}
                    Some(Never::Alternate) => facts.alternates = true,
                    None => facts.printed_links = true,
                }
            }
            facts.sets |= names_a_set(e);
            facts.smil |= SMIL.iter().any(|s| local.eq_ignore_ascii_case(s));
            if e.attr("style").is_some() {
                facts.styled.push(id);
            }
            if local == "style" {
                facts.styles.push(id);
            }
            if e.is_html("style") && e.attr("media").is_some() {
                facts.media.push(id);
            }
            let plain = plain_attributes(e, PLAIN_ATTRIBUTES);
            facts.table_attributes |= html_named(e, TABLE_PARTS) && !plain;
            let borderless =
                html_element && plain && (BORDERLESS.contains(&local) || local.contains('-'));
            if !borderless {
                facts.bordered.push(id);
            }
            if e.is_html("pre") && !around.inert && !inside.directed {
                pres.push(id);
            }
            let svg = is_svg(e) && local == "svg";
            // One the added rule can match: in no other `<svg>`, and rendered.
            // Past one more size than the sheet may hold, there is no sheet,
            // and nothing more to collect.
            if svg && !around.svg && !around.inert && facts.sizes.len() <= MAX_RULES {
                for name in ["width", "height"] {
                    let value = e
                        .attrs
                        .iter()
                        .find(|a| a.name.ns == ns!() && a.name.local.as_ref() == name);
                    if let Some(a) = value
                        && svg_length(&a.value).is_some()
                        && seen.insert((name, a.value.to_string()))
                    {
                        facts.sizes.push((name, a.value.to_string()));
                    }
                }
            }
            inside.svg |= svg;
        }
        stack.extend(node.children.iter().rev().map(|&c| (c, inside)));
    }
    if !bidi {
        for pre in pres {
            facts.pres.extend(pre_newline(tree, pre, work)?);
        }
    }
    // An alternate sheet applies once a set it is in is chosen.
    facts.printed_links |= facts.alternates && facts.sets;
    Ok(Some(facts))
}

/// Why a `<link>` to a style sheet never applies when Chrome prints.
enum Never {
    /// Whatever the rest of the page says.
    Always,
    /// It is an alternate style sheet: unless the page names a set.
    Alternate,
}

/// Whether Chrome never applies the style sheet the `<link>` `e` names when
/// it prints, and why. Measured in Chromium 153 (Q-PKG-08), it doesn't:
///
/// - in a `<template>` (`inert`): template content isn't in the document;
/// - with a `disabled` attribute, whatever its value (`disabled=false` too);
/// - without the token `stylesheet` in its `rel` (`stylesheets`);
/// - with a `type` on [`NOT_CSS_TYPES`], exactly as written: each measured
///   (`text/css` in any case, with parameters, or with ASCII whitespace and
///   U+000B around it applies, and so does an empty or blank `type`; any
///   other value is taken to apply too);
/// - with a `media` that resolves to `not all` for every query ([`media`]:
///   `screen`, `only screen and (min-width: 1px)`, `not all`);
/// - with the token `alternate` in its `rel`, titled or not, unless a set
///   may be named ([`names_a_set`]): an alternate sheet whose title is an
///   HTML or SVG `<style>`'s or a preferred `<link>`'s, or a `Default-Style`
///   `<meta>`'s, applies.
///
/// `None` for any other, and for a `<link>` that isn't HTML.
fn never_printed(e: &Element, inert: bool, work: &mut Work<'_>) -> Result<Option<Never>, Stop> {
    if !e.is_html("link") {
        return Ok(None);
    }
    if inert || e.attr("disabled").is_some() {
        return Ok(Some(Never::Always));
    }
    let rel = e.attr("rel").unwrap_or("").to_ascii_lowercase();
    let tokens: Vec<&str> = rel.split_ascii_whitespace().collect();
    if !tokens.contains(&"stylesheet") {
        return Ok(Some(Never::Always));
    }
    if e.attr("type").is_some_and(|t| NOT_CSS_TYPES.contains(&t)) {
        return Ok(Some(Never::Always));
    }
    if let Some(value) = e.attr("media") {
        let resolved = media::resolve_list(value, work)?;
        if media::never(resolved.as_deref().unwrap_or(value)) {
            return Ok(Some(Never::Always));
        }
    }
    Ok(tokens.contains(&"alternate").then_some(Never::Alternate))
}

/// The `type` values of a `<link>` Chromium 153 doesn't load as a style
/// sheet, each measured as written (Q-PKG-08, probe6). Only these count.
const NOT_CSS_TYPES: &[&str] = &[
    "text/plain",
    "TEXT/PLAIN",
    "text/xsl",
    "text/html",
    "text/javascript",
    "application/json",
    "text/less",
    "text/scss",
    "x",
];

/// Whether `e` may name a style sheet set Chrome then applies an alternate
/// style sheet of (HTML, "the link element"; CSSOM, "style sheet sets"),
/// taken wide: a `title` on a `<style>` in any namespace (an SVG one names
/// a set, measured; MathML, in a `<template>` or empty didn't, and count
/// all the same), a `title` on any `<link>` but an HTML alternate one, and
/// any `<meta>` in any namespace whose `http-equiv`, without its whitespace
/// and in any case, holds `default-style` (in `<body>` and in an `<svg>` it
/// picks a set, measured).
fn names_a_set(e: &Element) -> bool {
    let local = e.local();
    let titled = e.attr("title").is_some();
    if local.eq_ignore_ascii_case("style") {
        return titled;
    }
    if local.eq_ignore_ascii_case("link") {
        let alternate = e.is_html("link")
            && e.attr("rel").is_some_and(|r| {
                r.to_ascii_lowercase()
                    .split_ascii_whitespace()
                    .any(|t| t == "alternate")
            });
        return titled && !alternate;
    }
    local.eq_ignore_ascii_case("meta")
        && e.attrs.iter().any(|a| {
            a.name.local.as_ref().eq_ignore_ascii_case("http-equiv") && {
                let squeezed: String = a
                    .value
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect::<String>()
                    .to_ascii_lowercase();
                squeezed.contains("default-style")
            }
        })
}

/// The CSS length that says what the SVG length `value` says, for the plain
/// forms: digits, a fraction, and an absolute unit or none (user units, which
/// are pixels). Anything else is left to the printer.
fn svg_length(value: &str) -> Option<String> {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let whole = digits(value);
    if !(1..=7).contains(&whole) {
        return None;
    }
    let mut end = whole;
    if value[end..].starts_with('.') {
        let fraction = digits(&value[end + 1..]);
        if !(1..=4).contains(&fraction) {
            return None;
        }
        end += 1 + fraction;
    }
    let unit = &value[end..];
    if unit.is_empty() {
        return Some(format!("{value}px"));
    }
    ABSOLUTE_UNITS.contains(&unit).then(|| value.to_owned())
}

/// A value's tokens, as far as a border or a `display` needs them.
#[derive(Debug, PartialEq, Eq)]
enum Word {
    /// In lower case.
    Ident(String),
    /// A hash of hex digits, or `rgb()` or `hsl()` of plain numbers, written
    /// from its own tokens.
    Colour(String),
    /// A number or a length.
    Size,
    /// `!`, as in `!important`.
    Bang,
    Other,
}

/// `#` and the 3, 4, 6 or 8 hex digits of a colour, from the token's value.
fn hash_colour(digits: &str) -> Word {
    if matches!(digits.len(), 3 | 4 | 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        Word::Colour(format!("#{digits}"))
    } else {
        Word::Other
    }
}

/// The words of a declaration's value.
fn words(value: &str) -> Vec<Word> {
    let mut input = ParserInput::new(value);
    let mut p = Parser::new(&mut input);
    let mut all = Vec::new();
    while let Ok(token) = p.next() {
        let word = match token.clone() {
            Token::Ident(name) => Word::Ident(name.to_ascii_lowercase()),
            Token::Hash(digits) | Token::IDHash(digits) => hash_colour(&digits),
            Token::Number { .. } | Token::Dimension { .. } => Word::Size,
            Token::Delim('!') => Word::Bang,
            Token::Function(name)
                if ["rgb", "rgba", "hsl", "hsla"]
                    .iter()
                    .any(|f| name.eq_ignore_ascii_case(f)) =>
            {
                let name = name.to_ascii_lowercase();
                // Only numbers, percentages, commas and a slash, each written
                // back as its own text.
                let inner: Result<Option<String>, cssparser::ParseError<'_, ()>> = p
                    .parse_nested_block(|p| {
                        let mut text = String::new();
                        loop {
                            let start = p.position();
                            let Ok(token) = p.next() else {
                                break;
                            };
                            let plain =
                                matches!(token, Token::Number { .. } | Token::Percentage { .. });
                            let mark = match token {
                                Token::Comma => Some(","),
                                Token::Delim('/') => Some("/"),
                                _ => None,
                            };
                            let own = p.slice_from(start).trim();
                            let digits = own
                                .bytes()
                                .all(|b| b.is_ascii_digit() || b"+-.%".contains(&b));
                            match mark {
                                Some(mark) => text.push_str(mark),
                                None if plain && digits && !own.is_empty() => {
                                    if text.ends_with(|c: char| c.is_ascii_digit() || c == '%') {
                                        text.push(' ');
                                    }
                                    text.push_str(own);
                                }
                                None => return Ok(None),
                            }
                        }
                        Ok(Some(text))
                    });
                match inner {
                    Ok(Some(text)) => Word::Colour(format!("{name}({text})")),
                    _ => Word::Other,
                }
            }
            _ => Word::Other,
        };
        all.push(word);
        if all.len() > 8 {
            return vec![Word::Other];
        }
    }
    all
}

/// The keyword `value` is, if it is one, `!important` aside.
fn one_ident(value: &str) -> Option<String> {
    let mut all = words(value);
    if all.len() == 3 && all[1] == Word::Bang && all[2] == Word::Ident("important".into()) {
        all.truncate(1);
    }
    match (all.pop(), all.is_empty()) {
        (Some(Word::Ident(name)), true) => Some(name),
        _ => None,
    }
}

/// What a rule that declares `display` or `all` says, read once.
struct Display {
    /// Its index in [`Rules::rules`].
    rule: usize,
    /// It declares no `all`, and every `display` it declares is on
    /// [`BLOCK_DISPLAYS`].
    block: bool,
    /// The same with [`PATH_DISPLAYS`].
    path: bool,
    /// It declares `all` or a `display` with a value other than `none` or
    /// `revert`: one that may match `<head>` or a `<style>` shows it.
    shows: bool,
}

/// What one look at every declaration of the page finds.
#[derive(Default)]
struct Sheet {
    /// Rules that declare `display` or `all`.
    display: Vec<Display>,
    /// Rules that declare `content` or `all` for an `::after`, or for a
    /// pseudo-element the reader doesn't know.
    after: Vec<usize>,
    /// Every property is on [`NEWLINE_PROPERTIES`], `white-space` with a value
    /// on [`WHITE_SPACES`]: assumption 18.
    measured: bool,
    /// Every property with `border` in its name is on [`BORDER_PROPERTIES`],
    /// none says `inherit` or `revert`, and nothing declares `all`:
    /// assumptions 11 and 13.
    borders: bool,
}

fn sheet(rules: &Rules, work: &mut Work<'_>) -> Result<Sheet, Stop> {
    let mut sheet = Sheet {
        measured: !rules.unmeasured,
        borders: !rules.flags.revert_layer,
        ..Sheet::default()
    };
    for (index, rule) in rules.rules.iter().enumerate() {
        work.step(1 + rule.decls.len() as u64)?;
        let (mut display, mut content) = (false, false);
        let mut said = Display {
            rule: index,
            block: true,
            path: true,
            shows: false,
        };
        for decl in &rule.decls {
            let name = decl.name.as_str();
            let value = rules.value(rule, decl);
            display |= matches!(name, "display" | "all");
            content |= matches!(name, "content" | "all");
            let custom = name.starts_with("--");
            if !custom && NEWLINE_PROPERTIES.binary_search(&name).is_err() {
                sheet.measured = false;
            }
            let read = matches!(name, "white-space" | "display" | "all")
                || (!custom && name.contains("border"));
            if read {
                work.step(value.len() as u64 / 64)?;
            }
            if name == "white-space"
                && !one_ident(value).is_some_and(|v| WHITE_SPACES.contains(&v.as_str()))
            {
                sheet.measured = false;
            }
            // `revert` gives the user agent's value, which for `<head>` and
            // `<style>` is `display: none` (Chromium 153, measured: `all:
            // revert` and `display: revert` on both, `!important` and in
            // layers too, print neither).
            if name == "all" {
                sheet.borders = false;
                (said.block, said.path) = (false, false);
                said.shows |= one_ident(value).as_deref() != Some("revert");
            }
            if name == "display" {
                let keyword = one_ident(value);
                let on = |list: &[&str]| keyword.as_deref().is_some_and(|v| list.contains(&v));
                said.block &= on(BLOCK_DISPLAYS);
                said.path &= on(PATH_DISPLAYS);
                said.shows |= !matches!(keyword.as_deref(), Some("none" | "revert"));
            }
            if !custom && name.contains("border") {
                let handed_on = || {
                    words(value).iter().any(|w| {
                        matches!(w, Word::Ident(v) if matches!(v.as_str(), "inherit" | "revert"))
                    })
                };
                if !BORDER_PROPERTIES.contains(&name) || handed_on() {
                    sheet.borders = false;
                }
            }
        }
        if display {
            sheet.display.push(said);
        }
        if content && rule.subjects.iter().any(|s| s.after) {
            sheet.after.push(index);
        }
    }
    Ok(sheet)
}

/// The elements Chromium's encoding prescan stays in `<head>` on: past any of
/// them it reads on to a `<meta>` that declares the encoding whatever its
/// offset; past any other start tag, only within its first 1,024 bytes.
/// Measured in Chromium 153 (Q-PKG-10), a page served as `text/html` with no
/// charset and the `<meta>` at byte 1,250 after each.
const PRESCAN_HEAD: [&str; 8] = [
    "title", "base", "meta", "link", "style", "script", "noscript", "object",
];

/// Bytes of a page Chromium 153's encoding detector reads when nothing
/// declares the encoding, from a file or served without a charset (measured,
/// Q-PKG-10: the same Japanese text decodes as UTF-8 when it ends before this
/// offset and as windows-1252 when it starts after it).
const DETECTOR_BYTES: usize = 262_144;
/// A page this long or shorter is read by the detector to its end, with room
/// to spare at the end of what it reads.
const DETECTOR_WHOLE: usize = DETECTOR_BYTES - 4_096;
/// Non-ASCII bytes in what the detector reads from which it decides the same
/// wherever they move (measured: a few bytes near the end of what it reads
/// gave UTF-8, windows-874 or ISO-8859-6 by where they were).
const DETECTOR_SAMPLE: usize = 1_024;

/// How a browser that isn't told a page's encoding finds it (assumption 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Charset {
    /// A `<meta>` declares it in `<head>`, after nothing but [`PRESCAN_HEAD`]
    /// elements: Chromium's prescan reads to it wherever it is.
    Declared,
    /// A `<meta>` declares it only after something else: the prescan finds it
    /// only within the page's first 1,024 bytes.
    Late,
    /// Nothing declares it: a browser decodes by its default or its detector.
    Undeclared,
}

/// The encoding a `<meta>` declares as a browser's prescan takes it (HTML,
/// "prescan a byte stream to determine its encoding"): its `charset`
/// attribute if it has one, else, with `http-equiv` exactly `content-type`
/// in any case (not trimmed), what "extracting a character encoding from a
/// meta element" finds in `content`; then the label as the Encoding Standard
/// reads it. `None` for a meta the prescan skips: an empty or unknown label
/// (`cp932`, `utf-7`), ` content-type`, `charset` with no `=`. Measured in
/// Chromium 153 (Q-PKG-10): 34 labels and 18 forms of `http-equiv` and
/// `content` decide as this says, the `utf-16` labels as UTF-8 and
/// `x-user-defined` as windows-1252, as the prescan's own rules say.
fn meta_charset(e: &Element) -> Option<&'static Encoding> {
    if !e.is_html("meta") {
        return None;
    }
    let label = match e.attr("charset") {
        Some(label) => label,
        None => {
            if !e
                .attr("http-equiv")
                .is_some_and(|h| h.eq_ignore_ascii_case("content-type"))
            {
                return None;
            }
            extract_charset(e.attr("content")?)?
        }
    };
    Encoding::for_label(label.as_bytes())
}

/// HTML, "extracting a character encoding from a meta element": the value
/// after the first `charset` that is followed, past whitespace, by `=`.
fn extract_charset(content: &str) -> Option<&str> {
    let bytes = content.as_bytes();
    let space = |b: u8| matches!(b, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ');
    let skip = |mut at: usize| {
        while bytes.get(at).copied().is_some_and(space) {
            at += 1;
        }
        at
    };
    let mut at = 0;
    loop {
        let found = bytes
            .get(at..)?
            .windows(7)
            .position(|w| w.eq_ignore_ascii_case(b"charset"))?;
        at = skip(at + found + 7);
        if bytes.get(at) != Some(&b'=') {
            continue;
        }
        at = skip(at + 1);
        return match *bytes.get(at)? {
            quote @ (b'"' | b'\'') => {
                let len = bytes[at + 1..].iter().position(|&b| b == quote)?;
                content.get(at + 1..at + 1 + len)
            }
            _ => {
                let len = bytes[at..]
                    .iter()
                    .position(|&b| space(b) || b == b';')
                    .unwrap_or(bytes.len() - at);
                content.get(at..at + len)
            }
        };
    }
}

/// Whether `e` might be taken for a declaration by a reader looser than the
/// prescan: any `charset`, or an `http-equiv` with "charset" in `content`.
/// Used only to refuse.
fn may_declare_charset(e: &Element) -> bool {
    e.is_html("meta")
        && (e.attr("charset").is_some()
            || e.attr("http-equiv").is_some()
                && e.attr("content")
                    .is_some_and(|c| c.to_ascii_lowercase().contains("charset")))
}

/// Where the page declares its encoding, as Chromium's prescan reads it. A
/// `<meta>` in `<head>` the prescan skips is skipped here too; one anywhere
/// else that might declare an encoding makes the page [`Charset::Late`].
pub(super) fn charset(tree: &Tree) -> Charset {
    let head = head_of(tree);
    let mut in_head = true;
    for &child in head.map_or(&[][..], |h| &tree.nodes[h].children) {
        let Some(e) = tree.element(child) else {
            continue;
        };
        if meta_charset(e).is_some() {
            return if in_head {
                Charset::Declared
            } else {
                Charset::Late
            };
        }
        in_head &= PRESCAN_HEAD.iter().any(|name| e.is_html(name));
    }
    let elsewhere = |m: usize| tree.nodes[m].parent != head || head.is_none();
    if tree
        .elements_named("meta")
        .into_iter()
        .filter(|&m| elsewhere(m))
        .any(|m| tree.element(m).is_some_and(may_declare_charset))
    {
        Charset::Late
    } else {
        Charset::Undeclared
    }
}

/// The encoding the page declares where Chromium's prescan finds it wherever
/// the page is ([`Charset::Declared`]), as the prescan takes the label (the
/// UTF-16 labels as UTF-8, `x-user-defined` as windows-1252), or `None`.
pub(crate) fn declared_encoding(tree: &Tree) -> Option<&'static Encoding> {
    if charset(tree) != Charset::Declared {
        return None;
    }
    let head = head_of(tree)?;
    let encoding = tree.nodes[head]
        .children
        .iter()
        .find_map(|&c| tree.element(c).and_then(meta_charset))?;
    Some(
        if encoding == encoding_rs::UTF_16LE || encoding == encoding_rs::UTF_16BE {
            encoding_rs::UTF_8
        } else if encoding == encoding_rs::X_USER_DEFINED {
            encoding_rs::WINDOWS_1252
        } else {
            encoding
        },
    )
}

/// Whether Chromium's encoding detector, which decides for a page nothing
/// declares the encoding of, reads `written` as UTF-8 where it reads `plain`
/// so (assumption 7): both short enough to be read to their end, and either
/// both or neither with a non-ASCII byte, or the [`DETECTOR_BYTES`] it reads
/// of each holding no non-ASCII byte, or at least [`DETECTOR_SAMPLE`] of
/// them, in both.
pub(super) fn detected_alike(plain: &str, written: &str) -> bool {
    let wide = |s: &str| !s.is_ascii();
    if plain.len() <= DETECTOR_WHOLE
        && written.len() <= DETECTOR_WHOLE
        && wide(plain) == wide(written)
    {
        return true;
    }
    let read = |s: &str| {
        s.as_bytes()
            .iter()
            .take(DETECTOR_BYTES)
            .filter(|&&b| b >= 0x80)
            .count()
    };
    let (a, b) = (read(plain), read(written));
    (a == 0 && b == 0) || (a >= DETECTOR_SAMPLE && b >= DETECTOR_SAMPLE)
}

/// The document's `<head>`: the `<head>` child of its `<html>`.
fn head_of(tree: &Tree) -> Option<usize> {
    let html = tree.nodes[0]
        .children
        .iter()
        .copied()
        .find(|&c| tree.element(c).is_some_and(|e| e.is_html("html")))?;
    tree.nodes[html]
        .children
        .iter()
        .copied()
        .find(|&c| tree.element(c).is_some_and(|e| e.is_html("head")))
}

/// Where the new `<style>` goes, if the page's CSS can't see one: `<head>` and
/// the index among its children, after the leading `<meta>`, `<title>` and
/// `<base>` elements, so after a `<meta>` among them that declares the
/// encoding. Assumption 6; assumption 7 is checked on the whole output
/// ([`charset`], [`detected_alike`]).
fn carrier(
    tree: &Tree,
    facts: &Facts,
    rules: &Rules,
    sheet: &Sheet,
    work: &mut Work<'_>,
) -> Result<Option<(usize, usize)>, Stop> {
    let none = Ok(None);
    let Some(head) = facts.head else {
        return none;
    };
    let Some(element) = tree.element(head) else {
        return none;
    };
    if rules.flags.has || rules.flags.unknown_pseudo_class {
        return none;
    }
    let children = &tree.nodes[head].children;
    work.step(children.len() as u64)?;
    if !children.iter().any(|&c| tree.element(c).is_some()) {
        return none;
    }
    let at = children
        .iter()
        .position(|&c| {
            tree.element(c)
                .is_some_and(|e| !["meta", "title", "base"].iter().any(|n| e.is_html(n)))
        })
        .unwrap_or(children.len());
    for display in sheet.display.iter().filter(|d| d.shows) {
        let rule = &rules.rules[display.rule];
        work.step(rule.cost(element))?;
        if rule.may_match(head, element) {
            return none;
        }
    }
    Ok(Some((head, at)))
}

/// The rules that size outermost `<svg>` elements as their attributes do.
fn svg_sizes(facts: &Facts) -> Vec<String> {
    if facts.smil {
        return Vec::new();
    }
    facts
        .sizes
        .iter()
        .filter_map(|(name, value)| {
            let length = svg_length(value)?;
            Some(format!(
                "s|svg[{name}=\"{value}\"]:not(s|svg *){{{name}:{length}}}"
            ))
        })
        .collect()
}

/// What a declaration does to the colour of the one side it is for.
#[derive(Debug, PartialEq, Eq)]
enum Side {
    /// The side doesn't paint by it, or keeps its colour.
    Unpainted,
    /// It paints in this colour.
    Colour(String),
    /// It can't be told here.
    Unknown,
}

fn is_border_style(name: &str) -> Option<bool> {
    match name {
        "none" | "hidden" => Some(false),
        "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => {
            Some(true)
        }
        _ => None,
    }
}

fn is_wide_keyword(name: &str) -> bool {
    matches!(
        name,
        "initial" | "inherit" | "unset" | "revert" | "revert-layer"
    )
}

/// A colour keyword as far as can be told here: an identifier that is nothing
/// else. If it is no colour either, Chrome drops the declaration and the copy.
fn colour_name(name: &str) -> bool {
    !is_wide_keyword(name)
        && is_border_style(name).is_none()
        && !matches!(name, "thin" | "medium" | "thick" | "important")
        && name.bytes().all(|b| b.is_ascii_alphabetic())
}

/// Reads `border-bottom: 1px solid #ccc` and the like.
fn side_shorthand(value: &str) -> Side {
    let all = words(value);
    if let [Word::Ident(name)] = all.as_slice()
        && matches!(name.as_str(), "initial" | "unset")
    {
        return Side::Unpainted;
    }
    let (mut paints, mut colour) = (false, None);
    for word in all {
        match word {
            Word::Size => {}
            Word::Ident(name) if matches!(name.as_str(), "thin" | "medium" | "thick") => {}
            Word::Ident(name) => match is_border_style(&name) {
                Some(style) => paints = style,
                None if colour.is_none() && colour_name(&name) => colour = Some(name),
                None => return Side::Unknown,
            },
            Word::Colour(text) if colour.is_none() => colour = Some(text),
            _ => return Side::Unknown,
        }
    }
    if !paints {
        return Side::Unpainted;
    }
    Side::Colour(colour.unwrap_or_else(|| "currentcolor".to_owned()))
}

/// Reads `border-bottom-color: #ccc`.
fn side_colour(value: &str) -> Side {
    match words(value).as_slice() {
        [Word::Colour(text)] => Side::Colour(text.clone()),
        [Word::Ident(name)] if matches!(name.as_str(), "initial" | "unset") => {
            Side::Colour("currentcolor".to_owned())
        }
        [Word::Ident(name)] if colour_name(name) => Side::Colour(name.clone()),
        _ => Side::Unknown,
    }
}

/// Whether a selector can be written into the added sheet as it is: nothing
/// that means something else there (a namespace prefix, a nesting selector),
/// or that a printer or a parser would read differently from Chrome
/// (assumption 8), and no comment.
fn copyable(selector: &str) -> bool {
    !selector.is_empty()
        && !selector.contains("/*")
        && selector
            .bytes()
            .all(|b| b == b' ' || b.is_ascii_graphic() && !b"&<\\|@{};".contains(&b))
}

/// `selector` with each run of white space as one space, which is what a line
/// break in a selector list means. `None` if it holds a string, where white
/// space is itself.
fn on_one_line(selector: &str) -> Option<String> {
    if selector.contains(['"', '\'']) && selector.contains(['\n', '\t', '\r', '\u{c}']) {
        return None;
    }
    Some(
        selector
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Whether the `<style>` at `node` applies as written, in print as on screen.
fn applies_everywhere(tree: &Tree, node: usize) -> bool {
    tree.element(node).is_some_and(|e| {
        e.attr("media").is_none()
            && e.attr("title").is_none()
            && e.attr("type")
                .is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("text/css"))
    })
}

/// The rules that give a one-sided border's colour to `border-top-color`, or
/// none if the page's borders can't all be read: assumptions 11 to 14.
fn border_colours(
    tree: &Tree,
    facts: &Facts,
    rules: &Rules,
    sheet: &Sheet,
    work: &mut Work<'_>,
) -> Result<Vec<String>, Stop> {
    const SIDES: [&str; 3] = ["border-bottom", "border-left", "border-right"];
    const TOP: [&str; 4] = ["border", "border-top", "border-color", "border-top-color"];
    let none = Ok(Vec::new());
    if !sheet.borders || facts.table_attributes {
        return none;
    }
    let mut copies = Vec::new();
    let mut bytes = 0;
    for rule in &rules.rules {
        work.step(1 + rule.decls.len() as u64)?;
        let mut colours = Vec::new();
        for decl in &rule.decls {
            let name = decl.name.as_str();
            let value = rules.value(rule, decl);
            work.step(value.len() as u64 / 64)?;
            let side = if SIDES.contains(&name) {
                side_shorthand(value)
            } else if SIDES
                .iter()
                .any(|s| name.strip_prefix(s).is_some_and(|rest| rest == "-color"))
            {
                side_colour(value)
            } else {
                continue;
            };
            match side {
                Side::Unpainted => {}
                Side::Unknown => return none,
                // One that may not apply when its rule does can't be copied.
                Side::Colour(_) if decl.conditional => return none,
                Side::Colour(colour) => colours.push(colour),
            }
        }
        if colours.is_empty() {
            continue;
        }
        if !mirrors(tree, facts, rules, rule, work)? {
            return none;
        }
        if rule.decls.iter().any(|d| TOP.contains(&d.name.as_str())) {
            continue;
        }
        let Some(selector) = on_one_line(rules.selector(rule)) else {
            return none;
        };
        for colour in colours {
            let copy = format!("{selector}{{border-top-color:{colour}}}");
            bytes += copy.len();
            copies.push(copy);
        }
        if copies.len() > MAX_RULES || bytes > MAX_SHEET_BYTES {
            return none;
        }
    }
    Ok(copies)
}

/// Whether `rule`, which paints one side, can be copied: a plain rule of a
/// sheet that always applies, whose selector means the same in the added
/// sheet and can't match a pseudo-element or an element that may have a
/// border of the user agent's or an attribute's.
fn mirrors(
    tree: &Tree,
    facts: &Facts,
    rules: &Rules,
    rule: &Rule,
    work: &mut Work<'_>,
) -> Result<bool, Stop> {
    let Origin::Sheet(node) = rule.origin else {
        return Ok(false);
    };
    work.step(1 + rules.selector(rule).len() as u64 / 64)?;
    let readable = rule.plain
        && applies_everywhere(tree, node)
        && on_one_line(rules.selector(rule)).is_some_and(|s| copyable(&s))
        && !rule.subjects.is_empty()
        && rule.subjects.iter().all(|s| !s.any && !s.pseudo_element);
    if !readable {
        return Ok(false);
    }
    for &id in &facts.bordered {
        let Some(element) = tree.element(id) else {
            continue;
        };
        work.step(rule.cost(element))?;
        if rule.may_match(id, element) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a line that ends in `c` has content, whatever the CSS: not white
/// space, not a control, and nothing a font leaves out (default ignorables).
fn visible(c: char) -> bool {
    let ignorable = matches!(
        c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fff8}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}'
    );
    !c.is_whitespace() && !c.is_control() && !ignorable
}

/// The text nodes whose last newline Chrome doesn't render: the end of a
/// `<pre>`, where the page's CSS has nothing against it. Assumptions 16 to 18,
/// as far as they are the CSS's.
fn trailing_newlines(
    tree: &Tree,
    facts: &Facts,
    rules: &Rules,
    sheet: &Sheet,
    work: &mut Work<'_>,
) -> Result<Vec<usize>, Stop> {
    let mut found = Vec::new();
    if !sheet.measured {
        return Ok(found);
    }
    // The rules that would stop a newline where they match: on the `<pre>`,
    // those with a `display` off its list, and on the path, off the path's.
    // A rule whose every `display` is on the list is never held against one.
    work.step(sheet.display.len() as u64)?;
    let off = |on: fn(&Display) -> bool| -> Vec<&Rule> {
        sheet
            .display
            .iter()
            .filter(|d| !on(d))
            .map(|d| &rules.rules[d.rule])
            .collect()
    };
    let (not_block, not_path) = (off(|d| d.block), off(|d| d.path));
    'pre: for pre in &facts.pres {
        for (depth, &id) in pre.path.iter().enumerate() {
            let Some(element) = tree.element(id) else {
                continue 'pre;
            };
            let against = if depth == 0 { &not_block } else { &not_path };
            for rule in against {
                work.step(rule.cost(element))?;
                if rule.may_match(id, element) {
                    continue 'pre;
                }
            }
        }
        for &index in &sheet.after {
            let rule = &rules.rules[index];
            if !matches!(rule.origin, Origin::Sheet(_)) {
                continue;
            }
            for &id in &pre.path {
                let Some(element) = tree.element(id) else {
                    continue 'pre;
                };
                work.step(rule.cost(element))?;
                let behind = |s: &Subject| s.after && s.may_match(element);
                if rule.subjects.iter().any(behind) {
                    continue 'pre;
                }
            }
        }
        found.push(pre.text);
    }
    Ok(found)
}

/// What resolving the page's media for print ([`media`]) would change. It is
/// written only once all of the page's CSS was read (assumption 3).
#[derive(Default)]
struct Media {
    /// Each `<style>` whose text resolves to another, with that text.
    texts: Vec<(usize, String)>,
    /// Each HTML `<style>` whose `media` resolves to another, with that value.
    attributes: Vec<(usize, String)>,
    /// HTML `<style>` elements whose `media` resolves to `not all`.
    never: Vec<usize>,
    /// The page's CSS may read a `media` attribute: in a square bracket, or
    /// in an `attr()`, in a sheet or a `style` attribute (assumption 20).
    reads_attribute: bool,
    /// An `@import` may apply in print, in a sheet that may apply in print
    /// ([`media::imports`]).
    imports: bool,
}

impl Media {
    fn pending(&self) -> bool {
        !self.texts.is_empty() || !self.attributes.is_empty() || !self.never.is_empty()
    }
}

/// Works out [`Media`] for the page: `texts` are its sheets' texts.
fn plan_media(
    tree: &Tree,
    facts: &Facts,
    texts: &[(usize, Cow<'_, str>)],
    work: &mut Work<'_>,
) -> Result<Media, Stop> {
    let mut plan = Media::default();
    let mut importing = Vec::new();
    for (id, css) in texts {
        let resolved = media::resolve_sheet(css, work)?;
        plan.reads_attribute |= resolved.reads_media_attribute;
        if resolved.imports {
            importing.push(*id);
        }
        // Only the sheets Chrome applies, whose element it never renders but
        // by a rule (assumption 21). A MathML `<style>` is neither.
        let applied = tree
            .element(*id)
            .is_some_and(|e| e.is_html("style") || is_svg(e));
        if let Some(text) = resolved.text.filter(|_| applied) {
            plan.texts.push((*id, text));
        }
    }
    for &id in &facts.styled {
        let Some(e) = tree.element(id) else {
            continue;
        };
        for a in e.attrs.iter().filter(|a| a.name.local.as_ref() == "style") {
            plan.reads_attribute |= media::reads_media_attribute(&a.value, work)?;
        }
    }
    for &id in &facts.media {
        let Some(value) = tree.element(id).and_then(|e| e.attr("media")) else {
            continue;
        };
        let resolved = media::resolve_list(value, work)?;
        if media::never(resolved.as_deref().unwrap_or(value)) {
            plan.never.push(id);
        }
        if let Some(resolved) = resolved {
            plan.attributes.push((id, resolved));
        }
    }
    // A sheet whose `media` never matches in print takes its `@import`s out
    // of the cascade with it (measured: `<style media=screen>@import …`).
    plan.imports = importing.iter().any(|id| !plan.never.contains(id));
    Ok(plan)
}

/// Writes `plan` into the tree, now that all of the page's CSS was read, and
/// says whether anything changed. A `<style>`'s text changes only where
/// Chrome can't show it: no rule or `style` attribute that may match the
/// element declares a `display` other than `none`, or `all` (assumption 21).
/// Its `media` changes only where nothing reads the attribute (assumption 20).
fn write_media(
    tree: &mut Tree,
    plan: &mut Media,
    rules: &Rules,
    sheet: &Sheet,
    work: &mut Work<'_>,
) -> Result<bool, Stop> {
    let mut changed = false;
    let hidden = |tree: &Tree, id: usize, work: &mut Work<'_>| -> Result<bool, Stop> {
        let Some(element) = tree.element(id) else {
            return Ok(false);
        };
        for display in sheet.display.iter().filter(|d| d.shows) {
            let rule = &rules.rules[display.rule];
            work.step(rule.cost(element))?;
            if rule.may_match(id, element) {
                return Ok(false);
            }
        }
        Ok(true)
    };
    // Each new text moves into the tree (Q-PKG-13: it was copied).
    for (id, text) in &mut plan.texts {
        if !plan.never.contains(id) && hidden(tree, *id, work)? {
            tree.set_text(*id, std::mem::take(text));
            changed = true;
        }
    }
    // In Chrome a sheet whose media list doesn't match takes no part in the
    // cascade (CSSOM, "media" of a style sheet; HTML, "update a style
    // block"), so what it holds can't matter there but as text; blitz-dom
    // applies every `<style>` whatever its `media`.
    for &id in &plan.never {
        let text = own_text(tree, id);
        work.step(1 + text.len() as u64 / 64)?;
        if !text.is_empty() && text != SILENCED && hidden(tree, id, work)? {
            tree.set_text(id, SILENCED.to_owned());
            changed = true;
        }
    }
    if !plan.reads_attribute {
        for (id, value) in &plan.attributes {
            if let Some(e) = tree.element_mut(*id) {
                for a in e
                    .attrs
                    .iter_mut()
                    .filter(|a| a.name.ns == ns!() && a.name.local.as_ref() == "media")
                {
                    a.value = value.as_str().into();
                }
                changed = true;
            }
        }
    }
    Ok(changed)
}

/// What a sheet that never applies in print holds, for a printer that applies
/// it anyway: a comment, so the element still has text.
const SILENCED: &str = "/* media: not all */";

/// The rule that keeps a printer from spacing ideographs against Latin
/// letters and digits: assumption 22.
const AUTOSPACE: &str = ":root{text-autospace:no-autospace}";

/// Whether `c` is in one of these ranges: U+2E80 to U+9FFF (CJK radicals,
/// CJK symbols and punctuation, kana, Bopomofo, Hangul compatibility jamo,
/// extension A, Yijing hexagrams, unified ideographs), U+F900 to U+FAFF
/// (compatibility ideographs), U+FF00 to U+FFEF (half- and full-width forms),
/// U+1B000 to U+1B16F (kana supplement, extended-A, small kana extension) and
/// U+20000 to U+3FFFF (planes 2 and 3). It covers every character Chromium
/// 153 spaces against a Latin letter under `text-autospace: normal` among
/// those measured (Han, hiragana, the kana supplements, compatibility jamo,
/// extension B), and more: the rule it gates is neutral in Chrome, so a
/// page that gets it needlessly loses nothing.
pub(super) fn wide(c: char) -> bool {
    matches!(
        c,
        '\u{2e80}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff00}'..='\u{ffef}'
            | '\u{1b000}'..='\u{1b16f}'
            | '\u{20000}'..='\u{3ffff}'
    )
}

/// Whether a text node of the page, anywhere (in a `<title>` or a `<style>`
/// too), holds a character [`wide`] says is one.
fn ideographic(tree: &Tree, work: &mut Work<'_>) -> Result<bool, Stop> {
    for node in &tree.nodes {
        if let Data::Text(t) = &node.data {
            work.step(1 + t.len() as u64 / 64)?;
            if t.chars().any(wide) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether a rule or `style` attribute of the page may show one of `styles`
/// (`<style>` elements) when Chrome prints it, so that a change to their text
/// may be seen: assumption 21's test, with every sheet of the page read.
/// `true` too wherever that can't be told: a page whose tree or scripts fail
/// assumptions 1 and 2, CSS that wasn't read to its end or holds an at-rule
/// the reader doesn't know, a `<link>` Chrome may apply in print, or past the
/// pass's step budget. `tree` has passed the printer's screen.
pub(super) fn may_show(tree: &Tree, styles: &[usize], gate: &Gate<'_>) -> Result<bool, Error> {
    let mut work = Work { steps: 0, gate };
    match may_show_within(tree, styles, &mut work) {
        Ok(shows) => Ok(shows),
        Err(Stop::Budget) => Ok(true),
        Err(Stop::Gate(e)) => Err(e),
    }
}

fn may_show_within(tree: &Tree, styles: &[usize], work: &mut Work<'_>) -> Result<bool, Stop> {
    let Some(facts) = facts(tree, work)? else {
        return Ok(true);
    };
    let mut rules = Rules::default();
    let mut read = 0;
    for &id in &facts.styles {
        let css = own_text(tree, id);
        work.step(1 + css.len() as u64 / 64)?;
        rules.read_sheet(id, &css, work.gate).map_err(Stop::Gate)?;
        work.step((rules.tokens() - read) as u64)?;
        read = rules.tokens();
    }
    for &id in &facts.styled {
        let Some(e) = tree.element(id) else {
            continue;
        };
        for a in e.attrs.iter().filter(|a| a.name.local.as_ref() == "style") {
            rules
                .read_attribute(id, &a.value, work.gate)
                .map_err(Stop::Gate)?;
            work.step(1 + (rules.tokens() - read) as u64)?;
            read = rules.tokens();
        }
    }
    rules.settle();
    if rules.unread || rules.flags.unknown_at_rule || facts.printed_links {
        return Ok(true);
    }
    let sheet = sheet(&rules, work)?;
    for &id in styles {
        let Some(element) = tree.element(id) else {
            continue;
        };
        for display in sheet.display.iter().filter(|d| d.shows) {
            let rule = &rules.rules[display.rule];
            work.step(rule.cost(element))?;
            if rule.may_match(id, element) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Rewrites `tree`, the printer's parse of a page that has passed every
/// screen, into its printer-safe form, and says whether anything changed.
/// `ascii` says whether the page's text is all ASCII. See the module docs.
///
/// `Ok(false)` also when the pass gave up at [`MAX_STEPS`]: the tree may then
/// be half rewritten, and isn't to be used. The only errors are the gate's.
pub(super) fn rewrite(tree: &mut Tree, ascii: bool, gate: &Gate<'_>) -> Result<bool, Error> {
    let mut work = Work { steps: 0, gate };
    match rewrite_within(tree, ascii, &mut work) {
        Ok(changed) => Ok(changed),
        Err(Stop::Budget) => Ok(false),
        Err(Stop::Gate(e)) => Err(e),
    }
}

fn rewrite_within(tree: &mut Tree, ascii: bool, work: &mut Work<'_>) -> Result<bool, Stop> {
    let Some(facts) = facts(tree, work)? else {
        return Ok(false);
    };
    let mut texts = Vec::with_capacity(facts.styles.len());
    let mut borders = false;
    for &id in &facts.styles {
        let css = own_text(tree, id);
        work.step(1 + css.len() as u64 / 64)?;
        if !borders {
            // In any case, without a lower-case copy of the sheet (Q-PKG-13).
            borders = ["border-bottom", "border-left", "border-right"]
                .iter()
                .any(|side| {
                    css.as_bytes()
                        .windows(side.len())
                        .any(|w| w.eq_ignore_ascii_case(side.as_bytes()))
                });
        }
        texts.push((id, css));
    }
    let cjk = !ascii && ideographic(tree, work)?;
    let others = !facts.sizes.is_empty() || !facts.pres.is_empty() || borders || cjk;
    let mut media = plan_media(tree, &facts, &texts, work)?;
    if !others && !media.pending() {
        return Ok(false);
    }
    let mut rules = Rules::default();
    let mut read = 0;
    for (id, css) in texts {
        rules.read_sheet(id, &css, work.gate).map_err(Stop::Gate)?;
        work.step((rules.tokens() - read) as u64)?;
        read = rules.tokens();
    }
    for &id in &facts.styled {
        let Some(e) = tree.element(id) else {
            continue;
        };
        for a in e.attrs.iter().filter(|a| a.name.local.as_ref() == "style") {
            rules
                .read_attribute(id, &a.value, work.gate)
                .map_err(Stop::Gate)?;
            work.step(1 + (rules.tokens() - read) as u64)?;
            read = rules.tokens();
        }
    }
    rules.settle();
    // Assumption 3: CSS that isn't here, wasn't read to its end, or holds an
    // at-rule the reader doesn't know could say anything. For print media,
    // CSS Chrome never applies in print counts as read (assumption 19).
    let flags = rules.flags;
    if rules.unread || flags.unknown_at_rule || media.imports || facts.printed_links {
        return Ok(false);
    }
    let sheet = sheet(&rules, work)?;
    let mut changed = write_media(tree, &mut media, &rules, &sheet, work)?;
    if !others || flags.import || facts.links {
        return Ok(changed);
    }
    // Assumption 4.
    let standards = !tree.quirks();
    let newlines = if standards {
        trailing_newlines(tree, &facts, &rules, &sheet, work)?
    } else {
        Vec::new()
    };
    for text in newlines {
        if let Data::Text(content) = &mut tree.nodes[text].data {
            content.pop();
            changed = true;
        }
    }
    if let Some((head, at)) = carrier(tree, &facts, &rules, &sheet, work)? {
        let sizes = svg_sizes(&facts);
        let colours = if borders && standards {
            border_colours(tree, &facts, &rules, &sheet, work)?
        } else {
            Vec::new()
        };
        let mut colours = colours;
        if cjk {
            colours.push(AUTOSPACE.to_owned());
        }
        let count = sizes.len() + colours.len();
        let bytes: usize = sizes.iter().chain(&colours).map(String::len).sum();
        if count > 0 && count <= MAX_RULES && bytes <= MAX_SHEET_BYTES {
            let mut css = String::with_capacity(bytes + 64);
            if !sizes.is_empty() {
                css.push_str("@namespace s url(http://www.w3.org/2000/svg);");
            }
            css.push_str("@layer{");
            for rule in sizes.iter().chain(&colours) {
                css.push_str(rule);
            }
            css.push('}');
            tree.insert_style(head, at, css);
            changed = true;
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use super::super::{Finish, finish_page};
    use super::*;

    const WIDE: usize = usize::MAX / 8;

    fn finish(html: &str, printer_safe: bool, max_bytes: usize) -> Result<String, Error> {
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(600));
        let finish = Finish {
            keep_scripts: false,
            max_bytes,
            printer_safe,
            base: crate::resources::BaseHint::None,
        };
        finish_page(Cow::from(html), finish, None, &gate)
    }

    fn safe(html: &str) -> String {
        finish(html, true, WIDE).unwrap_or_else(|e| panic!("{e}"))
    }

    fn plain(html: &str) -> String {
        finish(html, false, WIDE).unwrap_or_else(|e| panic!("{e}"))
    }

    /// A page with `css` in its one author sheet.
    fn page(css: &str, body: &str) -> String {
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>t</title>\
             <style>{css}</style></head><body>{body}</body></html>"
        )
    }

    /// The sheet the pass added to `html`'s output, and the output without it,
    /// which must be the page as it was.
    fn added(html: &str) -> Option<String> {
        let (out, before) = (safe(html), plain(html));
        if out == before {
            return None;
        }
        let from = out.find("<style>@").unwrap_or_else(|| panic!("{out}"));
        let to = from
            + out[from..]
                .find("</style>")
                .unwrap_or_else(|| panic!("{out}"));
        let sheet = out[from + "<style>".len()..to].to_owned();
        let without = format!("{}{}", &out[..from], &out[to + "</style>".len()..]);
        assert_eq!(without, before, "only a sheet is added");
        Some(sheet)
    }

    /// The rules in the added sheet's layer.
    fn rules_of(html: &str) -> Vec<String> {
        let Some(sheet) = added(html) else {
            return Vec::new();
        };
        let sheet = sheet
            .strip_prefix("@namespace s url(http://www.w3.org/2000/svg);")
            .unwrap_or(&sheet);
        let inner = sheet
            .strip_prefix("@layer{")
            .and_then(|s| s.strip_suffix('}'))
            .unwrap_or_else(|| panic!("{sheet}"));
        inner.split_inclusive('}').map(str::to_owned).collect()
    }

    const SVG: &str = "<svg width=\"640\" height=\"208\" viewBox=\"0 0 640 208\"><rect/></svg>";

    fn size(name: &str, value: &str, css: &str) -> String {
        format!("s|svg[{name}=\"{value}\"]:not(s|svg *){{{name}:{css}}}")
    }

    #[test]
    fn an_svgs_size_is_written_below_every_author_rule() {
        let html = page("svg { display: block }", SVG);
        let out = safe(&html);
        // After what declares the encoding, before the page's first sheet,
        // and in a layer: the first layer is the lowest.
        assert!(
            out.contains(
                "<meta charset=\"utf-8\"><title>t</title><style>@namespace s \
                 url(http://www.w3.org/2000/svg);@layer{s|svg[width=\"640\"]:not(s|svg *)\
                 {width:640px}s|svg[height=\"208\"]:not(s|svg *){height:208px}}</style>\
                 <style>svg { display: block }</style>"
            ),
            "{out}"
        );
        // The element is as it was: an inline style would outrank author
        // rules that the attribute loses to.
        assert!(
            out.contains(&SVG.replace("<rect/>", "<rect></rect>")),
            "{out}"
        );
        assert!(!out.contains("style=\""), "{out}");
        assert_eq!(
            rules_of(&html),
            [
                size("width", "640", "640px"),
                size("height", "208", "208px")
            ]
        );
    }

    /// The reviewer's counter-example to an inline style: with the common reset
    /// `height: auto` has to win, as it does over the attribute.
    #[test]
    fn a_reset_still_wins_over_the_attributes() {
        let html = page(
            "svg{display:block;max-width:100%;height:auto} .box{width:200px}",
            &format!("<div class=\"box\">{SVG}</div><p>after</p>"),
        );
        let out = safe(&html);
        assert!(!out.contains("style=\""), "{out}");
        let sheet = added(&html).unwrap_or_else(|| panic!("{out}"));
        assert!(sheet.contains("@layer{"), "{sheet}");
        // The author's sheet follows the added one, untouched.
        assert!(out.contains("</style><style>svg{display:block;max-width:100%;height:auto}"));
    }

    #[test]
    fn lengths_are_svgs() {
        for (value, css) in [
            ("100", Some("100px")),
            ("0", Some("0px")),
            ("12.5", Some("12.5px")),
            ("007", Some("007px")),
            ("100px", Some("100px")),
            ("10mm", Some("10mm")),
            ("2.5pc", Some("2.5pc")),
            ("1in", Some("1in")),
            ("50%", None),
            ("2em", None),
            ("1e2", None),
            ("auto", None),
            ("-5", None),
            (" 100", None),
            ("100 ", None),
            ("100PX", None),
            ("1.", None),
            (".5", None),
            ("+5", None),
            ("12345678", None),
            ("1.23456", None),
            ("", None),
            ("１００", None),
        ] {
            assert_eq!(svg_length(value).as_deref(), css, "{value:?}");
            let html = page("", &format!("<svg width=\"{value}\"></svg>"));
            let expected: Vec<String> = css.iter().map(|c| size("width", value, c)).collect();
            assert_eq!(rules_of(&html), expected, "{value:?}");
        }
    }

    #[test]
    fn each_size_is_written_once_and_only_for_an_outermost_svg() {
        let html = page(
            "",
            "<svg width=\"300\" height=\"200\"><svg width=\"11\" height=\"12\"></svg>\
             <foreignObject><svg width=\"13\"></svg></foreignObject></svg>\
             <svg height=\"200\" width=\"300\"></svg><svg width=\"40\"></svg>\
             <math><svg width=\"77\" height=\"78\"></svg></math>\
             <div width=\"55\"></div><img width=\"66\" height=\"67\">",
        );
        assert_eq!(
            rules_of(&html),
            [
                size("width", "300", "300px"),
                size("height", "200", "200px"),
                size("width", "40", "40px"),
            ]
        );
    }

    #[test]
    fn an_animated_size_isnt_the_attributes() {
        let html = page(
            "",
            "<svg width=\"100\" height=\"50\"><set attributeName=\"width\" to=\"300\"/></svg>",
        );
        assert_eq!(added(&html), None);
    }

    /// Everything that lets a page's CSS see a new `<style>`, or hides CSS
    /// from this pass, leaves the page as it was.
    #[test]
    fn the_sheet_is_added_only_where_no_css_can_see_it() {
        // Nested deeper than this pass reads, in the text Chrome reads. To a
        // printer, which decodes references, it is one string.
        let deep = format!("a {{ b: &#39;{}x{}&#39; }}", "(".repeat(40), ")".repeat(40));
        let seen = [
            // CSS that isn't in the page.
            ("@import url(x.css);", ""),
            ("@media (min-width: 1px) { @import 'x.css'; }", ""),
            // The only way from `<head>` to what is rendered.
            ("html:has(style + style) p { color: red }", ""),
            ("p:not(:has(b)) { color: red }", ""),
            // What's in `<head>` shown.
            ("head, style { display: block }", ""),
            ("* { display: block }", ""),
            ("html > * { display: flex }", ""),
            (":not(body) { display: inline }", ""),
            ("head { all: unset }", ""),
            (".a { :not(&) { display: block } }", ""),
            (".a { & + * { display: block } }", ""),
            ("head { & > * { display: block } }", ""),
            (
                "@keyframes k { from { display: block } } head { animation: k 1s }",
                "",
            ),
            ("@scope (head) { display: block }", ""),
            ("x|head { display: block }", ""),
            (deep.as_str(), ""),
            // A pseudo-class or an at-rule the reader doesn't know.
            ("a:popover-open { color: red }", ""),
            ("div:host-context(p) { color: red }", ""),
            (".x { @apply --mixin; }", ""),
            ("@position-trying --a { top: 0 }", ""),
            ("head { all: revert-layer }", ""),
            // A custom property in a list of rules is a rule's prelude, and
            // the next rule applies (the #209 review, P1).
            ("--x: {} head { display: block }", ""),
            ("@media all { --x: foo{} head { display: block } }", ""),
            ("@layer l { --x : {} head { display: block } }", ""),
            // The #209 delta review: group rules in `@scope` are lists of
            // rules, and `--` alone is no custom property.
            (
                "@scope (html) { @media all { --x: {} head { display: block } } }",
                "",
            ),
            (
                "@scope (html) { @layer x { --x: {} head { display: block } } }",
                "",
            ),
            (
                "@scope (html) { @supports (color:red) { --x: {} head { display: block } } }",
                "",
            ),
            (
                "@media all { @scope (html) { @media all { --x: {} head { display: block } } } }",
                "",
            ),
            ("html { --: {} head { display: block } }", ""),
            ("@starting-style { --x: {} } head { display: block }", ""),
            ("head { all: inherit }", ""),
            (
                "@starting-style { head { display: block } } \
                 head { transition: display 1s allow-discrete }",
                "",
            ),
            (
                "@starting-style { head { display: block } } p { -webkit-transition: color 1s }",
                "",
            ),
            // Known, but used where it shows `<head>`.
            (
                "@function --d() { result: block } head { display: --d() }",
                "",
            ),
        ];
        for (css, extra) in seen {
            let html = page(css, &format!("{SVG}{extra}"));
            assert_eq!(safe(&html), plain(&html), "{css}");
        }
        let unseen = [
            "[hidden] { display: none !important }",
            "head { display: none }",
            // Nested: matched by the last compound (CSS Nesting 1).
            ".a { .b { display: block } }",
            "body { & > div, p { display: flex } }",
            // No animation anywhere: a keyframe reaches no element.
            "@keyframes k { from { display: block } }",
            "@position-try --a { top: 0 } @view-transition { navigation: auto }",
            "@function --d() { result: block } p { display: --d() }",
            // The user agent's value, and a start no transition uses.
            "head, style { all: revert } head { display: revert !important }",
            "@starting-style { head, style { display: block } }",
            "p { @starting-style { & ~ * { display: block } } }",
            ".grid, body > div { display: grid }",
            "html, body { display: block }",
            ":root { display: block }",
            "@media (min-width: 1px) { .no-print { display: none } p { display: block } }",
            "*, *::before, *::after { box-sizing: border-box; margin: 0 }",
            "@page { size: A4; margin: 15mm; @bottom-center { content: counter(page) } }",
            "@font-face { font-family: x; src: url(x.woff2); font-display: block }",
            "p:is(.a, .b) { color: red } /* :has( @import */ q { content: ':has(' }",
        ];
        for css in unseen {
            let html = page(css, SVG);
            assert_eq!(rules_of(&html).len(), 2, "{css}");
        }
    }

    #[test]
    fn a_linked_sheet_could_say_anything() {
        for link in [
            "<link rel=\"stylesheet\" href=\"a.css\">",
            "<link rel=\"alternate StyleSheet\" href=\"a.css\">",
            "<svg><link rel=\"stylesheet\" href=\"a.css\"></link></svg>",
        ] {
            let html = page("", &format!("{SVG}{link}<pre>a\n</pre>"));
            assert_eq!(safe(&html), plain(&html), "{link}");
        }
        let html = page("", &format!("{SVG}<link rel=\"icon\" href=\"a.png\">"));
        assert_eq!(rules_of(&html).len(), 2);
    }

    #[test]
    fn head_keeps_what_selectors_and_decoders_go_by() {
        // An empty `<head>` would stop matching `head:empty`.
        let empty = format!("<!doctype html><html><head></head><body>{SVG}</body></html>");
        assert_eq!(safe(&empty), plain(&empty));
        let text = format!("<!doctype html><html><head> </head><body>{SVG}</body></html>");
        assert_eq!(safe(&text), plain(&text));
        // Text that isn't ASCII, and nothing to say what it is: the detector
        // reads all of a page this short, and the sheet is ASCII.
        let undeclared = format!(
            "<!doctype html><html><head><title>売上</title></head><body>{SVG}</body></html>"
        );
        assert!(
            safe(&undeclared).contains("<title>売上</title><style>@namespace"),
            "{}",
            safe(&undeclared)
        );
        // A charset the prescan reads wherever it is in `<head>`: the sheet
        // goes before the page's sheet, so before the `<meta>`.
        let late = format!(
            "<!doctype html><html><head><style>p{{}}</style><meta charset=\"utf-8\"></head>\
             <body>売上{SVG}</body></html>"
        );
        assert!(safe(&late).contains("<head><style>@namespace"));
        for meta in [
            "<meta charset=\"utf-8\">",
            "<meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\">",
        ] {
            let declared = format!(
                "<!doctype html><html><head><title>売上</title>{meta}<base href=\"/\">\
                 <style>p{{}}</style></head><body>{SVG}</body></html>"
            );
            let out = safe(&declared);
            assert!(
                out.contains(&format!("{meta}<base href=\"/\"><style>@namespace")),
                "{out}"
            );
        }
        // ASCII is ASCII in any encoding.
        let ascii =
            format!("<!doctype html><html><head><title>t</title></head><body>{SVG}</body></html>");
        assert!(safe(&ascii).contains("<title>t</title><style>@namespace"));
    }

    #[test]
    fn a_page_that_keeps_its_scripts_is_left_alone() {
        let html = page(
            ".row { border-bottom: 1px solid #ccc }",
            &format!("{SVG}<pre>a\n</pre><script>document.head.firstChild</script>"),
        );
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(600));
        let run = |keep_scripts, printer_safe| {
            let finish = Finish {
                keep_scripts,
                max_bytes: WIDE,
                printer_safe,
                base: crate::resources::BaseHint::None,
            };
            finish_page(Cow::from(&*html), finish, None, &gate).unwrap_or_else(|e| panic!("{e}"))
        };
        assert_eq!(run(true, true), run(true, false));
        assert_ne!(run(false, true), run(false, false));
        // An island marker is data, and stays.
        let island = page(
            "",
            &format!("{SVG}<script type=\"application/vnd.surimono+json\">{{}}</script>"),
        );
        assert_eq!(rules_of(&island).len(), 2);
    }

    const ROW: &str = ".row { padding: 4px 0; border-bottom: 1px solid #d9e2ec; }";
    const ROWS: &str = "<div class=\"row\">a</div><div class=\"row\">b</div>";

    #[test]
    fn a_one_sided_border_gives_its_colour_to_the_top() {
        assert_eq!(
            rules_of(&page(ROW, ROWS)),
            [".row{border-top-color:#d9e2ec}"]
        );
        let css = "h1,\n  h2 > b { border-bottom: 2PX Solid RED }\n\
                   blockquote { border-left: 4px solid rgb(0, 0, 0 / 50%) }\n\
                   tr:not(:last-child) td { border-bottom: 1px dashed }\n\
                   a[href^=\"http\"] { border-bottom-color: hsl(10 20% 30%) ; border-bottom: thin dotted transparent }\n\
                   .x { border-right: solid #abc; border-left: #def double 3px }\n\
                   .last { border-bottom: none } .zero { border-bottom: 0 } .w { border-bottom: 1px }\n\
                   @media (min-width: 1px) { .row { border-bottom: 0 none } }";
        assert_eq!(
            rules_of(&page(css, ROWS)),
            [
                "h1, h2 > b{border-top-color:red}",
                "blockquote{border-top-color:rgb(0,0,0/50%)}",
                "tr:not(:last-child) td{border-top-color:currentcolor}",
                "a[href^=\"http\"]{border-top-color:hsl(10 20% 30%)}",
                "a[href^=\"http\"]{border-top-color:transparent}",
                ".x{border-top-color:#abc}",
                ".x{border-top-color:#def}",
            ]
        );
    }

    #[test]
    fn a_rule_that_sets_the_top_itself_is_not_copied() {
        let css = ".card { border: 1px solid #ccc; border-bottom: 3px solid red }\n\
                   .t { border-top: 0; border-bottom: 1px solid blue }\n\
                   .c { border-left: 1px solid green; border-color: black }\n\
                   .row { border-bottom: 1px solid #eee }";
        assert_eq!(rules_of(&page(css, ROWS)), [".row{border-top-color:#eee}"]);
    }

    /// Each of these could make the copy show in Chrome, or leave the colour
    /// that prints unknown: then no border is copied.
    #[test]
    fn borders_are_copied_only_where_chrome_cant_show_it() {
        let cases = [
            // A top border that paints with no colour of an author's.
            (".row { border-top-style: solid }", ROWS),
            (".box { border-style: solid; border-width: 1px }", ROWS),
            (
                "@keyframes k { from { border-block-start-style: solid } }",
                ROWS,
            ),
            // A colour read another way.
            (
                ".row span { border-top: 4px solid; border-top-color: inherit }",
                ROWS,
            ),
            ("td { border: inherit }", ROWS),
            ("div { border-top-color: revert-layer }", ROWS),
            ("p { color: revert-layer }", ROWS),
            // A border of the user agent's that the selector could reach.
            ("", "<fieldset class=\"row\">a</fieldset>"),
            ("", "<hr class=\"row\">"),
            ("", "<input class=\"row\">"),
            ("", "<div class=\"row\" popover>a</div>"),
            ("", "<svg class=\"row\"></svg>"),
            // A border of an attribute's.
            ("", "<table border=\"1\"><tr><td>a</td></tr></table>"),
            ("", "<table rules=\"rows\"><tr><td>a</td></tr></table>"),
            ("", "<img class=\"row\" border=\"2\" src=\"a.png\">"),
            // A one-sided border whose colour isn't known here.
            (".x { border-bottom: 1px solid var(--line) }", ROWS),
            (".x { border-bottom: 1px solid red !important }", ROWS),
            (
                ".x { border-bottom: 1px solid color-mix(in srgb, red, blue) }",
                ROWS,
            ),
            (".x { border-bottom: 1px solid red blue }", ROWS),
            (".x { border-left-color: rgb(var(--r), 0, 0) }", ROWS),
            (
                "@media (min-width: 1px) { .x { border-bottom: 1px solid red } }",
                ROWS,
            ),
            (".x { .y { border-bottom: 1px solid red } }", ROWS),
            (".x::after { border-bottom: 1px solid red }", ROWS),
            (".x:before { border-bottom: 1px solid red }", ROWS),
            ("x|a { border-bottom: 1px solid red }", ROWS),
            ("* { border-bottom: 1px solid red }", ROWS),
            (":not(p) { border-right: 1px solid red }", ROWS),
            (".x { border-inline-start: 1px solid red }", ROWS),
            (".x { border-block-end-color: red }", ROWS),
            (".x { all: unset }", ROWS),
            ("", "<p style=\"border-bottom: 1px solid red\">a</p>"),
            ("", "<p style=\"border-style: solid\">a</p>"),
            ("", "<p style=\"all: initial\">a</p>"),
        ];
        for (css, body) in cases {
            let html = page(&format!("{ROW}\n{css}"), body);
            assert_eq!(added(&html), None, "{css} {body}");
        }
        // The same sheet in a `<style>` that doesn't always apply.
        for attribute in [
            "media=\"(min-width: 1px)\"",
            "title=\"alt\"",
            "type=\"text/x-other\"",
        ] {
            let html = page("", ROWS).replace("<style>", &format!("<style {attribute}>{ROW}"));
            assert_eq!(added(&html), None, "{attribute}");
        }
        // What can't paint a side, or sets all four, doesn't count.
        let fine = [
            ".row:last-child { border-bottom: none }",
            "@media (min-width: 1px) { .row { border-bottom: 0 } }",
            "hr { border: 0; height: 1px; background: #ccc }",
            "input { border: 1px solid #999; border-radius: 2px }",
            "table { border-collapse: collapse; border-spacing: 0 }",
            ".c { border-width: 2px; border-color: red green blue black }",
        ];
        for css in fine {
            // An `<img border>` has a border of its own; the rule can't match it.
            let body = format!("{ROWS}<hr><input><img border=\"2\" src=\"a.png\">");
            let html = page(&format!("{ROW}\n{css}"), &body);
            assert_eq!(rules_of(&html), [".row{border-top-color:#d9e2ec}"], "{css}");
        }
    }

    #[test]
    fn a_selector_is_copied_only_if_it_means_the_same_in_the_sheet() {
        assert!(copyable(".a > b:hover[x=\"y\"]"));
        for selector in ["", "a&b", "a<b", ".a\\:b", "s|a", "a{", "a;b", "é"] {
            assert!(!copyable(selector), "{selector}");
        }
        assert_eq!(on_one_line("a,\n\t b").as_deref(), Some("a, b"));
        assert_eq!(on_one_line("[x=\"a\nb\"]"), None);
        assert_eq!(on_one_line("[x=\"a b\"]").as_deref(), Some("[x=\"a b\"]"));
    }

    #[test]
    fn too_many_rules_are_none() {
        let mut css = String::new();
        for i in 0..=MAX_RULES {
            css.push_str(&format!(".r{i} {{ border-bottom: 1px solid #ccc }}\n"));
        }
        assert_eq!(added(&page(&css, ROWS)), None);
        let mut svgs = String::new();
        for i in 0..=MAX_RULES {
            svgs.push_str(&format!("<svg width=\"{i}\"></svg>"));
        }
        assert_eq!(added(&page("", &svgs)), None);
    }

    /// What `html` loses to the pass: the bytes of the plain output that aren't
    /// in the safe one, if the two differ by one cut.
    fn cut(html: &str) -> Option<String> {
        let (out, before) = (safe(html), plain(html));
        if out == before {
            return None;
        }
        let same = out
            .bytes()
            .zip(before.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let tail = out.len() - same;
        assert_eq!(out[same..], before[before.len() - tail..], "{out}");
        Some(before[same..before.len() - tail].to_owned())
    }

    #[test]
    fn a_newline_ending_a_pre_goes() {
        for html in [
            page("", "<pre>one\ntwo\n</pre><hr>"),
            page(
                "",
                "<pre><code class=\"language-js\">one\ntwo\n</code></pre>",
            ),
            page("", "<pre><code><span>one</span>\n<b>two\n</b></code></pre>"),
            page(
                "pre { white-space: pre-wrap; display: block }",
                "<pre>one\n</pre>",
            ),
            page("pre { white-space: pre-line }", "<pre>a\n</pre>"),
            page(
                "code { display: block; padding: 1em }",
                "<pre><code>a\n</code></pre>",
            ),
            page(
                ".clearfix::after { content: ''; display: table; clear: both }",
                "<pre>a\n</pre>",
            ),
            page(
                "*, *::before, *::after { box-sizing: border-box }",
                "<pre>a\n</pre>",
            ),
            page(
                "pre::before { content: '$ ' } div::after { content: 'x' }",
                "<pre>a\n</pre>",
            ),
            page(
                "p { display: inline } pre { display: flex !important }",
                "<pre>a\n</pre>",
            ),
            page("", "<pre>Größe\n</pre>"),
        ] {
            assert_eq!(cut(&html).as_deref(), Some("\n"), "{html}");
        }
        // The first newline of a `<pre>` is the parser's, and is still written.
        let html = page("", "<pre>\n\none\n</pre>");
        assert!(safe(&html).contains("<pre>\n\none</pre>"));
    }

    /// The reviewer's counter-examples, and the rest: a newline or a break that
    /// is a line of its own, or that something follows.
    #[test]
    fn a_break_that_chrome_renders_stays() {
        for body in [
            // The newline ends a line with nothing in it: Chrome has that line.
            "<pre>one\n\n</pre>",
            "<pre>\n\n</pre>",
            "<pre>one\n \n</pre>",
            "<pre>one\n\t\n</pre>",
            "<pre>one\u{200b}\n</pre>",
            "<pre><b>one</b>\n</pre>",
            // Something follows it.
            "<pre>one\n<span></span></pre>",
            "<pre>one\n<br></pre>",
            "<pre><code>one\n</code> </pre>",
            // Not plain inline elements.
            "<pre><q>one\n</q></pre>",
            "<pre><textarea>one\n</textarea></pre>",
            "<pre><div>one\n</div></pre>",
            "<pre><svg><text>one\n</text></svg></pre>",
            "<pre><my-code>one\n</my-code></pre>",
            // Not a `<pre>`, or not one Chrome renders.
            "<div style=\"white-space: pre\">one\n</div>",
            "<template><pre>one\n</pre></template>",
            // A break element is never touched: a selector can see it go.
            "<div>one<br></div>",
            "<div>one<br><br></div>",
            "<div><br></div>",
            "<p>one<br clear=\"all\"></p>",
        ] {
            let html = page("", body);
            assert_eq!(safe(&html), plain(&html), "{body}");
        }
        for css in [
            // The `<pre>` may not be a block of its own.
            "pre { display: inline }",
            "pre { display: contents }",
            "pre { display: var(--d) }",
            "pre { display: revert }",
            ".code { all: unset }",
            "* { display: inline }",
            "body > :not(p) { display: table-cell }",
            "div { pre { display: inline } }",
            "@keyframes k { to { display: inline } } b { animation: k 1s }",
            // Something may come after the newline.
            "pre::after { content: 'END' }",
            "pre:after { content: 'END' }",
            "code::after { content: '' }",
            ".code::after { content: attr(x) }",
            "::after { content: 'x' }",
            "*::after { all: unset }",
            ".code { &::after { content: 'x' } }",
            "pre { code& { &::after { content: 'x' } } }",
            // The newline may become a space with a width.
            "pre { white-space-collapse: preserve-spaces }",
            "span { white-space: preserve-spaces }",
            // CSS that isn't here.
            "@import 'x.css';",
        ] {
            let html = page(css, "<pre class=\"code\"><code>one\n</code></pre>");
            assert_eq!(safe(&html), plain(&html), "{css}");
        }
        let styled = page("", "<pre style=\"display: inline\">one\n</pre>");
        assert_eq!(safe(&styled), plain(&styled));
        let fine = page("", "<pre style=\"display: block; color: red\">one\n</pre>");
        assert_eq!(cut(&fine).as_deref(), Some("\n"));
    }

    #[test]
    fn what_ends_a_line_with_content() {
        for c in ['a', '}', '。', '売', 'é', '😀', '!'] {
            assert!(visible(c), "{c:?}");
        }
        for c in [
            ' ', '\t', '\n', '\u{a0}', '\u{3000}', '\u{200b}', '\u{feff}', '\u{ad}', '\u{2028}',
            '\u{0}', '\u{7f}', '\u{202e}', '\u{fe0f}',
        ] {
            assert!(!visible(c), "{c:?}");
        }
    }

    /// The output is the same every time, is itself settled, and goes back to
    /// the page as it was when it would be over a limit.
    #[test]
    fn the_rewritten_page_is_settled_and_within_the_limits() {
        let html = page(
            &format!("svg {{ display: block }} {ROW}"),
            &format!("{SVG}{ROWS}<pre><code>a\n</code></pre>"),
        );
        let out = safe(&html);
        assert_eq!(out, safe(&html));
        assert_ne!(out, plain(&html));
        // Parsed and screened again, by the pass or without it, it stays.
        assert_eq!(plain(&out), out);
        assert_eq!(out.matches("<style>").count(), 2);
        assert!(
            out.contains(".row{border-top-color:#d9e2ec}}</style>"),
            "{out}"
        );
        assert!(out.contains("<code>a</code>"), "{out}");
        // No room for the sheet: the page is the plain one, not an error.
        let before = plain(&html);
        let tight = finish(&html, true, before.len()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(tight, before);
    }

    #[test]
    fn a_cancel_or_the_deadline_ends_the_pass() {
        let html = page("svg { display: block }", SVG);
        let finish = Finish {
            keep_scripts: false,
            max_bytes: WIDE,
            printer_safe: true,
            base: crate::resources::BaseHint::None,
        };
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(600));
        let mut tree = Tree::parse(
            &plain(&html),
            super::super::TreeLimits {
                max_nodes: 1 << 20,
                max_depth: 512,
                max_attributes: 4_096,
            },
            &gate,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let stopped = AtomicBool::new(true);
        let cancelled = Gate::new(&stopped, Duration::from_secs(600));
        assert!(matches!(
            rewrite(&mut tree, true, &cancelled),
            Err(Error::Cancelled)
        ));
        let late = Gate::new(&stop, Duration::ZERO);
        assert!(matches!(
            rewrite(&mut tree, true, &late),
            Err(Error::PageTimeLimit)
        ));
        assert!(matches!(
            finish_page(Cow::from(&*html), finish, None, &late),
            Err(Error::PageTimeLimit)
        ));
    }

    const LIMITS: super::super::TreeLimits = super::super::TreeLimits {
        max_nodes: 1 << 20,
        max_depth: 512,
        max_attributes: 4_096,
    };

    /// The pass with all the time it needs rewrites the page; at the
    /// deadline it is the page's time-limit error, as everywhere else after
    /// the scripts, never the page without the rewrite (Q-PKG-17 (e): under
    /// load that went out with no word in the report, a different output
    /// for the same page); a cancel is the cancel. (Out of steps the page
    /// goes out as it was, which `many_classes_against_many_rules_keep_the_deadline`
    /// and the counted-limit tests cover.)
    #[test]
    fn the_deadline_or_a_cancel_ends_the_pass_with_its_error() {
        let html = page("svg { display: block }", SVG);
        let settled = plain(&html);
        let stop = AtomicBool::new(false);
        let wide = Gate::new(&stop, Duration::from_secs(600));
        let screen = |tree: &mut Tree| tree.to_html(WIDE, &wide).map(drop);
        let run =
            |gate: &Gate<'_>| super::super::printer_safe(&settled, LIMITS, WIDE, gate, screen);
        assert!(matches!(run(&wide), Ok(Some(_))));
        let late = Gate::new(&stop, Duration::ZERO);
        assert!(
            matches!(run(&late), Err(Error::PageTimeLimit)),
            "the deadline: the page's time-limit error, never the plain page"
        );
        let stopped = AtomicBool::new(true);
        let cancelled = Gate::new(&stopped, Duration::from_secs(600));
        assert!(matches!(run(&cancelled), Err(Error::Cancelled)));
    }

    /// The reviewer's page: 20,000 `<pre>` and 20,000 rules, which took the
    /// pass 7.6 s. Rules that declare no `display`, `all` or `content` cost a
    /// `<pre>` nothing, so this is linear, and every newline goes.
    #[test]
    fn many_pres_and_many_rules_are_linear() {
        let (mut css, mut body) = (String::new(), String::new());
        for i in 0..20_000 {
            css.push_str(&format!(".c{i}{{color:red}}"));
            body.push_str("<pre>a\n</pre>");
        }
        let html = page(&css, &body);
        let settled = plain(&html);
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(600));
        let mut tree = Tree::parse(&settled, LIMITS, &gate).unwrap_or_else(|e| panic!("{e}"));
        let mut work = Work {
            steps: 0,
            gate: &gate,
        };
        assert!(matches!(
            rewrite_within(&mut tree, true, &mut work),
            Ok(true)
        ));
        // About six steps a `<pre>` and a few a rule: nowhere near a product.
        assert!(work.steps < 1_000_000, "{}", work.steps);
        let out = tree.to_html(WIDE, &gate).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(out.matches("<pre>a</pre>").count(), 20_000);
    }

    /// Where every `<pre>` does have to be held against every rule, the steps
    /// run out, the same on every machine, and the page is the plain one.
    /// (A rule whose `display` is one a `<pre>` may have is never held
    /// against one: with `display: block` this page is linear.)
    #[test]
    fn work_past_the_step_budget_is_given_up() {
        let (mut css, mut body) = (String::new(), String::new());
        for i in 0..6_000 {
            css.push_str(&format!(".c{i}{{display:inline}}"));
            body.push_str("<pre>a\n</pre>");
        }
        let html = page(&css, &body);
        let settled = plain(&html);
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(600));
        let mut tree = Tree::parse(&settled, LIMITS, &gate).unwrap_or_else(|e| panic!("{e}"));
        let mut work = Work {
            steps: 0,
            gate: &gate,
        };
        assert!(matches!(
            rewrite_within(&mut tree, true, &mut work),
            Err(Stop::Budget)
        ));
        assert!(work.steps > MAX_STEPS);
        assert_eq!(safe(&html), settled);
        // And a cancel is seen in the middle of it.
        let stopped = AtomicBool::new(false);
        let cancel = Gate::new(&stopped, Duration::from_secs(600));
        let mut tree = Tree::parse(&settled, LIMITS, &gate).unwrap_or_else(|e| panic!("{e}"));
        let mut work = Work {
            steps: 0,
            gate: &cancel,
        };
        assert!(matches!(facts(&tree, &mut work), Ok(Some(_))));
        stopped.store(true, std::sync::atomic::Ordering::Release);
        assert!(matches!(
            rewrite_within(&mut tree, true, &mut work),
            Err(Stop::Gate(Error::Cancelled))
        ));
    }

    const R: &str = "<rect width=\"100\" height=\"50\" fill=\"#2f6fb0\"/>";
    const PRE: &str = "pre{background:#eef2f6;margin:0 0 10px;font:inherit}";

    /// The reviewer's blocker 1: Chrome attaches a shadow root where the
    /// printer's parser sees an inert template, and its `:host` and
    /// `::slotted()` rules outrank the lowest layer.
    #[test]
    fn a_page_with_a_declarative_shadow_root_is_left_alone() {
        let b1 = page(
            "svg{display:block}",
            &format!(
                "<div><template shadowrootmode=\"open\"><style>::slotted(svg){{width:300px}}</style>\
                 <slot></slot></template><svg width=\"100\" height=\"50\" viewBox=\"0 0 100 50\" \
                 preserveAspectRatio=\"none\">{R}</svg></div>"
            ),
        );
        let f1_host = page(
            "section{padding:4px;border-bottom:4px solid #d33}",
            "<section><template shadowrootmode=\"open\"><style>:host{border-top:4px solid}</style>\
             <slot></slot></template>light</section>",
        );
        let f1_slotted = page(
            ".row{padding:4px 0;border-bottom:4px solid #d33}",
            "<section><template shadowrootmode=\"open\"><style>::slotted(div){border-top:4px solid}\
             </style><slot></slot></template><div class=\"row\">light</div></section>",
        );
        let b2 = page(
            PRE,
            "<pre><span><template shadowrootmode=\"open\"><slot></slot><b>TAIL</b></template>\
             one\n</span></pre>",
        );
        for html in [b1, f1_host, f1_slotted, b2] {
            assert_eq!(safe(&html), plain(&html), "{html}");
        }
        // Any value, any case, and the attribute's older name; anywhere.
        for template in [
            "<template SHADOWROOTMODE=\"Closed\"></template>",
            "<template shadowrootmode></template>",
            "<template shadowroot=\"open\"></template>",
            "<svg><foreignObject><div><template shadowrootmode=\"open\"></template></div></foreignObject></svg>",
        ] {
            let html = page(
                ".row{border-bottom:1px solid #ccc}svg{display:block}",
                &format!("<div>{template}</div>{SVG}{ROWS}<pre>a\n</pre>"),
            );
            assert_eq!(safe(&html), plain(&html), "{template}");
        }
        // A template with no shadow root is inert in Chrome too.
        let inert = page(
            "svg{display:block}",
            &format!("<template x-if=\"a\"><p>x</p></template>{SVG}"),
        );
        assert_eq!(rules_of(&inert).len(), 2);
    }

    /// Assumption 1, the rest of it: markup Chrome's parser reads differently
    /// from the printer's, and elements the pass doesn't know.
    #[test]
    fn a_tree_chrome_may_build_differently_is_left_alone() {
        for extra in [
            "<select><option>a</option></select>",
            "<datalist><option>a</option></datalist>",
            "<template><noscript><p>x</p></noscript></template>",
            "<math><annotation-xml encoding=\"text/html\"><p>x</p></annotation-xml></math>",
            "<ruby>a<rb>b</rb><rtc>c</rtc></ruby>",
            "<slot>x</slot>",
            "<marquee>x</marquee>",
            "<unknownelement>x</unknownelement>",
            "<xmp>x</xmp>",
        ] {
            let html = page(
                ".row{border-bottom:1px solid #ccc}svg{display:block}",
                &format!("{SVG}{ROWS}<pre>a\n</pre>{extra}"),
            );
            assert_eq!(safe(&html), plain(&html), "{extra}");
        }
        for extra in [
            "<my-element some-attr>x</my-element>",
            "<math><mi>x</mi><annotation>y</annotation></math>",
            "<details><summary>s</summary>d</details><dialog>x</dialog>",
            "<table><tr><td>a</td></tr></table><form><input><button>b</button></form>",
        ] {
            let html = page("svg{display:block}", &format!("{SVG}{extra}"));
            assert_eq!(rules_of(&html).len(), 2, "{extra}");
        }
    }

    /// The reviewer's blocker 2: Chrome's legacy names for the logical border
    /// longhands, which set a style without a colour like any other.
    #[test]
    fn a_border_property_the_pass_doesnt_know_stops_the_copies() {
        let row = ".row{padding:4px 0;border-bottom:4px solid #d33}";
        let cases = [
            (
                ".row{padding:4px 0;border-bottom:4px solid #d33;-webkit-border-before-style:solid;\
                 -webkit-border-before-width:4px}"
                    .to_owned(),
                "<div class=\"row\">a</div>",
            ),
            (
                format!(
                    "{row}@keyframes k{{from,to{{-webkit-border-before-width:4px;\
                     -webkit-border-before-style:solid}}}}.row{{animation:k 1s infinite}}"
                ),
                "<div class=\"row\">a</div>",
            ),
            (
                "div{writing-mode:vertical-rl;height:60px;border-bottom:4px solid #d33;\
                 -webkit-border-start-style:solid;-webkit-border-start-width:4px}"
                    .to_owned(),
                "<div>a</div>",
            ),
            (
                format!("{row}.row b{{border-top:4px solid;-webkit-border-before-color:inherit}}"),
                "<div class=\"row\"><b>a</b></div>",
            ),
            // And whatever else has `border` in its name and isn't on the list.
            (format!("{row}p{{-webkit-border-after:1px solid}}"), ROWS),
            (format!("{row}p{{border-start-start-radius:2px}}"), ROWS),
            (format!("{row}p{{border-shape:circle()}}"), ROWS),
            (format!("{row}p{{BORDER-BLOCK-WIDTH:1px}}"), ROWS),
            // `revert` hands a table row its user-agent `border-color: inherit`.
            (
                "table{border-collapse:collapse;border-bottom:4px solid #d33}\
                 tr{border-top:4px solid;border-top-color:revert}"
                    .to_owned(),
                "<table><tr><td>a</td></tr></table>",
            ),
        ];
        for (css, body) in cases {
            let html = page(&css, body);
            assert_eq!(safe(&html), plain(&html), "{css}");
        }
        // Not a property: a custom property's name can be anything.
        let html = page(&format!("{row}:root{{--border-style:solid}}"), ROWS);
        assert_eq!(rules_of(&html), [".row{border-top-color:#d33}"]);
    }

    #[test]
    fn a_colour_is_copied_from_its_own_tokens() {
        // The reviewer's N1: what precedes the token isn't part of it.
        let html = page(
            ".row{border-bottom:4px solid/* } p{color:red} */#d33}",
            ROWS,
        );
        assert_eq!(rules_of(&html), [".row{border-top-color:#d33}"]);
        let html = page(".row{border-bottom:4px solid rgb( 1 , 2,3 )}", ROWS);
        assert_eq!(rules_of(&html), [".row{border-top-color:rgb(1,2,3)}"]);
        for colour in [
            "#d3",
            "#ggg",
            "#12345",
            "rgb(/* x */1,2,3)",
            "rgb(1,2,calc(3))",
            "rgb(1 2 3 / var(--a))",
            "rgb(1e2,2,3)",
        ] {
            let html = page(&format!(".row{{border-bottom:4px solid {colour}}}"), ROWS);
            assert_eq!(added(&html), None, "{colour}");
        }
        // N4: a declaration that may not apply when its rule does.
        let html = page(
            ".row{@media (min-width:1px){border-bottom:4px solid #d33}}",
            ROWS,
        );
        assert_eq!(added(&html), None);
        // A selector with a comment in it isn't copied.
        let html = page(".row/* x */{border-bottom:4px solid #d33}", ROWS);
        assert_eq!(added(&html), None);
    }

    #[test]
    fn a_border_is_copied_only_onto_elements_with_plain_attributes() {
        for body in [
            "<div class=\"row\" popover>a</div>",
            "<div class=\"row\" contenteditable>a</div>",
            "<div class=\"row\" futureattribute=\"x\">a</div>",
            "<div class=\"row\">a</div><table frame=\"box\"><tr><td>b</td></tr></table>",
            "<div class=\"row\">a</div><table><tr><td bordercolor=\"red\">b</td></tr></table>",
        ] {
            let html = page(ROW, body);
            assert_eq!(added(&html), None, "{body}");
        }
        let html = page(
            ROW,
            "<div class=\"row\" id=\"a\" data-x=\"1\" aria-label=\"l\" x-data=\"{}\" @click=\"f\" \
             :class=\"c\" title=\"t\" lang=\"ja\" dir=\"ltr\">a</div>\
             <table width=\"100%\" cellpadding=\"2\"><tr><td colspan=\"2\" align=\"right\">b</td></tr></table>",
        );
        assert_eq!(rules_of(&html), [".row{border-top-color:#d9e2ec}"]);
    }

    /// The reviewer's blocker 3: with bidi in play Chrome lays an inline's end
    /// edge out after the forced break, and the newline is what makes that line.
    #[test]
    fn a_newline_stays_where_bidi_may_be_involved() {
        let two = "<pre><code>one\ntwo\n</code></pre><hr>";
        let cases = [
            (
                "code{padding:2px 6px}".to_owned(),
                "<pre><code dir=\"ltr\">one\ntwo\n</code></pre><hr>".to_owned(),
                "",
            ),
            (
                format!("{PRE}code{{unicode-bidi:isolate;border:1px solid #999}}"),
                two.to_owned(),
                "",
            ),
            (
                format!(
                    "{PRE}code{{padding:2px 6px;background:#fd0}}code{{direction:ltr;unicode-bidi:embed}}"
                ),
                two.to_owned(),
                " dir=\"rtl\"",
            ),
            (
                format!("{PRE}span{{padding:0 10px;background:#fd0}}"),
                "<pre>x <span dir=\"rtl\">one!\n</span></pre><hr>".to_owned(),
                "",
            ),
            (
                format!("{PRE}span{{padding:0 10px;background:#fd0}}"),
                "<pre dir=\"rtl\">x <span>one\n</span></pre><hr>".to_owned(),
                "",
            ),
            (
                format!("{PRE}span{{padding:0 10px;background:#fd0}}"),
                "<pre>x <span dir=\"auto\">one!\n</span></pre><hr>".to_owned(),
                "",
            ),
        ];
        for (css, body, html_attributes) in cases {
            let html = page(&css, &body).replace("<html>", &format!("<html{html_attributes}>"));
            assert_eq!(safe(&html), plain(&html), "{css} {body}");
        }
        let span = "<pre>x <span>one\n</span></pre>";
        for (css, body) in [
            // A direction from anywhere: it is inherited.
            ("body{direction:rtl}", span.to_owned()),
            ("p{direction:ltr}", span.to_owned()),
            ("span{unicode-bidi:plaintext}", span.to_owned()),
            ("p{unicode-bidi:isolate-override}", span.to_owned()),
            ("html{writing-mode:vertical-rl}", span.to_owned()),
            ("", format!("<div dir=\"rtl\">{span}</div>")),
            ("", format!("<div dir=\"auto\"><p>{span}</p></div>")),
            ("", format!("<div dir=\"\">{span}</div>")),
            ("", "<pre dir=\"ltr\">x <span>one\n</span></pre>".to_owned()),
            (
                "",
                "<pre>x <a dir=\"ltr\" href=\"#\">one\n</a></pre>".to_owned(),
            ),
            ("", "<pre>x <span lang=\"he\">one\n</span></pre>".to_owned()),
            ("", "<pre wrap>one\n</pre>".to_owned()),
            ("", format!("{span}<p><bdi>x</bdi></p>")),
            ("", format!("<bdo dir=\"ltr\">{span}</bdo>")),
            // Right-to-left text, or a control, anywhere in the `<pre>`.
            (
                "",
                "<pre>\u{5e9}\u{5dc}\u{5d5}\u{5dd} <span>one\n</span></pre>".to_owned(),
            ),
            ("", "<pre>x <span>\u{627}\u{644}!\n</span></pre>".to_owned()),
            ("", "<pre>a\u{202e}b\nc\n</pre>".to_owned()),
            ("", "<pre>a\u{2067}b\n</pre>".to_owned()),
        ] {
            let html = page(css, &body);
            assert_eq!(safe(&html), plain(&html), "{css} {body}");
        }
        // Left to right, said or not: the newline goes.
        for body in [
            format!("<div dir=\"ltr\">{span}</div>"),
            format!("<div dir=\"LTR\"><p>{span}</p></div>"),
            "<p dir=\"rtl\">x</p><pre>x <span class=\"a\" title=\"t\">one\n</span></pre>"
                .to_owned(),
        ] {
            let html = page(PRE, &body);
            assert_eq!(cut(&html).as_deref(), Some("\n"), "{body}");
        }
    }

    /// The reviewer's blocker 4, and assumption 18: the newline goes only
    /// under CSS it was measured under.
    #[test]
    fn a_newline_stays_under_css_it_wasnt_measured_under() {
        let ruby = page(
            &format!("{PRE}span{{display:ruby-text}}b{{display:ruby}}"),
            "<pre><b>x <span>one\n</span></b></pre><hr>",
        );
        assert_eq!(safe(&ruby), plain(&ruby));
        let nested = "<pre class=\"p\"><b>x <span class=\"s\">one\n</span></b></pre>";
        for css in [
            // A `display` on the path that isn't on the list.
            "span{display:ruby}",
            ".s{display:inline-flex}",
            "b{display:table-cell}",
            "pre *{display:list-item}",
            "b{display:var(--d)}",
            "span{all:revert}",
            // A property that isn't.
            "p{-webkit-line-clamp:2}",
            "body{text-combine-upright:all}",
            "p{white-space-collapse:preserve}",
            "p{text-wrap-mode:nowrap}",
            "p{hanging-punctuation:last}",
            "p{some-future-property:1}",
            "@keyframes k{to{text-orientation:upright}}",
            "p{white-space:pre wrap}",
            "p{white-space:var(--w)}",
        ] {
            let html = page(css, nested);
            assert_eq!(safe(&html), plain(&html), "{css}");
        }
        let styled = page("", "<pre><b style=\"display:ruby\">one\n</b></pre>");
        assert_eq!(safe(&styled), plain(&styled));
        let anywhere = page("", "<p style=\"direction:rtl\">x</p><pre>one\n</pre>");
        assert_eq!(safe(&anywhere), plain(&anywhere));
        for css in [
            "span{display:inline-block}b{display:block}",
            ".s{display:contents}.p{display:flow-root}",
            "pre{white-space:pre-wrap;text-wrap:balance;text-align:justify;tab-size:2}",
            "body{font:14px/22px serif;text-spacing-trim:space-all;--anything:direction}",
            "span{padding:0 10px;border:1px solid;margin:0 4px;box-shadow:0 0 2px;outline:1px solid}",
        ] {
            let html = page(css, nested);
            assert_eq!(cut(&html).as_deref(), Some("\n"), "{css}");
        }
        // The size of an `<svg>` doesn't go by what a property means.
        let html = page(
            "svg{display:block}p{some-future-property:1;direction:rtl}",
            SVG,
        );
        assert_eq!(rules_of(&html).len(), 2);
    }

    /// Assumption 4: borders and newlines were measured in standards mode.
    #[test]
    fn a_page_in_quirks_mode_gets_only_its_sizes() {
        let html = page(
            &format!("svg{{display:block}}{ROW}"),
            &format!("{SVG}{ROWS}<pre>a\n</pre>"),
        );
        let quirks = html.replace("<!doctype html>", "");
        let standards = safe(&html);
        assert!(standards.contains(".row{border-top-color:#d9e2ec}}</style>"));
        assert!(standards.contains("<pre>a</pre>"));
        assert_eq!(
            rules_of(&quirks),
            [
                size("width", "640", "640px"),
                size("height", "208", "208px")
            ]
        );
        assert!(safe(&quirks).contains("<pre>a\n</pre>"));
        let bare = "<pre>a\n</pre>";
        assert_eq!(safe(bare), plain(bare));
    }

    #[test]
    fn sizes_are_written_only_for_svgs_the_rule_can_match() {
        // The reviewer's N3.
        for body in [
            format!("<template>{SVG}</template>"),
            format!("<svg><foreignObject><div>{SVG}</div></foreignObject></svg>"),
        ] {
            let html = page("svg{display:block}", &body);
            assert_eq!(added(&html), None, "{body}");
        }
    }

    /// A page with `head` in its `<head>` and `body` after ASCII filler that
    /// puts it about `at` bytes in.
    fn long(head: &str, at: usize, body: &str) -> String {
        let start =
            format!("<!doctype html><html><head>{head}<style>p{{}}</style></head><body><p>");
        let filler = "a".repeat(at.saturating_sub(start.len() + "</p>".len()));
        format!("{start}{filler}</p>{body}{SVG}</body></html>")
    }

    #[test]
    fn only_a_charset_the_prescan_takes_declares_the_encoding() {
        // A long page whose only non-ASCII text the sheet would move out of
        // what the detector reads (the review of #207, `b-*-40`: from a
        // file, Chromium 153 reads the page as UTF-8 and such an output as
        // windows-1252). Each of these the prescan skips (measured).
        let at = DETECTOR_BYTES - 60;
        for meta in [
            "<meta http-equiv=\"X-UA-Compatible\" content=\"IE=edge\">",
            "<meta http-equiv=\"refresh\" content=\"5\">",
            "<meta http-equiv=\"refresh\" content=\"0; url=/?charset=utf-8\">",
            "<meta http-equiv=\"content-type\" content=\"text/html\">",
            "<meta name=\"charset\" content=\"utf-8\">",
            "<meta charset=\"bogus\">",
            "<meta charset=\"\">",
            "<meta charset=\"cp932\">",
            "<meta http-equiv=\" content-type\" content=\"text/html; charset=utf-8\">",
            "<meta http-equiv=\"content-type\" content=\"text/html; charset\">",
            "<meta http-equiv=\"content-type\" content=\"text/html; charset=bogus\">",
            "<meta charset=\"\" http-equiv=\"content-type\" content=\"text/html; charset=utf-8\">",
        ] {
            let html = long(meta, at, "<p>売上</p>");
            assert_eq!(safe(&html), plain(&html), "{meta}");
        }
        // Each of these it takes: the sheet goes after it.
        for meta in [
            "<meta charset=\"utf-8\">",
            "<meta charset=\" UTF8 \">",
            "<meta charset=\"shift_jis\">",
            "<meta charset=\"utf-16\">",
            "<meta charset=\"x-user-defined\">",
            "<meta charset=\"iso-2022-kr\">",
            "<meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\">",
            "<meta http-equiv=\"content-type\" content=\"text/html; charset = 'utf-8'\">",
            "<meta http-equiv=\"content-type\" content=\"charsetx=1; charset=utf-8\">",
        ] {
            let html = long(meta, at, "<p>売上</p>");
            assert!(
                safe(&html).contains(&format!("{meta}<style>@namespace")),
                "{meta}"
            );
        }
    }

    #[test]
    fn a_meta_is_read_as_the_prescan_reads_it() {
        for (content, label) in [
            ("text/html; charset=utf-8", Some("utf-8")),
            ("text/html; CHARSET = \"shift_jis\" ", Some("shift_jis")),
            ("text/html;charset='euc-jp';x", Some("euc-jp")),
            ("text/html; charset=shift_jis;x", Some("shift_jis")),
            ("charsetx=1; charset=a b", Some("a")),
            ("charset charset=sjis", Some("sjis")),
            ("text/html; charset", None),
            ("text/html; charset=\"shift_jis", None),
            ("text/html; charset=;x", Some("")),
            ("text/html", None),
        ] {
            assert_eq!(extract_charset(content), label, "{content}");
        }
        let meta = |attrs: &str| {
            let html = format!("<!doctype html><html><head><meta {attrs}></head></html>");
            let stop = AtomicBool::new(false);
            let gate = Gate::new(&stop, Duration::from_secs(60));
            let tree = Tree::parse(&html, LIMITS, &gate).unwrap_or_else(|e| panic!("{e}"));
            let head = super::head_of(&tree).unwrap_or_else(|| panic!("{html}"));
            tree.element(tree.nodes[head].children[0])
                .and_then(meta_charset)
                .map(Encoding::name)
        };
        // As Chromium 153 decided each (labels.txt of Q-PKG-10): the prescan
        // then turns UTF-16 into UTF-8 and x-user-defined into windows-1252.
        for (attrs, name) in [
            ("charset=utf-8", Some("UTF-8")),
            ("charset=x-sjis", Some("Shift_JIS")),
            ("charset=windows-31j", Some("Shift_JIS")),
            ("charset=x-euc-jp", Some("EUC-JP")),
            ("charset=iso-2022-jp", Some("ISO-2022-JP")),
            ("charset=hz-gb-2312", Some("replacement")),
            ("charset=utf-16be", Some("UTF-16BE")),
            ("charset=x-user-defined", Some("x-user-defined")),
            ("charset=tis-620", Some("windows-874")),
            ("charset=cp932", None),
            ("charset=utf-7", None),
            ("charset=utf-32", None),
            ("charset=cesu-8", None),
            (
                "charset=\"\" http-equiv=content-type content=\"charset=utf-8\"",
                None,
            ),
            (
                "http-equiv=content-type content=\"charset=shift_jis\" charset=euc-jp",
                Some("EUC-JP"),
            ),
            ("content=\"charset=utf-8\"", None),
        ] {
            assert_eq!(meta(attrs), name, "{attrs}");
        }
    }

    #[test]
    fn the_prescan_reads_past_these_head_elements() {
        // Measured: Chromium 153 reads to a `<meta>` after each of them,
        // past its first 1,024 bytes. The others (`script`, `noscript`,
        // `object`) don't stay in `<head>` in a printer-safe page.
        for before in [
            "<title>t</title>",
            "<base href=\"/\">",
            "<meta name=\"d\" content=\"x\">",
            "<link rel=\"icon\" href=\"/i.png\">",
            "<style>p{}</style>",
        ] {
            let html = format!(
                "<!doctype html><html><head>{before}<meta charset=\"utf-8\"></head>\
                 <body><p>売上</p>{SVG}</body></html>"
            );
            assert!(safe(&html).contains("<style>@namespace"), "{before}");
        }
    }

    #[test]
    fn a_japanese_rails_page_with_no_charset_gets_the_sheet() {
        // The `<head>` Rails 8.1 generates, its stylesheet inlined, no charset.
        let html = format!(
            "<!DOCTYPE html><html><head><title>請求書</title>\
             <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
             <meta name=\"csrf-token\" content=\"x\"><link rel=\"icon\" href=\"/icon.png\">\
             <style>svg{{display:block}}.row{{border-bottom:1px solid #ccc}}</style></head>\
             <body><p class=\"row\">2026年11月分</p>{SVG}</body></html>"
        );
        let out = safe(&html);
        assert!(
            out.contains("<meta name=\"csrf-token\" content=\"x\"><style>@namespace"),
            "{out}"
        );
        assert!(out.contains(AUTOSPACE), "{out}");
        assert!(out.contains("border-top-color:#ccc"), "{out}");
        // A charset, not UTF-8, as written in a UTF-8 String: the sheet after it.
        let sjis = html.replace("<title>", "<meta charset=\"shift_jis\"><title>");
        assert!(safe(&sjis).contains("<title>請求書</title><meta name=\"viewport\""));
        assert!(safe(&sjis).contains("x\"><style>@namespace"));
    }

    #[test]
    fn a_charset_the_prescan_reads_only_at_the_start_keeps_the_page_as_it_was() {
        // After a `<template>`, or in `<body>`, Chromium's prescan finds the
        // `<meta>` only within the first 1,024 bytes, which any rewrite can
        // move it across: none is made.
        for (head, body) in [
            (
                "<title>t</title><template>x</template><meta charset=\"utf-8\">",
                "",
            ),
            ("<title>t</title>", "<meta charset=\"utf-8\">"),
        ] {
            let page = |text: &str| {
                format!(
                    "<!doctype html><html><head>{head}<style>@media screen{{p{{color:red}}}}</style></head>\
                     <body>{body}{text}{SVG}<pre>a\n</pre></body></html>"
                )
            };
            for text in ["売上", "sales"] {
                let html = page(text);
                assert_eq!(safe(&html), plain(&html), "{html}");
                // Without the `<meta>`, the same page is rewritten.
                let bare = html.replace("<meta charset=\"utf-8\">", "");
                assert_ne!(safe(&bare), plain(&bare), "{bare}");
            }
        }
    }

    #[test]
    fn a_late_charset_keeps_an_ascii_page_as_it_was_too() {
        // The review of #207, `a-kr`: an all-ASCII page with `iso-2022-kr`
        // in `<body>`, whose print rules moved the `<meta>` across byte
        // 1,024. Chromium 153 reads the page as `replacement` (one U+FFFD)
        // and such an output as windows-1252. ASCII isn't ASCII in every
        // encoding.
        for label in ["iso-2022-kr", "replacement", "iso-2022-jp"] {
            let html = format!(
                "<!doctype html><html><head><title>t</title>\
                 <style>@media print{{p{{color:red}}}}</style></head>\
                 <body><p>{}</p><meta charset=\"{label}\"><p>x</p>{SVG}</body></html>",
                "a".repeat(900)
            );
            assert_eq!(safe(&html), plain(&html), "{label}");
        }
    }

    #[test]
    fn an_escape_keeps_the_page_as_it_was() {
        // ISO-2022-JP, declared or detected, switches state at an ESC and
        // pairs what follows by bytes a rewrite can move.
        let html = "<!doctype html><html><head><meta charset=\"iso-2022-jp\"><title>t</title>\
            <style media=\"screen\">p::before{content:\"\u{1b}$B\"}</style></head>\
            <body><p>x</p><svg width=\"10\" height=\"10\"></svg></body></html>";
        assert_eq!(safe(html), plain(html));
        let ok = html.replace('\u{1b}', "");
        assert_ne!(safe(&ok), plain(&ok));
    }

    #[test]
    fn a_short_page_whose_silenced_sheet_held_non_ascii_text_is_rewritten() {
        // The review of #207, `short-emptied`: with no `<meta charset>`, a
        // sheet that never applies in print held non-ASCII bytes besides
        // `請求書`. From a file, Chromium 153 reads a page it reads to its end
        // as UTF-8 whenever it has a non-ASCII byte, whichever (648 pairs).
        let html = format!(
            "<!doctype html><html><head><title>t</title>\
             <style media=\"screen\">p::before{{content:\"日本\"}}</style></head>\
             <body><p>請求書</p>{SVG}</body></html>"
        );
        let out = safe(&html);
        assert!(
            out.contains("<style media=\"not all\">/* media: not all */</style>"),
            "{out}"
        );
        assert!(out.contains("<title>t</title><style>@namespace"), "{out}");
        // Its only non-ASCII bytes in the silenced sheet: the page would read
        // as UTF-8, the output as windows-1252.
        let only = html.replace("請求書", "x");
        assert_eq!(safe(&only), plain(&only));
    }

    #[test]
    fn a_page_just_under_the_detectors_window_isnt_read_whole() {
        // Between 258,048 and 262,144 bytes: the detector reads it all, but
        // so near the end of what it reads that its few non-ASCII bytes
        // aren't enough.
        let html = long("<title>売上</title>", DETECTOR_BYTES - 2_000, "");
        let length = plain(&html).len();
        assert!(
            (DETECTOR_WHOLE..DETECTOR_BYTES).contains(&length),
            "{length}"
        );
        assert_eq!(safe(&html), plain(&html));
    }

    #[test]
    fn a_long_page_with_no_charset_keeps_what_the_detector_reads() {
        // Its only non-ASCII text just inside what the detector reads: the
        // sheet would move it out.
        let edge = long("<title>t</title>", DETECTOR_BYTES - 60, "<p>売上</p>");
        assert_eq!(safe(&edge), plain(&edge));
        // All of it past that, with the sheet as without: no non-ASCII read.
        let past = long("<title>t</title>", DETECTOR_BYTES + 10, "<p>売上</p>");
        assert!(safe(&past).contains("<title>t</title><style>@namespace"));
        // Plenty of it early on: the detector reads more than enough either way.
        let title = format!("<title>{}</title>", "売上".repeat(200));
        let early = long(&title, DETECTOR_BYTES, "");
        assert!(safe(&early).contains("</title><style>@namespace"));
        // A few bytes at the start only: refused, the detector's guess from a
        // few bytes moves with them (UTF-8, windows-874, ISO-8859-6 measured).
        let few = long("<title>売上</title>", DETECTOR_BYTES, "");
        assert_eq!(safe(&few), plain(&few));
    }

    #[test]
    fn the_detector_rule() {
        let pad = |n: usize| "a".repeat(n);
        // Short: non-ASCII bytes in both, or in neither.
        assert!(detected_alike("売上", &format!("{}売上", pad(1000))));
        assert!(detected_alike("売上", "売"));
        assert!(detected_alike(&pad(10), "x"));
        assert!(!detected_alike(&pad(10), "売"));
        assert!(!detected_alike("売", &pad(10)));
        // Long: none in what is read, or enough in both.
        let long = pad(DETECTOR_WHOLE + 1);
        assert!(detected_alike(&long, &format!("{long}x")));
        let past = pad(DETECTOR_BYTES);
        assert!(detected_alike(&format!("{past}売"), &format!("{past}x売")));
        let many = "売".repeat(DETECTOR_SAMPLE / 3 + 1);
        assert!(detected_alike(
            &format!("{many}{long}"),
            &format!("x{many}{long}")
        ));
        assert!(!detected_alike(&format!("売{long}"), &format!("x売{long}")));
        let near = DETECTOR_BYTES - 3;
        assert!(!detected_alike(
            &format!("{}売{long}", pad(near)),
            &format!("{}売{long}", pad(near + 1))
        ));
        // The page under the mark, the output over it (#207 review,
        // `w-straddle-end`: 257,950 bytes, one `é`): the size rule goes by
        // the longer of the two, so a few non-ASCII bytes are refused.
        let under = format!("{}é", pad(257_950 - 2));
        assert!(under.len() <= DETECTOR_WHOLE);
        let over = format!("{}{under}", pad(200));
        assert!(over.len() > DETECTOR_WHOLE);
        assert!(!detected_alike(&under, &over));
        // With none in both, or enough in both, it stays.
        assert!(detected_alike(&pad(257_950), &pad(258_150)));
        assert!(detected_alike(
            &format!("{many}{}", pad(257_000)),
            &format!("{many}{}", pad(257_200))
        ));
    }

    /// The second review's pages, as it wrote them: its sheet first, then the
    /// case's own CSS. Its `B`, `ROW`, `PRECSS`, `PAD`, `SVG` and `SHOW`.
    fn reviewed(css: &str, body: &str) -> String {
        page(
            &format!(
                "@font-face{{font-family:\"Noto Sans\";src:url(\"file:///fonts/NotoSans-Regular.ttf\")}}\
                 @page{{size:210mm 297mm;margin:15mm}}html,body{{margin:0}}\
                 body{{font:14px/22px \"Noto Sans\"}}{css}"
            ),
            body,
        )
    }
    const B: &str = "svg{display:block}";
    const ROW_R: &str = ".row{padding:4px 0;border-bottom:4px solid #d33}";
    const PRECSS: &str = "pre{background:#eef2f6;margin:0 0 10px;font:inherit}hr{margin:0 0 10px}";
    const PAD: &str = "code,span{padding:2px 6px;background:#fd0}";
    const SVG_R: &str = "<p>before</p><svg width=\"100\" height=\"50\" viewBox=\"0 0 100 50\">\
                         <rect width=\"100\" height=\"50\" fill=\"#2f6fb0\"/></svg><p>after</p>";
    const SHOW: &str = "document.body.insertAdjacentHTML('beforeend','<p>sheets '+document.styleSheets.length+'</p>')";

    /// `html` is left alone, and `control`, the same page without what the
    /// test is about, isn't: so it is that which stops the pass.
    fn left_alone_for(html: &str, control: &str) {
        assert_eq!(safe(html), plain(html), "{html}");
        assert_ne!(safe(control), plain(control), "{control}");
    }

    /// The second review's blocker 1: inside `<svg>` a `<style>` keeps the
    /// elements in it, and Chrome applies the sheet by its own text only. A
    /// `/*` in one opened a comment that only the pass saw, which hid every
    /// later rule from every guard. Its seven pages, each with the page it is
    /// once the element goes: then the pass reads what Chrome reads.
    #[test]
    fn a_style_with_an_element_in_it_is_left_alone() {
        let hidden = "<svg><style>.x{color:red}<g>/*</g>";
        let shown = "<svg><style>.x{color:red}";
        let pages = [
            // svgstyle-f1
            (
                ROW_R.to_owned(),
                format!(
                    "{hidden}.row{{-webkit-border-before-style:solid;-webkit-border-before-width:4px}}\
                     </style></svg>{ROWS}"
                ),
            ),
            // svgstyle-b2
            (
                PRECSS.to_owned(),
                format!("{hidden}pre{{display:inline}}</style></svg><pre>one\n</pre>tail<hr>"),
            ),
            // svgstyle-head
            (
                B.to_owned(),
                format!("{hidden}head,head *{{display:block}}</style></svg>{SVG_R}"),
            ),
            // svgstyle-b2-dir
            (
                format!("{PRECSS}{PAD}"),
                format!(
                    "{hidden}code{{unicode-bidi:isolate}}</style></svg>\
                     <pre><code>one\ntwo\n</code></pre><hr>"
                ),
            ),
            // min-svgstyle-f1
            (
                ".row{border-bottom:4px solid #d33}".to_owned(),
                "<svg><style><g>/*</g>.row{border-top-style:solid}</style></svg>\
                 <div class=\"row\">a</div>"
                    .to_owned(),
            ),
            // min-svgstyle-b2
            (
                PRECSS.to_owned(),
                "<svg><style><g>/*</g>pre{display:inline}</style></svg><pre>one\n</pre>tail<hr>"
                    .to_owned(),
            ),
            // min-svgstyle-head
            (
                B.to_owned(),
                format!("<svg><style><g>/*</g>head,style{{display:block}}</style></svg>{SVG_R}"),
            ),
        ];
        for (css, body) in pages {
            let html = reviewed(&css, &body);
            assert_eq!(safe(&html), plain(&html), "{body}");
            // Without the element, the rule after it is read, and stops the
            // pass as it would without the `<svg>`.
            let read = reviewed(&css, &body.replace(hidden, shown).replace("<g>/*</g>", ""));
            assert_eq!(safe(&read), plain(&read), "{body}");
        }
        // Any element, in any `<style>` in any namespace, even one that adds
        // no text: what's left is still read as Chrome reads it.
        let svg_rows = format!("{SVG_R}{ROWS}");
        for style in [
            "<svg><style>.x{color:red}<g></g></style></svg>",
            "<svg><style><desc>a</desc>.x{color:red}</style></svg>",
            "<svg><style>.x{color:red}<style>.y{}</style></style></svg>",
            "<math><style><mi>x</mi></style></math>",
            "<svg><foreignObject><math><style><mtext>.x{}</mtext></style></math></foreignObject></svg>",
        ] {
            left_alone_for(
                &reviewed(&format!("{B}{ROW_R}"), &format!("{style}{svg_rows}")),
                &reviewed(
                    &format!("{B}{ROW_R}"),
                    &format!("<svg><style>.x{{color:red}}</style></svg>{svg_rows}"),
                ),
            );
        }
    }

    /// The second review's blocker 2: Chrome runs event handlers, `srcdoc`
    /// documents and `javascript:` URLs when it prints, and each can read
    /// what the pass changed. Its eight pages, each against the page without
    /// the script.
    #[test]
    fn a_script_left_in_an_attribute_leaves_the_page_alone() {
        let b1 = reviewed(B, SVG_R);
        let f1 = reviewed(ROW_R, ROWS);
        let b2 = reviewed(PRECSS, "<pre id=\"p\">one\n</pre><hr>");
        let length = "document.body.insertAdjacentHTML('beforeend','<p>len '+\
                      document.getElementById('p').textContent.length+'</p>')";
        let pages = [
            // js-body-onload-b1
            (
                b1.replace("<body>", &format!("<body onload=\"{SHOW}\">")),
                &b1,
            ),
            // js-svg-onload-b1
            (
                reviewed(
                    B,
                    &SVG_R.replace("<svg ", &format!("<svg onload=\"{SHOW}\" ")),
                ),
                &b1,
            ),
            // js-img-onerror-f1
            (
                reviewed(
                    ROW_R,
                    &format!("{ROWS}<img src=\"data:,\" onerror=\"{SHOW}\">"),
                ),
                &f1,
            ),
            // js-onload-b2
            (
                b2.replace("<body>", &format!("<body onload=\"{length}\">")),
                &b2,
            ),
            // js-srcdoc-b1
            (
                reviewed(
                    B,
                    &format!(
                        "{SVG_R}<iframe srcdoc=\"&lt;script&gt;parent.document.body.insertAdjacentHTML(\
                         'beforeend','&lt;p&gt;sheets '+parent.document.styleSheets.length+\
                         '&lt;/p&gt;')&lt;/script&gt;\"></iframe>"
                    ),
                ),
                &b1,
            ),
            // min-js-onload
            (
                b1.replace(
                    "<body>",
                    "<body onload=\"document.title=document.styleSheets.length;\
                     document.body.append(document.title)\">",
                ),
                &b1,
            ),
            // min-js-srcdoc
            (
                reviewed(
                    B,
                    &format!(
                        "{SVG_R}<iframe srcdoc=\"&lt;script&gt;parent.document.body.append(\
                         parent.document.styleSheets.length)&lt;/script&gt;\"></iframe>"
                    ),
                ),
                &b1,
            ),
            // min-js-iframe-js-url
            (
                reviewed(
                    B,
                    &format!(
                        "{SVG_R}<iframe src=\"javascript:parent.document.body.append(\
                         parent.document.styleSheets.length)\"></iframe>"
                    ),
                ),
                &b1,
            ),
        ];
        for (html, control) in pages {
            left_alone_for(&html, control);
        }
        // Every event handler, `srcdoc` and `javascript:` URL, wherever it is.
        let all = format!("{SVG}{ROWS}<pre>a\n</pre>");
        let control = page(&format!("{B}{ROW}"), &all);
        for extra in [
            "<p onclick=\"x()\">a</p>",
            "<p ONCLICK=\"x()\">a</p>",
            "<details ontoggle=\"x()\" open>d</details>",
            "<my-element onanything=\"x()\"></my-element>",
            "<math onclick=\"x()\"><mi>x</mi></math>",
            "<svg><rect onmouseover=\"x()\"/></svg>",
            "<svg><animate onbegin=\"x()\"/></svg>",
            "<template><p onclick=\"x()\">a</p></template>",
            "<iframe srcdoc=\"\"></iframe>",
            "<div srcdoc=\"x\"></div>",
            "<a href=\"javascript:x()\">a</a>",
            "<a href=\" JAVASCRIPT:x()\">a</a>",
            "<a href=\"java&#9;script:x()\">a</a>",
            "<a href=\"&#1;&#32;java&#10;scr&#13;ipt:x()\">a</a>",
            "<form action=\"javascript:x()\"><button formaction=\"javascript:y()\">b</button></form>",
            "<svg><a href=\"javascript:x()\"><text>a</text></a></svg>",
            "<svg><a xlink:href=\"javascript:x()\"><text>a</text></a></svg>",
            "<svg><set attributeName=\"href\" to=\"javascript:x()\"/></svg>",
            "<iframe src=\"javascript:x()\"></iframe>",
            "<iframe src=\"page.html\"></iframe>",
            "<iframe src=\"data:text/html,a\"></iframe>",
            "<object data=\"chart.svg\" type=\"image/svg+xml\"></object>",
            "<embed src=\"chart.svg\">",
            // Any attribute: which hold URLs differs by element and namespace.
            "<img src=\"data:,\" alt=\"javascript: x\">",
        ] {
            let html = page(&format!("{B}{ROW}"), &format!("{all}{extra}"));
            left_alone_for(&html, &control);
        }
        // Names and values that run nothing.
        for extra in [
            "<a href=\"https://example.com/javascript:\">a</a>",
            "<a href=\"#javascript:x\">a</a>",
            "<p title=\"javascript\">a</p>",
            "<p data-onclick=\"x()\" x-on:click=\"x()\" @click=\"x()\">a</p>",
            "<iframe></iframe>",
            "<img src=\"data:,\" alt=\"about javascript: x\">",
        ] {
            let html = page(&format!("{B}{ROW}"), &format!("{all}{extra}"));
            assert_ne!(safe(&html), plain(&html), "{extra}");
        }
    }

    #[test]
    fn a_javascript_url_is_what_the_url_parser_reads_as_one() {
        for value in [
            "javascript:x",
            "JavaScript:x",
            " JAVASCRIPT:x",
            "java\tscript:x",
            "java\nscr\ript:",
            "\u{0}\u{1f} \tjavascript:",
            "javascript:",
        ] {
            assert!(javascript_url(value), "{value:?}");
        }
        for value in [
            "",
            "javascript",
            "javascript x:",
            "xjavascript:",
            "java script:",
            "\u{a0}javascript:",
            "java\u{1}script:",
            "data:,javascript:",
            "https://a/javascript:",
        ] {
            assert!(!javascript_url(value), "{value:?}");
        }
    }

    /// The pages of N8: one element with `classes` classes, held against
    /// `rules` rules that each name a class it doesn't have, so every rule
    /// reads all of its `class` again. The element is `<head>` (which a rule
    /// that shows something may not match), one a border colour can't be
    /// copied onto (from rules that set their top border too, so there are
    /// no copies to run out of room for), and a `<pre>` (which a rule with
    /// `display: inline` may not match).
    fn class_pages(classes: usize, rules: usize) -> [String; 3] {
        let class: String = (0..classes).map(|i| format!("x{i} ")).collect();
        let page_of = |rule: &str, body: &str| {
            let css: String = (0..rules).map(|i| format!(".c{i}{{{rule}}}")).collect();
            page(&format!("svg{{display:block}}{css}"), body).replace("CLASSES", &class)
        };
        [
            page_of("display:block", SVG).replace("<head>", &format!("<head class=\"{class}\">")),
            page_of(
                "border-bottom:1px solid red;border-top:0",
                &format!("{SVG}<input class=\"CLASSES\">"),
            ),
            page_of(
                "display:inline",
                &format!("{SVG}<pre class=\"CLASSES\">a\n</pre>"),
            ),
        ]
    }

    /// The reviewer's N8: matching a selector's classes reads the element's
    /// `class` once per class, and the steps say so.
    #[test]
    fn matching_classes_is_counted() {
        for html in class_pages(1_000, 1_000) {
            let settled = plain(&html);
            let stop = AtomicBool::new(false);
            let gate = Gate::new(&stop, Duration::from_secs(600));
            let mut tree = Tree::parse(&settled, LIMITS, &gate).unwrap_or_else(|e| panic!("{e}"));
            let mut work = Work {
                steps: 0,
                gate: &gate,
            };
            assert!(matches!(
                rewrite_within(&mut tree, true, &mut work),
                Ok(true)
            ));
            // A thousand rules, each reading the 4,890 bytes of `class`.
            assert!(work.steps > 1_000 * 4_890 / 16, "{}", work.steps);
            assert!(work.steps < MAX_STEPS);
        }
    }

    /// N8's timing: ten thousand classes against ten thousand rules was
    /// 600 MB of reading at each place with nothing counted, so neither the
    /// steps nor the deadline stopped it. Now the deadline is seen within a
    /// few thousand steps of passing, and the render ends with the page's
    /// time-limit error (Q-PKG-17 (e); before, the page went out as it was,
    /// which made the output depend on the machine's speed).
    #[test]
    fn many_classes_against_many_rules_keep_the_deadline() {
        for html in class_pages(10_000, 10_000) {
            let settled = plain(&html);
            let stop = AtomicBool::new(false);
            let wide = Gate::new(&stop, Duration::from_secs(600));
            let screen = |tree: &mut Tree| tree.to_html(WIDE, &wide).map(drop);
            let started = std::time::Instant::now();
            let gate = Gate::new(&stop, Duration::from_millis(500));
            let result = super::super::printer_safe(&settled, LIMITS, WIDE, &gate, screen);
            let took = started.elapsed();
            // The deadline, or the steps on a machine fast enough to use them
            // all within it: never a rewrite, and never the page as it was
            // once the deadline has passed (main's behaviour before Q-PKG-17
            // (e), which this would let through if it took any `Ok(None)`).
            match result {
                Err(Error::PageTimeLimit) => {}
                Ok(None) => assert!(
                    took < Duration::from_millis(500),
                    "the page as it was after the deadline, at {took:?}"
                ),
                other => panic!("{other:?}"),
            }
            assert!(took < Duration::from_secs(3), "{took:?}");
            // With all the time it needs, the steps run out. (Started near the
            // end of the budget, so as not to spend all of it here.)
            let mut tree = Tree::parse(&settled, LIMITS, &wide).unwrap_or_else(|e| panic!("{e}"));
            let mut work = Work {
                steps: MAX_STEPS - (1 << 20),
                gate: &wide,
            };
            assert!(matches!(
                rewrite_within(&mut tree, true, &mut work),
                Err(Stop::Budget)
            ));
        }
    }

    /// N8's other loop: each `<svg>`'s size was held against every size
    /// collected so far, uncounted, past the most the sheet can hold.
    #[test]
    fn many_svg_sizes_are_collected_in_few_steps() {
        let body: String = (0..50_000)
            .map(|i| format!("<svg width=\"{i}\"></svg>"))
            .collect();
        let html = page("svg{display:block}", &body);
        let settled = plain(&html);
        let stop = AtomicBool::new(false);
        let gate = Gate::new(&stop, Duration::from_secs(600));
        let tree = Tree::parse(&settled, LIMITS, &gate).unwrap_or_else(|e| panic!("{e}"));
        let mut work = Work {
            steps: 0,
            gate: &gate,
        };
        let started = std::time::Instant::now();
        let facts = facts(&tree, &mut work)
            .unwrap_or_else(|_| panic!("stopped"))
            .unwrap_or_else(|| panic!("left alone"));
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        // One past what the sheet holds: then there is no sheet.
        assert_eq!(facts.sizes.len(), MAX_RULES + 1);
        assert!(work.steps < 4 * 50_000, "{}", work.steps);
        assert_eq!(safe(&html), settled);
    }

    /// What the output's `<head>` holds, for a page with `head` in it.
    fn head_of(head: &str, body: &str) -> String {
        let html = format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>t</title>{head}</head>\
             <body>{body}</body></html>"
        );
        let out = safe(&html);
        let from = out.find("<title>t</title>").unwrap() + "<title>t</title>".len();
        out[from..out.find("</head>").unwrap()].to_owned()
    }

    #[test]
    fn print_media_is_resolved_in_sheets_and_attributes() {
        assert_eq!(
            head_of(
                "<style>@media print { p { color: red } }</style>",
                "<p>a</p>"
            ),
            "<style>@media all { p { color: red } }</style>"
        );
        assert_eq!(
            head_of(
                "<style media=\"print\">p { color: red }</style>\
                 <style media=\"print and (min-width: 1px)\">p { color: blue }</style>",
                "<p>a</p>"
            ),
            "<style media=\"all\">p { color: red }</style>\
             <style media=\"all and (min-width: 1px)\">p { color: blue }</style>"
        );
        // A `<link>` to a sheet is CSS that wasn't read: nothing is resolved,
        // the link's own `media` included (the review of #200, B2), unless
        // Chrome never applies it in print; its `media` stays even then.
        let html = page("@media print { p { color: red } }", "<p>a</p>").replace(
            "<style>",
            "<link rel=\"stylesheet\" href=\"a.css\" media=\"print\"><style>",
        );
        assert_eq!(safe(&html), plain(&html));
        let html = html.replace("media=\"print\"", "media=\"screen\"");
        let out = safe(&html);
        assert!(
            out.contains("media=\"screen\"><style>@media all {"),
            "{out}"
        );
        // A link that isn't to a sheet is no CSS, and stays as it is.
        assert_eq!(
            head_of(
                "<link rel=\"preload\" href=\"a.css\" media=\"screen\"><style>@media print{}</style>",
                "<p>a</p>"
            ),
            "<link rel=\"preload\" href=\"a.css\" media=\"screen\"><style>@media all{}</style>"
        );
        // Nothing about the type: the page is as it was.
        let html = page("@media (min-width: 600px) { p { color: red } }", "<p>a</p>");
        assert_eq!(safe(&html), plain(&html));
    }

    #[test]
    fn a_sheet_that_never_applies_in_print_is_silenced() {
        assert_eq!(
            head_of(
                "<style media=\"screen\">p { color: red }</style>",
                "<p>a</p>"
            ),
            "<style media=\"not all\">/* media: not all */</style>"
        );
        assert_eq!(
            head_of(
                "<style media=\"screen, tv\">p { color: red }</style>",
                "<p>a</p>"
            ),
            "<style media=\"not all, tv\">p { color: red }</style>",
            "tv isn't `not all`: that sheet is only resolved"
        );
        // A sheet that may be shown keeps its text.
        for shown in [
            "style { display: block }",
            "* { display: inline }",
            "head > * { all: unset }",
            "@media all { :not(p) { display: contents } }",
        ] {
            let out = head_of(
                &format!(
                    "<style>{shown}</style><style media=\"screen\">p {{ color: red }}</style>"
                ),
                "<p>a</p>",
            );
            assert!(
                out.contains("<style media=\"not all\">p { color: red }</style>"),
                "{shown}: {out}"
            );
        }
        // CSS the pass can't see all of: the text stays.
        for unseen in ["@import url(x.css);", "@whatever { }"] {
            let out = head_of(
                &format!(
                    "<style>{unseen}</style><style media=\"screen\">p {{ color: red }}</style>"
                ),
                "<p>a</p>",
            );
            assert!(out.contains(">p { color: red }</style>"), "{unseen}: {out}");
        }
        let out = head_of(
            "<link rel=\"stylesheet\" href=\"x.css\"><style media=\"screen\">p { color: red }</style>",
            "<p>a</p>",
        );
        assert!(out.contains(">p { color: red }</style>"), "{out}");
        // An empty sheet stays empty, so `:empty` says what it said.
        assert_eq!(
            head_of("<style media=\"screen\"></style>", "<p>a</p>"),
            "<style media=\"not all\"></style>"
        );
    }

    #[test]
    fn a_selector_on_media_keeps_the_attributes() {
        let out = head_of(
            "<style media=\"print\">p { color: red }</style>\
             <style>style[media=print] + style { color: blue } @media print { b { color: red } }</style>",
            "<p>a</p>",
        );
        assert_eq!(
            out,
            "<style media=\"print\">p { color: red }</style>\
             <style>style[media=print] + style { color: blue } @media all { b { color: red } }</style>"
        );
        // The sheet that never applies is still silenced: no selector sees text.
        let out = head_of(
            "<style media=\"screen\">p { color: red }</style><style>[media] { color: blue }</style>",
            "<p>a</p>",
        );
        assert_eq!(
            out,
            "<style media=\"screen\">/* media: not all */</style><style>[media] { color: blue }</style>"
        );
    }

    #[test]
    fn print_media_is_left_alone_where_the_pass_is() {
        // An event handler, a frame: Chrome may run them when it prints.
        // (`<script>` is gone before the pass: the screen removes it.)
        for body in [
            "<p onclick=\"x()\">a</p>",
            "<iframe src=\"x.html\"></iframe>",
        ] {
            let html = page("@media print { p { color: red } }", body);
            assert_eq!(safe(&html), plain(&html), "{body}");
        }
    }

    #[test]
    fn print_media_is_bounded_like_the_rest() {
        // Many queries in one list, each resolved on its own.
        let list = vec!["print"; 1 << 16].join(",");
        let html = page(
            &format!("@media {list} {{ p {{ color: red }} }}"),
            "<p>a</p>",
        );
        let out = safe(&html);
        assert_eq!(out.matches("all,").count(), (1 << 16) - 1);
        // Past the pass's budget the page goes out as it was (`rewrite` says
        // nothing changed); `media::tests` holds the budget and the nesting
        // bound, which a page can't reach: the screen refuses CSS nested
        // deeper than `MAX_NESTING` with a typed error first.
    }

    #[test]
    fn ideographs_get_chromes_autospace() {
        assert_eq!(rules_of(&page("", "<p>2026年度</p>")), [AUTOSPACE]);
        assert_eq!(rules_of(&page("", "<p>カタカナ abc</p>")), [AUTOSPACE]);
        assert_eq!(rules_of(&page("", "<p>ｱ half-width</p>")), [AUTOSPACE]);
        assert_eq!(rules_of(&page("", "<p>\u{20000}</p>")), [AUTOSPACE]);
        // With the other rules, last.
        assert_eq!(
            rules_of(&page(ROW, &format!("{ROWS}<p>年</p>"))),
            [".row{border-top-color:#d9e2ec}", AUTOSPACE]
        );
        // Latin, Greek, Hangul: nothing.
        for text in ["2026 年", "abc", "Ελληνικά", "한국어", "é—ü"] {
            if text.contains('年') {
                continue;
            }
            assert_eq!(
                rules_of(&page("", &format!("<p>{text}</p>"))),
                Vec::<String>::new(),
                "{text}"
            );
        }
        // Where the sheet can't go, it doesn't.
        assert_eq!(
            rules_of(&page("html:has(p) p { color: red }", "<p>年</p>")),
            Vec::<String>::new()
        );
        let html = page("", "<p onclick=\"x()\">年</p>");
        assert_eq!(safe(&html), plain(&html));
    }

    /// The review of #200, B1: Chromium 153 prints a `<style>`'s text where a
    /// rule shows it. Measured (review-200 pages, `page.pdf`): with
    /// `head,style{display:block}` it prints "@media print { .a { color: red
    /// } }" from the page, so the output must say `print` too; the same for
    /// `<style style="display:block">` in `<body>`, and for a page whose
    /// linked sheet, which surimono didn't get, holds `head,style{display:block}`.
    #[test]
    fn a_style_that_may_be_shown_keeps_its_text() {
        let shown = "<style>head,style{display:block;font:12px monospace;white-space:pre}</style>\
                     <style>@media print { .a { color: red } }</style>\
                     <style media=\"screen\">.b{color:red}</style>";
        let out = head_of(shown, "<p class=a>alpha</p>");
        assert!(
            out.contains("<style>@media print { .a { color: red } }</style>"),
            "{out}"
        );
        // Its text stays, shown; its `media`, which nothing reads, is
        // resolved (`screen` and `not all` are both off in print).
        assert!(
            out.contains("<style media=\"not all\">.b{color:red}</style>"),
            "{out}"
        );
        let body = page(
            "",
            "<p class=a>alpha</p><style style=\"display:block\">@media print { .a { color: red } }</style>\
             <style media=\"screen\" style=\"display:block\">.b{color:red}</style>",
        );
        let out = safe(&body);
        assert!(
            out.contains(">@media print { .a { color: red } }</style>"),
            "{out}"
        );
        assert!(out.contains(">.b{color:red}</style>"), "{out}");
        // A shown `<style>` keeps its text; one that isn't is still resolved.
        let out = head_of(
            "<style>style.k{display:block}</style><style class=k>@media print{.a{}}</style>\
             <style>@media print{.b{}}</style>",
            "<p>a</p>",
        );
        assert!(
            out.contains(
                "<style class=\"k\">@media print{.a{}}</style><style>@media all{.b{}}</style>"
            ),
            "{out}"
        );
        // CSS that wasn't read may show it: nothing is rewritten.
        let linked = "<!doctype html><html><head><meta charset=\"utf-8\"><title>t</title>\
             <link rel=\"stylesheet\" href=\"u-link-show.css\">\
             <style>@media print{.a{color:red}}</style><style media=\"screen\">.b{}</style>\
             </head><body><p class=a>alpha</p></body></html>";
        assert_eq!(safe(linked), plain(linked));
        for unread in ["@import url(x.css);", "@whatever {}"] {
            let html = page(
                &format!("{unread} @media print {{ p {{ color: red }} }}"),
                "<p>a</p>",
            );
            assert_eq!(safe(&html), plain(&html), "{unread}");
        }
    }

    /// The review of #200, B3: `attr(media)` reads the attribute. Measured in
    /// Chromium 153: `style::before{content:"media=" attr(media)}` on a shown
    /// `<style media="print">` prints "media=print" from the page.
    #[test]
    fn an_attr_of_media_keeps_the_attributes() {
        for reads in [
            "style::before{content:\"media=\" attr(media)}",
            "p{--m: attr(MEDIA)}",
            "p{--m: var(--x, attr(media))}",
            "@media print { p { & b { width: attr(media type(<length>)) } } }",
            "p{content: \\61 ttr(media)}",
            "p{content: attr(*|media)}",
            "p{--m: { attr(media) }}",
        ] {
            let out = head_of(
                &format!("<style>{reads}</style><style media=\"print\">.a{{}}</style>"),
                "<p>a</p>",
            );
            assert!(
                out.ends_with("<style media=\"print\">.a{}</style>"),
                "{reads}: {out}"
            );
        }
        // In a `style` attribute.
        let html = page("", "<p style=\"--m: attr(media)\">a</p>")
            .replace("<style></style>", "<style media=\"print\">.a{}</style>");
        assert!(safe(&html).contains("<style media=\"print\">.a{}</style>"));
        // Other attributes, and `media` outside `attr()`, don't count.
        for fine in [
            "p{content: attr(data-media)}",
            "p{content: \"attr(media)\"}",
            ".media{} p{--media: 1}",
        ] {
            let out = head_of(
                &format!("<style>{fine}</style><style media=\"print\">.a{{}}</style>"),
                "<p>a</p>",
            );
            assert!(
                out.ends_with("<style media=\"all\">.a{}</style>"),
                "{fine}: {out}"
            );
        }
    }

    /// The review of #200, B2: a linked sheet surimono wasn't given may
    /// select on `media`. Measured in Chromium 153: with
    /// `html:has(style[media=print]) .a { color: red }` in the linked file,
    /// `.a` prints `rgb(255, 0, 0)` from the page, so the attribute must stay.
    #[test]
    fn an_unread_sheet_keeps_the_attributes() {
        let html = "<!doctype html><html><head><meta charset=\"utf-8\"><title>t</title>\
             <link rel=\"stylesheet\" href=\"u-link-sel.css\"><style media=\"print\">.b{color:blue}</style>\
             </head><body><p class=a>alpha</p><p class=b>bravo</p></body></html>";
        assert_eq!(safe(html), plain(html));
        assert!(safe(html).contains("<style media=\"print\">.b{color:blue}</style>"));
    }

    /// Q-PKG-08: CSS Chrome never applies in print counts as read for print
    /// media, and only for it (the other rewrites hold on screen too).
    /// Each form measured in Chromium 153 (`q-pkg-08-probe`).
    #[test]
    fn a_sheet_chrome_never_prints_counts_as_read() {
        let sheet = "<style>@media print{.a{color:red}}</style>";
        let resolved = "<style>@media all{.a{color:red}}</style>";
        for never in [
            "<link rel=stylesheet href=a.css media=screen>",
            "<link rel=stylesheet href=a.css media=\"only screen and (min-width: 1px)\">",
            "<link rel=stylesheet href=a.css media=\"not all\">",
            "<link rel=stylesheet href=a.css disabled>",
            "<link rel=stylesheet href=a.css disabled=false>",
            "<link rel=\"alternate stylesheet\" title=x href=a.css>",
            "<link rel=\"STYLESHEET ALTERNATE\" href=a.css>",
            "<link rel=\"alternate stylesheet\" title=x href=a.css>\
             <link rel=\"alternate stylesheet\" title=y href=b.css>",
            "<link rel=stylesheet href=a.css type=text/plain>",
            "<link rel=stylesheet href=a.css type=x>",
            "<link rel=stylesheets href=a.css>",
            "<template><link rel=stylesheet href=a.css></template>",
            "<style>@import url(a.css) screen;</style>",
            "<style>a{} @import url(a.css);</style>",
            "<style>@media all { @import url(a.css); }</style>",
            "<style media=screen>@import url(a.css);</style>",
        ] {
            let out = head_of(
                &format!("{never}{sheet}"),
                &format!("{SVG}<p class=a>a</p>"),
            );
            assert!(out.contains(resolved), "{never}: {out}");
            // The others stay as they were: no added sheet.
            assert!(!out.contains("@layer{"), "{never}: {out}");
        }
        for applies in [
            "<link rel=stylesheet href=a.css>",
            "<link rel=stylesheet href=a.css media=print>",
            "<link rel=stylesheet href=a.css media=\"screen, speech\">",
            "<link rel=stylesheet href=a.css type=\"text/css; charset=utf-8\">",
            "<link rel=stylesheet href=a.css type=\"\">",
            "<link rel=stylesheet href=a.css type=\"text/cssx\">",
            // The #209 review, B3: Chromium strips U+000B from a `type`.
            "<link rel=stylesheet href=a.css type=\"&#11;\">",
            "<link rel=stylesheet href=a.css type=\"&#11;&#11;\">",
            "<link rel=stylesheet href=a.css type=\"&#xA0;\">",
            "<link rel=stylesheet href=a.css type=\"Text/Plain\">",
            "<link rel=stylesheet href=a.css type=\" text/plain\">",
            "<link rel=\"x stylesheet\" href=a.css>",
            // An alternate sheet applies once its set is chosen.
            "<link rel=stylesheet title=x href=b.css><link rel=\"alternate stylesheet\" title=x href=a.css>",
            "<style title=x></style><link rel=\"alternate stylesheet\" title=x href=a.css>",
            "<link rel=\"alternate stylesheet\" title=x href=a.css><meta http-equiv=Default-Style content=x>",
            "<style>@import url(a.css);</style>",
            "<style>@import url(a.css) print;</style>",
            "<style>a::bogus{} @import url(a.css);</style>",
            "<style media=print>@import url(a.css);</style>",
        ] {
            let out = head_of(&format!("{applies}{sheet}"), "<p class=a>a</p>");
            assert!(out.contains(sheet), "{applies}: {out}");
        }
        let svg = head_of(sheet, "<svg><link rel=stylesheet href=a.css></link></svg>");
        assert_eq!(svg, sheet);
        let svg = head_of(sheet, "<svg><style>@import url(a.css);</style></svg>");
        assert_eq!(svg, sheet);
        // The #209 review, B2: what names a set in the body or in another
        // namespace, measured or taken wide.
        let alternate = "<link rel=\"alternate stylesheet\" title=x href=a.css>";
        for names in [
            "<svg width=0 height=0><style title=x></style></svg>",
            "<svg width=0 height=0><style title=y/></svg>",
            "<math><style title=x></style></math>",
            "<template><style title=x></style></template>",
            "<style title=x></style>",
            "<svg><link title=x></link></svg>",
            "<svg><link rel=\"alternate stylesheet\" title=x></link></svg>",
            "<meta http-equiv=default-style content=x>",
            "<svg><meta http-equiv=\"DEFAULT-STYLE\" content=x></meta></svg>",
            "<meta http-equiv=\" default-style\t\" content=x>",
        ] {
            let out = head_of(&format!("{alternate}{sheet}"), &format!("<p>a</p>{names}"));
            assert!(out.contains(sheet), "{names}: {out}");
        }
        let out = head_of(&format!("{alternate}{sheet}"), "<p title=x>a</p>");
        assert!(out.contains(resolved), "{out}");
    }

    #[test]
    fn only_sheets_chrome_applies_are_resolved() {
        let html = page(
            "",
            "<svg><style>@media print{}</style></svg><math><style>@media print { x }</style></math>",
        );
        let out = safe(&html);
        assert!(
            out.contains("<svg><style>@media all{}</style></svg>"),
            "{out}"
        );
        assert!(
            out.contains("<math><style>@media print { x }</style></math>"),
            "{out}"
        );
    }
}
