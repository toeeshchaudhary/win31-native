//! End-to-end tests: drive the desktop with raw input and render every step.
//!
//! Set WIN31_SHOTS to a directory to keep a PPM screenshot of each labelled step.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use minifb::Key;

use crate::apps::APPS;
use crate::ctx::Ctx;
use crate::fs::FileSystem;
use crate::gfx::{FrameBuffer, Rect, SCREEN, SCREEN_H, SCREEN_W};
use crate::ui::{Mods, MouseButton};
use crate::wm::{Desktop, Input};

/// Removed again when dropped.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("win31-test-{}-{n}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Rig {
    d: Desktop,
    fb: FrameBuffer,
    now: Instant,
    dir: TempDir,
}

const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false };
const ALT: Mods = Mods { ctrl: false, shift: false, alt: true };

impl Rig {
    fn new() -> Self {
        let dir = TempDir::new();
        let d = Desktop::new(Ctx::new(FileSystem::open(&dir.0).unwrap()));
        let fb = FrameBuffer::new(SCREEN_W, SCREEN_H);
        let mut rig = Self { d, fb, now: Instant::now(), dir };
        rig.step();
        rig
    }

    fn step(&mut self) {
        self.now += Duration::from_millis(16);
        self.d.ctx.now = self.now;
        self.d.tick();
        self.d.render(&mut self.fb, true);
    }

    fn input(&mut self, i: Input) {
        self.d.input(i);
        self.step();
    }

    fn press(&mut self, x: i32, y: i32) {
        self.input(Input::MouseMove(x, y));
        self.input(Input::MouseDown(MouseButton::Left, Mods::NONE));
    }

    fn release(&mut self) {
        self.input(Input::MouseUp(MouseButton::Left));
    }

    /// A single click, well apart from any earlier one.
    fn click(&mut self, x: i32, y: i32) {
        self.now += Duration::from_secs(1);
        self.d.ctx.now = self.now;
        self.press(x, y);
        self.release();
    }

    fn double_click(&mut self, x: i32, y: i32) {
        self.click(x, y);
        self.press(x, y);
        self.release();
    }

    fn drag(&mut self, from: (i32, i32), to: (i32, i32)) {
        self.now += Duration::from_secs(1);
        self.d.ctx.now = self.now;
        self.press(from.0, from.1);
        self.input(Input::MouseMove(to.0, to.1));
        self.release();
    }

    fn key(&mut self, key: Key, mods: Mods) {
        self.input(Input::Key(key, mods));
    }

    fn typed(&mut self, text: &str) {
        text.chars().for_each(|c| self.input(Input::Char(c)));
    }

    fn launch(&mut self, app: &str, arg: &str) -> (Rect, Rect) {
        self.d.ctx.launch(app, arg);
        self.step();
        self.d.front()
    }

    fn front_title(&self) -> String {
        self.d.titles().pop().unwrap()
    }

    fn dialog_title(&self) -> String {
        self.d.dialog().map_or(String::new(), |d| d.0)
    }

    fn shot(&self, name: &str) {
        save_shot(name, &self.fb);
    }
}

pub fn save_shot(name: &str, fb: &FrameBuffer) {
    if let Some(dir) = std::env::var_os("WIN31_SHOTS") {
        let path = PathBuf::from(dir).join(format!("{name}.ppm"));
        crate::write_ppm(&path, fb).unwrap();
    }
}

#[test]
fn program_manager_groups_and_launching() {
    let mut t = Rig::new();
    t.shot("01-boot");
    let (_, c) = t.d.front();
    // First icon of the Main group: File Manager.
    t.double_click(c.x + 12 + 40, c.y + 8 + 50);
    assert_eq!(t.front_title(), "File Manager - [C:\\]");
    t.shot("02-fileman");
    t.key(Key::F4, ALT);
    assert_eq!(t.front_title(), "Program Manager");
    // Open Accessories from its icon, move it, then close it by its control box.
    t.double_click(c.x + 4 + 75 + 37, c.bottom() - 40);
    t.shot("03-accessories");
    t.drag((c.x + 250, c.y + 34 + 10), (c.x + 300, c.y + 100));
    t.shot("04-moved-group");
    t.double_click(c.x + 60 + 50 + 10, c.y + 34 + 56 + 12);
    t.shot("05-closed-group");
    // Every menu opens and can be walked by keyboard.
    t.key(Key::F10, Mods::NONE);
    for _ in 0..4 {
        assert!(t.d.menu_is_open());
        t.key(Key::Down, Mods::NONE);
        t.key(Key::Right, Mods::NONE);
    }
    t.key(Key::Left, Mods::NONE);
    t.key(Key::Left, Mods::NONE);
    t.shot("06-window-menu");
    t.key(Key::Escape, Mods::NONE);
    assert!(!t.d.menu_is_open());
}

