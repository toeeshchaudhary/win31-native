//! Minesweeper.

mod board;

use std::time::Instant;

use crate::apps::App;
use crate::apps::rng::Rng;
use crate::assets;
use crate::ctx::Ctx;
use crate::gfx::{FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::{ButtonGroup, MouseButton, UiEvent};
use board::{Board, Mark, State};

const NEW: u32 = 1;
const MARKS: u32 = 2;
const EXIT: u32 = 3;
const LEVEL: u32 = 10;
const HOW_TO: u32 = 20;
const ABOUT: u32 = 21;

/// Launch argument, menu label, width, height and mines.
const LEVELS: [(&str, &str, usize, usize, usize); 3] = [
    ("beginner", "&Beginner", 9, 9, 10),
    ("intermediate", "&Intermediate", 16, 16, 40),
    ("expert", "&Expert", 30, 16, 99),
];

const CELL: i32 = 16;
const GRID_X: i32 = 12;
const GRID_Y: i32 = 55;
const LED_W: i32 = 13;
const LED_H: i32 = 23;
const FACE_SIZE: i32 = 24;

// Pictures in `winmine_blocks`, top to bottom; number n is at 15 - n.
const COVERED: i32 = 0;
const FLAG: i32 = 1;
const QUESTION: i32 = 2;
const EXPLODED: i32 = 3;
const WRONG_FLAG: i32 = 4;
const MINE: i32 = 5;
const QUESTION_DOWN: i32 = 6;
const EMPTY: i32 = 15;

const HELP: &str = "Uncover every square that does not hide a mine. A number tells how many \
mines touch its square.\n\nLeft button: uncover. Right button: flag a mine. Both buttons, or a \
double-click, on a number with all its flags uncovers the squares around it.";

/// Left button held over the board.
#[derive(Clone, Copy)]
struct Held {
    cell: Option<usize>,
    /// Aims at the surrounding cells rather than at the cell itself.
    chord: bool,
}

struct Minesweeper {
    level: usize,
    board: Board,
    rng: Rng,
    questions: bool,
    held: Option<Held>,
    face: ButtonGroup,
    started: Option<Instant>,
    /// Seconds on the clock.
    time: i32,
}

/// `arg` is the name of a level.
pub fn launch(arg: &str, _ctx: &mut Ctx) -> Box<dyn App> {
    let level = LEVELS.iter().position(|l| l.0.eq_ignore_ascii_case(arg)).unwrap_or(0);
    Box::new(Minesweeper {
        level,
        board: new_board(level),
        rng: Rng::from_time(),
        questions: false,
        held: None,
        face: ButtonGroup::default(),
        started: None,
        time: 0,
    })
}

fn new_board(level: usize) -> Board {
    let (_, _, w, h, mines) = LEVELS[level];
    Board::new(w, h, mines)
}

fn face_rect(r: Rect) -> Rect {
    Rect::new(r.x + (r.w - FACE_SIZE) / 2, r.y + 15, FACE_SIZE, FACE_SIZE)
}

fn draw_block(fb: &mut FrameBuffer, index: i32, x: i32, y: i32) {
    if let Some(img) = assets::image("winmine_blocks") {
        fb.image_part(img, Rect::new(0, index * CELL, CELL, CELL), x, y);
    }
}

fn draw_counter(fb: &mut FrameBuffer, x: i32, y: i32, n: i32) {
    let Some(img) = assets::image("winmine_led") else {
        return;
    };
    fb.bevel(Rect::new(x - 1, y - 1, 3 * LED_W + 2, LED_H + 2), false, 1);
    let n = n.clamp(-99, 999);
    let (sign, digits) = (n < 0, n.abs());
    // The pictures run from the minus sign and a blank down through 9 to 0.
    let first = if sign { 0 } else { 11 - digits / 100 };
    for (i, index) in (0..).zip([first, 11 - digits / 10 % 10, 11 - digits % 10]) {
        fb.image_part(img, Rect::new(0, index * LED_H, LED_W, LED_H), x + i * LED_W, y);
    }
}

impl Minesweeper {
    fn reset(&mut self) {
        self.board = new_board(self.level);
        self.held = None;
        self.started = None;
        self.time = 0;
    }

    fn cell_at(&self, r: Rect, x: i32, y: i32) -> Option<usize> {
        let (w, h) = (self.board.w as i32, self.board.h as i32);
        let (gx, gy) = (x - r.x - GRID_X, y - r.y - GRID_Y);
        Rect::new(0, 0, w * CELL, h * CELL)
            .contains(gx, gy)
            .then(|| (gy / CELL * w + gx / CELL) as usize)
    }

    /// Whether a covered cell is shown pushed in by the mouse.
    fn is_pushed(&self, i: usize) -> bool {
        match self.held {
            Some(Held { cell: Some(at), chord }) => {
                at == i || chord && self.board.neighbours(at).any(|n| n == i)
            }
            _ => false,
        }
    }

    fn block(&self, i: usize) -> i32 {
        let c = self.board.cells[i];
        let lost = self.board.state == State::Lost;
        match c.mark {
            _ if self.board.exploded.contains(&i) => EXPLODED,
            _ if c.open => EMPTY - i32::from(c.around),
            Mark::Flag if lost && !c.mine => WRONG_FLAG,
            Mark::Flag => FLAG,
            _ if lost && c.mine => MINE,
            Mark::Question if self.is_pushed(i) => QUESTION_DOWN,
            Mark::Question => QUESTION,
            Mark::None if self.is_pushed(i) => EMPTY,
            Mark::None => COVERED,
        }
    }

    fn release(&mut self, ctx: &Ctx) {
        let Some(Held { cell: Some(cell), chord }) = self.held.take() else {
            return;
        };
        if chord {
            self.board.chord(cell);
        } else {
            self.board.open(cell, &mut self.rng);
        }
        if self.board.state != State::Ready && self.started.is_none() {
            // As in the original, the first second is already counted.
            self.started = Some(ctx.now);
            self.time = 1;
        }
    }

    fn command(&mut self, id: u32, ctx: &mut Ctx) {
        match id {
            NEW => self.reset(),
            MARKS => self.questions = !self.questions,
            EXIT => ctx.request_close(),
            HOW_TO => ctx.message("Minesweeper", HELP, "info"),
            ABOUT => ctx.launch("about", ""),
            _ => {
                let level = (id - LEVEL) as usize;
                if level == self.level {
                    self.reset();
                } else if let Some(l) = LEVELS.get(level) {
                    // Windows get their size when they are created.
                    ctx.launch("winmine", l.0);
                    ctx.close();
                }
            }
        }
    }
}

impl App for Minesweeper {
    fn title(&self) -> String {
        "Minesweeper".into()
    }

    fn icon(&self) -> &'static str {
        "winmine"
    }

    fn menus(&self) -> Vec<Menu> {
        let mut game = vec![MenuItem::new(NEW, "&New").key("F2"), MenuItem::separator()];
        game.extend(
            (0..)
                .zip(&LEVELS)
                .map(|(i, l)| MenuItem::new(LEVEL + i, l.1).checked(i as usize == self.level)),
        );
        game.extend([
            MenuItem::separator(),
            MenuItem::new(MARKS, "&Marks (?)").checked(self.questions),
            MenuItem::separator(),
            MenuItem::new(EXIT, "E&xit"),
        ]);
        vec![
            Menu::new("&Game", game),
            Menu::new(
                "&Help",
                vec![
                    MenuItem::new(HOW_TO, "&How to Play...").key("F1"),
                    MenuItem::new(ABOUT, "&About Minesweeper..."),
                ],
            ),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        let (w, h) = (self.board.w as i32, self.board.h as i32);
        (2 * GRID_X + w * CELL, GRID_Y + h * CELL + GRID_X)
    }

    fn resizable(&self) -> bool {
        false
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, _ctx: &mut Ctx) {
        fb.fill(r, FACE);
        fb.bevel(Rect::new(r.x, r.y, r.w + 3, r.h + 3), true, 3);
        fb.bevel(Rect::new(r.x + 9, r.y + 9, r.w - 18, 37), false, 2);
        let (w, h) = (self.board.w as i32 * CELL, self.board.h as i32 * CELL);
        fb.bevel(Rect::new(r.x + GRID_X - 3, r.y + GRID_Y - 3, w + 6, h + 6), false, 3);
        draw_counter(fb, r.x + 17, r.y + 16, self.board.remaining());
        draw_counter(fb, r.right() - 17 - 3 * LED_W, r.y + 16, self.time);

        let f = face_rect(r);
        fb.frame(f.inset(-1), SHADOW);
        let face = match self.board.state {
            _ if self.face.is_down(0) => 0,
            State::Won => 1,
            State::Lost => 2,
            _ if self.held.is_some() => 3,
            _ => 4,
        };
        if let Some(img) = assets::image("winmine_button") {
            let src = Rect::new(0, face * FACE_SIZE, FACE_SIZE, FACE_SIZE);
            fb.image_part(img, src, f.x, f.y);
        }
        for i in 0..self.board.cells.len() {
            let (cx, cy) = ((i % self.board.w) as i32, (i / self.board.w) as i32);
            let (x, y) = (r.x + GRID_X + cx * CELL, r.y + GRID_Y + cy * CELL);
            draw_block(fb, self.block(i), x, y);
        }
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        if self.face.event(ev, &[(0, face_rect(r))]).is_some() {
            self.reset();
        }
        match *ev {
            UiEvent::Menu(id) => self.command(id, ctx),
            UiEvent::Tick => {
                if let Some(at) = self.started
                    && !self.board.over()
                {
                    self.time = 1 + ctx.now.duration_since(at).as_secs().min(998) as i32;
                }
            }
            _ if self.board.over() => self.held = None,
            UiEvent::MouseDown { x, y, button: MouseButton::Left, double, mods } => {
                if let Some(i) = self.cell_at(r, x, y) {
                    let chord = mods.shift || double && self.board.cells[i].open;
                    self.held = Some(Held { cell: Some(i), chord });
                }
            }
            UiEvent::MouseDown { x, y, button: MouseButton::Right, .. } => {
                if let Some(held) = &mut self.held {
                    held.chord = true;
                } else if let Some(i) = self.cell_at(r, x, y) {
                    self.board.cycle_mark(i, self.questions);
                }
            }
            UiEvent::MouseMove { x, y, .. } if self.held.is_some() => {
                let cell = self.cell_at(r, x, y);
                self.held = self.held.map(|h| Held { cell, ..h });
            }
            UiEvent::MouseUp { x, y, button } => {
                // Letting go of either button completes a chord.
                if let Some(held) = &mut self.held
                    && (button == MouseButton::Left || held.chord)
                {
                    let chord = held.chord;
                    let cell = self.cell_at(r, x, y);
                    self.held = Some(Held { cell, chord });
                    self.release(ctx);
                }
            }
            _ => {}
        }
    }
}
