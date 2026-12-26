//! Runs real MS-DOS and Windows 3.1 programs inside this process.
//!
//! The machine is the Rust-DOS emulator, a libretro core: a shared library with a small C
//! interface. It has its own DOS and its own Windows, so 16-bit Windows programs start from a
//! generated `AUTOEXEC` like DOS ones. We feed it input and call it once per frame; it hands
//! back a picture. Drives are the partition directories themselves, so what a program saves is
//! really saved.

use std::env;
use std::ffi::{CStr, CString, c_char, c_void};
use std::fs as host;
use std::io::Read;
use std::marker::PhantomData;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use libloading::Library;
use minifb::Key;

use crate::ctx::RealProgram;
use crate::fs::{self, FileSystem};
use crate::gfx::{FrameBuffer, SCREEN_H, SCREEN_W};
use crate::sound::Stream;
use crate::ui::Mods;

const LIBRARY: &str = "rust_dos_libretro.so";
const VENDORED: &str = "third_party/rust-dos-libretro/rust_dos_libretro.so";

// --- The libretro interface -------------------------------------------------------------

const API_VERSION: u32 = 1;
const ENV_SET_MESSAGE: u32 = 6;
const ENV_SHUTDOWN: u32 = 7;
const ENV_GET_SYSTEM_DIRECTORY: u32 = 9;
const ENV_SET_PIXEL_FORMAT: u32 = 10;
const ENV_SET_KEYBOARD_CALLBACK: u32 = 12;
const ENV_GET_VARIABLE_UPDATE: u32 = 17;
const ENV_SET_SUPPORT_NO_GAME: u32 = 18;
const ENV_GET_SAVE_DIRECTORY: u32 = 31;
const ENV_GET_CORE_OPTIONS_VERSION: u32 = 52;
const PIXEL_FORMAT_XRGB8888: u32 = 1;

const DEVICE_MOUSE: u32 = 2;
const MOUSE_X: u32 = 0;
const MOUSE_Y: u32 = 1;
const MOUSE_LEFT: u32 = 2;
const MOUSE_RIGHT: u32 = 3;
const MOUSE_WHEEL_UP: u32 = 4;
const MOUSE_WHEEL_DOWN: u32 = 5;
const MOUSE_MIDDLE: u32 = 6;

type EnvironmentFn = unsafe extern "C" fn(u32, *mut c_void) -> bool;
type VideoFn = unsafe extern "C" fn(*const c_void, u32, u32, usize);
type AudioFn = unsafe extern "C" fn(i16, i16);
type AudioBatchFn = unsafe extern "C" fn(*const i16, usize) -> usize;
type InputPollFn = unsafe extern "C" fn();
type InputStateFn = unsafe extern "C" fn(u32, u32, u32, u32) -> i16;
type KeyboardFn = unsafe extern "C" fn(bool, u32, u32, u16);

#[repr(C)]
struct GameInfo {
    path: *const c_char,
    data: *const c_void,
    size: usize,
    meta: *const c_char,
}

#[repr(C)]
struct KeyboardCallback {
    callback: Option<KeyboardFn>,
}

#[repr(C)]
struct Message {
    text: *const c_char,
    frames: u32,
}

/// The core's functions. They stay valid because the library is never unloaded.
struct Core {
    set_environment: unsafe extern "C" fn(EnvironmentFn),
    set_video_refresh: unsafe extern "C" fn(VideoFn),
    set_audio_sample: unsafe extern "C" fn(AudioFn),
    set_audio_sample_batch: unsafe extern "C" fn(AudioBatchFn),
    set_input_poll: unsafe extern "C" fn(InputPollFn),
    set_input_state: unsafe extern "C" fn(InputStateFn),
    init: unsafe extern "C" fn(),
    deinit: unsafe extern "C" fn(),
    load_game: unsafe extern "C" fn(*const GameInfo) -> bool,
    unload_game: unsafe extern "C" fn(),
    run: unsafe extern "C" fn(),
    get_system_av_info: unsafe extern "C" fn(*mut AvInfo),
}

#[repr(C)]
#[derive(Default, Debug)]
struct AvInfo {
    /// Width, height, and the largest of each.
    size: [u32; 4],
    aspect: f32,
    frames_per_second: f64,
    samples_per_second: f64,
}

