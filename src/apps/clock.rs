//! Clock: the local time as an analog or digital display.

use std::f32::consts::TAU;

use crate::apps::App;
use crate::ctx::Ctx;
use crate::datetime::DateTime;
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::UiEvent;

const ANALOG: u32 = 1;
const DIGITAL: u32 = 2;
const SECONDS: u32 = 3;
const ABOUT: u32 = 10;

struct Clock {
    digital: bool,
    seconds: bool,
}

pub fn launch(_arg: &str, _ctx: &mut Ctx) -> Box<dyn App> {
    Box::new(Clock { digital: false, seconds: true })
}

/// Angles of the hour, minute and second hands as fractions of a full turn.
fn hands(t: &DateTime) -> [f32; 3] {
    let (h, m, s) = (t.hour as f32, t.minute as f32, t.second as f32);
    [(h % 12.0 + m / 60.0) / 12.0, (m + s / 60.0) / 60.0, s / 60.0]
}

/// End point of a hand: clockwise from twelve o'clock.
fn polar(center: (f32, f32), turn: f32, radius: f32) -> (f32, f32) {
    let a = turn * TAU;
    (center.0 + a.sin() * radius, center.1 - a.cos() * radius)
}

/// A line with round ends, `width` pixels thick.
fn thick_line(fb: &mut FrameBuffer, a: (f32, f32), b: (f32, f32), width: f32, color: u32) {
    let half = width / 2.0;
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = (dx * dx + dy * dy).max(1e-6);
    let bounds = |p: f32, q: f32| (p.min(q) - half) as i32 - 1..=(p.max(q) + half) as i32 + 1;
    for y in bounds(a.1, b.1) {
        for x in bounds(a.0, b.0) {
            let (px, py) = (x as f32 - a.0, y as f32 - a.1);
            let t = ((px * dx + py * dy) / len2).clamp(0.0, 1.0);
            if (px - t * dx).hypot(py - t * dy) <= half {
                fb.pixel(x, y, color);
            }
        }
    }
}

fn draw_analog(fb: &mut FrameBuffer, r: Rect, t: &DateTime, seconds: bool) {
    let radius = (r.w.min(r.h) / 2 - 5) as f32;
    let c = ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let (dx, dy) = (x as f32 - c.0, y as f32 - c.1);
            let d = radius - dx.hypot(dy);
            // The bezel is lit from the top left, its inner slope from the bottom right.
            let lit = dx + dy < 0.0;
            let color = match d {
                d if d < 0.0 => continue,
                d if d < 1.0 => BLACK,
                d if d < 4.0 => [SHADOW, WHITE][usize::from(lit)],
                d if d < 6.0 => FACE,
                d if d < 8.0 => [WHITE, SHADOW][usize::from(lit)],
                d if d < 9.0 => BLACK,
                _ => WHITE,
            };
            fb.pixel(x, y, color);
        }
    }
    let face = radius - 9.0;
    for i in 0..60 {
        let turn = i as f32 / 60.0;
        if i % 5 == 0 {
            let depth = if i % 15 == 0 { 9.0 } else { 6.0 };
            let (from, to) = (polar(c, turn, face - 3.0), polar(c, turn, face - depth));
            thick_line(fb, from, to, 2.5, TEAL);
        } else {
            let (x, y) = polar(c, turn, face - 3.0);
            fb.pixel(x.round() as i32, y.round() as i32, SHADOW);
        }
    }
    let [hour, minute, second] = hands(t);
    thick_line(fb, polar(c, hour, -6.0), polar(c, hour, face * 0.55), 5.0, BLACK);
    thick_line(fb, polar(c, minute, -6.0), polar(c, minute, face * 0.82), 3.2, BLACK);
    if seconds {
        thick_line(fb, polar(c, second, -10.0), polar(c, second, face * 0.86), 1.2, 0xFF0000);
    }
    thick_line(fb, c, c, 7.0, BLACK);
    thick_line(fb, c, c, 3.0, FACE);
}

/// Segments lit for each digit: top, top left, top right, middle, bottom left, bottom right,
/// bottom, from the lowest bit up.
const SEGMENTS: [u8; 10] = [0x77, 0x24, 0x5D, 0x6D, 0x2E, 0x6B, 0x7B, 0x25, 0x7F, 0x6F];
const DIGIT_W: i32 = 15;
const DIGIT_H: i32 = 29;

