//! Program Manager: the shell, with program groups as windows inside its own.

use minifb::Key;

use crate::apps::{self, App};
use crate::ctx::{Buttons, Ctx, DialogResult};
use crate::frame::{FrameDrag, FrameHit, FrameStyle, edge_cursor};
use crate::gfx::{
    CursorShape, FrameBuffer, ICON_CELL_H, ICON_CELL_W, Rect, color::*, draw_captioned_icon,
};
use crate::icon_grid::IconGrid;
use crate::menu::{Menu, MenuItem};
use crate::ui::{MouseButton, UiEvent};

const OPEN: u32 = 1;
const RUN: u32 = 2;
const EXIT: u32 = 3;
const MINIMIZE_ON_USE: u32 = 10;
const CASCADE: u32 = 20;
const TILE: u32 = 21;
const NEXT: u32 = 22;
const CLOSE_GROUP: u32 = 23;
const ABOUT: u32 = 30;
/// Plus the index of the group.
const GROUP: u32 = 100;

const TAG_EXIT: u32 = 1;
const MIN_GROUP: (i32, i32) = (120, 70);

struct Item {
    caption: &'static str,
    icon: &'static str,
    app: &'static str,
}

struct Group {
    name: &'static str,
    icon: &'static str,
    items: Vec<Item>,
    grid: IconGrid,
    /// Relative to the client area; kept while maximized or minimized.
    rect: Rect,
    maximized: bool,
    minimized: bool,
}

