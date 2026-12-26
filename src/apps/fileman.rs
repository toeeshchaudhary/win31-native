//! File Manager: browses all partitions.

use minifb::Key;

use crate::apps::App;
use crate::ctx::{Buttons, Ctx, DialogResult};
use crate::datetime::DateTime;
use crate::fs::{self, DirEntry, commas, kilobytes};
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::{ButtonGroup, ListAction, ListView, UiEvent, draw_button};

const OPEN: u32 = 1;
const UP: u32 = 2;
const NEW_FOLDER: u32 = 3;
const NEW_FILE: u32 = 4;
const DELETE: u32 = 5;
const REFRESH: u32 = 6;
const RENAME: u32 = 7;
const RUN: u32 = 8;
const EXIT: u32 = 9;
const PARTITIONS: u32 = 10;
const ABOUT: u32 = 11;
/// Plus the index of the partition.
const DRIVE: u32 = 100;

const TOOLS: [(u32, &str, i32); 5] = [
    (UP, "Up", 40),
    (NEW_FOLDER, "New Folder", 96),
    (NEW_FILE, "New Text File", 112),
    (DELETE, "Delete", 66),
    (REFRESH, "Refresh", 74),
];
const PAD: i32 = 4;
const DRIVE_W: i32 = 48;
const DRIVE_H: i32 = 22;
const TOOL_H: i32 = 24;
const PATH_H: i32 = 20;
const HEADER_H: i32 = 16;
const STATUS_H: i32 = 20;

struct FileManager {
    path: String,
    entries: Vec<DirEntry>,
    list: ListView,
    buttons: ButtonGroup,
    /// File system generation that `entries` shows.
    generation: u64,
    /// Path of the entry a delete or rename dialog is about.
    target: String,
}

pub fn launch(arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let mut app = FileManager {
        path: "C:\\".into(),
        entries: Vec::new(),
        list: ListView::new(17),
        buttons: ButtonGroup::default(),
        generation: 0,
        target: String::new(),
    };
    app.go(if arg.is_empty() { "C:\\" } else { arg }, ctx);
    Box::new(app)
}

struct Layout {
    drives: Vec<(u32, Rect)>,
    tools: Vec<(u32, Rect)>,
    path: Rect,
    header: Rect,
    list: Rect,
    status: Rect,
}

fn layout(r: Rect, partitions: usize) -> Layout {
    let per_row = ((r.w - PAD) / DRIVE_W).max(1);
    let n = partitions as i32;
    let drives = (0..n)
        .map(|i| {
            let (x, y) = (i % per_row * DRIVE_W, i / per_row * DRIVE_H);
            let rect = Rect::new(r.x + PAD + x, r.y + PAD + y, DRIVE_W - 2, DRIVE_H);
            (DRIVE + i as u32, rect)
        })
        .collect();
    let mut y = r.y + PAD + (n + per_row - 1) / per_row * DRIVE_H + PAD;
    let mut x = r.x + PAD;
    let tools = TOOLS
        .iter()
        .map(|(id, _, w)| {
            let b = Rect::new(x, y, *w, TOOL_H);
            x += w + PAD;
            (*id, b)
        })
        .collect();
    y += TOOL_H + PAD;
    let path = Rect::new(r.x + PAD, y, r.w - 2 * PAD, PATH_H);
    let header = Rect::new(path.x, path.bottom(), path.w, HEADER_H);
    let status = Rect::new(r.x, r.bottom() - STATUS_H, r.w, STATUS_H);
    let top = header.bottom();
    let list = Rect::new(path.x, top, path.w, (status.y - PAD - top).max(20));
    Layout { drives, tools, path, header, list, status }
}

/// Column positions relative to the row: size (right edge), date and time.
fn columns(w: i32) -> (i32, i32, i32) {
    let time = w - 78;
    let date = time - 74;
    (date - 14, date, time)
}

