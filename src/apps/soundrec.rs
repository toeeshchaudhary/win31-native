//! Sound Recorder: plays and edits WAVE files. Recording is not implemented.

use std::sync::Arc;

use minifb::Key;

use crate::apps::App;
use crate::apps::document::{Act, Document, Next};
use crate::ctx::{Buttons, Ctx, DialogResult};
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::sound::{Player, Sound};
use crate::ui::{ButtonGroup, SCROLLBAR, ScrollBar, UiEvent, draw_button};

const NEW: u32 = 1;
const OPEN: u32 = 2;
const SAVE: u32 = 3;
const SAVE_AS: u32 = 4;
const REVERT: u32 = 5;
const EXIT: u32 = 6;
const INSERT: u32 = 10;
const MIX: u32 = 11;
const DELETE_BEFORE: u32 = 12;
const DELETE_AFTER: u32 = 13;
const LOUDER: u32 = 20;
const SOFTER: u32 = 21;
const FASTER: u32 = 22;
const SLOWER: u32 = 23;
const ECHO: u32 = 24;
const REVERSE: u32 = 25;
const ABOUT: u32 = 30;
const REWIND: u32 = 40;
const FORWARD: u32 = 41;
const PLAY: u32 = 42;
const STOP: u32 = 43;

const TAG_INSERT: u32 = 1;
const TAG_MIX: u32 = 2;
const TAG_REVERT: u32 = 3;

pub(super) const MAX_SIZE: u64 = 64 * 1024 * 1024;
const GREEN: u32 = 0x00FF00;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Symbol {
    Rewind,
    Forward,
    Play,
    Pause,
    Stop,
    Eject,
}

/// Draws the sign on a tape recorder button, centred in `r`.
pub(super) fn draw_symbol(fb: &mut FrameBuffer, r: Rect, symbol: Symbol, color: u32) {
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    // Triangles 6 wide and 11 high.
    let mut right = |x: i32| (0..6).for_each(|i| fb.vline(x + i, y - 5 + i, 11 - 2 * i, color));
    match symbol {
        Symbol::Play => right(x - 3),
        Symbol::Forward => {
            right(x - 7);
            right(x + 1);
        }
        Symbol::Rewind => {
            for x in [x - 7, x + 1] {
                (0..6).for_each(|i| fb.vline(x + i, y - i, 2 * i + 1, color));
            }
        }
        Symbol::Pause => {
            fb.fill(Rect::new(x - 5, y - 5, 4, 11), color);
            fb.fill(Rect::new(x + 2, y - 5, 4, 11), color);
        }
        Symbol::Stop => fb.fill(Rect::new(x - 5, y - 5, 11, 11), color),
        Symbol::Eject => {
            (0..6).for_each(|i| fb.hline(x - i, y - 6 + i, 2 * i + 1, color));
            fb.fill(Rect::new(x - 5, y + 2, 11, 3), color);
        }
    }
}

pub(super) fn read_file(path: &str, ctx: &Ctx) -> Result<(String, Vec<u8>), String> {
    let read = || {
        let path = ctx.fs.canonical(path)?;
        let size = ctx.fs.size(&path)?;
        Ok((if size > MAX_SIZE { None } else { Some(ctx.fs.read(&path)?) }, path))
    };
    match read().map_err(|e: crate::fs::FsError| e.to_string())? {
        (Some(data), path) => Ok((path, data)),
        (None, path) => Err(format!("{path} is too large.")),
    }
}

fn read_wav(path: &str, ctx: &Ctx) -> Result<(String, Sound), String> {
    let (path, data) = read_file(path, ctx)?;
    let sound = Sound::from_wav(&data).map_err(|e| format!("{path}\n\n{e}"))?;
    Ok((path, sound))
}

struct Recorder {
    doc: Document,
    sound: Arc<Sound>,
    modified: bool,
    /// In frames.
    position: usize,
    player: Option<Player>,
    bar: ScrollBar,
    buttons: ButtonGroup,
}

