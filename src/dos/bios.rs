//! What the BIOS and the mouse driver offer to programs.

use super::Machine;
use super::cpu::{AF, AX, BP, BX, CX, DI, DX, ES, SI, SP};
use super::glyphs;
use crate::datetime::DateTime;

/// Ticks of the system timer per day.
const DAY: u32 = 0x18_00B0;
/// The BIOS data area.
const DATA: u32 = 0x400;
const KEYS_HEAD: u32 = DATA + 0x1A;
const KEYS_TAIL: u32 = DATA + 0x1C;
const SHIFTS: u32 = DATA + 0x17;
const TICKS: u32 = DATA + 0x6C;
const VIDEO_MODE: u32 = DATA + 0x49;
const COLUMNS: u32 = DATA + 0x4A;
const PAGE_SIZE: u32 = DATA + 0x4C;
const PAGE_START: u32 = DATA + 0x4E;
const CURSORS: u32 = DATA + 0x50;
const CURSOR_SHAPE: u32 = DATA + 0x60;
const PAGE: u32 = DATA + 0x62;
const LAST_ROW: u32 = DATA + 0x84;
const CHAR_HEIGHT: u32 = DATA + 0x85;

const SHIFT: u8 = 3;
const CTRL: u8 = 4;
const ALT: u8 = 8;
const SCROLL_LOCK: u8 = 0x10;
const NUM_LOCK: u8 = 0x20;
const CAPS_LOCK: u8 = 0x40;

/// Segment and offsets of the character shapes in read-only memory.
const FONTS: u32 = 0xC_0000;
const FONT_16: u16 = 0x1000;
const FONT_14: u16 = 0x2000;
const FONT_8: u16 = 0x3000;

/// What keys 02h to 39h type, alone and with Shift. Spaces stand for none, except the last.
const PLAIN: &[u8; 56] = b"1234567890-=\x08\tqwertyuiop[]\r asdfghjkl;'` \\zxcvbnm,./ * \x20";
const SHIFTED: &[u8; 56] = b"!@#$%^&*()_+\x08\tQWERTYUIOP{}\r ASDFGHJKL:\"~ |ZXCVBNM<>? * \x20";

/// The keyboard buffer's entry for a key: its code, then its character.
fn translate(code: u8, extended: bool, shifts: u8) -> Option<u16> {
    let (shift, ctrl, alt) = (shifts & SHIFT != 0, shifts & CTRL != 0, shifts & ALT != 0);
    let entry = |code: u8, c: u8| Some(u16::from(code) << 8 | u16::from(c));
    let grey = if extended { 0xE0 } else { 0 };
    match code {
        0x01 => entry(1, 27),
        0x1C if extended => entry(if alt { 0xA6 } else { 0xE0 }, if ctrl { 10 } else { 13 }),
        0x35 if extended => entry(if alt { 0xA4 } else { 0xE0 }, if alt { 0 } else { b'/' }),
        0x02..=0x0D if alt => entry(code + 0x76, 0),
        0x0E | 0x39 if alt => entry(code, if code == 0x39 { b' ' } else { 0 }),
        0x02..=0x35 | 0x37 | 0x39 => {
            let i = usize::from(code - 2);
            let plain = PLAIN[i];
            if plain == b' ' && code != 0x39 {
                return None;
            }
            if alt {
                return entry(code, 0);
            }
            if ctrl {
                return match plain {
                    b'a'..=b'z' => entry(code, plain & 31),
                    b'2' => entry(3, 0),
                    b'6' => entry(code, 30),
                    b'-' => entry(code, 31),
                    b'[' => entry(code, 27),
                    b'\\' => entry(code, 28),
                    b']' => entry(code, 29),
                    8 => entry(code, 127),
                    13 => entry(code, 10),
                    b'\t' => entry(0x94, 0),
                    b' ' => entry(code, b' '),
                    _ => None,
                };
            }
            if code == 0x0F && shift {
                return entry(code, 0);
            }
            let caps = plain.is_ascii_lowercase() && shifts & CAPS_LOCK != 0;
            entry(code, if shift != caps { SHIFTED[i] } else { plain })
        }
        // F1 to F10.
        0x3B..=0x44 => {
            let base = if alt {
                0x68
            } else if ctrl {
                0x5E
            } else if shift {
                0x54
            } else {
                0x3B
            };
            entry(code - 0x3B + base, 0)
        }
        0x57 | 0x58 => {
            let base = if alt {
                0x8B
            } else if ctrl {
                0x89
            } else if shift {
                0x87
            } else {
                0x85
            };
            entry(code - 0x57 + base, 0)
        }
        0x47..=0x53 => {
            if !extended && !ctrl && !alt {
                let c = b"789-456+1230."[usize::from(code - 0x47)];
                let digits = (shifts & NUM_LOCK != 0) != shift;
                if digits || matches!(c, b'-' | b'+') {
                    return entry(code, c);
                }
            }
            if alt {
                return if extended { entry(code + 0x50, 0) } else { None };
            }
            if ctrl {
                let with_ctrl = match code {
                    0x47 => 0x77,
                    0x48 => 0x8D,
                    0x49 => 0x84,
                    0x4B => 0x73,
                    0x4D => 0x74,
                    0x4F => 0x75,
                    0x50 => 0x91,
                    0x51 => 0x76,
                    0x52 => 0x92,
                    0x53 => 0x93,
                    _ => code,
                };
                return entry(with_ctrl, grey);
            }
            entry(code, grey)
        }
        _ => None,
    }
}

