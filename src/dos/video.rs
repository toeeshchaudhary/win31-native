//! The VGA card: its registers, its four planes of memory, and the picture they make.

use super::glyphs;

const PLANE: usize = 0x10000;

/// 0x00RRGGBB pixels.
#[derive(Default)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

pub struct Vga {
    pub mode: u8,
    /// Byte `i` of all four planes.
    planes: Vec<[u8; 4]>,
    latch: [u8; 4],
    sequencer: [u8; 8],
    pub crtc: [u8; 32],
    graphics: [u8; 16],
    pub attribute: [u8; 32],
    /// 6 bits each of red, green and blue.
    pub dac: [[u8; 3]; 256],
    dac_mask: u8,
    /// Position in the palette, times three plus the component.
    dac_read: usize,
    dac_write: usize,
    sequencer_at: u8,
    crtc_at: u8,
    graphics_at: u8,
    attribute_at: u8,
    /// The next write to the attribute port is data, not an index.
    attribute_data: bool,
    misc: u8,
    /// Of the CGA: palette and background of modes 4 to 6.
    cga_color: u8,
    /// Height of characters in text modes, 8, 14 or 16.
    pub char_height: usize,
    /// Characters replaced by the program, 32 bytes each.
    pub font: Option<Vec<u8>>,
    pub blink: bool,
}

/// Lines per screen, lines per pixel, characters per line and bytes per line and plane.
fn geometry(mode: u8) -> (u16, u8, u8, u8) {
    match mode {
        0 | 1 => (400, 16, 40, 40),
        4 | 5 => (400, 2, 40, 40),
        6 => (400, 2, 80, 40),
        0x0D => (400, 2, 40, 40),
        0x0E => (400, 2, 80, 80),
        0x0F | 0x10 => (350, 1, 80, 80),
        0x11 | 0x12 => (480, 1, 80, 80),
        0x13 => (400, 2, 80, 80),
        _ => (400, 16, 80, 80),
    }
}

fn cga_rgb(c: u8) -> [u8; 3] {
    let bright = if c & 8 != 0 { 21 } else { 0 };
    let part = |bit: u8| if c & bit != 0 { 42 + bright } else { bright };
    // Dark yellow is shown as brown.
    if c == 6 { [42, 21, 0] } else { [part(4), part(2), part(1)] }
}

/// The 256 colours that mode 13h starts with.
fn default_palette() -> [[u8; 3]; 256] {
    let mut out = [[0; 3]; 256];
    for (c, o) in (0..16).zip(&mut out) {
        *o = cga_rgb(c);
    }
    const GREYS: [u8; 16] = [0, 5, 8, 11, 14, 17, 20, 24, 28, 32, 36, 40, 45, 50, 56, 63];
    for (o, g) in out[16..].iter_mut().zip(GREYS) {
        *o = [g; 3];
    }
    // Nine colour wheels of 24 steps: three brightnesses, each in three saturations.
    const LEVELS: [[u8; 5]; 9] = [
        [0, 16, 31, 47, 63],
        [31, 39, 47, 55, 63],
        [45, 49, 54, 58, 63],
        [0, 7, 14, 21, 28],
        [14, 17, 21, 24, 28],
        [20, 22, 24, 26, 28],
        [0, 4, 8, 12, 16],
        [8, 10, 12, 14, 16],
        [11, 12, 13, 15, 16],
    ];
    for (w, l) in LEVELS.iter().enumerate() {
        for i in 0..24 {
            let (up, down) = (l[i % 4], l[4 - i % 4]);
            out[32 + w * 24 + i] = match i / 4 {
                0 => [up, l[0], l[4]],
                1 => [l[4], l[0], down],
                2 => [l[4], up, l[0]],
                3 => [down, l[4], l[0]],
                4 => [l[0], l[4], up],
                _ => [l[0], down, l[4]],
            };
        }
    }
    out
}

