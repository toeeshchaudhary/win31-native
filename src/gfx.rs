//! Software rendering: a clipped 640x480 framebuffer plus the Windows 3.1 drawing primitives.

use crate::assets::{self, Image};
use crate::font::{BitmapFont, SANS_FONT, SYSTEM_FONT};

pub const SCREEN_W: i32 = 640;
pub const SCREEN_H: i32 = 480;
pub const SCREEN: Rect = Rect::new(0, 0, SCREEN_W, SCREEN_H);

pub mod color {
    pub const BLACK: u32 = 0x000000;
    pub const WHITE: u32 = 0xFFFFFF;
    pub const TEAL: u32 = 0x008080;
    pub const FACE: u32 = 0xC0C0C0;
    pub const SHADOW: u32 = 0x808080;
    pub const NAVY: u32 = 0x000080;
}
use color::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(&self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub const fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    pub const fn inset(&self, n: i32) -> Self {
        Self::new(self.x + n, self.y + n, self.w - 2 * n, self.h - 2 * n)
    }

    pub const fn offset(&self, dx: i32, dy: i32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w, self.h)
    }

    /// Overlap of two rectangles; empty (zero sized) if they do not touch.
    pub fn intersect(&self, o: Rect) -> Self {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let w = (self.right().min(o.right()) - x).max(0);
        let h = (self.bottom().min(o.bottom()) - y).max(0);
        // Without width there are no rows to visit either, whose start could be out of bounds.
        if w == 0 || h == 0 { Self::new(x, y, 0, 0) } else { Self::new(x, y, w, h) }
    }

    /// A `w` x `h` rectangle centred in this one.
    pub const fn centered(&self, w: i32, h: i32) -> Self {
        Self::new(self.x + (self.w - w) / 2, self.y + (self.h - h) / 2, w, h)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Font {
    /// System 10pt: titles, menus, dialogs, documents.
    System,
    /// MS Sans Serif 8pt: icon captions, lists, status bars.
    Sans,
}

impl Font {
    fn get(self) -> &'static BitmapFont {
        match self {
            Font::System => &SYSTEM_FONT,
            Font::Sans => &SANS_FONT,
        }
    }

    pub fn width(self, text: &str) -> i32 {
        self.get().text_width(text, false)
    }

    pub fn height(self) -> i32 {
        self.get().line_height()
    }

    /// Shortens `text` with "..." so it is at most `max` pixels wide.
    pub fn fit(self, text: &str, max: i32) -> String {
        if self.width(text) <= max {
            return text.to_string();
        }
        let mut s = text.to_string();
        while s.pop().is_some() {
            let t = format!("{}...", s.trim_end());
            if self.width(&t) <= max {
                return t;
            }
        }
        String::new()
    }

    /// Greedy word wrap honouring embedded newlines. Over-long words are left whole.
    pub fn wrap(self, text: &str, max: i32) -> Vec<String> {
        let mut out = Vec::new();
        for para in text.split('\n') {
            let mut line = String::new();
            for word in para.split(' ') {
                let candidate =
                    if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if !line.is_empty() && self.width(&candidate) > max {
                    out.push(std::mem::replace(&mut line, word.to_string()));
                } else {
                    line = candidate;
                }
            }
            out.push(line);
        }
        out
    }
}

/// Removes the `&` that marks a mnemonic, returning its character index if there was one.
pub fn split_mnemonic(label: &str) -> (String, Option<usize>) {
    match label.find('&') {
        Some(at) => {
            let index = label[..at].chars().count();
            (format!("{}{}", &label[..at], &label[at + 1..]), Some(index))
        }
        None => (label.to_string(), None),
    }
}

pub struct FrameBuffer {
    pub pixels: Vec<u32>,
    w: i32,
    h: i32,
    clip: Rect,
}

impl FrameBuffer {
    pub fn new(w: i32, h: i32) -> Self {
        Self { pixels: vec![0; (w * h) as usize], w, h, clip: Rect::new(0, 0, w, h) }
    }

