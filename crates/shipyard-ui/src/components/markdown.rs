//! Markdown rendered to GPUI elements with `pulldown-cmark`.

use std::ops::Range;

use gpui::{
    AnyElement, App, FontStyle, FontWeight, HighlightStyle, InteractiveText, IntoElement,
    ParentElement, RenderOnce, SharedString, Styled, StyledText, UnderlineStyle, Window, div, px,
};
use pulldown_cmark::{Event, HeadingLevel, Tag, TagEnd};

use crate::api::Client;
use crate::native::external_href;
use crate::theme::{Theme, with_alpha};

/// The CommonMark event stream the renderer walks (tables, strikethrough and task lists on).
pub fn parser(source: &str) -> pulldown_cmark::Parser<'_> {
    use pulldown_cmark::{Options, Parser};
    Parser::new_ext(
        source,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    )
}

/// A piece of inline text with one style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    /// Byte range in [`Inline::text`].
    pub range: Range<usize>,
    /// Bold.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// Struck through.
    pub strike: bool,
    /// Inline code.
    pub code: bool,
    /// Link target.
    pub link: Option<String>,
}

/// A run of inline content: plain text plus styled spans over it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inline {
    /// The text.
    pub text: String,
    /// Non-overlapping styled ranges.
    pub spans: Vec<Span>,
}

impl Inline {
    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// A block of the document.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// `#` heading with level 1-6.
    Heading(u8, Inline),
    /// Paragraph.
    Paragraph(Inline),
    /// Fenced or indented code.
    Code(String),
    /// Bullet list (`None`) or numbered from the given start.
    List(Option<u64>, Vec<Vec<Block>>),
    /// `>` quote.
    Quote(Vec<Block>),
    /// `---`.
    Rule,
    /// Table: header cells then rows.
    Table(Vec<Inline>, Vec<Vec<Inline>>),
}

#[derive(Default)]
struct Builder {
    inline: Inline,
    bold: u32,
    italic: u32,
    strike: u32,
    link: Vec<String>,
}

impl Builder {
    fn push(&mut self, text: &str, code: bool) {
        if text.is_empty() {
            return;
        }
        let start = self.inline.text.len();
        self.inline.text.push_str(text);
        let span = Span {
            range: start..self.inline.text.len(),
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code,
            link: self.link.last().cloned(),
        };
        if span.bold || span.italic || span.strike || span.code || span.link.is_some() {
            self.inline.spans.push(span);
        }
    }

    fn take(&mut self) -> Inline {
        std::mem::take(&mut self.inline)
    }
}

/// Parse `source` into blocks.
pub fn parse(source: &str) -> Vec<Block> {
    let mut events = parser(source);
    blocks(&mut events, |_| false)
}

fn blocks<'a>(it: &mut impl Iterator<Item = Event<'a>>, is_end: fn(&TagEnd) -> bool) -> Vec<Block> {
    let mut out = Vec::new();
    let mut b = Builder::default();
    let flush = |b: &mut Builder, out: &mut Vec<Block>| {
        let inline = b.take();
        if !inline.is_blank() {
            out.push(Block::Paragraph(inline));
        }
    };
    while let Some(ev) = it.next() {
        match ev {
            Event::End(t) if is_end(&t) => break,
            Event::Start(Tag::Paragraph) | Event::Start(Tag::Heading { .. }) => {
                flush(&mut b, &mut out)
            }
            Event::End(TagEnd::Paragraph) => flush(&mut b, &mut out),
            Event::End(TagEnd::Heading(level)) => {
                out.push(Block::Heading(heading(level), b.take()));
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&mut b, &mut out);
                out.push(Block::Quote(blocks(it, |t| {
                    matches!(t, TagEnd::BlockQuote(_))
                })));
            }
            Event::Start(Tag::CodeBlock(_)) => {
                flush(&mut b, &mut out);
                let mut code = String::new();
                for e in it.by_ref() {
                    match e {
                        Event::Text(t) => code.push_str(&t),
                        Event::End(TagEnd::CodeBlock) => break,
                        _ => {}
                    }
                }
                out.push(Block::Code(code.trim_end_matches('\n').to_string()));
            }
            Event::Start(Tag::List(start)) => {
                flush(&mut b, &mut out);
                let mut items = Vec::new();
                while let Some(e) = it.next() {
                    match e {
                        Event::Start(Tag::Item) => {
                            items.push(blocks(it, |t| matches!(t, TagEnd::Item)));
                        }
                        Event::End(TagEnd::List(_)) => break,
                        _ => {}
                    }
                }
                out.push(Block::List(start, items));
            }
            Event::Start(Tag::Table(_)) => {
                flush(&mut b, &mut out);
                out.push(table(it));
            }
            Event::Rule => {
                flush(&mut b, &mut out);
                out.push(Block::Rule);
            }
            Event::Start(Tag::Emphasis) => b.italic += 1,
            Event::End(TagEnd::Emphasis) => b.italic = b.italic.saturating_sub(1),
            Event::Start(Tag::Strong) => b.bold += 1,
            Event::End(TagEnd::Strong) => b.bold = b.bold.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => b.strike += 1,
            Event::End(TagEnd::Strikethrough) => b.strike = b.strike.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => b.link.push(dest_url.to_string()),
            Event::End(TagEnd::Link) => {
                b.link.pop();
            }
            Event::Text(t) => b.push(&t, false),
            Event::Code(t) => b.push(&t, true),
            Event::Html(t) | Event::InlineHtml(t) => b.push(&t, false),
            Event::SoftBreak => b.push(" ", false),
            Event::HardBreak => b.push("\n", false),
            Event::TaskListMarker(done) => {
                b.push(if done { "\u{2611} " } else { "\u{2610} " }, false)
            }
            _ => {}
        }
    }
    flush(&mut b, &mut out);
    out
}

