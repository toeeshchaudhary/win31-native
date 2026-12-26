//! Memory and the chips on the mainboard: timers, interrupt controllers, keyboard, clock.

use std::collections::VecDeque;

use super::audio::Audio;
use super::blaster;
use super::video::Vga;
use crate::datetime::DateTime;

/// Memory above the first megabyte, for the high memory area and XMS.
pub const EXTENDED: usize = 16 * 1024 * 1024;
const MEGABYTE: usize = 0x10_0000;
/// Ticks of the timer chip per second.
pub const PIT_RATE: u64 = 1_193_182;

pub const IRQ_TIMER: u32 = 0;
pub const IRQ_KEYBOARD: u32 = 1;
pub const IRQ_MOUSE: u32 = 12;

#[derive(Clone, Copy, Default)]
struct Timer {
    /// 0 stands for 65536.
    reload: u16,
    mode: u8,
    /// 1: low byte, 2: high byte, 3: low then high.
    access: u8,
    /// The next byte read or written is the high one.
    high: bool,
    latch: Option<u16>,
    /// When counting started, in ticks.
    since: u64,
}

impl Timer {
    fn period(&self) -> u64 {
        if self.reload == 0 { 0x10000 } else { self.reload.into() }
    }

    fn count(&self, now: u64) -> u16 {
        let gone = now - self.since;
        let gone = if self.mode == 3 { gone * 2 } else { gone };
        match self.mode {
            2 | 3 => (self.period() - gone % self.period()) as u16,
            _ => (self.period().wrapping_sub(gone)) as u16,
        }
    }

    fn output(&self, now: u64) -> bool {
        let gone = now - self.since;
        match self.mode {
            3 => gone % self.period() < self.period().div_ceil(2),
            2 => gone % self.period() != self.period() - 1,
            _ => gone >= self.period(),
        }
    }

    fn read(&mut self, now: u64) -> u8 {
        let v = self.latch.unwrap_or_else(|| self.count(now));
        let high = self.access == 2 || self.access == 3 && self.high;
        if self.access == 3 {
            self.high = !self.high;
        }
        if self.access != 3 || high {
            self.latch = None;
        }
        if high { (v >> 8) as u8 } else { v as u8 }
    }

    /// Returns whether the count is complete.
    fn write(&mut self, v: u8, now: u64) -> bool {
        let v = u16::from(v);
        match (self.access, self.high) {
            (1, _) => self.reload = v,
            (2, _) => self.reload = v << 8,
            (_, false) => {
                self.reload = v;
                self.high = true;
                return false;
            }
            (_, true) => {
                self.reload |= v << 8;
                self.high = false;
            }
        }
        self.since = now;
        true
    }
}

pub struct Bus {
    pub ram: Vec<u8>,
    pub vga: Vga,
    pub audio: Audio,
    /// Whether addresses above 1 MB do not wrap around to 0.
    pub a20: bool,

    /// Time in ticks of the timer chip.
    pub now: u64,
    timers: [Timer; 3],
    /// When the system timer interrupts next.
    next_tick: u64,

    /// Interrupts requested, in service and masked, one bit per line.
    requested: u16,
    serving: u16,
    masked: u16,
    /// First interrupt number of each controller.
    vectors: [u8; 2],
    /// Where each controller is in its initialization.
    setup: [u8; 2],

    scancodes: VecDeque<u8>,
    scancode: u8,
    scancode_ready: bool,
    /// The next scancode is not delivered before this time.
    next_scancode: u64,
    keyboard_command: u8,

    speaker: u8,
    cmos: u8,
}

impl Bus {
    pub fn new() -> Self {
        let timer = Timer { mode: 3, access: 3, ..Timer::default() };
        Self {
            ram: vec![0; MEGABYTE + EXTENDED],
            vga: Vga::new(),
            audio: Audio::new(),
            a20: false,
            now: 0,
            timers: [timer; 3],
            next_tick: 0x10000,
            requested: 0,
            serving: 0,
            masked: 0,
            vectors: [8, 0x70],
            setup: [0; 2],
            scancodes: VecDeque::new(),
            scancode: 0,
            scancode_ready: false,
            next_scancode: 0,
            keyboard_command: 0,
            speaker: 0,
            cmos: 0,
        }
    }

    // --- Memory -------------------------------------------------------------------------

    fn wrap(&self, a: u32) -> usize {
        a as usize & if self.a20 { usize::MAX } else { !MEGABYTE }
    }

