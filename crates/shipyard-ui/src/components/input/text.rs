//! Pure text logic behind the editor: char/word/line boundaries, UTF-16 conversion and [`Doc`] (text, selection, IME range, undo).

use std::ops::Range;

/// Previous char boundary before `i`.
pub fn prev_boundary(s: &str, i: usize) -> usize {
    s[..i.min(s.len())]
        .char_indices()
        .next_back()
        .map_or(0, |(p, _)| p)
}

/// Next char boundary after `i`.
pub fn next_boundary(s: &str, i: usize) -> usize {
    let i = i.min(s.len());
    s[i..].chars().next().map_or(s.len(), |c| i + c.len_utf8())
}

#[derive(PartialEq, Clone, Copy)]
enum Class {
    Space,
    Word,
    Other,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Other
    }
}

/// Start of the word left of `i` (skipping spaces first).
pub fn word_left(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while i > 0 {
        let p = prev_boundary(s, i);
        if s[p..i]
            .chars()
            .next()
            .is_some_and(|c| class(c) == Class::Space && c != '\n')
        {
            i = p;
        } else {
            break;
        }
    }
    let Some(first) = s[..i].chars().next_back().map(class) else {
        return i;
    };
    while i > 0 {
        let p = prev_boundary(s, i);
        if s[p..i].chars().next().map(class) == Some(first) && first != Class::Space {
            i = p;
        } else {
            break;
        }
    }
    if first == Class::Space {
        prev_boundary(s, i).min(i)
    } else {
        i
    }
}

/// End of the word right of `i` (skipping spaces first).
pub fn word_right(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while i < s.len() {
        let n = next_boundary(s, i);
        if s[i..n]
            .chars()
            .next()
            .is_some_and(|c| class(c) == Class::Space && c != '\n')
        {
            i = n;
        } else {
            break;
        }
    }
    let Some(first) = s[i..].chars().next().map(class) else {
        return i;
    };
    if first == Class::Space {
        return next_boundary(s, i);
    }
    while i < s.len() {
        let n = next_boundary(s, i);
        if s[i..n].chars().next().map(class) == Some(first) {
            i = n;
        } else {
            break;
        }
    }
    i
}

/// Start of the logical line containing `i`.
pub fn line_start(s: &str, i: usize) -> usize {
    s[..i.min(s.len())].rfind('\n').map_or(0, |p| p + 1)
}

/// End of the logical line containing `i` (before its newline).
pub fn line_end(s: &str, i: usize) -> usize {
    let i = i.min(s.len());
    s[i..].find('\n').map_or(s.len(), |p| i + p)
}

/// UTF-16 offset of byte offset `off`.
pub fn utf8_to_utf16(s: &str, off: usize) -> usize {
    s[..off.min(s.len())].encode_utf16().count()
}

/// Byte offset of UTF-16 offset `off` (rounded down to a char boundary).
pub fn utf16_to_utf8(s: &str, off: usize) -> usize {
    let (mut u16s, mut u8s) = (0, 0);
    for c in s.chars() {
        if u16s >= off {
            break;
        }
        u16s += c.len_utf16();
        u8s += c.len_utf8();
    }
    u8s
}

/// A single-line field takes no line breaks: they become spaces.
pub fn single_line(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\n', '\r'], " ")
}

#[derive(Clone, Debug)]
struct Snap {
    text: String,
    pub(super) sel: Range<usize>,
}

/// Text, selection, marked (IME) range and undo history: everything about editing that needs no window.
#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub(super) text: String,
    pub(super) sel: Range<usize>,
    pub(super) reversed: bool,
    pub(super) marked: Option<Range<usize>>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    typing_end: Option<usize>,
}

const HISTORY: usize = 200;

impl Doc {
    /// A document with `text`, caret at the end.
    pub fn new(text: impl Into<String>) -> Doc {
        let text = text.into();
        let end = text.len();
        Doc {
            text,
            sel: end..end,
            ..Doc::default()
        }
    }

    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Selected byte range.
    pub fn selection(&self) -> Range<usize> {
        self.sel.clone()
    }

