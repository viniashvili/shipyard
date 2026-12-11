//! Text fields. GPUI has none built in: [`TextInput`] (one line) and [`TextArea`] (wrapped lines) are entities
//! over one shared [`Editor`] with selection, undo, clipboard, mouse selection, IME and a right-click menu.

use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, ParentElement, Pixels, Point, Render,
    ScrollEvent, SharedString, Style, Styled, Subscription, UTF16Selection, Window, actions, div,
    fill, point, px, relative, size,
};

use super::context_menu::ContextMenu;
use super::menu::MenuItem;
use crate::native::{ContextMenuDecision, Field, MenuAction, decide_context_menu};
use crate::theme::Theme;

actions!(
    shipyard_input,
    [
        Backspace,
        Delete,
        DeleteWordBack,
        DeleteWordForward,
        DeleteToLineStart,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        LineStart,
        LineEnd,
        SelectLineStart,
        SelectLineEnd,
        DocStart,
        DocEnd,
        SelectDocStart,
        SelectDocEnd,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Undo,
        Redo,
        Enter,
        Newline,
        ModEnter,
        ShowCharacterPalette,
    ]
);

/// A key string with the platform modifier (`cmd` on macOS, `ctrl` elsewhere) after `$pre`.
macro_rules! modk {
    ($pre:literal, $k:literal) => {
        if cfg!(target_os = "macos") {
            concat!($pre, "cmd-", $k)
        } else {
            concat!($pre, "ctrl-", $k)
        }
    };
}

/// A key string with the word-move modifier (`alt` on macOS, `ctrl` elsewhere) after `$pre`.
macro_rules! wordk {
    ($pre:literal, $k:literal) => {
        if cfg!(target_os = "macos") {
            concat!($pre, "alt-", $k)
        } else {
            concat!($pre, "ctrl-", $k)
        }
    };
}

/// Key bindings of the editors (context `Editor`). Call once at startup.
pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Editor");
    let mut keys = vec![
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new(wordk!("", "backspace"), DeleteWordBack, ctx),
        KeyBinding::new(wordk!("", "delete"), DeleteWordForward, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("up", Up, ctx),
        KeyBinding::new("down", Down, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new(wordk!("", "left"), WordLeft, ctx),
        KeyBinding::new(wordk!("", "right"), WordRight, ctx),
        KeyBinding::new(wordk!("shift-", "left"), SelectWordLeft, ctx),
        KeyBinding::new(wordk!("shift-", "right"), SelectWordRight, ctx),
        KeyBinding::new("home", LineStart, ctx),
        KeyBinding::new("end", LineEnd, ctx),
        KeyBinding::new("shift-home", SelectLineStart, ctx),
        KeyBinding::new("shift-end", SelectLineEnd, ctx),
        KeyBinding::new(modk!("", "a"), SelectAll, ctx),
        KeyBinding::new(modk!("", "c"), Copy, ctx),
        KeyBinding::new(modk!("", "x"), Cut, ctx),
        KeyBinding::new(modk!("", "v"), Paste, ctx),
        KeyBinding::new(modk!("", "z"), Undo, ctx),
        KeyBinding::new(modk!("shift-", "z"), Redo, ctx),
        KeyBinding::new("enter", Enter, ctx),
        KeyBinding::new("shift-enter", Newline, ctx),
        KeyBinding::new(modk!("", "enter"), ModEnter, ctx),
    ];
    if cfg!(target_os = "macos") {
        keys.extend([
            KeyBinding::new("cmd-left", LineStart, ctx),
            KeyBinding::new("cmd-right", LineEnd, ctx),
            KeyBinding::new("shift-cmd-left", SelectLineStart, ctx),
            KeyBinding::new("shift-cmd-right", SelectLineEnd, ctx),
            KeyBinding::new("cmd-up", DocStart, ctx),
            KeyBinding::new("cmd-down", DocEnd, ctx),
            KeyBinding::new("shift-cmd-up", SelectDocStart, ctx),
            KeyBinding::new("shift-cmd-down", SelectDocEnd, ctx),
            KeyBinding::new("cmd-backspace", DeleteToLineStart, ctx),
            KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, ctx),
        ]);
    } else {
        keys.extend([
            KeyBinding::new("ctrl-home", DocStart, ctx),
            KeyBinding::new("ctrl-end", DocEnd, ctx),
            KeyBinding::new("shift-ctrl-home", SelectDocStart, ctx),
            KeyBinding::new("shift-ctrl-end", SelectDocEnd, ctx),
        ]);
    }
    cx.bind_keys(keys);
}

mod layout;
mod text;

use layout::{
    Layout, Metrics, Row, area_height, index_for, point_for, scroll_y, shape, wrap_width,
};
pub use text::*;

// ---------------------------------------------------------------- the editor entity

/// What an [`Editor`] tells its owner.
#[derive(Clone, Debug)]
pub enum EditorEvent {
    /// The text changed through typing, paste, cut, undo or IME.
    Change(String),
    /// Enter (or Cmd/Ctrl+Enter) asked to submit.
    Submit(String),
}

