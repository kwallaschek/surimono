//! The window a page's scripts see: its size (P2-DOM-23).
//!
//! One value, [`WindowSize`], set with
//! [`DomRuntime::set_window_size`](crate::DomRuntime::set_window_size), answers
//! every member that CSSOM View defines from the viewport: `innerWidth` and
//! `innerHeight`, `outerWidth` and `outerHeight`, `screen.width`, `height`,
//! `availWidth` and `availHeight`, `visualViewport.width` and `height`, the root
//! element's `clientWidth` and `clientHeight` (the body's in quirks mode), and
//! the `width`, `height`, `aspect-ratio`, `orientation` and `device-*` media
//! features `matchMedia` evaluates. `devicePixelRatio` is 1. Under
//! [`LayoutPolicy::Real`](crate::LayoutPolicy::Real) the numbers are those of
//! the viewport the layout ran on, which is the window unless the engine lays
//! out on another page area (Raikiri with an author `@page`, `layout_raikiri.rs`),
//! so that a script reads the size its boxes are laid out in.
//!
//! **The default is the printed page's content area at 96 dpi**: an A4 page
//! (210 by 297 mm, 793.70 by 1,122.52 CSS px) less fulgur's default margins of
//! 20 mm (75.59 px) on each side, 642.52 by 971.34 px, in whole pixels as the
//! printer takes it (fulgur 0.40 and 0.41 set Blitz's viewport and Raikiri's
//! media context to the area truncated to whole pixels): 642 by 971. A layout
//! chosen for this size is the one that gets printed. Chromium-based tools give
//! a page's scripts their *window* instead (800 by 600 in Puppeteer and Grover,
//! 1280 by 720 in Playwright), and lay the print out to the page area only once
//! printing begins (`DESIGN.md`, "The window's size", has the measurements).

use crate::DomError;

/// The size of the window a page's scripts see, in whole CSS pixels. See the
/// module documentation for what reads it and why the default is what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowSize {
    width: u32,
    height: u32,
}

impl WindowSize {
    /// The largest width or height, in CSS px: 1,000,000, a tenth of what
    /// Raikiri lays out within (10,000,000 px) and far inside `innerWidth`'s
    /// `long`.
    pub const MAX: u32 = 1_000_000;

    /// The default: an A4 page's content area with fulgur's default 20 mm
    /// margins, 642 by 971 CSS px (module documentation).
    pub const A4_CONTENT: Self = Self {
        width: 642,
        height: 971,
    };

    /// A window of `width` by `height` CSS px. [`DomError::InvalidWindow`]
    /// for 0 or more than [`WindowSize::MAX`] on either axis.
    pub fn new(width: u32, height: u32) -> Result<Self, DomError> {
        for (axis, v) in [("width", width), ("height", height)] {
            if v == 0 || v > Self::MAX {
                return Err(DomError::InvalidWindow {
                    message: format!("the {axis} must be 1 to {} CSS px, not {v}", Self::MAX),
                });
            }
        }
        Ok(Self { width, height })
    }

    /// The content area of a page `page_width` by `page_height` CSS px with
    /// `margins` (top, right, bottom, left) in CSS px, truncated to whole
    /// pixels as the printer does: the window for a page printed with those
    /// settings. [`DomError::InvalidWindow`] for a size or margin that isn't
    /// finite, a negative margin, or an area that isn't 1 to
    /// [`WindowSize::MAX`] px on either axis.
    pub fn page_area(
        page_width: f64,
        page_height: f64,
        margins: [f64; 4],
    ) -> Result<Self, DomError> {
        let [top, right, bottom, left] = margins;
        let bad = |what: &str| {
            Err(DomError::InvalidWindow {
                message: what.to_owned(),
            })
        };
        if !(page_width.is_finite() && page_height.is_finite()) {
            return bad("the page size must be finite");
        }
        if !margins.iter().all(|m| m.is_finite() && *m >= 0.0) {
            return bad("the margins must be finite and at least 0");
        }
        let axis = |v: f64| -> Option<u32> {
            // Truncated as fulgur truncates; a hair added so that an area
            // computed in millimetres (642.519...) isn't one pixel short when
            // it is a whole number in exact arithmetic.
            let v = (v + 1e-6).trunc();
            (1.0..=f64::from(Self::MAX))
                .contains(&v)
                .then_some(v as u32)
        };
        match (
            axis(page_width - left - right),
            axis(page_height - top - bottom),
        ) {
            (Some(width), Some(height)) => Ok(Self { width, height }),
            _ => bad(&format!(
                "the page's content area must be 1 to {} CSS px on each axis",
                Self::MAX
            )),
        }
    }

    /// The width in CSS px.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// The height in CSS px.
    pub fn height(&self) -> u32 {
        self.height
    }
}

impl Default for WindowSize {
    /// [`WindowSize::A4_CONTENT`].
    fn default() -> Self {
        Self::A4_CONTENT
    }
}

/// The size of an `<iframe>`'s window, without a layout: its `width` and
/// `height` attributes where they are a number of pixels (HTML §2.3.4.4
/// "rules for parsing dimension values"), else CSS 2 §10.3.2's 300 by 150
/// for a replaced element with no intrinsic size, which is what Chromium
/// gives an iframe with neither (its content box; the 2 px inset border is
/// outside it). A gap: Chromium's is the frame's laid-out content box, so a
/// percentage (`50%` of an 800 px window's body is 392) and the page's CSS
/// (`style="width: 200px"` over `width=500`) change it, and here neither
/// does.
pub(crate) fn frame_size(width: Option<&str>, height: Option<&str>) -> (u32, u32) {
    let dim = |v: Option<&str>, default: u32| {
        v.and_then(pixels)
            .map_or(default, |n| n.min(WindowSize::MAX))
    };
    (dim(width, 300), dim(height, 150))
}

