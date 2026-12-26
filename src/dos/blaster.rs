//! The digital half of a Sound Blaster 16: its signal processor and its mixer.

use std::collections::VecDeque;

use super::dma::Dma;
use super::fm::RATE;

/// First port, interrupt line and DMA channels, as in the variable `BLASTER`.
pub const PORT: u16 = 0x220;
pub const IRQ: u32 = 7;
const DMA: usize = 1;
const WIDE_DMA: usize = 5;
pub const SETTINGS: &str = "A220 I7 D1 H5 T6";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Format {
    /// Bits and whether samples have a sign.
    Plain(u8, bool),
    /// Creative's compression, with this many bits per sample.
    Packed(u8),
    Silence,
}

#[derive(Clone, Copy)]
struct Transfer {
    format: Format,
    stereo: bool,
    /// Bytes or words, less one, in a block and left of it.
    block: u32,
    left: u32,
    repeat: bool,
    record: bool,
}

pub struct Blaster {
    resetting: bool,
    /// A command and what has arrived of its parameters.
    command: Vec<u8>,
    replies: VecDeque<u8>,
    test: u8,
    speaker: bool,
    /// Samples per second, of both sides together if `paired`.
    rate: u32,
    paired: bool,
    block: u32,
    transfer: Option<Transfer>,
    paused: bool,
    /// Samples unpacked but not played, and the state of the compression.
    unpacked: VecDeque<f32>,
    level: i32,
    step: u8,

    /// The sample that is heard and the one before, and the way from one to the other.
    last: [f32; 2],
    current: [f32; 2],
    along: f64,

    /// Interrupts not yet acknowledged: bit 0 for 8, bit 1 for 16 bit transfers.
    pending: u8,
    selected: u8,
    mixer: [u8; 256],
    /// Volumes of the digital channel and of the synthesizer, left and right.
    gains: [f32; 4],
}

impl Blaster {
    pub fn new() -> Self {
        let mut b = Self {
            resetting: false,
            command: Vec::new(),
            replies: VecDeque::new(),
            test: 0,
            speaker: false,
            rate: 11025,
            paired: true,
            block: 0,
            transfer: None,
            paused: false,
            unpacked: VecDeque::new(),
            level: 0,
            step: 0,
            last: [0.0; 2],
            current: [0.0; 2],
            along: 0.0,
            pending: 0,
            selected: 0,
            mixer: [0; 256],
            gains: [0.0; 4],
        };
        b.reset_mixer();
        b
    }

    // --- Ports --------------------------------------------------------------------------

    pub fn read(&mut self, port: u16) -> u8 {
        match port - PORT {
            0x4 => self.selected,
            0x5 => self.mixer_in(),
            0xA => self.replies.pop_front().unwrap_or(0xFF),
            // Always ready for the next byte.
            0xC => 0x7F,
            0xE => {
                self.pending &= !1;
                if self.replies.is_empty() { 0x7F } else { 0xFF }
            }
            0xF => {
                self.pending &= !2;
                0xFF
            }
            _ => 0xFF,
        }
    }

    /// Returns whether to interrupt.
    pub fn write(&mut self, port: u16, v: u8) -> bool {
        match port - PORT {
            0x4 => self.selected = v,
            0x5 => self.mixer_out(v),
            0x6 => {
                if self.resetting && v & 1 == 0 {
                    self.command.clear();
                    self.replies = [0xAA].into();
                    (self.transfer, self.paused, self.speaker) = (None, false, false);
                    self.pending = 0;
                }
                self.resetting = v & 1 != 0;
            }
            0xC => {
                self.command.push(v);
                let needed = match self.command[0] {
                    0x10 | 0x38 | 0x40 | 0xE0 | 0xE2 | 0xE4 => 1,
                    0x14..=0x17 | 0x24 | 0x41 | 0x42 | 0x48 | 0x74..=0x77 | 0x80 => 2,
                    0xB0..=0xCF => 3,
                    _ => 0,
                };
                if self.command.len() > needed {
                    let command = std::mem::take(&mut self.command);
                    return self.run(&command);
                }
            }
            _ => {}
        }
        false
    }

