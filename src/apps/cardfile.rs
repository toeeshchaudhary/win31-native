//! Cardfile: a stack of index cards, kept in alphabetical order.

mod crd;

use minifb::Key;

use crate::apps::App;
use crate::apps::document::{Act, Document, Next};
use crate::ctx::{Buttons, Ctx, DialogResult};
use crate::editor::Editor;
use crate::gfx::{CursorShape, Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::{ButtonGroup, ListAction, ListView, MouseButton, UiEvent, draw_button};
use crd::{Card, MAX_INDEX};

const NEW: u32 = 1;
const OPEN: u32 = 2;
const SAVE: u32 = 3;
const SAVE_AS: u32 = 4;
const EXIT: u32 = 5;
const UNDO: u32 = 10;
const CUT: u32 = 11;
const COPY: u32 = 12;
const PASTE: u32 = 13;
const INDEX: u32 = 14;
const RESTORE: u32 = 15;
const CARDS: u32 = 20;
const LIST: u32 = 21;
const ADD: u32 = 30;
const DELETE: u32 = 31;
const DUPLICATE: u32 = 32;
const GO_TO: u32 = 40;
const FIND: u32 = 41;
const FIND_NEXT: u32 = 42;
const ABOUT: u32 = 50;
const PREVIOUS_CARD: u32 = 60;
const NEXT_CARD: u32 = 61;

const TAG_INDEX: u32 = 1;
const TAG_ADD: u32 = 2;
const TAG_DELETE: u32 = 3;
const TAG_GO_TO: u32 = 4;
const TAG_FIND: u32 = 5;

const BAR_H: i32 = 19;
const CARD_W: i32 = 362;
const CARD_H: i32 = 196;
const HEAD_H: i32 = 20;
const STEP_X: i32 = 12;

struct Cardfile {
    doc: Document,
    /// Never empty, sorted by index line.
    cards: Vec<Card>,
    front: usize,
    /// Text of the front card; `cards` is brought up to date by `store`.
    editor: Editor,
    /// Changes other than those in `editor`.
    changed: bool,
    list: Option<ListView>,
    buttons: ButtonGroup,
    search: String,
}

pub fn launch(arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let mut app = Cardfile {
        doc: Document::new("Cardfile", "E:\\DOCUMENTS\\UNTITLED.CRD"),
        cards: vec![Card::default()],
        front: 0,
        editor: Editor::new(""),
        changed: false,
        list: None,
        buttons: ButtonGroup::default(),
        search: String::new(),
    };
    if !arg.is_empty() {
        app.act(Act::Load(arg.into()), ctx);
    }
    Box::new(app)
}

fn bar_buttons(r: Rect) -> [(u32, Rect); 2] {
    let x = r.x + r.w / 2 - 17;
    let at = |i| Rect::new(x + i * 17, r.y, 18, BAR_H);
    [(PREVIOUS_CARD, at(0)), (NEXT_CARD, at(1))]
}

fn body(r: Rect) -> Rect {
    Rect::new(r.x, r.y + BAR_H, r.w, r.h - BAR_H)
}

/// Where the card `depth` places behind the front one is, if it is in view.
fn card_rect(r: Rect, depth: usize) -> Option<Rect> {
    let r = body(r);
    let (w, h) = (CARD_W.min(r.w - 16), CARD_H.min(r.h - 12));
    let depth = i32::try_from(depth).ok()?;
    let y = r.bottom() - 6 - h - depth.checked_mul(HEAD_H)?;
    let card = Rect::new(r.x + 8 + depth * STEP_X, y, w, h);
    (depth == 0 || y >= r.y + 4).then_some(card)
}

fn text_rect(card: Rect) -> Rect {
    Rect::new(card.x + 1, card.y + HEAD_H + 3, card.w - 2, card.h - HEAD_H - 4)
}

impl Cardfile {
    fn modified(&self) -> bool {
        self.changed || self.editor.modified
    }

    fn store(&mut self) {
        if self.editor.modified {
            self.cards[self.front].text = self.editor.text();
            self.changed = true;
            self.editor.modified = false;
        }
    }

    /// Brings a card to the front.
    fn show(&mut self, index: usize) {
        self.store();
        self.front = index.min(self.cards.len() - 1);
        self.editor = Editor::new(&self.cards[self.front].text);
        if let Some(list) = &mut self.list {
            list.selected = Some(self.front);
        }
    }

    /// Puts a card in its place in the alphabet, and in front.
    fn insert(&mut self, card: Card) {
        self.store();
        let key = card.index.to_lowercase();
        let at = self.cards.partition_point(|c| c.index.to_lowercase() <= key);
        self.cards.insert(at, card);
        self.changed = true;
        self.front = at;
        self.show(at);
    }

    fn remove(&mut self) -> Card {
        self.store();
        let card = self.cards.remove(self.front);
        if self.cards.is_empty() {
            self.cards.push(Card::default());
        }
        self.changed = true;
        self.front = self.front.min(self.cards.len() - 1);
        self.show(self.front);
        card
    }

    fn turn(&mut self, by: isize) {
        let n = self.cards.len() as isize;
        self.show((self.front as isize + by).rem_euclid(n) as usize);
    }

    fn act(&mut self, act: Act, ctx: &mut Ctx) {
        match act {
            Act::None => {}
            Act::New => self.replace(vec![Card::default()]),
            Act::Load(path) => {
                let data = ctx.fs.canonical(&path).and_then(|p| Ok((ctx.fs.read(&p)?, p)));
                match data {
                    Err(e) => ctx.error("Cardfile", e),
                    Ok((data, path)) => match crd::parse(&data) {
                        Ok(mut cards) => {
                            cards.sort_by_key(|c| c.index.to_lowercase());
                            self.replace(cards);
                            self.doc.path = Some(path);
                        }
                        Err(e) => ctx.error("Cardfile", format!("{path}\n\n{e}")),
                    },
                }
            }
            Act::Save(path) => {
                self.store();
                let data = crd::build(&self.cards);
                match data.and_then(|d| ctx.fs.write(&path, &d).map_err(|e| e.to_string())) {
                    Ok(()) => {
                        self.changed = false;
                        let next = self.doc.saved(path, ctx);
                        self.act(next, ctx);
                    }
                    Err(e) => {
                        self.doc.abandon();
                        ctx.error("Cardfile", e);
                    }
                }
            }
        }
    }

    fn replace(&mut self, cards: Vec<Card>) {
        self.cards = cards;
        self.changed = false;
        self.front = 0;
        self.editor = Editor::new("");
        self.show(0);
    }

    /// Looks through the other cards first, ending with the one in front.
    fn following(&self, found: impl Fn(&Card) -> bool) -> Option<usize> {
        let n = self.cards.len();
        (1..=n).map(|i| (self.front + i) % n).find(|i| found(&self.cards[*i]))
    }

    fn find_next(&mut self, ctx: &mut Ctx) {
        if self.search.is_empty() {
            return ctx.prompt(TAG_FIND, "Find", "Find What:", "");
        }
        self.store();
        let what = self.search.to_lowercase();
        match self.following(|c| c.text.to_lowercase().contains(&what)) {
            Some(i) => {
                self.show(i);
                self.editor.find(&self.search);
            }
            None => {
                let text = format!("Cannot find \"{}\"", self.search);
                ctx.message("Cardfile", &text, "info");
            }
        }
    }

    fn command(&mut self, id: u32, ctx: &mut Ctx) {
        let act = match id {
            NEW => self.doc.leave(Next::New, self.modified(), ctx),
            OPEN => self.doc.leave(Next::Open, self.modified(), ctx),
            SAVE => self.doc.save(ctx),
            _ => Act::None,
        };
        self.act(act, ctx);
        match id {
            SAVE_AS => self.doc.save_as(ctx),
            EXIT => ctx.request_close(),
            UNDO => self.editor.undo(),
            CUT => self.editor.cut(&mut ctx.clipboard),
            COPY => self.editor.copy(&mut ctx.clipboard),
            PASTE => self.editor.insert(&ctx.clipboard),
            INDEX => {
                let index = &self.cards[self.front].index;
                ctx.prompt(TAG_INDEX, "Index", "Index Line:", index);
            }
            RESTORE => self.editor = Editor::new(&self.cards[self.front].text),
            CARDS => self.list = None,
            LIST => {
                self.store();
                let mut list = ListView::new(Font::System.height() + 1);
                list.selected = Some(self.front);
                self.list = Some(list);
            }
            ADD => ctx.prompt(TAG_ADD, "Add", "Add:", ""),
            DELETE => {
                let text = format!("Delete \"{}\"?", self.cards[self.front].index);
                ctx.ask(TAG_DELETE, "Cardfile", &text, "question", Buttons::OkCancel);
            }
            DUPLICATE => {
                self.store();
                self.insert(self.cards[self.front].clone());
            }
            GO_TO => ctx.prompt(TAG_GO_TO, "Go To", "Go To:", ""),
            FIND => ctx.prompt(TAG_FIND, "Find", "Find What:", &self.search),
            FIND_NEXT => self.find_next(ctx),
            ABOUT => ctx.launch("about", ""),
            PREVIOUS_CARD => self.turn(-1),
            NEXT_CARD => self.turn(1),
            _ => {}
        }
    }

    fn answer(&mut self, tag: u32, result: &DialogResult, ctx: &mut Ctx) {
        let act = self.doc.dialog(tag, result, ctx);
        self.act(act, ctx);
        let DialogResult::Ok(text) = result else { return };
        let index = || text.trim().chars().take(MAX_INDEX).collect::<String>();
        match tag {
            TAG_INDEX => {
                self.store();
                let card = Card { index: index(), ..self.cards[self.front].clone() };
                self.cards.remove(self.front);
                self.front = 0;
                if self.cards.is_empty() {
                    self.cards.push(card);
                    self.changed = true;
                    self.show(0);
                } else {
                    self.insert(card);
                }
            }
            TAG_ADD => {
                self.store();
                // The blank card of a new file is only a stand-in.
                let blank = self.cards == [Card::default()];
                self.insert(Card { index: index(), text: String::new() });
                if blank {
                    self.cards.retain(|c| *c != Card::default());
                    if self.cards.is_empty() {
                        self.cards.push(Card::default());
                    }
                    self.front = 0;
                    self.show(0);
                }
            }
            TAG_DELETE => {
                self.remove();
            }
            TAG_GO_TO if !text.is_empty() => {
                let what = text.to_lowercase();
                match self.following(|c| c.index.to_lowercase().contains(&what)) {
                    Some(i) => self.show(i),
                    None => ctx.message("Cardfile", &format!("Cannot find \"{text}\""), "info"),
                }
            }
            TAG_FIND => {
                self.search = text.clone();
                if !text.is_empty() {
                    self.find_next(ctx);
                }
            }
            _ => {}
        }
    }
}

impl App for Cardfile {
    fn title(&self) -> String {
        self.doc.title(self.modified())
    }

    fn icon(&self) -> &'static str {
        "cardfile"
    }

    fn menus(&self) -> Vec<Menu> {
        let (cards, selected) = (self.list.is_none(), self.editor.has_selection());
        vec![
            Menu::new(
                "&File",
                vec![
                    MenuItem::new(NEW, "&New"),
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
                    MenuItem::new(UNDO, "&Undo")
                        .key("Ctrl+Z")
                        .enabled(cards && self.editor.can_undo()),
                    MenuItem::separator(),
                    MenuItem::new(CUT, "Cu&t").key("Ctrl+X").enabled(cards && selected),
                    MenuItem::new(COPY, "&Copy").key("Ctrl+C").enabled(cards && selected),
                    MenuItem::new(PASTE, "&Paste").key("Ctrl+V").enabled(cards),
                    MenuItem::separator(),
                    MenuItem::new(INDEX, "&Index...").key("F6"),
                    MenuItem::new(RESTORE, "&Restore").enabled(self.editor.modified),
                ],
            ),
            Menu::new(
                "&View",
                vec![
                    MenuItem::new(CARDS, "&Card").checked(cards),
                    MenuItem::new(LIST, "&List").checked(!cards),
                ],
            ),
            Menu::new(
                "&Card",
                vec![
                    MenuItem::new(ADD, "&Add...").key("F7"),
                    MenuItem::new(DELETE, "&Delete"),
                    MenuItem::new(DUPLICATE, "D&uplicate"),
                ],
            ),
            Menu::new(
                "&Search",
                vec![
                    MenuItem::new(GO_TO, "&Go To...").key("F4"),
                    MenuItem::new(FIND, "&Find..."),
                    MenuItem::new(FIND_NEXT, "Find &Next").key("F3"),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Cardfile...")]),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        (480, 300)
    }

    fn min_size(&self) -> (i32, i32) {
        (240, 160)
    }

    fn cursor(&self, x: i32, y: i32, r: Rect) -> CursorShape {
        let text = card_rect(r, 0).map(|c| Editor::text_area(text_rect(c)));
        match text {
            Some(t) if self.list.is_none() && t.contains(x, y) => CursorShape::IBeam,
            _ => CursorShape::Arrow,
        }
    }

    fn can_close(&mut self, ctx: &mut Ctx) -> bool {
        if self.modified() {
            let act = self.doc.leave(Next::Close, true, ctx);
            self.act(act, ctx);
            return false;
        }
        true
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        let font = Font::System;
        let n = self.cards.len();
        let half = r.w / 2 - 18;
        let bar = Rect::new(r.x, r.y, half, BAR_H - 1);
        fb.fill(Rect { w: r.w, h: BAR_H, ..bar }, WHITE);
        let view = if self.list.is_some() { "List View" } else { "Card View" };
        fb.text_centered(font, bar, view, BLACK);
        let count = if n == 1 { "1 Card".into() } else { format!("{n} Cards") };
        fb.text_centered(font, bar.offset(r.w - half, 0), &count, BLACK);
        fb.hline(r.x, r.y + BAR_H - 1, r.w, BLACK);
        for (id, b) in bar_buttons(r) {
            let down = self.buttons.is_down(id);
            draw_button(fb, b, "", down, false, true);
            let (cx, cy) = (b.x + b.w / 2 + i32::from(down), b.y + b.h / 2 + i32::from(down));
            for i in 0..4 {
                let x = if id == PREVIOUS_CARD { cx - 2 + i } else { cx + 1 - i };
                fb.vline(x, cy - i, 2 * i + 1, BLACK);
            }
        }

        if let Some(list) = &mut self.list {
            list.set_count(n);
            let cards = &self.cards;
            list.draw(fb, body(r), |fb, i, row, selected| {
                let color = if selected { WHITE } else { BLACK };
                fb.text(font, row.x + 6, row.y, &font.fit(&cards[i].index, row.w - 12), color);
            });
            return;
        }
        fb.fill(body(r), SHADOW);
        let visible = (0..n).take_while(|d| card_rect(r, *d).is_some()).count();
        fb.clipped(body(r), |fb| {
            for depth in (0..visible).rev() {
                let Some(c) = card_rect(r, depth) else { continue };
                fb.fill(c, WHITE);
                fb.frame(c, BLACK);
                let index = &self.cards[(self.front + depth) % n].index;
                fb.text(font, c.x + 6, c.y + 2, &font.fit(index, c.w - 12), BLACK);
                fb.hline(c.x, c.y + HEAD_H - 1, c.w, BLACK);
                fb.hline(c.x, c.y + HEAD_H + 1, c.w, BLACK);
                if depth == 0 {
                    self.editor.draw(fb, text_rect(c), ctx.caret_visible());
                }
            }
        });
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        if let Some(id) = self.buttons.event(ev, &bar_buttons(r)) {
            return self.command(id, ctx);
        }
        match ev {
            UiEvent::Menu(id) => return self.command(*id, ctx),
            UiEvent::Dialog { tag, result } => return self.answer(*tag, result, ctx),
            UiEvent::Key { key: Key::PageUp, mods } if !mods.alt => return self.turn(-1),
            UiEvent::Key { key: Key::PageDown, mods } if !mods.alt => return self.turn(1),
            UiEvent::Key { key: Key::Home, mods } if mods.ctrl => return self.show(0),
            UiEvent::Key { key: Key::End, mods } if mods.ctrl => {
                return self.show(self.cards.len() - 1);
            }
            _ => {}
        }
        if let Some(list) = &mut self.list {
            list.set_count(self.cards.len());
            match list.event(ev, body(r)) {
                ListAction::Selected => {
                    if let Some(i) = list.selected {
                        self.show(i);
                    }
                }
                ListAction::Activated(_) => self.command(INDEX, ctx),
                ListAction::None => {}
            }
            return;
        }
        let Some(front) = card_rect(r, 0) else { return };
        if let UiEvent::MouseDown { x, y, button: MouseButton::Left, double, .. } = *ev {
            let hit = (0..self.cards.len())
                .map_while(|d| card_rect(r, d).map(|c| (d, c)))
                .find(|(_, c)| c.contains(x, y));
            match hit {
                Some((0, c)) if y >= c.y + HEAD_H + 3 => {}
                Some((0, _)) => {
                    if double {
                        self.command(INDEX, ctx);
                    }
                    return;
                }
                Some((depth, _)) => return self.turn(depth as isize),
                None => return,
            }
        }
        self.editor.event(ev, text_rect(front), &mut ctx.clipboard);
    }
}