fn draw_entry(fb: &mut FrameBuffer, e: &DirEntry, r: Rect, selected: bool) {
    let color = if selected { WHITE } else { BLACK };
    let icon = if e.is_dir { FOLDER } else { DOCUMENT };
    fb.art(icon, r.x + 4, r.y + 2, |c| match c {
        b'X' => Some(BLACK),
        b'y' => Some(0xFFFF00),
        b'.' => Some(WHITE),
        b'-' => Some(SHADOW),
        _ => None,
    });
    let (size, date, time) = columns(r.w);
    let y = r.y + 2;
    let text_size = if e.is_dir { "<DIR>".to_string() } else { commas(e.size) };
    let size_x = r.x + size - Font::Sans.width(&text_size);
    let name = Font::Sans.fit(&e.name, size_x - r.x - 34);
    fb.text(Font::Sans, r.x + 24, y, &name, color);
    fb.text(Font::Sans, size_x, y, &text_size, color);
    if let Some(t) = e.modified.map(DateTime::from_system) {
        fb.text(Font::Sans, r.x + date, y, &t.date(), color);
        fb.text(Font::Sans, r.x + time, y, &t.time(), color);
    }
}

impl FileManager {
    fn drive(&self) -> char {
        self.path.chars().next().unwrap_or('C')
    }

    fn selected(&self) -> Option<&DirEntry> {
        self.entries.get(self.list.selected?)
    }

    /// Shows a directory; on failure the current one stays.
    fn go(&mut self, path: &str, ctx: &mut Ctx) {
        let listing = ctx.fs.canonical(path).and_then(|p| Ok((ctx.fs.list(&p)?, p)));
        match listing {
            Ok((entries, path)) => {
                self.list.set_count(entries.len());
                self.list.selected = (!entries.is_empty()).then_some(0);
                self.list.scroll_to_top();
                (self.entries, self.path) = (entries, path);
                self.generation = ctx.fs.generation();
            }
            Err(e) => ctx.error("File Manager", e),
        }
    }

    fn go_up(&mut self, rect: Rect, ctx: &mut Ctx) {
        let from = fs::file_name(&self.path).to_string();
        self.go(&fs::parent(&self.path), ctx);
        self.select_name(&from, rect, ctx);
    }

    fn select_name(&mut self, name: &str, rect: Rect, ctx: &Ctx) {
        if let Some(i) = self.entries.iter().position(|e| e.name.eq_ignore_ascii_case(name)) {
            self.list.select(i, layout(rect, ctx.fs.partitions().len()).list);
        }
    }

    /// Reloads, keeping the selection. Climbs up if the directory has disappeared.
    fn refresh(&mut self, rect: Rect, ctx: &mut Ctx) {
        self.generation = ctx.fs.generation();
        let name = self.selected().map(|e| e.name.clone());
        loop {
            if let Ok(entries) = ctx.fs.list(&self.path) {
                self.list.set_count(entries.len());
                self.entries = entries;
                break;
            }
            let up = fs::parent(&self.path);
            if up != self.path {
                self.path = up;
            } else if self.drive() != 'C' {
                self.path = "C:\\".into();
            } else {
                self.entries.clear();
                self.list.set_count(0);
                break;
            }
        }
        if let Some(name) = name {
            self.select_name(&name, rect, ctx);
        }
    }

    fn command(&mut self, id: u32, rect: Rect, ctx: &mut Ctx) {
        let selected = self.selected().map(|e| (e.name.clone(), e.is_dir));
        match (id, selected) {
            (UP, _) => self.go_up(rect, ctx),
            (REFRESH, _) => self.refresh(rect, ctx),
            (NEW_FOLDER, _) => ctx.prompt(NEW_FOLDER, "Create Directory", "Name:", "NEWDIR"),
            (NEW_FILE, _) => ctx.prompt(NEW_FILE, "New Text File", "Name:", "NEW.TXT"),
            (RUN, _) => ctx.run_dialog(),
            (EXIT, _) => ctx.request_close(),
            (PARTITIONS, _) => ctx.launch("partmgr", ""),
            (ABOUT, _) => ctx.launch("about", ""),
            (OPEN, Some((name, is_dir))) => {
                let path = fs::join(&self.path, &name);
                if is_dir { self.go(&path, ctx) } else { ctx.open_document(&path) }
            }
            (DELETE, Some((name, is_dir))) => {
                self.target = fs::join(&self.path, &name);
                let text = if is_dir {
                    format!("Delete directory {} and everything in it?", self.target)
                } else {
                    format!("Delete file {}?", self.target)
                };
                ctx.ask(DELETE, "Confirm Delete", &text, "exclamation", Buttons::YesNo);
            }
            (RENAME, Some((name, _))) => {
                self.target = fs::join(&self.path, &name);
                ctx.prompt(RENAME, "Rename", &format!("Rename {name} to:"), &name);
            }
            (id, _) if id >= DRIVE => {
                if let Some(p) = ctx.fs.partitions().get((id - DRIVE) as usize) {
                    let root = format!("{}:\\", p.letter);
                    self.go(&root, ctx);
                }
            }
            _ => {}
        }
    }

