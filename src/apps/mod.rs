//! The application trait and the registry of installed programs.
//!
//! To add or replace a program, implement [`App`] in its own file with a
//! `launch(arg, ctx) -> Box<dyn App>` function and point its [`APPS`] entry at it.

use crate::ctx::{Ctx, RealProgram};
use crate::fs::{self, FileSystem};
use crate::gfx::{CursorShape, FrameBuffer, Rect};
use crate::menu::Menu;
use crate::ui::UiEvent;

mod about;
mod calc;
mod calendar;
mod cardfile;
mod charmap;
mod clipbrd;
mod clock;
mod control;
mod document;
mod fileman;
mod mplayer;
mod notepad;
mod paint;
mod partmgr;
mod placeholder;
mod progman;
mod rng;
mod solitaire;
mod soundrec;
mod terminal;
mod winmine;
mod write;

/// A program running in one window.
///
/// `rect` is always the client area in absolute screen coordinates, the same coordinates that
/// mouse events use. Drawing is clipped to it and it has already been filled white.
pub trait App {
    fn title(&self) -> String;

    /// Name of the 32x32 pack image for the title bar and the minimized window.
    fn icon(&self) -> &'static str;

    /// Rebuilt whenever needed, so items can reflect the current state.
    fn menus(&self) -> Vec<Menu> {
        Vec::new()
    }

    fn draw(&mut self, fb: &mut FrameBuffer, rect: Rect, ctx: &mut Ctx);

    fn event(&mut self, ev: &UiEvent, rect: Rect, ctx: &mut Ctx);

    /// Asked before the user closes the window. Return false to stay open, for example after
    /// asking "Save changes?"; call `ctx.close()` later to really close.
    fn can_close(&mut self, _ctx: &mut Ctx) -> bool {
        true
    }

    /// Initial client area size.
    fn preferred_size(&self) -> (i32, i32);

    /// Smallest client area the user can size the window to.
    fn min_size(&self) -> (i32, i32) {
        (120, 60)
    }

    /// Whether the window has a sizing border and a maximize button.
    fn resizable(&self) -> bool {
        true
    }

    fn cursor(&self, _x: i32, _y: i32, _rect: Rect) -> CursorShape {
        CursorShape::Arrow
    }
}

type Launch = fn(&str, &mut Ctx) -> Box<dyn App>;

pub struct AppInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    /// Other names accepted by the Run dialog (original executable names).
    aliases: &'static [&'static str],
    /// Launching again activates the running copy.
    pub single: bool,
    launch: Launch,
}

const fn app(
    id: &'static str,
    name: &'static str,
    icon: &'static str,
    aliases: &'static [&'static str],
    launch: Launch,
) -> AppInfo {
    AppInfo { id, name, icon, aliases, single: false, launch }
}

const fn single(info: AppInfo) -> AppInfo {
    AppInfo { single: true, ..info }
}

pub const APPS: &[AppInfo] = &[
    single(app("progman", "Program Manager", "progman", &[], progman::launch)),
    app("fileman", "File Manager", "winfile", &["winfile"], fileman::launch),
    single(app("partmgr", "Partition Manager", "partition", &["fdisk"], partmgr::launch)),
    app("notepad", "Notepad", "notepad", &[], notepad::launch),
    single(app("control", "Control Panel", "control", &[], control::launch)),
    single(app("color", "Color", "cpl_color", &[], control::launch_color)),
    single(app("desktop", "Desktop", "cpl_desktop", &[], control::launch_desktop)),
    single(app("setup", "Windows Setup", "setup", &["system"], control::launch_system)),
    single(app("about", "About Windows", "about", &["winver"], about::launch)),
    app("calc", "Calculator", "calc", &[], calc::launch),
    app("paint", "Paintbrush", "pbrush", &["pbrush"], paint::launch),
    app("write", "Write", "write", &[], write::launch),
    app("clock", "Clock", "clock", &[], clock::launch),
    app("terminal", "MS-DOS Prompt", "dos", &["command", "cmd", "dosprmpt"], terminal::launch),
    app("winmine", "Minesweeper", "winmine", &["minesweeper"], winmine::launch),
    app("solitaire", "Solitaire", "sol", &["sol"], solitaire::launch),
    app("cardfile", "Cardfile", "cardfile", &[], cardfile::launch),
    app("charmap", "Character Map", "charmap", &[], charmap::launch),
    app("calendar", "Calendar", "calendar", &[], calendar::launch),
    single(app("clipbrd", "Clipboard Viewer", "clipbrd", &[], clipbrd::launch)),
    app("soundrec", "Sound Recorder", "soundrec", &[], soundrec::launch),
    app("mplayer", "Media Player", "mplayer", &[], mplayer::launch),
];

/// Id for the prompt of our DOS. It has the whole screen instead of a window.
pub const DOS: &str = "dos";

