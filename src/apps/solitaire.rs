//! Solitaire (Klondike).

mod cards;
mod game;

use std::time::Instant;

use minifb::Key;

use crate::apps::App;
use crate::apps::rng::Rng;
use crate::ctx::{Buttons, Ctx, DialogResult};
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::{MouseButton, UiEvent};
use cards::{CARD_H, CARD_W, draw_card, draw_empty};
use game::{Game, Pile};

const DEAL: u32 = 1;
const UNDO: u32 = 2;
const EXIT: u32 = 3;
const HOW_TO: u32 = 10;
const ABOUT: u32 = 11;

const TAG_WON: u32 = 1;

const GREEN: u32 = 0x008000;
const GAP: i32 = 12;
const PITCH: i32 = CARD_W + GAP;
const TOP: i32 = 10;
const TABLEAU: i32 = TOP + CARD_H + 12;
const STATUS_H: i32 = 18;
/// How far cards in a column are apart, face down and (at most) face up.
const STEP_DOWN: i32 = 5;
const STEP_UP: i32 = 17;
/// The mouse has to move this far to drag a card instead of selecting it.
const DRAG_SLOP: i32 = 4;

const HELP: &str = "Build each suit from ace to king on the four piles at the top right.\n\n\
In the columns, place cards in descending order and alternating colors. Only a king may go to \
an empty column.\n\nClick the deck to turn over a card. Drag cards, or click a card and then \
its destination. Double-click a card to send it to the top.";

/// Cards picked up: everything from `index` to the top of the pile.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Selection {
    pile: Pile,
    index: usize,
}

struct Drag {
    start: (i32, i32),
    mouse: (i32, i32),
    /// Mouse position within the lowest dragged card.
    grab: (i32, i32),
    /// Whether the mouse has moved far enough.
    moving: bool,
}

struct Solitaire {
    game: Game,
    rng: Rng,
    /// The game before the last move.
    undo: Option<Game>,
    selected: Option<Selection>,
    drag: Option<Drag>,
    started: Option<Instant>,
    seconds: u64,
}

pub fn launch(_arg: &str, _ctx: &mut Ctx) -> Box<dyn App> {
    let mut rng = Rng::from_time();
    Box::new(Solitaire {
        game: Game::deal(&mut rng),
        rng,
        undo: None,
        selected: None,
        drag: None,
        started: None,
        seconds: 0,
    })
}

const PILES: [Pile; 13] = [
    Pile::Stock,
    Pile::Waste,
    Pile::Foundation(0),
    Pile::Foundation(1),
    Pile::Foundation(2),
    Pile::Foundation(3),
    Pile::Tableau(0),
    Pile::Tableau(1),
    Pile::Tableau(2),
    Pile::Tableau(3),
    Pile::Tableau(4),
    Pile::Tableau(5),
    Pile::Tableau(6),
];

/// Position of the first card of a pile.
fn pile_origin(r: Rect, pile: Pile) -> (i32, i32) {
    let (col, y) = match pile {
        Pile::Stock => (0, TOP),
        Pile::Waste => (1, TOP),
        Pile::Foundation(i) => (3 + i as i32, TOP),
        Pile::Tableau(i) => (i as i32, TABLEAU),
    };
    (r.x + GAP + col * PITCH, r.y + y)
}

impl Solitaire {
    fn reset(&mut self) {
        self.game = Game::deal(&mut self.rng);
        self.undo = None;
        self.selected = None;
        self.drag = None;
        self.started = None;
        self.seconds = 0;
    }

    /// Position of each card of a pile. Long columns are squeezed to fit the window.
    fn card_positions(&self, r: Rect, pile: Pile) -> Vec<(i32, i32)> {
        let (x, mut y) = pile_origin(r, pile);
        let cards = self.game.pile(pile);
        let Pile::Tableau(_) = pile else {
            return vec![(x, y); cards.len()];
        };
        let down = cards.iter().filter(|c| !c.up).count() as i32;
        let up = (cards.len() as i32 - down - 1).max(1);
        let room = r.bottom() - STATUS_H - 4 - CARD_H - y - down * STEP_DOWN;
        let step_up = (room / up).clamp(8, STEP_UP);
        let mut place = |up: bool| {
            let at = (x, y);
            y += if up { step_up } else { STEP_DOWN };
            at
        };
        cards.iter().map(|c| place(c.up)).collect()
    }

    /// The pile under a point and the card in it, if the pile has any.
    fn hit(&self, r: Rect, x: i32, y: i32) -> Option<(Pile, Option<usize>)> {
        PILES.iter().find_map(|pile| {
            let over = |at: (i32, i32)| Rect::new(at.0, at.1, CARD_W, CARD_H).contains(x, y);
            let card = self.card_positions(r, *pile).iter().rposition(|at| over(*at));
            let empty = self.game.pile(*pile).is_empty() && over(pile_origin(r, *pile));
            (card.is_some() || empty).then_some((*pile, card))
        })
    }