/// HTML's "rules for parsing dimension values" for a length in pixels: leading
/// ASCII whitespace, then digits, then an optional fraction, rounded to the
/// nearest whole pixel with a half up as Chromium's frame has it (`12.5` is
/// 13); `None` for no digits, a percentage, or less than half a pixel.
fn pixels(v: &str) -> Option<u32> {
    let v = v.trim_start_matches([' ', '\t', '\n', '\u{c}', '\r']);
    let digits = v.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let mut rest = &v[digits..];
    let mut up = false;
    if let Some(fraction) = rest.strip_prefix('.') {
        let n = fraction.bytes().take_while(u8::is_ascii_digit).count();
        up = n > 0 && fraction.as_bytes()[0] >= b'5';
        rest = &fraction[n..];
    }
    if rest.starts_with('%') {
        return None;
    }
    // Saturates: anything past u32::MAX is u32::MAX.
    let n = v[..digits].bytes().fold(0u64, |n, d| {
        (n * 10 + u64::from(d - b'0')).min(u64::from(u32::MAX))
    }) + u64::from(up);
    match u32::try_from(n) {
        Ok(0) => None,
        Ok(n) => Some(n),
        Err(_) => Some(u32::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An A4 page's width and height in CSS px at 96 dpi (210 by 297 mm).
    const A4_PX: (f64, f64) = (210.0 / 25.4 * 96.0, 297.0 / 25.4 * 96.0);
    /// fulgur's default margin on each side, 20 mm, in CSS px.
    const FULGUR_MARGIN_PX: f64 = 20.0 / 25.4 * 96.0;

    /// The default from its parts.
    fn a4_content() -> Result<WindowSize, DomError> {
        WindowSize::page_area(A4_PX.0, A4_PX.1, [FULGUR_MARGIN_PX; 4])
    }

    #[test]
    fn the_default_is_an_a4_pages_content_area_with_fulgurs_margins() {
        assert_eq!(a4_content().unwrap(), WindowSize::A4_CONTENT);
        assert_eq!(WindowSize::default(), WindowSize::A4_CONTENT);
        // fulgur 0.40's own numbers: PageSize::A4 is 595.28 by 841.89 pt and
        // Margin::default() 20 mm, set on Blitz's viewport `as u32`.
        let mm = 72.0 / 25.4 * 20.0;
        let px = |pt: f64| pt * 96.0 / 72.0;
        assert_eq!(
            WindowSize::page_area(px(595.28), px(841.89), [px(mm); 4]).unwrap(),
            WindowSize::A4_CONTENT
        );
        // The whole A4 page, for the record: 794 by 1,123 rounded.
        assert_eq!((A4_PX.0.round(), A4_PX.1.round()), (794.0, 1123.0));
    }

    #[test]
    fn hostile_sizes_are_typed_errors() {
        for (w, h) in [
            (0, 1),
            (1, 0),
            (0, 0),
            (WindowSize::MAX + 1, 1),
            (1, u32::MAX),
        ] {
            assert!(
                matches!(WindowSize::new(w, h), Err(DomError::InvalidWindow { .. })),
                "{w} {h}"
            );
        }
        assert_eq!(WindowSize::new(1, 1).unwrap().width(), 1);
        let max = WindowSize::new(WindowSize::MAX, WindowSize::MAX).unwrap();
        assert_eq!(
            (max.width(), max.height()),
            (WindowSize::MAX, WindowSize::MAX)
        );
        for (w, h, m) in [
            (f64::NAN, 100.0, 0.0),
            (100.0, f64::INFINITY, 0.0),
            (f64::NEG_INFINITY, 100.0, 0.0),
            (100.0, 100.0, f64::NAN),
            (100.0, 100.0, -1.0),
            (100.0, 100.0, 50.0),
            (100.0, 100.0, 49.9999),
            (0.5, 100.0, 0.0),
            (-5.0, 100.0, 0.0),
            (1e300, 100.0, 0.0),
            (f64::from(WindowSize::MAX) + 1.0, 100.0, 0.0),
        ] {
            assert!(
                matches!(
                    WindowSize::page_area(w, h, [m; 4]),
                    Err(DomError::InvalidWindow { .. })
                ),
                "{w} {h} {m}"
            );
        }
        assert_eq!(
            WindowSize::page_area(100.9, 1.0, [0.0; 4]).unwrap(),
            WindowSize::new(100, 1).unwrap()
        );
    }

    #[test]
    fn a_frames_size_follows_its_dimension_attributes() {
        for (w, h, want) in [
            (None, None, (300, 150)),
            (Some("500"), Some("40"), (500, 40)),
            (Some(" 500px"), Some("40.4"), (500, 40)),
            // Chromium 153: `height="12.5"` is a 13 px frame.
            (Some("10.5"), Some("12.5"), (11, 13)),
            (Some("0.4"), Some("0.5"), (300, 1)),
            (Some("50%"), Some("12.5%"), (300, 150)),
            (Some("0"), Some(""), (300, 150)),
            (Some("x"), Some("-3"), (300, 150)),
            (
                Some("99999999999999999999"),
                Some("1000001"),
                (1_000_000, 1_000_000),
            ),
        ] {
            assert_eq!(frame_size(w, h), want, "{w:?} {h:?}");
        }
    }
}