impl Core {
    fn load(path: &Path) -> Result<Self, String> {
        let fail = |e: libloading::Error| format!("{} could not be loaded: {e}", path.display());
        // SAFETY: loading runs the library's initialisers; this is the Rust-DOS core we ship or
        // one the user put in its place on purpose.
        let library = unsafe { Library::new(path) }.map_err(fail)?;
        // Unloading a library that may have started threads or registered thread-local
        // destructors is unsound, so it stays for the life of the process.
        let library: &'static Library = Box::leak(Box::new(library));
        macro_rules! symbol {
            ($name:literal) => {
                // SAFETY: the libretro API defines this symbol with the type it is stored as.
                *unsafe { library.get(concat!($name, "\0").as_bytes()) }.map_err(fail)?
            };
        }
        let api_version: unsafe extern "C" fn() -> u32 = symbol!("retro_api_version");
        // SAFETY: takes nothing and may be called at any time.
        let version = unsafe { api_version() };
        if version != API_VERSION {
            return Err(format!("{} has libretro API version {version}", path.display()));
        }
        Ok(Self {
            set_environment: symbol!("retro_set_environment"),
            set_video_refresh: symbol!("retro_set_video_refresh"),
            set_audio_sample: symbol!("retro_set_audio_sample"),
            set_audio_sample_batch: symbol!("retro_set_audio_sample_batch"),
            set_input_poll: symbol!("retro_set_input_poll"),
            set_input_state: symbol!("retro_set_input_state"),
            init: symbol!("retro_init"),
            deinit: symbol!("retro_deinit"),
            load_game: symbol!("retro_load_game"),
            unload_game: symbol!("retro_unload_game"),
            run: symbol!("retro_run"),
            get_system_av_info: symbol!("retro_get_system_av_info"),
        })
    }
}

fn core(root: &Path) -> Result<&'static Core, String> {
    static CORE: OnceLock<Core> = OnceLock::new();
    if let Some(core) = CORE.get() {
        return Ok(core);
    }
    let candidates = library_paths(root);
    let Some(path) = candidates.iter().find(|p| p.is_file()) else {
        let looked: Vec<String> = candidates.iter().map(|p| p.display().to_string()).collect();
        return Err(format!(
            "The DOS and Windows runtime {LIBRARY} was not found. Set WIN31_RUST_DOS_SO to its \
             path. Looked for:\n{}",
            looked.join("\n")
        ));
    };
    let core = Core::load(path)?;
    Ok(CORE.get_or_init(|| core))
}

/// Where the core may be, best first.
fn library_paths(root: &Path) -> Vec<PathBuf> {
    let set = |name| env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut paths: Vec<PathBuf> = set("WIN31_RUST_DOS_SO").into_iter().collect();
    paths.push(Path::new(".").join(VENDORED));
    if let Some(dir) = env::current_exe().ok().as_deref().and_then(Path::parent) {
        // The last one is for target/release/win31-native.
        paths.extend([
            dir.join("..").join(VENDORED),
            dir.join(LIBRARY),
            dir.join("../..").join(VENDORED),
        ]);
    }
    let shared = [set("XDG_DATA_HOME"), set("HOME").map(|h| h.join(".local/share"))];
    paths.extend(shared.into_iter().flatten().map(|d| d.join("win31-native").join(LIBRARY)));
    paths.extend([root.join(LIBRARY), root.join("..").join(VENDORED)]);
    paths
}

// --- What the callbacks share with the runtime --------------------------------------------

/// The core's latest picture.
struct Picture {
    width: usize,
    height: usize,
    /// 0x00RRGGBB, `width * height` of them.
    pixels: Vec<u32>,
}

#[derive(Clone, Copy, Default)]
struct Mouse {
    /// Motion since the last frame, in pixels of the picture.
    delta: (i16, i16),
    /// Left, right, middle.
    buttons: [bool; 3],
    /// Positive is up.
    wheel: i32,
}

struct Shared {
    /// The core is given pointers into these, so they are only replaced between runs.
    system_dir: Option<CString>,
    save_dir: Option<CString>,
    keyboard: Option<KeyboardFn>,
    picture: Picture,
    mouse: Mouse,
    /// Left and right samples of this frame.
    sound: Vec<i16>,
    shutdown: bool,
    message: String,
}