pub fn launch(arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let mut app = Recorder {
        doc: Document::new("Sound Recorder", "E:\\DOCUMENTS\\UNTITLED.WAV"),
        sound: Arc::new(Sound::empty()),
        modified: false,
        position: 0,
        player: None,
        bar: ScrollBar::horizontal(),
        buttons: ButtonGroup::default(),
    };
    if !arg.is_empty() {
        app.act(Act::Load(arg.into()), ctx);
    }
    Box::new(app)
}

fn bar_rect(r: Rect) -> Rect {
    Rect::new(r.x + 10, r.y + 80, r.w - 20, SCROLLBAR)
}

fn button_rects(r: Rect) -> [(u32, Rect); 4] {
    let at = |i| Rect::new(r.x + 10 + i * 60, r.y + 102, 56, 24);
    [(REWIND, at(0)), (FORWARD, at(1)), (PLAY, at(2)), (STOP, at(3))]
}

impl Recorder {
    fn stop(&mut self) {
        if let Some(player) = self.player.take() {
            self.position = player.frame().min(self.sound.frames());
        }
    }

    fn replace(&mut self, sound: Sound) {
        self.player = None;
        self.sound = Arc::new(sound);
        self.position = 0;
        self.modified = false;
    }

    fn edit(&mut self, change: impl FnOnce(&mut Sound, usize)) {
        self.stop();
        let old = self.sound.frames().max(1);
        change(Arc::make_mut(&mut self.sound), self.position);
        // Keep the place when the length changes, as with speed.
        let new = self.sound.frames();
        self.position = (self.position as u64 * new as u64 / old as u64) as usize;
        self.position = self.position.min(new);
        self.modified = true;
    }

    fn act(&mut self, act: Act, ctx: &mut Ctx) {
        match act {
            Act::None => {}
            Act::New => self.replace(Sound::empty()),
            Act::Load(path) => match read_wav(&path, ctx) {
                Ok((path, sound)) => {
                    self.replace(sound);
                    self.doc.path = Some(path);
                }
                Err(e) => ctx.error("Sound Recorder", e),
            },
            Act::Save(path) => match ctx.fs.write(&path, &self.sound.to_wav()) {
                Ok(()) => {
                    self.modified = false;
                    let next = self.doc.saved(path, ctx);
                    self.act(next, ctx);
                }
                Err(e) => {
                    self.doc.abandon();
                    ctx.error("Sound Recorder", e);
                }
            },
        }
    }

    fn command(&mut self, id: u32, ctx: &mut Ctx) {
        let act = match id {
            NEW => self.doc.leave(Next::New, self.modified, ctx),
            OPEN => self.doc.leave(Next::Open, self.modified, ctx),
            SAVE => self.doc.save(ctx),
            _ => Act::None,
        };
        self.act(act, ctx);
        match id {
            SAVE_AS => self.doc.save_as(ctx),
            REVERT => {
                let text = "Go back to the last saved version of the file?";
                ctx.ask(TAG_REVERT, "Sound Recorder", text, "question", Buttons::YesNo);
            }
            EXIT => ctx.request_close(),
            INSERT => ctx.prompt(TAG_INSERT, "Insert File", "File Name:", "C:\\WINDOWS\\"),
            MIX => ctx.prompt(TAG_MIX, "Mix With File", "File Name:", "C:\\WINDOWS\\"),
            DELETE_BEFORE => {
                self.edit(Sound::delete_before);
                self.position = 0;
            }
            DELETE_AFTER => {
                self.edit(Sound::delete_after);
                self.position = self.sound.frames();
            }
            LOUDER => self.edit(|s, _| s.amplify(1.25)),
            SOFTER => self.edit(|s, _| s.amplify(0.75)),
            FASTER => self.edit(|s, _| s.speed(2, 1)),
            SLOWER => self.edit(|s, _| s.speed(1, 2)),
            ECHO => self.edit(|s, _| s.echo()),
            REVERSE => self.edit(|s, _| s.reverse()),
            ABOUT => ctx.launch("about", ""),
            REWIND | FORWARD => {
                self.stop();
                self.position = if id == REWIND { 0 } else { self.sound.frames() };
            }
            PLAY if self.player.is_none() && self.sound.frames() > 0 => {
                if self.position >= self.sound.frames() {
                    self.position = 0;
                }
                self.player = Some(Player::start(self.sound.clone(), self.position));
            }
            STOP => self.stop(),
            _ => {}
        }
    }