    /// Runs `f` with drawing restricted to `rect` (and to any clip already in force).
    pub fn clipped(&mut self, rect: Rect, f: impl FnOnce(&mut Self)) {
        let old = self.clip;
        self.clip = old.intersect(rect);
        f(self);
        self.clip = old;
    }

    pub fn pixel(&mut self, x: i32, y: i32, color: u32) {
        if self.clip.contains(x, y) {
            self.pixels[(y * self.w + x) as usize] = color;
        }
    }

    pub fn fill(&mut self, rect: Rect, color: u32) {
        let r = rect.intersect(self.clip);
        for y in r.y..r.bottom() {
            let start = (y * self.w + r.x) as usize;
            self.pixels[start..start + r.w as usize].fill(color);
        }
    }

    pub fn hline(&mut self, x: i32, y: i32, w: i32, color: u32) {
        self.fill(Rect::new(x, y, w, 1), color);
    }

    pub fn vline(&mut self, x: i32, y: i32, h: i32, color: u32) {
        self.fill(Rect::new(x, y, 1, h), color);
    }

    /// One pixel outline just inside `r`.
    pub fn frame(&mut self, r: Rect, color: u32) {
        self.hline(r.x, r.y, r.w, color);
        self.hline(r.x, r.bottom() - 1, r.w, color);
        self.vline(r.x, r.y, r.h, color);
        self.vline(r.right() - 1, r.y, r.h, color);
    }

    pub fn dotted_frame(&mut self, r: Rect, color: u32) {
        for x in (r.x..r.right()).step_by(2) {
            self.pixel(x, r.y, color);
            self.pixel(x, r.bottom() - 1, color);
        }
        for y in (r.y..r.bottom()).step_by(2) {
            self.pixel(r.x, y, color);
            self.pixel(r.right() - 1, y, color);
        }
    }

