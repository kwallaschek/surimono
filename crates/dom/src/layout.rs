//! Layout queries answered from a real layout (E3-00 prototype, internal).
//!
//! This file is the seam between the bindings and whatever lays the page
//! out. It knows when a layout is needed and when one is stale, and asks an
//! engine for a [`Laid`] page through [`Engine`]; it names no type of any
//! layout engine but the font context and the Raikiri setup in
//! [`LayoutSetup`]. The engines are Blitz, in `layout_blitz.rs`, the layout
//! fulgur 0.40 prints with, and with the `raikiri` feature Raikiri, in
//! `layout_raikiri.rs`, fulgur-raikiri's (E3-R1).
//!
//! `DESIGN.md`, "Layout queries (phase 3)", has the reasons and the costs.

use std::rc::Rc;

use blitz_dom::FontContext;
use surimono_webidl::runtime::{BindingError, BindingResult, ObjectId};

use crate::DomError;
use crate::document::{Document, LayoutPolicy};
use crate::layout_blitz::Blitz;
#[cfg(feature = "raikiri")]
use crate::layout_raikiri::Raikiri;
use crate::window::WindowSize;

/// What a real layout is run against, apart from the viewport, which is the
/// window (`DomRuntime::set_window_size`, `window.rs`): one size for the
/// layout and for what scripts read. Internal: the phase-3 public API waits
/// for checkpoint 3, and the facade doesn't hand this out.
#[doc(hidden)]
#[derive(Clone)]
pub struct LayoutSetup {
    /// Which engine lays the page out, with its fonts.
    pub engine: LayoutEngine,
}

/// The engine behind [`LayoutSetup`], with what it measures text with.
/// Internal, like the setup.
#[doc(hidden)]
#[derive(Clone)]
pub enum LayoutEngine {
    /// Blitz, the E3-00 prototype, with the fonts text is measured with:
    /// build the context with `system_fonts: false` from the same font
    /// bytes the printer gets.
    Blitz(Box<FontContext>),
    /// Raikiri (E3-R1), with its fonts and page.
    #[cfg(feature = "raikiri")]
    Raikiri(crate::layout_raikiri::RaikiriSetup),
}

impl std::fmt::Debug for LayoutEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Blitz(_) => f.write_str("Blitz"),
            #[cfg(feature = "raikiri")]
            Self::Raikiri(setup) => f.debug_tuple("Raikiri").field(setup).finish(),
        }
    }
}

impl LayoutSetup {
    /// Blitz's fonts, if it is the engine.
    pub(crate) fn blitz_fonts(&self) -> Option<&FontContext> {
        match &self.engine {
            LayoutEngine::Blitz(fonts) => Some(fonts.as_ref()),
            #[cfg(feature = "raikiri")]
            LayoutEngine::Raikiri(_) => None,
        }
    }

    /// The Raikiri engine's setup, if it is the engine.
    #[cfg(feature = "raikiri")]
    pub(crate) fn raikiri(&self) -> Option<&crate::layout_raikiri::RaikiriSetup> {
        match &self.engine {
            LayoutEngine::Raikiri(setup) => Some(setup),
            LayoutEngine::Blitz(_) => None,
        }
    }
}

impl std::fmt::Debug for LayoutSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayoutSetup")
            .field("engine", &self.engine)
            .finish_non_exhaustive()
    }
}

/// A rectangle in CSS pixels, in viewport coordinates. Nothing scrolls, so
/// those are the document's too.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BoxRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A layout engine, as the bindings see one: it turns the page as it is now
/// into a [`Laid`] page. Everything it needs comes in through the two
/// arguments: the tree, the sheets and the style attributes from the page,
/// the viewport and the fonts from the setup.
pub(crate) trait Engine {
    /// Lays `page` out. `Ok(None)` for a page with nothing to lay out (no
    /// root element, no setup for this engine). [`EngineError::Refused`]
    /// when the engine refuses the page (too much for one layout): queries
    /// then answer as with no box, and the page counts the refusal. Any
    /// other error ends the script's call; the engine looks at the page's
    /// deadline (`Document::poll`) wherever its own work can be cut.
    fn lay_out(page: &Document, setup: &LayoutSetup) -> EngineResult;
}

/// What [`Engine::lay_out`] gives.
pub(crate) type EngineResult = Result<Option<Box<dyn Laid>>, EngineError>;