impl Shared {
    const fn new() -> Self {
        Self {
            system_dir: None,
            save_dir: None,
            keyboard: None,
            picture: Picture { width: 0, height: 0, pixels: Vec::new() },
            mouse: Mouse { delta: (0, 0), buttons: [false; 3], wheel: 0 },
            sound: Vec::new(),
            shutdown: false,
            message: String::new(),
        }
    }
}

/// libretro callbacks have no user pointer, hence the global. It must not be locked while
/// calling into the core, which calls back.
static SHARED: Mutex<Shared> = Mutex::new(Shared::new());

/// Set while a `RealRuntime` exists; the core has only one machine.
static RUNNING: AtomicBool = AtomicBool::new(false);

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

unsafe extern "C" fn environment(command: u32, data: *mut c_void) -> bool {
    match command {
        ENV_SHUTDOWN => {
            shared().shutdown = true;
            return true;
        }
        ENV_SET_SUPPORT_NO_GAME => return true,
        // All others we know pass data. Unknown ones are refused, among them GET_VARIABLE:
        // that leaves every setting to rust-dos.conf.
        _ if data.is_null() => return false,
        _ => {}
    }
    match command {
        ENV_GET_SYSTEM_DIRECTORY | ENV_GET_SAVE_DIRECTORY => {
            let shared = shared();
            let system = command == ENV_GET_SYSTEM_DIRECTORY;
            let dir = if system { &shared.system_dir } else { &shared.save_dir };
            let Some(dir) = dir else { return false };
            // SAFETY: `data` is a `const char **`; the string lives until the core is gone.
            unsafe { data.cast::<*const c_char>().write(dir.as_ptr()) };
            true
        }
        ENV_SET_PIXEL_FORMAT => {
            // SAFETY: `data` is a `const enum retro_pixel_format *`.
            unsafe { data.cast::<u32>().read() == PIXEL_FORMAT_XRGB8888 }
        }
        ENV_SET_KEYBOARD_CALLBACK => {
            // SAFETY: `data` is a `const struct retro_keyboard_callback *`.
            shared().keyboard = unsafe { (*data.cast::<KeyboardCallback>()).callback };
            true
        }
        ENV_SET_MESSAGE => {
            // SAFETY: `data` is a `const struct retro_message *`.
            let text = unsafe { (*data.cast::<Message>()).text };
            if text.is_null() {
                return false;
            }
            // SAFETY: the message is a C string that is valid during this call.
            let text = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
            shared().message = text;
            true
        }
        ENV_GET_VARIABLE_UPDATE => {
            // SAFETY: `data` is a `bool *`.
            unsafe { data.cast::<bool>().write(false) };
            true
        }
        ENV_GET_CORE_OPTIONS_VERSION => {
            // SAFETY: `data` is an `unsigned *`.
            unsafe { data.cast::<u32>().write(1) };
            true
        }
        _ => false,
    }
}

unsafe extern "C" fn video(data: *const c_void, width: u32, height: u32, pitch: usize) {
    const MAX: usize = 8192;
    let (width, height) = (width as usize, height as usize);
    // Null means "same picture as before".
    if data.is_null() || !(1..=MAX).contains(&width) || !(1..=MAX).contains(&height) {
        return;
    }
    if pitch < width * 4 {
        return;
    }
    let mut shared = shared();
    let picture = &mut shared.picture;
    (picture.width, picture.height) = (width, height);
    picture.pixels.clear();
    for y in 0..height {
        // SAFETY: the core passes `height` rows, `pitch` bytes apart, of at least `width`
        // XRGB8888 pixels.
        let row = unsafe {
            let start = data.cast::<u8>().add(y * pitch).cast::<[u8; 4]>();
            std::slice::from_raw_parts(start, width)
        };
        picture.pixels.extend(row.iter().map(|p| u32::from_ne_bytes(*p) & 0x00FF_FFFF));
    }
}

unsafe extern "C" fn audio(left: i16, right: i16) {
    shared().sound.extend([left, right]);
}

unsafe extern "C" fn audio_batch(data: *const i16, frames: usize) -> usize {
    if !data.is_null() && frames <= 1 << 20 {
        // SAFETY: the core passes `frames` pairs of samples.
        shared().sound.extend(unsafe { std::slice::from_raw_parts(data, frames * 2) });
    }
    frames
}

unsafe extern "C" fn input_poll() {}

