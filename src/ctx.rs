//! What applications can see and ask of the system.

use std::time::Instant;

use crate::fs::FileSystem;
use crate::settings::Settings;

/// Shared state plus a queue of requests that the window manager carries out as soon as the
/// current `event`/`draw` call returns.
pub struct Ctx {
    pub fs: FileSystem,
    pub settings: Settings,
    pub clipboard: String,
    /// Time of the current frame.
    pub now: Instant,
    started: Instant,
    /// Window whose app is currently being called.
    pub(crate) window: u32,
    /// Whether that window has the keyboard focus.
    pub active: bool,
    pub(crate) requests: Vec<Request>,
}

pub(crate) enum Request {
    Launch { app: String, arg: String },
    OpenDocument(String),
    RunCommand(String),
    RunReal(RealProgram),
    RunDialog,
    Close { window: u32, force: bool },
    Minimize(u32),
    Fit(u32),
    Dialog { owner: u32, spec: DialogSpec },
    ExitWindows,
}

/// A DOS or Windows program file for `runtime::RealRuntime`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RealProgram {
    pub path: String,
    pub args: String,
    /// Directory to start in, if not the program's own.
    pub dir: Option<String>,
}

impl RealProgram {
    pub fn new(path: &str) -> Self {
        Self { path: path.into(), args: String::new(), dir: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buttons {
    Ok,
    OkCancel,
    YesNo,
    YesNoCancel,
}

/// How a modal dialog ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogResult {
    /// OK, with the text typed (empty if the dialog has no input field).
    Ok(String),
    Yes,
    No,
    Cancel,
}

#[derive(Clone, Debug)]
pub struct DialogSpec {
    /// Returned to the app in `UiEvent::Dialog` so it can tell its dialogs apart.
    pub tag: u32,
    pub title: String,
    pub text: String,
    /// Pack icon name (`info`, `question`, `warning`, `exclamation`, `error`) or "".
    pub icon: &'static str,
    pub buttons: Buttons,
    /// Initial contents of the input field, if there is one.
    pub input: Option<String>,
}

impl Ctx {
    pub fn new(fs: FileSystem) -> Self {
        let settings = Settings::load(fs.root());
        let now = Instant::now();
        Self {
            fs,
            settings,
            clipboard: String::new(),
            now,
            started: now,
            window: 0,
            active: false,
            requests: Vec::new(),
        }
    }

    /// Starts an app by registry id (see `apps::APPS`), e.g. `launch("notepad", "C:\\A.TXT")`.
    pub fn launch(&mut self, app: &str, arg: &str) {
        self.requests.push(Request::Launch { app: app.into(), arg: arg.into() });
    }

    /// Opens a file with the program associated with its extension.
    pub fn open_document(&mut self, path: &str) {
        self.requests.push(Request::OpenDocument(path.into()));
    }

    /// Runs a command line as typed into the Run dialog.
    pub fn run_command(&mut self, command: &str) {
        self.requests.push(Request::RunCommand(command.into()));
    }

    /// Runs a real DOS or Windows program, e.g. `run_real("C:\\WINDOWS\\WINMINE.EXE")`. It takes
    /// over the whole screen until it ends.
    pub fn run_real(&mut self, path: &str) {
        self.run_real_program(RealProgram::new(path));
    }

    pub fn run_real_program(&mut self, program: RealProgram) {
        self.requests.push(Request::RunReal(program));
    }

    pub fn run_dialog(&mut self) {
        self.requests.push(Request::RunDialog);
    }

    /// Closes the calling window unconditionally.
    pub fn close(&mut self) {
        self.requests.push(Request::Close { window: self.window, force: true });
    }

    /// Closes the calling window if its `can_close` agrees, as for File > Exit.
    pub fn request_close(&mut self) {
        self.requests.push(Request::Close { window: self.window, force: false });
    }

    pub fn minimize(&mut self) {
        self.requests.push(Request::Minimize(self.window));
    }

    /// Gives the calling window its app's current `preferred_size`.
    pub fn fit_window(&mut self) {
        self.requests.push(Request::Fit(self.window));
    }

    pub fn exit_windows(&mut self) {
        self.requests.push(Request::ExitWindows);
    }

    /// Shows a modal dialog; the answer arrives as `UiEvent::Dialog`.
    pub fn dialog(&mut self, spec: DialogSpec) {
        self.requests.push(Request::Dialog { owner: self.window, spec });
    }

    /// Message box with just an OK button. Its result can be ignored (tag 0).
    pub fn message(&mut self, title: &str, text: &str, icon: &'static str) {
        self.dialog(DialogSpec {
            tag: 0,
            title: title.into(),
            text: text.into(),
            icon,
            buttons: Buttons::Ok,
            input: None,
        });
    }

    pub fn error(&mut self, title: &str, error: impl std::fmt::Display) {
        self.message(title, &error.to_string(), "exclamation");
    }

    pub fn ask(&mut self, tag: u32, title: &str, text: &str, icon: &'static str, buttons: Buttons) {
        self.dialog(DialogSpec {
            tag,
            title: title.into(),
            text: text.into(),
            icon,
            buttons,
            input: None,
        });
    }

    /// One-line text input dialog.
    pub fn prompt(&mut self, tag: u32, title: &str, label: &str, initial: &str) {
        self.dialog(DialogSpec {
            tag,
            title: title.into(),
            text: label.into(),
            icon: "",
            buttons: Buttons::OkCancel,
            input: Some(initial.into()),
        });
    }

    /// Stores `settings` on disk, reporting failure to the user.
    pub fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(self.fs.root()) {
            self.error("Control Panel", format!("The settings could not be saved: {e}"));
        }
    }

    /// Text caret phase, blinking at the default CursorBlinkRate.
    pub fn caret_visible(&self) -> bool {
        self.active && ((self.now - self.started).as_millis() / 530).is_multiple_of(2)
    }
}