#[test]
fn window_management() {
    let mut t = Rig::new();
    let (r, _) = t.launch("notepad", "");
    t.drag((r.x + 200, r.y + 10), (r.x + 230, r.y + 60));
    let (moved, _) = t.d.front();
    assert_eq!((moved.x, moved.y), (r.x + 30, r.y + 50));
    t.double_click(moved.x + 200, moved.y + 10);
    assert_eq!(t.d.front().0, SCREEN);
    t.click(SCREEN_W - 5, 5); // restore
    assert_eq!(t.d.front().0, moved);
    // Size by the bottom right corner.
    let corner = (moved.right() - 2, moved.bottom() - 2);
    t.drag(corner, (corner.0 - 100, corner.1 - 50));
    let (sized, _) = t.d.front();
    assert_eq!((sized.w, sized.h), (moved.w - 100, moved.h - 50));
    // Minimize, then restore from the icon.
    t.click(sized.right() - 4 - 17 - 8, sized.y + 10);
    assert_eq!(t.front_title(), "Program Manager");
    let icon = t.d.first_icon().unwrap();
    t.shot("07-minimized");
    t.click(icon.x + 37, icon.y + 16);
    assert_eq!(t.d.front().0, sized);
    // Control box: one click opens the menu, a double click closes.
    t.click(sized.x + 10, sized.y + 10);
    assert!(t.d.menu_is_open());
    t.shot("08-system-menu");
    t.key(Key::Escape, Mods::NONE);
    t.double_click(sized.x + 10, sized.y + 10);
    assert_eq!(t.d.titles(), ["Program Manager"]);
    // Everything minimized leaves no active window; keys must be harmless.
    let (r, _) = t.d.front();
    t.click(r.right() - 4 - 17 - 8, r.y + 10);
    assert!(t.d.front_is_minimized());
    t.key(Key::F4, ALT);
    t.typed("x");
    t.key(Key::Escape, CTRL);
    assert!(t.d.menu_is_open());
    t.key(Key::Enter, Mods::NONE);
    assert!(!t.d.front_is_minimized());
}

#[test]
fn notepad_edit_and_save() {
    let mut t = Rig::new();
    t.launch("notepad", "");
    t.typed("Hello");
    t.key(Key::Enter, Mods::NONE);
    t.typed("World");
    assert_eq!(t.front_title(), "Notepad - (Untitled)*");
    // Closing asks first; Cancel keeps the window.
    t.key(Key::F4, ALT);
    assert!(t.d.dialog().is_some());
    t.shot("09-save-changes");
    t.key(Key::Escape, Mods::NONE);
    assert_eq!(t.d.titles().len(), 2);
    t.key(Key::S, CTRL);
    assert_eq!(t.dialog_title(), "Save As");
    t.typed("e:/documents/hello.txt");
    t.shot("10-save-as");
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(t.front_title(), "Notepad - hello.txt");
    let saved = std::fs::read(t.dir.0.join("E/DOCUMENTS/hello.txt")).unwrap();
    assert_eq!(saved, b"Hello\r\nWorld");
    // Close with changes: No discards, Yes saves.
    t.typed("!");
    t.key(Key::F4, ALT);
    t.key(Key::Y, Mods::NONE);
    assert_eq!(t.d.titles().len(), 1);
    assert_eq!(t.d.ctx.fs.read("E:\\DOCUMENTS\\HELLO.TXT").unwrap(), b"Hello\r\nWorld!");
    t.launch("notepad", "E:\\DOCUMENTS\\WELCOME.TXT");
    t.shot("11-notepad");
    t.key(Key::O, CTRL);
    t.typed("Q:\\NOPE");
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(t.dialog_title(), "Notepad");
}

#[test]
fn exiting_protects_unsaved_work() {
    let mut t = Rig::new();
    t.launch("notepad", "");
    t.typed("x");
    t.d.ctx.exit_windows();
    t.step();
    assert!(!t.d.exited && t.d.dialog().is_some());
    t.key(Key::N, Mods::NONE);
    assert_eq!(t.d.titles(), ["Program Manager"]);
    t.key(Key::F4, ALT);
    assert_eq!(t.dialog_title(), "Exit Windows");
    t.key(Key::Enter, Mods::NONE);
    assert!(t.d.exited);
}

