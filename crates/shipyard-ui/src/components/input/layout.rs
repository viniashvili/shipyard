//! Shaped rows for the editor: wrapping, and mapping between byte indexes and pixel positions.

use std::ops::Range;

use gpui::{
    Bounds, Pixels, Point, SharedString, TextRun, UnderlineStyle, Window, WrappedLine, point, px,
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

pub(super) fn shape(
    text: &str,
    marked: Option<&Range<usize>>,
    wrap: Option<Pixels>,
    window: &mut Window,
) -> (Vec<Row>, Pixels) {
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let lh = window.line_height();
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