impl Vga {
    pub fn new() -> Self {
        let mut vga = Self {
            mode: 3,
            planes: vec![[0; 4]; PLANE],
            latch: [0; 4],
            sequencer: [0; 8],
            crtc: [0; 32],
            graphics: [0; 16],
            attribute: [0; 32],
            dac: [[0; 3]; 256],
            dac_mask: 0xFF,
            dac_read: 0,
            dac_write: 0,
            sequencer_at: 0,
            crtc_at: 0,
            graphics_at: 0,
            attribute_at: 0,
            attribute_data: false,
            misc: 0,
            cga_color: 0,
            char_height: 16,
            font: None,
            blink: true,
        };
        vga.set_mode(3, true);
        vga
    }

    pub fn set_mode(&mut self, mode: u8, clear: bool) {
        self.mode = mode;
        if clear {
            self.planes.fill([0; 4]);
        }
        let (lines, per_pixel, columns, pitch) = geometry(mode);
        let end = lines - 1;
        self.crtc = [0; 32];
        self.crtc[0x01] = columns - 1;
        self.crtc[0x07] = 0x10 | (end >> 7 & 2) as u8 | (end >> 3 & 0x40) as u8;
        self.crtc[0x09] = 0x40 | (per_pixel - 1);
        (self.crtc[0x0A], self.crtc[0x0B]) = (0x0D, 0x0E);
        self.crtc[0x12] = end as u8;
        self.crtc[0x13] = pitch / 2;
        self.crtc[0x17] = 0xA3;
        self.crtc[0x18] = 0xFF;
        self.sequencer = [3, 1, 0x0F, 0, if mode == 0x13 { 0x0E } else { 6 }, 0, 0, 0];
        self.graphics = [0; 16];
        self.graphics[5] = if mode == 0x13 { 0x40 } else { 0 };
        self.graphics[6] = if self.is_text() { 0x0E } else { 5 };
        self.graphics[7] = 0x0F;
        self.graphics[8] = 0xFF;
        self.dac_mask = 0xFF;
        self.char_height = 16;
        self.font = None;
        self.blink = true;
        self.cga_color = if mode == 6 { 0x3F } else { 0x30 };

        self.attribute = [0; 32];
        for i in 0..16u8 {
            self.attribute[usize::from(i)] = match mode {
                0x13 => i,
                0x0D | 0x0E => i & 7 | (i & 8) << 1,
                _ if i == 6 => 0x14,
                _ => i & 7 | if i >= 8 { 0x38 } else { 0 },
            };
        }
        (self.attribute[0x10], self.attribute[0x12]) = (if self.is_text() { 0x0C } else { 1 }, 15);
        self.dac = default_palette();
        if mode != 0x13 {
            for c in 0..64u8 {
                self.dac[usize::from(c)] = if matches!(mode, 0x0D | 0x0E) {
                    cga_rgb(c & 7 | (c & 0x10) >> 1)
                } else {
                    // Two bits per colour: the strong ones lowest.
                    let part = |bit: u8| (c >> bit & 1) * 42 + (c >> (bit + 3) & 1) * 21;
                    [part(2), part(1), part(0)]
                };
            }
        }
    }

    pub fn is_text(&self) -> bool {
        matches!(self.mode, 0..=3 | 7)
    }

    /// Whether memory at A000:0 goes through the planes.
    pub fn is_planar(&self) -> bool {
        self.mode >= 0x0D
    }

    pub fn columns(&self) -> usize {
        usize::from(self.crtc[1]) + 1
    }

    fn lines(&self) -> usize {
        let high = usize::from(self.crtc[7]);
        (usize::from(self.crtc[0x12]) | (high & 2) << 7 | (high & 0x40) << 3) + 1
    }

    fn start(&self) -> usize {
        usize::from(self.crtc[0x0C]) << 8 | usize::from(self.crtc[0x0D])
    }

    // --- Memory -------------------------------------------------------------------------

    fn chained(&self) -> bool {
        self.sequencer[4] & 8 != 0
    }

