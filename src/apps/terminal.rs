//! MS-DOS Prompt: a command line for the virtual drives.

mod shell;

use minifb::Key;

use crate::apps::{self, App};
use crate::ctx::Ctx;
use crate::gfx::{CursorShape, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::{MouseButton, SCROLLBAR, ScrollBar, UiEvent};
use shell::{Action, Shell};

const PASTE: u32 = 1;
const CLEAR: u32 = 2;
const EXIT: u32 = 3;
const ABOUT: u32 = 10;

const CELL_W: i32 = 8;
const CELL_H: i32 = 16;
const PAD: i32 = 4;
const TEXT: u32 = 0xC0C0C0;
const MAX_LINES: usize = 1000;
const MAX_INPUT: usize = 127;
const MAX_HISTORY: usize = 50;

struct Terminal {
    shell: Shell,
    /// Everything printed so far, not wrapped.
    lines: Vec<String>,
    input: Vec<char>,
    caret: usize,
    history: Vec<String>,
    /// Entry being recalled; equal to the length while typing something new.
    recalled: usize,
    bar: ScrollBar,
    /// Scroll to the prompt when drawing next.
    follow: bool,
}

pub fn launch(_arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let mut app = Terminal {
        shell: Shell::new(&ctx.fs),
        lines: Vec::new(),
        input: Vec::new(),
        caret: 0,
        history: Vec::new(),
        recalled: 0,
        bar: ScrollBar::vertical(),
        follow: true,
    };
    app.print("Win31 Native MS-DOS Prompt\nType HELP for a list of commands.\n\n");
    Box::new(app)
}

fn bar_rect(r: Rect) -> Rect {
    Rect::new(r.right() - SCROLLBAR + 1, r.y - 1, SCROLLBAR, r.h + 2)
}

fn text_rect(r: Rect) -> Rect {
    Rect::new(r.x, r.y, r.w - SCROLLBAR + 1, r.h)
}

/// Text cells per row and rows that fit.
fn grid(r: Rect) -> (usize, usize) {
    let t = text_rect(r);
    let cells = |len: i32, cell: i32| ((len - 2 * PAD) / cell).max(1) as usize;
    (cells(t.w, CELL_W), cells(t.h, CELL_H))
}

/// Screen rows a line of `len` characters takes up.
fn rows(len: usize, cols: usize) -> usize {
    len.div_ceil(cols).max(1)
}

fn draw_char(fb: &mut FrameBuffer, x: i32, y: i32, c: char) {
    // Characters outside ASCII appear as a small box.
    const UNKNOWN: [u8; 8] = [0x00, 0x3E, 0x22, 0x22, 0x22, 0x3E, 0x00, 0x00];
    let index = u32::from(c).wrapping_sub(u32::from(crate::glyphs::FIRST)) as usize;
    let glyph = crate::glyphs::GLYPHS.get(index).unwrap_or(&UNKNOWN);
    for (dy, row) in (0..).zip(glyph) {
        for dx in (0..CELL_W).filter(|dx| row >> dx & 1 == 1) {
            fb.vline(x + dx, y + dy * 2, 2, TEXT);
        }
    }
}

impl Terminal {
    fn print(&mut self, text: &str) {
        for line in text.replace("\r\n", "\n").split_terminator('\n') {
            let mut out = String::new();
            let mut col = 0;
            for c in line.chars() {
                match c {
                    '\t' => {
                        let n = 8 - col % 8;
                        out.extend(std::iter::repeat_n(' ', n));
                        col += n;
                        continue;
                    }
                    c if c.is_control() => {}
                    c => {
                        out.push(c);
                        col += 1;
                    }
                }
            }
            self.lines.push(out);
        }
        let excess = self.lines.len().saturating_sub(MAX_LINES);
        self.lines.drain(..excess);
        self.follow = true;
    }

    fn enter(&mut self, ctx: &mut Ctx) {
        let line: String = std::mem::take(&mut self.input).into_iter().collect();
        self.caret = 0;
        self.print(&format!("{}{line}\n", self.shell.prompt()));
        let answering = self.shell.prompt().ends_with('?');
        if !line.trim().is_empty() && !answering && self.history.last() != Some(&line) {
            self.history.push(line.clone());
            if self.history.len() > MAX_HISTORY {
                self.history.remove(0);
            }
        }
        self.recalled = self.history.len();

        if let Some(program) = self.shell.program(&line, &ctx.fs) {
            self.print("\n");
            return ctx.run_real_program(program);
        }
        let (output, action) = self.shell.execute(&line, &mut ctx.fs);
        self.print(&output);
        match action {
            Some(Action::Clear) => self.lines.clear(),
            Some(Action::Exit) => ctx.close(),
            Some(Action::Run(name, arg)) => {
                let stem = name.strip_suffix(".exe").or(name.strip_suffix(".com")).unwrap_or(&name);
                match apps::find(stem) {
                    Some(app) => ctx.launch(app.id, &arg),
                    None => self.print("Bad command or file name\n"),
                }
            }
            None => {}
        }
        if !line.trim().is_empty() && !self.lines.is_empty() && !answering {
            self.print("\n");
        }
    }

    fn insert(&mut self, text: &str) {
        // Only the first line: running a pasted program unseen would be dangerous.
        let line = text.lines().next().unwrap_or("");
        for c in line.chars().filter(|c| !c.is_control()) {
            if self.input.len() < MAX_INPUT {
                self.input.insert(self.caret, c);
                self.caret += 1;
            }
        }
        self.follow = true;
    }

    fn recall(&mut self, index: usize) {
        self.recalled = index.min(self.history.len());
        self.input =
            self.history.get(self.recalled).map_or(Vec::new(), |line| line.chars().collect());
        self.caret = self.input.len();
    }

    fn key(&mut self, key: Key, ctx: &mut Ctx) {
        let page = self.bar.page;
        match key {
            Key::PageUp => return self.bar.scroll(-page),
            Key::PageDown => return self.bar.scroll(page),
            Key::Enter => self.enter(ctx),
            Key::Backspace if self.caret > 0 => {
                self.caret -= 1;
                self.input.remove(self.caret);
            }
            Key::Delete if self.caret < self.input.len() => {
                self.input.remove(self.caret);
            }
            Key::Escape => {
                self.input.clear();
                self.caret = 0;
                self.recalled = self.history.len();
            }
            Key::Left => self.caret = self.caret.saturating_sub(1),
            Key::Right => self.caret = (self.caret + 1).min(self.input.len()),
            Key::Home => self.caret = 0,
            Key::End => self.caret = self.input.len(),
            Key::Up => self.recall(self.recalled.saturating_sub(1)),
            Key::Down => self.recall(self.recalled + 1),
            _ => return,
        }
        self.follow = true;
    }

    /// The prompt followed by the input, and the caret's index in that line.
    fn input_line(&self) -> (String, usize) {
        let prompt = self.shell.prompt();
        let caret = prompt.chars().count() + self.caret;
        (prompt + &self.input.iter().collect::<String>(), caret)
    }
}

impl App for Terminal {
    fn title(&self) -> String {
        "MS-DOS Prompt".into()
    }

    fn icon(&self) -> &'static str {
        "dos"
    }

    fn menus(&self) -> Vec<Menu> {
        vec![
            Menu::new(
                "&Edit",
                vec![
                    MenuItem::new(PASTE, "&Paste").key("Ctrl+V"),
                    MenuItem::new(CLEAR, "&Clear Screen").key("Ctrl+L"),
                    MenuItem::separator(),
                    MenuItem::new(EXIT, "E&xit"),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Windows...")]),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        (560, 340)
    }

    fn min_size(&self) -> (i32, i32) {
        (200, 80)
    }

    fn cursor(&self, x: i32, y: i32, r: Rect) -> CursorShape {
        if text_rect(r).contains(x, y) { CursorShape::IBeam } else { CursorShape::Arrow }
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        let (cols, visible) = grid(r);
        let (input, caret) = self.input_line();
        let input_len = input.chars().count().max(caret + 1);
        let printed: usize = self.lines.iter().map(|l| rows(l.chars().count(), cols)).sum();
        let total = printed + rows(input_len, cols);
        self.bar.set_range(total as i32 - visible as i32, (visible as i32 - 1).max(1));
        if std::mem::take(&mut self.follow) {
            self.bar.pos = self.bar.max;
        }

        let area = text_rect(r);
        fb.fill(area, BLACK);
        let first = self.bar.pos;
        let at = |row: usize, col: usize| {
            let (x, y) = (col as i32 * CELL_W, (row as i32 - first) * CELL_H);
            (area.x + PAD + x, area.y + PAD + y)
        };
        fb.clipped(area, |fb| {
            let mut row = 0;
            for line in self.lines.iter().chain([&input]) {
                let height = rows(line.chars().count(), cols);
                let seen = row + height > first as usize && row <= first as usize + visible;
                if seen {
                    for (i, c) in line.chars().enumerate().filter(|(_, c)| *c != ' ') {
                        let (x, y) = at(row + i / cols, i % cols);
                        draw_char(fb, x, y, c);
                    }
                }
                row += height;
            }
            if ctx.caret_visible() {
                let (x, y) = at(printed + caret / cols, caret % cols);
                fb.fill(Rect::new(x, y + CELL_H - 3, CELL_W, 2), TEXT);
            }
        });
        self.bar.draw(fb, bar_rect(r));
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        if self.bar.event(ev, bar_rect(r)) {
            return;
        }
        match *ev {
            UiEvent::Menu(PASTE) => self.insert(&ctx.clipboard),
            UiEvent::MouseDown { button: MouseButton::Right, .. } => self.insert(&ctx.clipboard),
            UiEvent::Menu(CLEAR) => self.lines.clear(),
            UiEvent::Menu(EXIT) => ctx.request_close(),
            UiEvent::Menu(ABOUT) => ctx.launch("about", ""),
            UiEvent::Char(c) => self.insert(c.encode_utf8(&mut [0; 4])),
            UiEvent::Key { key: Key::C, mods } if mods.ctrl => {
                let line = format!("{}^C\n", self.input_line().0);
                self.print(&line);
                self.shell.cancel();
                self.input.clear();
                self.caret = 0;
            }
            UiEvent::Key { key, mods } if !mods.ctrl && !mods.alt => self.key(key, ctx),
            UiEvent::Wheel { notches, .. } => self.bar.scroll(notches * 3),
            _ => {}
        }
    }
}