#[test]
fn file_manager_navigation() {
    let mut t = Rig::new();
    let (_, c) = t.launch("fileman", "");
    // Third drive button, then DOCUMENTS and WELCOME.TXT.
    t.click(c.x + 4 + 2 * 48 + 20, c.y + 14);
    assert_eq!(t.front_title(), "File Manager - [E:\\]");
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(t.front_title(), "File Manager - [E:\\DOCUMENTS]");
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(t.front_title(), "Notepad - WELCOME.TXT");
    t.key(Key::F4, ALT);
    t.click(c.x + 4 + 40 + 4 + 20, c.y + 4 + 22 + 4 + 10); // New Folder
    assert_eq!(t.dialog_title(), "Create Directory");
    t.typed("Letters");
    t.key(Key::Enter, Mods::NONE);
    assert!(t.dir.0.join("E/DOCUMENTS/Letters").is_dir());
    t.shot("12-new-folder");
    t.key(Key::Delete, Mods::NONE);
    t.key(Key::Enter, Mods::NONE);
    assert!(!t.dir.0.join("E/DOCUMENTS/Letters").exists());
    t.key(Key::Backspace, Mods::NONE);
    assert_eq!(t.front_title(), "File Manager - [E:\\]");
    // Its drive vanishes from under it.
    t.d.ctx.fs.delete_partition('E').unwrap();
    t.step();
    assert_eq!(t.front_title(), "File Manager - [C:\\]");
}

#[test]
fn partition_manager_creates_and_deletes() {
    let mut t = Rig::new();
    let (_, c) = t.launch("partmgr", "");
    t.click(c.x + 40, c.bottom() - 20);
    assert_eq!(t.dialog_title(), "New Partition");
    t.typed("backup");
    t.key(Key::Enter, Mods::NONE);
    assert!(t.dir.0.join("F").is_dir());
    t.shot("13-partmgr");
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(t.front_title(), "File Manager - [F:\\]");
    t.key(Key::F4, ALT);
    t.key(Key::Delete, Mods::NONE);
    t.shot("14-delete-partition");
    t.key(Key::Y, Mods::NONE);
    assert!(!t.dir.0.join("F").exists());
    // C: is protected.
    t.key(Key::Home, Mods::NONE);
    t.key(Key::Delete, Mods::NONE);
    t.key(Key::Enter, Mods::NONE);
    assert!(t.dir.0.join("C/WINDOWS").is_dir());
}

#[test]
fn control_panel_settings_persist() {
    let mut t = Rig::new();
    t.launch("control", "");
    t.shot("15-control");
    let (_, c) = t.launch("desktop", "");
    t.key(Key::End, Mods::NONE);
    t.shot("16-desktop");
    t.click(c.right() - 50, c.y + 12 + 64 + 12); // Apply
    let (_, c) = t.launch("color", "");
    t.click(c.x + 14 + 5, c.y + 32 + 5); // black
    t.shot("17-color");
    t.key(Key::Enter, Mods::NONE);
    let reloaded = Ctx::new(FileSystem::open(&t.dir.0).unwrap()).settings;
    assert_eq!(reloaded, t.d.ctx.settings);
    assert_eq!(reloaded.color, 0);
    assert!(reloaded.wallpaper.is_some());
}

#[test]
fn every_app_launches_and_survives_abuse() {
    let mut t = Rig::new();
    for app in APPS {
        let (_, c) = t.launch(app.id, "");
        t.step();
        t.shot(&format!("app-{}", app.id));
        for (x, y) in [(5, 5), (c.w / 2, c.h / 2), (c.w - 5, c.h - 5)] {
            t.click(c.x + x, c.y + y);
            t.double_click(c.x + x, c.y + y);
        }
        for k in [Key::Tab, Key::Left, Key::Down, Key::PageDown, Key::End, Key::Backspace] {
            t.key(k, Mods::NONE);
        }
        t.input(Input::Wheel(3));
        t.input(Input::Wheel(-3));
        for _ in 0..5 {
            t.key(Key::Escape, Mods::NONE);
        }
        assert!(!t.d.exited, "{}", app.id);
    }
}