    fn run(&mut self, command: &[u8]) -> bool {
        let word = |i: usize| u32::from(command[i]) | u32::from(command[i + 1]) << 8;
        let byte = Format::Plain(8, false);
        let old = |b: &mut Self, format, block, repeat| {
            // The Sound Blaster Pro's way to ask for stereo.
            let stereo = b.mixer[0x0E] & 2 != 0 && matches!(format, Format::Plain(..));
            b.begin(Transfer { format, stereo, block, left: block, repeat, record: false });
        };
        match command[0] {
            0x10 => {
                self.transfer = None;
                self.current = [(f32::from(command[1]) - 128.0) / 128.0; 2];
                self.last = self.current;
            }
            0x14 | 0x15 => old(self, byte, word(1), false),
            0x91 => old(self, byte, self.block, false),
            0x1C | 0x90 => old(self, byte, self.block, true),
            0x16 | 0x17 => old(self, Format::Packed(2), word(1), false),
            0x74 | 0x75 => old(self, Format::Packed(4), word(1), false),
            0x76 | 0x77 => old(self, Format::Packed(3), word(1), false),
            0x1F => old(self, Format::Packed(2), self.block, true),
            0x7D => old(self, Format::Packed(4), self.block, true),
            0x7F => old(self, Format::Packed(3), self.block, true),
            0x80 => old(self, Format::Silence, word(1), false),
            0x24 | 0x2C | 0x98 | 0x99 => {
                let block = if command[0] == 0x24 { word(1) } else { self.block };
                let repeat = matches!(command[0], 0x2C | 0x98);
                let stereo = false;
                self.begin(Transfer {
                    format: byte,
                    stereo,
                    block,
                    left: block,
                    repeat,
                    record: true,
                });
            }
            // One sample from the microphone: silence.
            0x20 => self.replies.push_back(0x80),
            0x40 => (self.rate, self.paired) = (1_000_000 / (256 - u32::from(command[1])), true),
            0x41 | 0x42 => {
                self.rate = u32::from(command[1]) << 8 | u32::from(command[2]);
                self.paired = false;
            }
            0x48 => self.block = word(1),
            0xB0..=0xCF => {
                let bits = if command[0] < 0xC0 { 16 } else { 8 };
                let block = word(2);
                self.begin(Transfer {
                    format: Format::Plain(bits, command[1] & 0x10 != 0),
                    stereo: command[1] & 0x20 != 0,
                    block,
                    left: block,
                    repeat: command[0] & 4 != 0,
                    record: command[0] & 8 != 0,
                });
            }
            0xD0 | 0xD5 => self.paused = true,
            0xD4 | 0xD6 => self.paused = false,
            0xD1 => self.speaker = true,
            0xD3 => self.speaker = false,
            0xD8 => self.replies.push_back(if self.speaker { 0xFF } else { 0 }),
            // The block that is playing is the last.
            0xD9 | 0xDA => {
                if let Some(t) = &mut self.transfer {
                    t.repeat = false;
                }
            }
            0xE0 => self.replies.push_back(!command[1]),
            0xE1 => self.replies.extend([4, 5]),
            0xE3 => self.replies.extend(b"COPYRIGHT (C) CREATIVE TECHNOLOGY LTD, 1992.\0"),
            0xE4 => self.test = command[1],
            0xE8 => self.replies.push_back(self.test),
            0xF2 | 0xF3 => {
                self.pending |= command[0] - 0xF1;
                return true;
            }
            _ => {}
        }
        false
    }

    fn begin(&mut self, transfer: Transfer) {
        if let Format::Packed(_) = transfer.format {
            self.step = 0;
        }
        self.unpacked.clear();
        self.paused = false;
        self.transfer = Some(transfer);
    }

    // --- Playing ------------------------------------------------------------------------

    /// The next sample, left and right, and whether to interrupt.
    pub fn sample(&mut self, dma: &mut Dma, ram: &mut [u8]) -> ([f32; 2], bool) {
        let mut interrupt = false;
        let running = self.transfer.filter(|_| !self.paused);
        if let Some(t) = running {
            let shared = if self.paired && t.stereo { 2.0 } else { 1.0 };
            self.along += f64::from(self.rate) / shared / RATE;
            while self.along >= 1.0 {
                self.along -= 1.0;
                self.last = self.current;
                interrupt |= self.next(dma, ram);
            }
        }
        let mut out = [0.0; 2];
        for (side, out) in out.iter_mut().enumerate() {
            let (a, b) = (self.last[side], self.current[side]);
            *out = (a + (b - a) * self.along as f32) * self.gains[side];
        }
        (out, interrupt)
    }

