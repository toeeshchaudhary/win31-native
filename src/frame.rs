//! Window frames, shared by top-level windows and Program Manager's group windows.

use crate::gfx::{CursorShape, Font, FrameBuffer, Rect, color::*};

pub const TITLE_H: i32 = 16;
/// Sizing border: black line, two grey pixels, black line.
const SIZING_BORDER: i32 = 4;
/// Width of a title bar button plus its separating line.
const BOX_W: i32 = TITLE_H + 1;
/// Length of the corner zones that size in both directions.
const CORNER: i32 = SIZING_BORDER + TITLE_H;

#[derive(Clone, Copy, Debug)]
pub struct FrameStyle {
    pub active: bool,
    pub sizable: bool,
    pub maximized: bool,
    pub icon: &'static str,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameHit {
    ControlBox,
    Minimize,
    Maximize,
    Title,
    Border(Edges),
    /// Menu bar or client area.
    Inside,
}

impl FrameStyle {
    fn border(&self) -> i32 {
        match (self.maximized, self.sizable) {
            (true, _) => 0,
            (false, true) => SIZING_BORDER,
            (false, false) => 1,
        }
    }

    fn title(&self, r: Rect) -> Rect {
        let b = self.border();
        Rect::new(r.x + b, r.y + b, r.w - 2 * b, TITLE_H)
    }

    /// Area below the title bar.
    pub fn inside(&self, r: Rect) -> Rect {
        let t = self.title(r);
        Rect::new(t.x, t.bottom() + 1, t.w, r.bottom() - self.border() - t.bottom() - 1)
    }

    /// Outer size for a given inside size.
    pub fn outer_size(&self, w: i32, h: i32) -> (i32, i32) {
        let b = self.border();
        (w + 2 * b, h + 2 * b + TITLE_H + 1)
    }

    fn boxes(&self, r: Rect) -> [(FrameHit, Rect); 3] {
        let t = self.title(r);
        let at = |x| Rect::new(x, t.y, TITLE_H, TITLE_H);
        let max = t.right() - TITLE_H;
        // Fixed-size windows have no maximize box, so minimize takes its place.
        let (min, max) = if self.sizable { (max - BOX_W, max) } else { (max, i32::MIN / 2) };
        [
            (FrameHit::ControlBox, at(t.x)),
            (FrameHit::Minimize, at(min)),
            (FrameHit::Maximize, at(max)),
        ]
    }

    pub fn control_box(&self, r: Rect) -> Rect {
        self.boxes(r)[0].1
    }

    /// What is at (`x`, `y`), or None if that is outside the window.
    pub fn hit(&self, r: Rect, x: i32, y: i32) -> Option<FrameHit> {
        if !r.contains(x, y) {
            return None;
        }
        if let Some((hit, _)) = self.boxes(r).iter().find(|(_, b)| b.contains(x, y)) {
            return Some(*hit);
        }
        if self.title(r).contains(x, y) {
            return Some(FrameHit::Title);
        }
        if !self.maximized && self.sizable && !r.inset(SIZING_BORDER).contains(x, y) {
            let (dx, dy) = (x - r.x, y - r.y);
            let (left, right) = (dx < SIZING_BORDER, dx >= r.w - SIZING_BORDER);
            let (top, bottom) = (dy < SIZING_BORDER, dy >= r.h - SIZING_BORDER);
            return Some(FrameHit::Border(Edges {
                left: left || (top || bottom) && dx < CORNER,
                right: right || (top || bottom) && dx >= r.w - CORNER,
                top: top || (left || right) && dy < CORNER,
                bottom: bottom || (left || right) && dy >= r.h - CORNER,
            }));
        }
        Some(FrameHit::Inside)
    }

    /// Draws everything but the inside. `pressed` is the title bar button held down.
    pub fn draw(&self, fb: &mut FrameBuffer, r: Rect, title: &str, pressed: Option<FrameHit>) {
        let t = self.title(r);
        if !self.maximized {
            fb.frame(r, BLACK);
            if self.sizable {
                for i in 1..SIZING_BORDER - 1 {
                    fb.frame(r.inset(i), FACE);
                }
                fb.frame(r.inset(SIZING_BORDER - 1), BLACK);
                // Notches marking the corner zones.
                for x in [r.x + CORNER, r.right() - CORNER - 1] {
                    fb.vline(x, r.y, SIZING_BORDER, BLACK);
                    fb.vline(x, r.bottom() - SIZING_BORDER, SIZING_BORDER, BLACK);
                }
                for y in [r.y + CORNER, r.bottom() - CORNER - 1] {
                    fb.hline(r.x, y, SIZING_BORDER, BLACK);
                    fb.hline(r.right() - SIZING_BORDER, y, SIZING_BORDER, BLACK);
                }
            }
        }
        let (back, fore) = if self.active { (NAVY, WHITE) } else { (WHITE, BLACK) };
        fb.fill(t, back);
        fb.hline(t.x, t.bottom(), t.w, BLACK);

        let boxes = self.boxes(r);
        fb.clipped(t, |fb| {
            let icon_x = boxes[0].1.right() + 2;
            fb.small_icon(self.icon, icon_x, t.y);
            let room = Rect::new(icon_x + 18, t.y, boxes[1].1.x - 3 - (icon_x + 18), TITLE_H);
            let text = Font::System.fit(title, room.w);
            // Centred on the whole bar when it fits there, like the original.
            let w = Font::System.width(&text);
            let x = (t.x + (t.w - w) / 2).clamp(room.x, (room.right() - w).max(room.x));
            fb.text(Font::System, x, t.y, &text, fore);
        });
        self.draw_boxes(fb, &boxes, pressed);
    }