impl Machine {
    pub(super) fn init_bios(&mut self) {
        for (at, height) in [(FONT_16, 16), (FONT_14, 14), (FONT_8, 8)] {
            let mut to = FONTS as usize + usize::from(at);
            for c in 0..=255 {
                for row in 0..height {
                    self.bus.ram[to] = glyphs::row(c, row, height);
                    to += 1;
                }
            }
        }
        // Programs look for the first half of the small characters here.
        let small = FONTS as usize + usize::from(FONT_8);
        self.bus.ram.copy_within(small..small + 1024, 0xF_FA6E);
        self.bus.ram[0xF_FFF0..0xF_FFFE].copy_from_slice(b"\xEA\x5B\xE0\0\xF012/26/26\0");
        self.bus.ram[0xF_FFFE] = 0xFC; // an AT
        self.bus.ram[0xF_E05B..0xF_E05E].copy_from_slice(&[0xFE, 0x38, 0x19]);
        // Configuration table for INT 15h.
        self.bus.ram[0xF_E6F5..0xF_E6FF].copy_from_slice(&[8, 0, 0xFC, 0, 0, 0x70, 0, 0, 0, 0]);
        self.set_vector(0x1F, 0xC000, FONT_8 + 1024);
        self.set_vector(0x43, 0xC000, FONT_16);

        // Mouse and 80x25 in colour.
        self.bus.write16(DATA + 0x10, 0x0024);
        self.bus.write16(DATA + 0x13, 640);
        self.bus.write16(KEYS_HEAD, 0x1E);
        self.bus.write16(KEYS_TAIL, 0x1E);
        self.bus.write16(DATA + 0x80, 0x1E);
        self.bus.write16(DATA + 0x82, 0x3E);
        self.bus.write8(DATA + 0x96, 0x10);
        let t = DateTime::now();
        let seconds = u64::from(t.hour * 3600 + t.minute * 60 + t.second);
        self.bus.write32(TICKS, (seconds * u64::from(DAY) / 86400) as u32);
        self.set_mode(3);
    }

    pub(super) fn timer_tick(&mut self) {
        let mut ticks = self.bus.read32(TICKS) + 1;
        if ticks >= DAY {
            ticks = 0;
            self.bus.write8(TICKS + 4, 1);
        }
        self.bus.write32(TICKS, ticks);
    }

    // --- Keyboard -----------------------------------------------------------------------

    /// INT 9: the keyboard has something.
    pub(super) fn keyboard_interrupt(&mut self) {
        let code = self.cpu.low(AX);
        self.bus.port_out(0x20, 1, 0x20);
        if code == 0xE0 {
            self.key_extended = true;
            return;
        }
        let extended = std::mem::take(&mut self.key_extended);
        let (down, code) = (code & 0x80 == 0, code & 0x7F);
        let mut shifts = self.bus.read8(SHIFTS);
        let mut held = self.bus.read8(SHIFTS + 1);
        let bit = match code {
            0x36 => 1,
            0x2A => 2,
            0x1D => CTRL,
            0x38 => ALT,
            _ => 0,
        };
        let lock = match code {
            0x46 if shifts & CTRL == 0 => SCROLL_LOCK,
            0x45 if shifts & CTRL == 0 => NUM_LOCK,
            0x3A => CAPS_LOCK,
            _ => 0,
        };
        if bit != 0 {
            shifts = if down { shifts | bit } else { shifts & !bit };
        } else if lock != 0 {
            if down && held & lock == 0 {
                shifts ^= lock;
            }
            held = if down { held | lock } else { held & !lock };
        } else if down && code == 0x46 {
            self.cpu.interrupt(&mut self.bus, 0x1B);
        } else if down && let Some(entry) = translate(code, extended, shifts) {
            self.put_key(entry);
        }
        self.bus.write8(SHIFTS, shifts);
        self.bus.write8(SHIFTS + 1, held);
    }

    pub(super) fn put_key(&mut self, entry: u16) -> bool {
        let tail = self.bus.read16(KEYS_TAIL);
        let next = if tail >= 0x3C { 0x1E } else { tail + 2 };
        if next == self.bus.read16(KEYS_HEAD) {
            return false;
        }
        self.bus.write16(DATA + u32::from(tail), entry);
        self.bus.write16(KEYS_TAIL, next);
        true
    }

    pub(super) fn peek_key(&mut self) -> Option<u16> {
        let head = self.bus.read16(KEYS_HEAD);
        (head != self.bus.read16(KEYS_TAIL)).then(|| self.bus.read16(DATA + u32::from(head)))
    }

    pub(super) fn take_key(&mut self) -> Option<u16> {
        let key = self.peek_key()?;
        let head = self.bus.read16(KEYS_HEAD);
        self.bus.write16(KEYS_HEAD, if head >= 0x3C { 0x1E } else { head + 2 });
        Some(key)
    }

    /// INT 16h.
    pub(super) fn keyboard_service(&mut self) {
        let function = self.cpu.high(AX);
        let enhanced = function & 0x10 != 0;
        // The old functions know neither grey keys nor F11 and F12.
        let old = |key: u16| match key {
            0xE000.. if key & 0xFF != 0 => {
                (if key as u8 == b'/' { 0x3500 } else { 0x1C00 }) | key & 0xFF
            }
            _ if key & 0xFF == 0xE0 && key >> 8 != 0 => key & 0xFF00,
            _ => key,
        };
        match function {
            0x00 | 0x10 => match self.take_key() {
                Some(key) => self.cpu.set_w(AX, if enhanced { key } else { old(key) }),
                None => self.wait(),
            },
            0x01 | 0x11 => {
                let key = self.peek_key();
                if let Some(key) = key {
                    self.cpu.set_w(AX, if enhanced { key } else { old(key) });
                }
                self.set_zero(key.is_none());
            }
            0x02 | 0x12 => {
                let shifts = self.bus.read8(SHIFTS);
                self.cpu.set_low(AX, shifts);
                if enhanced {
                    self.cpu.set_high(AX, 0);
                }
            }
            0x05 => {
                let ok = self.put_key(self.cpu.w(CX));
                self.cpu.set_low(AX, u8::from(!ok));
            }
            _ => {}
        }
    }

    // --- Screen -------------------------------------------------------------------------

