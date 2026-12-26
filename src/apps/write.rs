//! Write: a simple word processor. Documents are stored as plain text.

mod text;

use crate::apps::App;
use crate::apps::document::{Act, Document, Next};
use crate::apps::notepad::{self, Format};
use crate::ctx::{Buttons, Ctx, DialogResult};
use crate::gfx::{CursorShape, Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::{ButtonGroup, UiEvent};
use text::{Align, BOLD, ITALIC, TextView, UNDERLINE};

const MAX_SIZE: u64 = 1024 * 1024;

const NEW: u32 = 1;
const OPEN: u32 = 2;
const SAVE: u32 = 3;
const SAVE_AS: u32 = 4;
const PRINT: u32 = 5;
const EXIT: u32 = 6;
const UNDO: u32 = 10;
const CUT: u32 = 11;
const COPY: u32 = 12;
const PASTE: u32 = 13;
const SELECT_ALL: u32 = 14;
const FIND: u32 = 20;
const FIND_NEXT: u32 = 21;
const SET_BOLD: u32 = 30;
const SET_ITALIC: u32 = 31;
const SET_UNDERLINE: u32 = 32;
const LEFT: u32 = 33;
const CENTER: u32 = 34;
const RIGHT: u32 = 35;
const WRAP: u32 = 36;
const ABOUT: u32 = 40;

const TAG_FIND: u32 = 1;
const TAG_PLAIN: u32 = 2;

const TOOLBAR_H: i32 = 30;
/// Commands on the toolbar and the gap before each.
const TOOLBAR: [(u32, i32); 7] = [
    (SET_BOLD, 6),
    (SET_ITALIC, 0),
    (SET_UNDERLINE, 0),
    (LEFT, 12),
    (CENTER, 0),
    (RIGHT, 0),
    (WRAP, 12),
];

struct Write {
    doc: Document,
    view: TextView,
    format: Format,
    buttons: ButtonGroup,
    search: String,
    /// Path to save to once the user accepts losing the formatting.
    unformatted: Option<String>,
    accepted: bool,
}

pub fn launch(arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let mut app = Write {
        doc: Document::new("Write", "E:\\DOCUMENTS\\UNTITLED.WRI"),
        view: TextView::new(""),
        format: notepad::NEW_FORMAT,
        buttons: ButtonGroup::default(),
        search: String::new(),
        unformatted: None,
        accepted: false,
    };
    if !arg.is_empty() {
        app.open(arg, ctx);
    }
    Box::new(app)
}

fn toolbar(r: Rect) -> Vec<(u32, Rect)> {
    let mut x = r.x;
    TOOLBAR
        .iter()
        .map(|(id, gap)| {
            x += gap;
            let b = Rect::new(x, r.y + 3, 25, 23);
            x += 24;
            (*id, b)
        })
        .collect()
}

fn text_rect(r: Rect) -> Rect {
    Rect::new(r.x, r.y + TOOLBAR_H, r.w, (r.h - TOOLBAR_H).max(0))
}

impl Write {
    fn open(&mut self, path: &str, ctx: &mut Ctx) {
        let result = ctx.fs.canonical(path).and_then(|path| {
            let size = ctx.fs.size(&path)?;
            Ok((path.clone(), if size > MAX_SIZE { None } else { Some(ctx.fs.read(&path)?) }))
        });
        match result {
            Err(e) => ctx.error("Write", e),
            Ok((path, None)) => ctx.error("Write", format!("{path} is too large for Write.")),
            Ok((path, Some(data))) => match notepad::decode(&data) {
                Some((text, format)) => {
                    self.set_text(&text, format);
                    self.doc.path = Some(path);
                }
                None => {
                    let text = format!(
                        "{path} is not a text document.\n\nWrite can only open plain text files."
                    );
                    ctx.error("Write", text);
                }
            },
        }
    }

    fn set_text(&mut self, text: &str, format: Format) {
        let wrap = self.view.wrap;
        self.view = TextView::new(text);
        self.view.wrap = wrap;
        self.format = format;
    }

    fn act(&mut self, act: Act, ctx: &mut Ctx) {
        match act {
            Act::None => {}
            Act::New => self.set_text("", notepad::NEW_FORMAT),
            Act::Load(path) => self.open(&path, ctx),
            Act::Save(path) if self.view.has_formatting() && !self.accepted => {
                let text = "Write saves documents as plain text. Character styles and \
                            alignment will not be in the file.\n\nDo you want to save it?";
                ctx.ask(TAG_PLAIN, "Write", text, "exclamation", Buttons::OkCancel);
                self.unformatted = Some(path);
            }
            Act::Save(path) => {
                let data = notepad::encode(&self.view.text(), self.format);
                match ctx.fs.write(&path, &data) {
                    Ok(()) => {
                        self.view.modified = false;
                        let next = self.doc.saved(path, ctx);
                        self.act(next, ctx);
                    }
                    Err(e) => {
                        self.doc.abandon();
                        ctx.error("Write", e);
                    }
                }
            }
        }
    }

    fn find_next(&mut self, ctx: &mut Ctx) {
        if self.search.is_empty() {
            ctx.prompt(TAG_FIND, "Find", "Find What:", "");
        } else if !self.view.find(&self.search) {
            ctx.message("Write", &format!("Cannot find \"{}\"", self.search), "info");
        }
    }

    fn command(&mut self, id: u32, ctx: &mut Ctx) {
        let modified = self.view.modified;
        match id {
            NEW | OPEN => {
                let next = if id == NEW { Next::New } else { Next::Open };
                let act = self.doc.leave(next, modified, ctx);
                self.act(act, ctx);
            }
            SAVE => {
                let act = self.doc.save(ctx);
                self.act(act, ctx);
            }
            SAVE_AS => self.doc.save_as(ctx),
            PRINT => ctx.message("Write", "No printer installed.", "info"),
            EXIT => ctx.request_close(),
            UNDO => self.view.undo(),
            CUT => self.view.cut(&mut ctx.clipboard),
            COPY => self.view.copy(&mut ctx.clipboard),
            PASTE => self.view.insert(&ctx.clipboard),
            SELECT_ALL => self.view.select_all(),
            FIND => ctx.prompt(TAG_FIND, "Find", "Find What:", &self.search),
            FIND_NEXT => self.find_next(ctx),
            SET_BOLD => self.view.toggle_style(BOLD),
            SET_ITALIC => self.view.toggle_style(ITALIC),
            SET_UNDERLINE => self.view.toggle_style(UNDERLINE),
            LEFT => self.view.set_align(Align::Left),
            CENTER => self.view.set_align(Align::Center),
            RIGHT => self.view.set_align(Align::Right),
            WRAP => self.view.wrap = !self.view.wrap,
            ABOUT => ctx.launch("about", ""),
            _ => {}
        }
    }

    fn dialog(&mut self, tag: u32, result: &DialogResult, ctx: &mut Ctx) {
        match (tag, result) {
            (TAG_FIND, DialogResult::Ok(text)) if !text.is_empty() => {
                self.search = text.clone();
                self.find_next(ctx);
            }
            (TAG_FIND, _) => {}
            (TAG_PLAIN, DialogResult::Ok(_)) => {
                self.accepted = true;
                if let Some(path) = self.unformatted.take() {
                    self.act(Act::Save(path), ctx);
                }
            }
            (TAG_PLAIN, _) => self.doc.abandon(),
            _ => {
                let act = self.doc.dialog(tag, result, ctx);
                self.act(act, ctx);
            }
        }
    }

    /// Whether a formatting command is in effect at the caret.
    fn is_on(&self, id: u32) -> bool {
        match id {
            SET_BOLD => self.view.style() & BOLD != 0,
            SET_ITALIC => self.view.style() & ITALIC != 0,
            SET_UNDERLINE => self.view.style() & UNDERLINE != 0,
            LEFT => self.view.align() == Align::Left,
            CENTER => self.view.align() == Align::Center,
            RIGHT => self.view.align() == Align::Right,
            WRAP => self.view.wrap,
            _ => false,
        }
    }

    fn draw_toolbar(&self, fb: &mut FrameBuffer, r: Rect) {
        fb.fill(Rect::new(r.x, r.y, r.w, TOOLBAR_H), FACE);
        fb.hline(r.x, r.y + TOOLBAR_H - 1, r.w, BLACK);
        for (id, b) in toolbar(r) {
            let on = self.is_on(id) || self.buttons.is_down(id);
            fb.frame(b, BLACK);
            let face = b.inset(1);
            if on {
                fb.dither(face, WHITE, FACE);
                fb.hline(face.x, face.y, face.w, SHADOW);
                fb.vline(face.x, face.y, face.h, SHADOW);
            } else {
                fb.fill(face, FACE);
                fb.bevel(face, true, 1);
            }
            draw_symbol(fb, id, b.offset(i32::from(on), i32::from(on)));
        }
    }
}

fn draw_symbol(fb: &mut FrameBuffer, id: u32, b: Rect) {
    let font = Font::System;
    let (x, y) = (b.x + 7, b.y + 4);
    match id {
        SET_BOLD => {
            fb.text(font, x, y, "B", BLACK);
            fb.text(font, x + 1, y, "B", BLACK);
        }
        SET_ITALIC => {
            for band in 0..4 {
                let rows = Rect::new(b.x, y + band * 4, b.w, 4);
                fb.clipped(rows, |fb| fb.text(font, x + 4 - band, y, "I", BLACK));
            }
        }
        SET_UNDERLINE => {
            fb.text(font, x, y - 1, "U", BLACK);
            fb.hline(x, y + 13, 10, BLACK);
        }
        // Lines of text, or an arrow returning to the next line for word wrap.
        WRAP => {
            fb.hline(b.x + 5, b.y + 6, 15, BLACK);
            fb.hline(b.x + 5, b.y + 11, 13, BLACK);
            fb.vline(b.x + 18, b.y + 11, 6, BLACK);
            fb.hline(b.x + 12, b.y + 16, 7, BLACK);
            for i in 0..4 {
                fb.vline(b.x + 11 + i, b.y + 16 - i, 2 * i + 1, BLACK);
            }
        }
        _ => {
            for (row, w) in (0..).zip([15, 9, 13, 7]) {
                let x = match id {
                    LEFT => 0,
                    CENTER => (15 - w) / 2,
                    _ => 15 - w,
                };
                fb.fill(Rect::new(b.x + 5 + x, b.y + 5 + row * 4, w, 1), BLACK);
            }
        }
    }
}

impl App for Write {
    fn title(&self) -> String {
        self.doc.title(self.view.modified)
    }

    fn icon(&self) -> &'static str {
        "write"
    }

    fn menus(&self) -> Vec<Menu> {
        let sel = self.view.has_selection();
        let toggle = |id, label: &str| MenuItem::new(id, label).checked(self.is_on(id));
        vec![
            Menu::new(
                "&File",
                vec![
                    MenuItem::new(NEW, "&New").key("Ctrl+N"),
                    MenuItem::new(OPEN, "&Open...").key("Ctrl+O"),
                    MenuItem::new(SAVE, "&Save").key("Ctrl+S"),
                    MenuItem::new(SAVE_AS, "Save &As..."),
                    MenuItem::new(PRINT, "&Print...").key("Ctrl+P"),
                    MenuItem::separator(),
                    MenuItem::new(EXIT, "E&xit"),
                ],
            ),
            Menu::new(
                "&Edit",
                vec![
                    MenuItem::new(UNDO, "&Undo").key("Ctrl+Z").enabled(self.view.can_undo()),
                    MenuItem::separator(),
                    MenuItem::new(CUT, "Cu&t").key("Ctrl+X").enabled(sel),
                    MenuItem::new(COPY, "&Copy").key("Ctrl+C").enabled(sel),
                    MenuItem::new(PASTE, "&Paste").key("Ctrl+V"),
                    MenuItem::separator(),
                    MenuItem::new(SELECT_ALL, "Select &All").key("Ctrl+A"),
                ],
            ),
            Menu::new(
                "Fi&nd",
                vec![
                    MenuItem::new(FIND, "&Find...").key("Ctrl+F"),
                    MenuItem::new(FIND_NEXT, "Find &Next").key("F3"),
                ],
            ),
            Menu::new(
                "F&ormat",
                vec![
                    toggle(SET_BOLD, "&Bold").key("Ctrl+B"),
                    toggle(SET_ITALIC, "&Italic").key("Ctrl+I"),
                    toggle(SET_UNDERLINE, "&Underline").key("Ctrl+U"),
                    MenuItem::separator(),
                    toggle(LEFT, "&Left").key("Ctrl+L"),
                    toggle(CENTER, "&Centered").key("Ctrl+E"),
                    toggle(RIGHT, "&Right").key("Ctrl+R"),
                    MenuItem::separator(),
                    toggle(WRAP, "&Word Wrap"),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Write...")]),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        (520, 380)
    }

    fn min_size(&self) -> (i32, i32) {
        (240, 120)
    }

    fn cursor(&self, x: i32, y: i32, r: Rect) -> CursorShape {
        if self.view.text_area(text_rect(r)).contains(x, y) {
            CursorShape::IBeam
        } else {
            CursorShape::Arrow
        }
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        self.view.draw(fb, text_rect(r), ctx.caret_visible());
        self.draw_toolbar(fb, r);
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        if let Some(id) = self.buttons.event(ev, &toolbar(r)) {
            self.command(id, ctx);
        }
        match ev {
            UiEvent::Menu(id) => self.command(*id, ctx),
            UiEvent::Dialog { tag, result } => self.dialog(*tag, result, ctx),
            UiEvent::MouseDown { y, .. } if *y < text_rect(r).y => {}
            _ => self.view.event(ev, text_rect(r), &mut ctx.clipboard),
        }
    }

    fn can_close(&mut self, ctx: &mut Ctx) -> bool {
        if self.view.modified {
            let act = self.doc.leave(Next::Close, true, ctx);
            self.act(act, ctx);
        }
        !self.view.modified
    }
}