/// Why an engine gave no layout.
#[derive(Debug)]
pub(crate) enum EngineError {
    /// The page is over one of the engine's bounds and is not laid out:
    /// queries answer as with no box, and the reason is counted
    /// ([`LayoutRefusals`]) so that a caller can tell a refused page from
    /// boxes that are really empty.
    Refused(LayoutRefusal),
    /// Thrown into the script, as a native's error is: the time limit.
    Binding(BindingError),
    /// Fatal to the call: the engine failed on this page. Only the Raikiri
    /// engine reports one.
    #[cfg_attr(not(feature = "raikiri"), allow(dead_code))]
    Fault(DomError),
}

/// Why a page was not laid out, as counted in [`LayoutRefusals`]. Internal,
/// like the layout itself.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayoutRefusal {
    /// More elements and text nodes than one layout takes.
    Nodes,
    /// More text than one layout takes.
    Text,
    /// More attribute text than one layout takes, or a style attribute
    /// over the bounds a `style` read has.
    Attributes,
    /// More style sheet text than one layout takes, or style (sheets and
    /// style attributes together) over the shape bounds (`sheet_screen.rs`).
    Sheets,
    /// A box or a length as far out as the engine lays out (Raikiri's
    /// 10,000,000 px), where its numbers aren't the page's.
    TooFar,
    /// A box cut at the top of the page the engine measures on.
    AboveTop,
    /// One of the engine's own bounds: pages, fragments, rules, a
    /// paragraph's size, the depth of boxes.
    EngineBound,
    /// A page whose shape would make one layout take longer than a layout
    /// may (`layout_raikiri.rs`, the cost estimate).
    Cost,
}

impl LayoutRefusal {
    const ALL: [Self; 8] = [
        Self::Nodes,
        Self::Text,
        Self::Attributes,
        Self::Sheets,
        Self::TooFar,
        Self::AboveTop,
        Self::EngineBound,
        Self::Cost,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|&r| r == self).unwrap_or(0)
    }
}

/// How many layouts of a document were refused, by reason. Internal.
#[doc(hidden)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutRefusals {
    counts: [u64; LayoutRefusal::ALL.len()],
}

impl LayoutRefusals {
    /// Refusals for `reason`.
    pub fn count(&self, reason: LayoutRefusal) -> u64 {
        self.counts[reason.index()]
    }

    /// Refusals for any reason.
    pub fn total(&self) -> u64 {
        self.counts.iter().sum()
    }

    pub(crate) fn add(&mut self, reason: LayoutRefusal) {
        let c = &mut self.counts[reason.index()];
        *c = c.saturating_add(1);
    }
}

impl From<BindingError> for EngineError {
    fn from(e: BindingError) -> Self {
        Self::Binding(e)
    }
}

/// A page that has been laid out: what queries are answered from until the
/// page changes. Nodes are the page's node ids, never the engine's.
///
/// The prototype has one question. E3-01 and E3-02 add the others here and
/// nowhere else: client rectangles of inline content, padding, border and
/// content sizes, a computed value by property name, a media query, a hit
/// test.
pub(crate) trait Laid {
    /// The border box of page node `node`, as laid out, before any pixel
    /// snapping. `None` for a node with no box of its own.
    fn border_box(&self, node: usize) -> Option<BoxRect>;

    /// `offsetLeft` and `offsetTop` of page node `node`, before rounding
    /// (CSSOM View §7, but from the edge Chromium measures from where the
    /// offset parent is `body`: `layout_raikiri.rs`).
    /// `None` where the engine doesn't answer them: zeros. Blitz doesn't.
    fn offset_position(&self, _node: usize) -> Option<(f64, f64)> {
        None
    }

    /// The size `offsetWidth` and `offsetHeight` round (CSSOM View §7): the
    /// border box as laid out, before any transform. `None` where the engine
    /// has no size apart from [`Laid::border_box`]'s. Blitz has none.
    fn offset_size(&self, _node: usize) -> Option<(f64, f64)> {
        None
    }

    /// The viewport laid out in, in whole CSS px, where it isn't the window:
    /// Raikiri's page area, which an author `@page` can change. `None`: the
    /// window. Blitz lays out in the window.
    fn viewport(&self) -> Option<(f64, f64)> {
        None
    }
}

/// A length as the whole number of pixels `offsetLeft` and its like answer,
/// as Chromium 153 has them: first in whole 1/64 px, as it lays out, with
/// the fraction cut off toward zero (`left: -0.51px` is -0.5 px there, and
/// `width: 4.49px` 4.484375: the `round-trunc` probe), then the nearest
/// whole number, and of two equally near the greater (`fractions`: -2.5 is
/// -2, 2.5 is 3). CSSOM View §7 doesn't say how. The engines lay out in
/// `f32`, whose last bits are noise: a hair away from zero (3/1000 of a
/// 1/64 px) is added before the cut, so that a height of 22.4999985 is 22.5
/// again, and `left: 2.4999px` still 2.484375 as in Chromium.
fn whole(v: f64) -> f64 {
    let units = v * 64.0;
    let hair: f64 = 3e-3;
    let snapped = (units + hair.copysign(units)).trunc() / 64.0;
    (snapped + 0.5).floor()
}