fn draw_digit(fb: &mut FrameBuffer, x: i32, y: i32, digit: u32, color: u32) {
    let (w, mid) = (DIGIT_W, DIGIT_H / 2);
    let lit = SEGMENTS[digit as usize % 10];
    // Each segment is three strokes, the middle one longest, giving mitred ends.
    for i in 0..3 {
        let bar = |fb: &mut FrameBuffer, bit: u8, y: i32, inset: i32| {
            if lit >> bit & 1 == 1 {
                fb.hline(x + 1 + inset, y, w - 2 - 2 * inset, color);
            }
        };
        bar(fb, 0, y + i, i);
        bar(fb, 3, y + mid - 1 + i, 1 + (i - 1).abs());
        bar(fb, 6, y + DIGIT_H - 1 - i, i);
        let column = |fb: &mut FrameBuffer, bit: u8, x: i32, y: i32| {
            if lit >> bit & 1 == 1 {
                fb.vline(x, y + 1 + i, mid - 2 * i - 1, color);
            }
        };
        column(fb, 1, x + i, y);
        column(fb, 2, x + w - 1 - i, y);
        column(fb, 4, x + i, y + mid);
        column(fb, 5, x + w - 1 - i, y + mid);
    }
}

fn draw_digital(fb: &mut FrameBuffer, r: Rect, t: &DateTime, seconds: bool) {
    let panel = r.inset(6);
    fb.fill(panel, BLACK);
    fb.bevel(panel, false, 2);
    let parts = [t.hour, t.minute, t.second];
    let parts = &parts[..if seconds { 3 } else { 2 }];
    let (digit, colon) = (DIGIT_W + 3, 7);
    let n = parts.len() as i32;
    let width = n * 2 * digit + (n - 1) * colon - 3;
    let at = r.centered(width, DIGIT_H);
    let (mut x, y) = (at.x, at.y - 10);
    const GREEN: u32 = 0x00FF00;
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            for dy in [8, 19] {
                fb.fill(Rect::new(x, y + dy, 3, 3), GREEN);
            }
            x += colon;
        }
        draw_digit(fb, x, y, part / 10, GREEN);
        draw_digit(fb, x + digit, y, part % 10, GREEN);
        x += 2 * digit;
    }
    let row = Rect::new(r.x, y + DIGIT_H + 12, r.w, Font::System.height());
    fb.text_centered(Font::System, row, &t.date(), FACE);
}

impl App for Clock {
    fn title(&self) -> String {
        "Clock".into()
    }

    fn icon(&self) -> &'static str {
        "clock"
    }

    fn menus(&self) -> Vec<Menu> {
        vec![
            Menu::new(
                "&View",
                vec![
                    MenuItem::new(ANALOG, "&Analog").checked(!self.digital),
                    MenuItem::new(DIGITAL, "&Digital").checked(self.digital),
                    MenuItem::separator(),
                    MenuItem::new(SECONDS, "&Seconds").checked(self.seconds),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Clock...")]),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        (150, 150)
    }

    fn resizable(&self) -> bool {
        false
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, _ctx: &mut Ctx) {
        fb.fill(r, FACE);
        let now = DateTime::now();
        if self.digital {
            draw_digital(fb, r, &now, self.seconds);
        } else {
            draw_analog(fb, r, &now, self.seconds);
        }
    }

    fn event(&mut self, ev: &UiEvent, _r: Rect, ctx: &mut Ctx) {
        match *ev {
            UiEvent::Menu(ANALOG) => self.digital = false,
            UiEvent::Menu(DIGITAL) => self.digital = true,
            UiEvent::Menu(SECONDS) => self.seconds = !self.seconds,
            UiEvent::Menu(ABOUT) => ctx.launch("about", ""),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_positions() {
        let t =
            |hour, minute, second| DateTime { year: 1992, month: 4, day: 6, hour, minute, second };
        assert_eq!(hands(&t(0, 0, 0)), [0.0; 3]);
        assert_eq!(hands(&t(18, 0, 45)), [0.5, 0.0125, 0.75]);
        assert_eq!(hands(&t(3, 30, 0)), [3.5 / 12.0, 0.5, 0.0]);
        let (x, y) = polar((10.0, 10.0), 0.25, 5.0);
        assert!((x - 15.0).abs() < 0.01 && (y - 10.0).abs() < 0.01);
    }
}