    pub(super) fn set_mode(&mut self, wanted: u8) {
        let (mode, clear) = (wanted & 0x7F, wanted & 0x80 == 0);
        if !matches!(mode, 0..=7 | 0x0D..=0x13) {
            return;
        }
        self.bus.vga.set_mode(mode, clear);
        if clear {
            let fill = if self.bus.vga.is_text() { [0x20, 7] } else { [0, 0] };
            for cell in self.bus.ram[0xB_0000..0xC_0000].as_chunks_mut::<2>().0 {
                *cell = fill;
            }
        }
        let columns: u16 = match mode {
            0 | 1 | 4 | 5 | 0x0D | 0x13 => 40,
            _ => 80,
        };
        let (rows, height) = match mode {
            0x0F | 0x10 => (25, 14),
            0x11 | 0x12 => (30, 16),
            4..=6 | 0x0D..=0x13 => (25, 8),
            _ => (25, 16),
        };
        let size: u16 = match mode {
            0 | 1 => 0x800,
            2 | 3 | 7 => 0x1000,
            4..=6 => 0x4000,
            0x0D => 0x2000,
            0x0E => 0x4000,
            0x0F | 0x10 => 0x8000,
            _ => 0,
        };
        self.bus.write8(VIDEO_MODE, mode);
        self.bus.write16(COLUMNS, columns);
        self.bus.write16(PAGE_SIZE, size);
        self.bus.write16(PAGE_START, 0);
        for page in 0..8 {
            self.bus.write16(CURSORS + page * 2, 0);
        }
        self.bus.write16(CURSOR_SHAPE, 0x0D0E);
        self.bus.write8(PAGE, 0);
        self.bus.write16(DATA + 0x63, if mode == 7 { 0x3B4 } else { 0x3D4 });
        self.bus.write8(LAST_ROW, rows - 1);
        self.bus.write16(CHAR_HEIGHT, height);
        self.bus.write8(DATA + 0x87, 0x60 | wanted & 0x80);
        self.bus.write8(DATA + 0x88, 0x09);
        self.bus.write8(DATA + 0x89, 0x11);
        let font = match height {
            8 => FONT_8,
            14 => FONT_14,
            _ => FONT_16,
        };
        self.set_vector(0x43, 0xC000, font);
        self.reset_mouse();
    }

    fn columns(&mut self) -> usize {
        self.bus.read16(COLUMNS).max(1).into()
    }

    fn rows(&mut self) -> usize {
        usize::from(self.bus.read8(LAST_ROW)) + 1
    }

    fn page(&mut self) -> u8 {
        self.bus.read8(PAGE) & 7
    }

    /// Row and column.
    fn cursor(&mut self, page: u8) -> (usize, usize) {
        let at = self.bus.read16(CURSORS + u32::from(page & 7) * 2);
        (usize::from(at >> 8), usize::from(at & 0xFF))
    }

    fn set_cursor(&mut self, page: u8, row: usize, column: usize) {
        let at = (row as u16) << 8 | column as u16 & 0xFF;
        self.bus.write16(CURSORS + u32::from(page & 7) * 2, at);
        if page == self.page() {
            let start = usize::from(self.bus.read16(PAGE_START)) / 2;
            let cell = start + row * self.columns() + column;
            self.bus.vga.crtc[0x0E] = (cell >> 8) as u8;
            self.bus.vga.crtc[0x0F] = cell as u8;
        }
    }

    fn text_base(&self) -> u32 {
        if self.bus.vga.mode == 7 { 0xB_0000 } else { 0xB_8000 }
    }

    fn cell(&mut self, page: u8, row: usize, column: usize) -> u32 {
        let page = u32::from(page) * u32::from(self.bus.read16(PAGE_SIZE));
        let cell = (row * self.columns() + column) * 2;
        self.text_base() + ((page + cell as u32) & 0x7FFF)
    }

    fn plot(&mut self, page: u8, x: usize, y: usize, color: u8, xor: bool) {
        let (width, height) = self.bus.vga.pixels();
        if x >= width || y >= height {
            return;
        }
        if self.bus.vga.is_planar() {
            let start = usize::from(page) * usize::from(self.bus.read16(PAGE_SIZE));
            self.bus.vga.set_pixel(start, x, y, color, xor);
            return;
        }
        let bits = if self.bus.vga.mode == 6 { 1 } else { 2 };
        let at = 0xB_8000 + y / 2 * 80 + y % 2 * 0x2000 + x * bits / 8;
        let shift = 8 - bits - x * bits % 8;
        let mask = ((1 << bits) - 1) << shift;
        let color = (color << shift) & mask as u8;
        let old = self.bus.ram[at];
        self.bus.ram[at] = if xor { old ^ color } else { old & !(mask as u8) | color };
    }

    fn pixel(&mut self, page: u8, x: usize, y: usize) -> u8 {
        let (width, height) = self.bus.vga.pixels();
        if x >= width || y >= height {
            return 0;
        }
        if self.bus.vga.is_planar() {
            let start = usize::from(page) * usize::from(self.bus.read16(PAGE_SIZE));
            return self.bus.vga.pixel(start, x, y);
        }
        let bits = if self.bus.vga.mode == 6 { 1 } else { 2 };
        let v = self.bus.ram[0xB_8000 + y / 2 * 80 + y % 2 * 0x2000 + x * bits / 8];
        v >> (8 - bits - x * bits % 8) & ((1 << bits) - 1)
    }

    /// Puts a character on the screen; in text modes, None keeps the colours there.
    fn put_char(&mut self, page: u8, row: usize, column: usize, c: u8, color: Option<u8>) {
        if self.bus.vga.is_text() {
            let at = self.cell(page, row, column);
            self.bus.write8(at, c);
            if let Some(color) = color {
                self.bus.write8(at + 1, color);
            }
            return;
        }
        let height = usize::from(self.bus.read16(CHAR_HEIGHT)).clamp(1, 32);
        let color = color.unwrap_or(7);
        let many = self.bus.vga.mode == 0x13;
        // The top bit asks for exclusive or, except where it is part of the colour.
        let (xor, color) = if many { (false, color) } else { (color & 0x80 != 0, color & 0x7F) };
        // Vector 43h has the shapes, except the upper half in CGA modes.
        let cga = !self.bus.vga.is_planar();
        let (vector, c) = if cga && c >= 0x80 { (0x1F, c - 0x80) } else { (0x43, c) };
        let font = self.bus.read32(vector * 4);
        let font = (font >> 16) * 16 + (font & 0xFFFF) + u32::from(c) * height as u32;
        for line in 0..height {
            let bits = self.bus.read8(font + line as u32);
            for i in 0..8 {
                let on = bits >> (7 - i) & 1 != 0;
                if on || !xor {
                    let color = if on { color } else { 0 };
                    self.plot(page, column * 8 + i, row * height + line, color, xor);
                }
            }
        }
    }

