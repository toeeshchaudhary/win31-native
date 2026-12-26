//! Pictures of playing cards.

use std::sync::LazyLock;

use super::game::Card;
use crate::gfx::{Font, FrameBuffer, Rect, color::*};

pub const CARD_W: i32 = 71;
pub const CARD_H: i32 = 96;

const RED: u32 = 0xE00000;
const BLUE: u32 = 0x0000A8;

/// Clubs, diamonds, hearts and spades, 9x9.
const SUITS: [[&str; 9]; 4] = [
    [
        "...XXX...",
        "..XXXXX..",
        "..XXXXX..",
        ".XXXXXXX.",
        "XXXXXXXXX",
        "XXXXXXXXX",
        ".XX.X.XX.",
        "....X....",
        "...XXX...",
    ],
    [
        "....X....",
        "...XXX...",
        "..XXXXX..",
        ".XXXXXXX.",
        "XXXXXXXXX",
        ".XXXXXXX.",
        "..XXXXX..",
        "...XXX...",
        "....X....",
    ],
    [
        ".XX...XX.",
        "XXXX.XXXX",
        "XXXXXXXXX",
        "XXXXXXXXX",
        "XXXXXXXXX",
        ".XXXXXXX.",
        "..XXXXX..",
        "...XXX...",
        "....X....",
    ],
    [
        "....X....",
        "...XXX...",
        "..XXXXX..",
        ".XXXXXXX.",
        "XXXXXXXXX",
        "XXXXXXXXX",
        ".XX.X.XX.",
        "....X....",
        "...XXX...",
    ],
];

/// Column (0 to 2) and height (0 to 12) of each suit symbol on the number cards.
const PIPS: [&[(i32, i32)]; 10] = [
    &[(1, 6)],
    &[(1, 0), (1, 12)],
    &[(1, 0), (1, 6), (1, 12)],
    &[(0, 0), (2, 0), (0, 12), (2, 12)],
    &[(0, 0), (2, 0), (1, 6), (0, 12), (2, 12)],
    &[(0, 0), (2, 0), (0, 6), (2, 6), (0, 12), (2, 12)],
    &[(0, 0), (2, 0), (1, 3), (0, 6), (2, 6), (0, 12), (2, 12)],
    &[(0, 0), (2, 0), (1, 3), (0, 6), (2, 6), (1, 9), (0, 12), (2, 12)],
    &[(0, 0), (2, 0), (0, 4), (2, 4), (1, 6), (0, 8), (2, 8), (0, 12), (2, 12)],
    &[(0, 0), (2, 0), (1, 2), (0, 4), (2, 4), (0, 8), (2, 8), (1, 10), (0, 12), (2, 12)],
];

/// The letters J, Q and K at three times their size, as lit pixels.
static LETTERS: LazyLock<[Vec<(i32, i32)>; 3]> = LazyLock::new(|| {
    ["J", "Q", "K"].map(|letter| {
        let (w, h) = (Font::System.width(letter), Font::System.height());
        let mut fb = FrameBuffer::new(w, h);
        fb.text(Font::System, 0, 0, letter, 1);
        let lit = (0..).zip(&fb.pixels).filter(|(_, p)| **p == 1);
        lit.map(|(i, _)| (i % w, i / w)).collect()
    })
});

fn draw_suit(fb: &mut FrameBuffer, suit: u8, x: i32, y: i32, color: u32, flipped: bool) {
    let mut art = SUITS[usize::from(suit)];
    if flipped {
        art.reverse();
    }
    fb.art(&art, x, y, |c| (c == b'X').then_some(color));
}

/// White card with rounded corners and a black outline.
fn draw_blank(fb: &mut FrameBuffer, x: i32, y: i32) {
    let (w, h) = (CARD_W, CARD_H);
    fb.fill(Rect::new(x + 1, y + 1, w - 2, h - 2), WHITE);
    fb.hline(x + 2, y, w - 4, BLACK);
    fb.hline(x + 2, y + h - 1, w - 4, BLACK);
    fb.vline(x, y + 2, h - 4, BLACK);
    fb.vline(x + w - 1, y + 2, h - 4, BLACK);
    for (cx, cy) in [(1, 1), (w - 2, 1), (1, h - 2), (w - 2, h - 2)] {
        fb.pixel(x + cx, y + cy, BLACK);
    }
}