unsafe extern "C" fn input_state(port: u32, device: u32, index: u32, id: u32) -> i16 {
    if (port, device, index) != (0, DEVICE_MOUSE, 0) {
        return 0;
    }
    let mouse = shared().mouse;
    match id {
        MOUSE_X => mouse.delta.0,
        MOUSE_Y => mouse.delta.1,
        MOUSE_LEFT => mouse.buttons[0].into(),
        MOUSE_RIGHT => mouse.buttons[1].into(),
        MOUSE_MIDDLE => mouse.buttons[2].into(),
        MOUSE_WHEEL_UP => (mouse.wheel > 0).into(),
        MOUSE_WHEEL_DOWN => (mouse.wheel < 0).into(),
        _ => 0,
    }
}

// --- The runtime --------------------------------------------------------------------------

/// A running DOS machine. There can be only one at a time.
pub struct RealRuntime {
    core: &'static Core,
    sound: Stream,
    /// Where the mouse is on our screen.
    target: Option<(i32, i32)>,
    /// Where we believe the program's pointer to be, in pixels of the picture. Unknown until
    /// it has been driven into the corner.
    pointer: Option<(i32, i32)>,
    /// Size of the last picture, and for how many frames it has been that.
    mode: (usize, usize),
    mode_age: u32,
    /// How many frames after a mode change the pointer stays where the program puts it.
    settle: u32,
    /// Pushes towards the corner so far.
    pushes: usize,
    ballistics: Ballistics,
    mouse: Mouse,
    /// Buttons as they are now; `mouse.buttons` also has those let go since the last frame.
    held: [bool; 3],
    down: bool,
    /// The core keeps its machine per thread.
    _single_thread: PhantomData<*const ()>,
}

impl RealRuntime {
    #[cfg(test)]
    /// Starts the program at a DOS path such as `C:\WINDOWS\WINMINE.EXE`.
    pub fn start(files: &FileSystem, dos_path: &str) -> Result<Self, String> {
        Self::start_program(files, &RealProgram::new(dos_path))
    }

    pub fn start_program(files: &FileSystem, program: &RealProgram) -> Result<Self, String> {
        let root = host::canonicalize(files.root())
            .map_err(|e| format!("{}: {e}", files.root().display()))?;
        let program = &through_windows(files, program);
        let real_windows = is_named(program, &["WIN.COM"]);
        let config = config(files, program)?;
        let content = c_string(&host_dir(files, 'C')?)?;
        let base = root.join("runtime");
        let (system, saves) = (base.join("system"), base.join("saves"));
        let write = || {
            host::create_dir_all(system.join("rust-dos"))?;
            host::create_dir_all(&saves)?;
            host::write(system.join("rust-dos/rust-dos.conf"), config)
        };
        write().map_err(|e| format!("{}: {e}", base.display()))?;
        let (system, saves) = (c_string(&system)?, c_string(&saves)?);
        let core = core(&root)?;

        if RUNNING.swap(true, Ordering::AcqRel) {
            return Err("Another DOS or Windows program is already running.".into());
        }
        *shared() = Shared { system_dir: Some(system), save_dir: Some(saves), ..Shared::new() };
        let info =
            GameInfo { path: content.as_ptr(), data: ptr::null(), size: 0, meta: ptr::null() };
        // SAFETY: this is the order libretro prescribes, with callbacks of the right types. We
        // are the only user of the core (`RUNNING`), and `content` outlives the call.
        let loaded = unsafe {
            (core.set_environment)(environment);
            (core.set_video_refresh)(video);
            (core.set_audio_sample)(audio);
            (core.set_audio_sample_batch)(audio_batch);
            (core.set_input_poll)(input_poll);
            (core.set_input_state)(input_state);
            (core.init)();
            (core.load_game)(&info)
        };
        if !loaded {
            // SAFETY: undoes `init`; nothing was loaded.
            unsafe { (core.deinit)() };
            let reason = std::mem::take(&mut shared().message);
            RUNNING.store(false, Ordering::Release);
            return Err(format!("The DOS and Windows runtime could not start. {reason}"));
        }
        let mut info = AvInfo::default();
        // SAFETY: a game is loaded, and `info` is laid out as `struct retro_system_av_info`.
        unsafe { (core.get_system_av_info)(&mut info) };
        // We run it 60 times a second, whatever it asks for.
        let rate = info.samples_per_second * 60.0 / info.frames_per_second.max(1.0);
        Ok(Self {
            core,
            sound: Stream::new(rate.round().clamp(8000.0, 192_000.0) as u32),
            target: None,
            pointer: None,
            mode: (0, 0),
            mode_age: 0,
            settle: if real_windows { WINDOWS_BOOT } else { 10 },
            pushes: 0,
            ballistics: if real_windows { Ballistics::load(files) } else { Ballistics::NONE },
            mouse: Mouse::default(),
            held: [false; 3],
            down: false,
            _single_thread: PhantomData,
        })
    }