    /// Moves a window up (or down) by `lines`; 0 clears it. Bounds are inclusive.
    fn scroll(
        &mut self,
        from: (usize, usize),
        to: (usize, usize),
        lines: usize,
        up: bool,
        color: u8,
    ) {
        let to = (to.0.min(self.rows() - 1), to.1.min(self.columns() - 1));
        if from.0 > to.0 || from.1 > to.1 {
            return;
        }
        let page = self.page();
        let height = to.0 - from.0 + 1;
        let lines = if lines == 0 { height } else { lines.min(height) };
        if self.bus.vga.is_text() {
            for i in 0..height {
                let row = if up { from.0 + i } else { to.0 - i };
                for column in from.1..=to.1 {
                    let v = if i + lines < height {
                        let source = if up { row + lines } else { row - lines };
                        let at = self.cell(page, source, column);
                        self.bus.read16(at)
                    } else {
                        u16::from(color) << 8 | 0x20
                    };
                    let at = self.cell(page, row, column);
                    self.bus.write16(at, v);
                }
            }
            return;
        }
        let char_height = usize::from(self.bus.read16(CHAR_HEIGHT)).max(1);
        let (height, lines) = (height * char_height, lines * char_height);
        let (top, bottom) = (from.0 * char_height, (to.0 + 1) * char_height - 1);
        for i in 0..height {
            let y = if up { top + i } else { bottom - i };
            for x in from.1 * 8..(to.1 + 1) * 8 {
                let v = if i + lines < height {
                    self.pixel(page, x, if up { y + lines } else { y - lines })
                } else {
                    color
                };
                self.plot(page, x, y, v, false);
            }
        }
    }

    /// Writes a character like a typewriter.
    pub(super) fn teletype(&mut self, c: u8, color: Option<u8>) {
        let page = self.page();
        let (mut row, mut column) = self.cursor(page);
        match c {
            7 => {}
            8 => column = column.saturating_sub(1),
            10 => row += 1,
            13 => column = 0,
            _ => {
                let color = if self.bus.vga.is_text() { None } else { color.or(Some(7)) };
                self.put_char(page, row, column, c, color);
                column += 1;
                if column >= self.columns() {
                    (row, column) = (row + 1, 0);
                }
            }
        }
        let last = self.rows() - 1;
        if row > last {
            let fill = if self.bus.vga.is_text() {
                let at = self.cell(page, last, column);
                self.bus.read8(at + 1)
            } else {
                0
            };
            let right = self.columns() - 1;
            self.scroll((0, 0), (last, right), 1, true, fill);
            row = last;
        }
        self.set_cursor(page, row, column);
    }

    pub(super) fn cursor_column(&mut self) -> usize {
        let page = self.page();
        self.cursor(page).1
    }

    pub(super) fn clear_screen(&mut self) {
        let to = (self.rows() - 1, self.columns() - 1);
        self.scroll((0, 0), to, 0, true, if self.bus.vga.is_text() { 7 } else { 0 });
        let page = self.page();
        self.set_cursor(page, 0, 0);
    }

    pub(super) fn screen_rows(&mut self) -> usize {
        self.rows()
    }

    /// Lines of text after a change of character height.
    fn fit_rows(&mut self, height: usize) {
        self.bus.vga.char_height = height;
        self.bus.vga.crtc[9] = self.bus.vga.crtc[9] & 0xE0 | (height - 1) as u8;
        let columns = self.columns();
        let rows = 400 / height;
        self.bus.write8(LAST_ROW, (rows - 1) as u8);
        self.bus.write16(CHAR_HEIGHT, height as u16);
        self.bus.write16(PAGE_SIZE, (rows * columns * 2).next_multiple_of(0x100) as u16);
    }

    fn font_service(&mut self) {
        let function = self.cpu.low(AX);
        match function {
            0x00 | 0x10 => {
                let from = self.at(ES, BP);
                let height = usize::from(self.cpu.high(BX)).clamp(1, 32);
                let (count, first) = (self.cpu.w(CX).min(256), self.cpu.w(DX) & 0xFF);
                let mut font = self.bus.vga.font.take().unwrap_or_else(|| {
                    let old = self.bus.vga.char_height;
                    let rows = |c| (0..32).map(move |row| glyphs::row(c, row, old));
                    (0..=255).flat_map(rows).collect()
                });
                for i in 0..usize::from(count) {
                    let shape = self.bus.read_bytes(from + (i * height) as u32, height);
                    let to = (usize::from(first) + i) % 256 * 32;
                    font[to..to + 32].fill(0);
                    font[to..to + height].copy_from_slice(&shape);
                }
                self.bus.vga.font = Some(font);
                if function == 0x10 {
                    self.fit_rows(height);
                }
            }
            0x01 | 0x02 | 0x04 | 0x11 | 0x12 | 0x14 => {
                self.bus.vga.font = None;
                let height = match function & 0x0F {
                    1 => 14,
                    2 => 8,
                    _ => 16,
                };
                self.fit_rows(height);
            }
            0x20 => {
                let (segment, offset) = (self.cpu.s[ES], self.cpu.w(BP));
                self.set_vector(0x1F, segment, offset);
            }
            0x21..=0x24 => {
                let (segment, offset, height) = match function {
                    0x21 => (self.cpu.s[ES], self.cpu.w(BP), self.cpu.w(CX)),
                    0x22 => (0xC000, FONT_14, 14),
                    0x23 => (0xC000, FONT_8, 8),
                    _ => (0xC000, FONT_16, 16),
                };
                self.set_vector(0x43, segment, offset);
                self.bus.write16(CHAR_HEIGHT, height);
                let rows = match self.cpu.low(BX) {
                    1 => 14,
                    2 => 25,
                    3 => 43,
                    _ => self.cpu.low(DX).max(1),
                };
                self.bus.write8(LAST_ROW, rows - 1);
            }
            0x30 => {
                let (segment, offset) = match self.cpu.high(BX) {
                    0 => self.vector(0x1F),
                    1 => self.vector(0x43),
                    2 | 5 => (0xC000, FONT_14),
                    3 => (0xC000, FONT_8),
                    4 => (0xC000, FONT_8 + 1024),
                    _ => (0xC000, FONT_16),
                };
                self.cpu.s[ES] = segment;
                self.cpu.set_w(BP, offset);
                let height = self.bus.read16(CHAR_HEIGHT);
                self.cpu.set_w(CX, height);
                let last = self.bus.read8(LAST_ROW);
                self.cpu.set_low(DX, last);
            }
            _ => {}
        }
    }