    /// The pile that dragged cards are dropped on: the legal one they cover most.
    fn drop_target(&self, r: Rect, card: (i32, i32), from: Selection) -> Option<Pile> {
        let card = Rect::new(card.0, card.1, CARD_W, CARD_H);
        let overlap = |pile: Pile| {
            let positions = self.card_positions(r, pile);
            let (x, y) = positions.last().copied().unwrap_or(pile_origin(r, pile));
            let o = card.intersect(Rect::new(x, y, CARD_W, CARD_H));
            o.w * o.h
        };
        PILES
            .into_iter()
            .filter(|to| overlap(*to) > 0 && self.game.can_move(from.pile, from.index, *to))
            .max_by_key(|to| overlap(*to))
    }

    fn change(&mut self, ctx: &mut Ctx, change: impl FnOnce(&mut Game) -> bool) -> bool {
        let before = self.game.clone();
        let changed = change(&mut self.game);
        if changed {
            self.undo = Some(before);
            self.selected = None;
            self.started.get_or_insert(ctx.now);
            if self.game.won() {
                self.undo = None;
                let text = format!(
                    "Congratulations, you won!\n\nScore: {}   Time: {} seconds\n\nDeal again?",
                    self.game.score, self.seconds
                );
                ctx.ask(TAG_WON, "Solitaire", &text, "info", Buttons::YesNo);
            }
        }
        changed
    }

    fn move_selection(&mut self, from: Selection, to: Pile, ctx: &mut Ctx) -> bool {
        self.change(ctx, |game| game.try_move(from.pile, from.index, to))
    }

    fn mouse_down(&mut self, x: i32, y: i32, double: bool, r: Rect, ctx: &mut Ctx) {
        let selected = self.selected.take();
        let Some((pile, card)) = self.hit(r, x, y) else {
            return;
        };
        if pile == Pile::Stock {
            self.change(ctx, Game::draw);
            return;
        }
        let top = card.is_some_and(|i| i + 1 == self.game.pile(pile).len());
        if double
            && top
            && !matches!(pile, Pile::Foundation(_))
            && let Some(home) = self.game.foundation_for(pile)
        {
            let index = card.unwrap_or(0);
            self.move_selection(Selection { pile, index }, home, ctx);
            return;
        }
        if let Some(from) = selected
            && self.move_selection(from, pile, ctx)
        {
            return;
        }
        let Some(index) = card.filter(|i| self.game.can_take(pile, *i)) else {
            return;
        };
        let this = Selection { pile, index };
        // Clicking the selected card again deselects it, unless that click starts a drag.
        let at = self.card_positions(r, pile)[index];
        let grab = (x - at.0, y - at.1);
        self.drag = Some(Drag { start: (x, y), mouse: (x, y), grab, moving: false });
        self.selected = (selected != Some(this) || double).then_some(this);
        if self.selected.is_none() {
            self.drag = None;
        }
    }

    fn mouse_up(&mut self, r: Rect, ctx: &mut Ctx) {
        let Some(drag) = self.drag.take().filter(|d| d.moving) else {
            return;
        };
        if let Some(from) = self.selected.take() {
            let at = (drag.mouse.0 - drag.grab.0, drag.mouse.1 - drag.grab.1);
            if let Some(to) = self.drop_target(r, at, from) {
                self.move_selection(from, to, ctx);
            }
        }
    }

    fn draw_status(&self, fb: &mut FrameBuffer, r: Rect) {
        let bar = Rect::new(r.x, r.bottom() - STATUS_H, r.w, STATUS_H);
        fb.fill(bar, WHITE);
        fb.hline(bar.x, bar.y, bar.w, BLACK);
        let text = format!("Score: {}   Time: {}", self.game.score, self.seconds);
        let x = bar.right() - 8 - Font::System.width(&text);
        fb.text(Font::System, x, bar.y + 2, &text, BLACK);
        let left = format!("Deck: {}", self.game.pile(Pile::Stock).len());
        fb.text(Font::System, bar.x + 8, bar.y + 2, &left, BLACK);
    }
}

impl App for Solitaire {
    fn title(&self) -> String {
        "Solitaire".into()
    }