fn heading(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn table<'a>(it: &mut impl Iterator<Item = Event<'a>>) -> Block {
    let (mut head, mut rows) = (Vec::new(), Vec::new());
    let (mut row, mut in_head) = (Vec::new(), false);
    let mut cell = Builder::default();
    for ev in it.by_ref() {
        match ev {
            Event::End(TagEnd::Table) => break,
            Event::Start(Tag::TableHead) => in_head = true,
            Event::End(TagEnd::TableHead) => {
                in_head = false;
                head = std::mem::take(&mut row);
            }
            Event::End(TagEnd::TableRow) => rows.push(std::mem::take(&mut row)),
            Event::End(TagEnd::TableCell) => row.push(cell.take()),
            Event::Start(Tag::Strong) => cell.bold += 1,
            Event::End(TagEnd::Strong) => cell.bold = cell.bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => cell.italic += 1,
            Event::End(TagEnd::Emphasis) => cell.italic = cell.italic.saturating_sub(1),
            Event::Text(t) => cell.push(&t, false),
            Event::Code(t) => cell.push(&t, true),
            _ => {}
        }
    }
    let _ = in_head;
    Block::Table(head, rows)
}

fn inline_element(inline: &Inline, id: SharedString, size: gpui::Pixels, cx: &App) -> AnyElement {
    let t = Theme::get(cx);
    let highlights: Vec<(Range<usize>, HighlightStyle)> = inline
        .spans
        .iter()
        .map(|s| {
            let mut h = HighlightStyle::default();
            if s.bold {
                h.font_weight = Some(FontWeight::BOLD);
            }
            if s.italic {
                h.font_style = Some(FontStyle::Italic);
            }
            if s.strike {
                h.strikethrough = Some(gpui::StrikethroughStyle {
                    thickness: px(1.0),
                    color: None,
                });
            }
            if s.code {
                h.background_color = Some(t.tint);
            }
            if s.link.is_some() {
                h.color = Some(t.accent);
                h.underline = Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(t.accent),
                    wavy: false,
                });
            }
            (s.range.clone(), h)
        })
        .collect();
    let styled = StyledText::new(inline.text.clone()).with_highlights(highlights);
    let links: Vec<(Range<usize>, String)> = inline
        .spans
        .iter()
        .filter_map(|s| s.link.clone().map(|l| (s.range.clone(), l)))
        .collect();
    let body: AnyElement = if links.is_empty() {
        styled.into_any_element()
    } else {
        let ranges = links.iter().map(|(r, _)| r.clone()).collect();
        let urls: Vec<String> = links.into_iter().map(|(_, u)| u).collect();
        InteractiveText::new(id, styled)
            .on_click(ranges, move |ix, _, cx| {
                let base = cx.global::<Client>().origin().to_string();
                if let Some(url) = urls.get(ix).and_then(|u| external_href(u, &base)) {
                    cx.open_url(&url);
                }
            })
            .into_any_element()
    };
    div().text_size(size).child(body).into_any_element()
}

