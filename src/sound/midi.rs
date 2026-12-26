//! Standard MIDI files, rendered with a small built-in synthesizer.

use std::f32::consts::TAU;

use super::Sound;

const RATE: u32 = 22050;
const MAX_SECONDS: f64 = 15.0 * 60.0;
/// Limits the work for one file, in samples summed over all notes.
const MAX_WORK: f64 = 400e6;
const DRUMS: u8 = 9;

struct Note {
    start: f64,
    end: f64,
    key: u8,
    velocity: u8,
    channel: u8,
    program: u8,
}

enum Event {
    On {
        channel: u8,
        key: u8,
        velocity: u8,
    },
    Off {
        channel: u8,
        key: u8,
    },
    Program {
        channel: u8,
        program: u8,
    },
    /// Microseconds per quarter note.
    Tempo(u32),
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        self.0.split_off(..n)
    }

    fn byte(&mut self) -> Option<u8> {
        self.0.split_off_first().copied()
    }

    fn number(&mut self, bytes: usize) -> Option<usize> {
        Some(self.take(bytes)?.iter().fold(0, |n, b| n << 8 | usize::from(*b)))
    }

    /// Seven bits per byte, up to four bytes.
    fn variable(&mut self) -> Option<usize> {
        let mut n = 0;
        for _ in 0..4 {
            let b = self.byte()?;
            n = n << 7 | usize::from(b & 0x7F);
            if b < 0x80 {
                return Some(n);
            }
        }
        None
    }
}

/// Appends the events of one track with their times in ticks. A track that breaks off is used
/// as far as it goes.
fn read_track(data: &[u8], out: &mut Vec<(u64, Event)>) -> Option<()> {
    let mut r = Reader(data);
    let (mut now, mut running) = (0u64, 0u8);
    while !r.0.is_empty() {
        now += r.variable()? as u64;
        let mut status = running;
        if *r.0.first()? >= 0x80 {
            status = r.byte()?;
        }
        let channel = status & 15;
        match status {
            0x80..=0xEF => {
                running = status;
                let a = r.byte()? & 0x7F;
                let b = if matches!(status >> 4, 0xC | 0xD) { 0 } else { r.byte()? & 0x7F };
                let event = match status >> 4 {
                    0x9 if b > 0 => Event::On { channel, key: a, velocity: b },
                    0x8 | 0x9 => Event::Off { channel, key: a },
                    0xC => Event::Program { channel, program: a },
                    _ => continue,
                };
                out.push((now, event));
            }
            0xFF => {
                let kind = r.byte()?;
                let len = r.variable()?;
                let body = r.take(len)?;
                match (kind, body) {
                    (0x51, [a, b, c]) => {
                        out.push((now, Event::Tempo(u32::from_be_bytes([0, *a, *b, *c]))));
                    }
                    (0x2F, _) => return Some(()),
                    _ => {}
                }
            }
            0xF0 | 0xF7 => {
                let len = r.variable()?;
                r.take(len)?;
            }
            _ => return None,
        }
    }
    Some(())
}

fn read_notes(data: &[u8]) -> Result<Vec<Note>, &'static str> {
    const DAMAGED: &str = "The file is not a valid MIDI file.";
    let mut r = Reader(data);
    if r.take(4) != Some(b"MThd") {
        return Err(DAMAGED);
    }
    let size = r.number(4).ok_or(DAMAGED)?;
    let mut head = Reader(r.take(size).ok_or(DAMAGED)?);
    let format = head.number(2).ok_or(DAMAGED)?;
    head.number(2).ok_or(DAMAGED)?;
    let division = head.number(2).ok_or(DAMAGED)?;
    if format > 1 || division == 0 || division >= 0x8000 {
        return Err("This kind of MIDI file is not supported.");
    }
    let mut events = Vec::new();
    while let (Some(id), Some(size)) = (r.take(4), r.number(4)) {
        let body = r.take(size.min(r.0.len())).unwrap_or_default();
        if id == b"MTrk" {
            read_track(body, &mut events);
        }
    }
    events.sort_by_key(|e| e.0); // stable: simultaneous events keep their order

    let (mut seconds, mut ticks, mut tempo) = (0.0, 0, 500_000);
    let mut programs = [0; 16];
    let mut held: Vec<Note> = Vec::new();
    let mut notes = Vec::new();
    for (at, event) in events {
        seconds += (at - ticks) as f64 * f64::from(tempo) / 1e6 / division as f64;
        ticks = at;
        if seconds > MAX_SECONDS {
            break;
        }
        match event {
            Event::Tempo(t) => tempo = t,
            Event::Program { channel, program } => programs[usize::from(channel)] = program,
            Event::On { channel, key, velocity } => {
                let program = programs[usize::from(channel)];
                held.push(Note { start: seconds, end: 0.0, key, velocity, channel, program });
            }
            Event::Off { channel, key } => {
                if let Some(i) = held.iter().position(|n| (n.channel, n.key) == (channel, key)) {
                    notes.push(Note { end: seconds, ..held.remove(i) });
                }
            }
        }
    }
    notes.extend(held.into_iter().map(|n| Note { end: seconds.max(n.start + 0.1), ..n }));
    if notes.is_empty() { Err("The file contains no music.") } else { Ok(notes) }
}