/// The last layout and what it was made from.
pub(crate) struct Current {
    /// The page's `(version, layout_epoch)` and window then.
    stamp: (u64, u64, WindowSize),
    /// `None` if the engine refused the page or had nothing to lay out.
    laid: Option<Box<dyn Laid>>,
}

impl Document {
    /// One number of an element's box, for the glue: 0 to 3 are
    /// `getBoundingClientRect`'s x, y, width and height, 4 and 5
    /// `offsetWidth` and `offsetHeight`, 6 and 7 `offsetLeft` and
    /// `offsetTop`. Zero under any policy but [`LayoutPolicy::Real`], and for
    /// an element with no box.
    pub(crate) fn layout_number(&mut self, this: ObjectId, which: u32) -> BindingResult<f64> {
        let id = self.node_of(this)?;
        if self.layout != LayoutPolicy::Real {
            return Ok(0.0);
        }
        self.ensure_layout()?;
        let laid = self.current_layout.as_ref().and_then(|c| c.laid.as_ref());
        if which == 6 || which == 7 {
            let at = laid.and_then(|l| l.offset_position(id)).unwrap_or_default();
            // Integers, as offsetWidth is.
            return Ok(whole(if which == 6 { at.0 } else { at.1 }));
        }
        if which == 4 || which == 5 {
            // CSSOM View §7: the border edge size as an integer, which no
            // transform changes.
            let size = laid
                .and_then(|l| {
                    l.offset_size(id)
                        .or_else(|| l.border_box(id).map(|b| (b.width, b.height)))
                })
                .unwrap_or_default();
            return Ok(whole(if which == 4 { size.0 } else { size.1 }));
        }
        let Some(b) = laid.and_then(|l| l.border_box(id)) else {
            return Ok(0.0);
        };
        Ok(match which {
            0 => b.x,
            1 => b.y,
            2 => b.width,
            3 => b.height,
            _ => 0.0,
        })
    }

    /// The size of the viewport of document `this`'s window, for the glue:
    /// `which` 0 is the width, 1 the height, in CSS px (`window.rs`). The
    /// page's is the window, or under [`LayoutPolicy::Real`] the viewport
    /// the layout ran in, which runs a layout if the last one is stale; a
    /// frame's is its `<iframe>`'s size from its attributes; a document with
    /// no browsing context (made by a script, or a removed frame's) has 0.
    pub(crate) fn window_number(&mut self, this: ObjectId, which: u32) -> BindingResult<f64> {
        let doc = self.node_of(this)?;
        let (width, height) = self.viewport_of(doc)?;
        Ok(if which == 0 { width } else { height })
    }

    /// The viewport size of document `doc` (see [`Document::window_number`]).
    fn viewport_of(&mut self, doc: usize) -> BindingResult<(f64, f64)> {
        if doc != self.root() {
            // Only a document in a browsing context has a viewport: a frame's
            // while its iframe is in a page. Not a document made by
            // `createHTMLDocument`, `DOMParser` or `createDocument`, nor a
            // removed frame's: CSSOM View §5, "if there is no viewport,
            // return zero".
            if !self.frame_is_attached(doc) {
                return Ok((0.0, 0.0));
            }
            let frame = self.info(doc).frame_element;
            let attr = |name| frame.and_then(|e| self.attribute(e, name));
            let (w, h) =
                crate::window::frame_size(attr("width").as_deref(), attr("height").as_deref());
            return Ok((f64::from(w), f64::from(h)));
        }
        let window = (
            f64::from(self.window.width()),
            f64::from(self.window.height()),
        );
        if self.layout != LayoutPolicy::Real {
            return Ok(window);
        }
        self.ensure_layout()?;
        Ok(self
            .current_layout
            .as_ref()
            .and_then(|c| c.laid.as_ref())
            .and_then(|l| l.viewport())
            .unwrap_or(window))
    }