#[test]
fn run_dialog_and_desktop_menu() {
    let mut t = Rig::new();
    t.input(Input::MouseMove(600, 470));
    t.input(Input::MouseDown(MouseButton::Right, Mods::NONE));
    t.input(Input::MouseUp(MouseButton::Right));
    assert!(t.d.menu_is_open());
    t.shot("18-desktop-menu");
    t.key(Key::R, Mods::NONE);
    assert_eq!(t.dialog_title(), "Run");
    t.typed("notepad.exe c:\\readme.txt");
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(t.front_title(), "Notepad - README.TXT");
    for (command, title) in
        [("d:\\source", "File Manager - [D:\\SOURCE]"), ("winver", "About Windows")]
    {
        t.d.ctx.run_command(command);
        t.step();
        assert_eq!(t.front_title(), title);
    }
    t.shot("19-about");
    t.d.ctx.run_command("nonsense");
    t.step();
    assert!(t.d.dialog().unwrap().1.contains("nonsense"));
    t.shot("20-error");
}

/// Picks a menu item by the mnemonics of the menu and the item.
fn choose(t: &mut Rig, menu: Key, item: Key) {
    t.key(menu, ALT);
    assert!(t.d.menu_is_open());
    t.key(item, Mods::NONE);
}

#[test]
fn calculator_by_mouse_and_keyboard() {
    let mut t = Rig::new();
    let (_, c) = t.launch("calc", "");
    let button = |col: i32, row: i32| (c.x + 7 + col * 42 + 18, c.y + 44 + row * 43 + 18);
    for (col, row) in [(1, 1), (4, 2), (3, 2), (5, 4)] {
        let (x, y) = button(col, row); // 7 * 6 =
        t.click(x, y);
    }
    t.shot("30-calc");
    t.key(Key::C, CTRL);
    assert_eq!(t.d.ctx.clipboard, "42");
    t.typed("+8/0");
    t.key(Key::Enter, Mods::NONE);
    t.shot("31-calc-error");
    t.key(Key::Escape, Mods::NONE);
    t.d.ctx.clipboard = "1.5".into();
    t.key(Key::V, CTRL);
    t.typed("*3=");
    t.key(Key::C, CTRL);
    assert_eq!(t.d.ctx.clipboard, "4.5");
    t.d.ctx.clipboard = "words".into();
    t.key(Key::V, CTRL);
    assert_eq!(t.dialog_title(), "Calculator");
}

#[test]
fn clock_modes() {
    let mut t = Rig::new();
    let (_, c) = t.launch("clock", "");
    t.shot("32-clock");
    // Hash the whole client area: a single pixel can be a hand in analog and black text in
    // digital at the same time.
    let face = |t: &Rig| -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for y in c.y..c.y + 100 {
            for x in c.x..c.x + 130 {
                h = (h ^ u64::from(t.fb.pixels[(y * SCREEN_W + x) as usize]))
                    .wrapping_mul(0x100000001b3);
            }
        }
        h
    };
    let analog = face(&t);
    choose(&mut t, Key::V, Key::D);
    t.shot("33-clock-digital");
    assert_ne!(face(&t), analog);
    choose(&mut t, Key::V, Key::S);
    t.shot("34-clock-no-seconds");
}

#[test]
fn terminal_session() {
    let mut t = Rig::new();
    t.launch("terminal", "");
    let run = |t: &mut Rig, line: &str| {
        t.typed(line);
        t.key(Key::Enter, Mods::NONE);
    };
    run(&mut t, "dir");
    run(&mut t, "e:");
    run(&mut t, "md letters");
    assert!(t.dir.0.join("E/letters").is_dir());
    t.key(Key::Up, Mods::NONE); // recall, and edit into "rd letters"
    t.key(Key::Home, Mods::NONE);
    t.key(Key::Delete, Mods::NONE);
    t.typed("r");
    t.key(Key::Enter, Mods::NONE);
    assert!(!t.dir.0.join("E/letters").exists());
    run(&mut t, "type documents\\welcome.txt");
    run(&mut t, "frobnicate");
    t.input(Input::MouseMove(200, 200));
    t.shot("35-terminal");
    t.input(Input::Wheel(-5));
    t.shot("36-terminal-scrolled");
    run(&mut t, "calc");
    assert_eq!(t.front_title(), "Calculator");
    t.key(Key::F4, ALT);
    run(&mut t, "exit");
    assert_eq!(t.d.titles(), ["Program Manager"]);
}