    pub fn read(&mut self, at: usize) -> u8 {
        if self.chained() {
            self.latch = self.planes[at >> 2];
            return self.latch[at & 3];
        }
        self.latch = self.planes[at];
        if self.graphics[5] & 8 == 0 {
            return self.latch[usize::from(self.graphics[4] & 3)];
        }
        // Bits of pixels that have the wanted colour.
        let (color, care) = (self.graphics[2], self.graphics[7]);
        (0..4).filter(|p| care >> p & 1 != 0).fold(0xFF, |v, p| {
            let want = if color >> p & 1 != 0 { 0xFF } else { 0 };
            v & !(self.latch[p] ^ want)
        })
    }

    pub fn write(&mut self, at: usize, v: u8) {
        let planes = self.sequencer[2];
        if self.chained() {
            if planes >> (at & 3) & 1 != 0 {
                self.planes[at >> 2][at & 3] = v;
            }
            return;
        }
        let (rotate, function) = (self.graphics[3] & 7, self.graphics[3] >> 3 & 3);
        let mut bits = self.graphics[8];
        let write_mode = self.graphics[5] & 3;
        for p in 0..4 {
            if planes >> p & 1 == 0 {
                continue;
            }
            let latch = self.latch[p];
            let set = if self.graphics[0] >> p & 1 != 0 { 0xFF } else { 0 };
            let new = match write_mode {
                1 => {
                    self.planes[at][p] = latch;
                    continue;
                }
                0 if self.graphics[1] >> p & 1 != 0 => set,
                0 => v.rotate_right(rotate.into()),
                2 if v >> p & 1 != 0 => 0xFF,
                2 => 0,
                _ => {
                    if p == planes.trailing_zeros() as usize {
                        bits &= v.rotate_right(rotate.into());
                    }
                    set
                }
            };
            let new = match function {
                0 => new,
                1 => new & latch,
                2 => new | latch,
                _ => new ^ latch,
            };
            self.planes[at][p] = new & bits | latch & !bits;
        }
    }

    // --- Ports --------------------------------------------------------------------------

    pub fn port_in(&mut self, port: u16, now: u64, count: u64) -> u8 {
        match port {
            0x3C0 => self.attribute_at,
            0x3C1 => self.attribute[usize::from(self.attribute_at & 31)],
            0x3C2 => 0x10,
            0x3C4 => self.sequencer_at,
            0x3C5 => self.sequencer[usize::from(self.sequencer_at & 7)],
            0x3C6 => self.dac_mask,
            0x3C7 => 3,
            0x3C8 => (self.dac_write / 3) as u8,
            0x3C9 => {
                let v = self.dac[self.dac_read / 3][self.dac_read % 3];
                self.dac_read = (self.dac_read + 1) % 768;
                v
            }
            0x3CC => self.misc | 1,
            0x3CE => self.graphics_at,
            0x3CF => self.graphics[usize::from(self.graphics_at & 15)],
            0x3B4 | 0x3D4 => self.crtc_at,
            0x3B5 | 0x3D5 => self.crtc[usize::from(self.crtc_at & 31)],
            0x3D9 => self.cga_color,
            0x3BA | 0x3DA => {
                self.attribute_data = false;
                // 70 pictures a second. The ends of lines go by instructions, which are finer
                // than the timer's ticks.
                const FRAME: u64 = super::bus::PIT_RATE / 70;
                match now % FRAME * 449 / FRAME {
                    0..400 => u8::from(count & 15 > 11),
                    // The picture has ended; the beam goes back a little later.
                    412..414 => 9,
                    _ => 1,
                }
            }
            _ => 0xFF,
        }
    }