    /// 50% checkerboard, as used for scroll bar tracks.
    pub fn dither(&mut self, rect: Rect, a: u32, b: u32) {
        let r = rect.intersect(self.clip);
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                self.pixels[(y * self.w + x) as usize] = if (x + y) & 1 == 0 { a } else { b };
            }
        }
    }

    /// Bevelled edge of `thick` pixels just inside `r`; the interior is untouched.
    pub fn bevel(&mut self, r: Rect, raised: bool, thick: i32) {
        let (light, dark) = if raised { (WHITE, SHADOW) } else { (SHADOW, WHITE) };
        for i in 0..thick {
            let q = r.inset(i);
            self.hline(q.x, q.y, q.w - 1, light);
            self.vline(q.x, q.y, q.h - 1, light);
            self.hline(q.x, q.bottom() - 1, q.w, dark);
            self.vline(q.right() - 1, q.y, q.h, dark);
        }
    }

    /// Filled raised or sunken 2px panel.
    pub fn panel(&mut self, r: Rect, raised: bool) {
        self.fill(r, FACE);
        self.bevel(r, raised, 2);
    }

    /// Inverts a 3px outline: the drag rectangle.
    pub fn invert_frame(&mut self, r: Rect) {
        let inner = r.inset(3);
        let area = r.intersect(self.clip);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                if !inner.contains(x, y) {
                    self.pixels[(y * self.w + x) as usize] ^= 0xFFFFFF;
                }
            }
        }
    }

    pub fn text(&mut self, font: Font, x: i32, y: i32, text: &str, color: u32) {
        let area = Rect::new(x, y, font.width(text), font.height());
        let seen = area.intersect(self.clip);
        if seen.w == 0 || seen.h == 0 {
            return;
        }
        if seen == area {
            let (w, h) = (self.w as usize, self.h as usize);
            font.get().draw(&mut self.pixels, w, h, x, y, text, color, false);
            return;
        }
        // The font only clips to its target, so partially hidden text takes a detour.
        const EMPTY: u32 = u32::MAX;
        let (w, h) = (seen.w as usize, seen.h as usize);
        let mut tmp = vec![EMPTY; w * h];
        font.get().draw(&mut tmp, w, h, x - seen.x, y - seen.y, text, color, false);
        for (row, line) in tmp.chunks(w).enumerate() {
            let start = ((seen.y + row as i32) * self.w + seen.x) as usize;
            for (dst, src) in self.pixels[start..start + w].iter_mut().zip(line) {
                if *src != EMPTY {
                    *dst = *src;
                }
            }
        }
    }

    pub fn text_centered(&mut self, font: Font, r: Rect, text: &str, color: u32) {
        let at = r.centered(font.width(text), font.height());
        self.text(font, at.x, at.y, text, color);
    }

    /// Text whose `&` marks the following character as an underlined mnemonic.
    pub fn label(&mut self, font: Font, x: i32, y: i32, label: &str, color: u32) {
        let (text, at) = split_mnemonic(label);
        self.text(font, x, y, &text, color);
        if let Some(at) = at {
            let before: String = text.chars().take(at).collect();
            let ch: String = text.chars().skip(at).take(1).collect();
            let base = y + font.get().ascent() + 1;
            self.hline(x + font.width(&before), base, font.width(&ch) - 1, color);
        }
    }

    pub fn image(&mut self, img: &Image, x: i32, y: i32) {
        let (w, h) = (i32::from(img.width), i32::from(img.height));
        let seen = Rect::new(x, y, w, h).intersect(self.clip);
        for sy in seen.y..seen.bottom() {
            let src = ((sy - y) * w + seen.x - x) as usize;
            let dst = (sy * self.w + seen.x) as usize;
            let n = seen.w as usize;
            for (d, s) in self.pixels[dst..dst + n].iter_mut().zip(&img.pixels[src..src + n]) {
                if s >> 24 != 0 {
                    *d = s & 0xFFFFFF;
                }
            }
        }
    }

    /// The `src` rectangle of an image that holds several pictures.
    pub fn image_part(&mut self, img: &Image, src: Rect, x: i32, y: i32) {
        self.clipped(Rect::new(x, y, src.w, src.h), |fb| fb.image(img, x - src.x, y - src.y));
    }

    /// Named 32x32 icon at full size.
    pub fn icon(&mut self, name: &str, x: i32, y: i32) {
        if let Some(img) = assets::image(name) {
            self.image(img, x, y);
        }
    }

    /// Image at half size, averaging each 2x2 block (e.g. 16x16 title bar icons).
    pub fn image_half(&mut self, img: &Image, x: i32, y: i32) {
        let (w, h) = (usize::from(img.width), usize::from(img.height));
        for hy in 0..h / 2 {
            for hx in 0..w / 2 {
                let at = hy * 2 * w + hx * 2;
                let block = [at, at + 1, at + w, at + w + 1].map(|i| img.pixels[i]);
                let solid: Vec<u32> = block.into_iter().filter(|p| p >> 24 != 0).collect();
                if solid.len() < 2 {
                    continue;
                }
                let avg = |shift: u32| {
                    solid.iter().map(|p| (p >> shift) & 0xFF).sum::<u32>() / solid.len() as u32
                };
                let c = (avg(16) << 16) | (avg(8) << 8) | avg(0);
                self.pixel(x + hx as i32, y + hy as i32, c);
            }
        }
    }

    pub fn small_icon(&mut self, name: &str, x: i32, y: i32) {
        if let Some(img) = assets::image(name) {
            self.image_half(img, x, y);
        }
    }

    pub fn tile(&mut self, img: &Image, r: Rect) {
        let (w, h) = (i32::from(img.width), i32::from(img.height));
        self.clipped(r, |fb| {
            for y in (r.y..r.bottom()).step_by(h.max(1) as usize) {
                for x in (r.x..r.right()).step_by(w.max(1) as usize) {
                    fb.image(img, x, y);
                }
            }
        });
    }

    /// Bitmap drawn from ASCII art, colours looked up per character (None = transparent).
    pub fn art(&mut self, art: &[&str], x: i32, y: i32, palette: impl Fn(u8) -> Option<u32>) {
        for (dy, row) in (0..).zip(art) {
            for (dx, c) in (0..).zip(row.bytes()) {
                if let Some(color) = palette(c) {
                    self.pixel(x + dx, y + dy, color);
                }
            }
        }
    }

    pub fn cursor(&mut self, shape: CursorShape, x: i32, y: i32) {
        let (art, hx, hy): (&[&str], i32, i32) = match shape {
            CursorShape::Arrow => (ARROW, 0, 0),
            CursorShape::IBeam => (IBEAM, 3, 7),
            CursorShape::Cross => (CROSS, 7, 7),
            CursorShape::SizeWE => (SIZE_WE, 8, 4),
            CursorShape::SizeNS => (SIZE_NS, 4, 8),
            CursorShape::SizeNWSE => (SIZE_NWSE, 6, 6),
            CursorShape::SizeNESW => (SIZE_NESW, 6, 6),
        };
        // The I-beam inverts, so that it can be seen on dark backgrounds as well.
        if shape == CursorShape::IBeam {
            for (dy, row) in (0..).zip(art) {
                for (dx, _) in (0..).zip(row.bytes()).filter(|(_, c)| *c == b'X') {
                    let (px, py) = (x - hx + dx, y - hy + dy);
                    if self.clip.contains(px, py) {
                        self.pixels[(py * self.w + px) as usize] ^= 0xFFFFFF;
                    }
                }
            }
            return;
        }
        self.art(art, x - hx, y - hy, |c| match c {
            b'X' => Some(BLACK),
            b'.' => Some(WHITE),
            _ => None,
        });
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Arrow,
    IBeam,
    /// Precise pointing, for drawing.
    Cross,
    SizeWE,
    SizeNS,
    SizeNWSE,
    SizeNESW,
}

