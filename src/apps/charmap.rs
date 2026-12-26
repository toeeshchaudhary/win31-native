//! Character Map: picks characters that are not on the keyboard.

use minifb::Key;

use crate::apps::App;
use crate::ctx::Ctx;
use crate::font;
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::{ButtonGroup, FIELD_H, MouseButton, TextField, UiEvent, draw_button};

const COLUMNS: i32 = 32;
const ROWS: i32 = 7;
const CELL_W: i32 = 16;
const CELL_H: i32 = 17;
const STATUS_H: i32 = 24;

const FONT: u32 = 1;
const SELECT: u32 = 2;
const COPY: u32 = 3;
const CLOSE: u32 = 4;
const ABOUT: u32 = 10;
const SYSTEM: u32 = 20;
const SANS: u32 = 21;

struct CharMap {
    font: Font,
    /// Index of the highlighted cell; the first is the space.
    at: i32,
    /// The mouse is held on the table, which magnifies the character.
    zoom: bool,
    field: TextField,
    typing: bool,
    buttons: ButtonGroup,
}

pub fn launch(_arg: &str, _ctx: &mut Ctx) -> Box<dyn App> {
    Box::new(CharMap {
        font: Font::System,
        at: 0,
        zoom: false,
        field: TextField::new(""),
        typing: false,
        buttons: ButtonGroup::default(),
    })
}

fn character(index: i32) -> char {
    font::from_ansi((32 + index) as u8)
}

fn table(r: Rect) -> Rect {
    Rect::new(r.x + 14, r.y + 42, COLUMNS * CELL_W + 1, ROWS * CELL_H + 1)
}

fn cell(r: Rect, index: i32) -> Rect {
    let t = table(r);
    let (x, y) = (t.x + index % COLUMNS * CELL_W, t.y + index / COLUMNS * CELL_H);
    Rect::new(x, y, CELL_W + 1, CELL_H + 1)
}

fn field_rect(r: Rect) -> Rect {
    Rect::new(r.x + 400, r.y + 9, 126, FIELD_H)
}

fn button_rects(r: Rect) -> [(u32, Rect); 4] {
    let at = |i| Rect::new(r.x + 538, r.y + 8 + i * 28, 68, 24);
    [(CLOSE, at(0)), (SELECT, at(1)), (COPY, at(2)), (FONT, Rect::new(r.x + 50, r.y + 8, 180, 24))]
}

/// How the character is typed, as the original's status bar tells.
fn keystroke(index: i32) -> String {
    match character(index) {
        ' ' => "Keystroke: Spacebar".into(),
        c if c.is_ascii_graphic() => format!("Keystroke: {c}"),
        _ => format!("Keystroke: Alt+0{}", 32 + index),
    }
}

impl CharMap {
    fn command(&mut self, id: u32, ctx: &mut Ctx) {
        match id {
            SYSTEM => self.font = Font::System,
            SANS => self.font = Font::Sans,
            FONT => {
                self.font = if self.font == Font::System { Font::Sans } else { Font::System };
            }
            SELECT => {
                let field = field_rect(Rect::default());
                self.field.event(&UiEvent::Char(character(self.at)), field, &mut ctx.clipboard);
            }
            COPY => {
                let text = self.field.text();
                if !text.is_empty() {
                    ctx.clipboard = text;
                }
            }
            CLOSE => ctx.request_close(),
            ABOUT => ctx.launch("about", ""),
            _ => {}
        }
    }

    fn hit(r: Rect, x: i32, y: i32) -> Option<i32> {
        let t = table(r);
        let inside = Rect::new(t.x, t.y, t.w - 1, t.h - 1).contains(x, y);
        inside.then(|| (y - t.y) / CELL_H * COLUMNS + (x - t.x) / CELL_W)
    }
}

impl App for CharMap {
    fn title(&self) -> String {
        "Character Map".into()
    }