    /// Runs the machine for a 60th of a second.
    pub fn run_frame(&mut self) {
        if self.finished() {
            return;
        }
        let mut mouse = self.mouse;
        let homing;
        (mouse.delta, homing) = self.pointer_motion();
        if homing {
            mouse.buttons = [false; 3]; // not in the corner; the next frame has them
        }
        shared().mouse = mouse;
        // SAFETY: a game is loaded until `shutdown`, and `SHARED` is not locked.
        unsafe { (self.core.run)() };
        let sound = std::mem::take(&mut shared().sound);
        self.sound.push(&sound);
        if !homing {
            self.mouse = Mouse { buttons: self.held, ..Mouse::default() };
        }
    }

    /// How far to move the program's pointer to bring it closer to ours. The core takes only
    /// relative motion, as from a real mouse, so the pointer is first pushed into the top left
    /// corner; the second value tells that this is such a push.
    fn pointer_motion(&mut self) -> ((i16, i16), bool) {
        let mode = {
            let shared = shared();
            (shared.picture.width, shared.picture.height)
        };
        if mode != self.mode {
            (self.mode, self.mode_age, self.pointer, self.pushes) = (mode, 0, None, 0);
        }
        self.mode_age = self.mode_age.saturating_add(1);
        let (Some(at), true) = (self.target, mode.0 > 0) else {
            return ((0, 0), false);
        };
        if !self.mode_age.is_multiple_of(self.ballistics.interval) {
            return ((0, 0), self.pushes > 0 && self.pointer.is_none());
        }
        let ((width, height), (w, h)) = (mode, shown_size(mode.0, mode.1));
        let Some(from) = self.pointer else {
            if self.mode_age <= self.settle {
                return ((0, 0), false);
            }
            self.pushes += 1;
            if self.pushes > width.max(height) / MAX_STEP as usize {
                self.pointer = Some((0, 0));
            }
            return ((-MAX_STEP as i16, -MAX_STEP as i16), true);
        };
        let scale = |v: i32, shown: usize, real: usize| {
            (v.max(0) as usize * real / shown).min(real - 1) as i32
        };
        let to = (scale(at.0, w, width), scale(at.1, h, height));
        let (x, moved_x) = self.ballistics.step(to.0 - from.0);
        let (y, moved_y) = self.ballistics.step(to.1 - from.1);
        self.pointer = Some((from.0 + moved_x, from.1 + moved_y));
        ((x as i16, y as i16), false)
    }

    /// Whether the program has ended (or `shutdown` was called).
    pub fn finished(&self) -> bool {
        self.down || shared().shutdown
    }

    /// Shows the latest picture, over black. Up to 640x480 it is drawn as it is.
    pub fn draw(&self, fb: &mut FrameBuffer) {
        fb.pixels.fill(0);
        let shared = shared();
        let picture = &shared.picture;
        if picture.width == 0 {
            return;
        }
        show(&picture.pixels, picture.width, picture.height, fb);
    }

    pub fn key_event(&mut self, down: bool, key: Key, character: Option<char>, mods: Mods) {
        let (Some(code), false) = (retro_key(key), self.down) else {
            return;
        };
        // Copied out first: the core may call back while it handles the key.
        let callback = shared().keyboard;
        let bits = u16::from(mods.shift) | u16::from(mods.ctrl) << 1 | u16::from(mods.alt) << 2;
        if let Some(callback) = callback {
            // SAFETY: the core registered this function and is still loaded.
            unsafe { callback(down, code, character.map_or(0, u32::from), bits) };
        }
    }