    /// Whether reads and writes of plain memory suffice for `size` bytes.
    fn plain(a: usize, size: usize) -> bool {
        a + size <= 0xA0000
    }

    pub fn read8(&mut self, a: u32) -> u8 {
        if a < 0xA0000 {
            return self.ram[a as usize];
        }
        let a = self.wrap(a);
        if (0xA0000..0xB0000).contains(&a) && self.vga.is_planar() {
            return self.vga.read(a & 0xFFFF);
        }
        self.ram.get(a).copied().unwrap_or(0xFF)
    }

    pub fn write8(&mut self, a: u32, v: u8) {
        if a < 0xA0000 {
            self.ram[a as usize] = v;
            return;
        }
        let a = self.wrap(a);
        match a {
            0xA0000..0xB0000 if self.vga.is_planar() => self.vga.write(a & 0xFFFF, v),
            // Read-only memory.
            0xC0000..0xC8000 | 0xF0000..0x100000 => {}
            _ => {
                if let Some(m) = self.ram.get_mut(a) {
                    *m = v;
                }
            }
        }
    }

    pub fn read16(&mut self, a: u32) -> u16 {
        let i = a as usize;
        if Self::plain(i, 2) {
            return u16::from_le_bytes([self.ram[i], self.ram[i + 1]]);
        }
        u16::from_le_bytes([self.read8(a), self.read8(a.wrapping_add(1))])
    }

    pub fn write16(&mut self, a: u32, v: u16) {
        let i = a as usize;
        if Self::plain(i, 2) {
            self.ram[i..i + 2].copy_from_slice(&v.to_le_bytes());
            return;
        }
        let [low, high] = v.to_le_bytes();
        self.write8(a, low);
        self.write8(a.wrapping_add(1), high);
    }

    pub fn read32(&mut self, a: u32) -> u32 {
        u32::from(self.read16(a)) | u32::from(self.read16(a.wrapping_add(2))) << 16
    }

    pub fn write32(&mut self, a: u32, v: u32) {
        self.write16(a, v as u16);
        self.write16(a.wrapping_add(2), (v >> 16) as u16);
    }

    /// Copies of memory for the services, which never touch the screen's planes this way
    /// unless the program asks them to.
    pub fn read_bytes(&mut self, a: u32, n: usize) -> Vec<u8> {
        (0..n as u32).map(|i| self.read8(a.wrapping_add(i))).collect()
    }

    pub fn write_bytes(&mut self, a: u32, data: &[u8]) {
        for (i, v) in (0..).zip(data) {
            self.write8(a.wrapping_add(i), *v);
        }
    }

    // --- Time and interrupts ------------------------------------------------------------

    pub fn advance(&mut self, ticks: u64) {
        self.now += ticks;
        while self.audio.due(self.now) {
            self.follow_speaker();
            if self.audio.sample(&mut self.ram) {
                self.request(blaster::IRQ);
            }
        }
        while self.now >= self.next_tick {
            self.next_tick += self.timers[0].period();
            self.request(IRQ_TIMER);
        }
        if !self.scancode_ready
            && self.now >= self.next_scancode
            && let Some(code) = self.scancodes.pop_front()
        {
            self.scancode = code;
            self.scancode_ready = true;
            self.request(IRQ_KEYBOARD);
        }
    }

    /// Notes where the speaker's cone was until now. Needed before its settings change.
    fn follow_speaker(&mut self) {
        let from = std::mem::replace(&mut self.audio.speaker_known, self.now);
        if self.speaker & 2 == 0 {
            return;
        }
        // The timer's output is high while its gate is closed.
        let gate = self.speaker & 1 != 0;
        let out = (from..self.now).filter(|t| !gate || self.timers[2].output(*t)).count();
        self.audio.speaker_out += out as u32;
    }

    pub fn request(&mut self, line: u32) {
        self.requested |= 1 << line;
    }

    pub fn interrupt_waits(&self) -> bool {
        self.requested & !self.masked != 0
    }

    /// Lines from most to least urgent; the second controller hangs on line 2.
    fn urgent(lines: u16) -> Option<u32> {
        const ORDER: [u32; 15] = [0, 1, 8, 9, 10, 11, 12, 13, 14, 15, 3, 4, 5, 6, 7];
        if lines == 0 {
            return None;
        }
        ORDER.into_iter().find(|l| lines >> l & 1 != 0)
    }