    fn palette_service(&mut self) {
        let (bl, bh) = (self.cpu.low(BX), self.cpu.high(BX));
        let (first, count) = (usize::from(self.cpu.w(BX) & 0xFF), usize::from(self.cpu.w(CX)));
        let table = self.at(ES, DX);
        match self.cpu.low(AX) {
            0x00 => self.bus.vga.attribute[usize::from(bl & 31)] = bh,
            0x01 => self.bus.vga.attribute[0x11] = bh,
            0x02 => {
                let colors = self.bus.read_bytes(table, 17);
                self.bus.vga.attribute[..16].copy_from_slice(&colors[..16]);
                self.bus.vga.attribute[0x11] = colors[16];
            }
            0x03 => self.bus.vga.blink = bl != 0,
            0x07 => {
                let v = self.bus.vga.attribute[usize::from(bl & 31)];
                self.cpu.set_high(BX, v);
            }
            0x08 => {
                let v = self.bus.vga.attribute[0x11];
                self.cpu.set_high(BX, v);
            }
            0x09 => {
                let mut colors = self.bus.vga.attribute[..16].to_vec();
                colors.push(self.bus.vga.attribute[0x11]);
                self.bus.write_bytes(table, &colors);
            }
            0x10 => {
                let color = [self.cpu.high(DX), self.cpu.high(CX), self.cpu.low(CX)];
                self.bus.vga.dac[first] = color.map(|v| v & 63);
            }
            0x12 => {
                for i in 0..count.min(256 - first) {
                    let color = self.bus.read_bytes(table + i as u32 * 3, 3);
                    self.bus.vga.dac[first + i] = [color[0] & 63, color[1] & 63, color[2] & 63];
                }
            }
            0x13 if bl == 0 => {
                self.bus.vga.attribute[0x10] = self.bus.vga.attribute[0x10] & 0x7F | bh << 7;
            }
            0x13 => {
                let split = self.bus.vga.attribute[0x10] & 0x80 != 0;
                self.bus.vga.attribute[0x14] = if split { bh } else { bh << 2 };
            }
            0x15 => {
                let [r, g, b] = self.bus.vga.dac[first];
                self.cpu.set_high(DX, r);
                self.cpu.set_high(CX, g);
                self.cpu.set_low(CX, b);
            }
            0x17 => {
                let end = (first + count).min(256);
                let colors = self.bus.vga.dac[first..end].as_flattened().to_vec();
                self.bus.write_bytes(table, &colors);
            }
            0x1A => {
                let (mode, select) = (self.bus.vga.attribute[0x10], self.bus.vga.attribute[0x14]);
                self.cpu.set_low(BX, mode >> 7);
                self.cpu.set_high(BX, if mode & 0x80 != 0 { select } else { select >> 2 });
            }
            0x1B => {
                for color in self.bus.vga.dac.iter_mut().skip(first).take(count) {
                    let [r, g, b] = color.map(u32::from);
                    *color = [((r * 30 + g * 59 + b * 11) / 100) as u8; 3];
                }
            }
            _ => {}
        }
    }

    /// INT 10h.
    pub(super) fn video_service(&mut self) {
        let (ah, al) = (self.cpu.high(AX), self.cpu.low(AX));
        let (bh, bl) = (self.cpu.high(BX), self.cpu.low(BX));
        let (cx, dx) = (self.cpu.w(CX), self.cpu.w(DX));
        let (dh, dl) = (usize::from(dx >> 8), usize::from(dx & 0xFF));
        match ah {
            0x00 => self.set_mode(al),
            0x01 => {
                self.bus.write16(CURSOR_SHAPE, cx);
                self.bus.vga.crtc[0x0A] = (cx >> 8) as u8;
                self.bus.vga.crtc[0x0B] = cx as u8;
            }
            0x02 => self.set_cursor(bh, dh, dl),
            0x03 => {
                let (row, column) = self.cursor(bh);
                self.cpu.set_w(DX, (row << 8 | column) as u16);
                let shape = self.bus.read16(CURSOR_SHAPE);
                self.cpu.set_w(CX, shape);
            }
            0x05 => {
                let page = al & 7;
                let start = u16::from(page).wrapping_mul(self.bus.read16(PAGE_SIZE));
                self.bus.write8(PAGE, page);
                self.bus.write16(PAGE_START, start);
                let unit = if self.bus.vga.is_text() { start / 2 } else { start };
                self.bus.vga.crtc[0x0C] = (unit >> 8) as u8;
                self.bus.vga.crtc[0x0D] = unit as u8;
                let (row, column) = self.cursor(page);
                self.set_cursor(page, row, column);
            }
            0x06 | 0x07 => {
                let from = (usize::from(cx >> 8), usize::from(cx & 0xFF));
                self.scroll(from, (dh, dl), al.into(), ah == 6, bh);
            }
            0x08 => {
                let (row, column) = self.cursor(bh);
                let v = if self.bus.vga.is_text() {
                    let at = self.cell(bh & 7, row, column);
                    self.bus.read16(at)
                } else {
                    0
                };
                self.cpu.set_w(AX, v);
            }
            0x09 | 0x0A => {
                let (row, column) = self.cursor(bh);
                let columns = self.columns();
                let keep = ah == 0x0A && self.bus.vga.is_text();
                let room = (self.rows() * columns).saturating_sub(row * columns + column);
                for i in 0..usize::from(cx).min(room) {
                    let at = column + i;
                    let color = (!keep).then_some(bl);
                    self.put_char(bh & 7, row + at / columns, at % columns, al, color);
                }
            }
            0x0B => {
                let old = self.bus.vga.port_in(0x3D9, 0, 0);
                let new = match bh {
                    0 => old & 0xE0 | bl & 31,
                    _ => old & 0xDF | (bl & 1) << 5,
                };
                self.bus.vga.port_out(0x3D9, new);
            }
            0x0C => {
                let xor = al & 0x80 != 0 && self.bus.vga.mode != 0x13;
                let color = if self.bus.vga.mode == 0x13 { al } else { al & 0x7F };
                self.plot(bh, cx.into(), dx.into(), color, xor);
            }
            0x0D => {
                let v = self.pixel(bh, cx.into(), dx.into());
                self.cpu.set_low(AX, v);
            }
            0x0E => self.teletype(al, Some(bl)),
            0x0F => {
                let columns = self.columns();
                let mode = self.bus.read8(VIDEO_MODE);
                self.cpu.set_w(AX, (columns as u16) << 8 | u16::from(mode));
                let page = self.page();
                self.cpu.set_high(BX, page);
            }
            0x10 => self.palette_service(),
            0x11 => self.font_service(),
            0x12 => match bl {
                0x10 => {
                    self.cpu.set_w(BX, 3);
                    self.cpu.set_w(CX, 9);
                }
                0x30..=0x36 => self.cpu.set_low(AX, 0x12),
                _ => {}
            },
            0x13 => {
                let mut from = self.at(ES, BP);
                let old = self.cursor(bh);
                let page = self.page();
                self.set_cursor(page, dh, dl);
                for _ in 0..cx {
                    let c = self.bus.read8(from);
                    from += 1;
                    let mut color = bl;
                    if al & 2 != 0 {
                        color = self.bus.read8(from);
                        from += 1;
                    }
                    if !matches!(c, 7 | 8 | 10 | 13) {
                        let (row, column) = self.cursor(page);
                        self.put_char(page, row, column, c, Some(color));
                    }
                    self.teletype(c, Some(color));
                }
                if al & 1 == 0 {
                    self.set_cursor(bh, old.0, old.1);
                }
            }
            0x1A => {
                if al == 0 {
                    self.cpu.set_w(BX, 0x0008); // VGA with a colour monitor
                }
                self.cpu.set_low(AX, 0x1A);
            }
            0x1B => {
                let to = self.at(ES, DI);
                let mut state = vec![0; 64];
                state[..4].copy_from_slice(&[0x00, 0xE8, 0x00, 0xF0]);
                state[4..34].copy_from_slice(&self.bus.read_bytes(VIDEO_MODE, 30));
                state[0x22] = self.bus.read8(LAST_ROW) + 1;
                state[0x23] = self.bus.read8(CHAR_HEIGHT);
                state[0x25] = 8;
                state[0x27..0x2B].copy_from_slice(&[16, 0, 8, 2]);
                state[0x31] = 3;
                self.bus.write_bytes(to, &state);
                self.cpu.set_low(AX, 0x1B);
            }
            _ => {}
        }
    }

