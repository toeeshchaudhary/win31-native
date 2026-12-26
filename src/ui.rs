//! Events and reusable controls: buttons, scroll bars, text fields and list views.
//!
//! Every coordinate is absolute (logical 640x480 screen pixels), for events and rectangles alike.

use minifb::Key;

use crate::ctx::DialogResult;
use crate::gfx::{Font, FrameBuffer, Rect, color::*};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Mods {
    pub const NONE: Mods = Mods { shift: false, ctrl: false, alt: false };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UiEvent {
    MouseDown {
        x: i32,
        y: i32,
        button: MouseButton,
        double: bool,
        mods: Mods,
    },
    MouseUp {
        x: i32,
        y: i32,
        button: MouseButton,
    },
    /// Also sent outside the window while a button pressed inside it is held (`left`).
    MouseMove {
        x: i32,
        y: i32,
        left: bool,
    },
    /// Positive scrolls down.
    Wheel {
        x: i32,
        y: i32,
        notches: i32,
    },
    /// Key press or repeat. Printable characters arrive as `Char` as well.
    Key {
        key: Key,
        mods: Mods,
    },
    Char(char),
    /// A menu item was chosen, by mouse, keyboard or shortcut.
    Menu(u32),
    /// Answer to a dialog opened through `Ctx`.
    Dialog {
        tag: u32,
        result: DialogResult,
    },
    Focus(bool),
    /// Once per frame.
    Tick,
}

/// The letter or digit on a key, for mnemonics.
pub fn key_char(key: Key) -> Option<char> {
    let name = format!("{key:?}");
    let name = name.strip_prefix("Key").unwrap_or(&name);
    name.parse::<char>().ok().map(|c| c.to_ascii_lowercase())
}

// --- Buttons ----------------------------------------------------------------------------

pub fn draw_button(
    fb: &mut FrameBuffer,
    r: Rect,
    label: &str,
    pressed: bool,
    focused: bool,
    enabled: bool,
) {
    // Outline with the corner pixels left out.
    fb.hline(r.x + 1, r.y, r.w - 2, BLACK);
    fb.hline(r.x + 1, r.bottom() - 1, r.w - 2, BLACK);
    fb.vline(r.x, r.y + 1, r.h - 2, BLACK);
    fb.vline(r.right() - 1, r.y + 1, r.h - 2, BLACK);
    let mut face = r.inset(1);
    if focused {
        fb.frame(face, BLACK);
        face = face.inset(1);
    }
    fb.fill(face, FACE);
    let shift = i32::from(pressed);
    if pressed {
        fb.hline(face.x, face.y, face.w, SHADOW);
        fb.vline(face.x, face.y, face.h, SHADOW);
    } else {
        fb.bevel(face, true, 2);
    }
    let text = label.replace('&', "");
    let at = r.centered(Font::System.width(&text), Font::System.height()).offset(shift, shift);
    fb.label(Font::System, at.x, at.y, label, if enabled { BLACK } else { SHADOW });
    if focused {
        fb.dotted_frame(Rect::new(at.x - 2, at.y, at.w + 3, at.h), BLACK);
    }
}

/// Click tracking for a set of buttons, each identified by a caller-chosen id.
#[derive(Default)]
pub struct ButtonGroup {
    pressed: Option<(u32, bool)>,
}

impl ButtonGroup {
    /// Whether to draw button `id` pushed in.
    pub fn is_down(&self, id: u32) -> bool {
        self.pressed == Some((id, true))
    }

    /// Returns the id of a button whose click completed.
    pub fn event(&mut self, ev: &UiEvent, buttons: &[(u32, Rect)]) -> Option<u32> {
        let over = |id: u32, x, y| buttons.iter().any(|(i, r)| *i == id && r.contains(x, y));
        match *ev {
            UiEvent::MouseDown { x, y, button: MouseButton::Left, .. } => {
                let hit = buttons.iter().find(|(_, r)| r.contains(x, y));
                self.pressed = hit.map(|(id, _)| (*id, true));
                None
            }
            UiEvent::MouseMove { x, y, .. } => {
                if let Some((id, down)) = &mut self.pressed {
                    *down = over(*id, x, y);
                }
                None
            }
            UiEvent::MouseUp { x, y, button: MouseButton::Left } => {
                self.pressed.take().map(|(id, _)| id).filter(|id| over(*id, x, y))
            }
            _ => None,
        }
    }
}

// --- Scroll bar -------------------------------------------------------------------------

/// Thickness of a scroll bar, and length of its arrow buttons and thumb.
pub const SCROLLBAR: i32 = 17;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarPart {
    Less,
    More,
    PageLess,
    PageMore,
    /// Being dragged, with the grab offset from the thumb's start.
    Thumb(i32),
}

/// Scrolls `pos` over `0..=max`. `page` is the amount moved by a click on the track.
pub struct ScrollBar {
    vertical: bool,
    pub pos: i32,
    pub max: i32,
    pub page: i32,
    pub line: i32,
    held: Option<BarPart>,
    mouse: (i32, i32),
    ticks: u32,
}

impl ScrollBar {
    pub fn vertical() -> Self {
        Self {
            vertical: true,
            pos: 0,
            max: 0,
            page: 1,
            line: 1,
            held: None,
            mouse: (0, 0),
            ticks: 0,
        }
    }

    pub fn horizontal() -> Self {
        Self { vertical: false, ..Self::vertical() }
    }

    pub fn set_range(&mut self, max: i32, page: i32) {
        self.max = max.max(0);
        self.page = page.max(1);
        self.pos = self.pos.clamp(0, self.max);
    }

    pub fn scroll(&mut self, by: i32) {
        self.pos = self.pos.saturating_add(by).clamp(0, self.max);
    }

    /// Rectangle at `from`..`from + len` along the bar.
    fn part(&self, r: Rect, from: i32, len: i32) -> Rect {
        if self.vertical {
            Rect::new(r.x, r.y + from, r.w, len)
        } else {
            Rect::new(r.x + from, r.y, len, r.h)
        }
    }

    fn length(&self, r: Rect) -> i32 {
        if self.vertical { r.h } else { r.w }
    }

    /// Pixels the thumb can travel.
    fn travel(&self, r: Rect) -> i32 {
        (self.length(r) - 3 * SCROLLBAR).max(0)
    }

    fn thumb(&self, r: Rect) -> i32 {
        let travel = i64::from(self.travel(r));
        let at = travel * i64::from(self.pos) / i64::from(self.max.max(1));
        SCROLLBAR + at as i32
    }

    pub fn draw(&self, fb: &mut FrameBuffer, r: Rect) {
        fb.dither(r, WHITE, FACE);
        fb.frame(r, BLACK);
        let end = self.length(r) - SCROLLBAR;
        for (from, less, part) in [(0, true, BarPart::Less), (end, false, BarPart::More)] {
            let b = self.part(r, from, SCROLLBAR);
            let down = self.held == Some(part);
            fb.frame(b, BLACK);
            fb.panel(b.inset(1), !down);
            let c = if self.max > 0 { BLACK } else { SHADOW };
            draw_arrow(fb, b.offset(i32::from(down), i32::from(down)), self.vertical, less, c);
        }
        if self.max > 0 && self.travel(r) > 0 {
            let b = self.part(r, self.thumb(r), SCROLLBAR);
            fb.frame(b, BLACK);
            fb.panel(b.inset(1), true);
        }
    }

    /// Handles clicks, drags and auto-repeat. Returns true if the event was for the bar.
    pub fn event(&mut self, ev: &UiEvent, r: Rect) -> bool {
        match *ev {
            UiEvent::MouseDown { x, y, button: MouseButton::Left, .. } if r.contains(x, y) => {
                self.mouse = (x, y);
                let at = if self.vertical { y - r.y } else { x - r.x };
                let thumb = self.thumb(r);
                self.held = Some(if at < SCROLLBAR {
                    BarPart::Less
                } else if at >= self.length(r) - SCROLLBAR {
                    BarPart::More
                } else if at < thumb {
                    BarPart::PageLess
                } else if at >= thumb + SCROLLBAR {
                    BarPart::PageMore
                } else {
                    BarPart::Thumb(at - thumb)
                });
                self.ticks = 0;
                self.step();
                true
            }
            UiEvent::MouseMove { x, y, .. } if self.held.is_some() => {
                self.mouse = (x, y);
                if let Some(BarPart::Thumb(grab)) = self.held {
                    let at = if self.vertical { y - r.y } else { x - r.x } - grab - SCROLLBAR;
                    let travel = self.travel(r).max(1);
                    let at = i64::from(at.clamp(0, travel));
                    let (max, travel) = (i64::from(self.max), i64::from(travel));
                    self.pos = ((at * max + travel / 2) / travel) as i32;
                }
                true
            }
            UiEvent::MouseUp { .. } if self.held.is_some() => {
                self.held = None;
                true
            }
            UiEvent::Tick if self.held.is_some() => {
                self.ticks += 1;
                // Stop paging once the thumb has reached the mouse.
                let at = if self.vertical { self.mouse.1 - r.y } else { self.mouse.0 - r.x };
                let thumb = self.thumb(r);
                let arrived = match self.held {
                    Some(BarPart::PageLess) => at >= thumb,
                    Some(BarPart::PageMore) => at < thumb + SCROLLBAR,
                    _ => false,
                };
                if self.ticks > 20 && self.ticks.is_multiple_of(4) && !arrived {
                    self.step();
                }
                true
            }
            _ => false,
        }
    }

    fn step(&mut self) {
        match self.held {
            Some(BarPart::Less) => self.scroll(-self.line),
            Some(BarPart::More) => self.scroll(self.line),
            Some(BarPart::PageLess) => self.scroll(-self.page),
            Some(BarPart::PageMore) => self.scroll(self.page),
            _ => {}
        }
    }
}

fn draw_arrow(fb: &mut FrameBuffer, b: Rect, vertical: bool, less: bool, color: u32) {
    let (cx, cy) = (b.x + b.w / 2, b.y + b.h / 2);
    for i in 0..8 {
        // A triangle head (4 rows) on a 3 pixel wide stem.
        let half = if i < 4 { i } else { 1 };
        let along = if less { i - 4 } else { 4 - i };
        if vertical {
            fb.hline(cx - half, cy + along, half * 2 + 1, color);
        } else {
            fb.vline(cx + along, cy - half, half * 2 + 1, color);
        }
    }
}

// --- Text field -------------------------------------------------------------------------

/// Single-line edit control with selection and clipboard support.
pub struct TextField {
    chars: Vec<char>,
    caret: usize,
    anchor: usize,
    scroll: i32,
    dragging: bool,
}

const FIELD_FONT: Font = Font::System;
pub const FIELD_H: i32 = 22;

impl TextField {
    /// All of `text` starts out selected, so typing replaces it.
    pub fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        Self { caret: chars.len(), anchor: 0, chars, scroll: 0, dragging: false }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    fn selection(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    fn x_of(&self, index: usize) -> i32 {
        FIELD_FONT.width(&self.chars[..index].iter().collect::<String>())
    }

    fn index_at(&self, x: i32) -> usize {
        let mut best = 0;
        while best < self.chars.len() && (self.x_of(best) + self.x_of(best + 1)) / 2 < x {
            best += 1;
        }
        best
    }

    fn replace(&mut self, text: &str) {
        let range = self.selection();
        self.caret = range.start;
        let new: Vec<char> = text.chars().filter(|c| !c.is_control()).collect();
        self.caret += new.len();
        self.anchor = self.caret;
        self.chars.splice(range, new);
    }

    fn go(&mut self, to: usize, extend: bool) {
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
    }

    pub fn event(&mut self, ev: &UiEvent, r: Rect, clipboard: &mut String) {
        let text_x = r.x + 4 - self.scroll;
        match *ev {
            UiEvent::Char(c) => self.replace(&c.to_string()),
            UiEvent::MouseDown { x, y, button: MouseButton::Left, double, mods }
                if r.contains(x, y) =>
            {
                if double {
                    (self.anchor, self.caret) = (0, self.chars.len());
                } else {
                    self.go(self.index_at(x - text_x), mods.shift);
                    self.dragging = true;
                }
            }
            UiEvent::MouseMove { x, .. } if self.dragging => {
                self.go(self.index_at(x - text_x), true);
            }
            UiEvent::MouseUp { .. } => self.dragging = false,
            UiEvent::Key { key, mods } if mods.ctrl => match key {
                Key::A => (self.anchor, self.caret) = (0, self.chars.len()),
                Key::C | Key::X | Key::Insert if !self.selection().is_empty() => {
                    *clipboard = self.chars[self.selection()].iter().collect();
                    if key == Key::X {
                        self.replace("");
                    }
                }
                Key::V => self.replace(clipboard),
                _ => {}
            },
            UiEvent::Key { key, mods } => match key {
                Key::Insert if mods.shift => self.replace(clipboard),
                Key::Left => self.go(self.caret.saturating_sub(1), mods.shift),
                Key::Right => self.go((self.caret + 1).min(self.chars.len()), mods.shift),
                Key::Home => self.go(0, mods.shift),
                Key::End => self.go(self.chars.len(), mods.shift),
                Key::Backspace | Key::Delete => {
                    if self.selection().is_empty() {
                        self.anchor = if key == Key::Delete {
                            (self.caret + 1).min(self.chars.len())
                        } else {
                            self.caret.saturating_sub(1)
                        };
                    }
                    self.replace("");
                }
                _ => {}
            },
            _ => {}
        }
        // Keep the caret in view.
        let (caret, width) = (self.x_of(self.caret), (r.w - 9).max(0));
        self.scroll = self.scroll.clamp((caret - width).max(0), caret.max(0));
    }

    pub fn draw(&self, fb: &mut FrameBuffer, r: Rect, caret: bool) {
        fb.fill(r, WHITE);
        fb.frame(r, BLACK);
        fb.clipped(r.inset(2), |fb| {
            let (x, y) = (r.x + 4 - self.scroll, r.y + (r.h - FIELD_FONT.height()) / 2);
            let sel = self.selection();
            fb.text(FIELD_FONT, x, y, &self.text(), BLACK);
            if !sel.is_empty() {
                let (from, to) = (self.x_of(sel.start), self.x_of(sel.end));
                fb.fill(Rect::new(x + from, y, to - from, FIELD_FONT.height()), NAVY);
                let text: String = self.chars[sel].iter().collect();
                fb.text(FIELD_FONT, x + from, y, &text, WHITE);
            }
            if caret {
                fb.vline(x + self.x_of(self.caret), y, FIELD_FONT.height(), BLACK);
            }
        });
    }
}

// --- List view --------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListAction {
    None,
    Selected,
    /// Double-clicked or Enter pressed.
    Activated(usize),
}

/// Selection and scrolling for a list of equally tall rows; the caller draws the rows.
pub struct ListView {
    pub selected: Option<usize>,
    pub row_h: i32,
    count: usize,
    bar: ScrollBar,
}

impl ListView {
    pub fn new(row_h: i32) -> Self {
        Self { selected: None, row_h, count: 0, bar: ScrollBar::vertical() }
    }

    pub fn set_count(&mut self, count: usize) {
        self.count = count;
        if self.selected.is_some_and(|s| s >= count) {
            self.selected = count.checked_sub(1);
        }
    }

    pub fn scroll_to_top(&mut self) {
        self.bar.pos = 0;
    }

    fn page(&self, r: Rect) -> i32 {
        ((r.h - 2) / self.row_h).max(1)
    }

    fn sync(&mut self, r: Rect) {
        let page = self.page(r);
        self.bar.set_range(self.count as i32 - page, page);
    }

    fn bar_rect(r: Rect) -> Rect {
        Rect::new(r.right() - SCROLLBAR, r.y, SCROLLBAR, r.h)
    }

    /// Draws background, border and scroll bar, and each visible row through `row`.
    pub fn draw(
        &mut self,
        fb: &mut FrameBuffer,
        r: Rect,
        mut row: impl FnMut(&mut FrameBuffer, usize, Rect, bool),
    ) {
        self.sync(r);
        fb.fill(r, WHITE);
        fb.clipped(r.inset(1), |fb| {
            let first = self.bar.pos as usize;
            for i in first..self.count.min(first + self.page(r) as usize + 1) {
                let y = r.y + 1 + (i - first) as i32 * self.row_h;
                let rect = Rect::new(r.x + 1, y, r.w - SCROLLBAR - 1, self.row_h);
                let selected = self.selected == Some(i);
                if selected {
                    fb.fill(rect, NAVY);
                }
                row(fb, i, rect, selected);
            }
        });
        fb.frame(r, BLACK);
        self.bar.draw(fb, Self::bar_rect(r));
    }

    pub fn select(&mut self, index: usize, r: Rect) {
        if self.count == 0 {
            return;
        }
        let index = index.min(self.count - 1);
        self.selected = Some(index);
        self.sync(r);
        let i = index as i32;
        self.bar.pos = self.bar.pos.clamp((i - self.page(r) + 1).max(0), i);
    }

    pub fn event(&mut self, ev: &UiEvent, r: Rect) -> ListAction {
        self.sync(r);
        if self.bar.event(ev, Self::bar_rect(r)) {
            return ListAction::None;
        }
        match *ev {
            UiEvent::MouseDown { x, y, button: MouseButton::Left, double, .. }
                if r.inset(1).contains(x, y) =>
            {
                let i = ((y - r.y - 1) / self.row_h + self.bar.pos) as usize;
                if i >= self.count {
                    return ListAction::None;
                }
                let again = self.selected == Some(i);
                self.selected = Some(i);
                if double && again { ListAction::Activated(i) } else { ListAction::Selected }
            }
            UiEvent::Wheel { x, y, notches } if r.contains(x, y) => {
                self.bar.scroll(notches * 3);
                ListAction::None
            }
            UiEvent::Key { key, mods } if !mods.ctrl && !mods.alt && self.count > 0 => {
                let at = self.selected.map_or(-1, |s| s as i32);
                let page = self.page(r);
                let to = match key {
                    Key::Up => at.max(1) - 1,
                    Key::Down => at + 1,
                    Key::PageUp => at - page,
                    Key::PageDown => at + page,
                    Key::Home => 0,
                    Key::End => self.count as i32,
                    Key::Enter if at >= 0 => return ListAction::Activated(at as usize),
                    _ => return ListAction::None,
                };
                self.select(to.max(0) as usize, r);
                ListAction::Selected
            }
            _ => ListAction::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key) -> UiEvent {
        UiEvent::Key { key, mods: Mods::NONE }
    }

    fn down(x: i32, y: i32, double: bool) -> UiEvent {
        UiEvent::MouseDown { x, y, button: MouseButton::Left, double, mods: Mods::NONE }
    }

    #[test]
    fn text_field_editing() {
        let r = Rect::new(0, 0, 80, FIELD_H);
        let mut clip = String::new();
        let mut f = TextField::new("old");
        f.event(&UiEvent::Char('n'), r, &mut clip);
        f.event(&UiEvent::Char('w'), r, &mut clip);
        f.event(&key(Key::Left), r, &mut clip);
        f.event(&UiEvent::Char('e'), r, &mut clip);
        assert_eq!(f.text(), "new");
        let ctrl = Mods { ctrl: true, ..Mods::NONE };
        for k in [Key::A, Key::X, Key::V, Key::V] {
            f.event(&UiEvent::Key { key: k, mods: ctrl }, r, &mut clip);
        }
        assert_eq!((f.text().as_str(), clip.as_str()), ("newnew", "new"));
        f.event(&key(Key::Backspace), r, &mut clip);
        f.event(&key(Key::Home), r, &mut clip);
        f.event(&key(Key::Delete), r, &mut clip);
        assert_eq!(f.text(), "ewne");
    }

    #[test]
    fn scrollbar_reaches_both_ends() {
        let r = Rect::new(0, 0, SCROLLBAR, 200);
        let mut b = ScrollBar::vertical();
        b.set_range(1000, 10);
        assert!(b.event(&down(5, SCROLLBAR + 2, false), r));
        b.event(&UiEvent::MouseMove { x: 5, y: 900, left: true }, r);
        assert_eq!(b.pos, 1000);
        b.event(&UiEvent::MouseMove { x: 5, y: -90, left: true }, r);
        assert_eq!(b.pos, 0);
        b.event(&UiEvent::MouseUp { x: 5, y: 0, button: MouseButton::Left }, r);
        b.event(&down(5, 199, false), r);
        assert_eq!(b.pos, 1);
        // Too small to hold a thumb.
        b.draw(&mut FrameBuffer::new(20, 20), Rect::new(0, 0, SCROLLBAR, 10));
    }

    #[test]
    fn list_selection() {
        let r = Rect::new(0, 0, 100, 42);
        let mut l = ListView::new(10);
        l.event(&key(Key::Down), r);
        assert_eq!(l.selected, None);
        l.set_count(9);
        assert_eq!(l.event(&key(Key::End), r), ListAction::Selected);
        assert_eq!((l.selected, l.bar.pos), (Some(8), 5));
        assert_eq!(l.event(&down(5, 1, false), r), ListAction::Selected);
        assert_eq!(l.event(&down(5, 1, true), r), ListAction::Activated(5));
        l.set_count(2);
        assert_eq!(l.selected, Some(1));
        l.set_count(0);
        assert_eq!(l.selected, None);
    }

    #[test]
    fn buttons_need_release_inside() {
        let b = [(7, Rect::new(0, 0, 10, 10))];
        let up = |x| UiEvent::MouseUp { x, y: 5, button: MouseButton::Left };
        let mut g = ButtonGroup::default();
        g.event(&down(5, 5, false), &b);
        assert!(g.is_down(7));
        assert_eq!(g.event(&up(50), &b), None);
        g.event(&down(5, 5, false), &b);
        assert_eq!(g.event(&up(5), &b), Some(7));
        assert_eq!(g.event(&up(5), &b), None);
        assert_eq!(
            (key_char(Key::Key4), key_char(Key::Q), key_char(Key::F4)),
            (Some('4'), Some('q'), None)
        );
    }
}
