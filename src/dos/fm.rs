//! The FM synthesizer of AdLib and Sound Blaster cards (Yamaha YM3812 and YMF262).
//!
//! Written from the chips' documented behaviour: 36 operators, each a phase counter, a waveform
//! and an envelope, joined in pairs or fours. Levels are kept in the chip's unit of 0.1875 dB.

use std::f64::consts::TAU;
use std::sync::LazyLock;

/// Samples per second.
pub const RATE: f64 = 49_716.0;
/// The quietest envelope level: 96 dB below the loudest.
const SILENT: f32 = 511.0;

struct Tables {
    waves: [[f32; 1024]; 8],
    gain: [f32; 1024],
}

static TABLES: LazyLock<Box<Tables>> = LazyLock::new(|| {
    let mut t = Box::new(Tables { waves: [[0.0; 1024]; 8], gain: [0.0; 1024] });
    for i in 0..1024 {
        let sine = |turns: f64| (turns * TAU).sin() as f32;
        let at = (i as f64 + 0.5) / 1024.0;
        let (first, quarter) = (i < 512, i % 512 < 256);
        let wave = [
            sine(at),
            if first { sine(at) } else { 0.0 },
            sine(at).abs(),
            if quarter { sine(at).abs() } else { 0.0 },
            if first { sine(2.0 * at) } else { 0.0 },
            if first { sine(2.0 * at).abs() } else { 0.0 },
            if first { 1.0 } else { -1.0 },
            // Falls by 96 dB in each half; the second half runs backwards.
            {
                let steps = if first { i } else { 1023 - i };
                let v = 2f32.powf(-(steps as f32) / 32.0);
                if first { v } else { -v }
            },
        ];
        for (table, v) in t.waves.iter_mut().zip(wave) {
            table[i] = v;
        }
        t.gain[i] = if i < SILENT as usize { 10f32.powf(-0.1875 * i as f32 / 20.0) } else { 0.0 };
    }
    t
});

#[derive(Clone, Copy, Default, PartialEq)]
enum Stage {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
}

#[derive(Clone, Copy)]
struct Operator {
    /// Registers 20h, 40h, 60h, 80h and E0h.
    flags: u8,
    level: u8,
    attack_decay: u8,
    sustain_release: u8,
    wave: u8,
    /// Who holds the key: bit 0 the channel, bit 1 the drum register.
    keys: u8,

    stage: Stage,
    envelope: f32,
    /// What attack leaves of the level, and what the later stages add, per sample.
    attack: f32,
    decay: f32,
    release: f32,
    /// Level from volume and key scaling.
    base: f32,
    /// 2^19 is one turn.
    phase: u32,
    /// Last two outputs, for feedback.
    before: [f32; 2],
}

impl Operator {
    const NEW: Self = Self {
        flags: 0,
        level: 0,
        attack_decay: 0,
        sustain_release: 0,
        wave: 0,
        keys: 0,
        stage: Stage::Release,
        envelope: SILENT,
        attack: 1.0,
        decay: 0.0,
        release: 0.0,
        base: 0.0,
        phase: 0,
        before: [0.0; 2],
    };

    fn key(&mut self, who: u8, down: bool) {
        let before = self.keys;
        self.keys = if down { before | who } else { before & !who };
        if before == 0 && self.keys != 0 {
            self.stage = Stage::Attack;
            self.phase = 0;
        } else if before != 0 && self.keys == 0 {
            self.stage = Stage::Release;
        }
    }