    // --- Other services -------------------------------------------------------------------

    /// INT 15h.
    pub(super) fn system_service(&mut self) {
        let mut ok = true;
        match self.cpu.high(AX) {
            0x24 => match self.cpu.low(AX) {
                v @ (0 | 1) => {
                    self.bus.a20 = v == 1;
                    self.cpu.set_high(AX, 0);
                }
                2 => {
                    let on = self.bus.a20;
                    self.cpu.set_w(AX, on.into());
                }
                _ => self.cpu.set_w(BX, 3),
            },
            0x4F => {} // carry set: the key is to be processed
            0x86 => {
                // Wait for CX:DX microseconds.
                let micros = u64::from(self.cpu.w(CX)) << 16 | u64::from(self.cpu.w(DX));
                let ticks = micros * super::bus::PIT_RATE / 1_000_000;
                let end = *self.wait_until.get_or_insert(self.bus.now + ticks);
                if self.bus.now < end {
                    self.wait();
                    return;
                }
                self.wait_until = None;
            }
            0x87 => {
                let table = self.at(ES, SI);
                let mut address = |at: u32| {
                    let low = self.bus.read32(table + at) & 0xFF_FFFF;
                    low | u32::from(self.bus.read8(table + at + 5)) << 24
                };
                let (from, to) = (address(0x12), address(0x1A));
                let a20 = std::mem::replace(&mut self.bus.a20, true);
                let data = self.bus.read_bytes(from, usize::from(self.cpu.w(CX)) * 2);
                self.bus.write_bytes(to, &data);
                self.bus.a20 = a20;
                self.cpu.set_high(AX, 0);
            }
            // XMS has it all.
            0x88 => self.cpu.set_w(AX, 0),
            // There is a PS/2 mouse, but only the mouse driver gets to use it.
            0xC2 if matches!(self.cpu.low(AX), 1 | 4) => {
                self.cpu.set_w(BX, if self.cpu.low(AX) == 1 { 0x00AA } else { 0 });
                self.cpu.set_high(AX, 0);
            }
            0xC0 => {
                self.cpu.s[ES] = 0xF000;
                self.cpu.set_w(BX, 0xE6F5);
                self.cpu.set_high(AX, 0);
            }
            _ => {
                self.cpu.set_high(AX, 0x86);
                ok = false;
            }
        }
        let key = self.cpu.high(AX) == 0x4F;
        self.set_carry(!ok || key);
    }

    /// INT 1Ah.
    pub(super) fn clock_service(&mut self) {
        let bcd = |n: u32| (n / 10 * 16 + n % 10) as u8;
        let t = DateTime::now();
        match self.cpu.high(AX) {
            0 => {
                let ticks = self.bus.read32(TICKS);
                let midnight = self.bus.read8(TICKS + 4);
                self.bus.write8(TICKS + 4, 0);
                self.cpu.set_low(AX, midnight);
                self.cpu.set_w(CX, (ticks >> 16) as u16);
                self.cpu.set_w(DX, ticks as u16);
            }
            1 => {
                let ticks = u32::from(self.cpu.w(CX)) << 16 | u32::from(self.cpu.w(DX));
                self.bus.write32(TICKS, ticks);
            }
            2 => {
                self.cpu.set_high(CX, bcd(t.hour));
                self.cpu.set_low(CX, bcd(t.minute));
                self.cpu.set_w(DX, u16::from(bcd(t.second)) << 8);
                self.set_carry(false);
            }
            4 => {
                self.cpu.set_high(CX, bcd((t.year / 100) as u32));
                self.cpu.set_low(CX, bcd((t.year % 100) as u32));
                self.cpu.set_high(DX, bcd(t.month));
                self.cpu.set_low(DX, bcd(t.day));
                self.set_carry(false);
            }
            _ => self.set_carry(true),
        }
    }