    /// Reports the mouse: its position on our screen (None while outside), the left, right and
    /// middle buttons, and wheel notches (positive is up). May be called several times a frame.
    pub fn mouse_event(&mut self, at: Option<(i32, i32)>, buttons: [bool; 3], wheel: i32) {
        self.held = buttons;
        for (seen, now) in self.mouse.buttons.iter_mut().zip(buttons) {
            *seen |= now; // so that a click shorter than a frame still counts
        }
        self.mouse.wheel += wheel;
        self.target = at.or(self.target);
    }

    /// Turns the machine off. Dropping does the same.
    pub fn shutdown(&mut self) {
        if std::mem::replace(&mut self.down, true) {
            return;
        }
        // SAFETY: a game is loaded, and nothing of the core is used after this (`down`).
        unsafe {
            (self.core.unload_game)();
            (self.core.deinit)();
        }
        *shared() = Shared::new();
        RUNNING.store(false, Ordering::Release);
    }
}

impl Drop for RealRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The most a mouse can report to real Windows at once.
const MAX_STEP: i32 = 120;
/// Frames that real Windows takes to start.
const WINDOWS_BOOT: u32 = 180;

/// How real Windows speeds up mouse motion: by 2 above the first threshold and, at speed 2, by
/// 4 above the second. The built-in Windows and DOS move the pointer as told.
#[derive(Clone, Copy)]
struct Ballistics {
    speed: i32,
    thresholds: (i32, i32),
    /// Frames between reports. The PS/2 mouse that real Windows sees adds up what comes sooner,
    /// and the sum would be sped up differently.
    interval: u32,
}

impl Ballistics {
    const NONE: Self = Self { speed: 0, thresholds: (0, 0), interval: 1 };

    /// Reads the [windows] section of WIN.INI.
    fn load(files: &FileSystem) -> Self {
        let text = files.read("C:\\WINDOWS\\WIN.INI").unwrap_or_default();
        let text = String::from_utf8_lossy(&text).to_lowercase();
        let value = |key: &str, default| {
            let line = text.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='));
            line.and_then(|v| v.trim().parse().ok()).unwrap_or(default)
        };
        Self {
            speed: value("mousespeed", 1),
            thresholds: (value("mousethreshold1", 5), value("mousethreshold2", 10)),
            interval: 3,
        }
    }

    /// The motion to report for getting `distance` closer, and how far that really goes.
    fn step(self, distance: i32) -> (i32, i32) {
        let moves = |step: i32| match self.speed {
            2.. if step > self.thresholds.1 => step * 4,
            1.. if step > self.thresholds.0 => step * 2,
            _ => step,
        };
        let step = (1..=MAX_STEP).rev().find(|s| moves(*s) <= distance.abs()).unwrap_or(0);
        (step * distance.signum(), moves(step) * distance.signum())
    }
}

/// Shows a picture over black. Up to 640x480 it is drawn as it is.
pub fn show(pixels: &[u32], width: usize, height: usize, fb: &mut FrameBuffer) {
    fb.pixels.fill(0);
    let (w, h) = shown_size(width, height);
    let (rows, _) = fb.pixels.as_chunks_mut::<{ SCREEN_W as usize }>();
    for (y, row) in rows.iter_mut().take(h).enumerate() {
        let start = y * height / h * width;
        let source = &pixels[start..start + width];
        if w == width {
            row[..w].copy_from_slice(source);
        } else {
            for (x, p) in row[..w].iter_mut().enumerate() {
                *p = source[x * width / w];
            }
        }
    }
}

/// Larger pictures than our screen are shrunk to fit; low resolutions are doubled.
pub fn shown_size(width: usize, height: usize) -> (usize, usize) {
    let (sw, sh) = (SCREEN_W as usize, SCREEN_H as usize);
    if width * 2 <= sw && height * 2 <= sh {
        (width * 2, height * 2)
    } else if width <= sw && height * 2 <= sh && width >= height * 3 {
        (width, height * 2) // 640x200, whose pixels are tall
    } else if width <= sw && height <= sh {
        (width, height)
    } else if width * sh >= height * sw {
        (sw, (height * sw / width).max(1))
    } else {
        ((width * sh / height).max(1), sh)
    }
}