    fn answer(&mut self, tag: u32, result: &DialogResult, ctx: &mut Ctx) {
        let act = self.doc.dialog(tag, result, ctx);
        self.act(act, ctx);
        match (tag, result) {
            (TAG_REVERT, DialogResult::Yes) => {
                if let Some(path) = self.doc.path.clone() {
                    self.act(Act::Load(path), ctx);
                }
            }
            (TAG_INSERT | TAG_MIX, DialogResult::Ok(path)) => match read_wav(path, ctx) {
                Ok((_, other)) => {
                    self.stop();
                    let at = self.position;
                    self.edit(|s, at| {
                        if tag == TAG_INSERT { s.insert(at, &other) } else { s.mix(at, &other) }
                    });
                    self.position = at;
                }
                Err(e) => ctx.error("Sound Recorder", e),
            },
            _ => {}
        }
    }

    fn sync(&mut self) {
        let frames = self.sound.frames() as i32;
        self.bar.set_range(frames, (self.sound.rate / 2) as i32);
        self.bar.line = (self.sound.rate / 10) as i32;
        self.bar.pos = self.position as i32;
    }

    fn draw_wave(&self, fb: &mut FrameBuffer, b: Rect) {
        fb.fill(b, BLACK);
        let (n, middle) = (self.sound.channels, b.y + b.h / 2);
        // About a tenth of a second, starting at the current position.
        let per_pixel = (self.sound.rate as usize / 10 / b.w as usize).max(1);
        for x in 0..b.w {
            let from = (self.position + x as usize * per_pixel) * n;
            let to = (from + per_pixel * n).min(self.sound.samples.len());
            let part = self.sound.samples.get(from..to).unwrap_or_default();
            let height =
                |v: Option<&i16>| i32::from(v.copied().unwrap_or(0)) * (b.h / 2 - 1) / 32768;
            let (low, high) = (height(part.iter().min()).min(0), height(part.iter().max()).max(0));
            fb.vline(b.x + x, middle - high, high - low + 1, GREEN);
        }
    }
}

impl App for Recorder {
    fn title(&self) -> String {
        self.doc.title(self.modified)
    }