    fn dialog(&mut self, tag: u32, result: &DialogResult, rect: Rect, ctx: &mut Ctx) {
        let done = match (tag, result) {
            (NEW_FOLDER | NEW_FILE | RENAME, DialogResult::Ok(name)) => {
                let name = name.trim();
                let path = fs::join(&self.path, name);
                match tag {
                    _ if name.is_empty() => return,
                    _ if name.contains(['\\', '/']) => {
                        ctx.error("File Manager", format!("\"{name}\" is not a valid file name."));
                        return;
                    }
                    NEW_FOLDER => ctx.fs.create_dir(&path),
                    NEW_FILE => ctx.fs.create_file(&path),
                    _ => ctx.fs.rename(&self.target, name),
                }
                .map(|()| name.to_string())
            }
            (DELETE, DialogResult::Yes) => ctx.fs.delete(&self.target).map(|()| String::new()),
            _ => return,
        };
        self.refresh(rect, ctx);
        match done {
            Ok(name) => self.select_name(&name, rect, ctx),
            Err(e) => ctx.error("File Manager", e),
        }
    }

    /// Selects the next entry starting with `c`.
    fn jump(&mut self, c: char, rect: Rect, ctx: &Ctx) {
        let n = self.entries.len();
        let from = self.list.selected.map_or(0, |s| s + 1);
        let hit = (from..from + n).map(|i| i % n).find(|i| {
            let first = self.entries[*i].name.chars().next();
            first.is_some_and(|f| f.eq_ignore_ascii_case(&c))
        });
        if let Some(i) = hit {
            self.list.select(i, layout(rect, ctx.fs.partitions().len()).list);
        }
    }
}

impl App for FileManager {
    fn title(&self) -> String {
        format!("File Manager - [{}]", self.path)
    }