fn c_string(path: &Path) -> Result<CString, String> {
    CString::new(path.as_os_str().as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// Absolute host directory of a drive.
pub fn host_dir(files: &FileSystem, letter: char) -> Result<PathBuf, String> {
    let dir = files.resolve(&format!("{letter}:\\")).map_err(|e| e.to_string())?;
    host::canonicalize(&dir).map_err(|e| format!("{}: {e}", dir.display()))
}

fn is_named(program: &RealProgram, names: &[&str]) -> bool {
    names.iter().any(|n| fs::file_name(&program.path).eq_ignore_ascii_case(n))
}

/// The core's built-in Windows lacks what these programs need. If Windows itself is installed
/// on C:, the core can run that, and they run in it.
fn through_windows(files: &FileSystem, program: &RealProgram) -> RealProgram {
    const PROGRAMS: &[&str] = &["WRITE.EXE", "WINFILE.EXE", "CONTROL.EXE", "PRINTMAN.EXE"];
    const WIN: &str = "C:\\WINDOWS\\WIN.COM";
    // The sample files have a text file as WIN.COM, and no kernel.
    let installed = || files.exists(WIN) && files.exists("C:\\WINDOWS\\SYSTEM\\KRNL386.EXE");
    let shell = is_named(program, &["PROGMAN.EXE"]);
    if !(shell || is_named(program, PROGRAMS)) || !files.exists(&program.path) || !installed() {
        return program.clone();
    }
    // Program Manager starts by itself.
    let args = match shell {
        true => String::new(),
        false => format!("{} {}", program.path, program.args).trim().into(),
    };
    RealProgram { path: WIN.into(), args, dir: program.dir.clone() }
}

/// Whether a program is one for Windows, or Windows itself.
pub fn needs_core(files: &FileSystem, program: &RealProgram) -> Result<bool, String> {
    let (path, real, head) = program_file(files, program)?;
    let windows = is_named(program, &["WIN.COM"]) || is_windows_program(&real, &head);
    Ok(windows && fs::extension(&path) != "BAT")
}

/// DOS path, real path and first bytes of a program that can be run.
fn program_file(
    files: &FileSystem,
    program: &RealProgram,
) -> Result<(String, PathBuf, Vec<u8>), String> {
    let path = files.canonical(&program.path).map_err(|e| e.to_string())?;
    let real = files.resolve(&path).map_err(|e| e.to_string())?;
    if !real.is_file() {
        return Err(format!("{path}\n\nThe file was not found."));
    }
    if !fs::is_program(&path) {
        return Err(format!("{path}\n\nOnly .EXE, .COM and .BAT files can be run."));
    }
    let head = head(&real).map_err(|e| format!("{path}: {e}"))?;
    if head.starts_with(b"This is a placeholder") {
        return Err(format!("{path}\n\nThis is a placeholder. Windows is already running."));
    }
    Ok((path, real, head))
}

/// The core's configuration file, which also starts the program.
fn config(files: &FileSystem, program: &RealProgram) -> Result<String, String> {
    let (path, real, head) = program_file(files, program)?;
    let mut out = String::from(
        "# Written by Win31 Native each time a real program starts.\n\
         [emulator]\n\
         version_check=never\n\
         keyboard_layout=us\n\
         builtin_windows=auto\n\
         windows_resolution=640x480\n\
         windows_shims=win31\n\
         \n[drives]\n",
    );
    for p in files.partitions().iter().filter(|p| p.letter != 'C') {
        let dir = host_dir(files, p.letter)?;
        let dir = dir.to_str().filter(|d| !d.contains(['\n', '\r', '"']));
        let dir =
            dir.ok_or(format!("The directory of drive {}: has an unusable name.", p.letter))?;
        let quote = if dir.contains(' ') { "\"" } else { "" };
        out += &format!("{}={quote}{dir}{quote}\n", p.letter);
    }

    // Programs find their own files in the current directory.
    let home = fs::parent(&path);
    let dir = match &program.dir {
        Some(dir) => files.canonical(dir).map_err(|e| e.to_string())?,
        None => home.clone(),
    };
    let command = if dir == home { fs::file_name(&path) } else { &path };
    let batch = fs::extension(&path) == "BAT";
    let mut line = format!("{}{}", if batch { "CALL " } else { "" }, quoted(command));
    if !program.args.is_empty() {
        line += &format!(" {}", program.args);
    }
    if line.contains(|c: char| c.is_control()) {
        return Err(format!("{path}\n\nThe command contains invalid characters."));
    }
    let drive = dir.get(..2).unwrap_or("C:");
    let inside = quoted(dir.get(2..).unwrap_or("\\"));
    out += &format!("\n[autoexec]\n@ECHO OFF\nCLS\n{drive}\n");
    out += &format!("CD {inside}\n{line}\n").replace('%', "%%");
    // Leave the output of a DOS program, or the reason why a Windows program could not run, on
    // the screen until a key is pressed.
    out += if is_windows_program(&real, &head) {
        "IF ERRORLEVEL 1 ECHO The program ended with an error.\nIF ERRORLEVEL 1 PAUSE\n"
    } else if is_named(program, &["WIN.COM"]) {
        ""
    } else {
        "PAUSE\n"
    };
    out += "EXIT\n";
    Ok(out)
}

fn quoted(name: &str) -> String {
    if name.contains(' ') { format!("\"{name}\"") } else { name.into() }
}

fn head(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut head = Vec::new();
    host::File::open(path)?.take(64).read_to_end(&mut head)?;
    Ok(head)
}

/// Whether the DOS stub of an EXE file is followed by a 16- or 32-bit Windows program.
fn is_windows_program(path: &Path, head: &[u8]) -> bool {
    use std::io::{Seek, SeekFrom};
    let Some(at) = head.get(0x3C..0x40).filter(|_| head.starts_with(b"MZ")) else {
        return false;
    };
    let at = u32::from_le_bytes([at[0], at[1], at[2], at[3]]);
    let mut kind = [0; 2];
    let read = host::File::open(path).and_then(|mut f| {
        f.seek(SeekFrom::Start(at.into()))?;
        f.read_exact(&mut kind)
    });
    read.is_ok() && (kind == *b"NE" || kind == *b"PE")
}

/// libretro's code (`enum retro_key`) for a key.
fn retro_key(key: Key) -> Option<u32> {
    use Key::*;
    Some(match key {
        Backspace => 8,
        Tab => 9,
        Enter => 13,
        Pause => 19,
        Escape => 27,
        Space => 32,
        Apostrophe => 39,
        Comma => 44,
        Minus => 45,
        Period => 46,
        Slash => 47,
        Key0 => 48,
        Key1 => 49,
        Key2 => 50,
        Key3 => 51,
        Key4 => 52,
        Key5 => 53,
        Key6 => 54,
        Key7 => 55,
        Key8 => 56,
        Key9 => 57,
        Semicolon => 59,
        Equal => 61,
        LeftBracket => 91,
        Backslash => 92,
        RightBracket => 93,
        Backquote => 96,
        A => 97,
        B => 98,
        C => 99,
        D => 100,
        E => 101,
        F => 102,
        G => 103,
        H => 104,
        I => 105,
        J => 106,
        K => 107,
        L => 108,
        M => 109,
        N => 110,
        O => 111,
        P => 112,
        Q => 113,
        R => 114,
        S => 115,
        T => 116,
        U => 117,
        V => 118,
        W => 119,
        X => 120,
        Y => 121,
        Z => 122,
        Delete => 127,
        NumPad0 => 256,
        NumPad1 => 257,
        NumPad2 => 258,
        NumPad3 => 259,
        NumPad4 => 260,
        NumPad5 => 261,
        NumPad6 => 262,
        NumPad7 => 263,
        NumPad8 => 264,
        NumPad9 => 265,
        NumPadDot => 266,
        NumPadSlash => 267,
        NumPadAsterisk => 268,
        NumPadMinus => 269,
        NumPadPlus => 270,
        NumPadEnter => 271,
        Up => 273,
        Down => 274,
        Right => 275,
        Left => 276,
        Insert => 277,
        Home => 278,
        End => 279,
        PageUp => 280,
        PageDown => 281,
        F1 => 282,
        F2 => 283,
        F3 => 284,
        F4 => 285,
        F5 => 286,
        F6 => 287,
        F7 => 288,
        F8 => 289,
        F9 => 290,
        F10 => 291,
        F11 => 292,
        F12 => 293,
        NumLock => 300,
        CapsLock => 301,
        ScrollLock => 302,
        RightShift => 303,
        LeftShift => 304,
        RightCtrl => 305,
        LeftCtrl => 306,
        RightAlt => 307,
        LeftAlt => 308,
        LeftSuper => 311,
        RightSuper => 312,
        Menu => 319,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