    /// INT 13h: there are no disks that programs could read by sectors.
    pub(super) fn disk_service(&mut self) {
        let reset = self.cpu.high(AX) == 0;
        self.cpu.set_high(AX, if reset { 0 } else { 1 });
        self.set_carry(!reset);
    }

    // --- Mouse --------------------------------------------------------------------------

    /// Size of the mouse's coordinate system.
    fn mouse_space(&mut self) -> (i32, i32) {
        if self.bus.vga.is_text() {
            return (640, self.rows() as i32 * 8);
        }
        (640, self.bus.vga.pixels().1 as i32)
    }

    pub(super) fn reset_mouse(&mut self) {
        let (w, h) = self.mouse_space();
        self.mouse = Mouse {
            x: w / 2,
            y: h / 2,
            range: (0, w - 1, 0, h - 1),
            hidden: 1,
            shape: self.mouse.shape.clone(),
            buttons: self.mouse.buttons,
            ..Mouse::default()
        };
    }

    /// The mouse is at `at`, in 65536ths of the picture.
    pub(super) fn move_mouse(&mut self, at: (i32, i32), buttons: u16) {
        let (w, h) = self.mouse_space();
        let place = |v: i32, size: i32| ((i64::from(v) * i64::from(size)) >> 16) as i32;
        let raw = (place(at.0, w), place(at.1, h));
        let m = &mut self.mouse;
        let mut events = 0;
        if m.raw != Some(raw) {
            if let Some(old) = m.raw {
                m.motion.0 += raw.0 - old.0;
                m.motion.1 += (raw.1 - old.1) * 2;
            }
            m.raw = Some(raw);
            events |= 1;
            // Programs with coordinates of their own have set a larger range.
            let scale =
                |v: i32, size: i32, max: i32| if max >= size { v * (max + 1) / size } else { v };
            m.x = scale(raw.0, w, m.range.1);
            m.y = scale(raw.1, h, m.range.3);
            m.clamp();
        }
        for i in 0..3 {
            let bit = 1 << i;
            let (was, is) = (m.buttons & bit != 0, buttons & bit != 0);
            if was != is {
                events |= 2 << (2 * i) << u16::from(!is);
                let record = &mut if is { &mut m.pressed } else { &mut m.released }[i as usize];
                *record = (record.0 + 1, m.x, m.y);
            }
        }
        m.buttons = buttons;
        m.events |= events & m.mask;
        if m.events != 0 {
            self.bus.request(super::bus::IRQ_MOUSE);
        }
    }

    /// Enters the program's handler for mouse events. Its far return leads behind the trap.
    pub(super) fn mouse_interrupt(&mut self) {
        self.bus.port_out(0xA0, 1, 0x20);
        self.bus.port_out(0x20, 1, 0x20);
        let events = std::mem::take(&mut self.mouse.events);
        let (segment, offset) = self.mouse.handler;
        if events == 0 || (segment, offset) == (0, 0) {
            return;
        }
        let m = &self.mouse;
        let registers = [
            (AX, events),
            (BX, m.buttons),
            (CX, m.x as u16),
            (DX, m.y as u16),
            (SI, m.motion.0 as u16),
            (DI, m.motion.1 as u16),
        ];
        for (register, v) in registers {
            self.cpu.set_w(register, v);
        }
        let (cs, ip) = (self.cpu.s[super::cpu::CS], self.cpu.ip);
        self.cpu.push(&mut self.bus, 2, cs.into());
        self.cpu.push(&mut self.bus, 2, ip);
        self.cpu.s[super::cpu::CS] = segment;
        self.cpu.ip = offset.into();
    }

    /// INT 33h.
    pub(super) fn mouse_service(&mut self) {
        let (cx, dx) = (self.cpu.w(CX), self.cpu.w(DX));
        let (x, y) = (i32::from(cx as i16), i32::from(dx as i16));
        match self.cpu.w(AX) {
            0x00 | 0x21 => {
                self.reset_mouse();
                self.cpu.set_w(AX, 0xFFFF);
                self.cpu.set_w(BX, 3);
            }
            0x01 => self.mouse.hidden = (self.mouse.hidden - 1).max(0),
            0x02 => self.mouse.hidden += 1,
            0x03 => {
                self.cpu.set_w(BX, self.mouse.buttons);
                self.cpu.set_w(CX, self.mouse.x as u16);
                self.cpu.set_w(DX, self.mouse.y as u16);
            }
            0x04 => {
                (self.mouse.x, self.mouse.y) = (x, y);
                self.mouse.clamp();
            }
            function @ (0x05 | 0x06) => {
                let i = usize::from(self.cpu.w(BX)).min(2);
                let m = &mut self.mouse;
                let record = if function == 5 { &mut m.pressed[i] } else { &mut m.released[i] };
                let (count, x, y) = *record;
                record.0 = 0;
                self.cpu.set_w(AX, self.mouse.buttons);
                self.cpu.set_w(BX, count);
                self.cpu.set_w(CX, x as u16);
                self.cpu.set_w(DX, y as u16);
            }
            0x07 => {
                (self.mouse.range.0, self.mouse.range.1) = (x.min(y), x.max(y));
                self.mouse.clamp();
            }
            0x08 => {
                (self.mouse.range.2, self.mouse.range.3) = (x.min(y), x.max(y));
                self.mouse.clamp();
            }
            0x09 => {
                let at = self.at(ES, DX);
                let masks = (0..32).map(|i| self.bus.read16(at + i * 2)).collect();
                let hot = (self.cpu.w(BX) as i16, self.cpu.w(CX) as i16);
                self.mouse.shape = Some((masks, hot.0.into(), hot.1.into()));
            }
            0x0B => {
                let (x, y) = std::mem::take(&mut self.mouse.motion);
                self.cpu.set_w(CX, x as u16);
                self.cpu.set_w(DX, y as u16);
            }
            0x0C => {
                self.mouse.mask = cx;
                self.mouse.handler = (self.cpu.s[ES], self.cpu.w(DX));
            }
            0x14 => {
                let old = (self.mouse.mask, self.mouse.handler);
                self.mouse.mask = cx;
                self.mouse.handler = (self.cpu.s[ES], self.cpu.w(DX));
                self.cpu.set_w(CX, old.0);
                self.cpu.s[ES] = old.1.0;
                self.cpu.set_w(DX, old.1.1);
            }
            0x15 => self.cpu.set_w(BX, 32),
            0x16 | 0x17 => {
                // One saved state is all that programs need.
                let at = self.at(ES, DX);
                if self.cpu.w(AX) == 0x16 {
                    self.saved_mouse = Some(self.mouse.clone());
                    self.bus.write_bytes(at, &[0; 32]);
                } else if let Some(m) = self.saved_mouse.take() {
                    self.mouse = m;
                }
            }
            0x1B => {
                self.cpu.set_w(BX, 50);
                self.cpu.set_w(CX, 50);
                self.cpu.set_w(DX, 50);
            }
            0x1E => self.cpu.set_w(BX, 0),
            0x24 => {
                self.cpu.set_w(BX, 0x0800);
                self.cpu.set_w(CX, 0x0400); // PS/2
            }
            _ => {}
        }
    }

