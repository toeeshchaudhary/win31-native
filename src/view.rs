//! Presents the 640x480 screen in a window of any size with sharp, integer-scaled pixels.

use crate::gfx::{FrameBuffer, SCREEN_H, SCREEN_W};

pub struct Viewport {
    width: usize,
    height: usize,
    left: usize,
    top: usize,
    /// Size of the scaled screen within the window.
    w: usize,
    h: usize,
}

impl Viewport {
    /// Largest centred integer multiple that fits; windows below 640x480 shrink the screen.
    pub fn new(width: usize, height: usize) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let (sw, sh) = (SCREEN_W as usize, SCREEN_H as usize);
        let scale = (width / sw).min(height / sh);
        let (w, h) = if scale > 0 {
            (sw * scale, sh * scale)
        } else if width * sh <= height * sw {
            (width, (width * sh / sw).max(1))
        } else {
            ((height * sw / sh).max(1), height)
        };
        Self { width, height, left: (width - w) / 2, top: (height - h) / 2, w, h }
    }

    /// Window position to logical screen position, clamped to the screen.
    pub fn to_logical(&self, x: f32, y: f32) -> (i32, i32) {
        let map = |v: f32, origin: usize, size: usize, logical: i32| {
            let v = (v - origin as f32) * logical as f32 / size as f32;
            (v.floor() as i32).clamp(0, logical - 1)
        };
        (map(x, self.left, self.w, SCREEN_W), map(y, self.top, self.h, SCREEN_H))
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Scales the screen into `out`, which becomes exactly window sized.
    pub fn present(&self, fb: &FrameBuffer, out: &mut Vec<u32>) {
        let (sw, sh) = (SCREEN_W as usize, SCREEN_H as usize);
        out.clear();
        out.resize(self.width * self.height, 0);
        let mut last = None;
        for y in 0..self.h {
            let sy = y * sh / self.h;
            let start = (self.top + y) * self.width + self.left;
            if last == Some(sy) {
                out.copy_within(start - self.width..start - self.width + self.w, start);
                continue;
            }
            last = Some(sy);
            let src = &fb.pixels[sy * sw..(sy + 1) * sw];
            for (x, dst) in out[start..start + self.w].iter_mut().enumerate() {
                *dst = src[x * sw / self.w];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_scale_is_centred_and_exact() {
        let v = Viewport::new(1300, 1000);
        assert_eq!((v.w, v.h, v.left, v.top), (1280, 960, 10, 20));
        assert_eq!(v.to_logical(10.0, 20.0), (0, 0));
        assert_eq!(v.to_logical(12.0, 21.9), (1, 0));
        assert_eq!(v.to_logical(9999.0, -50.0), (639, 0));
        let mut fb = FrameBuffer::new(SCREEN_W, SCREEN_H);
        fb.pixel(1, 1, 7);
        let mut out = Vec::new();
        v.present(&fb, &mut out);
        assert_eq!(out.iter().filter(|p| **p == 7).count(), 4);
        assert_eq!(out[22 * 1300 + 12], 7);
    }

    #[test]
    fn odd_sizes_do_not_panic() {
        let fb = FrameBuffer::new(SCREEN_W, SCREEN_H);
        let mut out = Vec::new();
        for (w, h) in [(0, 0), (1, 1), (1, 900), (900, 1), (639, 480), (641, 479), (3000, 481)] {
            let v = Viewport::new(w, h);
            v.present(&fb, &mut out);
            assert_eq!(out.len(), v.width * v.height);
            v.to_logical(5.0, 5.0);
        }
    }
}
