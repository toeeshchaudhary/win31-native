//! Original Windows 3.1 bitmap fonts (built by `scripts/extract_assets.py`).
#![allow(dead_code)] // library-style module; not every binary uses every accessor

use std::sync::LazyLock;

/// "System" 10pt, 16px high: title bars, menus and dialogs. Already bold by design.
pub static SYSTEM_FONT: LazyLock<BitmapFont> =
    LazyLock::new(|| BitmapFont::load(include_bytes!("../assets/font_system.bin")));

/// "MS Sans Serif" 8pt, 13px high: icon titles and small controls.
pub static SANS_FONT: LazyLock<BitmapFont> =
    LazyLock::new(|| BitmapFont::load(include_bytes!("../assets/font_sans.bin")));

pub struct BitmapFont {
    height: usize,
    ascent: i32,
    first: u8,
    default: u8,
    widths: &'static [u8],
    /// `height` little-endian u16 rows per glyph, bit 15 leftmost.
    rows: &'static [u8],
}

impl BitmapFont {
    fn load(data: &'static [u8]) -> Self {
        assert_eq!(&data[..4], b"W31F", "corrupt font; rerun extract_assets.py");
        let (height, first, last) = (usize::from(data[4]), data[6], data[7]);
        let glyphs = usize::from(last - first) + 1;
        let (widths, rows) = data[9..].split_at(glyphs);
        assert_eq!(rows.len(), glyphs * height * 2, "corrupt font; rerun extract_assets.py");
        Self { height, ascent: i32::from(data[5]), first, default: data[8], widths, rows }
    }

    /// Height of a text line in pixels.
    pub fn line_height(&self) -> i32 {
        self.height as i32
    }

    /// Distance from the top of the line to the baseline.
    pub fn ascent(&self) -> i32 {
        self.ascent
    }

    /// Advance width of `text`. Synthetic bold widens every character by 1px, as GDI does.
    pub fn text_width(&self, text: &str, bold: bool) -> i32 {
        text.chars().map(|c| self.advance(self.glyph(c), bold) as i32).sum()
    }

    /// Draws `text` with the top-left corner of its line at (`x`, `y`), clipped to the
    /// framebuffer. Only glyph pixels are written; the background is left alone.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        fb: &mut [u32],
        fb_w: usize,
        fb_h: usize,
        x: i32,
        y: i32,
        text: &str,
        color: u32,
        bold: bool,
    ) {
        // i64 so that no caller-supplied i32 position can overflow.
        let (w, h) = (fb_w as i64, fb_h as i64);
        let mut pen = i64::from(x);
        for c in text.chars() {
            if pen >= w {
                break;
            }
            let glyph = self.glyph(c);
            let start = glyph * self.height * 2;
            let rows = &self.rows[start..start + self.height * 2];
            for (py, row) in (i64::from(y)..).zip(rows.as_chunks::<2>().0) {
                if py < 0 || py >= h {
                    continue;
                }
                // Bit 31 is the leftmost pixel; bold strikes again one pixel right.
                let mut bits = u32::from(u16::from_le_bytes(*row)) << 16;
                if bold {
                    bits |= bits >> 1;
                }
                while bits != 0 {
                    let col = bits.leading_zeros();
                    bits &= !(1 << (31 - col));
                    let px = pen + i64::from(col);
                    if (0..w).contains(&px)
                        && let Some(pixel) = fb.get_mut((py * w + px) as usize)
                    {
                        *pixel = color;
                    }
                }
            }
            pen += self.advance(glyph, bold);
        }
    }

    fn advance(&self, glyph: usize, bold: bool) -> i64 {
        i64::from(self.widths[glyph]) + i64::from(bold)
    }

    /// Glyph index for `c`, falling back to the font's own default character.
    fn glyph(&self, c: char) -> usize {
        ansi_code(c)
            .and_then(|code| code.checked_sub(self.first))
            .map(usize::from)
            .filter(|&i| i < self.widths.len())
            .unwrap_or(usize::from(self.default - self.first))
    }
}

/// A byte of the Windows 3.1 ANSI character set in Unicode. Bytes without a character of their
/// own keep their value, so that they survive [`to_ansi`].
pub fn from_ansi(code: u8) -> char {
    match code {
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201c}',
        0x94 => '\u{201d}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        _ => char::from(code),
    }
}

/// Text in the ANSI character set, or None if it has characters that are not in it.
pub fn to_ansi(text: &str) -> Option<Vec<u8>> {
    let byte = |c: char| ansi_code(c).or_else(|| u8::try_from(u32::from(c)).ok());
    text.chars().map(byte).collect()
}

/// Unicode to the Windows 3.1 ANSI character set.
fn ansi_code(c: char) -> Option<u8> {
    Some(match c {
        ' '..='~' | '\u{a0}'..='\u{ff}' => c as u8,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201c}' => 0x93,
        '\u{201d}' => 0x94,
        '\u{2022}' => 0x95,
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_round_trip() {
        let all: Vec<u8> = (0..=255).collect();
        let text: String = all.iter().map(|b| from_ansi(*b)).collect();
        assert_eq!(to_ansi(&text), Some(all));
        assert_eq!(to_ansi("\u{416}"), None);
    }

    #[test]
    fn metrics() {
        assert_eq!((SYSTEM_FONT.line_height(), SYSTEM_FONT.ascent()), (16, 13));
        assert_eq!((SANS_FONT.line_height(), SANS_FONT.ascent()), (13, 11));
        for font in [&*SYSTEM_FONT, &*SANS_FONT] {
            assert_eq!(font.text_width("", false), 0);
            assert_eq!(font.text_width("abc", true), font.text_width("abc", false) + 3);
        }
    }

    #[test]
    fn every_ascii_glyph_has_ink_inside_its_advance() {
        for font in [&*SYSTEM_FONT, &*SANS_FONT] {
            for c in '!'..='~' {
                for bold in [false, true] {
                    let mut fb = vec![0; 32 * 16];
                    let s = c.to_string();
                    font.draw(&mut fb, 32, 16, 0, 0, &s, 1, bold);
                    let width = font.text_width(&s, bold) as usize;
                    assert!(fb.contains(&1), "{c:?} is blank");
                    assert!(fb.chunks(32).all(|r| r[width..].iter().all(|&p| p == 0)), "{c:?}");
                }
            }
        }
    }

    #[test]
    fn clipping_matches_unclipped_rendering() {
        let text = "Windows 3.1";
        let mut big = vec![0; 200 * 60];
        SYSTEM_FONT.draw(&mut big, 200, 60, 50, 20, text, 1, true);
        // A 20x8 window placed at each offset over the same text.
        for oy in 0..52 {
            for ox in 0..180 {
                let mut win = vec![0; 20 * 8];
                SYSTEM_FONT.draw(&mut win, 20, 8, 50 - ox, 20 - oy, text, 1, true);
                for (row, got) in win.chunks(20).enumerate() {
                    let at = (oy as usize + row) * 200 + ox as usize;
                    assert_eq!(got, &big[at..at + 20], "offset {ox},{oy}");
                }
            }
        }
        for p in [i32::MIN, i32::MAX] {
            let mut win = vec![0; 20 * 8];
            SYSTEM_FONT.draw(&mut win, 20, 8, p, p, text, 1, true);
            assert!(win.iter().all(|&v| v == 0));
        }
        SYSTEM_FONT.draw(&mut [], 0, 0, 0, 0, text, 1, false);
    }
}
