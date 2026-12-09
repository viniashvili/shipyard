//! The pixel ship logo on a 12x12 grid.

use gpui::{App, Hsla, IntoElement, ParentElement, RenderOnce, Styled, Window, div, px};

use crate::theme::Theme;

/// Which theme colour a run of cells uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fill {
    Hull,
    A,
    B,
    C,
}

/// `(x, y, width, fill)` of one-cell-tall rects, from `Logo.tsx`.
const CELLS: &[(u8, u8, u8, Fill)] = &[
    (5, 0, 1, Fill::Hull),
    (6, 0, 1, Fill::C),
    (4, 1, 1, Fill::A),
    (5, 1, 1, Fill::Hull),
    (6, 1, 1, Fill::B),
    (3, 2, 2, Fill::A),
    (5, 2, 1, Fill::Hull),
    (6, 2, 2, Fill::B),
    (2, 3, 3, Fill::A),
    (5, 3, 1, Fill::Hull),
    (6, 3, 3, Fill::B),
    (1, 4, 4, Fill::A),
    (5, 4, 1, Fill::Hull),
    (6, 4, 4, Fill::B),
    (0, 5, 5, Fill::A),
    (5, 5, 1, Fill::Hull),
    (6, 5, 5, Fill::B),
    (5, 6, 1, Fill::Hull),
    (5, 7, 1, Fill::Hull),
    (0, 8, 12, Fill::Hull),
    (1, 9, 10, Fill::Hull),
    (2, 10, 8, Fill::Hull),
];

/// Rendered size: snaps down to a multiple of 12, at least 12, so cells stay crisp.
pub fn snap_size(size: f32) -> f32 {
    ((size / 12.0).floor().max(1.0)) * 12.0
}

/// The Shipyard logo. Size snaps to multiples of 12 (min 12, default 24).
#[derive(IntoElement)]
pub struct Logo {
    /// Requested size in px.
    pub size: f32,
}

impl Logo {
    /// A logo of `size` px.
    pub fn new(size: f32) -> Self {
        Logo { size }
    }
}

impl Default for Logo {
    fn default() -> Self {
        Logo { size: 24.0 }
    }
}

impl RenderOnce for Logo {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx);
        let [a, b, c, hull] = t.logo;
        let color = |f: Fill| -> Hsla {
            match f {
                Fill::Hull => hull,
                Fill::A => a,
                Fill::B => b,
                Fill::C => c,
            }
        };
        let size = snap_size(self.size);
        let cell = size / 12.0;
        div()
            .relative()
            .flex_none()
            .size(px(size))
            .children(CELLS.iter().map(|&(x, y, w, f)| {
                div()
                    .absolute()
                    .left(px(f32::from(x) * cell))
                    .top(px(f32::from(y) * cell))
                    .w(px(f32::from(w) * cell))
                    .h(px(cell))
                    .bg(color(f))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_snaps_to_twelve() {
        assert_eq!(snap_size(24.0), 24.0);
        assert_eq!(snap_size(30.0), 24.0);
        assert_eq!(snap_size(5.0), 12.0);
        assert_eq!(snap_size(36.0), 36.0);
    }

    #[test]
    fn cells_stay_inside_the_grid() {
        assert!(CELLS.iter().all(|&(x, y, w, _)| x + w <= 12 && y < 12));
    }
}
