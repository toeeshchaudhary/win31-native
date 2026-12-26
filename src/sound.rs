//! Digital sound: WAV files, simple editing, and playback through ALSA.
//!
//! `libasound` is loaded when first needed, so the program neither links to it nor requires it.

pub mod midi;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

/// Interleaved 16-bit samples.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sound {
    pub rate: u32,
    pub channels: usize,
    pub samples: Vec<i16>,
}

impl Sound {
    pub fn empty() -> Self {
        Self { rate: 22050, channels: 1, samples: Vec::new() }
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels
    }

    pub fn seconds(&self, frames: usize) -> f64 {
        frames as f64 / f64::from(self.rate)
    }

    /// Reads uncompressed 8 or 16 bit PCM, mono or stereo.
    pub fn from_wav(data: &[u8]) -> Result<Self, &'static str> {
        const DAMAGED: &str = "The file is not a valid WAVE file.";
        let u16_at =
            |d: &[u8], at: usize| Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?));
        let u32_at =
            |d: &[u8], at: usize| Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?));
        if data.get(..4) != Some(b"RIFF") || data.get(8..12) != Some(b"WAVE") {
            return Err(DAMAGED);
        }
        let (mut at, mut format) = (12, None);
        while let (Some(id), Some(size)) = (data.get(at..at + 4), u32_at(data, at + 4)) {
            let start = at + 8;
            let end = start.saturating_add(size as usize).min(data.len());
            let body = &data[start..end];
            match id {
                b"fmt " => {
                    let mut tag = u16_at(body, 0).ok_or(DAMAGED)?;
                    if tag == 0xFFFE {
                        tag = u16_at(body, 24).ok_or(DAMAGED)?; // extensible: the real tag
                    }
                    let channels = u16_at(body, 2).ok_or(DAMAGED)?;
                    let rate = u32_at(body, 4).ok_or(DAMAGED)?;
                    let bits = u16_at(body, 14).ok_or(DAMAGED)?;
                    if tag != 1 || !matches!(bits, 8 | 16) || !matches!(channels, 1 | 2) {
                        return Err("Only uncompressed 8 and 16 bit WAVE files can be used.");
                    }
                    if !(1000..=192_000).contains(&rate) {
                        return Err(DAMAGED);
                    }
                    format = Some((rate, usize::from(channels), bits));
                }
                b"data" => {
                    let (rate, channels, bits) = format.ok_or(DAMAGED)?;
                    let mut samples: Vec<i16> = if bits == 8 {
                        body.iter().map(|b| (i16::from(*b) - 128) << 8).collect()
                    } else {
                        body.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect()
                    };
                    samples.truncate(samples.len() / channels * channels);
                    return Ok(Self { rate, channels, samples });
                }
                _ => {}
            }
            at = end + (size as usize & 1);
        }
        Err(DAMAGED)
    }

    /// Always 16 bit.
    pub fn to_wav(&self) -> Vec<u8> {
        let size = self.samples.len() as u32 * 2;
        let block = self.channels as u32 * 2;
        let mut out = Vec::with_capacity(44 + size as usize);
        out.extend(b"RIFF");
        out.extend((36 + size).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend((self.channels as u16).to_le_bytes());
        out.extend(self.rate.to_le_bytes());
        out.extend((self.rate * block).to_le_bytes());
        out.extend((block as u16).to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend(size.to_le_bytes());
        out.extend(self.samples.iter().flat_map(|s| s.to_le_bytes()));
        out
    }

    // --- Editing ------------------------------------------------------------------------

    pub fn amplify(&mut self, factor: f32) {
        self.samples.iter_mut().for_each(|s| *s = (f32::from(*s) * factor) as i16);
    }

    pub fn reverse(&mut self) {
        let n = self.channels;
        self.samples.reverse();
        // That also swapped left and right.
        self.samples.chunks_mut(n).for_each(<[i16]>::reverse);
    }

    /// Adds a quieter copy, a fifth of a second late.
    pub fn echo(&mut self) {
        let delay = self.rate as usize / 5 * self.channels;
        for i in delay..self.samples.len() {
            let late = self.samples[i - delay] / 2;
            self.samples[i] = self.samples[i].saturating_add(late);
        }
    }

    /// Plays `num / den` times as fast.
    pub fn speed(&mut self, num: usize, den: usize) {
        self.resample(self.frames() * den / num);
    }

    fn resample(&mut self, frames: usize) {
        let (old, n) = (self.frames(), self.channels);
        let mut out = Vec::with_capacity(frames * n);
        for f in 0..frames {
            let at = f as f64 * old as f64 / frames as f64;
            let (i, part) = (at as usize, at.fract());
            let j = (i + 1).min(old - 1);
            for c in 0..n {
                let (a, b) =
                    (f64::from(self.samples[i * n + c]), f64::from(self.samples[j * n + c]));
                out.push((a + (b - a) * part) as i16);
            }
        }
        self.samples = out;
    }

    /// `other` in this sound's rate and channels.
    fn converted(&self, other: &Sound) -> Sound {
        let mut s = other.clone();
        if s.channels != self.channels {
            s.samples = if self.channels == 2 {
                s.samples.iter().flat_map(|v| [*v, *v]).collect()
            } else {
                let mean = |p: &[i16]| ((i32::from(p[0]) + i32::from(p[1])) / 2) as i16;
                s.samples.as_chunks::<2>().0.iter().map(|p| mean(p)).collect()
            };
            s.channels = self.channels;
        }
        if s.rate != self.rate {
            let frames = s.frames() as u64 * u64::from(self.rate) / u64::from(s.rate);
            s.resample(frames as usize);
            s.rate = self.rate;
        }
        s
    }

    pub fn insert(&mut self, frame: usize, other: &Sound) {
        if self.samples.is_empty() {
            *self = other.clone();
            return;
        }
        let at = frame.min(self.frames()) * self.channels;
        let other = self.converted(other);
        self.samples.splice(at..at, other.samples);
    }

    pub fn mix(&mut self, frame: usize, other: &Sound) {
        if self.samples.is_empty() {
            *self = other.clone();
            return;
        }
        let at = frame.min(self.frames()) * self.channels;
        let other = self.converted(other);
        self.samples.resize(self.samples.len().max(at + other.samples.len()), 0);
        for (s, o) in self.samples[at..].iter_mut().zip(other.samples) {
            *s = s.saturating_add(o);
        }
    }

    pub fn delete_before(&mut self, frame: usize) {
        self.samples.drain(..frame.min(self.frames()) * self.channels);
    }

    pub fn delete_after(&mut self, frame: usize) {
        self.samples.truncate(frame * self.channels);
    }
}

// --- Playback ---------------------------------------------------------------------------

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    done: AtomicBool,
    frame: AtomicUsize,
    error: Mutex<Option<String>>,
}