#[test]
fn minesweeper_plays_and_changes_level() {
    let mut t = Rig::new();
    let (_, c) = t.launch("winmine", "");
    let cell = |x: i32, y: i32| (c.x + 12 + x * 16 + 8, c.y + 55 + y * 16 + 8);
    t.click(cell(4, 4).0, cell(4, 4).1);
    // The first click opens an area: its neighbour now looks pressed too.
    let corner = |t: &Rig, x: i32, y: i32| {
        t.fb.pixels[((cell(x, y).1 - 7) * SCREEN_W + cell(x, y).0 + 5) as usize]
    };
    assert_ne!(corner(&t, 5, 5), 0xFFFFFF);
    t.now += Duration::from_secs(12);
    t.input(Input::MouseMove(cell(0, 0).0, cell(0, 0).1));
    t.input(Input::MouseDown(MouseButton::Right, Mods::NONE));
    t.input(Input::MouseUp(MouseButton::Right));
    t.shot("37-winmine");
    // Clicking everything ends the game one way or the other.
    for i in 0..81 {
        let (x, y) = cell(i % 9, i / 9);
        t.click(x, y);
    }
    t.shot("38-winmine-over");
    t.click(c.x + c.w / 2, c.y + 27);
    assert_eq!(corner(&t, 5, 5), 0xFFFFFF);
    choose(&mut t, Key::G, Key::E);
    assert_eq!(t.d.titles(), ["Program Manager", "Minesweeper"]);
    let (r, c) = t.d.front();
    assert_eq!((c.w, c.h), (504, 323));
    assert!(r.right() <= SCREEN_W && r.bottom() <= SCREEN_H);
    t.click(c.x + 250, c.y + 180);
    t.shot("39-winmine-expert");
}

#[test]
fn paintbrush_draws_saves_and_opens() {
    let mut t = Rig::new();
    let (_, c) = t.launch("paint", "");
    let at = |x: i32, y: i32| (c.x + 64 + x, c.y + y);
    let tool = |i: i32| (c.x + 3 + i % 2 * 29 + 14, c.y + 3 + i / 2 * 31 + 15);
    let color = |i: i32| (c.x + 58 + i % 8 * 22 + 10, c.bottom() - 37 + i / 8 * 16 + 8);
    let click = |t: &mut Rig, p: (i32, i32)| t.click(p.0, p.1);
    let pixel =
        |t: &Rig, x: i32, y: i32| t.fb.pixels[(at(x, y).1 * SCREEN_W + at(x, y).0) as usize];
    assert_eq!(t.front_title(), "Paintbrush - (Untitled)");
    t.drag(at(20, 20), at(120, 60)); // brush
    assert_eq!(pixel(&t, 20, 20), 0);
    assert_eq!(t.front_title(), "Paintbrush - (Untitled)*");
    click(&mut t, tool(6)); // rectangle, in red
    click(&mut t, color(10));
    t.drag(at(150, 20), at(250, 90));
    click(&mut t, tool(3)); // fill, in yellow
    click(&mut t, color(11));
    click(&mut t, at(200, 50));
    click(&mut t, tool(8)); // ellipse, in blue
    click(&mut t, color(14));
    t.drag(at(40, 90), at(140, 180));
    t.input(Input::MouseMove(at(210, 60).0, at(210, 60).1));
    t.shot("40-paint");
    assert_eq!((pixel(&t, 150, 50), pixel(&t, 170, 50)), (0xFF0000, 0xFFFF00));
    assert_eq!((pixel(&t, 40, 135), pixel(&t, 90, 135)), (0x0000FF, 0xFFFFFF));
    t.key(Key::Z, CTRL);
    assert_eq!(pixel(&t, 40, 135), 0xFFFFFF);
    t.key(Key::Z, CTRL);
    assert_eq!(pixel(&t, 40, 135), 0x0000FF);
    t.key(Key::S, CTRL);
    assert_eq!(t.dialog_title(), "Save As");
    t.typed("e:\\pictures\\art"); // the extension is added
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(t.front_title(), "Paintbrush - art.BMP");
    assert_eq!(t.d.ctx.fs.size("E:\\PICTURES\\ART.BMP").unwrap(), 54 + 320 * 200 * 3);
    // Unsaved changes are protected; a failed save keeps the window open.
    choose(&mut t, Key::E, Key::C);
    assert_eq!(pixel(&t, 170, 50), 0xFFFFFF);
    t.key(Key::F4, ALT);
    assert_eq!(t.dialog_title(), "Paintbrush");
    t.key(Key::N, Mods::NONE);
    assert_eq!(t.d.titles().len(), 1);
    t.d.ctx.open_document("E:\\PICTURES\\art.bmp");
    t.step();
    assert_eq!(t.front_title(), "Paintbrush - art.BMP");
    t.key(Key::O, CTRL);
    t.typed("e:\\pictures\\winlogo.bmp");
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(t.front_title(), "Paintbrush - WINLOGO.BMP");
    t.shot("41-paint-winlogo");
    t.key(Key::O, CTRL);
    t.typed("c:\\readme.txt");
    t.key(Key::Enter, Mods::NONE);
    assert!(t.d.dialog().unwrap().1.contains("not a valid bitmap"));
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(t.front_title(), "Paintbrush - WINLOGO.BMP");
}