/// Which key submits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SubmitMode {
    /// Nothing submits.
    #[default]
    None,
    /// Enter (Shift+Enter adds a line).
    Enter,
    /// Cmd/Ctrl+Enter (Enter adds a line).
    ModEnter,
}

#[derive(Clone, Copy)]
enum Move {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    DocStart,
    DocEnd,
}

/// The editing surface shared by [`TextInput`] and [`TextArea`].
pub struct Editor {
    doc: Doc,
    focus: FocusHandle,
    multiline: bool,
    /// Which key submits.
    pub submit: SubmitMode,
    /// Grey text shown when empty.
    pub placeholder: SharedString,
    /// Visible rows at minimum (multiline).
    pub rows: usize,
    /// Rows before the area scrolls (multiline).
    pub max_rows: usize,
    /// No border, background or padding.
    pub bare: bool,
    /// Monospace font.
    pub mono: bool,
    /// Font size override.
    pub text_size: Option<Pixels>,
    /// Fill the parent's height instead of sizing to the text (multiline).
    pub fill: bool,
    /// Draw the border in the error colour.
    pub invalid: bool,
    layout: Option<Layout>,
    scroll: Point<Pixels>,
    reveal: bool,
    goal_x: Option<Pixels>,
    dragging: bool,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    fn new(multiline: bool, cx: &mut Context<Self>) -> Self {
        Editor {
            doc: Doc::default(),
            focus: cx.focus_handle().tab_stop(true),
            multiline,
            submit: SubmitMode::None,
            placeholder: SharedString::default(),
            rows: if multiline { 3 } else { 1 },
            max_rows: 0,
            bare: false,
            mono: false,
            text_size: None,
            fill: false,
            invalid: false,
            layout: None,
            scroll: Point::default(),
            reveal: false,
            goal_x: None,
            dragging: false,
        }
    }

    fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = if self.multiline {
            text.to_string()
        } else {
            single_line(text)
        };
        self.doc.set_text(text);
        self.reveal = true;
        cx.notify();
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal = true;
        self.goal_x = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(EditorEvent::Change(self.doc.text().to_string()));
        cx.notify();
    }

    fn moved(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.reveal = true;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn edit(
        &mut self,
        range: Range<usize>,
        text: &str,
        typing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = if self.multiline {
            text.to_string()
        } else {
            single_line(text)
        };
        self.doc.replace(range, &text, typing);
        self.changed(window, cx);
    }

    fn target(&mut self, m: Move, select: bool) -> usize {
        let d = &self.doc;
        let (s, cur) = (d.text(), d.cursor());
        let sel = d.selection();
        match m {
            Move::Left if !select && !sel.is_empty() => sel.start,
            Move::Right if !select && !sel.is_empty() => sel.end,
            Move::Left => prev_boundary(s, cur),
            Move::Right => next_boundary(s, cur),
            Move::WordLeft => word_left(s, cur),
            Move::WordRight => word_right(s, cur),
            Move::LineStart => line_start(s, cur),
            Move::LineEnd => line_end(s, cur),
            Move::DocStart => 0,
            Move::DocEnd => s.len(),
            Move::Up | Move::Down => {
                let up = matches!(m, Move::Up);
                let Some(l) = self.layout.as_ref().filter(|_| self.multiline) else {
                    return if up { 0 } else { s.len() };
                };
                let p = point_for(&l.rows, cur, l.line_height);
                let x = *self.goal_x.get_or_insert(p.x);
                let total = l.rows.last().map_or(Pixels::ZERO, |r| r.y + r.height);
                if up && p.y < l.line_height {
                    return 0;
                }
                if !up && p.y + l.line_height >= total {
                    return s.len();
                }
                let ty = if up {
                    p.y - l.line_height * 0.5
                } else {
                    p.y + l.line_height * 1.5
                };
                index_for(&l.rows, point(x, ty), l.line_height)
            }
        }
    }

    fn do_move(&mut self, m: Move, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let keep_goal = matches!(m, Move::Up | Move::Down);
        let goal = self.goal_x;
        let t = self.target(m, select);
        if select {
            self.doc.select_to(t);
        } else {
            self.doc.move_to(t);
        }
        self.goal_x = if keep_goal {
            self.goal_x.or(goal)
        } else {
            None
        };
        self.moved(window, cx);
    }

    fn delete_to(&mut self, m: Move, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc.selection().is_empty() {
            let cur = self.doc.cursor();
            let t = self.target(m, false);
            self.doc.select_range(t.min(cur)..t.max(cur));
        }
        let sel = self.doc.selection();
        if sel.is_empty() {
            window.play_system_bell();
            return;
        }
        self.edit(sel, "", false, window, cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.doc.selection().is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.doc.selected().to_string()));
        }
    }

    fn cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.doc.selection().is_empty() {
            self.copy(cx);
            let sel = self.doc.selection();
            self.edit(sel, "", false, window, cx);
        }
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            let sel = self.doc.selection();
            self.edit(sel, &text, false, window, cx);
        }
    }

    fn enter(&mut self, shift: bool, modifier: bool, window: &mut Window, cx: &mut Context<Self>) {
        let submit = match self.submit {
            // A single-line field has no newline to insert: Enter submits, and the owner decides what that does.
            SubmitMode::None => !self.multiline,
            SubmitMode::Enter => !shift,
            SubmitMode::ModEnter => modifier,
        };
        if submit {
            cx.emit(EditorEvent::Submit(self.doc.text().to_string()));
        } else if self.multiline && !modifier {
            let sel = self.doc.selection();
            self.edit(sel, "\n", false, window, cx);
        }
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        let Some(l) = &self.layout else { return 0 };
        let local = point(
            position.x - l.bounds.left() + l.scroll.x,
            position.y - l.bounds.top() + l.scroll.y,
        );
        index_for(&l.rows, local, l.line_height)
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let i = self.index_at(ev.position);
        match ev.click_count {
            2 => {
                let s = self.doc.text();
                let (a, b) = (
                    word_left(s, next_boundary(s, i)),
                    word_right(s, prev_boundary(s, i)),
                );
                self.doc.select_range(a.min(i)..b.max(i));
            }
            n if n >= 3 => {
                let s = self.doc.text();
                self.doc.select_range(line_start(s, i)..line_end(s, i));
            }
            _ if ev.modifiers.shift => self.doc.select_to(i),
            _ => self.doc.move_to(i),
        }
        self.dragging = ev.click_count == 1;
        self.goal_x = None;
        self.moved(window, cx);
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging && ev.dragging() {
            let i = self.index_at(ev.position);
            self.doc.select_to(i);
            self.moved(window, cx);
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.dragging = false;
    }

    fn context_menu(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let ContextMenuDecision::Menu(items) = decide_context_menu(
            Some(Field { read_only: false }),
            !self.doc.selection().is_empty(),
        ) else {
            return;
        };
        let me = cx.entity();
        let items = items
            .into_iter()
            .map(|it| {
                let me = me.clone();
                let action = it.action;
                MenuItem::new(
                    it.label,
                    Rc::new(move |window: &mut Window, cx: &mut App| {
                        me.update(cx, |e, cx| {
                            window.focus(&e.focus, cx);
                            match action {
                                MenuAction::Cut => e.cut(window, cx),
                                MenuAction::Copy => e.copy(cx),
                                MenuAction::Paste => e.paste(window, cx),
                                MenuAction::SelectAll => {
                                    let n = e.doc.text().len();
                                    e.doc.select_range(0..n);
                                    e.moved(window, cx);
                                }
                            }
                        });
                    }),
                )
                .disabled(it.disabled)
            })
            .collect();
        ContextMenu::open(cx, items, ev.position);
    }

    fn wheel(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = self.layout.as_ref().filter(|_| self.multiline) else {
            return;
        };
        let total = l.rows.last().map_or(Pixels::ZERO, |r| r.y + r.height);
        let max = (total - l.bounds.size.height).max(Pixels::ZERO);
        let dy = ev.delta.pixel_delta(l.line_height).y;
        let next = (self.scroll.y - dy).clamp(Pixels::ZERO, max);
        if next != self.scroll.y {
            self.scroll.y = next;
            cx.stop_propagation();
            cx.notify();
        }
        let _ = window;
    }

    fn word_boundaries(&self, i: usize) -> Range<usize> {
        let s = self.doc.text();
        word_left(s, next_boundary(s, i))..word_right(s, prev_boundary(s, i))
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let s = self.doc.text();
        let r = utf16_to_utf8(s, range_utf16.start)..utf16_to_utf8(s, range_utf16.end);
        actual_range.replace(utf8_to_utf16(s, r.start)..utf8_to_utf16(s, r.end));
        s.get(r).map(str::to_string)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let s = self.doc.text();
        let sel = self.doc.selection();
        Some(UTF16Selection {
            range: utf8_to_utf16(s, sel.start)..utf8_to_utf16(s, sel.end),
            reversed: self.doc.cursor() == sel.start && !sel.is_empty(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let s = self.doc.text();
        self.doc
            .marked()
            .map(|r| utf8_to_utf16(s, r.start)..utf8_to_utf16(s, r.end))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.doc.unmark();
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let s = self.doc.text();
        let range = range_utf16
            .map(|r| utf16_to_utf8(s, r.start)..utf16_to_utf8(s, r.end))
            .or_else(|| self.doc.marked())
            .unwrap_or_else(|| self.doc.selection());
        let typing = range.is_empty() && !new_text.contains(char::is_whitespace);
        self.edit(range, new_text, typing, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let s = self.doc.text();
        let range = range_utf16
            .map(|r| utf16_to_utf8(s, r.start)..utf16_to_utf8(s, r.end))
            .or_else(|| self.doc.marked())
            .unwrap_or_else(|| self.doc.selection());
        let text = if self.multiline {
            new_text.to_string()
        } else {
            single_line(new_text)
        };
        let select = new_selected_range_utf16
            .map(|r| utf16_to_utf8(&text, r.start)..utf16_to_utf8(&text, r.end));
        self.doc.replace_marked(range, &text, select);
        self.changed(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let l = self.layout.as_ref()?;
        let s = self.doc.text();
        let (a, b) = (
            utf16_to_utf8(s, range_utf16.start),
            utf16_to_utf8(s, range_utf16.end),
        );
        let (pa, pb) = (
            point_for(&l.rows, a, l.line_height),
            point_for(&l.rows, b, l.line_height),
        );
        let origin = element_bounds.origin - l.scroll;
        let width = if pa.y == pb.y {
            (pb.x - pa.x).max(px(1.0))
        } else {
            px(1.0)
        };
        Some(Bounds::new(origin + pa, size(width, l.line_height)))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.layout.as_ref()?;
        Some(utf8_to_utf16(self.doc.text(), self.index_at(position)))
    }
}

struct EditorElement {
    editor: Entity<Editor>,
}

struct Prepaint {
    rows: Vec<Row>,
    selections: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
    scroll: Point<Pixels>,
    line_height: Pixels,
}

/// The width layout last measured a multiline editor at (see [`wrap_width`]).
type MeasuredWidth = Rc<std::cell::Cell<Option<Pixels>>>;

impl gpui::Element for EditorElement {
    type RequestLayoutState = MeasuredWidth;
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let (multiline, rows, max_rows, fill) = {
            let e = self.editor.read(cx);
            (
                e.multiline,
                e.rows.max(1),
                e.max_rows.max(e.rows).max(1),
                e.fill,
            )
        };
        let measured = MeasuredWidth::default();
        let metrics = Metrics::current(window);
        let lh = metrics.line_height;
        if multiline && fill {
            style.flex_grow = 1.0;
            style.min_size.height = px(0.0).into();
            return (window.request_layout(style, [], cx), measured);
        }
        if !multiline {
            style.size.height = lh.into();
            return (window.request_layout(style, [], cx), measured);
        }
        let editor = self.editor.clone();
        let seen = measured.clone();
        // Runs during layout, outside this element's text style: shape with the captured metrics.
        let id = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.unwrap_or(match available.width {
                gpui::AvailableSpace::Definite(w) => w,
                _ => px(300.0),
            });
            if known.width.is_some() {
                seen.set(Some(width));
            }
            let (_, total) = shape(
                editor.read(cx).doc.text(),
                None,
                Some(width),
                &metrics,
                window,
            );
            size(width, area_height(total, lh, rows, max_rows))
        });
        (id, measured)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        measured: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let t = Theme::get(cx).clone();
        let (multiline, text, sel, marked, cursor_idx, mut scroll, reveal) = {
            let e = self.editor.read(cx);
            (
                e.multiline,
                e.doc.text().to_string(),
                e.doc.selection(),
                e.doc.marked(),
                e.doc.cursor(),
                e.scroll,
                e.reveal,
            )
        };
        let metrics = Metrics::current(window);
        let lh = metrics.line_height;
        let wrap = multiline.then(|| wrap_width(measured.get(), bounds.size.width));
        let (rows, total) = shape(&text, marked.as_ref(), wrap, &metrics, window);
        let cur = point_for(&rows, cursor_idx, lh);
        if multiline {
            scroll.y = scroll_y(scroll.y, cur.y, lh, bounds.size.height, total, reveal);
            scroll.x = Pixels::ZERO;
        } else {
            let width = rows
                .first()
                .and_then(|r| r.line.as_ref())
                .map_or(Pixels::ZERO, |l| l.width());
            let max = (width + px(2.0) - bounds.size.width).max(Pixels::ZERO);
            if reveal {
                if cur.x < scroll.x {
                    scroll.x = cur.x;
                } else if cur.x + px(2.0) > scroll.x + bounds.size.width {
                    scroll.x = cur.x + px(2.0) - bounds.size.width;
                }
            }
            scroll.x = scroll.x.clamp(Pixels::ZERO, max);
            scroll.y = Pixels::ZERO;
        }
        self.editor.update(cx, |e, _| {
            e.scroll = scroll;
            e.reveal = false;
        });
        let origin = bounds.origin - scroll;
        let mut selections = Vec::new();
        let mut cursor = None;
        if sel.is_empty() {
            cursor = Some(fill(Bounds::new(origin + cur, size(px(1.5), lh)), t.text));
        } else {
            let (p0, p1) = (
                point_for(&rows, sel.start, lh),
                point_for(&rows, sel.end, lh),
            );
            let mut y = p0.y;
            while y <= p1.y {
                let x0 = if y == p0.y { p0.x } else { Pixels::ZERO };
                let x1 = if y == p1.y {
                    p1.x
                } else {
                    bounds.size.width.max(px(8.0))
                };
                if x1 > x0 || y < p1.y {
                    let w = (x1 - x0).max(px(4.0));
                    selections.push(fill(
                        Bounds::new(origin + point(x0, y), size(w, lh)),
                        t.select,
                    ));
                }
                y += lh;
            }
        }
        Prepaint {
            rows,
            selections,
            cursor,
            scroll,
            line_height: lh,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        let origin = bounds.origin - prepaint.scroll;
        let lh = prepaint.line_height;
        let focused = focus.is_focused(window);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for q in prepaint.selections.drain(..) {
                window.paint_quad(q);
            }
            for row in &prepaint.rows {
                if let Some(line) = &row.line {
                    let _ = line.paint(
                        origin + point(Pixels::ZERO, row.y),
                        lh,
                        gpui::TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            }
            if focused && let Some(c) = prepaint.cursor.take() {
                window.paint_quad(c);
            }
        });
        let rows = std::mem::take(&mut prepaint.rows);
        let scroll = prepaint.scroll;
        self.editor.update(cx, |e, _| {
            e.layout = Some(Layout {
                rows,
                bounds,
                line_height: lh,
                scroll,
            });
        });
    }
}

impl Render for Editor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let empty = self.doc.text().is_empty();
        let mut el = div()
            .id("editor")
            .key_context("Editor")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .min_w_0()
            .when(self.fill, |d| d.flex().flex_col().flex_1().min_h_0())
            .text_size(self.text_size.unwrap_or(t.font_size))
            .line_height(relative(1.5))
            .text_color(t.text);
        if self.mono {
            el = el.font_family(t.font_mono.clone());
        }
        if !self.bare {
            let ring = gpui::BoxShadow {
                color: t.accent_soft,
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(0.0),
                spread_radius: px(3.0),
                inset: false,
            };
            let accent = t.accent;
            el = el
                .px(px(11.0))
                .py(px(8.0))
                .bg(t.field)
                .border_1()
                .border_color(if self.invalid { t.err } else { t.border2 })
                .rounded(t.radius)
                .focus(move |s| s.border_color(accent).shadow(vec![ring]));
        }
        el = el
            .on_action(cx.listener(|e, _: &Backspace, w, cx| e.delete_to(Move::Left, w, cx)))
            .on_action(cx.listener(|e, _: &Delete, w, cx| e.delete_to(Move::Right, w, cx)))
            .on_action(
                cx.listener(|e, _: &DeleteWordBack, w, cx| e.delete_to(Move::WordLeft, w, cx)),
            )
            .on_action(
                cx.listener(|e, _: &DeleteWordForward, w, cx| e.delete_to(Move::WordRight, w, cx)),
            )
            .on_action(
                cx.listener(|e, _: &DeleteToLineStart, w, cx| e.delete_to(Move::LineStart, w, cx)),
            )
            .on_action(cx.listener(|e, _: &Left, w, cx| e.do_move(Move::Left, false, w, cx)))
            .on_action(cx.listener(|e, _: &Right, w, cx| e.do_move(Move::Right, false, w, cx)))
            .on_action(cx.listener(|e, _: &Up, w, cx| e.do_move(Move::Up, false, w, cx)))
            .on_action(cx.listener(|e, _: &Down, w, cx| e.do_move(Move::Down, false, w, cx)))
            .on_action(cx.listener(|e, _: &SelectLeft, w, cx| e.do_move(Move::Left, true, w, cx)))
            .on_action(cx.listener(|e, _: &SelectRight, w, cx| e.do_move(Move::Right, true, w, cx)))
            .on_action(cx.listener(|e, _: &SelectUp, w, cx| e.do_move(Move::Up, true, w, cx)))
            .on_action(cx.listener(|e, _: &SelectDown, w, cx| e.do_move(Move::Down, true, w, cx)))
            .on_action(
                cx.listener(|e, _: &WordLeft, w, cx| e.do_move(Move::WordLeft, false, w, cx)),
            )
            .on_action(
                cx.listener(|e, _: &WordRight, w, cx| e.do_move(Move::WordRight, false, w, cx)),
            )
            .on_action(
                cx.listener(|e, _: &SelectWordLeft, w, cx| e.do_move(Move::WordLeft, true, w, cx)),
            )
            .on_action(
                cx.listener(|e, _: &SelectWordRight, w, cx| {
                    e.do_move(Move::WordRight, true, w, cx)
                }),
            )
            .on_action(
                cx.listener(|e, _: &LineStart, w, cx| e.do_move(Move::LineStart, false, w, cx)),
            )
            .on_action(cx.listener(|e, _: &LineEnd, w, cx| e.do_move(Move::LineEnd, false, w, cx)))
            .on_action(
                cx.listener(|e, _: &SelectLineStart, w, cx| {
                    e.do_move(Move::LineStart, true, w, cx)
                }),
            )
            .on_action(
                cx.listener(|e, _: &SelectLineEnd, w, cx| e.do_move(Move::LineEnd, true, w, cx)),
            )
            .on_action(
                cx.listener(|e, _: &DocStart, w, cx| e.do_move(Move::DocStart, false, w, cx)),
            )
            .on_action(cx.listener(|e, _: &DocEnd, w, cx| e.do_move(Move::DocEnd, false, w, cx)))
            .on_action(
                cx.listener(|e, _: &SelectDocStart, w, cx| e.do_move(Move::DocStart, true, w, cx)),
            )
            .on_action(
                cx.listener(|e, _: &SelectDocEnd, w, cx| e.do_move(Move::DocEnd, true, w, cx)),
            )
            .on_action(cx.listener(|e, _: &SelectAll, w, cx| {
                let n = e.doc.text().len();
                e.doc.select_range(0..n);
                e.moved(w, cx);
            }))
            .on_action(cx.listener(|e, _: &Copy, _, cx| e.copy(cx)))
            .on_action(cx.listener(|e, _: &Cut, w, cx| e.cut(w, cx)))
            .on_action(cx.listener(|e, _: &Paste, w, cx| e.paste(w, cx)))
            .on_action(cx.listener(|e, _: &Undo, w, cx| {
                if e.doc.undo() {
                    e.changed(w, cx);
                }
            }))
            .on_action(cx.listener(|e, _: &Redo, w, cx| {
                if e.doc.redo() {
                    e.changed(w, cx);
                }
            }))
            .on_action(cx.listener(|e, _: &Enter, w, cx| e.enter(false, false, w, cx)))
            .on_action(cx.listener(|e, _: &Newline, w, cx| e.enter(true, false, w, cx)))
            .on_action(cx.listener(|e, _: &ModEnter, w, cx| e.enter(false, true, w, cx)))
            .on_action(cx.listener(|_, _: &ShowCharacterPalette, w, _| w.show_character_palette()))
            .on_mouse_down(MouseButton::Left, cx.listener(Editor::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Editor::context_menu))
            .on_mouse_up(MouseButton::Left, cx.listener(Editor::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Editor::mouse_up))
            .on_mouse_move(cx.listener(Editor::mouse_move))
            .on_scroll(cx.listener(Editor::wheel));
        let _ = Editor::word_boundaries;
        el.child(
            div()
                .relative()
                .w_full()
                .when(self.fill, |d| d.flex().flex_col().flex_1().min_h_0())
                .when_placeholder(empty, self.placeholder.clone(), t.text_faint)
                .child(EditorElement {
                    editor: cx.entity(),
                }),
        )
    }
}

/// Placeholder text behind the editing surface while it is empty.
trait WhenPlaceholder {
    fn when_placeholder(self, empty: bool, text: SharedString, color: gpui::Hsla) -> Self;
}

impl WhenPlaceholder for gpui::Div {
    fn when_placeholder(self, empty: bool, text: SharedString, color: gpui::Hsla) -> Self {
        if empty && !text.is_empty() {
            self.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .text_color(color)
                    .child(text),
            )
        } else {
            self
        }
    }
}