    fn icon(&self) -> &'static str {
        "charmap"
    }

    fn menus(&self) -> Vec<Menu> {
        vec![
            Menu::new(
                "&Font",
                vec![
                    MenuItem::new(SYSTEM, "&System").checked(self.font == Font::System),
                    MenuItem::new(SANS, "&MS Sans Serif").checked(self.font == Font::Sans),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Character Map...")]),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        (614, 170 + STATUS_H)
    }

    fn resizable(&self) -> bool {
        false
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        fb.fill(r, FACE);
        fb.text(Font::System, r.x + 8, r.y + 12, "Font:", BLACK);
        fb.text(Font::System, r.x + 262, r.y + 12, "Characters to Copy:", BLACK);
        self.field.draw(fb, field_rect(r), self.typing && ctx.caret_visible());
        let name = if self.font == Font::System { "System" } else { "MS Sans Serif" };
        for (id, b) in button_rects(r) {
            let (label, enabled) = match id {
                CLOSE => ("Close", true),
                SELECT => ("Select", true),
                COPY => ("Copy", !self.field.text().is_empty()),
                _ => (name, true),
            };
            draw_button(fb, b, label, self.buttons.is_down(id), false, enabled);
        }

        let t = table(r);
        fb.fill(t, WHITE);
        for i in 0..=COLUMNS {
            fb.vline(t.x + i * CELL_W, t.y, t.h, BLACK);
        }
        for i in 0..=ROWS {
            fb.hline(t.x, t.y + i * CELL_H, t.w, BLACK);
        }
        let mut text = [0; 4];
        for i in 0..COLUMNS * ROWS {
            let c = character(i).encode_utf8(&mut text);
            fb.clipped(cell(r, i).inset(1), |fb| fb.text_centered(self.font, cell(r, i), c, BLACK));
        }
        let here = cell(r, self.at);
        fb.frame(here, BLACK);
        fb.frame(here.inset(1), if self.typing { SHADOW } else { NAVY });
        if self.zoom {
            self.draw_zoom(fb, r);
        }

        let status = Rect::new(r.x, r.bottom() - STATUS_H, r.w, STATUS_H);
        fb.hline(status.x, status.y, status.w, SHADOW);
        let (left, right) = (
            Rect::new(status.x + 8, status.y + 4, 420, 17),
            Rect::new(status.x + 438, status.y + 4, 168, 17),
        );
        for (b, text) in [
            (left, "Table of available characters in the selected font."),
            (right, keystroke(self.at).as_str()),
        ] {
            fb.bevel(b, false, 1);
            fb.text(Font::Sans, b.x + 4, b.y + 2, text, BLACK);
        }
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        if let Some(id) = self.buttons.event(ev, &button_rects(r)) {
            self.command(id, ctx);
            return;
        }
        match *ev {
            UiEvent::Menu(id) => self.command(id, ctx),
            UiEvent::MouseDown { x, y, button: MouseButton::Left, double, .. } => {
                self.typing = field_rect(r).contains(x, y);
                if let Some(i) = Self::hit(r, x, y) {
                    let again = self.at == i;
                    (self.at, self.zoom) = (i, true);
                    if double && again {
                        self.command(SELECT, ctx);
                    }
                }
            }
            UiEvent::MouseMove { x, y, .. } if self.zoom => {
                self.at = Self::hit(r, x, y).unwrap_or(self.at);
            }
            UiEvent::MouseUp { .. } => self.zoom = false,
            UiEvent::Key { key: Key::Tab, .. } => self.typing = !self.typing,
            UiEvent::Key { key: Key::Escape, .. } => ctx.request_close(),
            UiEvent::Key { key, mods } if !self.typing && !mods.alt && !mods.ctrl => {
                let last = COLUMNS * ROWS - 1;
                let to = match key {
                    Key::Left => self.at - 1,
                    Key::Right => self.at + 1,
                    Key::Up => self.at - COLUMNS,
                    Key::Down => self.at + COLUMNS,
                    Key::Home => 0,
                    Key::End => last,
                    Key::Enter => return self.command(SELECT, ctx),
                    _ => return,
                };
                if (0..=last).contains(&to) {
                    self.at = to;
                }
                return;
            }
            // Typing a character finds it in the table.
            UiEvent::Char(c) if !self.typing => {
                self.at = (0..COLUMNS * ROWS).find(|i| character(*i) == c).unwrap_or(self.at);
                return;
            }
            _ => {}
        }
        let mouse_up = matches!(ev, UiEvent::MouseUp { .. });
        if self.typing || mouse_up {
            self.field.event(ev, field_rect(r), &mut ctx.clipboard);
        }
    }
}

impl CharMap {
    /// The highlighted character at twice its size.
    fn draw_zoom(&self, fb: &mut FrameBuffer, r: Rect) {
        let mut buffer = [0; 4];
        let c = &*character(self.at).encode_utf8(&mut buffer);
        let (w, h) = (self.font.width(c).max(8), self.font.height());
        let mut small = FrameBuffer::new(w, h);
        small.fill(Rect::new(0, 0, w, h), WHITE);
        small.text(self.font, (w - self.font.width(c)) / 2, 0, c, BLACK);
        let here = cell(r, self.at);
        let b = Rect::new(
            here.x + here.w / 2 - w - 3,
            here.y + here.h / 2 - h - 3,
            2 * w + 6,
            2 * h + 6,
        );
        let limit = Rect::new(r.x, r.y, r.w - b.w, r.h - b.h);
        let b = Rect {
            x: b.x.clamp(limit.x, limit.right()),
            y: b.y.clamp(limit.y, limit.bottom()),
            ..b
        };
        fb.fill(b.offset(2, 2), SHADOW);
        fb.fill(b, WHITE);
        fb.frame(b, BLACK);
        for y in 0..h {
            for x in 0..w {
                let color = small.pixels[(y * w + x) as usize];
                fb.fill(Rect::new(b.x + 3 + 2 * x, b.y + 3 + 2 * y, 2, 2), color);
            }
        }
    }
}