    pub fn port_out(&mut self, port: u16, v: u8) {
        match port {
            0x3C0 => {
                if self.attribute_data {
                    self.attribute[usize::from(self.attribute_at & 31)] = v;
                    if self.attribute_at & 31 == 0x10 {
                        self.blink = v & 8 != 0;
                    }
                } else {
                    self.attribute_at = v;
                }
                self.attribute_data = !self.attribute_data;
            }
            0x3C2 => self.misc = v,
            0x3C4 => self.sequencer_at = v,
            0x3C5 => self.sequencer[usize::from(self.sequencer_at & 7)] = v,
            0x3C6 => self.dac_mask = v,
            0x3C7 => self.dac_read = usize::from(v) * 3,
            0x3C8 => self.dac_write = usize::from(v) * 3,
            0x3C9 => {
                self.dac[self.dac_write / 3][self.dac_write % 3] = v & 63;
                self.dac_write = (self.dac_write + 1) % 768;
            }
            0x3CE => self.graphics_at = v,
            0x3CF => self.graphics[usize::from(self.graphics_at & 15)] = v,
            0x3B4 | 0x3D4 => self.crtc_at = v,
            0x3B5 | 0x3D5 => {
                let i = usize::from(self.crtc_at & 31);
                // The top bit of register 11h protects the timing registers.
                if i > 7 || self.crtc[0x11] & 0x80 == 0 {
                    self.crtc[i] = v;
                }
            }
            0x3D8 => self.blink = v & 0x20 != 0,
            0x3D9 => self.cga_color = v,
            _ => {}
        }
    }

    // --- The picture --------------------------------------------------------------------

    fn rgb(&self, index: u8) -> u32 {
        let [r, g, b] = self.dac[usize::from(index & self.dac_mask)];
        let full = |v: u8| u32::from(v << 2 | v >> 4);
        full(r) << 16 | full(g) << 8 | full(b)
    }

    /// Colours of the 16 colour modes.
    fn palette(&self) -> [u32; 16] {
        std::array::from_fn(|i| {
            let (v, select) = (self.attribute[i] & 0x3F, self.attribute[0x14]);
            let v = if self.attribute[0x10] & 0x80 != 0 {
                v & 0x0F | (select & 0x0F) << 4
            } else {
                v | (select & 0x0C) << 4
            };
            self.rgb(v)
        })
    }

    pub fn glyph_row(&self, c: u8, row: usize) -> u8 {
        match &self.font {
            Some(font) => font.get(usize::from(c) * 32 + row).copied().unwrap_or(0),
            None => glyphs::row(c, row, self.char_height),
        }
    }