/// A sound being played in the background. Stops when dropped.
pub struct Player(Arc<Shared>);

impl Player {
    pub fn start(sound: Arc<Sound>, from: usize) -> Self {
        let shared = Arc::new(Shared::default());
        shared.frame.store(from, Ordering::Relaxed);
        let theirs = shared.clone();
        let run = move || {
            if let Err(e) = output::play(&sound, from, &theirs) {
                *theirs.error.lock().unwrap() = Some(e);
            }
            theirs.done.store(true, Ordering::Release);
        };
        if let Err(e) = thread::Builder::new().name("sound".into()).spawn(run) {
            *shared.error.lock().unwrap() = Some(e.to_string());
            shared.done.store(true, Ordering::Release);
        }
        Self(shared)
    }

    /// Frame being heard now.
    pub fn frame(&self) -> usize {
        self.0.frame.load(Ordering::Relaxed)
    }

    pub fn finished(&self) -> bool {
        self.0.done.load(Ordering::Acquire)
    }

    pub fn error(&self) -> Option<String> {
        self.0.error.lock().unwrap().take()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

/// Sound made while it plays, as by a running machine: 16 bits, left and right.
///
/// The device is opened at the first sound that is not silence. Without one, the machine is
/// mute.
pub struct Stream {
    rate: u32,
    queue: Option<Arc<Queue>>,
}

#[derive(Default)]
struct Queue {
    samples: Mutex<VecDeque<i16>>,
    stop: AtomicBool,
}

impl Stream {
    pub fn new(rate: u32) -> Self {
        Self { rate, queue: None }
    }

    #[cfg(test)]
    pub fn started(&self) -> bool {
        self.queue.is_some()
    }

    pub fn push(&mut self, samples: &[i16]) {
        if self.queue.is_none() && samples.iter().any(|s| *s != 0) {
            let queue = Arc::new(Queue::default());
            let (theirs, rate) = (queue.clone(), self.rate);
            let run = move || {
                if let Err(e) = output::stream(rate, &theirs) {
                    eprintln!("win31-native: {}", e.replace("\n\n", " "));
                }
                theirs.stop.store(true, Ordering::Relaxed);
            };
            // Without the thread there is no sound, and the queue stays short.
            let _ = thread::Builder::new().name("stream".into()).spawn(run);
            self.queue = Some(queue);
        }
        let Some(queue) = &self.queue else { return };
        let mut waiting = queue.samples.lock().unwrap();
        // More than a third of a second means that nobody listens or that we were held up.
        if waiting.len() < self.rate as usize * 2 / 3 && !queue.stop.load(Ordering::Relaxed) {
            waiting.extend(samples);
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if let Some(queue) = &self.queue {
            queue.stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Queue {
    /// Fills `out` with what is to be played next. `playing` is whether there was enough last
    /// time; after a gap we first let some gather.
    fn take(&self, out: &mut [i16], playing: &mut bool) {
        let mut waiting = self.samples.lock().unwrap();
        // The maker works in frames of a 60th of a second, or three pieces.
        let enough = out.len() * 5;
        *playing = waiting.len() >= if *playing { out.len() + 2 } else { enough };
        if !*playing {
            out.fill(0);
            return;
        }
        // The two clocks never agree exactly: one sample more or less is not heard.
        let n = if waiting.len() > enough * 2 { out.len() + 2 } else { out.len() };
        for (i, v) in waiting.drain(..n).enumerate() {
            if let Some(out) = out.get_mut(i) {
                *out = v;
            }
        }
    }
}

/// Tests make no noise: everything is "heard" at once.
#[cfg(test)]
mod output {
    use super::{Ordering, Queue, Shared, Sound};

    pub fn stream(_rate: u32, _queue: &Queue) -> Result<(), String> {
        Ok(())
    }

    pub fn play(sound: &Sound, _from: usize, shared: &Shared) -> Result<(), String> {
        shared.frame.store(sound.frames(), Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(not(test))]
mod output {
    use std::ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void};
    use std::ptr;
    use std::sync::LazyLock;

    use libloading::Library;

    use super::{Ordering, Queue, Shared, Sound};

    type Pcm = *mut c_void;

    /// The few functions needed, with the signatures in alsa/pcm.h.
    struct Alsa {
        open: unsafe extern "C" fn(*mut Pcm, *const c_char, c_int, c_int) -> c_int,
        set_params: unsafe extern "C" fn(Pcm, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int,
        write: unsafe extern "C" fn(Pcm, *const c_void, c_ulong) -> c_long,
        recover: unsafe extern "C" fn(Pcm, c_int, c_int) -> c_int,
        delay: unsafe extern "C" fn(Pcm, *mut c_long) -> c_int,
        drain: unsafe extern "C" fn(Pcm) -> c_int,
        drop: unsafe extern "C" fn(Pcm) -> c_int,
        close: unsafe extern "C" fn(Pcm) -> c_int,
        strerror: unsafe extern "C" fn(c_int) -> *const c_char,
        _library: Library,
    }

    static ALSA: LazyLock<Result<Alsa, String>> =
        LazyLock::new(|| load().map_err(|e| e.to_string()));

    fn load() -> Result<Alsa, libloading::Error> {
        // SAFETY: libasound is a plain C library, and the types above match its header.
        unsafe {
            let lib = Library::new("libasound.so.2")?;
            Ok(Alsa {
                open: *lib.get(b"snd_pcm_open\0")?,
                set_params: *lib.get(b"snd_pcm_set_params\0")?,
                write: *lib.get(b"snd_pcm_writei\0")?,
                recover: *lib.get(b"snd_pcm_recover\0")?,
                delay: *lib.get(b"snd_pcm_delay\0")?,
                drain: *lib.get(b"snd_pcm_drain\0")?,
                drop: *lib.get(b"snd_pcm_drop\0")?,
                close: *lib.get(b"snd_pcm_close\0")?,
                strerror: *lib.get(b"snd_strerror\0")?,
                _library: lib,
            })
        }
    }

    const PLAYBACK: c_int = 0;
    const S16_LE: c_int = 2;
    const INTERLEAVED: c_int = 3;
    const LATENCY_US: c_uint = 100_000;
    /// For sound that follows what the user does.
    const SHORT_LATENCY_US: c_uint = 50_000;

    struct Open(&'static Alsa, Pcm);

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: the handle is open, and not used again.
            unsafe { (self.0.close)(self.1) };
        }
    }

    fn check(alsa: &Alsa, code: c_int) -> Result<(), String> {
        if code >= 0 {
            return Ok(());
        }
        // SAFETY: returns a static string for any code.
        let why = unsafe { CStr::from_ptr((alsa.strerror)(code)) };
        Err(format!("The sound device cannot be used.\n\n{}", why.to_string_lossy()))
    }

    fn open(channels: usize, rate: u32, latency: c_uint) -> Result<Open, String> {
        let alsa = ALSA.as_ref().map_err(|e| format!("Sound is not available.\n\n{e}"))?;
        let mut pcm = ptr::null_mut();
        // SAFETY: valid pointers; the handle is used by this thread only, until `Open` is dropped.
        check(alsa, unsafe { (alsa.open)(&mut pcm, c"default".as_ptr(), PLAYBACK, 0) })?;
        let open = Open(alsa, pcm);
        check(alsa, unsafe {
            (alsa.set_params)(pcm, S16_LE, INTERLEAVED, channels as c_uint, rate, 1, latency)
        })?;
        Ok(open)
    }

    /// Plays what comes into the queue, or silence, until told to stop.
    pub fn stream(rate: u32, queue: &Queue) -> Result<(), String> {
        let open = open(2, rate, SHORT_LATENCY_US)?;
        let alsa = open.0;
        let mut piece = vec![0; (rate / 200) as usize * 2];
        let mut playing = false;
        while !queue.stop.load(Ordering::Relaxed) {
            queue.take(&mut piece, &mut playing);
            let mut rest = &piece[..];
            while !rest.is_empty() {
                let n = (rest.len() / 2) as c_ulong;
                // SAFETY: `rest` holds exactly `n` frames of two samples.
                let wrote = unsafe { (alsa.write)(open.1, rest.as_ptr().cast(), n) };
                if wrote < 0 {
                    check(alsa, unsafe { (alsa.recover)(open.1, wrote as c_int, 1) })?;
                } else {
                    rest = &rest[wrote as usize * 2..];
                }
            }
        }
        unsafe { (alsa.drop)(open.1) };
        Ok(())
    }

    pub fn play(sound: &Sound, from: usize, shared: &Shared) -> Result<(), String> {
        let open = open(sound.channels, sound.rate, LATENCY_US)?;
        let alsa = open.0;
        let check = |code| check(alsa, code);
        let (total, chunk) = (sound.frames(), (sound.rate / 40).max(1) as usize);
        let mut at = from;
        while at < total {
            if shared.stop.load(Ordering::Relaxed) {
                unsafe { (alsa.drop)(open.1) };
                return Ok(());
            }
            let n = chunk.min(total - at);
            let data = &sound.samples[at * sound.channels..(at + n) * sound.channels];
            // SAFETY: `data` holds exactly `n` frames.
            let wrote = unsafe { (alsa.write)(open.1, data.as_ptr().cast(), n as c_ulong) };
            if wrote < 0 {
                check(unsafe { (alsa.recover)(open.1, wrote as c_int, 1) })?;
                continue;
            }
            at += wrote as usize;
            let mut waiting = 0;
            if unsafe { (alsa.delay)(open.1, &mut waiting) } < 0 {
                waiting = 0;
            }
            let heard = at.saturating_sub(waiting.max(0) as usize).max(from);
            shared.frame.store(heard, Ordering::Relaxed);
        }
        unsafe { (alsa.drain)(open.1) };
        shared.frame.store(total, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mono(samples: &[i16]) -> Sound {
        Sound { rate: 10, channels: 1, samples: samples.to_vec() }
    }

    #[test]
    fn wav_files() {
        let ding = Sound::from_wav(include_bytes!("../assets/wav/DING.WAV")).unwrap();
        assert!(ding.frames() > 1000);
        assert_eq!(Sound::from_wav(&ding.to_wav()).unwrap(), ding);
        for bad in
            [&b""[..], b"RIFF", b"RIFF\0\0\0\0WAVEdata\xff\xff\xff\xff", &ding.to_wav()[..30]]
        {
            assert!(Sound::from_wav(bad).is_err());
        }
        let mut compressed = ding.to_wav();
        compressed[20] = 2;
        assert!(Sound::from_wav(&compressed).unwrap_err().contains("uncompressed"));
    }

    #[test]
    fn a_stream_survives_gaps_and_drift() {
        let q = Queue::default();
        let put = |n: usize| q.samples.lock().unwrap().extend(vec![5; n]);
        let mut playing = false;
        let mut piece = [1i16; 20];
        put(60);
        q.take(&mut piece, &mut playing);
        assert_eq!((piece, playing), ([0; 20], false), "gathers some first");
        put(60);
        for _ in 0..5 {
            q.take(&mut piece, &mut playing);
            assert_eq!((piece, playing), ([5; 20], true));
        }
        q.take(&mut piece, &mut playing);
        assert_eq!((piece, playing), ([0; 20], false));
        // Too much waits: one pair more is taken than played.
        put(300);
        q.take(&mut piece, &mut playing);
        assert_eq!(q.samples.lock().unwrap().len(), 320 - 22);

        let mut s = Stream::new(100);
        s.push(&[0; 10]);
        assert!(s.queue.is_none(), "silence needs no device");
        s.push(&[1; 10]);
        assert!(s.queue.is_some());
    }

    #[test]
    fn editing() {
        let mut s = mono(&[1, 2, 3, 4]);
        s.reverse();
        assert_eq!(s.samples, [4, 3, 2, 1]);
        s.insert(2, &mono(&[9]));
        assert_eq!(s.samples, [4, 3, 9, 2, 1]);
        s.mix(4, &mono(&[10, i16::MAX]));
        assert_eq!(s.samples, [4, 3, 9, 2, 11, i16::MAX]);
        s.delete_before(1);
        s.delete_after(3);
        assert_eq!(s.samples, [3, 9, 2]);
        s.amplify(2.0);
        assert_eq!(s.samples, [6, 18, 4]);
        s.speed(1, 2);
        assert_eq!(s.samples, [6, 12, 18, 11, 4, 4]);
        s.speed(2, 1);
        assert_eq!(s.samples, [6, 18, 4]);
        s.amplify(20000.0);
        assert_eq!(s.samples, [i16::MAX; 3]);
        let mut e = mono(&[100, 0, 0, 0]);
        e.echo();
        assert_eq!(e.samples, [100, 0, 50, 0]);
        let mut stereo = Sound { rate: 10, channels: 2, samples: vec![1, 2, 3, 4] };
        stereo.reverse();
        assert_eq!(stereo.samples, [3, 4, 1, 2]);
        stereo.insert(9, &Sound { rate: 5, channels: 1, samples: vec![8] });
        assert_eq!(stereo.samples, [3, 4, 1, 2, 8, 8, 8, 8]);
        let mut none = Sound::empty();
        none.speed(2, 1);
        none.echo();
        assert_eq!(none.frames(), 0);
    }
}
