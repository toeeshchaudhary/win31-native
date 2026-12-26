//! Notepad: a plain text editor.

use crate::apps::App;
use crate::ctx::{Buttons, Ctx, DialogResult};
use crate::datetime::DateTime;
use crate::editor::Editor;
use crate::fs;
use crate::gfx::{CursorShape, FrameBuffer, Rect};
use crate::menu::{Menu, MenuItem};
use crate::ui::UiEvent;

const MAX_SIZE: u64 = 4 * 1024 * 1024;

const NEW: u32 = 1;
const OPEN: u32 = 2;
const SAVE: u32 = 3;
const SAVE_AS: u32 = 4;
const EXIT: u32 = 5;
const UNDO: u32 = 10;
const CUT: u32 = 11;
const COPY: u32 = 12;
const PASTE: u32 = 13;
const DELETE: u32 = 14;
const SELECT_ALL: u32 = 15;
const TIME_DATE: u32 = 16;
const FIND: u32 = 20;
const FIND_NEXT: u32 = 21;
const ABOUT: u32 = 30;

const TAG_OPEN: u32 = 1;
const TAG_SAVE_AS: u32 = 2;
const TAG_SAVE_CHANGES: u32 = 3;
const TAG_OVERWRITE: u32 = 4;
const TAG_FIND: u32 = 5;

/// How a document is stored on disk, preserved across a load and save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Format {
    crlf: bool,
    /// Single-byte Windows text rather than UTF-8.
    latin1: bool,
}

/// What to do once unsaved changes have been dealt with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Next {
    New,
    Open,
    Close,
}

struct Notepad {
    editor: Editor,
    path: Option<String>,
    format: Format,
    next: Option<Next>,
    /// Path awaiting confirmation to overwrite.
    pending: String,
    search: String,
}

pub fn launch(arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let mut app = Notepad {
        editor: Editor::new(""),
        path: None,
        format: NEW_FORMAT,
        next: None,
        pending: String::new(),
        search: String::new(),
    };
    if !arg.is_empty() {
        app.open(arg, ctx);
    }
    Box::new(app)
}

pub(super) const NEW_FORMAT: Format = Format { crlf: true, latin1: false };

/// None if the data is binary.
pub(super) fn decode(data: &[u8]) -> Option<(String, Format)> {
    if data.contains(&0) {
        return None;
    }
    let (text, latin1) = match std::str::from_utf8(data) {
        Ok(s) => (s.to_string(), false),
        Err(_) => (data.iter().map(|b| char::from(*b)).collect(), true),
    };
    let crlf = text.contains("\r\n") || !text.contains('\n');
    Some((text, Format { crlf, latin1 }))
}

pub(super) fn encode(text: &str, format: Format) -> Vec<u8> {
    let text = if format.crlf { text.replace('\n', "\r\n") } else { text.to_string() };
    if format.latin1
        && let Ok(bytes) = text.chars().map(|c| u8::try_from(u32::from(c))).collect()
    {
        return bytes;
    }
    text.into_bytes()
}

impl Notepad {
    fn name(&self) -> &str {
        self.path.as_deref().map_or("(Untitled)", fs::file_name)
    }

    fn open(&mut self, path: &str, ctx: &mut Ctx) {
        let result = ctx.fs.canonical(path).and_then(|path| {
            let size = ctx.fs.size(&path)?;
            Ok((path.clone(), if size > MAX_SIZE { None } else { Some(ctx.fs.read(&path)?) }))
        });
        match result {
            Err(e) => ctx.error("Notepad", e),
            Ok((path, None)) => {
                ctx.error("Notepad", format!("{path} is too large for Notepad."));
            }
            Ok((path, Some(data))) => match decode(&data) {
                Some((text, format)) => {
                    self.editor = Editor::new(&text);
                    self.format = format;
                    self.path = Some(path);
                }
                None => ctx.error("Notepad", format!("{path} is not a text file.")),
            },
        }
    }

    fn prompt_open(&self, ctx: &mut Ctx) {
        let dir = self.path.as_deref().map_or("C:\\".into(), fs::parent);
        ctx.prompt(TAG_OPEN, "Open", "File Name:", &fs::join(&dir, ""));
    }