    /// Draws the screen. `text` is the memory at B800:0 (or B000:0), `flash` the phase of
    /// blinking things.
    pub fn draw(&self, text: &[u8], flash: bool, out: &mut Picture) {
        let per_pixel = usize::from(self.crtc[9] & 31) + 1;
        let per_pixel = per_pixel << (self.crtc[9] >> 7);
        let (columns, height) = (self.columns(), self.lines() / per_pixel);
        out.pixels.clear();
        match self.mode {
            _ if self.is_text() => self.draw_text(text, flash, out),
            4 | 5 => self.draw_cga(text, out),
            6 => {
                (out.width, out.height) = (640, 200);
                let color = [0, self.rgb(self.attribute[usize::from(self.cga_color & 15)])];
                for y in 0..200 {
                    let row = &text[y / 2 * 80 + y % 2 * 0x2000..][..80];
                    let bits = row.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1));
                    out.pixels.extend(bits.map(|b| color[usize::from(b)]));
                }
            }
            _ => {
                let pitch = usize::from(self.crtc[0x13]) * 2;
                let split = usize::from(self.crtc[0x18])
                    | usize::from(self.crtc[7] & 0x10) << 4
                    | usize::from(self.crtc[9] & 0x40) << 3;
                let split = split / per_pixel + 1;
                let many = self.mode == 0x13;
                let width = columns * if many { 4 } else { 8 };
                (out.width, out.height) = (width, height);
                let pan = usize::from(self.attribute[0x13] & 7);
                let palette = self.palette();
                for y in 0..height {
                    let (row, pan) = if y >= split {
                        ((y - split) * pitch, 0)
                    } else {
                        (self.start() + y * pitch, pan)
                    };
                    for x in 0..width {
                        out.pixels.push(if many {
                            let x = x + pan / 2;
                            self.rgb(self.planes[(row + x / 4) % PLANE][x % 4])
                        } else {
                            let x = x + pan;
                            let cell = self.planes[(row + x / 8) % PLANE];
                            let bit = 7 - x % 8;
                            let c = (0..4).fold(0, |c, p| c | (cell[p] >> bit & 1) << p);
                            palette[usize::from(c & self.attribute[0x12])]
                        });
                    }
                }
            }
        }
    }

    fn draw_cga(&self, text: &[u8], out: &mut Picture) {
        (out.width, out.height) = (320, 200);
        let bright = (self.cga_color & 0x10) >> 1;
        let set = match (self.mode, self.cga_color & 0x20) {
            (5, _) => [3, 4, 7],
            (_, 0) => [2, 4, 6],
            _ => [3, 5, 7],
        };
        let index = |c: u8| self.rgb(self.attribute[usize::from(c)]);
        let colors = [
            index(self.cga_color & 15),
            index(set[0] | bright),
            index(set[1] | bright),
            index(set[2] | bright),
        ];
        for y in 0..200 {
            let row = &text[y / 2 * 80 + y % 2 * 0x2000..][..80];
            let pixels = row.iter().flat_map(|b| (0..4).rev().map(move |i| b >> (2 * i) & 3));
            out.pixels.extend(pixels.map(|c| colors[usize::from(c)]));
        }
    }

    fn draw_text(&self, text: &[u8], flash: bool, out: &mut Picture) {
        let (columns, high) = (self.columns(), self.char_height);
        let rows = self.lines() / (usize::from(self.crtc[9] & 31) + 1);
        // 40 column characters are twice as wide.
        let double = if columns <= 40 { 2 } else { 1 };
        (out.width, out.height) = (columns * 8 * double, rows * high);
        out.pixels.resize(out.width * out.height, 0);
        let palette = self.palette();
        let start = self.start();
        let cursor = usize::from(self.crtc[0x0E]) << 8 | usize::from(self.crtc[0x0F]);
        let (top, bottom) = (self.crtc[0x0A], self.crtc[0x0B] & 31);
        let cursor_on = top & 0x20 == 0 && flash;
        // Programs give the lines of 8 pixel high characters, too.
        let scale = |line: u8| {
            if bottom < 8 && high > 8 { usize::from(line) * high / 8 } else { line.into() }
        };
        let shape =
            scale(top & 31)..=(scale(bottom) + usize::from(bottom < 8 && high > 8)).min(high - 1);
        for cell in 0..rows * columns {
            let at = (start + cell) * 2 % 0x8000;
            let (c, color) = (text[at], text[at + 1]);
            let (mut fore, mut back) = (color & 15, color >> 4);
            if self.blink {
                back &= 7;
                if color & 0x80 != 0 && !flash {
                    fore = back;
                }
            }
            let (fore, back) = (palette[usize::from(fore)], palette[usize::from(back)]);
            let (x, y) = (cell % columns * 8 * double, cell / columns * high);
            for line in 0..high {
                let mut bits = self.glyph_row(c, line);
                if cursor_on && start + cell == cursor && shape.contains(&line) {
                    bits = 0xFF;
                }
                let row = &mut out.pixels[(y + line) * out.width + x..][..8 * double];
                for (i, p) in row.iter_mut().enumerate() {
                    *p = if bits >> (7 - i / double) & 1 != 0 { fore } else { back };
                }
            }
        }
    }

    // --- For the BIOS -------------------------------------------------------------------

    /// Width and height in pixels of graphics modes.
    pub fn pixels(&self) -> (usize, usize) {
        match self.mode {
            4 | 5 | 0x0D | 0x13 => (320, 200),
            6 | 0x0E => (640, 200),
            0x0F | 0x10 => (640, 350),
            _ => (640, 480),
        }
    }

    pub fn pixel(&self, page: usize, x: usize, y: usize) -> u8 {
        if self.mode == 0x13 {
            let at = y * 320 + x;
            return self.planes[at / 4 % PLANE][at % 4];
        }
        let cell = self.planes[(page + y * usize::from(self.crtc[0x13]) * 2 + x / 8) % PLANE];
        (0..4).fold(0, |c, p| c | (cell[p] >> (7 - x % 8) & 1) << p)
    }

    pub fn set_pixel(&mut self, page: usize, x: usize, y: usize, color: u8, xor: bool) {
        let old = if xor { self.pixel(page, x, y) } else { 0 };
        let color = color ^ old;
        if self.mode == 0x13 {
            let at = y * 320 + x;
            self.planes[at / 4 % PLANE][at % 4] = color;
            return;
        }
        let at = (page + y * usize::from(self.crtc[0x13]) * 2 + x / 8) % PLANE;
        let bit = 0x80 >> (x % 8);
        for (p, v) in self.planes[at].iter_mut().enumerate() {
            *v = if color >> p & 1 != 0 { *v | bit } else { *v & !bit };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_modes() {
        let mut v = Vga::new();
        v.set_mode(0x12, true);
        let out = |v: &mut Vga, port, i, x| {
            v.port_out(port, i);
            v.port_out(port + 1, x);
        };
        out(&mut v, 0x3C4, 2, 5);
        v.write(0, 0xF0);
        assert_eq!(v.planes[0], [0xF0, 0, 0xF0, 0]);
        // Colour 9 through set/reset on the left two pixels only, the rest from the latches.
        out(&mut v, 0x3C4, 2, 15);
        out(&mut v, 0x3CE, 0, 9);
        out(&mut v, 0x3CE, 1, 15);
        out(&mut v, 0x3CE, 8, 0xC0);
        v.read(0);
        v.write(0, 0);
        assert_eq!((v.pixel(0, 0, 0), v.pixel(0, 2, 0), v.pixel(0, 4, 0)), (9, 5, 0));
        // Write mode 2: the data is a colour.
        out(&mut v, 0x3CE, 5, 2);
        out(&mut v, 0x3CE, 8, 0xFF);
        v.write(1, 6);
        assert_eq!(v.planes[1], [0, 0xFF, 0xFF, 0]);
        // Read mode 1: where is colour 5?
        out(&mut v, 0x3CE, 5, 8);
        out(&mut v, 0x3CE, 2, 5);
        assert_eq!(v.read(0), 0x30);
        // Write mode 1 copies the latches.
        out(&mut v, 0x3CE, 5, 1);
        v.write(9, 0);
        assert_eq!(v.planes[9], v.planes[0]);
        v.set_pixel(0, 639, 479, 12, false);
        assert_eq!((v.pixel(0, 639, 479), v.pixel(0, 638, 479)), (12, 0));
    }

    #[test]
    fn pictures_have_the_right_size() {
        let text = vec![0; 0x8000];
        let mut picture = Picture::default();
        for (mode, size) in [
            (1, (640, 400)),
            (3, (640, 400)),
            (4, (320, 200)),
            (6, (640, 200)),
            (0x0D, (320, 200)),
            (0x0E, (640, 200)),
            (0x10, (640, 350)),
            (0x12, (640, 480)),
            (0x13, (320, 200)),
        ] {
            let mut v = Vga::new();
            v.set_mode(mode, true);
            v.draw(&text, true, &mut picture);
            assert_eq!((picture.width, picture.height), size, "mode {mode:X}");
            assert_eq!(picture.pixels.len(), size.0 * size.1);
        }
        // The first pixel of mode 13h, in white.
        let mut v = Vga::new();
        v.set_mode(0x13, true);
        v.write(0, 15);
        v.write(321, 4);
        v.draw(&text, true, &mut picture);
        assert_eq!((picture.pixels[0], picture.pixels[321]), (0xFF_FFFF, 0xAA_0000));
    }
}
