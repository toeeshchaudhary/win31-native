//! Formatted text with word wrap: the document area of Write.

use minifb::Key;

use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::ui::{Mods, MouseButton, SCROLLBAR, ScrollBar, UiEvent};

const FONT: Font = Font::System;
const LINE_H: i32 = 17;
const MARGIN: i32 = 10;
const TAB: i32 = 48;
const MAX_UNDO: usize = 100;
/// Total characters kept for undoing.
const MAX_UNDO_CHARS: usize = 4_000_000;

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDERLINE: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy)]
struct Cell {
    c: char,
    style: u8,
}

#[derive(Clone)]
struct Para {
    cells: Vec<Cell>,
    align: Align,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Pos {
    para: usize,
    col: usize,
}

/// One line on screen: part of a paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Line {
    para: usize,
    start: usize,
    end: usize,
    /// Indentation resulting from the alignment.
    x: i32,
}

/// Consecutive edits of the same kind undo together.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Typing,
    Deleting,
    Other,
}

pub struct TextView {
    /// Never empty.
    paras: Vec<Para>,
    caret: Pos,
    anchor: Pos,
    /// Style of text typed next.
    style: u8,
    goal: Option<i32>,
    pub wrap: bool,
    pub modified: bool,
    undo: Vec<(Vec<Para>, Pos)>,
    last_edit: Option<Edit>,
    vbar: ScrollBar,
    hbar: ScrollBar,
    dragging: bool,
    reveal: bool,
    /// Cached layout and the text width and wrap setting it was made for.
    lines: Vec<Line>,
    laid_out: Option<(i32, bool)>,
    longest: i32,
    rows: i32,
    widths: Vec<i32>,
}

impl TextView {
    pub fn new(text: &str) -> Self {
        let mut hbar = ScrollBar::horizontal();
        hbar.line = 16;
        let widths =
            (0..=255u8).map(|b| FONT.width(char::from(b).encode_utf8(&mut [0; 4]))).collect();
        Self {
            paras: paragraphs(text, 0, Align::Left),
            caret: Pos::default(),
            anchor: Pos::default(),
            style: 0,
            goal: None,
            wrap: true,
            modified: false,
            undo: Vec::new(),
            last_edit: None,
            vbar: ScrollBar::vertical(),
            hbar,
            dragging: false,
            reveal: false,
            lines: Vec::new(),
            laid_out: None,
            longest: 0,
            rows: 1,
            widths,
        }
    }

    /// The document as plain text with `\n` line endings.
    pub fn text(&self) -> String {
        self.text_between(Pos::default(), self.end())
    }

    /// Whether saving as plain text loses anything.
    pub fn has_formatting(&self) -> bool {
        self.paras.iter().any(|p| p.align != Align::Left || p.cells.iter().any(|c| c.style != 0))
    }