    /// Draws the pointer over the picture.
    pub(super) fn draw_pointer(&mut self) {
        let (w, h) = self.mouse_space();
        let (width, height) = (self.picture.width as i32, self.picture.height as i32);
        let m = &self.mouse;
        if m.hidden > 0 || width == 0 {
            return;
        }
        let (mut x, mut y) = (m.x * width / w, m.y * height / h);
        let pixels = &mut self.picture.pixels;
        let mut change = |x: i32, y: i32, f: &dyn Fn(u32) -> u32| {
            if (0..width).contains(&x) && (0..height).contains(&y) {
                let p = &mut pixels[(y * width + x) as usize];
                *p = f(*p);
            }
        };
        if self.bus.vga.is_text() {
            // A block in inverse colours.
            let size = (width / self.bus.vga.columns() as i32, self.bus.vga.char_height as i32);
            (x, y) = (x / size.0 * size.0, y / size.1 * size.1);
            for i in 0..size.0 * size.1 {
                change(x + i % size.0, y + i / size.0, &|p| p ^ 0xAA_AAAA);
            }
            return;
        }
        let (masks, hot_x, hot_y) = match &m.shape {
            Some(shape) => (&shape.0[..], shape.1, shape.2),
            None => (&ARROW[..], 0, 0),
        };
        for i in 0..256 {
            let (column, row) = (i % 16, i / 16);
            let bit = |mask: usize| masks[mask * 16 + row as usize] >> (15 - column) & 1 != 0;
            let (keep, invert) = (bit(0), bit(1));
            let at = (x - hot_x + column, y - hot_y + row);
            change(at.0, at.1, &|p| {
                (if keep { p } else { 0 }) ^ if invert { 0xFF_FFFF } else { 0 }
            });
        }
    }

    /// Changes a flag that the interrupted program will see.
    fn set_returned(&mut self, flag: u32, on: bool) {
        let at = self.stack(4);
        let flags = u32::from(self.bus.read16(at));
        self.bus.write16(at, (if on { flags | flag } else { flags & !flag }) as u16);
    }

    pub(super) fn set_carry(&mut self, on: bool) {
        self.set_returned(super::cpu::CF, on);
    }

    pub(super) fn set_zero(&mut self, on: bool) {
        self.set_returned(super::cpu::ZF, on);
        self.set_returned(AF, false);
    }

    fn stack(&self, offset: u16) -> u32 {
        let sp = self.cpu.w(SP).wrapping_add(offset);
        u32::from(self.cpu.s[super::cpu::SS]) * 16 + u32::from(sp)
    }
}

#[derive(Clone, Default)]
pub struct Mouse {
    x: i32,
    y: i32,
    /// Smallest and largest x, then y.
    range: (i32, i32, i32, i32),
    /// Left, right, middle from the lowest bit.
    buttons: u16,
    /// Shown while this is 0.
    hidden: i32,
    raw: Option<(i32, i32)>,
    /// Mickeys since last asked.
    motion: (i32, i32),
    /// How often each button was pressed or let go, and where last.
    pressed: [(u16, i32, i32); 3],
    released: [(u16, i32, i32); 3],
    /// The program's handler, which events it wants, and which are waiting.
    handler: (u16, u16),
    mask: u16,
    events: u16,
    /// The pointer's masks and its hot spot.
    shape: Option<(Vec<u16>, i32, i32)>,
}

impl Mouse {
    fn clamp(&mut self) {
        self.x = self.x.clamp(self.range.0, self.range.1);
        self.y = self.y.clamp(self.range.2, self.range.3);
    }
}

/// A black edge around white, as "keep" and "invert" masks.
const ARROW: [u16; 32] = [
    0x3FFF, 0x1FFF, 0x0FFF, 0x07FF, 0x03FF, 0x01FF, 0x00FF, 0x007F, 0x003F, 0x001F, 0x01FF, 0x10FF,
    0x30FF, 0xF87F, 0xF87F, 0xFC3F, 0x0000, 0x4000, 0x6000, 0x7000, 0x7800, 0x7C00, 0x7E00, 0x7F00,
    0x7F80, 0x7C00, 0x6C00, 0x4600, 0x0600, 0x0300, 0x0300, 0x0000,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert_eq!(translate(0x1E, false, 0), Some(0x1E61));
        assert_eq!(translate(0x1E, false, SHIFT), Some(0x1E41));
        assert_eq!(translate(0x1E, false, SHIFT | CAPS_LOCK), Some(0x1E61));
        assert_eq!(translate(0x02, false, CAPS_LOCK), Some(0x0231));
        assert_eq!(translate(0x2E, false, CTRL), Some(0x2E03));
        assert_eq!(translate(0x1E, false, ALT), Some(0x1E00));
        assert_eq!(translate(0x2B, false, 0), Some(0x2B5C));
        assert_eq!(translate(0x35, false, SHIFT), Some(0x353F));
        assert_eq!(translate(0x39, false, 0), Some(0x3920));
        assert_eq!(translate(0x37, false, 0), Some(0x372A));
        assert_eq!(translate(0x48, true, 0), Some(0x48E0));
        assert_eq!(translate(0x48, false, NUM_LOCK), Some(0x4838));
        assert_eq!(translate(0x44, false, CTRL), Some(0x6700));
        assert_eq!(translate(0x36, false, 0), None);
    }
}