    /// Works out speeds and level after a register or the pitch has changed.
    fn update(&mut self, pitch: &Pitch) {
        let scale = if self.flags & 0x10 != 0 { pitch.scale } else { pitch.scale >> 2 };
        // Envelope steps per sample: 512 steps take 39.28 s at rate 4, and every 4 rates halve
        // the time.
        let steps = |rate: u8| {
            if rate == 0 {
                return 0.0;
            }
            let rate = (rate * 4 + scale).min(60);
            let octave = f64::from(rate / 4) - 1.0;
            512.0 / (39.280_64 * RATE) * octave.exp2() * (1.0 + f64::from(rate % 4) / 4.0)
        };
        let speed = self.attack_decay >> 4;
        self.attack = if speed > 0 && speed * 4 + scale >= 60 {
            0.0
        } else {
            0.875f64.powf(steps(speed)) as f32
        };
        self.decay = steps(self.attack_decay & 15) as f32;
        self.release = steps(self.sustain_release & 15) as f32;
        let scaling = match self.level >> 6 {
            0 => 0.0,
            1 => pitch.quieter / 2.0,
            2 => pitch.quieter / 4.0,
            _ => pitch.quieter,
        };
        self.base = f32::from(self.level & 0x3F) * 4.0 + scaling;
    }