    fn icon(&self) -> &'static str {
        "sol"
    }

    fn menus(&self) -> Vec<Menu> {
        vec![
            Menu::new(
                "&Game",
                vec![
                    MenuItem::new(DEAL, "&Deal").key("F2"),
                    MenuItem::separator(),
                    MenuItem::new(UNDO, "&Undo").key("Ctrl+Z").enabled(self.undo.is_some()),
                    MenuItem::separator(),
                    MenuItem::new(EXIT, "E&xit"),
                ],
            ),
            Menu::new(
                "&Help",
                vec![
                    MenuItem::new(HOW_TO, "&How to Play...").key("F1"),
                    MenuItem::new(ABOUT, "&About Solitaire..."),
                ],
            ),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        (GAP + 7 * PITCH, 420)
    }

    fn resizable(&self) -> bool {
        false
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, _ctx: &mut Ctx) {
        fb.fill(r, GREEN);
        let moving = self.drag.as_ref().filter(|d| d.moving);
        for pile in PILES {
            let cards = self.game.pile(pile);
            let positions = self.card_positions(r, pile);
            let taken = self.selected.filter(|s| s.pile == pile).map(|s| s.index);
            let shown = if moving.is_some() { taken } else { None }.unwrap_or(cards.len());
            if shown == 0 {
                let (x, y) = pile_origin(r, pile);
                draw_empty(fb, x, y, pile == Pile::Stock);
            }
            // Only the top card of a stacked pile can be seen.
            let first = if matches!(pile, Pile::Tableau(_)) { 0 } else { shown.saturating_sub(1) };
            for i in first..shown {
                let (x, y) = positions[i];
                draw_card(fb, cards[i], x, y, taken.is_some_and(|t| i >= t));
            }
        }
        if let (Some(drag), Some(from)) = (moving, self.selected) {
            let (x, y) = (drag.mouse.0 - drag.grab.0, drag.mouse.1 - drag.grab.1);
            for (i, card) in (0..).zip(&self.game.pile(from.pile)[from.index..]) {
                draw_card(fb, *card, x, y + i * STEP_UP, false);
            }
        }
        self.draw_status(fb, r);
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        match *ev {
            UiEvent::Menu(DEAL) => self.reset(),
            UiEvent::Menu(UNDO) => {
                if let Some(game) = self.undo.take() {
                    self.game = game;
                    self.selected = None;
                    self.drag = None;
                }
            }
            UiEvent::Menu(EXIT) => ctx.request_close(),
            UiEvent::Menu(HOW_TO) => ctx.message("Solitaire", HELP, "info"),
            UiEvent::Menu(ABOUT) => ctx.launch("about", ""),
            UiEvent::Dialog { tag: TAG_WON, result: DialogResult::Yes } => self.reset(),
            UiEvent::Tick => {
                if let Some(at) = self.started
                    && !self.game.won()
                {
                    self.seconds = ctx.now.duration_since(at).as_secs();
                }
            }
            UiEvent::MouseDown { x, y, button: MouseButton::Left, double, .. } => {
                self.mouse_down(x, y, double, r, ctx);
            }
            UiEvent::MouseMove { x, y, .. } => {
                if let Some(drag) = &mut self.drag {
                    let (dx, dy) = (x - drag.start.0, y - drag.start.1);
                    drag.mouse = (x, y);
                    drag.moving |= dx.abs().max(dy.abs()) >= DRAG_SLOP;
                }
            }
            UiEvent::MouseUp { button: MouseButton::Left, .. } => self.mouse_up(r, ctx),
            UiEvent::Key { key: Key::Space, .. } => {
                self.drag = None;
                self.change(ctx, Game::draw);
            }
            UiEvent::Key { key: Key::Escape, .. } => {
                self.selected = None;
                self.drag = None;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::FileSystem;
    use crate::tests::TempDir;
    use crate::ui::Mods;

    #[test]
    fn double_click_wins_the_last_trick() {
        let dir = TempDir::new();
        let mut ctx = Ctx::new(FileSystem::open(&dir.0).unwrap());
        let r = Rect::new(10, 10, 593, 420);
        let mut app = Solitaire {
            game: Game::nearly_won(),
            rng: Rng::new(1),
            undo: None,
            selected: None,
            drag: None,
            started: None,
            seconds: 0,
        };
        let (x, y) = pile_origin(r, Pile::Tableau(0));
        let button = MouseButton::Left;
        let down =
            |double| UiEvent::MouseDown { x: x + 5, y: y + 5, button, double, mods: Mods::NONE };
        app.event(&down(false), r, &mut ctx);
        assert!(app.selected.is_some() && !app.game.won());
        app.event(&down(true), r, &mut ctx);
        assert!(app.game.won());
        assert_eq!(ctx.requests.len(), 1);
        // The same by dragging, to a foundation that is only touched.
        app.game = Game::nearly_won();
        app.event(&down(false), r, &mut ctx);
        let (fx, fy) = pile_origin(r, Pile::Foundation(3));
        app.event(&UiEvent::MouseMove { x: fx - 20, y: fy + 40, left: true }, r, &mut ctx);
        app.event(&UiEvent::MouseUp { x: 0, y: 0, button }, r, &mut ctx);
        assert!(app.game.won());
        // The longest possible column still fits above the status bar.
        app.game = Game::deal(&mut Rng::new(1));
        assert!(TABLEAU + 6 * STEP_DOWN + 12 * 8 + CARD_H < r.h - STATUS_H);
    }
}
