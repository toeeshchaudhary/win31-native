//! Media Player: plays WAVE and MIDI files.

use std::sync::Arc;

use minifb::Key;

use crate::apps::App;
use crate::apps::soundrec::{Symbol, draw_symbol, read_file};
use crate::ctx::{Ctx, DialogResult};
use crate::fs;
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::sound::{Player, Sound, midi};
use crate::ui::{ButtonGroup, MouseButton, UiEvent, draw_button};

const OPEN: u32 = 1;
const EXIT: u32 = 2;
const ABOUT: u32 = 3;
const PLAY: u32 = 10;
const PAUSE: u32 = 11;
const STOP: u32 = 12;
const REPEAT: u32 = 13;

const TAG_OPEN: u32 = 1;

struct MediaPlayer {
    media: Option<(String, Arc<Sound>)>,
    /// In frames.
    position: usize,
    player: Option<Player>,
    paused: bool,
    repeat: bool,
    dragging: bool,
    buttons: ButtonGroup,
}

pub fn launch(arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let mut app = MediaPlayer {
        media: None,
        position: 0,
        player: None,
        paused: false,
        repeat: false,
        dragging: false,
        buttons: ButtonGroup::default(),
    };
    if !arg.is_empty() {
        app.open(arg, ctx);
    }
    Box::new(app)
}

fn track(r: Rect) -> Rect {
    Rect::new(r.x + 12, r.y + 26, r.w - 24, 14)
}

fn button_rects(r: Rect) -> [(u32, Rect); 4] {
    let at = |i| Rect::new(r.x + 12 + i * 60, r.y + 50, 50, 28);
    [(PLAY, at(0)), (PAUSE, at(1)), (STOP, at(2)), (OPEN, at(3))]
}

fn minutes(seconds: f64) -> String {
    format!("{}:{:02}", seconds as u64 / 60, seconds as u64 % 60)
}

impl MediaPlayer {
    fn open(&mut self, path: &str, ctx: &mut Ctx) {
        let media = read_file(path, ctx).and_then(|(path, data)| {
            let sound = if data.starts_with(b"MThd") {
                midi::render(&data)
            } else {
                Sound::from_wav(&data)
            };
            match sound {
                Ok(sound) => Ok((path, Arc::new(sound))),
                Err(e) => Err(format!("{path}\n\n{e}")),
            }
        });
        match media {
            Ok(media) => {
                self.player = None;
                (self.position, self.paused) = (0, false);
                self.media = Some(media);
            }
            Err(e) => ctx.error("Media Player", e),
        }
    }

    fn frames(&self) -> usize {
        self.media.as_ref().map_or(0, |m| m.1.frames())
    }

    fn play(&mut self) {
        let Some((_, sound)) = &self.media else { return };
        if self.position >= sound.frames() {
            self.position = 0;
        }
        self.player = Some(Player::start(sound.clone(), self.position));
        self.paused = false;
    }

    fn command(&mut self, id: u32, ctx: &mut Ctx) {
        match id {
            OPEN => ctx.prompt(TAG_OPEN, "Open", "File Name:", "C:\\WINDOWS\\"),
            EXIT => ctx.request_close(),
            ABOUT => ctx.launch("about", ""),
            REPEAT => self.repeat = !self.repeat,
            PLAY if self.player.is_none() => self.play(),
            PAUSE if self.player.is_some() => (self.player, self.paused) = (None, true),
            PAUSE if self.paused => self.play(),
            STOP => (self.player, self.paused, self.position) = (None, false, 0),
            _ => {}
        }
    }

    fn seek(&mut self, x: i32, r: Rect) {
        let t = track(r);
        let at = i64::from((x - t.x).clamp(0, t.w));
        self.position = (self.frames() as i64 * at / i64::from(t.w)) as usize;
    }
}

impl App for MediaPlayer {
    fn title(&self) -> String {
        match &self.media {
            Some((path, _)) => {
                let state = match (self.player.is_some(), self.paused) {
                    (true, _) => "playing",
                    (_, true) => "paused",
                    _ => "stopped",
                };
                format!("Media Player - {} ({state})", fs::file_name(path))
            }
            None => "Media Player".into(),
        }
    }

    fn icon(&self) -> &'static str {
        "mplayer"
    }

    fn menus(&self) -> Vec<Menu> {
        vec![
            Menu::new(
                "&File",
                vec![
                    MenuItem::new(OPEN, "&Open...").key("Ctrl+O"),
                    MenuItem::separator(),
                    MenuItem::new(EXIT, "E&xit"),
                ],
            ),
            Menu::new("&Device", vec![MenuItem::new(REPEAT, "Auto &Repeat").checked(self.repeat)]),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Media Player...")]),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        (392, 88)
    }

    fn resizable(&self) -> bool {
        false
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, _ctx: &mut Ctx) {
        fb.fill(r, FACE);
        let t = track(r);
        fb.fill(t, WHITE);
        fb.bevel(t, false, 1);
        if let Some((_, sound)) = &self.media {
            let y = r.y + 7;
            fb.text(Font::Sans, t.x, y, &minutes(sound.seconds(self.position)), BLACK);
            let end = minutes(sound.seconds(sound.frames()));
            fb.text(Font::Sans, t.right() - Font::Sans.width(&end), y, &end, BLACK);
            let travel = (t.w - 12) as i64;
            let at = self.position as i64 * travel / self.frames().max(1) as i64;
            let thumb = Rect::new(t.x + at as i32, t.y - 2, 12, t.h + 4);
            fb.panel(thumb, true);
            fb.frame(thumb, BLACK);
        }
        let playing = self.player.is_some();
        for (id, b) in button_rects(r) {
            let (symbol, enabled) = match id {
                PLAY => (Symbol::Play, self.media.is_some() && !playing),
                PAUSE => (Symbol::Pause, playing || self.paused),
                STOP => (Symbol::Stop, playing || self.position > 0),
                _ => (Symbol::Eject, true),
            };
            let down = i32::from(self.buttons.is_down(id));
            draw_button(fb, b, "", down == 1, false, enabled);
            draw_symbol(fb, b.offset(down, down), symbol, if enabled { BLACK } else { SHADOW });
        }
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        if let Some(id) = self.buttons.event(ev, &button_rects(r)) {
            return self.command(id, ctx);
        }
        match *ev {
            UiEvent::Menu(id) => self.command(id, ctx),
            UiEvent::Dialog { tag: TAG_OPEN, result: DialogResult::Ok(ref path) } => {
                self.open(path, ctx);
            }
            UiEvent::Key { key: Key::Space, .. } => {
                self.command(if self.player.is_some() { PAUSE } else { PLAY }, ctx);
            }
            UiEvent::MouseDown { x, y, button: MouseButton::Left, .. }
                if self.media.is_some() && track(r).contains(x, y) =>
            {
                self.dragging = true;
                self.paused |= self.player.take().is_some();
                self.seek(x, r);
            }
            UiEvent::MouseMove { x, .. } if self.dragging => self.seek(x, r),
            UiEvent::MouseUp { .. } if self.dragging => {
                self.dragging = false;
                if self.paused {
                    self.play();
                }
            }
            UiEvent::Tick => {
                let Some(player) = &self.player else { return };
                self.position = player.frame().min(self.frames());
                if player.finished() {
                    let error = player.error();
                    let again = self.repeat && error.is_none();
                    self.player = None;
                    if let Some(e) = error {
                        ctx.error("Media Player", e);
                    } else if again {
                        self.play();
                    }
                }
            }
            _ => {}
        }
    }
}
