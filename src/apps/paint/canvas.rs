//! The picture being painted and the drawing operations on it.

use crate::gfx::Rect;

/// The mark left at each point of a stroke.
#[derive(Clone, Copy, Debug)]
pub enum Dab {
    Square(i32),
    Round(i32),
}

#[derive(Clone)]
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    /// Row by row, `0xRRGGBB`.
    pub pixels: Vec<u32>,
}

impl Canvas {
    pub fn new(w: i32, h: i32, color: u32) -> Self {
        Self { w, h, pixels: vec![color; (w * h) as usize] }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        Rect::new(0, 0, self.w, self.h).contains(x, y).then(|| (y * self.w + x) as usize)
    }

    pub fn get(&self, x: i32, y: i32) -> Option<u32> {
        self.index(x, y).map(|i| self.pixels[i])
    }

    fn set(&mut self, x: i32, y: i32, color: u32) {
        if let Some(i) = self.index(x, y) {
            self.pixels[i] = color;
        }
    }

    pub fn dab(&mut self, x: i32, y: i32, dab: Dab, color: u32) {
        let (size, round) = match dab {
            Dab::Square(n) => (n, false),
            Dab::Round(n) => (n, true),
        };
        for dy in 0..size {
            for dx in 0..size {
                // Distance from the centre in half pixels.
                let (cx, cy) = (2 * dx + 1 - size, 2 * dy + 1 - size);
                if !round || cx * cx + cy * cy <= size * size {
                    self.set(x - size / 2 + dx, y - size / 2 + dy, color);
                }
            }
        }
    }

    /// Straight stroke between two points, both included.
    pub fn line(&mut self, from: (i32, i32), to: (i32, i32), dab: Dab, color: u32) {
        let (dx, dy) = ((to.0 - from.0).abs(), -(to.1 - from.1).abs());
        let (sx, sy) = ((to.0 - from.0).signum(), (to.1 - from.1).signum());
        let (mut x, mut y, mut error) = (from.0, from.1, dx + dy);
        loop {
            self.dab(x, y, dab, color);
            if (x, y) == to {
                return;
            }
            let twice = 2 * error;
            if twice >= dy {
                error += dy;
                x += sx;
            }
            if twice <= dx {
                error += dx;
                y += sy;
            }
        }
    }

    /// Rectangle with corners `a` and `b`; filled if `width` is None.
    pub fn rectangle(&mut self, a: (i32, i32), b: (i32, i32), width: Option<i32>, color: u32) {
        let r = spanning(a, b);
        let inner = width.map(|w| r.inset(w));
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                if !inner.is_some_and(|i| i.contains(x, y)) {
                    self.set(x, y, color);
                }
            }
        }
    }

    /// Ellipse inside the rectangle with corners `a` and `b`; filled if `width` is None.
    pub fn ellipse(&mut self, a: (i32, i32), b: (i32, i32), width: Option<i32>, color: u32) {
        let r = spanning(a, b);
        // Doubled coordinates keep the centre an integer.
        let inside = |r: Rect, x: i32, y: i32| {
            let (cx, cy) = (2 * x + 1 - 2 * r.x - r.w, 2 * y + 1 - 2 * r.y - r.h);
            let (w, h) = (f64::from(r.w), f64::from(r.h));
            r.w > 0 && r.h > 0 && (f64::from(cx) / w).powi(2) + (f64::from(cy) / h).powi(2) <= 1.0
        };
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                if !inside(r, x, y) {
                    continue;
                }
                let on_edge = || {
                    [(1, 0), (-1, 0), (0, 1), (0, -1)]
                        .iter()
                        .any(|(dx, dy)| !inside(r, x + dx, y + dy))
                };
                if width.is_none_or(|w| !inside(r.inset(w), x, y) || on_edge()) {
                    self.set(x, y, color);
                }
            }
        }
    }

    /// Recolours the connected area of one colour around a point.
    pub fn fill(&mut self, x: i32, y: i32, color: u32) {
        let Some(old) = self.get(x, y).filter(|old| *old != color) else {
            return;
        };
        let mut todo = vec![(x, y)];
        while let Some((x, y)) = todo.pop() {
            if self.get(x, y) != Some(old) {
                continue;
            }
            let (mut left, mut right) = (x, x);
            while self.get(left - 1, y) == Some(old) {
                left -= 1;
            }
            while self.get(right + 1, y) == Some(old) {
                right += 1;
            }
            for x in left..=right {
                self.set(x, y, color);
            }
            // One starting point for each run in the rows above and below.
            for y in [y - 1, y + 1] {
                for x in left..=right {
                    let same = self.get(x, y) == Some(old);
                    if same && (x == left || self.get(x - 1, y) != Some(old)) {
                        todo.push((x, y));
                    }
                }
            }
        }
    }
}

/// The rectangle with two opposite corner pixels.
fn spanning(a: (i32, i32), b: (i32, i32)) -> Rect {
    let (dx, dy) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
    Rect::new(a.0.min(b.0), a.1.min(b.1), dx + 1, dy + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(c: &Canvas) -> Vec<String> {
        let dot = |p: &u32| if *p == 0 { '.' } else { '#' };
        c.pixels.chunks(c.w as usize).map(|r| r.iter().map(dot).collect()).collect()
    }

    fn blank() -> Canvas {
        Canvas::new(7, 5, 0)
    }

    #[test]
    fn lines_and_dabs() {
        let mut c = blank();
        c.line((6, 0), (0, 3), Dab::Square(1), 1);
        assert_eq!(show(&c), ["......#", "....##.", "..##...", "##.....", "......."]);
        let mut c = blank();
        c.dab(3, 2, Dab::Round(4), 1);
        assert_eq!(show(&c), ["..##...", ".####..", ".####..", "..##...", "......."]);
        c.line((-20, -20), (40, 40), Dab::Square(3), 1); // off the canvas
    }

    #[test]
    fn shapes() {
        let mut c = blank();
        c.rectangle((5, 4), (1, 1), Some(1), 1);
        assert_eq!(show(&c), [".......", ".#####.", ".#...#.", ".#...#.", ".#####."]);
        c.rectangle((1, 1), (5, 4), None, 1);
        assert_eq!(show(&c)[2], ".#####.");
        let mut c = blank();
        c.ellipse((0, 0), (6, 4), Some(1), 1);
        assert_eq!(show(&c), [".#####.", "##...##", "#.....#", "##...##", ".#####."]);
        c.ellipse((0, 0), (0, 0), Some(5), 1);
        assert_eq!(c.get(0, 0), Some(1));
    }

    #[test]
    fn fill_stays_inside_outlines() {
        let mut c = blank();
        c.rectangle((1, 0), (5, 4), Some(1), 1);
        c.fill(3, 2, 2);
        assert_eq!(c.pixels.iter().filter(|p| **p == 2).count(), 9);
        assert_eq!((c.get(0, 0), c.get(6, 4)), (Some(0), Some(0)));
        c.fill(3, 2, 2); // same colour: must not loop
        c.fill(-1, 9, 3);
        // An outline of any size encloses its fill completely.
        for (w, h) in [(9, 9), (30, 12), (61, 40), (5, 50)] {
            let mut c = Canvas::new(w + 2, h + 2, 0);
            c.ellipse((1, 1), (w, h), Some(1), 1);
            c.fill(w / 2 + 1, h / 2 + 1, 2);
            assert_eq!(c.get(0, 0), Some(0), "{w}x{h}");
        }
    }
}