// ---------------------------------------------------------------- public entities

/// Callback with the new text.
pub type OnText = Box<dyn Fn(&str, &mut Window, &mut Context<TextInput>)>;
/// Callback with the new text of a [`TextArea`].
pub type OnAreaText = Box<dyn Fn(&str, &mut Window, &mut Context<TextArea>)>;
/// Submit callback. It runs deferred, after the input's own update has ended, so it may read or
/// update the input (a handler called inside that update panics: "already being updated").
pub type OnSubmit = std::rc::Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// Single-line input; Enter submits.
pub struct TextInput {
    editor: Entity<Editor>,
    value: String,
    /// Grey text shown when empty.
    pub placeholder: SharedString,
    /// Called on every edit.
    pub on_change: Option<OnText>,
    /// Called on Enter.
    pub on_submit: Option<OnSubmit>,
    bare: bool,
    mono: bool,
    text_size: Option<Pixels>,
    _sub: Subscription,
}

impl TextInput {
    /// An empty input.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| Editor::new(false, cx));
        let sub = cx.subscribe_in(
            &editor,
            window,
            |this: &mut Self, _, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Change(v) => {
                    this.value = v.clone();
                    if let Some(f) = &this.on_change {
                        f(v, window, cx);
                    }
                }
                EditorEvent::Submit(v) => {
                    if let Some(f) = this.on_submit.clone() {
                        let v = v.clone();
                        window.defer(cx, move |window, cx| f(&v, window, cx));
                    }
                }
            },
        );
        TextInput {
            editor,
            value: String::new(),
            placeholder: SharedString::default(),
            on_change: None,
            on_submit: None,
            bare: false,
            mono: false,
            text_size: None,
            _sub: sub,
        }
    }

    /// Current text.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Replace the text (does not call `on_change`).
    pub fn set_value(&mut self, value: impl Into<String>, cx: &mut Context<Self>) {
        self.value = value.into();
        let v = self.value.clone();
        self.editor.update(cx, |e, cx| e.set_text(&v, cx));
        cx.notify();
    }

    /// Move keyboard focus here.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.editor.read(cx).focus.clone();
        window.focus(&handle, cx);
    }

    /// Select all the text.
    pub fn select_all(&self, cx: &mut App) {
        self.editor.update(cx, |e, cx| {
            let n = e.doc.text().len();
            e.doc.select_range(0..n);
            cx.notify();
        });
    }

    /// Set the placeholder.
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// No border, background or padding: the caller draws the field.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// Monospace font.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Font size override.
    pub fn text_size(mut self, size: Pixels) -> Self {
        self.text_size = Some(size);
        self
    }

    /// Set the change callback.
    pub fn on_change(
        mut self,
        f: impl Fn(&str, &mut Window, &mut Context<Self>) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    /// Set the submit callback.
    pub fn on_submit(mut self, f: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_submit = Some(std::rc::Rc::new(f));
        self
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (ph, submit, bare, mono, size) = (
            self.placeholder.clone(),
            if self.on_submit.is_some() {
                SubmitMode::Enter
            } else {
                SubmitMode::None
            },
            self.bare,
            self.mono,
            self.text_size,
        );
        self.editor.update(cx, |e, _| {
            e.placeholder = ph;
            e.submit = submit;
            e.bare = bare;
            e.mono = mono;
            e.text_size = size;
        });
        self.editor.clone()
    }
}