    /// `clientWidth` (`which` 0) or `clientHeight` (1) of element `this`:
    /// the viewport's size for the root element in no-quirks mode or the body
    /// element in quirks mode (CSSOM View §7), 0 in a document with no
    /// browsing context. Any other element's, the quirks-mode root's
    /// included, is a layout query, which answers 0 under every policy but
    /// `Throw`, as with no box (real layout doesn't answer client sizes
    /// yet). Under [`LayoutPolicy::Real`] a viewport element with no box
    /// answers 0, as §7's first step says.
    pub(crate) fn client_viewport(&mut self, this: ObjectId, which: u32) -> BindingResult<f64> {
        let id = self.node_of(this)?;
        let doc = self.owner_of_node(id);
        // A document with no browsing context has no layout: §7's first step,
        // no box, 0. Chromium 153 agrees, for documents made by
        // `createHTMLDocument` and `DOMParser` and a removed frame's.
        if !self.frame_is_attached(doc) {
            return Ok(0.0);
        }
        let quirks = self.info(doc).quirks;
        // §7 step 2: the root in no-quirks mode, the body in quirks mode. In
        // quirks mode the root is an ordinary element (step 3): its padding
        // box, a layout query (Chromium 153: 800 by 3000 for a tall page,
        // 310 by 210 for a styled root). CSSOM View §1.1 "the HTML body
        // element": the root's first `body` child, a `frameset` not being one.
        let viewport_element = if quirks {
            self.html_child(doc, &["body"]) == Some(id)
        } else {
            self.document_element_of(doc) == Some(id)
        };
        if !viewport_element {
            let member = if which == 0 {
                "clientWidth"
            } else {
                "clientHeight"
            };
            self.layout_query(member.to_owned())?;
            return Ok(0.0);
        }
        if self.layout == LayoutPolicy::Real && doc == self.root() {
            self.ensure_layout()?;
            let has_box = self
                .current_layout
                .as_ref()
                .and_then(|c| c.laid.as_ref())
                .is_none_or(|l| l.border_box(id).is_some());
            if !has_box {
                return Ok(0.0);
            }
        }
        let (width, height) = self.viewport_of(doc)?;
        Ok(if which == 0 { width } else { height })
    }

    /// Layouts run on this document so far.
    pub(crate) fn layouts_run(&self) -> u64 {
        self.layouts_run
    }

    /// Layouts of this document refused so far, by reason.
    pub(crate) fn layout_refusals(&self) -> &LayoutRefusals {
        &self.layout_refusals
    }

    /// Lays the page out unless the last layout is still current. A change
    /// to the tree, an attribute, text or a sheet makes it stale: one flag
    /// for the whole document.
    fn ensure_layout(&mut self) -> BindingResult<()> {
        let stamp = (self.version, self.layout_epoch, self.window);
        if self
            .current_layout
            .as_ref()
            .is_some_and(|c| c.stamp == stamp)
        {
            return Ok(());
        }
        // The old one goes first, so that only one is alive at a time.
        self.current_layout = None;
        let Some(setup) = self.layout_setup.clone() else {
            return Ok(());
        };
        let setup: &Rc<LayoutSetup> = &setup;
        let outcome = match &setup.engine {
            LayoutEngine::Blitz(_) => Blitz::lay_out(self, setup),
            #[cfg(feature = "raikiri")]
            LayoutEngine::Raikiri(_) => Raikiri::lay_out(self, setup),
        };
        let laid = match outcome {
            Ok(laid) => laid,
            Err(EngineError::Refused(reason)) => {
                self.layout_refusals.add(reason);
                None
            }
            Err(EngineError::Binding(e)) => return Err(e),
            Err(EngineError::Fault(e)) => return Err(self.fail(e)),
        };
        if laid.is_some() {
            self.layouts_run += 1;
        }
        self.current_layout = Some(Current { stamp, laid });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::whole;

    #[test]
    fn whole_numbers_are_chromiums() {
        // tests/data/chrome-layout: `fractions` and `round-trunc`, Chromium's.
        for (v, want) in [
            (2.5, 3.0),
            (-2.5, -2.0),
            (1.5, 2.0),
            (-1.5, -1.0),
            (0.49, 0.0),
            (-0.51, 0.0),
            (-1.51, -1.0),
            (-0.52, -1.0),
            (-1.4999, -1.0),
            (4.49, 4.0),
            (4.51, 5.0),
            (-0.008, 0.0),
            (1.992, 2.0),
            // f32 noise under a half.
            (22.499_998_5, 23.0),
            (2.4999, 2.0),
            (-0.515, 0.0),
            (-0.499_999_9, 0.0),
            (9_999_990.0, 9_999_990.0),
            (f64::from(9_999_990.0_f32) + 0.4, 9_999_990.0),
        ] {
            assert_eq!(whole(v), want, "{v}");
        }
    }
}