const ARROW: &[&str] = &[
    "X",
    "XX",
    "X.X",
    "X..X",
    "X...X",
    "X....X",
    "X.....X",
    "X......X",
    "X.......X",
    "X........X",
    "X.....XXXXX",
    "X..X..X",
    "X.X X..X",
    "XX  X..X",
    "X    X..X",
    "     X..X",
    "      X..X",
    "      X..X",
    "       XX",
];
const IBEAM: &[&str] = &[
    "XXX XXX", "   X", "   X", "   X", "   X", "   X", "   X", "   X", "   X", "   X", "   X",
    "   X", "   X", "   X", "XXX XXX",
];
const CROSS: &[&str] = &[
    "      ...",
    "      .X.",
    "      .X.",
    "      .X.",
    "      .X.",
    "      ...",
    "......   ......",
    ".XXXX.   .XXXX.",
    "......   ......",
    "      ...",
    "      .X.",
    "      .X.",
    "      .X.",
    "      .X.",
    "      ...",
];
const SIZE_WE: &[&str] = &[
    "    X       X    ",
    "   XX       XX   ",
    "  X.X       X.X  ",
    " X..XXXXXXXXX..X ",
    "X...............X",
    " X..XXXXXXXXX..X ",
    "  X.X       X.X  ",
    "   XX       XX   ",
    "    X       X    ",
];
const SIZE_NS: &[&str] = &[
    "    X",
    "   X.X",
    "  X...X",
    " X.....X",
    "XXXX.XXXX",
    "   X.X",
    "   X.X",
    "   X.X",
    "   X.X",
    "   X.X",
    "   X.X",
    "   X.X",
    "XXXX.XXXX",
    " X.....X",
    "  X...X",
    "   X.X",
    "    X",
];
const SIZE_NWSE: &[&str] = &[
    "XXXXXXX",
    "X.....X",
    "X....X",
    "X...X",
    "X..X.X",
    "X.X X.X",
    "XX   X.X   XX",
    "      X.X X.X",
    "       X.X..X",
    "        X...X",
    "       X....X",
    "      X.....X",
    "      XXXXXXX",
];
const SIZE_NESW: &[&str] = &[
    "      XXXXXXX",
    "      X.....X",
    "       X....X",
    "        X...X",
    "       X.X..X",
    "      X.X X.X",
    "XX   X.X   XX",
    "X.X X.X",
    "X..X.X",
    "X...X",
    "X....X",
    "X.....X",
    "XXXXXXX",
];