/// Multi-line input; Enter sends when `on_submit` is set (Shift+Enter adds a line), else Enter adds a line.
pub struct TextArea {
    editor: Entity<Editor>,
    value: String,
    /// Grey text shown when empty.
    pub placeholder: SharedString,
    /// Visible rows.
    pub rows: usize,
    /// Rows before it scrolls; the area grows from `rows` up to this. Default: same as `rows`.
    pub max_rows: usize,
    /// Called on every edit.
    pub on_change: Option<OnAreaText>,
    /// Called on Enter (Cmd/Ctrl+Enter when `submit_on_mod_enter`).
    pub on_submit: Option<OnSubmit>,
    /// Submit with Cmd/Ctrl+Enter instead of Enter.
    pub submit_on_mod_enter: bool,
    bare: bool,
    mono: bool,
    fill: bool,
    invalid: bool,
    text_size: Option<Pixels>,
    _sub: Subscription,
}

impl TextArea {
    /// An empty area.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| Editor::new(true, cx));
        let sub = cx.subscribe_in(
            &editor,
            window,
            |this: &mut Self, _, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Change(v) => {
                    this.value = v.clone();
                    if let Some(f) = &this.on_change {
                        f(v, window, cx);
                    }
                }
                EditorEvent::Submit(v) => {
                    if let Some(f) = this.on_submit.clone() {
                        let v = v.clone();
                        window.defer(cx, move |window, cx| f(&v, window, cx));
                    }
                }
            },
        );
        TextArea {
            editor,
            value: String::new(),
            placeholder: SharedString::default(),
            rows: 3,
            max_rows: 0,
            on_change: None,
            on_submit: None,
            submit_on_mod_enter: false,
            bare: false,
            mono: false,
            fill: false,
            invalid: false,
            text_size: None,
            _sub: sub,
        }
    }

    /// Fill the parent's height (which must be definite) instead of sizing to the text; scrolls inside.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    /// Draw the border in the error colour.
    pub fn set_invalid(&mut self, invalid: bool) {
        self.invalid = invalid;
    }

    /// Current text.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Replace the text (does not call `on_change`).
    pub fn set_value(&mut self, value: impl Into<String>, cx: &mut Context<Self>) {
        self.value = value.into();
        let v = self.value.clone();
        self.editor.update(cx, |e, cx| e.set_text(&v, cx));
        cx.notify();
    }

    /// Move keyboard focus here.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.editor.read(cx).focus.clone();
        window.focus(&handle, cx);
    }

    /// Set the placeholder.
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// Set the number of visible rows.
    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows;
        self
    }

    /// Grow with the text up to `rows` rows, then scroll.
    pub fn max_rows(mut self, rows: usize) -> Self {
        self.max_rows = rows;
        self
    }

    /// No border, background or padding: the caller draws the field.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// Monospace font.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Font size override.
    pub fn text_size(mut self, size: Pixels) -> Self {
        self.text_size = Some(size);
        self
    }

    /// Set the change callback.
    pub fn on_change(
        mut self,
        f: impl Fn(&str, &mut Window, &mut Context<Self>) + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    /// Set the submit callback.
    pub fn on_submit(mut self, f: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_submit = Some(std::rc::Rc::new(f));
        self
    }
}

