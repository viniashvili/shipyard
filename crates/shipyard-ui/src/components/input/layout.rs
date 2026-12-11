//! Shaped rows for the editor: wrapping, and mapping between byte indexes and pixel positions.

use std::ops::Range;

use gpui::{
    Bounds, Pixels, Point, SharedString, TextRun, TextStyle, UnderlineStyle, Window, WrappedLine,
    point, px,
};

pub(super) struct Row {
    pub(super) start: usize,
    pub(super) len: usize,
    pub(super) y: Pixels,
    pub(super) height: Pixels,
    pub(super) line: Option<WrappedLine>,
}

pub(super) struct Layout {
    pub(super) rows: Vec<Row>,
    pub(super) bounds: Bounds<Pixels>,
    pub(super) line_height: Pixels,
    pub(super) scroll: Point<Pixels>,
}

/// The editor's font and line height. Captured while its text style is in effect: GPUI runs layout
/// measuring later, under whatever style is current then, so measuring must not read `window.text_style()`.
#[derive(Clone)]
pub(super) struct Metrics {
    style: TextStyle,
    font_size: Pixels,
    pub(super) line_height: Pixels,
}

impl Metrics {
    pub(super) fn current(window: &Window) -> Self {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style.line_height_in_pixels(window.rem_size());
        Metrics {
            style,
            font_size,
            line_height,
        }
    }
}

/// Height of an auto-growing area whose text is `total` tall: at least `rows`, at most `max_rows` lines.
pub(super) fn area_height(total: Pixels, lh: Pixels, rows: usize, max_rows: usize) -> Pixels {
    let rows = rows.max(1);
    total.clamp(lh * rows as f32, lh * max_rows.max(rows) as f32)
}

/// Width to wrap at when painting: the width layout measured the text at, so painting breaks lines exactly
/// where measuring did (the final bounds are pixel-snapped and can differ by a fraction). Falls back to
/// `bounds` when no measured width is close to it.
pub(super) fn wrap_width(measured: Option<Pixels>, bounds: Pixels) -> Pixels {
    match measured {
        Some(w) if (w - bounds).abs() <= px(1.0) => w,
        _ => bounds,
    }
}

/// Vertical scroll that keeps the caret row (`caret_y`, one `lh` tall) inside a `view`-tall window over
/// `total` of text when `reveal` is set, clamped to the scrollable range.
pub(super) fn scroll_y(
    scroll: Pixels,
    caret_y: Pixels,
    lh: Pixels,
    view: Pixels,
    total: Pixels,
    reveal: bool,
) -> Pixels {
    let mut y = scroll;
    if reveal {
        if caret_y < y {
            y = caret_y;
        } else if caret_y + lh > y + view {
            y = caret_y + lh - view;
        }
    }
    y.clamp(Pixels::ZERO, (total - view).max(Pixels::ZERO))
}

pub(super) fn shape(
    text: &str,
    marked: Option<&Range<usize>>,
    wrap: Option<Pixels>,
    metrics: &Metrics,
    window: &mut Window,
) -> (Vec<Row>, Pixels) {
    let style = &metrics.style;
    let font_size = metrics.font_size;
    let lh = metrics.line_height;
    let mut rows = Vec::new();
    let mut y = Pixels::ZERO;
    let mut start = 0;
    for piece in text.split('\n') {
        let end = start + piece.len();
        let base = TextRun {
            len: piece.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match marked {
            Some(m) if m.start < end && m.end > start && !piece.is_empty() => {
                let (a, b) = (m.start.max(start) - start, m.end.min(end) - start);
                [
                    TextRun {
                        len: a,
                        ..base.clone()
                    },
                    TextRun {
                        len: b - a,
                        underline: Some(UnderlineStyle {
                            color: Some(style.color),
                            thickness: px(1.0),
                            wavy: false,
                        }),
                        ..base.clone()
                    },
                    TextRun {
                        len: piece.len() - b,
                        ..base.clone()
                    },
                ]
                .into_iter()
                .filter(|r| r.len > 0)
                .collect()
            }
            _ => vec![base],
        };
        let line = if piece.is_empty() {
            None
        } else {
            window
                .text_system()
                .shape_text(
                    SharedString::from(piece.to_string()),
                    font_size,
                    &runs,
                    wrap,
                    None,
                )
                .ok()
                .and_then(|mut v| (!v.is_empty()).then(|| v.remove(0)))
        };
        let height = line.as_ref().map_or(lh, |l| l.size(lh).height);
        rows.push(Row {
            start,
            len: piece.len(),
            y,
            height,
            line,
        });
        y += height;
        start = end + 1;
    }
    (rows, y)
}

pub(super) fn point_for(rows: &[Row], idx: usize, lh: Pixels) -> Point<Pixels> {
    let Some(row) = rows.iter().rev().find(|r| r.start <= idx).or(rows.first()) else {
        return point(Pixels::ZERO, Pixels::ZERO);
    };
    let local = idx.saturating_sub(row.start).min(row.len);
    let p = row
        .line
        .as_ref()
        .and_then(|l| l.position_for_index(local, lh))
        .unwrap_or_default();
    point(p.x, row.y + p.y)
}

pub(super) fn index_for(rows: &[Row], p: Point<Pixels>, lh: Pixels) -> usize {
    let Some(row) = rows.iter().rev().find(|r| r.y <= p.y).or(rows.first()) else {
        return 0;
    };
    let local = point(p.x.max(Pixels::ZERO), (p.y - row.y).max(Pixels::ZERO));
    let i = row.line.as_ref().map_or(0, |l| {
        l.closest_index_for_position(local, lh)
            .unwrap_or_else(|e| e)
    });
    row.start + i.min(row.len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_grows_from_min_to_max_rows() {
        let lh = px(24.0);
        assert_eq!(area_height(px(0.0), lh, 1, 8), px(24.0));
        assert_eq!(area_height(px(72.0), lh, 1, 8), px(72.0));
        assert_eq!(area_height(px(500.0), lh, 1, 8), px(192.0));
        // max below min means a fixed height
        assert_eq!(area_height(px(500.0), lh, 3, 0), px(72.0));
        assert_eq!(area_height(px(0.0), lh, 0, 0), px(24.0));
    }

    #[test]
    fn paint_wraps_at_the_measured_width_only_when_it_matches() {
        assert_eq!(wrap_width(Some(px(400.4)), px(400.0)), px(400.4));
        assert_eq!(wrap_width(Some(px(399.6)), px(400.0)), px(399.6));
        assert_eq!(wrap_width(Some(px(300.0)), px(400.0)), px(400.0));
        assert_eq!(wrap_width(None, px(400.0)), px(400.0));
    }

    #[test]
    fn scroll_keeps_the_caret_row_visible() {
        let (lh, view, total) = (px(24.0), px(96.0), px(240.0));
        // caret below the window: scroll so its row is the last visible one
        assert_eq!(
            scroll_y(px(0.0), px(120.0), lh, view, total, true),
            px(48.0)
        );
        // caret above the window: scroll up to it
        assert_eq!(
            scroll_y(px(100.0), px(24.0), lh, view, total, true),
            px(24.0)
        );
        // caret visible: no change
        assert_eq!(
            scroll_y(px(24.0), px(48.0), lh, view, total, true),
            px(24.0)
        );
        // no reveal: keep the offset, only clamp it
        assert_eq!(
            scroll_y(px(500.0), px(0.0), lh, view, total, false),
            px(144.0)
        );
        // text fits: never scrolls
        assert_eq!(
            scroll_y(px(30.0), px(48.0), lh, px(96.0), px(72.0), true),
            px(0.0)
        );
    }
}