    fn prompt_save_as(&self, ctx: &mut Ctx) {
        let path = self.path.as_deref().unwrap_or("E:\\DOCUMENTS\\UNTITLED.TXT");
        ctx.prompt(TAG_SAVE_AS, "Save As", "File Name:", path);
    }

    fn save(&mut self, ctx: &mut Ctx) {
        match self.path.clone() {
            Some(path) => self.save_to(&path, ctx),
            None => self.prompt_save_as(ctx),
        }
    }

    fn save_to(&mut self, path: &str, ctx: &mut Ctx) {
        let data = encode(&self.editor.text(), self.format);
        match ctx.fs.write(path, &data) {
            Ok(()) => {
                self.path = Some(path.into());
                self.editor.modified = false;
                self.proceed(ctx);
            }
            Err(e) => {
                self.next = None;
                ctx.error("Notepad", e);
            }
        }
    }

    /// Runs `next` right away, or after asking about unsaved changes.
    fn guard(&mut self, next: Next, ctx: &mut Ctx) {
        self.next = Some(next);
        if self.editor.modified {
            let text = format!(
                "The text in the {} file has changed.\n\nDo you want to save the changes?",
                self.name()
            );
            let buttons = Buttons::YesNoCancel;
            ctx.ask(TAG_SAVE_CHANGES, "Notepad", &text, "exclamation", buttons);
        } else {
            self.proceed(ctx);
        }
    }

    fn proceed(&mut self, ctx: &mut Ctx) {
        match self.next.take() {
            Some(Next::New) => {
                self.editor = Editor::new("");
                self.path = None;
                self.format = NEW_FORMAT;
            }
            Some(Next::Open) => self.prompt_open(ctx),
            Some(Next::Close) => ctx.close(),
            None => {}
        }
    }

    fn find_next(&mut self, ctx: &mut Ctx) {
        if self.search.is_empty() {
            ctx.prompt(TAG_FIND, "Find", "Find What:", "");
        } else if !self.editor.find(&self.search) {
            let text = format!("Cannot find \"{}\"", self.search);
            ctx.message("Notepad", &text, "info");
        }
    }

    fn command(&mut self, id: u32, ctx: &mut Ctx) {
        match id {
            NEW => self.guard(Next::New, ctx),
            OPEN => self.guard(Next::Open, ctx),
            SAVE => self.save(ctx),
            SAVE_AS => self.prompt_save_as(ctx),
            EXIT => ctx.request_close(),
            UNDO => self.editor.undo(),
            CUT => self.editor.cut(&mut ctx.clipboard),
            COPY => self.editor.copy(&mut ctx.clipboard),
            PASTE => self.editor.insert(&ctx.clipboard),
            DELETE => self.editor.delete_selection(),
            SELECT_ALL => self.editor.select_all(),
            TIME_DATE => {
                let now = DateTime::now();
                self.editor.insert(&format!("{} {}", now.time(), now.date()));
            }
            FIND => ctx.prompt(TAG_FIND, "Find", "Find What:", &self.search),
            FIND_NEXT => self.find_next(ctx),
            ABOUT => ctx.launch("about", ""),
            _ => {}
        }
    }

    fn dialog(&mut self, tag: u32, result: &DialogResult, ctx: &mut Ctx) {
        match (tag, result) {
            (TAG_OPEN, DialogResult::Ok(path)) => self.open(path, ctx),
            (TAG_SAVE_AS, DialogResult::Ok(path)) => match ctx.fs.canonical(path) {
                Err(e) => {
                    self.next = None;
                    ctx.error("Notepad", e);
                }
                Ok(path) if ctx.fs.exists(&path) && self.path.as_ref() != Some(&path) => {
                    let text =
                        format!("{path}\nThis file already exists.\n\nReplace existing file?");
                    ctx.ask(TAG_OVERWRITE, "Save As", &text, "exclamation", Buttons::YesNo);
                    self.pending = path;
                }
                Ok(path) => self.save_to(&path, ctx),
            },
            (TAG_OVERWRITE, DialogResult::Yes) => {
                let path = std::mem::take(&mut self.pending);
                self.save_to(&path, ctx);
            }
            (TAG_SAVE_CHANGES, DialogResult::Yes) => self.save(ctx),
            (TAG_SAVE_CHANGES, DialogResult::No) => {
                if self.next == Some(Next::Close) {
                    self.editor.modified = false;
                }
                self.proceed(ctx);
            }
            (TAG_FIND, DialogResult::Ok(text)) if !text.is_empty() => {
                self.search = text.clone();
                self.find_next(ctx);
            }
            (TAG_SAVE_AS | TAG_SAVE_CHANGES | TAG_OVERWRITE, _) => self.next = None,
            _ => {}
        }
    }
}