impl Focusable for TextArea {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus.clone()
    }
}

impl Render for TextArea {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let submit = match (self.on_submit.is_some(), self.submit_on_mod_enter) {
            (false, _) => SubmitMode::None,
            (true, false) => SubmitMode::Enter,
            (true, true) => SubmitMode::ModEnter,
        };
        let (ph, rows, max_rows, bare, mono, size, fill_h, invalid) = (
            self.placeholder.clone(),
            self.rows,
            self.max_rows,
            self.bare,
            self.mono,
            self.text_size,
            self.fill,
            self.invalid,
        );
        self.editor.update(cx, |e, _| {
            e.placeholder = ph;
            e.submit = submit;
            e.rows = rows;
            e.max_rows = max_rows;
            e.bare = bare;
            e.mono = mono;
            e.text_size = size;
            e.fill = fill_h;
            e.invalid = invalid;
        });
        self.editor.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Enter must be able to read the input in its submit handler (it used to panic with
    /// "cannot read TextArea while it is already being updated").
    #[cfg(feature = "snapshot")]
    #[gpui::test]
    fn submit_handler_can_read_the_input(cx: &mut gpui::TestAppContext) {
        use std::cell::RefCell;
        use std::rc::Rc;
        cx.update(|cx| {
            bind_keys(cx);
            cx.set_global(crate::theme::Theme::build(&Default::default(), true));
        });
        let (area, cx) = cx.add_window_view(TextArea::new);
        let seen = Rc::new(RefCell::new(None));
        area.update_in(cx, |a, window, cx| {
            let me = cx.entity();
            let seen = seen.clone();
            a.on_submit = Some(Rc::new(move |_, _, cx| {
                *seen.borrow_mut() = Some(me.read(cx).value().to_string());
            }));
            a.focus(window, cx);
        });
        cx.simulate_input("hi");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(seen.borrow().as_deref(), Some("hi"));
    }

    #[test]
    fn boundaries_respect_multibyte_chars() {
        let s = "a\u{1F642}b";
        assert_eq!(next_boundary(s, 1), 5);
        assert_eq!(prev_boundary(s, 5), 1);
        assert_eq!(prev_boundary(s, 0), 0);
        assert_eq!(next_boundary(s, s.len()), s.len());
    }

    #[test]
    fn utf16_offsets_round_trip() {
        let s = "e\u{1F642}z";
        assert_eq!(utf8_to_utf16(s, 5), 3);
        assert_eq!(utf16_to_utf8(s, 3), 5);
        assert_eq!(utf16_to_utf8(s, 99), s.len());
    }

    #[test]
    fn word_moves_skip_spaces_and_punctuation_runs() {
        let s = "foo  bar.baz";
        assert_eq!(word_right(s, 0), 3);
        assert_eq!(word_right(s, 3), 8);
        assert_eq!(word_left(s, 12), 9);
        assert_eq!(word_left(s, 9), 8);
        assert_eq!(word_left(s, 8), 5);
        assert_eq!(word_left(s, 0), 0);
        assert_eq!(word_right(s, s.len()), s.len());
    }

    #[test]
    fn line_bounds_use_logical_lines() {
        let s = "ab\ncde\n";
        assert_eq!(line_start(s, 4), 3);
        assert_eq!(line_end(s, 4), 6);
        assert_eq!(line_start(s, 0), 0);
        assert_eq!(line_end(s, 7), 7);
    }

    #[test]
    fn single_line_flattens_breaks() {
        assert_eq!(single_line("a\nb\r\nc"), "a b c");
    }

    #[test]
    fn replace_moves_the_caret_and_undo_restores() {
        let mut d = Doc::new("hello");
        d.replace(0..0, ">", false);
        assert_eq!(d.text(), ">hello");
        assert_eq!(d.cursor(), 1);
        assert!(d.undo());
        assert_eq!(d.text(), "hello");
        assert!(d.redo());
        assert_eq!(d.text(), ">hello");
        assert!(!d.redo());
    }

    #[test]
    fn typing_runs_merge_into_one_undo_step() {
        let mut d = Doc::new("");
        for (i, c) in ["a", "b", "c"].iter().enumerate() {
            d.replace(i..i, c, true);
        }
        assert_eq!(d.text(), "abc");
        assert!(d.undo());
        assert_eq!(d.text(), "");
        assert!(!d.undo());
    }

    #[test]
    fn moving_the_caret_splits_typing_runs() {
        let mut d = Doc::new("");
        d.replace(0..0, "a", true);
        d.move_to(0);
        d.replace(0..0, "b", true);
        assert!(d.undo());
        assert_eq!(d.text(), "a");
    }

    #[test]
    fn selection_extends_from_its_anchor_both_ways() {
        let mut d = Doc::new("abcdef");
        d.move_to(3);
        d.select_to(5);
        assert_eq!(d.selection(), 3..5);
        d.select_to(1);
        assert_eq!(d.selection(), 1..3);
        assert_eq!(d.cursor(), 1);
        assert_eq!(d.selected(), "bc");
    }

    #[test]
    fn marked_text_replaces_itself_until_committed() {
        let mut d = Doc::new("AZ");
        d.replace_marked(1..1, "\u{6F22}", None);
        assert_eq!(d.text(), "A\u{6F22}Z");
        assert_eq!(d.marked(), Some(1..4));
        d.replace_marked(1..4, "\u{6F22}\u{5B57}", None);
        assert_eq!(d.text(), "A\u{6F22}\u{5B57}Z");
        d.replace(1..7, "x", false);
        assert_eq!(d.text(), "AxZ");
        assert_eq!(d.marked(), None);
        assert!(d.undo());
        assert_eq!(d.text(), "A\u{6F22}\u{5B57}Z");
    }

    #[test]
    fn set_text_resets_history() {
        let mut d = Doc::new("a");
        d.replace(1..1, "b", false);
        d.set_text("fresh".into());
        assert!(!d.undo());
        assert_eq!(d.cursor(), 5);
    }
}
