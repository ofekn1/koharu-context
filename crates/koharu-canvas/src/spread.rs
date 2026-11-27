//! A two-page spread's layout: the canvas's own page and the page facing it, side by side as a
//! book's facing pages are, each centred on the spread's height.
//!
//! From upstream koharu-rs/koharu@1cc47386, koharu-canvas's `Side`, `Canvas::places` and
//! `Canvas::page_size` (crates/koharu-canvas/src/canvas.rs). Upstream's canvas is native and
//! owns its camera; the fork's is this browser canvas, whose camera the frontend fits, so the
//! layout is kept apart here, where the frontend's fit and the canvas's drawing read the same
//! numbers and a native test checks them.

/// Which side of the canvas's own page a facing page is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

impl Side {
    /// The side as the frontend names it, upstream's serde names.
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

/// Where the two pages of a spread lie in its space, and the spread's size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spread {
    /// The canvas's own page's top-left corner.
    pub(crate) page: (f64, f64),
    /// The facing page's top-left corner.
    pub(crate) facing: (f64, f64),
    /// Both pages' width side by side, and the taller one's height.
    pub(crate) size: (u32, u32),
}

/// The spread of a `page` and the page `beside` it on `side`, both sizes in pixels.
pub(crate) fn spread(page: (u32, u32), beside: (u32, u32), side: Side) -> Spread {
    let height = page.1.max(beside.1);
    let top = |size: (u32, u32)| f64::from(height - size.1) / 2.0;
    let (page_x, beside_x) = match side {
        Side::Left => (f64::from(beside.0), 0.0),
        Side::Right => (0.0, f64::from(page.0)),
    };
    Spread {
        page: (page_x, top(page)),
        facing: (beside_x, top(beside)),
        size: (page.0.saturating_add(beside.0), height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_facing_page_on_the_left_moves_the_page_right() {
        let layout = spread((800, 1200), (780, 1200), Side::Left);
        assert_eq!(layout.page, (780.0, 0.0));
        assert_eq!(layout.facing, (0.0, 0.0));
        assert_eq!(layout.size, (1580, 1200));
    }

    #[test]
    fn a_facing_page_on_the_right_starts_where_the_page_ends() {
        let layout = spread((800, 1200), (780, 1200), Side::Right);
        assert_eq!(layout.page, (0.0, 0.0));
        assert_eq!(layout.facing, (800.0, 0.0));
        assert_eq!(layout.size, (1580, 1200));
    }

    #[test]
    fn the_shorter_page_is_centred_on_the_spread_height() {
        let layout = spread((800, 1000), (800, 1200), Side::Left);
        assert_eq!(layout.page, (800.0, 100.0));
        assert_eq!(layout.facing, (0.0, 0.0));
        assert_eq!(layout.size, (1600, 1200));
    }

    #[test]
    fn sides_parse_from_their_frontend_names() {
        assert_eq!(Side::parse("left"), Some(Side::Left));
        assert_eq!(Side::parse("right"), Some(Side::Right));
        assert_eq!(Side::parse("up"), None);
    }
}
