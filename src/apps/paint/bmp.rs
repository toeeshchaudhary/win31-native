//! Reading and writing Windows bitmap files.

use super::canvas::Canvas;

/// Larger pictures are refused rather than exhausting memory.
const MAX_SIDE: usize = 4096;
const MAX_PIXELS: usize = 4 * 1024 * 1024;

const FILE_HEADER: usize = 14;
const INFO_HEADER: usize = 40;

fn u16_at(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_le_bytes(bytes.try_into().ok()?)))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// Bytes per row, padded to a multiple of four.
fn stride(width: usize, bits: usize) -> usize {
    (width * bits).div_ceil(32) * 4
}

/// Decodes an uncompressed bitmap of 1, 4, 8, 24 or 32 bits per pixel.
pub fn decode(data: &[u8]) -> Result<Canvas, &'static str> {
    const DAMAGED: &str = "This is not a valid bitmap file, or it is damaged.";
    if !data.starts_with(b"BM") {
        return Err(DAMAGED);
    }
    let u32_of = |at| u32_at(data, at).ok_or(DAMAGED);
    let u16_of = |at| u16_at(data, at).ok_or(DAMAGED);
    let pixels_at = u32_of(10)? as usize;
    let header = u32_of(14)? as usize;
    // OS/2 bitmaps have a short header and three-byte palette entries.
    let (width, height, bits, compression, used, entry) = match header {
        12 => (u16_of(18)? as i32, u16_of(20)? as i32, u16_of(24)?, 0, 0, 3),
        40..=256 => {
            let (w, h) = (u32_of(18)? as i32, u32_of(22)? as i32);
            (w, h, u16_of(28)?, u32_of(30)?, u32_of(46)? as usize, 4)
        }
        _ => return Err(DAMAGED),
    };
    let top_down = height < 0;
    let (w, h) = (usize::try_from(width), height.unsigned_abs() as usize);
    let w = w.map_err(|_| DAMAGED)?;
    if w == 0 || h == 0 {
        return Err(DAMAGED);
    }
    if compression != 0 {
        return Err("Compressed bitmaps are not supported.");
    }
    if w > MAX_SIDE || h > MAX_SIDE || w * h > MAX_PIXELS {
        return Err("The picture is too large.");
    }

    let palette: Vec<u32> = match bits {
        1 | 4 | 8 => {
            let count = if used == 0 { 1 << bits } else { used.min(1 << bits) };
            let start = FILE_HEADER + header;
            let bytes = data.get(start..start + count * entry).ok_or(DAMAGED)?;
            bytes.chunks_exact(entry).map(bgr).collect()
        }
        24 | 32 => Vec::new(),
        _ => return Err("This kind of bitmap is not supported."),
    };
    let stride = stride(w, bits);
    let end = pixels_at.checked_add(stride * h).ok_or(DAMAGED)?;
    let rows = data.get(pixels_at..end).ok_or(DAMAGED)?;

    let mut canvas = Canvas::new(w as i32, h as i32, 0);
    for (y, row) in rows.chunks_exact(stride).enumerate() {
        let y = if top_down { y } else { h - 1 - y };
        let out = &mut canvas.pixels[y * w..(y + 1) * w];
        for (x, out) in out.iter_mut().enumerate() {
            *out = if bits >= 24 {
                bgr(&row[x * bits / 8..])
            } else {
                let shift = 8 - bits - x * bits % 8;
                let index = usize::from(row[x * bits / 8] >> shift) & ((1 << bits) - 1);
                palette.get(index).copied().unwrap_or(0)
            };
        }
    }
    Ok(canvas)
}

fn bgr(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([0, bytes[2], bytes[1], bytes[0]])
}

