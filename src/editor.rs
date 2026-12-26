//! Multi-line text editor control used by Notepad.

use minifb::Key;

use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::ui::{Mods, MouseButton, SCROLLBAR, ScrollBar, UiEvent};

const FONT: Font = Font::System;
const MARGIN: i32 = 4;
const TAB_COLUMNS: i32 = 8;
const MAX_UNDO: usize = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

struct Snapshot {
    lines: Vec<Vec<char>>,
    caret: Pos,
}

/// Consecutive edits of the same kind undo together.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Typing,
    Deleting,
    Other,
}

pub struct Editor {
    /// Never empty.
    lines: Vec<Vec<char>>,
    caret: Pos,
    anchor: Pos,
    /// Column position, in pixels, that vertical movement tries to keep.
    goal: Option<i32>,
    vbar: ScrollBar,
    hbar: ScrollBar,
    dragging: bool,
    undo: Vec<Snapshot>,
    last_edit: Option<Edit>,
    pub modified: bool,
    /// Cached advance widths of Latin-1 characters.
    widths: Vec<i32>,
    /// Pixel width of the longest line, recomputed after edits.
    longest: Option<i32>,
    /// Visible text size from the last layout.
    rows: usize,
    view_w: i32,
    /// Scroll the caret into view at the next opportunity.
    reveal: bool,
}

impl Editor {
    /// Accepts any line ending style.
    pub fn new(text: &str) -> Self {
        let widths =
            (0..=255u8).map(|b| FONT.width(char::from(b).encode_utf8(&mut [0; 4]))).collect();
        let mut hbar = ScrollBar::horizontal();
        hbar.line = 16;
        Self {
            lines: split_lines(text),
            caret: Pos::default(),
            anchor: Pos::default(),
            goal: None,
            vbar: ScrollBar::vertical(),
            hbar,
            dragging: false,
            undo: Vec::new(),
            last_edit: None,
            modified: false,
            widths,
            longest: None,
            rows: 1,
            view_w: 1,
            reveal: false,
        }
    }

