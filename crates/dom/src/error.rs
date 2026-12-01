//! Typed errors from the DOM bindings.

use surimono_core::SandboxError;

/// Why a script running against a [`Document`](crate::Document) did not
/// complete.
///
/// The `StaleDocument`, `NoDocument`, `NodeLimit`, `TreeTooDeep`,
/// `HandleLimit`, `TextLimit`, `AttributeLimit`, `RangeLimit`, `StyleLimit`, `Unsupported` and
/// `LayoutQuery` variants are
/// *fatal to the call*: the binding throws into the script (so it stops where
/// it is), and the call fails with this error even if the script caught the
/// exception. Each means the script used a wrapper with no document behind it,
/// hit a DOM resource limit, or asked for something the DOM defines and this
/// crate doesn't do yet; carrying on would give wrong data or unbounded growth
/// outside the JavaScript heap limit.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DomError {
    /// The script failed in the sandbox: an uncaught exception or a
    /// memory, time or stack limit.
    #[error(transparent)]
    Sandbox(#[from] SandboxError),
    /// A wrapper from another document (an earlier render, or a document
    /// since replaced) was used.
    #[error("a node wrapper from another document was used")]
    StaleDocument,
    /// The document reached [`DomLimits::max_nodes`](crate::DomLimits::max_nodes).
    #[error("the document reached its limit of {limit} nodes")]
    NodeLimit {
        /// The limit that was reached.
        limit: usize,
    },
    /// An insertion would nest nodes deeper than
    /// [`DomLimits::max_depth`](crate::DomLimits::max_depth).
    #[error("the document tree would be deeper than {limit} levels")]
    TreeTooDeep {
        /// The limit that was reached.
        limit: usize,
    },
    /// The document has given out
    /// [`DomLimits::max_handles`](crate::DomLimits::max_handles) handles.
    #[error("the document gave out its limit of {limit} node handles")]
    HandleLimit {
        /// The limit that was reached.
        limit: usize,
    },
    /// The document would hold more string bytes than
    /// [`DomLimits::max_text_bytes`](crate::DomLimits::max_text_bytes).
    #[error("the document reached its limit of {limit} bytes of strings")]
    TextLimit {
        /// The limit that was reached.
        limit: usize,
    },
    /// A page or script gave a `style` attribute too large to parse, nested
    /// too deeply, or with more repeats or grid cells than the CSS engine
    /// handles quickly. Each read parses it, and the CSS engine's parse is a
    /// call no time limit can stop.
    #[error(
        "a style attribute is over the limit of {declarations} declarations, {tokens} tokens or \
         {bytes} bytes, or is too deeply nested or too repetitive to parse quickly"
    )]
    StyleLimit {
        /// The most declarations in one attribute.
        declarations: usize,
        /// The most CSS tokens in one attribute.
        tokens: usize,
        /// The most bytes in one attribute.
        bytes: usize,
    },
    /// A [`DomLimits`](crate::DomLimits) value is out of range.
    #[error("invalid DOM limits: {message}")]
    InvalidLimits {
        /// Which limit and the allowed range.
        message: String,
    },
    /// A [`WindowSize`](crate::WindowSize) is out of range.
    #[error("invalid window size: {message}")]
    InvalidWindow {
        /// What is wrong and the allowed range.
        message: String,
    },
    /// The script asked for something the DOM Standard defines that this
    /// crate doesn't do yet. Fatal, not a DOM exception, so a script can't
    /// take it for the standard's answer.
    #[error("{feature} is not supported yet")]
    Unsupported {
        /// What the script asked for.
        feature: &'static str,
    },
    /// A script asked for layout under
    /// [`LayoutPolicy::Throw`](crate::LayoutPolicy::Throw). Fatal, so a script
    /// can't catch it and go on without the answer.
    #[error("the script asked for layout through {member}, which isn't available")]
    LayoutQuery {
        /// The member it used, such as `getBoundingClientRect`.
        member: String,
    },
    /// The layout engine failed on the page (with the `raikiri` feature: a
    /// panic or an error inside Raikiri). Fatal to the call; the page's tree
    /// is whole, since layout only reads it.
    #[error("the layout engine failed on this page: {message}")]
    LayoutFailed {
        /// What the engine said.
        message: String,
    },
    /// An element would have more attributes than
    /// [`DomLimits::max_attributes`](crate::DomLimits::max_attributes).
    #[error("an element reached the limit of {limit} attributes")]
    AttributeLimit {
        /// The limit that was reached.
        limit: usize,
    },
    /// The document has made
    /// [`DomLimits::max_ranges`](crate::DomLimits::max_ranges) ranges.
    #[error("the document made its limit of {limit} ranges")]
    RangeLimit {
        /// The limit that was reached.
        limit: usize,
    },
    /// [`Document::to_html_bounded`](crate::Document::to_html_bounded) would
    /// have written more than its limit.
    #[error("the document's HTML is over the limit of {limit} bytes")]
    OutputLimit {
        /// The limit that was reached.
        limit: usize,
    },
    /// The caller's stop check ended a parse or a serialization.
    #[error("stopped by the caller")]
    Stopped,
    /// The runtime has no document loaded.
    #[error("no document is loaded")]
    NoDocument,
}

impl DomError {
    /// The message thrown into the script for a fatal error. Not part of the
    /// contract; the Rust error is.
    pub(crate) fn script_message(&self) -> String {
        format!("surimono: {self}")
    }
}