#[test]
fn write_formats_and_saves() {
    let mut t = Rig::new();
    let (_, c) = t.launch("write", "");
    assert_eq!(t.front_title(), "Write - (Untitled)");
    t.key(Key::E, CTRL);
    t.key(Key::B, CTRL);
    t.typed("Dear Reader,");
    t.key(Key::Enter, Mods::NONE);
    t.key(Key::B, CTRL);
    t.click(c.x + 6 + 72 + 12 + 10, c.y + 12); // left
    t.typed("this line is long enough that word wrap has to continue it on a second line. ");
    t.key(Key::I, CTRL);
    t.typed("Italic, ");
    t.key(Key::U, CTRL);
    t.typed("underlined too.");
    t.shot("42-write");
    // Saving warns about the formatting, then goes through; so does saving on close.
    t.key(Key::F4, ALT);
    t.key(Key::Y, Mods::NONE);
    assert_eq!(t.dialog_title(), "Save As");
    t.typed("e:\\documents\\letter.wri");
    t.key(Key::Enter, Mods::NONE);
    assert!(t.d.dialog().unwrap().1.contains("plain text"));
    t.key(Key::Escape, Mods::NONE);
    assert_eq!(t.front_title(), "Write - (Untitled)*");
    t.key(Key::F4, ALT);
    t.key(Key::Y, Mods::NONE);
    t.typed("e:\\documents\\letter.wri");
    t.key(Key::Enter, Mods::NONE);
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(t.d.titles(), ["Program Manager"]);
    let saved = t.d.ctx.fs.read("E:\\DOCUMENTS\\LETTER.WRI").unwrap();
    assert!(saved.starts_with(b"Dear Reader,\r\nthis line"));
    t.d.ctx.open_document("E:\\DOCUMENTS\\LETTER.WRI");
    t.step();
    assert_eq!(t.front_title(), "Write - letter.wri");
    choose(&mut t, Key::O, Key::W);
    t.shot("43-write-no-wrap");
    t.key(Key::P, CTRL);
    assert!(t.d.dialog().unwrap().1.contains("No printer"));
}

#[test]
fn solitaire_table() {
    let mut t = Rig::new();
    let (r, c) = t.launch("solitaire", "");
    assert!(r.h <= SCREEN_H && r.w <= SCREEN_W);
    t.shot("44-solitaire");
    for _ in 0..3 {
        t.click(c.x + 40, c.y + 50);
    }
    let waste = (c.x + 12 + 83 + 30, c.y + 60);
    assert_ne!(t.fb.pixels[((c.y + 12) * SCREEN_W + waste.0) as usize], 0x008000);
    t.click(waste.0, waste.1);
    t.shot("45-solitaire-selected");
    t.key(Key::Escape, Mods::NONE);
    t.press(waste.0, waste.1);
    t.input(Input::MouseMove(waste.0 + 60, waste.1 + 150));
    t.shot("46-solitaire-drag");
    t.release();
    t.key(Key::F2, Mods::NONE);
    t.key(Key::F1, Mods::NONE);
    assert_eq!(t.dialog_title(), "Solitaire");
}