    fn step_envelope(&mut self) {
        match self.stage {
            Stage::Attack => {
                // The offset makes it end, after the time in the data sheet.
                self.envelope = (self.envelope + 3.8) * self.attack - 3.8;
                if self.envelope <= 0.0 {
                    self.envelope = 0.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                let sustain = match self.sustain_release >> 4 {
                    15 => 31.0 * 16.0,
                    n => f32::from(n) * 16.0,
                };
                self.envelope += self.decay;
                if self.envelope >= sustain {
                    self.envelope = sustain;
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain if self.flags & 0x20 != 0 => {}
            Stage::Sustain | Stage::Release => {
                self.envelope = (self.envelope + self.release).min(SILENT);
            }
        }
    }

    /// Output at a phase in 1024ths of a turn.
    fn sound(&self, t: &Tables, phase: u32, tremolo: f32, waves: u8) -> f32 {
        let tremolo = if self.flags & 0x80 != 0 { tremolo } else { 0.0 };
        let level = (self.envelope + self.base + tremolo) as usize;
        t.waves[usize::from(self.wave & waves)][phase as usize & 1023] * t.gain[level.min(1023)]
    }

    /// Next output, with the phase shifted by `shift` turns.
    fn run(&mut self, chip: &Shared, pitch: &Pitch, shift: f32) -> f32 {
        let now = self.phase >> 9;
        self.advance(chip, pitch);
        let v = if self.stage == Stage::Release && self.envelope >= SILENT {
            0.0
        } else {
            let phase = now.wrapping_add((shift * 1024.0) as i32 as u32);
            self.sound(chip.tables, phase, chip.tremolo, chip.waves)
        };
        self.before = [v, self.before[0]];
        v
    }

    fn advance(&mut self, chip: &Shared, pitch: &Pitch) {
        self.step_envelope();
        let mut number = i32::from(pitch.number);
        if self.flags & 0x40 != 0 {
            number += ((number >> 7) * chip.vibrato) >> 2;
        }
        const TIMES: [u32; 16] = [1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 20, 24, 24, 30, 30];
        let base = (number.max(0) as u32) << pitch.block >> 1;
        let step = (base * TIMES[usize::from(self.flags & 15)]) >> 1;
        self.phase = self.phase.wrapping_add(step) & 0x7_FFFF;
    }
}

/// What all operators see during one sample.
struct Shared {
    tables: &'static Tables,
    tremolo: f32,
    /// -4 to 4 quarters of the depth.
    vibrato: i32,
    waves: u8,
}

#[derive(Clone, Copy, Default)]
struct Pitch {
    number: u16,
    block: u8,
    /// Speeds envelopes up, 0 to 15.
    scale: u8,
    /// Level that the steepest key scaling adds.
    quieter: f32,
}

#[derive(Clone, Copy, Default)]
struct Channel {
    pitch: Pitch,
    /// Register C0h: outputs, feedback, connection.
    control: u8,
}

pub struct Fm {
    operators: [Operator; 36],
    channels: [Channel; 18],
    registers: Box<[u8; 512]>,
    selected: usize,
    clock: u32,
    noise: u32,
    /// When each of the two timers runs out, in ticks of the PC's timer chip.
    due: [Option<u64>; 2],
}

/// First and second operator of a channel.
fn pair(channel: usize) -> [usize; 2] {
    let (bank, c) = (channel / 9, channel % 9);
    let first = bank * 18 + c / 3 * 6 + c % 3;
    [first, first + 3]
}

impl Fm {
    pub fn new() -> Self {
        Self {
            operators: [Operator::NEW; 36],
            channels: [Channel::default(); 18],
            registers: Box::new([0; 512]),
            selected: 0,
            clock: 0,
            noise: 1,
            due: [None; 2],
        }
    }

    /// `port` is 0 to 3: number and value for each half of the registers.
    pub fn write(&mut self, port: u16, v: u8, now: u64) {
        if port & 1 == 0 {
            self.selected = usize::from(port & 2) << 7 | usize::from(v);
        } else {
            self.set(self.selected, v, now);
        }
    }

    pub fn status(&self, now: u64) -> u8 {
        let masks = self.registers[4];
        let over =
            |i: usize, mask: u8| masks & mask == 0 && self.due[i].is_some_and(|due| now >= due);
        match (over(0, 0x40), over(1, 0x20)) {
            (false, false) => 0,
            (a, b) => 0x80 | u8::from(a) << 6 | u8::from(b) << 5,
        }
    }

    fn is_new(&self) -> bool {
        self.registers[0x105] & 1 != 0
    }

    fn set(&mut self, register: usize, v: u8, now: u64) {
        let old = self.registers[register];
        let (bank, low) = (register >> 8, register & 0xFF);
        if register == 4 {
            if v & 0x80 != 0 {
                // Clears the flags; the timers keep running.
                for (i, unit) in [(0, 80), (1, 320)] {
                    if self.due[i].is_some_and(|due| now >= due) {
                        self.due[i] = Some(now + self.timer(i, unit));
                    }
                }
                return;
            }
            for (i, unit) in [(0, 80), (1, 320)] {
                if v >> i & 1 == 0 {
                    self.due[i] = None;
                } else if old >> i & 1 == 0 {
                    self.due[i] = Some(now + self.timer(i, unit));
                }
            }
        }
        self.registers[register] = v;
        match low {
            0x08 if bank == 0 => (0..18).for_each(|c| self.set_pitch(c)),
            0x20..=0x95 | 0xE0..=0xF5 => {
                let slot = low & 0x1F;
                if slot & 7 > 5 || slot > 0x15 {
                    return;
                }
                let i = bank * 18 + slot / 8 * 6 + slot % 8;
                let o = &mut self.operators[i];
                match low >> 5 {
                    1 => o.flags = v,
                    2 => o.level = v,
                    3 => o.attack_decay = v,
                    4 => o.sustain_release = v,
                    _ => o.wave = v & 7,
                }
                let pitch = self.channels[self.channel_of(i)].pitch;
                self.operators[i].update(&pitch);
            }
            0xBD if bank == 0 => {
                let on = v & 0x20 != 0;
                for (bit, operators) in
                    [(4, &[12, 15][..]), (3, &[16]), (2, &[14]), (1, &[17]), (0, &[13])]
                {
                    for o in operators {
                        self.operators[*o].key(2, on && v >> bit & 1 != 0);
                    }
                }
            }
            0xA0..=0xA8 | 0xB0..=0xB8 => {
                let c = bank * 9 + (low & 15);
                self.set_pitch(c);
                if low >= 0xB0 {
                    for channel in [Some(c), self.partner(c)].into_iter().flatten() {
                        for o in pair(channel) {
                            self.operators[o].key(1, v & 0x20 != 0);
                        }
                    }
                }
            }
            0xC0..=0xC8 => self.channels[bank * 9 + (low & 15)].control = v,
            _ => {}
        }
    }

    /// Length of a timer, in ticks of the PC's timer chip.
    fn timer(&self, i: usize, unit: u64) -> u64 {
        (256 - u64::from(self.registers[2 + i])) * unit * super::bus::PIT_RATE / 1_000_000
    }

    fn channel_of(&self, operator: usize) -> usize {
        operator / 18 * 9 + operator % 18 / 6 * 3 + operator % 3
    }

    /// The channel that lends its operators to this one for a sound of four.
    fn partner(&self, c: usize) -> Option<usize> {
        let bit = c / 9 * 3 + c % 9;
        let joined = c % 9 < 3 && self.is_new() && self.registers[0x104] >> bit & 1 != 0;
        joined.then_some(c + 3)
    }

    fn set_pitch(&mut self, c: usize) {
        let at = c / 9 * 0x100 + c % 9;
        let high = self.registers[0xB0 + at];
        let number = u16::from(self.registers[0xA0 + at]) | u16::from(high & 3) << 8;
        let block = high >> 2 & 7;
        let bit = if self.registers[8] & 0x40 != 0 { 8 } else { 9 };
        let top = f32::from(number >> 6);
        // 6 dB per octave.
        let quieter = if top == 0.0 {
            0.0
        } else {
            let octaves = (8.0 * top.log2()).ceil() * 4.0 + 128.0;
            (octaves - 32.0 * f32::from(8 - block)).max(0.0)
        };
        let scale = block << 1 | (number >> bit & 1) as u8;
        let pitch = Pitch { number, block, scale, quieter };
        for channel in [Some(c), self.partner(c)].into_iter().flatten() {
            self.channels[channel].pitch = pitch;
            for o in pair(channel) {
                self.operators[o].update(&pitch);
            }
        }
    }

    /// The next sample, left and right; one voice at full volume is 1/8.
    pub fn sample(&mut self) -> [f32; 2] {
        self.clock = self.clock.wrapping_add(1);
        let bit = (self.noise ^ self.noise >> 14) & 1;
        self.noise = self.noise >> 1 | bit << 22;
        let deep = self.registers[0xBD];
        // A triangle of 3.7 Hz, 1 or 4.8 dB deep.
        let at = (self.clock / 64 % 210) as f32 / 105.0;
        let depth = if deep & 0x80 != 0 { 25.6 } else { 5.3 };
        const SWING: [i32; 8] = [0, 2, 4, 2, 0, -2, -4, -2];
        let vibrato = SWING[(self.clock / 1024 % 8) as usize];
        let new = self.is_new();
        let chip = Shared {
            tables: &TABLES,
            tremolo: depth * (1.0 - (at - 1.0).abs()),
            vibrato: if deep & 0x40 != 0 { vibrato } else { vibrato / 2 },
            waves: if new { 7 } else { 3 },
        };
        let drums = deep & 0x20 != 0;
        let mut out = [0.0; 2];
        for c in 0..18 {
            let lent = c % 9 >= 3 && c % 9 < 6 && self.partner(c - 3).is_some();
            if !lent {
                let v = if drums && (6..9).contains(&c) {
                    self.drum(&chip, c)
                } else {
                    self.voice(&chip, c)
                };
                let sides = if new { self.channels[c].control >> 4 } else { 3 };
                for (side, out) in out.iter_mut().enumerate() {
                    if sides >> side & 1 != 0 {
                        *out += v / 8.0;
                    }
                }
            }
        }
        out
    }

    /// The first operator of a channel, which shifts its own phase.
    fn first(&mut self, chip: &Shared, c: usize) -> f32 {
        let Channel { pitch, control } = self.channels[c];
        let o = &mut self.operators[pair(c)[0]];
        let shift = match control >> 1 & 7 {
            0 => 0.0,
            // At most two turns.
            n => (o.before[0] + o.before[1]) * f32::from(1u8 << n) / 128.0,
        };
        o.run(chip, &pitch, shift)
    }

    fn voice(&mut self, chip: &Shared, c: usize) -> f32 {
        let Channel { pitch, control } = self.channels[c];
        // An operator shifts the next one by up to four turns.
        const DEPTH: f32 = 4.0;
        let a = self.first(chip, c);
        let second = pair(c)[1];
        let partner = self.partner_control(c);
        let mut run = |o: usize, by: f32| self.operators[o].run(chip, &pitch, by * DEPTH);
        let Some(partner) = partner else {
            return match control & 1 {
                0 => run(second, a),
                _ => a + run(second, 0.0),
            };
        };
        let [third, fourth] = pair(c + 3);
        match (control & 1, partner & 1) {
            (0, 0) => {
                let b = run(second, a);
                let c = run(third, b);
                run(fourth, c)
            }
            (0, _) => {
                let b = run(second, a);
                let c = run(third, 0.0);
                b + run(fourth, c)
            }
            (_, 0) => {
                let b = run(second, 0.0);
                let c = run(third, b);
                a + run(fourth, c)
            }
            _ => {
                let b = run(second, 0.0);
                a + run(third, b) + run(fourth, 0.0)
            }
        }
    }

    /// Channels 6 to 8 as five drums, which are twice as loud.
    fn drum(&mut self, chip: &Shared, c: usize) -> f32 {
        let pitch = self.channels[c].pitch;
        if c == 6 {
            let a = self.first(chip, c);
            let by = if self.channels[c].control & 1 == 0 { a * 4.0 } else { 0.0 };
            return 2.0 * self.operators[15].run(chip, &pitch, by);
        }
        if c == 8 {
            let tom = self.operators[14].run(chip, &pitch, 0.0);
            return 2.0 * tom + 2.0 * self.metal(chip, 17, &pitch);
        }
        let hat = self.metal(chip, 13, &pitch);
        2.0 * hat + 2.0 * self.metal(chip, 16, &pitch)
    }

    /// Hi-hat, snare and cymbal: their phases are made of bits of the hi-hat's and the
    /// cymbal's, and noise.
    fn metal(&mut self, chip: &Shared, o: usize, pitch: &Pitch) -> f32 {
        let (hat, cymbal) = (self.operators[13].phase >> 9, self.operators[17].phase >> 9);
        let bit = |v: u32, n: u32| v >> n & 1;
        let ring = (bit(hat, 2) ^ bit(hat, 7))
            | (bit(hat, 3) ^ bit(cymbal, 5))
            | (bit(cymbal, 3) ^ bit(cymbal, 5));
        let noise = self.noise & 1;
        let phase = match o {
            13 => ring << 9 | if ring ^ noise != 0 { 0xD0 } else { 0x34 },
            16 => bit(hat, 8) << 9 | (bit(hat, 8) ^ noise) << 8,
            _ => ring << 9 | 0x80,
        };
        let o = &mut self.operators[o];
        o.advance(chip, pitch);
        o.sound(chip.tables, phase, chip.tremolo, chip.waves)
    }

    fn partner_control(&self, c: usize) -> Option<u8> {
        self.partner(c).map(|p| self.channels[p].control)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chip(registers: &[(usize, u8)]) -> Fm {
        let mut fm = Fm::new();
        for (r, v) in registers {
            fm.set(*r, *v, 0);
        }
        fm
    }

    fn play(fm: &mut Fm, n: usize) -> Vec<f32> {
        (0..n).map(|_| fm.sample()[0]).collect()
    }

    fn loudest(v: &[f32]) -> f32 {
        v.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    /// A plain sine: first operator silent, second at once at full level.
    const SINE: [(usize, u8); 7] = [
        (0x40, 0x3F),
        (0x23, 0x21),
        (0x43, 0),
        (0x63, 0xF0),
        (0x83, 0x05),
        (0xA0, 0x44),
        (0xB0, 0x32),
    ];

    #[test]
    fn plays_the_right_note() {
        let mut fm = chip(&SINE);
        let v = play(&mut fm, 49716);
        // Number 244h in block 4 is 580 * 49716 / 2^16 Hz.
        let rises = v.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((439..=441).contains(&rises), "{rises} Hz");
        assert!((loudest(&v) - 0.125).abs() < 0.002);
        // One step of the volume register is 0.75 dB.
        fm.set(0x43, 8, 0);
        assert!((loudest(&play(&mut fm, 4000)) - 0.0626).abs() < 0.001);
    }

    #[test]
    fn envelopes_take_the_documented_time() {
        // Attack 4 takes 353 ms, release 6 takes 1.2 s to 96 dB.
        let mut fm = chip(&SINE);
        fm.set(0xB0, 0x12, 0);
        play(&mut fm, 50_000);
        fm.set(0x63, 0x40, 0);
        fm.set(0x83, 0x06, 0);
        fm.set(0xB0, 0x32, 0);
        // The pitch adds 2 to the rate, so half again as fast.
        let full = |fm: &Fm| fm.operators[3].envelope;
        let samples = (0..60_000).take_while(|_| {
            fm.sample();
            full(&fm) > 0.0
        });
        let ms = samples.count() as f64 / RATE * 1000.0;
        assert!((ms - 353.28 / 1.5).abs() < 12.0, "{ms} ms");
        fm.set(0xB0, 0x12, 0);
        let mut n = 0;
        while full(&fm) < SILENT {
            fm.sample();
            n += 1;
        }
        let ms = f64::from(n) / RATE * 1000.0;
        assert!((ms - 1227.52 / 1.5).abs() < 20.0, "{ms} ms");
        assert_eq!(loudest(&play(&mut fm, 100)), 0.0);
    }

    #[test]
    fn modulation_drums_and_four_operators() {
        let mut fm = chip(&SINE);
        let plain = play(&mut fm, 2000);
        fm = chip(&SINE);
        for (r, v) in [(0x20, 0x21), (0x40, 0x10), (0x60, 0xF0), (0xC0, 0x0E), (0xB0, 0x12)] {
            fm.set(r, v, 0);
        }
        fm.set(0xB0, 0x32, 0);
        let rich = play(&mut fm, 2000);
        let change = |v: &[f32]| v.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>();
        assert!(change(&rich) > 2.0 * change(&plain));

        let mut fm = chip(&[(0x51, 0), (0x71, 0xF8), (0x91, 0xF8), (0xA7, 0x57), (0xB7, 0x0A)]);
        for r in [0x54, 0x74, 0x94] {
            fm.set(r, if r == 0x54 { 0 } else { 0xF8 }, 0);
        }
        assert_eq!(loudest(&play(&mut fm, 100)), 0.0);
        fm.set(0xBD, 0x28, 0);
        assert!(loudest(&play(&mut fm, 1000)) > 0.1, "snare");

        // Channel 0 with 3: the key of the first sounds the fourth operator, on the left only.
        let mut fm = chip(&[(0x105, 1), (0x104, 1), (0xC0, 0x11), (0xC3, 0x01)]);
        for slot in [0, 3, 8, 11] {
            fm.set(0x20 + slot, 0x21, 0);
            fm.set(0x40 + slot, if slot == 11 { 0 } else { 0x3F }, 0);
            fm.set(0x60 + slot, 0xF0, 0);
        }
        fm.set(0xA0, 0x44, 0);
        fm.set(0xB0, 0x32, 0);
        let both: Vec<[f32; 2]> = (0..500).map(|_| fm.sample()).collect();
        assert!(both.iter().any(|v| v[0].abs() > 0.1));
        assert!(both.iter().all(|v| v[1] == 0.0));
    }

    #[test]
    fn is_found_by_its_timer() {
        let mut fm = Fm::new();
        for (r, v) in [(4, 0x60), (4, 0x80)] {
            fm.set(r, v, 0);
        }
        assert_eq!(fm.status(1000), 0);
        fm.set(2, 0xFF, 1000);
        fm.set(4, 0x21, 1000);
        assert_eq!(fm.status(1050), 0);
        assert_eq!(fm.status(1100), 0xC0);
        fm.set(4, 0x60, 1200);
        fm.set(4, 0x80, 1200);
        assert_eq!(fm.status(5000), 0);
    }
}