fn render_blocks(blocks: &[Block], path: &str, cx: &App) -> Vec<AnyElement> {
    let t = Theme::get(cx);
    let base = px(13.5);
    blocks
        .iter()
        .enumerate()
        .map(|(i, block)| {
            let id = || SharedString::from(format!("md-{path}-{i}"));
            match block {
                Block::Heading(level, inline) => {
                    let (size, top, bottom) = match level {
                        1 => (17.0, 6.0, 8.0),
                        2 => (15.0, 18.0, 6.0),
                        _ => (13.5, 14.0, 4.0),
                    };
                    div()
                        .mt(px(top))
                        .mb(px(bottom))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(inline_element(inline, id(), px(size), cx))
                        .into_any_element()
                }
                Block::Paragraph(inline) => div()
                    .my(px(6.0))
                    .child(inline_element(inline, id(), base, cx))
                    .into_any_element(),
                Block::Code(code) => div()
                    .my(px(6.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .bg(t.sunken2)
                    .border_1()
                    .border_color(t.border)
                    .rounded(t.radius)
                    .font_family(t.font_mono.clone())
                    .text_size(px(12.0))
                    .child(code.clone())
                    .into_any_element(),
                Block::List(start, items) => div()
                    .my(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .children(items.iter().enumerate().map(|(n, item)| {
                        let marker = match start {
                            Some(s) => format!("{}.", s + n as u64),
                            None => "\u{2022}".to_string(),
                        };
                        div()
                            .flex()
                            .gap(px(8.0))
                            .pl(px(8.0))
                            .child(
                                div()
                                    .flex_none()
                                    .min_w(px(16.0))
                                    .text_color(t.text_dim)
                                    .child(marker),
                            )
                            .child(div().flex_1().min_w_0().children(render_blocks(
                                item,
                                &format!("{path}-{i}-{n}"),
                                cx,
                            )))
                    }))
                    .into_any_element(),
                Block::Quote(inner) => div()
                    .my(px(6.0))
                    .pl(px(12.0))
                    .border_l_2()
                    .border_color(t.border2)
                    .text_color(t.text_dim)
                    .children(render_blocks(inner, &format!("{path}-{i}"), cx))
                    .into_any_element(),
                Block::Rule => div()
                    .my(px(12.0))
                    .h(px(1.0))
                    .bg(with_alpha(t.border, t.border.a))
                    .into_any_element(),
                Block::Table(head, rows) => {
                    let row = |cells: &[Inline], bold: bool, r: usize| {
                        div()
                            .flex()
                            .children(cells.iter().enumerate().map(|(c, cell)| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .border_1()
                                    .border_color(t.border2)
                                    .when_bold(bold)
                                    .child(inline_element(
                                        cell,
                                        format!("md-{path}-{i}-{r}-{c}").into(),
                                        base,
                                        cx,
                                    ))
                            }))
                    };
                    div()
                        .my(px(6.0))
                        .flex()
                        .flex_col()
                        .child(row(head, true, 0))
                        .children(
                            rows.iter()
                                .enumerate()
                                .map(|(r, cells)| row(cells, false, r + 1)),
                        )
                        .into_any_element()
                }
            }
        })
        .collect()
}

/// Bold header cells.
trait WhenBold {
    fn when_bold(self, bold: bool) -> Self;
}

impl WhenBold for gpui::Div {
    fn when_bold(self, bold: bool) -> Self {
        if bold {
            self.font_weight(FontWeight::SEMIBOLD)
        } else {
            self
        }
    }
}

/// Rendered markdown.
#[derive(IntoElement)]
pub struct Markdown {
    /// Source text.
    pub source: SharedString,
}

impl Markdown {
    /// Render `source`.
    pub fn new(source: impl Into<SharedString>) -> Self {
        Markdown {
            source: source.into(),
        }
    }
}

impl RenderOnce for Markdown {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx);
        let blocks = parse(&self.source);
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .text_size(px(13.5))
            .text_color(t.text)
            .children(render_blocks(&blocks, "m", cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_and_paragraph_with_styles() {
        let b = parse("# Title\n\nsome **bold** and `code`");
        assert!(matches!(&b[0], Block::Heading(1, i) if i.text == "Title"));
        let Block::Paragraph(p) = &b[1] else {
            panic!("not a paragraph: {b:?}")
        };
        assert_eq!(p.text, "some bold and code");
        assert!(
            p.spans
                .iter()
                .any(|s| s.bold && &p.text[s.range.clone()] == "bold")
        );
        assert!(
            p.spans
                .iter()
                .any(|s| s.code && &p.text[s.range.clone()] == "code")
        );
    }

    #[test]
    fn tight_lists_have_items_without_paragraph_tags() {
        let b = parse("- a\n- b\n\n3. x\n4. y");
        assert!(matches!(&b[0], Block::List(None, items) if items.len() == 2));
        assert!(matches!(&b[1], Block::List(Some(3), items) if items.len() == 2));
        let Block::List(_, items) = &b[0] else {
            panic!()
        };
        assert!(matches!(&items[0][0], Block::Paragraph(p) if p.text == "a"));
    }

    #[test]
    fn code_blocks_keep_their_text() {
        let b = parse("```rust\nfn main() {}\n```");
        assert_eq!(b, vec![Block::Code("fn main() {}".into())]);
    }

    #[test]
    fn links_record_their_target() {
        let b = parse("see [docs](https://example.com/x)");
        let Block::Paragraph(p) = &b[0] else { panic!() };
        assert_eq!(p.spans[0].link.as_deref(), Some("https://example.com/x"));
        assert_eq!(&p.text[p.spans[0].range.clone()], "docs");
    }

    #[test]
    fn tables_split_header_and_rows() {
        let b = parse("| a | b |\n|---|---|\n| 1 | 2 |");
        let Block::Table(head, rows) = &b[0] else {
            panic!("{b:?}")
        };
        assert_eq!(head.len(), 2);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][1].text, "2");
    }

    #[test]
    fn quotes_nest_blocks() {
        let b = parse("> quoted\n\n---");
        assert!(matches!(&b[0], Block::Quote(inner) if inner.len() == 1));
        assert_eq!(b[1], Block::Rule);
    }
}