    /// Number of the interrupt to be taken now, if any.
    pub fn take_interrupt(&mut self) -> Option<u8> {
        let ready = self.requested & !self.masked;
        if ready == 0 {
            return None;
        }
        let line = Self::urgent(ready)?;
        let rank = |l: u32| {
            if l >= 8 {
                l - 6
            } else if l < 2 {
                l
            } else {
                l + 8
            }
        };
        if Self::urgent(self.serving).is_some_and(|l| rank(l) <= rank(line)) {
            return None;
        }
        self.requested &= !(1 << line);
        self.serving |= 1 << line;
        let base = self.vectors[usize::from(line >= 8)];
        Some(base + (line & 7) as u8)
    }

    fn controller_out(&mut self, second: bool, port: u16, v: u8) {
        let i = usize::from(second);
        let shift = 8 * i;
        let half = 0xFF << shift;
        if port & 1 == 0 {
            if v & 0x10 != 0 {
                self.setup[i] = 1;
                self.masked &= !half;
                self.serving &= !half;
            } else if v & 0x38 == 0x20 {
                let done = match v & 0x40 {
                    0 => Self::urgent(self.serving & half),
                    _ => Some(u32::from(v & 7) + shift as u32),
                };
                if let Some(line) = done {
                    self.serving &= !(1 << line);
                }
            }
            return;
        }
        match self.setup[i] {
            1 => {
                self.vectors[i] = v & 0xF8;
                self.setup[i] = 2;
            }
            2 => self.setup[i] = 3,
            3 => self.setup[i] = 0,
            _ => self.masked = self.masked & !half | u16::from(v) << shift,
        }
    }

    pub fn key(&mut self, codes: &[u8]) {
        // The real one holds 16 and then drops keys.
        if self.scancodes.len() < 64 {
            self.scancodes.extend(codes);
        }
    }

    // --- Ports --------------------------------------------------------------------------

    pub fn port_in(&mut self, port: u16, size: u32, count: u64) -> u32 {
        (0..size)
            .fold(0, |v, i| v | u32::from(self.in8(port.wrapping_add(i as u16), count)) << (8 * i))
    }

    pub fn port_out(&mut self, port: u16, size: u32, v: u32) {
        for i in 0..size {
            self.out8(port.wrapping_add(i as u16), (v >> (8 * i)) as u8);
        }
    }

    fn in8(&mut self, port: u16, count: u64) -> u8 {
        if Audio::has(port) {
            // Programs count on a read taking about a microsecond.
            self.now += 1;
            return self.audio.read(port, self.now);
        }
        match port {
            0x00..=0x0F | 0x81..=0x83 | 0x87..=0x8F | 0xC0..=0xDF => self.audio.dma.read(port),
            0x20 => self.requested as u8,
            0x21 => self.masked as u8,
            0xA0 => (self.requested >> 8) as u8,
            0xA1 => (self.masked >> 8) as u8,
            0x40..=0x42 => {
                // Loops that wait for the timer must see it move.
                self.now += 1;
                self.timers[usize::from(port & 3)].read(self.now)
            }
            0x60 => {
                if std::mem::take(&mut self.scancode_ready) {
                    self.next_scancode = self.now + PIT_RATE / 1000;
                }
                self.scancode
            }
            0x61 => {
                let refresh = if count & 4 != 0 { 0x10 } else { 0 };
                let output = if self.timers[2].output(self.now) { 0x20 } else { 0 };
                self.speaker & 0x0F | refresh | output
            }
            0x64 => 0x14 | u8::from(self.scancode_ready),
            0x71 => self.clock(),
            0x92 => u8::from(self.a20) << 1,
            0x3B0..=0x3DF => self.vga.port_in(port, self.now, count),
            _ => 0xFF,
        }
    }