fn draw_back(fb: &mut FrameBuffer, x: i32, y: i32) {
    draw_blank(fb, x, y);
    let r = Rect::new(x + 4, y + 4, CARD_W - 8, CARD_H - 8);
    for py in 0..r.h {
        for px in 0..r.w {
            // Diagonal weave with a dot in each lozenge.
            let (a, b) = ((px + py) % 8, (px - py).rem_euclid(8));
            let light = a == 0 || b == 0 || (a == 4 && b == 4);
            fb.pixel(r.x + px, r.y + py, if light { 0x00C0FF } else { BLUE });
        }
    }
    fb.frame(r, BLUE);
}

/// A card at (`x`, `y`), outlined in blue if selected.
pub fn draw_card(fb: &mut FrameBuffer, card: Card, x: i32, y: i32, selected: bool) {
    if !card.up {
        return draw_back(fb, x, y);
    }
    draw_blank(fb, x, y);
    let color = if card.is_red() { RED } else { BLACK };
    let rank = match card.rank {
        1 => "A".to_string(),
        11 => "J".into(),
        12 => "Q".into(),
        13 => "K".into(),
        n => n.to_string(),
    };
    // Rank and suit side by side, so that both show when cards overlap.
    let font = Font::Sans;
    let w = font.width(&rank);
    fb.text(font, x + 4, y + 2, &rank, color);
    draw_suit(fb, card.suit, x + w + 5, y + 4, color, false);
    let bottom = y + CARD_H - 15;
    fb.text(font, x + CARD_W - 4 - w, bottom, &rank, color);
    draw_suit(fb, card.suit, x + CARD_W - w - 15, bottom + 2, color, true);

    if let Some(pips) = PIPS.get(usize::from(card.rank) - 1) {
        for (col, height) in *pips {
            let (px, py) = (x + 15 + col * 16, y + 18 + height * 51 / 12);
            draw_suit(fb, card.suit, px, py, color, *height > 6);
        }
    } else {
        let panel = Rect::new(x + 14, y + 18, CARD_W - 28, CARD_H - 36);
        fb.fill(panel, 0xFFFFC0);
        fb.frame(panel, BLUE);
        let letter = &LETTERS[usize::from(card.rank) - 11];
        let right = letter.iter().map(|p| p.0).max().unwrap_or(0) + 1;
        let left = panel.x + (panel.w - 3 * right) / 2;
        for (dx, dy) in letter {
            fb.fill(Rect::new(left + dx * 3, panel.y + 6 + dy * 3, 3, 3), color);
        }
        draw_suit(fb, card.suit, panel.x + 3, panel.y + 3, color, false);
        draw_suit(fb, card.suit, panel.right() - 12, panel.bottom() - 12, color, true);
    }
    if selected {
        let r = Rect::new(x, y, CARD_W, CARD_H);
        for i in 0..3 {
            fb.frame(r.inset(i), 0x0000FF);
        }
    }
}

/// Outline marking the place of an empty pile.
pub fn draw_empty(fb: &mut FrameBuffer, x: i32, y: i32, circle: bool) {
    const DARK: u32 = 0x004000;
    const LIGHT: u32 = 0x00FF00;
    let r = Rect::new(x, y, CARD_W, CARD_H);
    fb.frame(r, DARK);
    if circle {
        let c = r.centered(36, 36);
        for y in 0..c.h {
            for x in 0..c.w {
                let (dx, dy) = (2 * x + 1 - c.w, 2 * y + 1 - c.h);
                if (30 * 30..36 * 36).contains(&(dx * dx + dy * dy)) {
                    fb.pixel(c.x + x, c.y + y, LIGHT);
                }
            }
        }
    }
}