    /// Moves on by one sample. Returns whether to interrupt.
    fn next(&mut self, dma: &mut Dma, ram: &mut [u8]) -> bool {
        let mut interrupt = false;
        let sides = if self.transfer.is_some_and(|t| t.stereo) { 2 } else { 1 };
        for side in 0..sides {
            if self.unpacked.is_empty() {
                interrupt |= self.fetch(dma, ram);
            }
            // Without data the last level stays.
            if let Some(v) = self.unpacked.pop_front() {
                self.current[side] = v;
                if sides == 1 {
                    self.current[1] = v;
                }
            }
        }
        interrupt
    }

    /// Reads a byte or word of the transfer.
    fn fetch(&mut self, dma: &mut Dma, ram: &mut [u8]) -> bool {
        let Some(mut t) = self.transfer else { return false };
        let wide = matches!(t.format, Format::Plain(16, _));
        if t.format == Format::Silence {
            self.unpacked.push_back(0.0);
        } else {
            let Some(at) = dma.next(if wide { WIDE_DMA } else { DMA }) else { return false };
            let Some(data) = ram.get_mut(at..at + 2) else { return false };
            let quiet = matches!(t.format, Format::Plain(_, false));
            if t.record {
                match wide {
                    true => data.copy_from_slice(&[0, if quiet { 0x80 } else { 0 }]),
                    false => data[0] = if quiet { 0x80 } else { 0 },
                }
            }
            match t.format {
                _ if t.record => self.unpacked.push_back(0.0),
                Format::Plain(16, signed) => {
                    let v = i16::from_le_bytes([data[0], data[1]]);
                    let v = if signed { v } else { v ^ i16::MIN };
                    self.unpacked.push_back(f32::from(v) / 32768.0);
                }
                Format::Plain(_, signed) => {
                    let v = if signed { data[0] } else { data[0] ^ 0x80 };
                    self.unpacked.push_back(f32::from(v as i8) / 128.0);
                }
                Format::Packed(bits) => self.unpack(data[0], bits),
                Format::Silence => {}
            }
        }
        if t.left > 0 {
            t.left -= 1;
            self.transfer = Some(t);
            return false;
        }
        t.left = t.block;
        self.transfer = t.repeat.then_some(t);
        self.pending |= if wide { 2 } else { 1 };
        true
    }

    /// Each sample is a change of the level, in steps that grow after large changes.
    fn unpack(&mut self, data: u8, bits: u8) {
        let mut rest = data;
        for _ in 0..8 / bits + u8::from(bits == 3) {
            let code = rest >> (8 - bits);
            rest = rest.wrapping_shl(bits.into());
            let top = 1 << (bits - 1);
            let size = code & (top - 1);
            let change = i32::from(size) << (7 + self.step + if bits == 2 { 2 } else { 0 });
            self.level += if code & top != 0 { -change } else { change };
            self.level = self.level.clamp(-32768, 32767);
            if size >= 2 * bits - 3 {
                self.step = (self.step + 1).min(3);
            } else if size == 0 {
                self.step = self.step.saturating_sub(1);
            }
            self.unpacked.push_back(self.level as f32 / 32768.0);
        }
    }

    // --- The mixer ----------------------------------------------------------------------

    fn reset_mixer(&mut self) {
        self.mixer = [0; 256];
        // Master, voice and FM, each left and right.
        self.mixer[0x30..0x36].fill(0xF8);
        self.mixer[0x80] = 4;
        self.mixer[0x81] = 1 << DMA | 1 << WIDE_DMA;
        self.set_gains();
    }

    fn mixer_in(&self) -> u8 {
        let pair = |at: usize| self.mixer[at] & 0xF0 | self.mixer[at + 1] >> 4;
        match self.selected {
            0x22 => pair(0x30),
            0x04 => pair(0x32),
            0x26 => pair(0x34),
            0x82 => self.pending,
            n => self.mixer[usize::from(n)],
        }
    }

    fn mixer_out(&mut self, v: u8) {
        // The older cards' registers hold both sides, with fewer steps.
        let mut pair = |at: usize| {
            self.mixer[at] = v & 0xF0 | 8;
            self.mixer[at + 1] = v << 4 | 8;
        };
        match self.selected {
            0 => self.reset_mixer(),
            0x22 => pair(0x30),
            0x04 => pair(0x32),
            0x26 => pair(0x34),
            // Where the card is does not change.
            0x80..=0x82 => {}
            n => self.mixer[usize::from(n)] = v,
        }
        self.set_gains();
    }

    fn set_gains(&mut self) {
        // 2 dB per step.
        let gain = |at: usize| 10f32.powf((f32::from(self.mixer[at] >> 3) - 31.0) / 10.0);
        self.gains = std::array::from_fn(|i| gain(0x30 + i % 2) * gain(0x32 + i));
    }

