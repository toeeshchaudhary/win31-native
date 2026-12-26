//! Win31 Native: Windows 3.1 reimplemented as a native Linux application.

mod apps;
mod assets;
mod boot;
mod ctx;
mod datetime;
mod dialog;
mod dos;
mod editor;
mod font;
mod frame;
mod fs;
mod gfx;
mod glyphs;
mod icon_grid;
mod input;
mod json;
mod machine;
mod menu;
mod runtime;
mod seed;
mod settings;
mod sound;
#[cfg(test)]
mod tests;
mod ui;
mod view;
mod wm;

use std::env;
use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use minifb::{ScaleMode, Window, WindowOptions};

use boot::Boot;
use ctx::{Ctx, RealProgram};
use fs::FileSystem;
use gfx::{FrameBuffer, SCREEN_H, SCREEN_W};
use input::InputState;
use machine::Machine;
use sound::{Player, Sound};
use ui::MouseButton;
use view::Viewport;
use wm::{Desktop, Input};

const FRAME_TIME: Duration = Duration::from_micros(16_667);
/// Input polls per second. minifb only reports whether a mouse button is down right now, so
/// polling once per frame would miss quick clicks.
const POLL_RATE: usize = 250;
const TITLE: &str = "Windows 3.1";
const REAL_TITLE: &str = "Windows 3.1 - Ctrl+Alt+Q returns to the desktop";

const USAGE: &str = "\
Usage: win31-native [OPTIONS]

  --data-dir PATH    directory holding the partitions (default: $WIN31_DATA,
                     ./partitions, or ~/.local/share/win31-native)
  --real DOS_PATH    start a real DOS or Windows 3.1 program at once, for example
                     'C:\\WINDOWS\\WINMINE.EXE'; Ctrl+Alt+Q returns to the desktop
  --no-boot          go straight to the desktop, without the start-up screens
  --frames N         exit after N frames
  --screenshot PATH  write the final screen to PATH as a PPM image on exit
  -h, --help         show this help";

#[derive(Default)]
struct Options {
    data_dir: Option<PathBuf>,
    real: Option<String>,
    frames: Option<u64>,
    screenshot: Option<PathBuf>,
    no_boot: bool,
    help: bool,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options::default();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--data-dir" => o.data_dir = Some(value()?.into()),
            "--frames" => {
                let n = value()?;
                o.frames = Some(n.parse().map_err(|_| format!("bad frame count: {n}"))?);
            }
            "--real" => o.real = Some(value()?),
            "--screenshot" => o.screenshot = Some(value()?.into()),
            "--no-boot" => o.no_boot = true,
            "-h" | "--help" => o.help = true,
            other => return Err(format!("unknown option: {other}")),
        }
    }
    Ok(o)
}

fn data_dir(option: Option<PathBuf>) -> PathBuf {
    let set = |name| env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = option.or_else(|| set("WIN31_DATA")) {
        return dir;
    }
    let local = PathBuf::from("partitions");
    if local.is_dir() {
        return local;
    }
    set("XDG_DATA_HOME")
        .or_else(|| set("HOME").map(|h| h.join(".local/share")))
        .map_or(local, |base| base.join("win31-native"))
}

