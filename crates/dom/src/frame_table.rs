//! The document's table of frames: each `<iframe>`'s document, which
//! iframes have started to load, and the frame documents a script listens to
//! for `visibilitychange`, with the nodes on their way to the page marked.
//!
//! Every access to an entry counts one step, which [`Document::list_steps`]
//! adds to the child-list entries it counts, so a test of what a change costs
//! sees frame work the way it sees list work. The table has no way to visit
//! its entries other than one by one, each counted: a removal that walked the
//! page's frames, or an insertion that looked every inserted node up, shows in
//! the count, not only in the time (#218's review). Any accessor added here
//! counts the entries it touches in the same way. [`FrameTable::is_empty`],
//! [`FrameTable::len`] and [`FrameTable::watching`] touch none.
//!
//! [`Document::list_steps`]: crate::Document::list_steps

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct FrameTable {
    /// An `<iframe>` to its document, once it has one.
    docs: HashMap<usize, usize>,
    /// `<iframe>`s whose load has been started. Each loads once.
    started: HashSet<usize>,
    /// Frame documents, fully active, with a `visibilitychange` listener or
    /// handler added by a script: the ones whose unloading fires it.
    watched: HashSet<usize>,
    /// For each node on the way from a watched document's `<iframe>` up to
    /// the page (the iframe, its ancestors, its document, that document's
    /// iframe and so on), how many watched documents' ways pass through it.
    /// A removal checks its top node only.
    marks: HashMap<usize, u32>,
    /// Entries touched so far; a `Cell` so that a lookup through `&self`
    /// counts too.
    steps: Cell<u64>,
}

impl FrameTable {
    fn step(&self) {
        self.steps.set(self.steps.get().saturating_add(1));
    }

    /// Entries touched so far.
    pub(crate) fn steps(&self) -> u64 {
        self.steps.get()
    }

    /// No `<iframe>` has a document. Touches no entry.
    pub(crate) fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    /// How many `<iframe>`s have a document. Touches no entry.
    pub(crate) fn len(&self) -> usize {
        self.docs.len()
    }

    /// `<iframe>` `e`'s document.
    pub(crate) fn get(&self, e: usize) -> Option<usize> {
        self.step();
        self.docs.get(&e).copied()
    }

    /// Gives `<iframe>` `e` document `d`.
    pub(crate) fn insert(&mut self, e: usize, d: usize) {
        self.step();
        self.docs.insert(e, d);
    }

    /// Discards `e`'s browsing context: its document, and that it started
    /// to load, so that it loads again once it has a new one.
    pub(crate) fn discard(&mut self, e: usize) {
        self.step();
        if self.docs.remove(&e).is_some() {
            self.started.remove(&e);
        }
    }

    /// Discards `e`'s document and its load, whether or not it had one.
    pub(crate) fn forget(&mut self, e: usize) {
        self.step();
        self.docs.remove(&e);
        self.started.remove(&e);
    }

    /// No load has started. Touches no entry.
    pub(crate) fn none_started(&self) -> bool {
        self.started.is_empty()
    }

    /// Whether `e`'s load has started.
    pub(crate) fn has_started(&self, e: usize) -> bool {
        self.step();
        self.started.contains(&e)
    }

    /// Notes that `e`'s load started.
    pub(crate) fn start(&mut self, e: usize) {
        self.step();
        self.started.insert(e);
    }

    /// Whether any document is watched. Touches no entry.
    pub(crate) fn watching(&self) -> bool {
        !self.watched.is_empty()
    }

    /// Watches document `d`; whether it wasn't already.
    pub(crate) fn watch(&mut self, d: usize) -> bool {
        self.step();
        self.watched.insert(d)
    }

    /// Stops watching `d`; whether it was.
    pub(crate) fn unwatch(&mut self, d: usize) -> bool {
        self.step();
        self.watched.remove(&d)
    }

    /// Whether `d` is watched.
    pub(crate) fn is_watched(&self, d: usize) -> bool {
        self.step();
        self.watched.contains(&d)
    }

    /// One more (`up`) or one fewer watched way through node `n`.
    pub(crate) fn mark(&mut self, n: usize, up: bool) {
        self.step();
        if up {
            *self.marks.entry(n).or_insert(0) += 1;
        } else if let Some(c) = self.marks.get_mut(&n) {
            *c -= 1;
            if *c == 0 {
                self.marks.remove(&n);
            }
        }
    }

    /// Whether a watched way passes through node `n`.
    pub(crate) fn marked(&self, n: usize) -> bool {
        self.step();
        self.marks.contains_key(&n)
    }

    /// `e` loads again (its `src` or `srcdoc` changed).
    pub(crate) fn restart(&mut self, e: usize) {
        self.step();
        self.started.remove(&e);
    }
}
