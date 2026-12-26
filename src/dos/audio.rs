//! Everything that makes sound: the PC speaker, the FM synthesizer and the digital channel,
//! mixed into one stream.

use super::blaster::{self, Blaster};
use super::dma::Dma;
use super::fm::Fm;

/// The FM chip's rate is that of the timer chip divided by 24.
pub const RATE: u32 = 49_716;
const TICKS: u64 = 24;

pub struct Audio {
    pub dma: Dma,
    pub blaster: Blaster,
    pub fm: Fm,
    /// When the next sample is due.
    next: u64,
    /// What the speaker did since the last sample: until when it is known, and for how many
    /// ticks its cone was out.
    pub speaker_known: u64,
    pub speaker_out: u32,
    /// Mean position of the cone, which is not heard.
    rest: f32,
    /// Samples of left and right, taken away every frame.
    pub out: Vec<i16>,
}

impl Audio {
    pub fn new() -> Self {
        Self {
            dma: Dma::new(),
            blaster: Blaster::new(),
            fm: Fm::new(),
            next: TICKS,
            speaker_known: 0,
            speaker_out: 0,
            rest: 0.0,
            out: Vec::new(),
        }
    }

    /// Whether the card or the synthesizer answers at a port.
    pub fn has(port: u16) -> bool {
        matches!(port, blaster::PORT..=0x22F | 0x388..=0x38B)
    }

    /// Which of the synthesizer's four ports it is: there are three sets of them.
    fn fm_port(port: u16) -> Option<u16> {
        match port - port % 16 {
            blaster::PORT if port & 15 < 4 || port & 14 == 8 => Some(port & 3),
            0x380 => Some(port & 3),
            _ => None,
        }
    }

    pub fn read(&mut self, port: u16, now: u64) -> u8 {
        match Self::fm_port(port) {
            Some(n) if n & 1 == 0 => self.fm.status(now),
            Some(_) => 0xFF,
            None => self.blaster.read(port),
        }
    }

    /// Returns whether the card interrupts.
    pub fn write(&mut self, port: u16, v: u8, now: u64) -> bool {
        match Self::fm_port(port) {
            Some(n) => {
                self.fm.write(n, v, now);
                false
            }
            None => self.blaster.write(port, v),
        }
    }

    pub fn due(&self, now: u64) -> bool {
        now >= self.next
    }

    /// Makes the sample that is due. Returns whether the card interrupts.
    pub fn sample(&mut self, ram: &mut [u8]) -> bool {
        self.next += TICKS;
        let cone = std::mem::take(&mut self.speaker_out) as f32 / TICKS as f32;
        self.rest += (cone - self.rest) * 0.002;
        let speaker = (cone - self.rest) * 0.3;
        let fm = self.fm.sample();
        let volume = self.blaster.fm_volume();
        let (voice, interrupt) = self.blaster.sample(&mut self.dma, ram);
        for side in 0..2 {
            let v = speaker + fm[side] * volume[side] + voice[side] * 0.7;
            self.out.push((v * 32767.0) as i16);
        }
        // Nobody takes them in tests.
        if self.out.len() > 40 * RATE as usize {
            self.out.clear();
        }
        interrupt
    }
}