#[test]
fn real_programs_are_requested() {
    let mut t = Rig::new();
    let take = |t: &mut Rig| t.d.take_real_request().map(|p| (p.path, p.args));
    let expect = |path: &str, args: &str| Some((path.to_string(), args.to_string()));
    std::fs::write(t.dir.0.join("D/GAMES/GAME.BAT"), "@ECHO HI").unwrap();
    // No real programs are included, so without them their names mean ours.
    t.d.ctx.run_command("c:\\windows\\calc.exe");
    t.step();
    assert_eq!((take(&mut t), t.front_title().as_str()), (None, "Calculator"));
    t.key(Key::F4, ALT);
    for name in ["WINMINE", "CALC", "NOTEPAD", "MSD"] {
        std::fs::write(t.dir.0.join(format!("C/WINDOWS/{name}.EXE")), "MZ").unwrap();
    }

    // The Run dialog's command line.
    for (command, path, args) in [
        ("WINMINE.EXE", "C:\\WINDOWS\\WINMINE.EXE", ""),
        ("c:\\windows\\calc.exe", "C:\\WINDOWS\\CALC.EXE", ""),
        ("msd /b", "C:\\WINDOWS\\MSD.EXE", "/b"),
        ("D:\\GAMES\\game", "D:\\GAMES\\GAME.BAT", ""),
    ] {
        t.d.ctx.run_command(command);
        t.step();
        assert_eq!(take(&mut t), expect(path, args), "{command}");
        assert_eq!(t.d.titles(), ["Program Manager"]);
    }
    // The prompt of our DOS needs no file. Its icon is the last in the Main group.
    t.d.ctx.run_command("command.com");
    t.step();
    assert_eq!(take(&mut t), expect("C:\\COMMAND.COM", ""));
    let (_, c) = t.d.front();
    t.double_click(c.x + 12 + 4 + 2 * 75 + 37, c.y + 8 + 26 + 74 + 20);
    assert_eq!(take(&mut t), expect("C:\\COMMAND.COM", ""));
    // Plain names are our own programs, even next to a real one.
    for (command, title) in [("solitaire", "Solitaire"), ("winmine", "Minesweeper")] {
        t.d.ctx.run_command(command);
        t.step();
        assert_eq!((take(&mut t), t.front_title().as_str()), (None, title));
        t.key(Key::F4, ALT);
    }

    // File Manager: the second item of D:\GAMES is README.TXT, the first the batch file.
    t.launch("fileman", "D:\\GAMES");
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(take(&mut t), expect("D:\\GAMES\\GAME.BAT", ""));
    t.key(Key::F4, ALT);

    // MS-DOS Prompt: our Calculator, but the real CALC.EXE.
    t.launch("terminal", "");
    t.typed("calc.exe /x");
    t.key(Key::Enter, Mods::NONE);
    assert_eq!(take(&mut t), expect("C:\\WINDOWS\\CALC.EXE", "/x"));
    t.key(Key::F4, ALT);

    t.d.real_failed("No luck.");
    t.step();
    assert_eq!(t.d.dialog().unwrap().1, "No luck.");
}

/// Types over the contents of an input dialog.
fn answer(t: &mut Rig, text: &str) {
    t.key(Key::A, CTRL);
    t.typed(text);
    t.key(Key::Enter, Mods::NONE);
}

#[test]
fn cardfile_keeps_cards() {
    let mut t = Rig::new();
    let (_, c) = t.launch("cardfile", "");
    for (name, text) in [("Smith", "555-1234"), ("Allen", "in Seattle"), ("Miller", "555-9999")] {
        t.key(Key::F7, Mods::NONE);
        answer(&mut t, name);
        t.typed(text);
    }
    t.shot("50-cardfile");
    // Behind Miller comes Smith, then Allen.
    t.click(c.x + 100, c.bottom() - 6 - 196 - 10);
    t.typed("!");
    t.key(Key::S, CTRL);
    answer(&mut t, "e:\\documents\\people");
    assert_eq!(t.front_title(), "Cardfile - people.CRD");
    let data = t.d.ctx.fs.read("E:\\DOCUMENTS\\PEOPLE.CRD").unwrap();
    assert_eq!(&data[..5], b"MGC\x03\0");
    let at = |s: &[u8]| data.windows(s.len()).position(|w| w == s).unwrap();
    assert!(at(b"Allen") < at(b"Miller") && at(b"Miller") < at(b"Smith"));
    // The caret is at the start of a card that was brought to the front.
    at(b"!555-1234");

    t.key(Key::F4, Mods::NONE);
    answer(&mut t, "all");
    choose(&mut t, Key::C, Key::D);
    t.key(Key::Enter, Mods::NONE);
    choose(&mut t, Key::V, Key::L);
    t.shot("51-cardfile-list");
    assert_eq!(t.front_title(), "Cardfile - people.CRD*");
    t.key(Key::F4, ALT);
    assert_eq!(t.dialog_title(), "Cardfile");
    t.key(Key::N, Mods::NONE);
    assert_eq!(t.front_title(), "Program Manager");
    t.d.ctx.open_document("E:\\DOCUMENTS\\PEOPLE.CRD");
    t.step();
    assert_eq!(t.front_title(), "Cardfile - people.CRD");
    t.shot("52-cardfile-open");
}