/// Encodes as an uncompressed 24-bit bitmap.
pub fn encode(canvas: &Canvas) -> Vec<u8> {
    let (w, h) = (canvas.w as usize, canvas.h as usize);
    let stride = stride(w, 24);
    let start = FILE_HEADER + INFO_HEADER;
    let mut out = Vec::with_capacity(start + stride * h);
    out.extend(b"BM");
    // File size, reserved, pixel offset; header size, width, height.
    for n in [start + stride * h, 0, start, INFO_HEADER, w, h] {
        out.extend((n as u32).to_le_bytes());
    }
    out.extend(1u16.to_le_bytes()); // planes
    out.extend(24u16.to_le_bytes());
    // Compression, image size, pixels per metre (both ways), colours used and important.
    for n in [0, stride * h, 3780, 3780, 0, 0] {
        out.extend((n as u32).to_le_bytes());
    }
    for row in canvas.pixels.chunks_exact(w).rev() {
        let from = out.len();
        for p in row {
            out.extend(&p.to_le_bytes()[..3]);
        }
        out.resize(from + stride, 0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Header, palette and rows, bottom row first.
    fn bitmap(w: i32, h: i32, bits: u16, palette: &[[u8; 4]], rows: &[u8]) -> Vec<u8> {
        let mut d = b"BM".to_vec();
        for n in [0, 0, 54 + palette.len() as i32 * 4, 40, w, h] {
            d.extend(n.to_le_bytes());
        }
        d.extend(1u16.to_le_bytes());
        d.extend(bits.to_le_bytes());
        for n in [0, 0, 0, 0, palette.len() as i32, 0] {
            d.extend(n.to_le_bytes());
        }
        d.extend(palette.concat());
        d.extend(rows);
        d
    }

    #[test]
    fn round_trip_with_every_padding() {
        for w in 1..=9 {
            let mut c = Canvas::new(w, 3, 0xFFFFFF);
            for (i, p) in c.pixels.iter_mut().enumerate() {
                *p = (i as u32).wrapping_mul(0x9E3779) & 0xFFFFFF;
            }
            let data = encode(&c);
            assert_eq!(u32_at(&data, 2), Some(data.len() as u32));
            let back = decode(&data).unwrap();
            assert_eq!((back.w, back.h), (w, 3));
            assert_eq!(back.pixels, c.pixels);
        }
    }

    #[test]
    fn palettes() {
        let pal = [[0, 0, 0, 0], [0, 0, 255, 0], [255, 0, 0, 0]]; // black, red, blue
        let four = bitmap(3, 2, 4, &pal, &[0x01, 0x20, 0, 0, 0x21, 0x00, 0, 0]);
        let want = [0x0000FF, 0xFF0000, 0, 0, 0xFF0000, 0x0000FF];
        assert_eq!(decode(&four).unwrap().pixels, want);
        let eight = bitmap(3, 2, 8, &pal, &[0, 1, 2, 0, 2, 1, 0, 0]);
        assert_eq!(decode(&eight).unwrap().pixels, want);
        let top_down = bitmap(3, -2, 8, &pal, &[2, 1, 0, 0, 0, 1, 2, 0]);
        assert_eq!(decode(&top_down).unwrap().pixels, want);
        let mono = bitmap(3, 1, 1, &pal[..2], &[0b1010_0000, 0, 0, 0]);
        assert_eq!(decode(&mono).unwrap().pixels, [0xFF0000, 0, 0xFF0000]);
        // An index beyond the palette is black.
        assert_eq!(decode(&bitmap(1, 1, 8, &pal, &[9, 0, 0, 0])).unwrap().pixels, [0]);
    }

    #[test]
    fn original_bitmaps() {
        for (data, size) in [
            (&include_bytes!("../../../seed/PICTURES/WINLOGO.BMP")[..], (320, 240)),
            (include_bytes!("../../../seed/PICTURES/CASTLE.BMP"), (33, 33)),
            (include_bytes!("../../../seed/PICTURES/MARBLE.BMP"), (246, 222)),
        ] {
            let c = decode(data).unwrap();
            assert_eq!((c.w, c.h), size);
        }
        let logo = decode(include_bytes!("../../../seed/PICTURES/WINLOGO.BMP")).unwrap();
        let want = &crate::assets::image("wallpaper_winlogo").unwrap().pixels;
        assert!(logo.pixels.iter().zip(want).all(|(a, b)| *a == b & 0xFFFFFF));
    }

    #[test]
    fn damaged_files_are_refused() {
        let good = encode(&Canvas::new(5, 5, 0));
        for len in 0..good.len() {
            assert!(decode(&good[..len]).is_err());
        }
        for (at, value) in [(10, u32::MAX), (14, 7), (18, 0), (18, 1 << 31), (22, 0), (30, 1)] {
            let mut bad = good.clone();
            bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(decode(&bad).is_err(), "{at}");
        }
        for (at, value) in [(18, 1 << 30), (22, 1 << 31), (22, 5000)] {
            let mut bad = good.clone();
            bad[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
            assert_eq!(decode(&bad).err(), Some("The picture is too large."));
        }
    }
}