/// Strength of the first harmonics, and how fast the note dies away per second.
fn voice(program: u8) -> ([f32; 4], f32) {
    match program / 8 {
        0 | 1 => ([1.0, 0.4, 0.2, 0.1], 2.5),  // pianos, chimes
        2 => ([1.0, 0.7, 0.0, 0.5], 0.0),      // organs
        3 => ([1.0, 0.6, 0.3, 0.2], 3.0),      // guitars
        4 => ([1.0, 0.5, 0.2, 0.0], 1.5),      // basses
        5 | 6 => ([1.0, 0.5, 0.35, 0.2], 0.2), // strings, ensembles
        7 | 8 => ([1.0, 0.8, 0.6, 0.4], 0.3),  // brass, reeds
        9 => ([1.0, 0.15, 0.05, 0.0], 0.1),    // pipes
        _ => ([1.0, 0.3, 0.3, 0.1], 0.8),
    }
}

pub fn render(data: &[u8]) -> Result<Sound, &'static str> {
    const RELEASE: f32 = 0.08;
    let notes = read_notes(data)?;
    let work: f64 = notes.iter().map(|n| n.end - n.start + 0.3).sum::<f64>() * f64::from(RATE);
    if work > MAX_WORK {
        return Err("The file is too complex to be played.");
    }
    let rate = RATE as f32;
    let end = notes.iter().fold(0.0, |e: f64, n| e.max(n.end)) + 0.3;
    let mut mix = vec![0f32; (end * f64::from(RATE)) as usize];
    let sine: Vec<f32> = (0..1024).map(|i| (i as f32 / 1024.0 * TAU).sin()).collect();
    let mut noise = 0x2545_F491u32;
    for n in &notes {
        let out = &mut mix[(n.start * f64::from(RATE)) as usize..];
        let loud = (f32::from(n.velocity) / 127.0).powi(2);
        if n.channel == DRUMS {
            let bass = matches!(n.key, 35 | 36 | 41 | 43 | 45 | 47);
            // Cymbals ring longer than the rest.
            let fade = if n.key >= 49 && !matches!(n.key, 54 | 56) { 12.0 } else { 30.0 };
            for (i, s) in out.iter_mut().take(RATE as usize / 4).enumerate() {
                let t = i as f32 / rate;
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let hiss = noise as f32 / u32::MAX as f32 * 2.0 - 1.0;
                let wave = if bass { (TAU * 70.0 * t).sin() * 1.6 } else { hiss * 0.6 };
                *s += wave * loud * (-t * fade).exp();
            }
            continue;
        }
        let (harmonics, fade) = voice(n.program);
        let step = 440.0 * 2f32.powf((f32::from(n.key) - 69.0) / 12.0) / rate;
        let held = (n.end - n.start) as f32;
        let total = ((held + RELEASE) * rate) as usize;
        let (mut phase, mut level) = (0f32, loud);
        let fade = (-fade / rate).exp();
        for (i, s) in out.iter_mut().take(total).enumerate() {
            let t = i as f32 / rate;
            let edge = (t / 0.006).min(1.0) * ((held + RELEASE - t) / RELEASE).clamp(0.0, 1.0);
            let mut wave = 0.0;
            for (h, amount) in (1..).zip(harmonics) {
                if step * (h as f32) < 0.5 {
                    wave += amount * sine[(phase * h as f32 * 1024.0) as usize & 1023];
                }
            }
            *s += wave * level * edge;
            level *= fade;
            phase = (phase + step).fract();
        }
    }
    let peak = mix.iter().fold(1e-6, |p: f32, s| p.max(s.abs()));
    let samples = mix.iter().map(|s| (s / peak * 28000.0) as i16).collect();
    Ok(Sound { rate: RATE, channels: 1, samples })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(track: &[u8]) -> Vec<u8> {
        let mut out = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk".to_vec(); // 96 ticks per quarter
        out.extend((track.len() as u32).to_be_bytes());
        out.extend(track);
        out
    }

    #[test]
    fn times_and_running_status() {
        // Tempo 1 s per quarter; A4 for one quarter, then with running status C5 for a half.
        let track =
            b"\0\xFF\x51\x03\x0F\x42\x40\0\x90\x45\x40\x60\x45\0\0\x48\x40\x30\x48\0\0\xFF\x2F\0";
        let notes = read_notes(&file(track)).unwrap();
        let got: Vec<_> = notes.iter().map(|n| (n.key, n.start, n.end)).collect();
        assert_eq!(got, [(69, 0.0, 1.0), (72, 1.0, 1.5)]);
        let sound = render(&file(track)).unwrap();
        assert!((sound.seconds(sound.frames()) - 1.8).abs() < 0.01);
        // A4 crosses zero upwards 440 times a second.
        let second = &sound.samples[1000..1000 + RATE as usize / 2];
        let crossings = second.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        assert!((215..=225).contains(&crossings), "{crossings}");
    }

    #[test]
    fn damaged_files() {
        assert!(render(b"").is_err());
        assert!(render(b"MThd\0\0\0\x06\0\0").is_err());
        assert!(render(&file(b"\0\xFF\x2F\0")).is_err());
        // Broken off within a note: it is still played.
        assert!(render(&file(b"\0\x90\x45\x40\x60\x45")).is_ok());
        assert!(render(&file(&[0xFF; 64])).is_err());
    }
}