#[test]
fn character_map_copies() {
    let mut t = Rig::new();
    let (_, c) = t.launch("charmap", "");
    let cell = |code: i32| {
        let i = code - 32;
        (c.x + 14 + i % 32 * 16 + 8, c.y + 42 + i / 32 * 17 + 8)
    };
    let (x, y) = cell(0xE9);
    t.double_click(x, y);
    t.press(x, y);
    t.shot("53-charmap");
    t.release();
    let (x, y) = cell(i32::from(b'A'));
    t.double_click(x, y);
    t.shot("53-charmap-field");
    t.click(c.x + 570, c.y + 8 + 56 + 10); // Copy
    assert_eq!(t.d.ctx.clipboard, "\u{e9}A");
    t.launch("clipbrd", "");
    t.shot("54-clipbrd");
    t.key(Key::Delete, Mods::NONE);
    t.key(Key::Y, Mods::NONE);
    assert_eq!(t.d.ctx.clipboard, "");
}

#[test]
fn calendar_appointments() {
    let mut t = Rig::new();
    t.launch("calendar", "");
    t.key(Key::F4, Mods::NONE);
    answer(&mut t, "4/6/1992");
    t.key(Key::Down, Mods::NONE);
    t.typed("Release Windows");
    t.key(Key::F5, Mods::NONE);
    t.key(Key::F7, Mods::NONE);
    answer(&mut t, "9:45 am");
    t.typed("Celebrate");
    t.key(Key::Tab, Mods::NONE);
    t.typed("Bring cake");
    t.shot("55-calendar");
    t.key(Key::F9, Mods::NONE);
    t.shot("56-calendar-month");
    t.key(Key::S, CTRL);
    answer(&mut t, "e:\\documents\\dates");
    let saved = t.d.ctx.fs.read("E:\\DOCUMENTS\\DATES.CAL").unwrap();
    let saved = String::from_utf8(saved).unwrap();
    let lines: Vec<&str> = saved.lines().skip(1).collect();
    assert_eq!(
        lines,
        [
            "1992-04-06 08:00 * Release Windows",
            "1992-04-06 09:45 - Celebrate",
            "1992-04-06 note - Bring cake"
        ]
    );
    t.key(Key::F4, ALT);
    assert_eq!(t.front_title(), "Program Manager");
}

#[test]
fn sound_programs() {
    let mut t = Rig::new();
    t.d.ctx.open_document("C:\\WINDOWS\\TADA.WAV");
    t.step();
    assert_eq!(t.front_title(), "Sound Recorder - TADA.WAV");
    t.shot("57-soundrec");
    t.key(Key::Space, Mods::NONE);
    choose(&mut t, Key::S, Key::R); // Effects, Reverse
    assert_eq!(t.front_title(), "Sound Recorder - TADA.WAV*");
    t.key(Key::S, CTRL);
    assert_eq!(t.front_title(), "Sound Recorder - TADA.WAV");
    let mut sound =
        crate::sound::Sound::from_wav(include_bytes!("../assets/wav/TADA.WAV")).unwrap();
    sound.reverse();
    assert_eq!(t.d.ctx.fs.read("C:\\WINDOWS\\TADA.WAV").unwrap(), sound.to_wav());

    t.launch("mplayer", "C:\\WINDOWS\\DING.WAV");
    assert_eq!(t.front_title(), "Media Player - DING.WAV (stopped)");
    t.shot("58-mplayer");
    t.key(Key::Space, Mods::NONE);
    t.launch("mplayer", "C:\\README.TXT");
    assert_eq!(t.dialog_title(), "Media Player");
}

#[test]
fn scientific_calculator() {
    let mut t = Rig::new();
    let (small, _) = t.launch("calc", "");
    choose(&mut t, Key::V, Key::S);
    let (r, _) = t.d.front();
    assert_eq!(r.w, small.w + 168);
    t.typed("2*(30s+1)=");
    t.key(Key::C, CTRL);
    assert_eq!(t.d.ctx.clipboard, "3");
    t.typed("i");
    t.shot("59-calc-scientific");
    choose(&mut t, Key::V, Key::T);
    assert_eq!(t.d.front().0.w, small.w);
}