    fn text_between(&self, from: Pos, to: Pos) -> String {
        let mut out = String::new();
        for (i, para) in self.paras.iter().enumerate().take(to.para + 1).skip(from.para) {
            if i > from.para {
                out.push('\n');
            }
            let start = if i == from.para { from.col } else { 0 };
            let end = if i == to.para { to.col } else { para.cells.len() };
            out.extend(para.cells[start..end].iter().map(|c| c.c));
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

    fn end(&self) -> Pos {
        let para = self.paras.len() - 1;
        Pos { para, col: self.paras[para].cells.len() }
    }

    // --- Editing ------------------------------------------------------------------------

    fn snapshot(&mut self) {
        self.undo.push((self.paras.clone(), self.caret));
        let size = |paras: &[Para]| paras.iter().map(|p| p.cells.len() + 1).sum::<usize>();
        let keep = (MAX_UNDO_CHARS / size(&self.paras).max(1)).clamp(1, MAX_UNDO);
        let excess = self.undo.len().saturating_sub(keep);
        self.undo.drain(..excess);
    }

    fn changed(&mut self) {
        self.modified = true;
        self.laid_out = None;
        self.goal = None;
        self.reveal = true;
    }

    pub fn undo(&mut self) {
        if let Some((paras, caret)) = self.undo.pop() {
            self.paras = paras;
            self.caret = caret;
            self.anchor = caret;
            self.last_edit = None;
            self.changed();
        }
    }

    /// Replaces the selection.
    fn replace(&mut self, text: &str, kind: Edit) {
        if self.last_edit != Some(kind) || kind == Edit::Other || self.has_selection() {
            self.snapshot();
        }
        self.splice(text);
        self.last_edit = Some(kind);
    }

    fn splice(&mut self, text: &str) {
        let (from, to) = self.selection();
        let tail = self.paras[to.para].cells.split_off(to.col);
        self.paras.drain(from.para + 1..=to.para);
        let first = &mut self.paras[from.para];
        first.cells.truncate(from.col);

        let mut new = paragraphs(text, self.style, first.align).into_iter();
        first.cells.extend(new.next().map(|p| p.cells).unwrap_or_default());
        let at = from.para + 1;
        let added = new.len();
        self.paras.splice(at..at, new);
        let last = &mut self.paras[from.para + added].cells;
        self.caret = Pos { para: from.para + added, col: last.len() };
        self.anchor = self.caret;
        last.extend(tail);
        self.changed();
    }

    pub fn insert(&mut self, text: &str) {
        self.replace(text, Edit::Other);
    }

    pub fn delete_selection(&mut self) {
        if self.has_selection() {
            self.replace("", Edit::Other);
        }
    }

    /// Deletes the selection, or everything between the caret and `to`.
    fn delete_to(&mut self, to: Pos) {
        if self.has_selection() {
            self.delete_selection();
        } else if to != self.caret {
            if self.last_edit != Some(Edit::Deleting) {
                self.snapshot();
            }
            self.anchor = to;
            self.splice("");
            self.last_edit = Some(Edit::Deleting);
        }
    }

    pub fn copy(&self, clipboard: &mut String) {
        if self.has_selection() {
            let (from, to) = self.selection();
            *clipboard = self.text_between(from, to);
        }
    }

    pub fn cut(&mut self, clipboard: &mut String) {
        self.copy(clipboard);
        self.delete_selection();
    }

    pub fn select_all(&mut self) {
        self.anchor = Pos::default();
        self.caret = self.end();
        self.last_edit = None;
    }

    // --- Formatting ---------------------------------------------------------------------

    /// Styles shared by all selected characters, or the one used for typing.
    pub fn style(&self) -> u8 {
        let (from, to) = self.selection();
        let mut cells = self.cells_between(from, to).peekable();
        if cells.peek().is_none() { self.style } else { cells.fold(!0, |all, c| all & c.style) }
    }

    fn cells_between(&self, from: Pos, to: Pos) -> impl Iterator<Item = &Cell> {
        (from.para..=to.para).flat_map(move |i| {
            let cells = &self.paras[i].cells;
            let start = if i == from.para { from.col } else { 0 };
            let end = if i == to.para { to.col } else { cells.len() };
            &cells[start..end]
        })
    }

    /// Turns a style on or off for the selection and for text typed next.
    pub fn toggle_style(&mut self, bit: u8) {
        let on = self.style() & bit == 0;
        let apply = |style: u8| if on { style | bit } else { style & !bit };
        self.style = apply(self.style);
        if !self.has_selection() {
            return;
        }
        self.snapshot();
        let (from, to) = self.selection();
        for (i, para) in self.paras.iter_mut().enumerate().take(to.para + 1).skip(from.para) {
            let cells = &mut para.cells;
            let start = if i == from.para { from.col } else { 0 };
            let end = if i == to.para { to.col } else { cells.len() };
            for cell in &mut cells[start..end] {
                cell.style = apply(cell.style);
            }
        }
        self.last_edit = None;
        self.changed();
    }

    /// Alignment of the paragraph with the caret.
    pub fn align(&self) -> Align {
        self.paras[self.caret.para].align
    }

    /// Aligns the selected paragraphs.
    pub fn set_align(&mut self, align: Align) {
        let (from, to) = self.selection();
        let range = from.para..=to.para;
        if self.paras[range.clone()].iter().all(|p| p.align == align) {
            return;
        }
        self.snapshot();
        self.paras[range].iter_mut().for_each(|p| p.align = align);
        self.last_edit = None;
        self.changed();
    }

    // --- Moving -------------------------------------------------------------------------

    fn go(&mut self, to: Pos, extend: bool) {
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
        // Typing continues in the style of the text before the caret.
        let cells = &self.paras[to.para].cells;
        if let Some(cell) = cells.get(to.col.saturating_sub(1)) {
            self.style = cell.style;
        }
        self.last_edit = None;
        self.goal = None;
        self.reveal = true;
    }

    fn before(&self, p: Pos) -> Pos {
        if p.col > 0 {
            Pos { col: p.col - 1, ..p }
        } else if p.para > 0 {
            Pos { para: p.para - 1, col: self.paras[p.para - 1].cells.len() }
        } else {
            p
        }
    }

    fn after(&self, p: Pos) -> Pos {
        if p.col < self.paras[p.para].cells.len() {
            Pos { col: p.col + 1, ..p }
        } else if p.para + 1 < self.paras.len() {
            Pos { para: p.para + 1, col: 0 }
        } else {
            p
        }
    }

    /// Start of the next word in the direction of `step`, stopping at paragraph ends.
    fn word(&self, mut p: Pos, step: impl Fn(&Self, Pos) -> Pos) -> Pos {
        let space =
            |p: Pos| self.paras[p.para].cells.get(p.col).is_none_or(|c| c.c.is_whitespace());
        loop {
            let next = step(self, p);
            if next == p {
                return p;
            }
            p = next;
            if p.col == 0 || !space(p) && space(Pos { col: p.col - 1, ..p }) {
                return p;
            }
        }
    }

    fn go_vertically(&mut self, by: i32, extend: bool) {
        let at = self.line_of(self.caret);
        let goal = self.goal.unwrap_or_else(|| self.x_of(self.caret));
        let to = (at as i32 + by).clamp(0, self.lines.len() as i32 - 1) as usize;
        self.go(self.pos_in_line(to, goal), extend);
        self.goal = Some(goal);
    }

    /// Selects the next occurrence of `needle` after the selection, ignoring case.
    pub fn find(&mut self, needle: &str) -> bool {
        let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
        let needle: Vec<char> = needle.chars().map(fold).collect();
        if needle.is_empty() {
            return false;
        }
        let from = self.selection().1;
        for para in from.para..self.paras.len() {
            let cells: Vec<char> = self.paras[para].cells.iter().map(|c| fold(c.c)).collect();
            let start = if para == from.para { from.col } else { 0 };
            if let Some(at) = cells[start..].windows(needle.len()).position(|w| w == needle) {
                self.go(Pos { para, col: start + at }, false);
                self.go(Pos { para, col: start + at + needle.len() }, true);
                return true;
            }
        }
        false
    }

    // --- Layout -------------------------------------------------------------------------

    /// Advances `x`, relative to the start of the line, past a character.
    fn advance(&self, x: i32, cell: Cell) -> i32 {
        if cell.c == '\t' {
            return (x / TAB + 1) * TAB;
        }
        let width = match self.widths.get(cell.c as usize) {
            Some(w) => *w,
            None => FONT.width(cell.c.encode_utf8(&mut [0; 4])),
        };
        x + width + i32::from(cell.style & BOLD != 0)
    }

    fn width(&self, cells: &[Cell]) -> i32 {
        cells.iter().fold(0, |x, c| self.advance(x, *c))
    }

    /// Text area, vertical bar and horizontal bar (empty while wrapping).
    fn areas(&self, r: Rect) -> (Rect, Rect, Rect) {
        let bar_h = if self.wrap { 0 } else { SCROLLBAR - 1 };
        let (w, h) = (r.w - SCROLLBAR + 1, r.h - bar_h);
        let text = Rect::new(r.x + MARGIN, r.y + 4, w - 2 * MARGIN, h - 4);
        let v = Rect::new(r.x + w, r.y - 1, SCROLLBAR, h + if self.wrap { 2 } else { 1 });
        let hbar = if self.wrap { 0 } else { SCROLLBAR };
        (text, v, Rect::new(r.x - 1, r.y + h, w + 1, hbar))
    }

    pub fn text_area(&self, r: Rect) -> Rect {
        let (_, v, h) = self.areas(r);
        Rect::new(r.x, r.y, v.x - r.x, h.y - r.y)
    }

    fn sync(&mut self, r: Rect) {
        let area = self.areas(r).0;
        if self.laid_out != Some((area.w, self.wrap)) {
            self.lay_out(area.w);
            self.laid_out = Some((area.w, self.wrap));
        }
        self.rows = (area.h / LINE_H).max(1);
        self.vbar.set_range(self.lines.len() as i32 - self.rows, self.rows - 1);
        let extra = if self.wrap { 0 } else { self.longest + 8 - area.w };
        self.hbar.set_range(extra, area.w / 2);
        if std::mem::take(&mut self.reveal) {
            let line = self.line_of(self.caret) as i32;
            let v = &mut self.vbar;
            v.pos = v.pos.clamp((line - self.rows + 1).max(0), line).min(v.max);
            let x = self.x_of(self.caret);
            if x < self.hbar.pos {
                self.hbar.pos = (x - area.w / 4).max(0);
            } else if x + 4 > self.hbar.pos + area.w {
                self.hbar.pos = (x + 4 - area.w * 3 / 4).min(self.hbar.max);
            }
        }
    }

    fn lay_out(&mut self, width: i32) {
        let mut lines = Vec::new();
        for (i, para) in self.paras.iter().enumerate() {
            let mut start = 0;
            loop {
                let end = if self.wrap {
                    self.break_line(&para.cells, start, width)
                } else {
                    para.cells.len()
                };
                lines.push(Line { para: i, start, end, x: 0 });
                start = end;
                if start >= para.cells.len() {
                    break;
                }
            }
        }
        // Trailing spaces hang over the edge and do not count for the alignment.
        let measure = |l: &Line| {
            let cells = &self.paras[l.para].cells[l.start..l.end];
            let len = cells.iter().rposition(|c| c.c != ' ').map_or(0, |i| i + 1);
            self.width(&cells[..len])
        };
        let widths: Vec<i32> = lines.iter().map(measure).collect();
        self.longest = widths.iter().copied().max().unwrap_or(0);
        let page = if self.wrap { width } else { width.max(self.longest) };
        for (line, w) in lines.iter_mut().zip(widths) {
            line.x = match self.paras[line.para].align {
                Align::Left => 0,
                Align::Center => (page - w).max(0) / 2,
                Align::Right => (page - w).max(0),
            };
        }
        self.lines = lines;
    }

    /// End of the line that starts at `start`: after the last space that fits, or in the middle
    /// of a word that is too long for a line.
    fn break_line(&self, cells: &[Cell], start: usize, width: i32) -> usize {
        let (mut x, mut space) = (0, None);
        for (i, cell) in cells.iter().enumerate().skip(start) {
            x = self.advance(x, *cell);
            if cell.c == ' ' || cell.c == '\t' {
                space = Some(i + 1);
            } else if x > width && i > start {
                return space.unwrap_or(i);
            }
        }
        cells.len()
    }

    /// Index of the screen line that shows the caret at `p`.
    fn line_of(&self, p: Pos) -> usize {
        self.lines.partition_point(|l| (l.para, l.start) <= (p.para, p.col)).saturating_sub(1)
    }

    fn x_of(&self, p: Pos) -> i32 {
        let Some(line) = self.lines.get(self.line_of(p)) else {
            return 0;
        };
        line.x + self.width(&self.paras[p.para].cells[line.start..p.col.max(line.start)])
    }

    /// The last caret position in a line. The end of a wrapped line belongs to the next one.
    fn line_end(&self, index: usize) -> usize {
        let line = self.lines[index];
        let wrapped = self.lines.get(index + 1).is_some_and(|l| l.para == line.para);
        if wrapped { (line.end - 1).max(line.start) } else { line.end }
    }

    fn pos_in_line(&self, index: usize, target: i32) -> Pos {
        let line = self.lines[index];
        let (mut x, last) = (0, self.line_end(index));
        let mut col = line.start;
        while col < last {
            let next = self.advance(x, self.paras[line.para].cells[col]);
            if target - line.x < (x + next) / 2 {
                break;
            }
            x = next;
            col += 1;
        }
        Pos { para: line.para, col }
    }

    fn pos_at(&self, area: Rect, x: i32, y: i32) -> Pos {
        let row = (y - area.y).div_euclid(LINE_H) + self.vbar.pos;
        let row = row.clamp(0, self.lines.len() as i32 - 1) as usize;
        self.pos_in_line(row, x - area.x + self.hbar.pos)
    }

    // --- Events and drawing -------------------------------------------------------------

    pub fn event(&mut self, ev: &UiEvent, r: Rect, clipboard: &mut String) {
        self.sync(r);
        let (area, vr, hr) = self.areas(r);
        if self.vbar.event(ev, vr) || !self.wrap && self.hbar.event(ev, hr) {
            return;
        }
        match *ev {
            UiEvent::Char(c) => self.replace(c.encode_utf8(&mut [0; 4]), Edit::Typing),
            UiEvent::Key { key, mods } if !mods.alt => self.key(key, mods, clipboard),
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
    }

    fn select_word(&mut self, p: Pos) {
        let cells = &self.paras[p.para].cells;
        let word = |c: &Cell| c.c.is_alphanumeric() || c.c == '_';
        let start = cells[..p.col].iter().rposition(|c| !word(c)).map_or(0, |i| i + 1);
        let end = cells[p.col..].iter().position(|c| !word(c)).map_or(cells.len(), |i| p.col + i);
        self.anchor = Pos { col: start, ..p };
        self.caret = Pos { col: end, ..p };
    }

    fn key(&mut self, key: Key, mods: Mods, clipboard: &mut String) {
        let (c, shift, page) = (self.caret, mods.shift, (self.rows - 1).max(1));
        let line = self.line_of(c);
        match (key, mods.ctrl) {
            (Key::Left, false) => self.go(self.before(c), shift),
            (Key::Right, false) => self.go(self.after(c), shift),
            (Key::Left, true) => self.go(self.word(c, Self::before), shift),
            (Key::Right, true) => self.go(self.word(c, Self::after), shift),
            (Key::Up, false) => self.go_vertically(-1, shift),
            (Key::Down, false) => self.go_vertically(1, shift),
            (Key::PageUp, false) => self.go_vertically(-page, shift),
            (Key::PageDown, false) => self.go_vertically(page, shift),
            (Key::Home, false) => self.go(Pos { col: self.lines[line].start, ..c }, shift),
            (Key::End, false) => self.go(Pos { col: self.line_end(line), ..c }, shift),
            (Key::Home, true) => self.go(Pos::default(), shift),
            (Key::End, true) => self.go(self.end(), shift),
            (Key::Enter, _) => self.insert("\n"),
            (Key::Tab, false) => self.replace("\t", Edit::Typing),
            (Key::Backspace, false) => self.delete_to(self.before(c)),
            (Key::Delete, false) if shift => self.cut(clipboard),
            (Key::Delete, false) => self.delete_to(self.after(c)),
            (Key::Insert, true) => self.copy(clipboard),
            (Key::Insert, false) if shift => self.insert(clipboard),
            _ => {}
        }
    }

    pub fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, caret: bool) {
        self.sync(r);
        let (area, vr, hr) = self.areas(r);
        fb.fill(r, WHITE);
        let (from, to) = self.selection();
        let clip = self.text_area(r);
        let caret_line = self.line_of(self.caret);
        fb.clipped(clip, |fb| {
            let first = self.vbar.pos as usize;
            for (row, (i, line)) in (0..=self.rows).zip(self.lines.iter().enumerate().skip(first)) {
                let y = area.y + row * LINE_H;
                let origin = area.x - self.hbar.pos + line.x;
                let mut x = 0;
                for col in line.start..line.end {
                    let cell = self.paras[line.para].cells[col];
                    let next = self.advance(x, cell);
                    if origin + next >= clip.x {
                        let p = Pos { para: line.para, col };
                        let selected = from <= p && p < to;
                        if selected {
                            fb.fill(Rect::new(origin + x, y, next - x, LINE_H), NAVY);
                        }
                        let color = if selected { WHITE } else { BLACK };
                        draw_cell(fb, origin + x, y, next - x, cell, color);
                    }
                    x = next;
                    if origin + x > clip.right() {
                        break;
                    }
                }
                if caret && i == caret_line {
                    let x = area.x - self.hbar.pos + self.x_of(self.caret);
                    fb.vline(x, y, LINE_H - 1, BLACK);
                }
            }
        });
        self.vbar.draw(fb, vr);
        if !self.wrap {
            self.hbar.draw(fb, hr);
            fb.fill(Rect::new(vr.x, hr.y, SCROLLBAR, SCROLLBAR), FACE);
        }
    }
}

fn draw_cell(fb: &mut FrameBuffer, x: i32, y: i32, w: i32, cell: Cell, color: u32) {
    if cell.style & UNDERLINE != 0 && cell.c != '\t' {
        fb.hline(x, y + 14, w, color);
    }
    if cell.c.is_whitespace() {
        return;
    }
    let mut buffer = [0; 4];
    let text = &*cell.c.encode_utf8(&mut buffer);
    let bold = cell.style & BOLD != 0;
    let glyph = |fb: &mut FrameBuffer, x: i32| {
        fb.text(FONT, x, y, text, color);
        if bold {
            fb.text(FONT, x + 1, y, text, color);
        }
    };
    if cell.style & ITALIC == 0 {
        return glyph(fb, x);
    }
    // Slant by shifting bands of rows; the baseline is at row 13.
    for band in 0..4 {
        let rows = Rect::new(x - 4, y + band * 4, w + 10, 4);
        fb.clipped(rows, |fb| glyph(fb, x + 2 - band));
    }
}

/// Splits text into paragraphs, accepting any line ending style. Never empty.
fn paragraphs(text: &str, style: u8, align: Align) -> Vec<Para> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let cells = |line: &str| line.chars().map(|c| Cell { c, style }).collect();
    text.split('\n').map(|line| Para { cells: cells(line), align }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Rect = Rect::new(0, 0, 200, 100);

    struct Rig(TextView, String);

    impl Rig {
        fn new(text: &str) -> Self {
            let mut view = TextView::new(text);
            view.sync(R);
            Rig(view, String::new())
        }

        fn key(&mut self, key: Key, ctrl: bool, shift: bool) {
            let mods = Mods { ctrl, shift, alt: false };
            self.0.event(&UiEvent::Key { key, mods }, R, &mut self.1);
            self.0.sync(R);
        }

        fn typed(&mut self, s: &str) {
            s.chars().for_each(|c| self.0.event(&UiEvent::Char(c), R, &mut self.1));
            self.0.sync(R);
        }
    }

    #[test]
    fn wrapping_covers_the_text_within_the_width() {
        let text = "The quick brown fox jumps over the lazy dog, again and again.\n\n\
                    Incomprehensibilitiesandotherextraordinarilylongwordswithoutspaces end";
        let mut t = Rig::new(text);
        let width = t.0.areas(R).0.w;
        assert!(t.0.lines.len() > 6);
        for pair in t.0.lines.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert!(if a.para == b.para { a.end == b.start } else { b.start == 0 });
        }
        for l in &t.0.lines {
            let line: String =
                t.0.paras[l.para].cells[l.start..l.end].iter().map(|c| c.c).collect();
            assert!(FONT.width(line.trim_end()) <= width, "{line}");
        }
        assert_eq!(t.0.text(), text);
        t.0.wrap = false;
        t.0.sync(R);
        assert_eq!(t.0.lines.len(), 3);
        assert!(t.0.hbar.max > 0);
    }

    #[test]
    fn caret_moves_through_wrapped_lines() {
        let mut t = Rig::new("The quick brown fox jumps over the lazy dog, again and again.");
        t.key(Key::Down, false, false);
        assert_eq!(t.0.line_of(t.0.caret), 1);
        t.key(Key::End, false, false);
        assert_eq!(t.0.line_of(t.0.caret), 1);
        t.key(Key::Home, false, false);
        assert_eq!(t.0.caret.col, t.0.lines[1].start);
        t.key(Key::Up, false, false);
        assert_eq!(t.0.caret, Pos::default());
        t.key(Key::Right, true, false);
        assert_eq!(t.0.caret.col, 4);
        t.key(Key::End, true, true);
        t.key(Key::Insert, true, false);
        assert!(t.1.starts_with("quick") && t.1.ends_with("again."));
        // Every position maps to a point that maps back to it.
        let area = t.0.areas(R).0;
        for col in 0..t.0.end().col {
            let p = Pos { para: 0, col };
            let y = area.y + (t.0.line_of(p) as i32 - t.0.vbar.pos) * LINE_H;
            assert_eq!(t.0.pos_at(area, area.x + t.0.x_of(p), y), p);
        }
    }

    #[test]
    fn editing_and_undo() {
        let mut t = Rig::new("one\r\ntwo");
        t.key(Key::End, false, false);
        t.typed("!?");
        t.key(Key::Enter, false, false);
        t.typed("mid");
        t.key(Key::Delete, false, false);
        assert_eq!(t.0.text(), "one!?\nmidtwo");
        for want in ["one!?\nmid\ntwo", "one!?\n\ntwo", "one!?\ntwo", "one\ntwo"] {
            t.0.undo();
            assert_eq!(t.0.text(), want);
        }
        assert!(!t.0.can_undo());
        t.0.select_all();
        t.0.cut(&mut t.1);
        assert_eq!((t.0.text().as_str(), t.1.as_str()), ("", "one\ntwo"));
        t.0.insert("a\nb");
        t.key(Key::Backspace, false, false);
        t.key(Key::Backspace, false, false);
        assert_eq!(t.0.text(), "a");
    }

    #[test]
    fn styles_apply_to_selection_and_typing() {
        let mut t = Rig::new("plain");
        t.key(Key::End, false, false);
        t.0.toggle_style(BOLD);
        assert!(!t.0.has_formatting());
        t.typed("bold");
        assert!(t.0.has_formatting());
        assert_eq!(t.0.paras[0].cells[4].style, 0);
        assert_eq!(t.0.paras[0].cells[5].style, BOLD);
        // A mixed selection becomes all bold first, then all plain.
        t.0.select_all();
        assert_eq!(t.0.style(), 0);
        t.0.toggle_style(BOLD);
        assert_eq!(t.0.style(), BOLD);
        t.0.toggle_style(BOLD);
        assert!(!t.0.has_formatting());
        t.0.undo();
        assert!(t.0.has_formatting());
        assert_eq!(t.0.text(), "plainbold");
    }

    #[test]
    fn alignment_moves_lines() {
        let mut t = Rig::new("ab");
        t.0.set_align(Align::Right);
        t.0.sync(R);
        let area = t.0.areas(R).0;
        assert_eq!(t.0.x_of(Pos { para: 0, col: 2 }), area.w);
        t.key(Key::End, false, false);
        t.key(Key::Enter, false, false);
        assert_eq!(t.0.align(), Align::Right);
        t.0.set_align(Align::Center);
        t.0.sync(R);
        assert_eq!((t.0.x_of(t.0.caret), t.0.paras[0].align), (area.w / 2, Align::Right));
    }

    #[test]
    fn find_ignores_case() {
        let mut t = Rig::new("One two\nTWO");
        assert!(t.0.find("two") && t.0.find("two"));
        assert_eq!(t.0.selection().0, Pos { para: 1, col: 0 });
        assert!(!t.0.find("two") && !t.0.find(""));
    }
}