    /// The document with `\n` line endings.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.extend(line);
        }
        out
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    fn selection(&self) -> (Pos, Pos) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn selected_text(&self) -> String {
        let (from, to) = self.selection();
        let mut out = String::new();
        for (l, line) in self.lines.iter().enumerate().take(to.line + 1).skip(from.line) {
            let start = if l == from.line { from.col } else { 0 };
            let end = if l == to.line { to.col } else { line.len() };
            if l > from.line {
                out.push('\n');
            }
            out.extend(&line[start..end]);
        }
        out
    }

    pub fn select_all(&mut self) {
        self.anchor = Pos::default();
        self.caret = self.end();
        self.last_edit = None;
    }

    pub fn copy(&self, clipboard: &mut String) {
        if self.has_selection() {
            *clipboard = self.selected_text();
        }
    }

    pub fn cut(&mut self, clipboard: &mut String) {
        self.copy(clipboard);
        self.delete_selection();
    }

    pub fn delete_selection(&mut self) {
        if self.has_selection() {
            self.replace("", Edit::Other);
        }
    }

    /// Replaces the selection with `text`.
    pub fn insert(&mut self, text: &str) {
        self.replace(text, Edit::Other);
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.lines = s.lines;
            self.caret = s.caret;
            self.anchor = s.caret;
            self.modified = true;
            self.last_edit = None;
            self.longest = None;
            self.scroll_to_caret();
        }
    }

    /// Selects the next occurrence of `needle` after the selection, ignoring case.
    pub fn find(&mut self, needle: &str) -> bool {
        let fold = |c: &char| c.to_lowercase().next().unwrap_or(*c);
        let needle: Vec<char> = needle.chars().map(|c| fold(&c)).collect();
        if needle.is_empty() {
            return false;
        }
        let from = self.selection().1;
        for l in from.line..self.lines.len() {
            let line: Vec<char> = self.lines[l].iter().map(fold).collect();
            let start = if l == from.line { from.col } else { 0 };
            if let Some(at) = line[start..].windows(needle.len()).position(|w| w == needle) {
                self.anchor = Pos { line: l, col: start + at };
                self.caret = Pos { line: l, col: start + at + needle.len() };
                self.last_edit = None;
                self.scroll_to_caret();
                return true;
            }
        }
        false
    }

    // --- Editing ------------------------------------------------------------------------

    fn end(&self) -> Pos {
        let line = self.lines.len() - 1;
        Pos { line, col: self.lines[line].len() }
    }

    fn replace(&mut self, text: &str, kind: Edit) {
        if self.last_edit != Some(kind) || kind == Edit::Other || self.has_selection() {
            if self.undo.len() == MAX_UNDO {
                self.undo.remove(0);
            }
            self.undo.push(Snapshot { lines: self.lines.clone(), caret: self.caret });
        }
        let (from, to) = self.selection();
        let tail = self.lines[to.line].split_off(to.col);
        if to.line > from.line {
            self.lines.drain(from.line + 1..=to.line);
        }
        self.lines[from.line].truncate(from.col);

        let mut new = split_lines(text);
        let last = new.len() - 1;
        let col = new[last].len() + if last == 0 { from.col } else { 0 };
        new[last].extend(tail);
        let mut new = new.into_iter();
        self.lines[from.line].extend(new.next().unwrap_or_default());
        let at = from.line + 1;
        self.lines.splice(at..at, new);

        self.caret = Pos { line: from.line + last, col };
        self.anchor = self.caret;
        self.modified = true;
        self.last_edit = Some(kind);
        self.longest = None;
        self.goal = None;
        self.scroll_to_caret();
    }

    /// Deletes the selection, or everything between the caret and `to`.
    fn delete_to(&mut self, to: Pos) {
        if self.has_selection() {
            self.replace("", Edit::Other);
        } else if to != self.caret {
            // Not a user-visible selection, so it must not break up the undo group.
            let grouped = self.last_edit == Some(Edit::Deleting);
            self.anchor = to;
            self.replace("", Edit::Deleting);
            if grouped {
                self.undo.pop();
            }
        }
    }

    fn before(&self, p: Pos) -> Pos {
        if p.col > 0 {
            Pos { col: p.col - 1, ..p }
        } else if p.line > 0 {
            Pos { line: p.line - 1, col: self.lines[p.line - 1].len() }
        } else {
            p
        }
    }

    fn after(&self, p: Pos) -> Pos {
        if p.col < self.lines[p.line].len() {
            Pos { col: p.col + 1, ..p }
        } else if p.line + 1 < self.lines.len() {
            Pos { line: p.line + 1, col: 0 }
        } else {
            p
        }
    }

    /// Skips to the start of the next word in the direction of `step`.
    fn word(&self, mut p: Pos, step: impl Fn(&Self, Pos) -> Pos, back: bool) -> Pos {
        let space = |p: Pos| self.lines[p.line].get(p.col).is_none_or(|c| c.is_whitespace());
        loop {
            let next = step(self, p);
            if next == p {
                return p;
            }
            p = next;
            let start = p.col == 0 || space(Pos { col: p.col - 1, ..p });
            if start && (!space(p) || p.col == 0 && (back || self.lines[p.line].is_empty())) {
                return p;
            }
        }
    }

    fn go(&mut self, to: Pos, extend: bool) {
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
        self.last_edit = None;
        self.goal = None;
        self.scroll_to_caret();
    }

    fn go_vertically(&mut self, by: i32, extend: bool) {
        let goal = self.goal.unwrap_or_else(|| self.x_of(self.caret));
        let last = self.lines.len() as i32 - 1;
        let line = (self.caret.line as i32 + by).clamp(0, last) as usize;
        self.go(Pos { line, col: self.col_at(line, goal) }, extend);
        self.goal = Some(goal);
    }

    // --- Geometry -----------------------------------------------------------------------

    fn char_width(&self, c: char) -> i32 {
        match self.widths.get(c as usize) {
            Some(w) => *w,
            None => FONT.width(c.encode_utf8(&mut [0; 4])),
        }
    }

    /// Advances `x` (relative to the line start) past `c`.
    fn advance(&self, x: i32, c: char) -> i32 {
        if c == '\t' {
            let stop = TAB_COLUMNS * self.widths[usize::from(b'x')];
            (x / stop + 1) * stop
        } else {
            x + self.char_width(c)
        }
    }

    fn x_of(&self, p: Pos) -> i32 {
        self.lines[p.line][..p.col].iter().fold(0, |x, c| self.advance(x, *c))
    }

    fn col_at(&self, line: usize, target: i32) -> usize {
        let mut x = 0;
        for (i, c) in self.lines[line].iter().enumerate() {
            let next = self.advance(x, *c);
            if target < (x + next) / 2 {
                return i;
            }
            x = next;
        }
        self.lines[line].len()
    }

    fn pos_at(&self, area: Rect, x: i32, y: i32) -> Pos {
        let line = (y - area.y).div_euclid(FONT.height()) + self.vbar.pos;
        let line = line.clamp(0, self.lines.len() as i32 - 1) as usize;
        Pos { line, col: self.col_at(line, x - area.x + self.hbar.pos) }
    }

    /// Text area, vertical bar and horizontal bar.
    fn layout(r: Rect) -> (Rect, Rect, Rect) {
        // The bars overlap the window border by one pixel, as the original's do.
        let (w, h) = (r.w - SCROLLBAR + 1, r.h - SCROLLBAR + 1);
        let text = Rect::new(r.x + MARGIN, r.y + 1, w - MARGIN, h - 1);
        let v = Rect::new(r.x + w, r.y - 1, SCROLLBAR, h + 1);
        (text, v, Rect::new(r.x - 1, r.y + h, w + 1, SCROLLBAR))
    }

    pub fn text_area(r: Rect) -> Rect {
        Self::layout(r).0
    }

    fn sync(&mut self, r: Rect) {
        let text = Self::layout(r).0;
        self.rows = (text.h / FONT.height()).max(1) as usize;
        let rows = self.rows as i32;
        self.vbar.set_range(self.lines.len() as i32 - rows, rows - 1);
        let longest = self.longest.unwrap_or_else(|| {
            let end = |l: &Vec<char>| l.iter().fold(0, |x, c| self.advance(x, *c));
            self.lines.iter().map(end).max().unwrap_or(0)
        });
        self.longest = Some(longest);
        self.hbar.set_range(longest + 8 - text.w, text.w / 2);
        self.view_w = text.w;
    }

    fn scroll_to_caret(&mut self) {
        self.reveal = true;
    }

    fn reveal_caret(&mut self) {
        if !std::mem::take(&mut self.reveal) {
            return;
        }
        let line = self.caret.line as i32;
        let v = &mut self.vbar;
        v.pos = v.pos.clamp((line - self.rows as i32 + 1).max(0), line).min(v.max);
        let x = self.x_of(self.caret);
        let right = x + 4 - self.view_w;
        if x < self.hbar.pos {
            self.hbar.pos = (x - self.view_w / 4).max(0);
        } else if right > self.hbar.pos {
            self.hbar.pos = (right + self.view_w / 4).min(self.hbar.max);
        }
    }

    // --- Events and drawing -------------------------------------------------------------

    pub fn event(&mut self, ev: &UiEvent, r: Rect, clipboard: &mut String) {
        self.sync(r);
        let (area, vr, hr) = Self::layout(r);
        if self.vbar.event(ev, vr) || self.hbar.event(ev, hr) {
            return;
        }
        match *ev {
            UiEvent::Char(c) => self.replace(&c.to_string(), Edit::Typing),
            UiEvent::Key { key, mods } => self.key(key, mods, clipboard),
            UiEvent::MouseDown { x, y, button: MouseButton::Left, double, mods } => {
                let p = self.pos_at(area, x, y);
                self.go(p, mods.shift);
                if double {
                    self.select_word(p);
                } else {
                    self.dragging = true;
                }
            }
            UiEvent::MouseMove { x, y, .. } if self.dragging => {
                let p = self.pos_at(area, x, y);
                if p != self.caret {
                    self.go(p, true);
                }
            }
            UiEvent::MouseUp { .. } => self.dragging = false,
            UiEvent::Wheel { notches, .. } => self.vbar.scroll(notches * 3),
            _ => {}
        }
        self.sync(r);
        self.reveal_caret();
    }

    fn select_word(&mut self, p: Pos) {
        let line = &self.lines[p.line];
        let word = |c: &char| c.is_alphanumeric() || *c == '_';
        let start = line[..p.col].iter().rposition(|c| !word(c)).map_or(0, |i| i + 1);
        let end = line[p.col..].iter().position(|c| !word(c)).map_or(line.len(), |i| p.col + i);
        self.anchor = Pos { col: start, ..p };
        self.caret = Pos { col: end, ..p };
    }

    fn key(&mut self, key: Key, mods: Mods, clipboard: &mut String) {
        if mods.alt {
            return;
        }
        let (c, shift, page) = (self.caret, mods.shift, self.rows.max(2) as i32 - 1);
        match (key, mods.ctrl) {
            (Key::Left, false) => self.go(self.before(c), shift),
            (Key::Right, false) => self.go(self.after(c), shift),
            (Key::Left, true) => self.go(self.word(c, Self::before, true), shift),
            (Key::Right, true) => self.go(self.word(c, Self::after, false), shift),
            (Key::Up, false) => self.go_vertically(-1, shift),
            (Key::Down, false) => self.go_vertically(1, shift),
            (Key::PageUp, false) => self.go_vertically(-page, shift),
            (Key::PageDown, false) => self.go_vertically(page, shift),
            (Key::Home, false) => self.go(Pos { col: 0, ..c }, shift),
            (Key::End, false) => self.go(Pos { col: self.lines[c.line].len(), ..c }, shift),
            (Key::Home, true) => self.go(Pos::default(), shift),
            (Key::End, true) => self.go(self.end(), shift),
            (Key::Enter, _) => self.replace("\n", Edit::Other),
            (Key::Tab, false) => self.replace("\t", Edit::Typing),
            (Key::Backspace, false) => self.delete_to(self.before(c)),
            (Key::Delete, false) if shift => self.cut(clipboard),
            (Key::Delete, false) => self.delete_to(self.after(c)),
            (Key::Insert, true) | (Key::C, true) => self.copy(clipboard),
            (Key::Insert, false) if shift => self.insert(clipboard),
            (Key::V, true) => self.insert(clipboard),
            (Key::X, true) => self.cut(clipboard),
            (Key::A, true) => self.select_all(),
            (Key::Z, true) => self.undo(),
            _ => {}
        }
    }

    pub fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, caret: bool) {
        self.sync(r);
        self.reveal_caret();
        let (area, vr, hr) = Self::layout(r);
        fb.fill(r, WHITE);
        let (from, to) = self.selection();
        let clip = Rect::new(area.x - 1, area.y, area.w + 1, area.h);
        fb.clipped(clip, |fb| {
            let first = self.vbar.pos as usize;
            for l in first..self.lines.len().min(first + self.rows + 1) {
                let y = area.y + (l - first) as i32 * FONT.height();
                let origin = area.x - self.hbar.pos;
                let mut x = 0;
                for (col, c) in self.lines[l].iter().enumerate() {
                    let next = self.advance(x, *c);
                    if origin + next >= clip.x {
                        let p = Pos { line: l, col };
                        let selected = from <= p && p < to;
                        if selected {
                            let cell = Rect::new(origin + x, y, next - x, FONT.height());
                            fb.fill(cell, NAVY);
                        }
                        if *c != '\t' && *c != ' ' {
                            let color = if selected { WHITE } else { BLACK };
                            fb.text(FONT, origin + x, y, c.encode_utf8(&mut [0; 4]), color);
                        }
                    }
                    x = next;
                    if origin + x > clip.right() {
                        break;
                    }
                }
                if caret && self.caret.line == l {
                    fb.vline(origin + self.x_of(self.caret), y, FONT.height(), BLACK);
                }
            }
        });
        self.vbar.draw(fb, vr);
        self.hbar.draw(fb, hr);
        let corner = Rect::new(vr.x, hr.y, SCROLLBAR, SCROLLBAR);
        fb.fill(corner, FACE);
    }
}

