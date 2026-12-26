//! Runs real program files: DOS ones in our own DOS (`dos`), Windows ones in the Rust-DOS core
//! (`runtime`), if that is there.

use minifb::Key;

use crate::ctx::RealProgram;
use crate::dos::Dos;
use crate::fs::{self, FileSystem};
use crate::gfx::FrameBuffer;
use crate::runtime::{self, RealRuntime};
use crate::ui::Mods;

/// Running this shows the prompt of our DOS. There need not be such a file.
pub const PROMPT: &str = "C:\\COMMAND.COM";

pub enum Machine {
    Dos(Box<Dos>),
    Core(RealRuntime),
}

impl Machine {
    pub fn start(files: &FileSystem, program: &RealProgram) -> Result<Self, String> {
        if fs::file_name(&program.path).eq_ignore_ascii_case(fs::file_name(PROMPT)) {
            return Ok(Self::Dos(Box::new(Dos::start(files, None)?)));
        }
        if runtime::needs_core(files, program)? {
            return Ok(Self::Core(RealRuntime::start_program(files, program)?));
        }
        Ok(Self::Dos(Box::new(Dos::start(files, Some(program))?)))
    }

    /// Runs for a 60th of a second. An error ends the program.
    pub fn run_frame(&mut self, files: &FileSystem) -> Result<(), String> {
        let dos = match self {
            Self::Core(core) => {
                core.run_frame();
                return Ok(());
            }
            Self::Dos(dos) => dos,
        };
        dos.run_frame();
        let Some((program, why)) = dos.beyond() else { return Ok(()) };
        // Started again in the core, which can do more.
        let name = program.path.clone();
        *self = Self::Core(
            RealRuntime::start_program(files, &program)
                .map_err(|e| format!("{name}\n\nThis program needs {why}.\n\n{e}"))?,
        );
        Ok(())
    }

    pub fn finished(&self) -> bool {
        match self {
            Self::Dos(dos) => dos.finished(),
            Self::Core(core) => core.finished(),
        }
    }

    pub fn draw(&mut self, fb: &mut FrameBuffer) {
        match self {
            Self::Dos(dos) => dos.draw(fb),
            Self::Core(core) => core.draw(fb),
        }
    }

    pub fn key_event(&mut self, down: bool, key: Key, character: Option<char>, mods: Mods) {
        match self {
            Self::Dos(dos) => dos.key_event(down, key),
            Self::Core(core) => core.key_event(down, key, character, mods),
        }
    }

    pub fn mouse_event(&mut self, at: Option<(i32, i32)>, buttons: [bool; 3], wheel: i32) {
        match self {
            Self::Dos(dos) => dos.mouse_event(at, buttons),
            Self::Core(core) => core.mouse_event(at, buttons, wheel),
        }
    }
}