    /// The selected text.
    pub fn selected(&self) -> &str {
        &self.text[self.sel.clone()]
    }

    /// The moving end of the selection.
    pub fn cursor(&self) -> usize {
        if self.reversed {
            self.sel.start
        } else {
            self.sel.end
        }
    }

    /// Replace everything without touching the history (programmatic set); caret to the end.
    pub fn set_text(&mut self, text: String) {
        let end = text.len();
        self.text = text;
        self.sel = end..end;
        self.reversed = false;
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
        self.typing_end = None;
    }

    fn clamp(&self, i: usize) -> usize {
        let mut i = i.min(self.text.len());
        while !self.text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    /// Put the caret at `i`.
    pub fn move_to(&mut self, i: usize) {
        let i = self.clamp(i);
        self.sel = i..i;
        self.reversed = false;
        self.typing_end = None;
    }

    /// Extend the selection from its anchor to `i`.
    pub fn select_to(&mut self, i: usize) {
        let i = self.clamp(i);
        let anchor = if self.reversed {
            self.sel.end
        } else {
            self.sel.start
        };
        let anchor = if self.sel.is_empty() {
            self.sel.start
        } else {
            anchor
        };
        self.reversed = i < anchor;
        self.sel = anchor.min(i)..anchor.max(i);
        self.typing_end = None;
    }

    /// Select exactly `range`.
    pub fn select_range(&mut self, range: Range<usize>) {
        let (a, b) = (self.clamp(range.start), self.clamp(range.end));
        self.sel = a.min(b)..a.max(b);
        self.reversed = false;
        self.typing_end = None;
    }

    fn snapshot(&mut self) {
        self.undo.push(Snap {
            text: self.text.clone(),
            sel: self.sel.clone(),
        });
        if self.undo.len() > HISTORY {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Replace `range` with `new` and put the caret after it. `typing` merges runs of typed text into one undo step.
    pub fn replace(&mut self, range: Range<usize>, new: &str, typing: bool) {
        let (a, b) = (self.clamp(range.start), self.clamp(range.end));
        let range = a.min(b)..a.max(b);
        let merge = typing && range.is_empty() && self.typing_end == Some(range.start);
        if !merge {
            self.snapshot();
        }
        self.text.replace_range(range.clone(), new);
        let end = range.start + new.len();
        self.sel = end..end;
        self.reversed = false;
        self.marked = None;
        self.typing_end = typing.then_some(end);
    }

    /// IME composition: replace `range` with `new` and mark it; no undo step until committed.
    pub fn replace_marked(&mut self, range: Range<usize>, new: &str, select: Option<Range<usize>>) {
        let (a, b) = (self.clamp(range.start), self.clamp(range.end));
        let range = a.min(b)..a.max(b);
        if self.marked.is_none() {
            self.snapshot();
        }
        self.text.replace_range(range.clone(), new);
        self.marked = (!new.is_empty()).then(|| range.start..range.start + new.len());
        let end = range.start + new.len();
        self.sel = select
            .map(|s| range.start + s.start.min(new.len())..range.start + s.end.min(new.len()))
            .unwrap_or(end..end);
        self.reversed = false;
        self.typing_end = None;
    }

    /// The IME range, if composing.
    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Commit the composition.
    pub fn unmark(&mut self) {
        self.marked = None;
    }

    /// Step back in history.
    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else {
            return false;
        };
        self.redo.push(Snap {
            text: std::mem::replace(&mut self.text, s.text),
            sel: self.sel.clone(),
        });
        self.sel = s.sel;
        self.reversed = false;
        self.marked = None;
        self.typing_end = None;
        true
    }

    /// Step forward in history.
    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else {
            return false;
        };
        self.undo.push(Snap {
            text: std::mem::replace(&mut self.text, s.text),
            sel: self.sel.clone(),
        });
        self.sel = s.sel;
        self.reversed = false;
        self.marked = None;
        self.typing_end = None;
        true
    }
}