fn split_lines(text: &str) -> Vec<Vec<char>> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.split('\n').map(|l| l.chars().collect()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Rect = Rect::new(0, 0, 300, 200);

    struct Rig(Editor, String);

    impl Rig {
        fn new(text: &str) -> Self {
            Rig(Editor::new(text), String::new())
        }

        fn key(&mut self, key: Key, ctrl: bool, shift: bool) {
            let mods = Mods { ctrl, shift, alt: false };
            self.0.event(&UiEvent::Key { key, mods }, R, &mut self.1);
        }

        fn keys(&mut self, keys: &[Key]) {
            keys.iter().for_each(|k| self.key(*k, false, false));
        }

        fn typed(&mut self, s: &str) {
            s.chars().for_each(|c| self.0.event(&UiEvent::Char(c), R, &mut self.1));
        }
    }

    #[test]
    fn typing_and_deleting_across_lines() {
        let mut e = Rig::new("one\r\ntwo");
        e.keys(&[Key::End]);
        e.typed("!");
        e.keys(&[Key::Enter]);
        e.typed("mid");
        assert_eq!(e.0.text(), "one!\nmid\ntwo");
        e.keys(&[Key::Delete]);
        assert_eq!(e.0.text(), "one!\nmidtwo");
        e.keys(&[Key::Home, Key::Backspace]);
        assert_eq!(e.0.text(), "one!midtwo");
        assert_eq!(e.0.caret, Pos { line: 0, col: 4 });
        e.keys(&[Key::Home, Key::Backspace]);
        assert!(e.0.modified);
    }

    #[test]
    fn selection_and_clipboard() {
        let mut e = Rig::new("alpha\nbeta\ngamma");
        e.keys(&[Key::Right, Key::Right]);
        e.key(Key::Down, false, true);
        assert_eq!(e.0.selected_text().split('\n').next(), Some("pha"));
        e.key(Key::X, true, false);
        assert_eq!(e.0.lines.len(), 2);
        e.key(Key::V, true, false);
        assert_eq!(e.0.text(), "alpha\nbeta\ngamma");
        e.key(Key::A, true, false);
        e.typed("x");
        assert_eq!(e.0.text(), "x");
        e.key(Key::Z, true, false);
        assert_eq!(e.0.text(), "alpha\nbeta\ngamma");
    }

    #[test]
    fn undo_groups_runs_of_edits() {
        let mut e = Rig::new("");
        e.typed("hello");
        e.keys(&[Key::Backspace; 3]);
        e.key(Key::Z, true, false);
        assert_eq!(e.0.text(), "hello");
        e.key(Key::Z, true, false);
        assert_eq!(e.0.text(), "");
        assert!(!e.0.can_undo());
    }

    #[test]
    fn vertical_movement_keeps_its_column() {
        let mut e = Rig::new("wide line\n\nwide line");
        e.keys(&[Key::End, Key::Down, Key::Down]);
        assert_eq!(e.0.caret, Pos { line: 2, col: 9 });
        e.keys(&[Key::PageUp, Key::PageDown, Key::PageDown]);
        assert_eq!(e.0.caret.line, 2);
    }

    #[test]
    fn word_movement_terminates() {
        let mut e = Rig::new("one two\n\n  three ");
        for want in [(0, 4), (1, 0), (2, 2), (2, 8)] {
            e.key(Key::Right, true, false);
            assert_eq!((e.0.caret.line, e.0.caret.col), want);
        }
        for _ in 0..6 {
            e.key(Key::Left, true, false);
        }
        assert_eq!(e.0.caret, Pos::default());
    }

    #[test]
    fn find_ignores_case_and_moves_on() {
        let mut e = Rig::new("Cat\ncat cat");
        for want in [(0, 3), (1, 3), (1, 7)] {
            assert!(e.0.find("CAT"));
            assert_eq!((e.0.caret.line, e.0.caret.col), want);
        }
        assert!(!e.0.find("cat"));
        assert!(!e.0.find(""));
    }

    #[test]
    fn scrolls_to_follow_the_caret() {
        let mut e = Rig::new(&"line\n".repeat(100));
        e.key(Key::End, true, false);
        assert_eq!(e.0.vbar.pos, e.0.vbar.max);
        e.typed(&"W".repeat(100));
        assert!(e.0.hbar.pos > 0);
        let mut fb = FrameBuffer::new(320, 220);
        e.0.draw(&mut fb, R, true);
        e.0.draw(&mut fb, Rect::new(0, 0, 5, 5), true);
        e.key(Key::Home, true, false);
        assert_eq!((e.0.vbar.pos, e.0.hbar.pos), (0, 0));
    }

    #[test]
    fn mouse_selection() {
        let mut e = Rig::new("hello world");
        let down = |x, double| UiEvent::MouseDown {
            x,
            y: 5,
            button: MouseButton::Left,
            double,
            mods: Mods::NONE,
        };
        e.0.event(&down(8, true), R, &mut e.1);
        assert_eq!(e.0.selected_text(), "hello");
        e.0.event(&down(0, false), R, &mut e.1);
        e.0.event(&UiEvent::MouseMove { x: 250, y: 900, left: true }, R, &mut e.1);
        assert_eq!(e.0.selected_text(), "hello world");
    }
}
