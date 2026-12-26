//! Modal message boxes and one-line input dialogs.

use minifb::Key;

use crate::ctx::{Buttons, DialogResult, DialogSpec};
use crate::frame::TITLE_H;
use crate::gfx::{Font, FrameBuffer, Rect, SCREEN, color::*};
use crate::menu::mnemonic;
use crate::ui::{ButtonGroup, FIELD_H, TextField, UiEvent, draw_button, key_char};

const BORDER: i32 = 4;
const PAD: i32 = 14;
const BUTTON_W: i32 = 76;
const BUTTON_H: i32 = 25;
const BUTTON_GAP: i32 = 12;
const MAX_TEXT_W: i32 = 360;

pub struct Dialog {
    pub owner: u32,
    spec: DialogSpec,
    lines: Vec<String>,
    field: Option<TextField>,
    rect: Rect,
    /// Focused button, which Enter presses.
    focus: usize,
    buttons: ButtonGroup,
    /// Mouse offset while being moved by its title bar.
    moving: Option<(i32, i32)>,
}

impl Dialog {
    pub fn new(owner: u32, spec: DialogSpec) -> Self {
        let font = Font::System;
        let lines = font.wrap(&spec.text, MAX_TEXT_W);
        let text_w = lines.iter().map(|l| font.width(l)).max().unwrap_or(0);
        let n = labels(spec.buttons).len() as i32;
        let icon_w = if spec.icon.is_empty() { 0 } else { 32 + PAD };
        let field_w = if spec.input.is_some() { 340 } else { 0 };
        let w = (icon_w + text_w)
            .max(field_w)
            .max(n * (BUTTON_W + BUTTON_GAP) - BUTTON_GAP)
            .max(font.width(&spec.title) + 10)
            .min(SCREEN.w - 2 * (PAD + BORDER) - 8);
        let field_h = if spec.input.is_some() { FIELD_H + 6 } else { 0 };
        let mut body = lines.len() as i32 * font.height() + field_h;
        if icon_w > 0 {
            body = body.max(32);
        }
        let h = TITLE_H + body + BUTTON_H + 3 * PAD + 2 * BORDER;
        let field = spec.input.as_deref().map(TextField::new);
        Self {
            owner,
            lines,
            field,
            rect: SCREEN.centered(w + 2 * (PAD + BORDER), h),
            // Make Enter the harmless choice when data would be destroyed.
            focus: usize::from(spec.icon == "warning"),
            buttons: ButtonGroup::default(),
            moving: None,
            spec,
        }
    }

    pub fn tag(&self) -> u32 {
        self.spec.tag
    }

    #[cfg(test)]
    pub fn describe(&self) -> (&str, &str) {
        (&self.spec.title, &self.spec.text)
    }

    fn title_rect(&self) -> Rect {
        let r = self.rect.inset(BORDER);
        Rect::new(r.x, r.y, r.w, TITLE_H)
    }

    fn field_rect(&self) -> Rect {
        let r = self.rect.inset(BORDER + PAD);
        let y = self.button_rects()[0].1.y - PAD - FIELD_H;
        Rect::new(r.x, y, r.w, FIELD_H)
    }

    fn button_rects(&self) -> Vec<(u32, Rect)> {
        let n = labels(self.spec.buttons).len() as i32;
        let total = n * (BUTTON_W + BUTTON_GAP) - BUTTON_GAP;
        let x = self.rect.x + (self.rect.w - total) / 2;
        let y = self.rect.bottom() - BORDER - PAD - BUTTON_H;
        (0..n)
            .map(|i| {
                let bx = x + i * (BUTTON_W + BUTTON_GAP);
                (i as u32, Rect::new(bx, y, BUTTON_W, BUTTON_H))
            })
            .collect()
    }

    fn result(&self, button: usize) -> DialogResult {
        match labels(self.spec.buttons)[button] {
            "OK" => DialogResult::Ok(self.field.as_ref().map_or(String::new(), TextField::text)),
            "&Yes" => DialogResult::Yes,
            "&No" => DialogResult::No,
            _ => DialogResult::Cancel,
        }
    }