    /// Volume of the FM synthesizer.
    pub fn fm_volume(&self) -> [f32; 2] {
        [self.gains[2], self.gains[3]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Card {
        b: Blaster,
        dma: Dma,
        ram: Vec<u8>,
    }

    impl Card {
        /// A card about to read memory from address 0 with a transfer of `n` units.
        fn new(data: &[u8], channel: u16, n: u8, mode: u8) -> Self {
            let mut c = Self { b: Blaster::new(), dma: Dma::new(), ram: vec![0; 0x2_0000] };
            c.ram[..data.len()].copy_from_slice(data);
            let (at, step) = if channel < 4 { (0, 1) } else { (0xC0, 2) };
            let (low, page) = (channel % 4, if channel < 4 { 0x83 } else { 0x8B });
            for (register, v) in [
                (12, 0),
                (11, mode | low as u8),
                (low * 2, 0),
                (low * 2, 0),
                (low * 2 + 1, n - 1),
                (low * 2 + 1, 0),
                (10, low as u8),
            ] {
                c.dma.write(at + register * step, v);
            }
            c.dma.write(page, 0);
            c
        }

        fn command(&mut self, bytes: &[u8]) {
            for b in bytes {
                self.b.write(0x22C, *b);
            }
        }

        /// Runs for some samples; what was heard on the left, and the number of interrupts.
        fn play(&mut self, n: usize) -> (Vec<[f32; 2]>, usize) {
            let all: Vec<_> = (0..n).map(|_| self.b.sample(&mut self.dma, &mut self.ram)).collect();
            (all.iter().map(|a| a.0).collect(), all.iter().filter(|a| a.1).count())
        }
    }

    #[test]
    fn is_found_and_named() {
        let mut b = Blaster::new();
        b.write(0x226, 1);
        b.write(0x226, 0);
        assert_eq!((b.read(0x22E), b.read(0x22A), b.read(0x22E)), (0xFF, 0xAA, 0x7F));
        b.write(0x22C, 0xE1);
        assert_eq!((b.read(0x22A), b.read(0x22A)), (4, 5));
        b.write(0x22C, 0xE0);
        b.write(0x22C, 0x55);
        assert_eq!(b.read(0x22A), 0xAA);
        assert!(b.write(0x22C, 0xF2));
        b.write(0x224, 0x82);
        assert_eq!(b.read(0x225), 1);
        b.read(0x22E);
        assert_eq!(b.read(0x225), 0);
    }

    #[test]
    fn plays_once_or_in_a_ring() {
        // 10 kHz, 8 bits, 100 bytes: about 497 of our samples.
        let mut c = Card::new(&[0xC0; 100], 1, 100, 0x48);
        c.command(&[0x40, 156, 0x14, 99, 0]);
        let (heard, interrupts) = c.play(600);
        assert_eq!((heard[300], interrupts), ([0.5; 2], 1));
        assert_eq!(c.play(2000).1, 0);

        let mut c = Card::new(&[0xC0; 100], 1, 100, 0x58);
        c.command(&[0x40, 156, 0x48, 49, 0, 0x1C]);
        assert!((19..=21).contains(&c.play(4972).1));
        c.command(&[0xD0]);
        assert_eq!(c.play(4972).1, 0);
        c.command(&[0xD4, 0xDA]);
        assert_eq!(c.play(4972).1, 1, "the last block");
    }

    #[test]
    fn sixteen_bits_in_stereo() {
        let data: Vec<u8> =
            [16384i16, -8192].repeat(50).iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut c = Card::new(&data, 5, 100, 0x48);
        c.command(&[0x41, 0x27, 0x10, 0xB0, 0x30, 99, 0]);
        let (heard, interrupts) = c.play(300);
        assert_eq!((heard[200], interrupts), ([0.5, -0.25], 1));
        // The left side 8 steps of 2 dB down.
        c.b.write(0x224, 0x32);
        c.b.write(0x225, 23 << 3);
        let left = c.play(1).0[0][0];
        assert!((left - 0.5 * 0.158).abs() < 0.001, "{left}");
    }

    #[test]
    fn unpacks() {
        let mut b = Blaster::new();
        b.unpack(0x7F, 4);
        // 7 up, then twice as much down.
        assert_eq!(b.unpacked.iter().map(|v| v * 256.0).collect::<Vec<_>>(), [7.0, -7.0]);
        b.unpack(0, 3);
        b.unpack(0, 2);
        assert_eq!(b.unpacked.len(), 2 + 3 + 4);
    }
}