    fn icon(&self) -> &'static str {
        "winfile"
    }

    fn preferred_size(&self) -> (i32, i32) {
        (470, 320)
    }

    fn min_size(&self) -> (i32, i32) {
        (416, 200)
    }

    fn menus(&self) -> Vec<Menu> {
        let some = self.selected().is_some();
        vec![
            Menu::new(
                "&File",
                vec![
                    MenuItem::new(OPEN, "&Open").key("Enter").enabled(some),
                    MenuItem::new(NEW_FOLDER, "Cr&eate Directory..."),
                    MenuItem::new(NEW_FILE, "New &Text File..."),
                    MenuItem::new(RENAME, "Re&name...").key("F2").enabled(some),
                    MenuItem::new(DELETE, "&Delete...").key("Del").enabled(some),
                    MenuItem::separator(),
                    MenuItem::new(RUN, "&Run..."),
                    MenuItem::new(EXIT, "E&xit"),
                ],
            ),
            Menu::new("&Disk", vec![MenuItem::new(PARTITIONS, "&Partition Manager...")]),
            Menu::new(
                "&View",
                vec![
                    MenuItem::new(UP, "&Up One Level").key("Backspace"),
                    MenuItem::new(REFRESH, "&Refresh").key("F5"),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Windows...")]),
        ]
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        fb.fill(r, FACE);
        let parts = ctx.fs.partitions();
        let l = layout(r, parts.len());
        for ((id, b), p) in l.drives.iter().zip(parts) {
            let current = p.letter == self.drive();
            fb.panel(*b, !current && !self.buttons.is_down(*id));
            fb.frame(*b, if current { BLACK } else { SHADOW });
            fb.art(DISK, b.x + 5, b.y + 7, |c| match c {
                b'X' => Some(BLACK),
                b'.' => Some(WHITE),
                b'g' => Some(0x00FF00),
                _ => None,
            });
            fb.text(Font::System, b.x + 27, b.y + 3, &format!("{}:", p.letter), BLACK);
        }
        for ((id, b), (_, label, _)) in l.tools.iter().zip(TOOLS) {
            let enabled = match *id {
                UP => fs::parent(&self.path) != self.path,
                DELETE => self.selected().is_some(),
                _ => true,
            };
            draw_button(fb, *b, label, self.buttons.is_down(*id), false, enabled);
        }
        let label = ctx.fs.partition(self.drive()).map_or("", |p| p.label.as_str());
        let label = format!("[{label}]");
        let label_x = l.path.right() - Font::System.width(&label);
        let path = Font::System.fit(&self.path, label_x - l.path.x - 8);
        fb.text(Font::System, l.path.x + 2, l.path.y + 2, &path, BLACK);
        fb.text(Font::System, label_x, l.path.y + 2, &label, BLACK);

        let (size, date, time) = columns(l.list.w - crate::ui::SCROLLBAR - 1);
        let (hx, hy) = (l.header.x + 1, l.header.y + 1);
        let size_x = hx + size - Font::Sans.width("Size");
        for (x, text) in
            [(hx + 24, "Name"), (size_x, "Size"), (hx + date, "Date"), (hx + time, "Time")]
        {
            fb.text(Font::Sans, x, hy, text, BLACK);
        }
        let entries = &self.entries;
        self.list.draw(fb, l.list, |fb, i, row, selected| {
            draw_entry(fb, &entries[i], row, selected);
        });
        if self.entries.is_empty() {
            fb.text(Font::Sans, l.list.x + 24, l.list.y + 4, "No files found.", BLACK);
        }

        fb.hline(l.status.x, l.status.y, l.status.w, WHITE);
        let drive = self.drive();
        let free = kilobytes(ctx.fs.free_bytes(drive));
        let total = kilobytes(ctx.fs.partition(drive).map_or(0, |p| p.capacity));
        let bytes: u64 = self.entries.iter().map(|e| e.size).sum();
        let plural = if self.entries.len() == 1 { "" } else { "s" };
        let left = format!("{drive}: {free} free, {total} total");
        let right = format!("{} item{plural} ({} bytes)", self.entries.len(), commas(bytes));
        fb.text(Font::Sans, l.status.x + 8, l.status.y + 4, &left, BLACK);
        let right_x = l.status.right() - 8 - Font::Sans.width(&right);
        fb.text(Font::Sans, right_x, l.status.y + 4, &right, BLACK);
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        let l = layout(r, ctx.fs.partitions().len());
        let buttons: Vec<_> = l.drives.iter().chain(&l.tools).copied().collect();
        if let Some(id) = self.buttons.event(ev, &buttons) {
            self.command(id, r, ctx);
            return;
        }
        match ev {
            UiEvent::Menu(id) => self.command(*id, r, ctx),
            UiEvent::Dialog { tag, result } => self.dialog(*tag, result, r, ctx),
            UiEvent::Tick if self.generation != ctx.fs.generation() => self.refresh(r, ctx),
            UiEvent::Char(c) if !c.is_whitespace() => self.jump(*c, r, ctx),
            UiEvent::Key { key: Key::Backspace, .. } => self.command(UP, r, ctx),
            _ => {
                if let ListAction::Activated(_) = self.list.event(ev, l.list) {
                    self.command(OPEN, r, ctx);
                }
            }
        }
    }
}

const FOLDER: &[&str] = &[
    "  XXXXX",
    " X.y.yyX",
    "XXXXXXXXXXXXXX",
    "X.y.y.y.y.y.yX",
    "Xy.y.y.y.y.y.X",
    "X.y.y.y.y.y.yX",
    "Xy.y.y.y.y.y.X",
    "X.y.y.y.y.y.yX",
    "Xy.y.y.y.y.y.X",
    "X.y.y.y.y.y.yX",
    "XXXXXXXXXXXXXX",
];
const DOCUMENT: &[&str] = &[
    "  XXXXXXX",
    "  X.....XX",
    "  X.....X.X",
    "  X.---.XXXX",
    "  X........X",
    "  X.------.X",
    "  X........X",
    "  X.------.X",
    "  X........X",
    "  X.------.X",
    "  X........X",
    "  X.------.X",
    "  XXXXXXXXXX",
];
const DISK: &[&str] = &[
    " XXXXXXXXXXXXXXXX",
    "X................X",
    "X................X",
    "X..XXXXXXXXX..gg.X",
    "X................X",
    "X................X",
    " XXXXXXXXXXXXXXXX",
];