/// Width reserved for one icon and its caption (IconSpacing in WIN.INI).
pub const ICON_CELL_W: i32 = 75;
/// Icon plus up to two caption lines.
pub const ICON_CELL_H: i32 = 64;

/// Draws a 32x32 icon with its wrapped caption, centred at the top of an icon cell at (`x`, `y`).
/// `back` paints a box behind unselected captions, needed on top of wallpaper.
pub fn draw_captioned_icon(
    fb: &mut FrameBuffer,
    x: i32,
    y: i32,
    icon: &str,
    caption: &str,
    selected: bool,
    back: Option<(u32, u32)>,
) {
    fb.icon(icon, x + (ICON_CELL_W - 32) / 2, y);
    let font = Font::Sans;
    let mut lines = font.wrap(caption, ICON_CELL_W - 3);
    if lines.len() > 2 {
        lines.truncate(2);
        lines[1].push_str("...");
    }
    let lines: Vec<String> = lines.iter().map(|l| font.fit(l, ICON_CELL_W - 3)).collect();
    let w = lines.iter().map(|l| font.width(l)).max().unwrap_or(0) + 4;
    let top = y + 35;
    let box_ = Rect::new(x + (ICON_CELL_W - w) / 2, top, w, font.height() * lines.len() as i32 + 1);
    let fg = if selected {
        fb.fill(box_, NAVY);
        WHITE
    } else if let Some((bg, fg)) = back {
        fb.fill(box_, bg);
        fg
    } else {
        BLACK
    };
    for (i, line) in (0..).zip(&lines) {
        let lx = x + (ICON_CELL_W - font.width(line)) / 2;
        fb.text(font, lx, top + i * font.height(), line, fg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipped_text_matches_unclipped() {
        let mut full = FrameBuffer::new(100, 30);
        full.text(Font::System, 5, 5, "Clip me", 1);
        let mut part = FrameBuffer::new(100, 30);
        let clip = Rect::new(12, 9, 20, 6);
        part.clipped(clip, |fb| fb.text(Font::System, 5, 5, "Clip me", 1));
        for y in 0..30 {
            for x in 0..100 {
                let i = (y * 100 + x) as usize;
                let want = if clip.contains(x, y) { full.pixels[i] } else { 0 };
                assert_eq!(part.pixels[i], want);
            }
        }
    }

    #[test]
    fn wrap_and_fit() {
        let f = Font::Sans;
        assert_eq!(f.wrap("a\nb", 100), ["a", "b"]);
        assert!(f.wrap("one two three four five", 40).iter().all(|l| f.width(l) <= 40));
        assert!(f.width(&f.fit("a very long file name.txt", 50)) <= 50);
        assert_eq!(split_mnemonic("E&xit"), ("Exit".into(), Some(1)));
    }

    #[test]
    fn drawing_off_screen_is_harmless() {
        let mut fb = FrameBuffer::new(20, 20);
        let r = Rect::new(-50, -50, 10, 10);
        fb.fill(r, 1);
        fb.frame(r.offset(500, 500), 1);
        // The last row, right of the screen.
        fb.fill(Rect::new(50, 19, 10, 1), 1);
        fb.dither(r, 1, 2);
        fb.icon("notepad", -40, 100);
        fb.small_icon("notepad", -5, -5);
        fb.text(Font::Sans, 1000, -1000, "hi", 1);
        fb.cursor(CursorShape::Arrow, 19, 19);
        fb.clipped(r, |fb| fb.fill(SCREEN, 9));
        assert!(!fb.pixels.contains(&9));
    }
}