impl App for Notepad {
    fn title(&self) -> String {
        let marker = if self.editor.modified { "*" } else { "" };
        format!("Notepad - {}{marker}", self.name())
    }

    fn icon(&self) -> &'static str {
        "notepad"
    }

    fn preferred_size(&self) -> (i32, i32) {
        (440, 280)
    }

    fn menus(&self) -> Vec<Menu> {
        let sel = self.editor.has_selection();
        vec![
            Menu::new(
                "&File",
                vec![
                    MenuItem::new(NEW, "&New").key("Ctrl+N"),
                    MenuItem::new(OPEN, "&Open...").key("Ctrl+O"),
                    MenuItem::new(SAVE, "&Save").key("Ctrl+S"),
                    MenuItem::new(SAVE_AS, "Save &As..."),
                    MenuItem::separator(),
                    MenuItem::new(EXIT, "E&xit"),
                ],
            ),
            Menu::new(
                "&Edit",
                vec![
                    MenuItem::new(UNDO, "&Undo").key("Ctrl+Z").enabled(self.editor.can_undo()),
                    MenuItem::separator(),
                    MenuItem::new(CUT, "Cu&t").key("Ctrl+X").enabled(sel),
                    MenuItem::new(COPY, "&Copy").key("Ctrl+C").enabled(sel),
                    MenuItem::new(PASTE, "&Paste").key("Ctrl+V"),
                    MenuItem::new(DELETE, "De&lete").key("Del").enabled(sel),
                    MenuItem::separator(),
                    MenuItem::new(SELECT_ALL, "Select &All").key("Ctrl+A"),
                    MenuItem::new(TIME_DATE, "Time/&Date").key("F5"),
                ],
            ),
            Menu::new(
                "&Search",
                vec![
                    MenuItem::new(FIND, "&Find...").key("Ctrl+F"),
                    MenuItem::new(FIND_NEXT, "Find &Next").key("F3"),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Notepad...")]),
        ]
    }

    fn draw(&mut self, fb: &mut FrameBuffer, rect: Rect, ctx: &mut Ctx) {
        self.editor.draw(fb, rect, ctx.caret_visible());
    }

    fn event(&mut self, ev: &UiEvent, rect: Rect, ctx: &mut Ctx) {
        match ev {
            UiEvent::Menu(id) => self.command(*id, ctx),
            UiEvent::Dialog { tag, result } => self.dialog(*tag, result, ctx),
            _ => self.editor.event(ev, rect, &mut ctx.clipboard),
        }
    }

    fn can_close(&mut self, ctx: &mut Ctx) -> bool {
        if self.editor.modified {
            self.guard(Next::Close, ctx);
        }
        !self.editor.modified
    }

    fn cursor(&self, x: i32, y: i32, rect: Rect) -> CursorShape {
        if Editor::text_area(rect).contains(x, y) { CursorShape::IBeam } else { CursorShape::Arrow }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_round_trip_byte_for_byte() {
        for data in [&b"a\r\nb\r\n"[..], b"a\nb", b"", b"caf\xe9\r\n", "caf\u{e9}\n".as_bytes()] {
            let (text, format) = decode(data).unwrap();
            assert_eq!(encode(&Editor::new(&text).text(), format), data);
        }
        assert!(decode(b"MZ\0").is_none());
        // Text that no longer fits the original encoding is upgraded, not damaged.
        let latin1 = Format { crlf: false, latin1: true };
        assert_eq!(encode("\u{2022}", latin1), "\u{2022}".as_bytes());
    }
}