fn main() -> ExitCode {
    let options = match parse_args(env::args().skip(1)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("win31-native: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if options.help {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("win31-native: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> Result<(), Box<dyn Error>> {
    let dir = data_dir(options.data_dir);
    let files = FileSystem::open(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Before the window, so that a wrong path fails without flashing one up.
    let mut real = match &options.real {
        Some(path) => Some(Machine::start(&files, &RealProgram::new(path))?),
        None => None,
    };
    let mut desktop = Desktop::new(Ctx::new(files));
    let mut boot = (real.is_none() && !options.no_boot).then(Boot::default);
    // Plays while it exists.
    let mut _greeting = None;
    let mut window = Window::new(
        TITLE,
        SCREEN_W as usize * 2,
        SCREEN_H as usize * 2,
        WindowOptions {
            resize: true,
            scale_mode: ScaleMode::AspectRatioStretch,
            ..WindowOptions::default()
        },
    )?;
    window.set_target_fps(POLL_RATE);
    window.set_cursor_visibility(false);

    if real.is_some() {
        window.set_title(REAL_TITLE);
    }

    let mut input = InputState::new(&mut window);
    let mut fb = FrameBuffer::new(SCREEN_W, SCREEN_H);
    let mut out = Vec::new();
    let mut frame = 0;
    let mut next_frame = Instant::now();
    while window.is_open() && !desktop.exited && options.frames.is_none_or(|n| frame < n) {
        let (w, h) = window.get_size();
        let view = Viewport::new(w, h);
        let now = Instant::now();
        desktop.ctx.now = now;
        if let Some(program) = &mut real {
            let polled = input.poll_real(&window, &view);
            for k in polled.keys {
                program.key_event(k.down, k.key, k.char, k.mods);
            }
            program.mouse_event(polled.mouse, polled.buttons, polled.wheel);
            if polled.exit || program.finished() {
                real = None;
                input.reset();
                desktop.ctx.fs.refresh();
                window.set_title(TITLE);
            }
        } else if boot.is_some() {
            let skip = |e: &Input| matches!(e, Input::Key(..) | Input::MouseDown(..));
            if input.poll(&window, &view, now).iter().any(skip) {
                boot = None;
            }
        } else {
            for event in input.poll(&window, &view, now) {
                desktop.input(event);
            }
            if let Some(program) = desktop.take_real_request() {
                real = start_real(&mut desktop, &program);
                if real.is_some() {
                    input.reset();
                    window.set_title(REAL_TITLE);
                }
            }
        }
        if now < next_frame {
            window.update();
            continue;
        }
        next_frame = (next_frame + FRAME_TIME).max(now);
        if let Some(program) = &mut real {
            if let Err(e) = program.run_frame(&desktop.ctx.fs) {
                real = None;
                input.reset();
                desktop.ctx.fs.refresh();
                window.set_title(TITLE);
                desktop.real_failed(&e);
                continue;
            }
            program.draw(&mut fb);
        } else if let Some(screens) = &mut boot {
            if !screens.step(&mut fb) {
                boot = None;
                _greeting = greeting(&desktop.ctx.fs);
            }
        } else {
            desktop.tick();
            desktop.render(&mut fb, input.mouse_inside());
        }
        view.present(&fb, &mut out);
        let (w, h) = view.size();
        window.update_with_buffer(&out, w, h)?;
        frame += 1;
    }
    if let Some(path) = options.screenshot {
        write_ppm(&path, &fb)?;
    }
    Ok(())
}

/// The sound with which Windows started.
fn greeting(files: &FileSystem) -> Option<Player> {
    let data = files.read("C:\\WINDOWS\\TADA.WAV").ok()?;
    Some(Player::start(Sound::from_wav(&data).ok()?.into(), 0))
}

/// Starts a program for the desktop, which shows a message if that fails.
fn start_real(desktop: &mut Desktop, program: &RealProgram) -> Option<Machine> {
    match Machine::start(&desktop.ctx.fs, program) {
        Ok(real) => {
            // The desktop will not see the end of the click that got us here.
            desktop.input(Input::MouseUp(MouseButton::Left));
            Some(real)
        }
        Err(e) => {
            desktop.real_failed(&e);
            None
        }
    }
}

fn write_ppm(path: &Path, fb: &FrameBuffer) -> std::io::Result<()> {
    let mut header = String::new();
    let _ = write!(header, "P6\n{SCREEN_W} {SCREEN_H}\n255\n");
    let mut data = header.into_bytes();
    data.extend(fb.pixels.iter().flat_map(|p| p.to_be_bytes().into_iter().skip(1)));
    std::fs::write(path, data)
}