/// Looks up a program by id or alias.
pub fn find(id: &str) -> Option<&'static AppInfo> {
    APPS.iter().find(|a| a.id == id || a.aliases.contains(&id))
}

/// Creates a program. Unknown ones get a placeholder window.
pub fn launch_app(id: &str, arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    match find(id) {
        Some(info) => (info.launch)(arg, ctx),
        None => placeholder::create(id, "dos", arg),
    }
}

/// Opens a file with the program associated with its extension.
pub fn open_document(path: &str, ctx: &mut Ctx) {
    if fs::is_program(path) && is_file(path, &ctx.fs) {
        return ctx.run_real(path);
    }
    let app = match fs::extension(path).as_str() {
        "" | "TXT" | "INI" | "SYS" | "C" | "H" | "ASM" | "INC" | "RC" | "DEF" | "LOG" | "INF"
        | "MD" | "RS" | "CSV" | "HTM" => "notepad",
        "BMP" | "ICO" | "PCX" | "DIB" => "paint",
        "WRI" | "DOC" | "RTF" => "write",
        "CRD" => "cardfile",
        "CAL" => "calendar",
        "WAV" => "soundrec",
        "MID" => "mplayer",
        // Shortcuts, and programs that are not there.
        "EXE" | "COM" | "BAT" | "PIF" => {
            match find(&program_name(path)) {
                Some(info) => ctx.launch(info.id, ""),
                None => {
                    ctx.error("Program Manager", format!("{path}\n\nThis program cannot be run."))
                }
            }
            return;
        }
        _ => {
            let name = fs::file_name(path);
            let text = format!("No application is associated with {name}.");
            ctx.error("Cannot Open File", text);
            return;
        }
    };
    ctx.launch(app, path);
}

/// `C:\WINDOWS\SOL.EXE` -> `sol`
fn program_name(path: &str) -> String {
    let name = fs::file_name(path).to_lowercase();
    name.rsplit_once('.').map_or(name.clone(), |(stem, _)| stem.to_string())
}

fn is_file(path: &str, files: &FileSystem) -> bool {
    files.exists(path) && !files.is_dir(path)
}

/// Finds a real program by name, with or without extension, in `dirs`. Names with a drive are
/// looked up as they are.
pub fn find_program(name: &str, dirs: &[&str], files: &FileSystem) -> Option<String> {
    let bases: Vec<String> = match name.get(1..2) {
        Some(":") => vec![name.into()],
        _ => dirs.iter().map(|d| fs::join(d, name)).collect(),
    };
    let endings: &[&str] = if fs::is_program(name) { &[""] } else { &[".COM", ".EXE", ".BAT"] };
    let paths = bases.iter().flat_map(|b| endings.iter().map(move |e| format!("{b}{e}")));
    paths.filter(|p| is_file(p, files)).find_map(|p| files.canonical(&p).ok())
}

/// Where programs are looked for, as by the PATH in AUTOEXEC.BAT.
pub const PROGRAM_DIRS: &[&str] = &["C:\\", "C:\\WINDOWS", "D:\\", "D:\\APPS", "E:\\"];

/// Runs `program [argument]`, or opens a file or directory given by its full path. A plain name
/// means our own program if there is one; with its extension, as in `CALC.EXE`, a real program
/// of that name comes first.
pub fn run_command(command: &str, ctx: &mut Ctx) {
    let command = command.trim();
    if command.is_empty() {
        return;
    }
    if let Ok(path) = ctx.fs.canonical(command) {
        if ctx.fs.is_dir(&path) {
            return ctx.launch("fileman", &path);
        }
        if ctx.fs.exists(&path) {
            return open_document(&path, ctx);
        }
    }
    let (program, arg) = command.split_once(' ').unwrap_or((command, ""));
    if fs::file_name(program).eq_ignore_ascii_case("COMMAND.COM") {
        return ctx.launch(DOS, "");
    }
    let own = find(&program.to_lowercase()).is_some();
    // A name with spaces is more likely than a program with arguments, but only if it exists.
    if !own && let Some(path) = find_program(command, PROGRAM_DIRS, &ctx.fs) {
        return ctx.run_real(&path);
    }
    if !own && let Some(path) = find_program(program, PROGRAM_DIRS, &ctx.fs) {
        let args = arg.trim().into();
        return ctx.run_real_program(RealProgram { args, ..RealProgram::new(&path) });
    }
    match find(&program_name(program)) {
        Some(info) => ctx.launch(info.id, arg.trim()),
        None if program.eq_ignore_ascii_case("run") => ctx.run_dialog(),
        None => ctx.error(
            "Program Manager",
            format!("Cannot find file {program} (or one of its components). Check to ensure the path and filename are correct."),
        ),
    }
}