/// `items` are registry ids, except "run" for the Run dialog and `apps::DOS`.
fn group(name: &'static str, icon: &'static str, rect: Rect, items: &[&'static str]) -> Group {
    let items = items
        .iter()
        .map(|id| match apps::find(id) {
            Some(app) => Item { caption: app.name, icon: app.icon, app: app.id },
            None if *id == apps::DOS => Item { caption: "DOS (Full Screen)", icon: "dos", app: id },
            None => Item { caption: "Run", icon: "file", app: id },
        })
        .collect();
    let grid = IconGrid::new();
    Group { name, icon, items, grid, rect, maximized: false, minimized: true }
}

enum Capture {
    None,
    Client(usize),
    Frame(usize, FrameDrag),
    Button(usize, FrameHit, bool),
}

struct ProgramManager {
    groups: Vec<Group>,
    /// Group indices from back to front; minimized groups come first.
    order: Vec<usize>,
    /// Group whose icon is highlighted instead of a window.
    icon: Option<usize>,
    capture: Capture,
    minimize_on_use: bool,
}

pub fn launch(_arg: &str, _ctx: &mut Ctx) -> Box<dyn App> {
    let mut groups = vec![
        group(
            "Main",
            "group_main",
            Rect::new(12, 8, 320, 164),
            &["fileman", "partmgr", "terminal", "control", "setup", "notepad", "dos"],
        ),
        group(
            "Accessories",
            "group_accessories",
            Rect::new(60, 34, 392, 228),
            &[
                "notepad", "write", "paint", "calc", "clock", "cardfile", "calendar", "charmap",
                "clipbrd", "soundrec", "mplayer",
            ],
        ),
        group("Games", "group_games", Rect::new(150, 90, 240, 110), &["winmine", "solitaire"]),
        group("System", "group_system", Rect::new(200, 60, 320, 110), &["about", "partmgr", "run"]),
    ];
    groups[0].minimized = false;
    Box::new(ProgramManager {
        groups,
        order: vec![3, 2, 1, 0],
        icon: None,
        capture: Capture::None,
        minimize_on_use: false,
    })
}

impl Group {
    fn screen_rect(&self, client: Rect) -> Rect {
        if self.maximized { client } else { self.rect.offset(client.x, client.y) }
    }

    fn style(&self, active: bool) -> FrameStyle {
        FrameStyle { active, sizable: true, maximized: self.maximized, icon: self.icon }
    }
}

/// Where the icon of minimized group `i` goes, along the bottom.
fn icon_cell(client: Rect, i: usize) -> Rect {
    let y = client.bottom() - ICON_CELL_H;
    Rect::new(client.x + 4 + i as i32 * ICON_CELL_W, y, ICON_CELL_W, ICON_CELL_H)
}

impl ProgramManager {
    /// Frontmost open group.
    fn top(&self) -> Option<usize> {
        self.order.last().copied().filter(|g| !self.groups[*g].minimized)
    }

    fn raise(&mut self, g: usize) {
        self.icon = None;
        self.groups[g].minimized = false;
        self.order.retain(|o| *o != g);
        self.order.push(g);
    }

    fn minimize(&mut self, g: usize) {
        self.groups[g].minimized = true;
        self.order.retain(|o| *o != g);
        self.order.insert(0, g);
        self.icon = if self.top().is_none() { Some(g) } else { None };
    }

    fn group_at(&self, client: Rect, x: i32, y: i32) -> Option<(usize, FrameHit)> {
        self.order.iter().rev().filter(|g| !self.groups[**g].minimized).find_map(|g| {
            let group = &self.groups[*g];
            group.style(true).hit(group.screen_rect(client), x, y).map(|hit| (*g, hit))
        })
    }

    fn launch_item(&mut self, g: usize, i: usize, ctx: &mut Ctx) {
        let Some(item) = self.groups[g].items.get(i) else {
            return;
        };
        ctx.launch(item.app, "");
        if self.minimize_on_use {
            ctx.minimize();
        }
    }

    fn send_to_grid(&mut self, g: usize, ev: &UiEvent, client: Rect, ctx: &mut Ctx) {
        let group = &mut self.groups[g];
        let inside = group.style(true).inside(group.screen_rect(client));
        if let Some(i) = group.grid.event(ev, inside, group.items.len()) {
            self.launch_item(g, i, ctx);
        }
    }

    fn mouse_down(&mut self, ev: &UiEvent, x: i32, y: i32, double: bool, r: Rect, ctx: &mut Ctx) {
        let Some((g, hit)) = self.group_at(r, x, y) else {
            let n = self.groups.len();
            let on = |g: &usize| self.groups[*g].minimized && icon_cell(r, *g).contains(x, y);
            if let Some(g) = (0..n).find(on) {
                if double { self.raise(g) } else { self.icon = Some(g) }
            }
            return;
        };
        self.raise(g);
        let rect = self.groups[g].screen_rect(r);
        self.capture = match hit {
            FrameHit::ControlBox if double => return self.minimize(g),
            FrameHit::Title if double => {
                self.groups[g].maximized ^= true;
                return;
            }
            FrameHit::ControlBox => return,
            FrameHit::Minimize | FrameHit::Maximize => Capture::Button(g, hit, true),
            FrameHit::Title if self.groups[g].maximized => return,
            FrameHit::Title => Capture::Frame(g, FrameDrag::new(None, x, y, rect)),
            FrameHit::Border(e) => Capture::Frame(g, FrameDrag::new(Some(e), x, y, rect)),
            FrameHit::Inside => {
                self.send_to_grid(g, ev, r, ctx);
                Capture::Client(g)
            }
        };
    }

    fn mouse_move(&mut self, ev: &UiEvent, x: i32, y: i32, r: Rect, ctx: &mut Ctx) {
        match &mut self.capture {
            Capture::None => {}
            Capture::Client(g) => {
                let g = *g;
                self.send_to_grid(g, ev, r, ctx);
            }
            Capture::Frame(_, drag) => drag.update(x, y, MIN_GROUP, r),
            Capture::Button(g, hit, over) => {
                let group = &self.groups[*g];
                *over = group.style(true).hit(group.screen_rect(r), x, y) == Some(*hit);
            }
        }
    }

    fn mouse_up(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        match std::mem::replace(&mut self.capture, Capture::None) {
            Capture::Client(g) => self.send_to_grid(g, ev, r, ctx),
            Capture::Frame(g, drag) if drag.moved() => {
                self.groups[g].rect = drag.current.offset(-r.x, -r.y);
            }
            Capture::Button(g, FrameHit::Minimize, true) => self.minimize(g),
            Capture::Button(g, FrameHit::Maximize, true) => self.groups[g].maximized ^= true,
            _ => {}
        }
    }

    fn arrange(&mut self, tile: bool, r: Rect) {
        let open: Vec<usize> =
            self.order.iter().copied().filter(|g| !self.groups[*g].minimized).collect();
        let n = open.len() as i32;
        if n == 0 {
            return;
        }
        // Leave the row of group icons visible.
        let area = (r.w, (r.h - ICON_CELL_H).max(MIN_GROUP.1));
        let cols = if n > 3 { 2 } else { 1 };
        let rows = (n + cols - 1) / cols;
        for (i, g) in (0..).zip(open) {
            let group = &mut self.groups[g];
            group.maximized = false;
            group.rect = if tile {
                let (w, h) = (area.0 / cols, area.1 / rows);
                Rect::new(i % cols * w, i / cols * h, w, h.max(MIN_GROUP.1))
            } else {
                let (w, h) = (area.0 * 2 / 3, area.1 * 2 / 3);
                Rect::new(i * 22, i * 22, w.max(MIN_GROUP.0), h.max(MIN_GROUP.1))
            };
        }
    }

    /// Moves on to the next group, whether open or an icon.
    fn next_group(&mut self) {
        let n = self.groups.len();
        let next = self.icon.or(self.top()).map_or(0, |g| (g + 1) % n);
        if self.groups[next].minimized { self.icon = Some(next) } else { self.raise(next) }
    }

    fn command(&mut self, id: u32, r: Rect, ctx: &mut Ctx) {
        match id {
            OPEN => {
                if let Some(g) = self.icon {
                    self.raise(g);
                } else if let Some(g) = self.top() {
                    self.launch_item(g, self.groups[g].grid.selected, ctx);
                }
            }
            RUN => ctx.run_dialog(),
            EXIT => ctx.request_close(),
            MINIMIZE_ON_USE => self.minimize_on_use ^= true,
            CASCADE => self.arrange(false, r),
            TILE => self.arrange(true, r),
            NEXT => self.next_group(),
            CLOSE_GROUP => {
                if let Some(g) = self.top() {
                    self.minimize(g);
                }
            }
            ABOUT => ctx.launch("about", ""),
            id => {
                let g = id.wrapping_sub(GROUP) as usize;
                if g < self.groups.len() {
                    self.raise(g);
                }
            }
        }
    }
}

impl App for ProgramManager {
    fn title(&self) -> String {
        "Program Manager".into()
    }

    fn icon(&self) -> &'static str {
        "progman"
    }

    fn preferred_size(&self) -> (i32, i32) {
        (568, 340)
    }

    fn min_size(&self) -> (i32, i32) {
        (200, 100)
    }

    fn menus(&self) -> Vec<Menu> {
        let mut window = vec![
            MenuItem::new(CASCADE, "&Cascade").key("Shift+F5"),
            MenuItem::new(TILE, "&Tile").key("Shift+F4"),
            MenuItem::new(NEXT, "&Next Group").key("Ctrl+Tab"),
            MenuItem::new(CLOSE_GROUP, "C&lose Group").key("Ctrl+F4").enabled(self.top().is_some()),
            MenuItem::separator(),
        ];
        window.extend((0..).zip(&self.groups).map(|(i, g)| {
            let current = self.icon.is_none() && self.top() == Some(i as usize);
            MenuItem::new(GROUP + i, format!("&{} {}", i + 1, g.name)).checked(current)
        }));
        vec![
            Menu::new(
                "&File",
                vec![
                    MenuItem::new(OPEN, "&Open").key("Enter"),
                    MenuItem::separator(),
                    MenuItem::new(RUN, "&Run..."),
                    MenuItem::separator(),
                    MenuItem::new(EXIT, "E&xit Windows..."),
                ],
            ),
            Menu::new(
                "&Options",
                vec![
                    MenuItem::new(MINIMIZE_ON_USE, "&Minimize on Use")
                        .checked(self.minimize_on_use),
                ],
            ),
            Menu::new("&Window", window),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Program Manager...")]),
        ]
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        for (i, g) in self.groups.iter().enumerate().filter(|(_, g)| g.minimized) {
            let c = icon_cell(r, i);
            let selected = self.icon == Some(i);
            draw_captioned_icon(fb, c.x, c.y, g.icon, g.name, selected, None);
        }
        let top = self.top();
        for g in self.order.clone() {
            let group = &mut self.groups[g];
            if group.minimized {
                continue;
            }
            let pressed = match self.capture {
                Capture::Button(p, hit, true) if p == g => Some(hit),
                _ => None,
            };
            let front = top == Some(g) && self.icon.is_none();
            let (style, rect) = (group.style(front && ctx.active), group.screen_rect(r));
            style.draw(fb, rect, group.name, pressed);
            let inside = style.inside(rect);
            fb.fill(inside, WHITE);
            let items: Vec<(&str, &str)> =
                group.items.iter().map(|i| (i.caption, i.icon)).collect();
            group.grid.draw(fb, inside, &items, front);
        }
        if let Capture::Frame(_, drag) = &self.capture
            && drag.moved()
        {
            fb.invert_frame(drag.current);
        }
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        match *ev {
            UiEvent::MouseDown { x, y, button: MouseButton::Left, double, .. } => {
                self.mouse_down(ev, x, y, double, r, ctx);
            }
            UiEvent::MouseMove { x, y, .. } => self.mouse_move(ev, x, y, r, ctx),
            UiEvent::MouseUp { button: MouseButton::Left, .. } => self.mouse_up(ev, r, ctx),
            UiEvent::Menu(id) => self.command(id, r, ctx),
            UiEvent::Dialog { tag: TAG_EXIT, result: DialogResult::Ok(_) } => ctx.exit_windows(),
            UiEvent::Key { key: Key::Left | Key::Right, .. } if self.icon.is_some() => {
                self.next_group();
            }
            UiEvent::Wheel { x, y, .. } => {
                if let Some((g, FrameHit::Inside)) = self.group_at(r, x, y) {
                    self.send_to_grid(g, ev, r, ctx);
                }
            }
            UiEvent::Key { .. } | UiEvent::Tick => {
                if let Some(g) = self.top().filter(|_| self.icon.is_none()) {
                    self.send_to_grid(g, ev, r, ctx);
                }
            }
            _ => {}
        }
    }

    fn can_close(&mut self, ctx: &mut Ctx) -> bool {
        let text = "This will end your Windows session.";
        ctx.ask(TAG_EXIT, "Exit Windows", text, "info", Buttons::OkCancel);
        false
    }

    fn cursor(&self, x: i32, y: i32, rect: Rect) -> CursorShape {
        match self.group_at(rect, x, y) {
            Some((_, FrameHit::Border(edges))) => edge_cursor(edges),
            _ => CursorShape::Arrow,
        }
    }
}
