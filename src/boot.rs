//! What a PC with Windows 3.1 showed when it was switched on: the memory test, DOS, `win`, the
//! logo, and the empty desktop with the hourglass. Any key or click skips it.

use crate::assets;
use crate::gfx::{FrameBuffer, Rect, SCREEN_H, SCREEN_W, color};
use crate::glyphs;

/// Frames, 60 a second, at which each part starts.
const DOS: u32 = 80;
const DRIVER: u32 = 125;
const PROMPT: u32 = 165;
const TYPING: u32 = 190;
const LOGO: u32 = 245;
const DESKTOP: u32 = 420;
const END: u32 = 465;

const GREY: u32 = 0xAA_AAAA;

/// The pointer while Windows is busy.
const HOURGLASS: [&str; 22] = [
    "#############",
    "#...........#",
    "#############",
    " #.........# ",
    " #.........# ",
    " #.#.#.#.#.# ",
    " #..#.#.#..# ",
    "  #..#.#..#  ",
    "   #..#..#   ",
    "    #...#    ",
    "     #.#     ",
    "     #.#     ",
    "    #...#    ",
    "   #..#..#   ",
    "  #.......#  ",
    " #....#....# ",
    " #...#.#...# ",
    " #..#.#.#..# ",
    " #.#.#.#.#.# ",
    "#############",
    "#...........#",
    "#############",
];

#[derive(Default)]
pub struct Boot {
    frame: u32,
}

impl Boot {
    /// Draws the next frame. Returns false when Program Manager is to appear.
    pub fn step(&mut self, fb: &mut FrameBuffer) -> bool {
        draw(fb, self.frame);
        self.frame += 1;
        self.frame < END
    }
}

fn draw(fb: &mut FrameBuffer, frame: u32) {
    let screen = Rect::new(0, 0, SCREEN_W, SCREEN_H);
    if frame >= DESKTOP {
        fb.fill(screen, color::TEAL);
        let ink = |c| match c {
            b'#' => Some(0),
            b'.' => Some(0xFF_FFFF),
            _ => None,
        };
        fb.art(&HOURGLASS, SCREEN_W / 2 - 6, SCREEN_H / 2 - 11, ink);
        return;
    }
    fb.fill(screen, 0);
    if frame >= LOGO {
        logo(fb, frame - LOGO);
        return;
    }
    let mut lines = Vec::new();
    if frame < DOS {
        let tested = (frame * 12).min(640);
        lines.push(format!("{tested:05} KB{}", if tested == 640 { " OK" } else { "" }));
    } else {
        lines.push("Starting MS-DOS...".to_string());
        lines.push(String::new());
        if frame >= DRIVER {
            lines.push(String::new());
            let done = if frame >= PROMPT { "done." } else { "" };
            lines.push(format!("HIMEM is testing extended memory...{done}"));
        }
        if frame >= PROMPT {
            lines.push(String::new());
            let typed = (frame.saturating_sub(TYPING) / 10).min(3) as usize;
            lines.push(format!("C:\\>{}", &"win"[..typed]));
        }
    }
    let last = lines.len() - 1;
    for (row, line) in (0..).zip(&lines) {
        text(fb, row * 16, line);
        if row as usize == last && frame % 16 < 8 {
            fb.fill(Rect::new(line.len() as i32 * 8, row * 16 + 13, 8, 2), GREY);
        }
    }
}

/// A line in the PC's font, at the left edge.
fn text(fb: &mut FrameBuffer, y: i32, what: &str) {
    for (i, c) in (0..).zip(what.bytes()) {
        let glyph = glyphs::GLYPHS[usize::from(c - glyphs::FIRST)];
        for (dy, row) in (0..).zip(glyph) {
            for dx in (0..8).filter(|dx| row >> dx & 1 != 0) {
                fb.vline(i * 8 + dx, y + dy * 2, 2, GREY);
            }
        }
    }
}

/// After a dark moment, while the screen changes its mode, the picture is drawn from the
/// bottom up, as WIN.COM reads it.
fn logo(fb: &mut FrameBuffer, frame: u32) {
    let Some(logo) = assets::image("boot_logo") else { return };
    const TOP: i32 = 24;
    let (w, h) = (i32::from(logo.width), i32::from(logo.height));
    let shown = (frame.saturating_sub(12) as i32 * 24).min(h);
    let left = SCREEN_W / 2 - w / 2 - 7;
    fb.image_part(logo, Rect::new(0, h - shown, w, shown), left, TOP + h - shown);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_every_part_and_ends() {
        let mut fb = FrameBuffer::new(SCREEN_W, SCREEN_H);
        let mut boot = Boot::default();
        let mut n = 1;
        let mut lit = Vec::new();
        while boot.step(&mut fb) {
            if [DOS - 5, LOGO - 5, LOGO + 5, LOGO + 22, DESKTOP - 5, END - 5].contains(&n) {
                lit.push(fb.pixels.iter().filter(|p| **p != 0).count());
                crate::tests::save_shot(&format!("00-boot-{}", lit.len()), &fb);
            }
            n += 1;
        }
        assert_eq!(n, END);
        assert!(lit[0] > 100 && lit[1] > 500, "{lit:?}");
        assert_eq!(lit[2], 0, "dark");
        assert!(lit[3] > 50_000 && lit[4] > lit[3] && lit[5] > 300_000, "{lit:?}");
    }
}