    fn icon(&self) -> &'static str {
        "soundrec"
    }

    fn menus(&self) -> Vec<Menu> {
        let any = self.sound.frames() > 0;
        let item = |id, label| MenuItem::new(id, label).enabled(any);
        let revert = self.modified && self.doc.path.is_some();
        vec![
            Menu::new(
                "&File",
                vec![
                    MenuItem::new(NEW, "&New"),
                    MenuItem::new(OPEN, "&Open...").key("Ctrl+O"),
                    MenuItem::new(SAVE, "&Save").key("Ctrl+S"),
                    MenuItem::new(SAVE_AS, "Save &As..."),
                    MenuItem::new(REVERT, "&Revert...").enabled(revert),
                    MenuItem::separator(),
                    MenuItem::new(EXIT, "E&xit"),
                ],
            ),
            Menu::new(
                "&Edit",
                vec![
                    MenuItem::new(INSERT, "&Insert File..."),
                    MenuItem::new(MIX, "&Mix with File..."),
                    MenuItem::separator(),
                    item(DELETE_BEFORE, "Delete &Before Current Position"),
                    item(DELETE_AFTER, "Delete &After Current Position"),
                ],
            ),
            Menu::new(
                "Effect&s",
                vec![
                    item(LOUDER, "&Increase Volume (by 25%)"),
                    item(SOFTER, "&Decrease Volume"),
                    MenuItem::separator(),
                    item(FASTER, "I&ncrease Speed (by 100%)"),
                    item(SLOWER, "D&ecrease Speed"),
                    MenuItem::separator(),
                    item(ECHO, "&Add Echo"),
                    item(REVERSE, "&Reverse"),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Sound Recorder...")]),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        (312, 134)
    }

    fn resizable(&self) -> bool {
        false
    }

    fn can_close(&mut self, ctx: &mut Ctx) -> bool {
        if self.modified {
            let act = self.doc.leave(Next::Close, true, ctx);
            self.act(act, ctx);
            return false;
        }
        true
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, _ctx: &mut Ctx) {
        self.sync();
        fb.fill(r, FACE);
        let status = Rect::new(r.x + 10, r.y + 6, r.w - 20, 22);
        fb.bevel(status, false, 1);
        let playing = self.player.is_some();
        let text = if playing { "Playing" } else { "Stopped" };
        fb.text_centered(Font::System, status, text, BLACK);
        let (left, right) =
            (Rect::new(r.x + 10, r.y + 34, 70, 38), Rect::new(r.right() - 80, r.y + 34, 70, 38));
        for (b, name, frames) in
            [(left, "Position:", self.position), (right, "Length:", self.sound.frames())]
        {
            fb.bevel(b, false, 1);
            let half = Rect { h: 18, ..b };
            fb.text_centered(Font::Sans, half.offset(0, 1), name, BLACK);
            let time = format!("{:.2} sec.", self.sound.seconds(frames));
            fb.text_centered(Font::Sans, half.offset(0, 18), &time, BLACK);
        }
        self.draw_wave(
            fb,
            Rect::new(left.right() + 10, left.y, right.x - left.right() - 20, left.h),
        );
        self.bar.draw(fb, bar_rect(r));
        for (id, b) in button_rects(r) {
            let (symbol, enabled) = match id {
                REWIND => (Symbol::Rewind, self.position > 0),
                FORWARD => (Symbol::Forward, self.position < self.sound.frames()),
                PLAY => (Symbol::Play, !playing && self.sound.frames() > 0),
                _ => (Symbol::Stop, playing),
            };
            let down = i32::from(self.buttons.is_down(id));
            draw_button(fb, b, "", down == 1, false, enabled);
            let color = if enabled { BLACK } else { SHADOW };
            draw_symbol(fb, b.offset(down, down), symbol, color);
        }
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        if let Some(id) = self.buttons.event(ev, &button_rects(r)) {
            return self.command(id, ctx);
        }
        match ev {
            UiEvent::Menu(id) => return self.command(*id, ctx),
            UiEvent::Dialog { tag, result } => return self.answer(*tag, result, ctx),
            UiEvent::Key { key: Key::Space, .. } => {
                let id = if self.player.is_some() { STOP } else { PLAY };
                return self.command(id, ctx);
            }
            UiEvent::Key { key: Key::Home, .. } => return self.command(REWIND, ctx),
            UiEvent::Key { key: Key::End, .. } => return self.command(FORWARD, ctx),
            UiEvent::Tick => {
                if let Some(player) = &self.player {
                    self.position = player.frame().min(self.sound.frames());
                    if player.finished() {
                        if let Some(e) = player.error() {
                            ctx.error("Sound Recorder", e);
                        }
                        self.player = None;
                    }
                }
            }
            _ => {}
        }
        self.sync();
        let before = self.bar.pos;
        if self.bar.event(ev, bar_rect(r)) && self.bar.pos != before {
            self.player = None;
            self.position = self.bar.pos as usize;
        }
    }
}