    fn out8(&mut self, port: u16, v: u8) {
        if Audio::has(port) {
            if self.audio.write(port, v, self.now) {
                self.request(blaster::IRQ);
            }
            return;
        }
        match port {
            0x00..=0x0F | 0x81..=0x83 | 0x87..=0x8F | 0xC0..=0xDF => self.audio.dma.write(port, v),
            0x20 | 0x21 => self.controller_out(false, port, v),
            0xA0 | 0xA1 => self.controller_out(true, port, v),
            0x40..=0x42 => {
                let i = usize::from(port & 3);
                self.follow_speaker();
                if self.timers[i].write(v, self.now) && i == 0 {
                    self.next_tick = self.now + self.timers[0].period();
                }
            }
            0x43 if v < 0xC0 => {
                self.follow_speaker();
                let now = self.now;
                let timer = &mut self.timers[usize::from(v >> 6)];
                if v & 0x30 == 0 {
                    let count = timer.count(now);
                    timer.latch.get_or_insert(count);
                } else {
                    let mode = v >> 1 & 7;
                    timer.mode = if mode > 5 { mode & 3 } else { mode };
                    (timer.access, timer.high, timer.latch) = (v >> 4 & 3, false, None);
                }
            }
            0x60 => {
                if std::mem::take(&mut self.keyboard_command) == 0xD1 {
                    self.a20 = v & 2 != 0;
                }
            }
            0x61 => {
                self.follow_speaker();
                // Raising the gate restarts the speaker's timer.
                if v & 1 != 0 && self.speaker & 1 == 0 {
                    self.timers[2].since = self.now;
                }
                self.speaker = v;
            }
            0x64 => {
                self.keyboard_command = v;
                match v {
                    0xDF => self.a20 = true,
                    0xDD => self.a20 = false,
                    _ => {}
                }
            }
            0x70 => self.cmos = v & 0x7F,
            0x92 => self.a20 = v & 2 != 0,
            0x3B0..=0x3DF => self.vga.port_out(port, v),
            _ => {}
        }
    }

    /// The battery-backed clock, in binary-coded decimal.
    fn clock(&self) -> u8 {
        let t = DateTime::now();
        let bcd = |n: u32| (n / 10 * 16 + n % 10) as u8;
        match self.cmos {
            0 => bcd(t.second),
            2 => bcd(t.minute),
            4 => bcd(t.hour),
            7 => bcd(t.day),
            8 => bcd(t.month),
            9 => bcd((t.year % 100) as u32),
            0x0B => 2,
            0x0D => 0x80,
            0x10 => 0x40,
            0x15 => 0x80,
            0x16 => 0x02,
            0x17 | 0x30 => 0x00,
            0x18 | 0x31 => ((EXTENDED / 1024) >> 8) as u8,
            0x32 => bcd((t.year / 100) as u32),
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_interrupts_and_counts() {
        let mut b = Bus::new();
        b.advance(0xFFFF);
        assert_eq!(b.take_interrupt(), None);
        b.advance(1);
        assert_eq!(b.take_interrupt(), Some(8));
        b.advance(0x10000);
        assert_eq!(b.take_interrupt(), None, "still being served");
        b.out8(0x20, 0x20);
        assert_eq!(b.take_interrupt(), Some(8));
        b.out8(0x20, 0x20);
        // A rate of 1000 ticks, read back through the latch.
        for (port, v) in [(0x43, 0x34), (0x40, 0xE8), (0x40, 0x03)] {
            b.out8(port, v);
        }
        b.advance(100);
        b.out8(0x43, 0x00);
        b.advance(100);
        assert_eq!((b.in8(0x40, 0), b.in8(0x40, 0)), ((900 & 0xFF) as u8, (900 >> 8) as u8));
        b.advance(900);
        assert_eq!(b.take_interrupt(), Some(8));
    }

    #[test]
    fn keyboard_and_masks() {
        let mut b = Bus::new();
        b.key(&[0x1E, 0x9E]);
        b.out8(0x21, 0x02);
        b.advance(1);
        assert_eq!(b.take_interrupt(), None);
        b.out8(0x21, 0);
        assert_eq!(b.take_interrupt(), Some(9));
        assert_eq!(b.in8(0x60, 0), 0x1E);
        b.out8(0x20, 0x20);
        b.advance(1);
        assert_eq!(b.take_interrupt(), None, "too soon");
        b.advance(PIT_RATE / 1000);
        assert_eq!((b.take_interrupt(), b.in8(0x60, 0)), (Some(9), 0x9E));
    }

    #[test]
    fn address_line_20() {
        let mut b = Bus::new();
        b.write8(0x500, 7);
        assert_eq!(b.read8(0x10_0500), 7);
        b.out8(0x92, 2);
        assert_eq!(b.read8(0x10_0500), 0);
        b.write8(0xF_0000, 1);
        assert_eq!(b.read8(0xF_0000), 0, "read-only");
    }
}