    /// Returns the outcome once the user has decided.
    pub fn event(&mut self, ev: &UiEvent, clipboard: &mut String) -> Option<DialogResult> {
        let rects = self.button_rects();
        if let Some(id) = self.buttons.event(ev, &rects) {
            return Some(self.result(id as usize));
        }
        match *ev {
            UiEvent::MouseDown { x, y, .. } if self.title_rect().contains(x, y) => {
                self.moving = Some((x - self.rect.x, y - self.rect.y));
            }
            UiEvent::MouseMove { x, y, .. } => {
                if let Some((dx, dy)) = self.moving {
                    self.rect.x = (x - dx).clamp(0, SCREEN.w - self.rect.w);
                    self.rect.y = (y - dy).clamp(0, (SCREEN.h - self.rect.h).max(0));
                }
            }
            UiEvent::MouseUp { .. } => self.moving = None,
            UiEvent::Key { key: Key::Enter, .. } => return Some(self.result(self.focus)),
            UiEvent::Key { key: Key::Escape, .. } => {
                return Some(match self.spec.buttons {
                    Buttons::Ok => DialogResult::Ok(String::new()),
                    Buttons::YesNo => DialogResult::No,
                    _ => DialogResult::Cancel,
                });
            }
            UiEvent::Key { key, .. } if self.field.is_none() && key_char(key).is_some() => {
                let hit = |l: &&str| mnemonic(l) == key_char(key);
                return labels(self.spec.buttons).iter().position(hit).map(|i| self.result(i));
            }
            UiEvent::Key { key, mods } => {
                let n = rects.len();
                let step = match key {
                    Key::Tab if mods.shift => n - 1,
                    Key::Tab => 1,
                    Key::Right if self.field.is_none() => 1,
                    Key::Left if self.field.is_none() => n - 1,
                    Key::Space if self.field.is_none() => return Some(self.result(self.focus)),
                    _ => 0,
                };
                self.focus = (self.focus + step) % n;
            }
            _ => {}
        }
        let field_rect = self.field_rect();
        if let Some(field) = &mut self.field {
            field.event(ev, field_rect, clipboard);
        }
        None
    }

    pub fn draw(&self, fb: &mut FrameBuffer, caret: bool) {
        let r = self.rect;
        fb.fill(r, NAVY);
        fb.frame(r, BLACK);
        let t = self.title_rect();
        fb.text_centered(Font::System, t, &Font::System.fit(&self.spec.title, t.w), WHITE);
        let body = Rect::new(t.x, t.bottom(), t.w, r.bottom() - BORDER - t.bottom());
        fb.fill(body, WHITE);

        let (mut x, mut y) = (body.x + PAD, body.y + PAD);
        if !self.spec.icon.is_empty() {
            fb.icon(self.spec.icon, x, y);
            x += 32 + PAD;
            let h = self.lines.len() as i32 * Font::System.height();
            y += ((32 - h) / 2).max(0);
        }
        fb.clipped(body, |fb| {
            for (i, line) in (0..).zip(&self.lines) {
                fb.text(Font::System, x, y + i * Font::System.height(), line, BLACK);
            }
        });
        if let Some(field) = &self.field {
            field.draw(fb, self.field_rect(), caret);
        }
        for (i, ((id, br), label)) in
            self.button_rects().into_iter().zip(labels(self.spec.buttons)).enumerate()
        {
            draw_button(fb, br, label, self.buttons.is_down(id), self.focus == i, true);
        }
    }
}

fn labels(b: Buttons) -> &'static [&'static str] {
    match b {
        Buttons::Ok => &["OK"],
        Buttons::OkCancel => &["OK", "Cancel"],
        Buttons::YesNo => &["&Yes", "&No"],
        Buttons::YesNoCancel => &["&Yes", "&No", "Cancel"],
    }
}