    fn draw_boxes(
        &self,
        fb: &mut FrameBuffer,
        boxes: &[(FrameHit, Rect); 3],
        pressed: Option<FrameHit>,
    ) {
        let control = boxes[0].1;
        let down = pressed == Some(FrameHit::ControlBox);
        fb.fill(control, if down { SHADOW } else { FACE });
        fb.vline(control.right(), control.y, control.h, BLACK);
        let bar = Rect::new(control.x + 2, control.y + 6, 11, 3);
        fb.fill(bar.offset(1, 1), SHADOW);
        fb.fill(bar, WHITE);
        fb.frame(bar, BLACK);

        for (hit, b) in &boxes[1..] {
            let down = pressed == Some(*hit);
            fb.vline(b.x - 1, b.y, b.h, BLACK);
            fb.fill(*b, FACE);
            if down {
                fb.hline(b.x, b.y, b.w, SHADOW);
                fb.vline(b.x, b.y, b.h, SHADOW);
            } else {
                fb.bevel(*b, true, 1);
            }
            let (cx, cy) = (b.x + 8 + i32::from(down), b.y + 8 + i32::from(down));
            let mut up = |y| (0..4).for_each(|i| fb.hline(cx - i, y + i, i * 2 + 1, BLACK));
            match (hit, self.maximized) {
                (FrameHit::Maximize, false) => up(cy - 2),
                (FrameHit::Maximize, true) => {
                    up(cy - 5);
                    (0..4).for_each(|i| fb.hline(cx - 3 + i, cy + 1 + i, 7 - i * 2, BLACK));
                }
                _ => (0..4).for_each(|i| fb.hline(cx - 3 + i, cy - 2 + i, 7 - i * 2, BLACK)),
            }
        }
    }
}

pub fn edge_cursor(e: Edges) -> CursorShape {
    match (e.left || e.right, e.top || e.bottom) {
        (true, true) if e.left == e.top => CursorShape::SizeNWSE,
        (true, true) => CursorShape::SizeNESW,
        (true, false) => CursorShape::SizeWE,
        _ => CursorShape::SizeNS,
    }
}

/// A move or resize in progress; the window follows only when it ends.
#[derive(Clone, Copy, Debug)]
pub struct FrameDrag {
    edges: Option<Edges>,
    start: (i32, i32),
    original: Rect,
    pub current: Rect,
}

impl FrameDrag {
    /// `edges` is None to move the window.
    pub fn new(edges: Option<Edges>, x: i32, y: i32, rect: Rect) -> Self {
        Self { edges, start: (x, y), original: rect, current: rect }
    }

    pub fn moved(&self) -> bool {
        self.current != self.original
    }

    /// Follows the mouse, keeping at least `min` size and the title bar reachable in `area`.
    pub fn update(&mut self, x: i32, y: i32, min: (i32, i32), area: Rect) {
        let (dx, dy) = (x - self.start.0, y - self.start.1);
        let o = self.original;
        let Some(e) = self.edges else {
            self.current = keep_reachable(o.offset(dx, dy), area);
            return;
        };
        let mut r = o;
        if e.left {
            r.x = (o.x + dx).min(o.right() - min.0);
            r.w = o.right() - r.x;
        } else if e.right {
            r.w = (o.w + dx).max(min.0);
        }
        if e.top {
            r.y = (o.y + dy).max(area.y.min(o.y)).min(o.bottom() - min.1);
            r.h = o.bottom() - r.y;
        } else if e.bottom {
            r.h = (o.h + dy).max(min.1);
        }
        self.current = r;
    }
}

/// Moves `r` so that part of its title bar stays inside `area`.
pub fn keep_reachable(r: Rect, area: Rect) -> Rect {
    const GRIP: i32 = 48;
    let x = r.x.min(area.right() - GRIP).max(area.x + GRIP - r.w);
    let y = r.y.min(area.bottom() - TITLE_H - SIZING_BORDER).max(area.y);
    Rect::new(x, y, r.w, r.h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STYLE: FrameStyle =
        FrameStyle { active: true, sizable: true, maximized: false, icon: "notepad" };
    const R: Rect = Rect::new(10, 10, 200, 100);

    #[test]
    fn hit_testing() {
        let hit = |x, y| STYLE.hit(R, x, y);
        assert_eq!(hit(9, 10), None);
        assert_eq!(hit(15, 15), Some(FrameHit::ControlBox));
        assert_eq!(hit(100, 15), Some(FrameHit::Title));
        assert_eq!(hit(200, 15), Some(FrameHit::Maximize));
        assert_eq!(hit(182, 15), Some(FrameHit::Minimize));
        assert_eq!(hit(100, 60), Some(FrameHit::Inside));
        let corner = Edges { right: true, bottom: true, ..Edges::default() };
        assert_eq!(hit(209, 109), Some(FrameHit::Border(corner)));
        let fixed = FrameStyle { sizable: false, ..STYLE };
        assert_eq!(fixed.hit(R, 200, 15), Some(FrameHit::Minimize));
        let (w, h) = STYLE.outer_size(50, 40);
        let inside = STYLE.inside(Rect::new(0, 0, w, h));
        assert_eq!((inside.w, inside.h), (50, 40));
    }

    #[test]
    fn drags_are_limited() {
        let area = Rect::new(0, 0, 640, 480);
        let mut d = FrameDrag::new(None, 50, 15, R);
        d.update(5000, -5000, (80, 40), area);
        assert_eq!((d.current.x, d.current.y), (592, 0));
        let edges = Edges { left: true, bottom: true, ..Edges::default() };
        let mut d = FrameDrag::new(Some(edges), 10, 110, R);
        d.update(500, 0, (80, 40), area);
        assert_eq!(d.current, Rect::new(130, 10, 80, 40));
    }
}
