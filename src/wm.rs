//! The desktop: windows, focus, menus, modal dialogs, minimized icons and wallpaper.

use std::time::{Duration, Instant};

use minifb::Key;

use crate::apps::{self, App};
use crate::assets;
use crate::ctx::{Buttons, Ctx, DialogResult, DialogSpec, RealProgram, Request};
use crate::dialog::Dialog;
use crate::frame::{self, FrameDrag, FrameHit, FrameStyle};
use crate::gfx::{
    CursorShape, FrameBuffer, ICON_CELL_H, ICON_CELL_W, Rect, SCREEN, color::*, draw_captioned_icon,
};
use crate::machine::PROMPT;
use crate::menu::{self, MENU_BAR_H, MenuItem, Popup};
use crate::ui::{Mods, MouseButton, UiEvent, key_char};

const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const DOUBLE_CLICK_SLOP: i32 = 4;
/// Dialog owner id for dialogs that belong to the desktop itself.
const DESKTOP: u32 = 0;
const TAG_RUN: u32 = 1;

/// Raw input in logical screen coordinates.
#[derive(Clone, Copy, Debug)]
pub enum Input {
    MouseMove(i32, i32),
    MouseDown(MouseButton, Mods),
    MouseUp(MouseButton),
    Wheel(i32),
    Key(Key, Mods),
    Char(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Normal,
    Maximized,
    Minimized,
}

struct Window {
    id: u32,
    app_id: String,
    app: Box<dyn App>,
    /// Position while in the normal state; kept while maximized or minimized.
    normal: Rect,
    state: State,
    /// State to return to from minimized.
    before: State,
    /// Slot along the bottom of the desktop while minimized.
    slot: usize,
}

impl Window {
    fn rect(&self) -> Rect {
        if self.state == State::Maximized { SCREEN } else { self.normal }
    }

    fn style(&self, active: bool) -> FrameStyle {
        FrameStyle {
            active,
            sizable: self.app.resizable(),
            maximized: self.state == State::Maximized,
            icon: self.app.icon(),
        }
    }

    /// Menu bar (empty if there is none) and client area.
    fn layout(&self) -> (Rect, Rect) {
        let inside = self.style(false).inside(self.rect());
        let bar_h = if self.app.menus().is_empty() { 0 } else { MENU_BAR_H };
        let bar = Rect::new(inside.x, inside.y, inside.w, bar_h);
        (bar, Rect::new(inside.x, inside.y + bar_h, inside.w, (inside.h - bar_h).max(0)))
    }

    /// Outer size for the given client size.
    fn outer_size(&self, client: (i32, i32)) -> (i32, i32) {
        let bar_h = if self.app.menus().is_empty() { 0 } else { MENU_BAR_H };
        self.style(false).outer_size(client.0, client.1 + bar_h)
    }

    fn min_outer(&self) -> (i32, i32) {
        self.outer_size(self.app.min_size())
    }

    fn icon_cell(&self) -> Rect {
        let per_row = (SCREEN.w / ICON_CELL_W) as usize;
        let (col, row) = ((self.slot % per_row) as i32, (self.slot / per_row) as i32);
        let y = SCREEN.h - (row + 1) * ICON_CELL_H;
        Rect::new(col * ICON_CELL_W, y, ICON_CELL_W, ICON_CELL_H)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuOwner {
    /// Drop-down `index` of a window's menu bar.
    Bar { window: u32, index: usize },
    /// Control menu of a window.
    System(u32),
    /// Right-click menu of the desktop.
    Desktop,
    /// Task list; item ids are window ids.
    Tasks,
}

struct OpenMenu {
    owner: MenuOwner,
    popup: Popup,
    /// Set once the mouse has been used on the menu. Until then a button release belongs to the
    /// click that opened it, which may have ended up on top of an item.
    armed: bool,
}

const SYS_RESTORE: u32 = 1;
const SYS_MINIMIZE: u32 = 2;
const SYS_MAXIMIZE: u32 = 3;
const SYS_CLOSE: u32 = 4;
const SYS_TASKS: u32 = 5;

const DESK_RUN: u32 = 1;
const DESK_TASKS: u32 = 2;
const DESK_ARRANGE: u32 = 3;
const DESK_WALLPAPER: u32 = 4;
const DESK_COLOR: u32 = 5;
const DESK_ABOUT: u32 = 6;

/// What the held left mouse button is doing.
enum Capture {
    None,
    /// The window's client area gets all mouse events until release.
    Client(u32),
    Frame {
        window: u32,
        drag: FrameDrag,
    },
    /// Title bar button, and whether the mouse is still over it.
    Button {
        window: u32,
        hit: FrameHit,
        over: bool,
    },
    /// Minimized icon, restored on release.
    Icon(u32),
}

pub struct Desktop {
    pub ctx: Ctx,
    /// Set when Windows has been exited.
    pub exited: bool,
    /// Back to front; minimized windows are always behind all others.
    windows: Vec<Window>,
    dialogs: Vec<Dialog>,
    menu: Option<OpenMenu>,
    capture: Capture,
    mouse: (i32, i32),
    last_click: Option<(Instant, i32, i32)>,
    next_id: u32,
    cascade: i32,
    /// Window last told that it has the focus.
    focused: Option<u32>,
    /// Real program that the main loop should start.
    real: Option<RealProgram>,
}

impl Desktop {
    /// Boots into Program Manager.
    pub fn new(ctx: Ctx) -> Self {
        let mut this = Self {
            ctx,
            exited: false,
            windows: Vec::new(),
            dialogs: Vec::new(),
            menu: None,
            capture: Capture::None,
            mouse: (SCREEN.w / 2, SCREEN.h / 2),
            last_click: None,
            next_id: 1,
            cascade: 0,
            focused: None,
            real: None,
        };
        this.ctx.launch("progman", "");
        this.settle();
        this
    }

    /// Call once per frame, after updating `ctx.now`.
    pub fn tick(&mut self) {
        let ids: Vec<u32> = self.windows.iter().map(|w| w.id).collect();
        for id in ids {
            self.send(id, &UiEvent::Tick);
        }
        self.settle();
    }

    pub fn input(&mut self, input: Input) {
        match input {
            Input::MouseMove(x, y) => {
                self.mouse = (x, y);
                self.mouse_move(x, y);
            }
            Input::MouseDown(button, mods) => {
                let (x, y) = self.mouse;
                let double = self.is_double_click(button, x, y);
                self.mouse_down(x, y, button, double, mods);
            }
            Input::MouseUp(button) => self.mouse_up(self.mouse.0, self.mouse.1, button),
            Input::Wheel(notches) => {
                let (x, y) = self.mouse;
                let ev = UiEvent::Wheel { x, y, notches };
                if self.dialogs.is_empty()
                    && self.menu.is_none()
                    && let Some(i) = self.window_at(x, y)
                {
                    self.send(self.windows[i].id, &ev);
                }
            }
            Input::Key(key, mods) => self.key(key, mods),
            Input::Char(c) => self.char(c),
        }
        self.settle();
    }

    /// The real program an app asked for since the last call, if any.
    pub fn take_real_request(&mut self) -> Option<RealProgram> {
        self.real.take()
    }

    /// Tells the user why a real program did not start.
    pub fn real_failed(&mut self, error: &str) {
        self.ctx.window = DESKTOP;
        self.ctx.error("Cannot Run Program", error);
        self.settle();
    }

    // --- Mouse --------------------------------------------------------------------------

    fn is_double_click(&mut self, button: MouseButton, x: i32, y: i32) -> bool {
        if button != MouseButton::Left {
            self.last_click = None;
            return false;
        }
        let double = self.last_click.is_some_and(|(at, lx, ly)| {
            self.ctx.now.duration_since(at) <= DOUBLE_CLICK
                && (x - lx).abs() <= DOUBLE_CLICK_SLOP
                && (y - ly).abs() <= DOUBLE_CLICK_SLOP
        });
        // A third click starts over rather than counting as another double click.
        self.last_click = (!double).then_some((self.ctx.now, x, y));
        double
    }

    fn mouse_down(&mut self, x: i32, y: i32, button: MouseButton, double: bool, mods: Mods) {
        let ev = UiEvent::MouseDown { x, y, button, double, mods };
        if !self.dialogs.is_empty() {
            self.dialog_event(&ev);
            return;
        }
        if let Some(open) = &mut self.menu {
            if open.popup.rect.contains(x, y) {
                open.popup.hover = open.popup.item_at(x, y);
                open.armed = true;
                return;
            }
            let owner = open.owner;
            self.menu = None;
            match owner {
                // The second click of a double click on the control box closes the window.
                MenuOwner::System(id) => {
                    if let Some(w) = self.window(id)
                        && w.state != State::Minimized
                        && w.style(true).control_box(w.rect()).contains(x, y)
                    {
                        if double {
                            self.request_close(id);
                        }
                        return;
                    }
                }
                MenuOwner::Bar { window, index } => match self.bar_title_at(window, x, y) {
                    Some(i) if i == index => return,
                    Some(i) => return self.open_bar_menu(window, i),
                    None => {}
                },
                _ => {}
            }
            // Any other click only dismisses the menu.
            return;
        }

        let Some(i) = self.window_at(x, y) else {
            self.desktop_mouse_down(x, y, button, double);
            return;
        };
        let id = self.windows[i].id;
        self.activate(id);
        self.sync_focus();
        let Some(w) = self.window(id) else { return };
        let rect = w.rect();
        let sizable = w.app.resizable();
        let (bar, client) = w.layout();
        let hit = w.style(true).hit(rect, x, y).unwrap_or(FrameHit::Inside);
        if button == MouseButton::Right {
            if hit == FrameHit::Inside && client.contains(x, y) {
                self.send(id, &ev);
            }
            return;
        }
        match hit {
            FrameHit::ControlBox => self.open_system_menu(id),
            FrameHit::Minimize | FrameHit::Maximize => {
                self.capture = Capture::Button { window: id, hit, over: true };
            }
            FrameHit::Title if double && sizable => self.toggle_maximize(id),
            FrameHit::Title if w.state == State::Normal => {
                let drag = FrameDrag::new(None, x, y, rect);
                self.capture = Capture::Frame { window: id, drag };
            }
            FrameHit::Title => {}
            FrameHit::Border(edges) => {
                let drag = FrameDrag::new(Some(edges), x, y, rect);
                self.capture = Capture::Frame { window: id, drag };
            }
            FrameHit::Inside if bar.contains(x, y) => {
                if let Some(index) = self.bar_title_at(id, x, y) {
                    self.open_bar_menu(id, index);
                }
            }
            FrameHit::Inside => {
                self.capture = Capture::Client(id);
                self.send(id, &ev);
            }
        }
    }

    fn desktop_mouse_down(&mut self, x: i32, y: i32, button: MouseButton, double: bool) {
        let icon = self
            .windows
            .iter()
            .find(|w| w.state == State::Minimized && w.icon_cell().contains(x, y))
            .map(|w| w.id);
        match (icon, button) {
            (Some(id), MouseButton::Left) => self.capture = Capture::Icon(id),
            (Some(id), MouseButton::Right) => self.open_system_menu(id),
            (None, MouseButton::Right) => {
                let items = vec![
                    MenuItem::new(DESK_RUN, "&Run..."),
                    MenuItem::new(DESK_TASKS, "&Task List").key("Ctrl+Esc"),
                    MenuItem::new(DESK_ARRANGE, "Arrange &Icons"),
                    MenuItem::separator(),
                    MenuItem::new(DESK_WALLPAPER, "&Wallpaper..."),
                    MenuItem::new(DESK_COLOR, "&Color..."),
                    MenuItem::separator(),
                    MenuItem::new(DESK_ABOUT, "&About Windows..."),
                ];
                self.menu = Some(OpenMenu {
                    owner: MenuOwner::Desktop,
                    popup: Popup::new(items, x, y),
                    armed: false,
                });
            }
            (None, MouseButton::Left) if double => self.open_task_list(),
            (None, MouseButton::Left) => {}
        }
    }

    fn mouse_move(&mut self, x: i32, y: i32) {
        let ev = UiEvent::MouseMove { x, y, left: !matches!(self.capture, Capture::None) };
        if !self.dialogs.is_empty() {
            self.dialog_event(&ev);
            return;
        }
        if let Some(open) = &mut self.menu {
            if open.popup.rect.contains(x, y) {
                open.popup.hover = open.popup.item_at(x, y);
                open.armed = true;
            } else if let MenuOwner::Bar { window, index } = open.owner
                && let Some(i) = self.bar_title_at(window, x, y)
                && i != index
            {
                self.open_bar_menu(window, i);
            }
            return;
        }
        match &mut self.capture {
            Capture::None => {
                if let Some(i) = self.window_at(x, y)
                    && self.windows[i].layout().1.contains(x, y)
                {
                    self.send(self.windows[i].id, &ev);
                }
            }
            Capture::Client(id) => {
                let id = *id;
                self.send(id, &ev);
            }
            Capture::Frame { window, drag } => {
                if let Some(w) = self.windows.iter().find(|w| w.id == *window) {
                    drag.update(x, y, w.min_outer(), SCREEN);
                }
            }
            Capture::Button { window, hit, over } => {
                if let Some(w) = self.windows.iter().find(|w| w.id == *window) {
                    *over = w.style(true).hit(w.rect(), x, y) == Some(*hit);
                }
            }
            Capture::Icon(_) => {}
        }
    }

    fn mouse_up(&mut self, x: i32, y: i32, button: MouseButton) {
        let ev = UiEvent::MouseUp { x, y, button };
        if !self.dialogs.is_empty() {
            self.dialog_event(&ev);
            return;
        }
        if let Some(open) = &self.menu {
            if open.armed
                && let Some(item) = open.popup.item_at(x, y)
            {
                self.choose(item);
            }
            return;
        }
        if button == MouseButton::Right {
            if let Some(i) = self.window_at(x, y)
                && self.windows[i].layout().1.contains(x, y)
            {
                self.send(self.windows[i].id, &ev);
            }
            return;
        }
        match std::mem::replace(&mut self.capture, Capture::None) {
            Capture::Client(id) => self.send(id, &ev),
            Capture::Frame { window, drag } if drag.moved() => {
                if let Some(w) = self.window_mut(window) {
                    w.normal = drag.current;
                }
            }
            Capture::Button { window, hit: FrameHit::Minimize, over: true } => {
                self.minimize(window);
            }
            Capture::Button { window, hit: FrameHit::Maximize, over: true } => {
                self.toggle_maximize(window);
            }
            Capture::Icon(id) if self.window(id).is_some_and(|w| w.icon_cell().contains(x, y)) => {
                self.activate(id);
            }
            _ => {}
        }
    }

    // --- Keyboard -----------------------------------------------------------------------

    fn key(&mut self, key: Key, mods: Mods) {
        let ev = UiEvent::Key { key, mods };
        if !self.dialogs.is_empty() {
            self.dialog_event(&ev);
            return;
        }
        if self.menu.is_some() {
            self.menu_key(key);
            return;
        }
        match key {
            Key::Escape if mods.ctrl => return self.open_task_list(),
            Key::Tab if mods.alt => {
                // Bring up the rearmost window, so repeated presses cycle through all.
                if let Some(id) = self.windows.first().map(|w| w.id) {
                    self.activate(id);
                }
                return;
            }
            _ => {}
        }
        let Some(id) = self.active() else { return };
        let Some(menus) = self.window(id).map(|w| w.app.menus()) else {
            return;
        };
        match key {
            Key::F4 if mods.alt => {
                self.request_close(id);
                return;
            }
            Key::Space if mods.alt => return self.open_system_menu(id),
            Key::F10 if !menus.is_empty() => {
                self.open_bar_menu(id, 0);
                return self.hover_first();
            }
            _ => {}
        }
        if mods.alt
            && !mods.ctrl
            && let Some(c) = key_char(key)
        {
            if let Some(i) = menus.iter().position(|m| menu::mnemonic(&m.title) == Some(c)) {
                self.open_bar_menu(id, i);
                self.hover_first();
            }
            return;
        }
        if let Some(item) = menu::find_shortcut(&menus, key, mods) {
            self.send(id, &UiEvent::Menu(item));
        } else {
            self.send(id, &ev);
        }
    }

    fn menu_key(&mut self, key: Key) {
        let Some(open) = &mut self.menu else { return };
        match (key, open.owner) {
            (Key::Escape | Key::F10, _) => self.menu = None,
            (Key::Up, _) => open.popup.move_hover(-1),
            (Key::Down, _) => open.popup.move_hover(1),
            (Key::Enter, _) => {
                if let Some(item) = open.popup.hover {
                    self.choose(item);
                }
            }
            (Key::Left | Key::Right, MenuOwner::Bar { window, index }) => {
                let n = self.window(window).map_or(1, |w| w.app.menus().len().max(1));
                let step = if key == Key::Left { n - 1 } else { 1 };
                self.open_bar_menu(window, (index + step) % n);
                self.hover_first();
            }
            _ => {
                // Works with Alt held too, when no character arrives.
                if let Some(item) = key_char(key).and_then(|c| open.popup.by_mnemonic(c)) {
                    self.choose(item);
                }
            }
        }
    }

    fn char(&mut self, c: char) {
        if !self.dialogs.is_empty() {
            self.dialog_event(&UiEvent::Char(c));
        } else if self.menu.is_none()
            && let Some(id) = self.active()
        {
            self.send(id, &UiEvent::Char(c));
        }
    }

    // --- Menus --------------------------------------------------------------------------

    fn bar_title_at(&self, id: u32, x: i32, y: i32) -> Option<usize> {
        let w = self.window(id)?;
        if self.window_at(x, y).is_some_and(|i| self.windows[i].id != id) {
            return None;
        }
        let bar = w.layout().0;
        let titles = menu::bar_titles(&w.app.menus(), bar);
        titles.iter().position(|r| r.contains(x, y) && bar.contains(x, y))
    }

    fn open_bar_menu(&mut self, id: u32, index: usize) {
        let Some(w) = self.window(id) else { return };
        let mut menus = w.app.menus();
        if index >= menus.len() {
            return;
        }
        let title = menu::bar_titles(&menus, w.layout().0)[index];
        let popup = Popup::new(menus.swap_remove(index).items, title.x, title.bottom());
        self.menu =
            Some(OpenMenu { owner: MenuOwner::Bar { window: id, index }, popup, armed: false });
    }

    fn hover_first(&mut self) {
        if let Some(open) = &mut self.menu {
            open.popup.move_hover(1);
        }
    }

    fn open_system_menu(&mut self, id: u32) {
        let Some(w) = self.window(id) else { return };
        let sizable = w.app.resizable();
        let items = vec![
            MenuItem::new(SYS_RESTORE, "&Restore").enabled(w.state != State::Normal),
            MenuItem::new(SYS_MINIMIZE, "Mi&nimize").enabled(w.state != State::Minimized),
            MenuItem::new(SYS_MAXIMIZE, "Ma&ximize")
                .enabled(sizable && w.state != State::Maximized),
            MenuItem::separator(),
            MenuItem::new(SYS_CLOSE, "&Close").key("Alt+F4"),
            MenuItem::separator(),
            MenuItem::new(SYS_TASKS, "S&witch To...").key("Ctrl+Esc"),
        ];
        let popup = if w.state == State::Minimized {
            let cell = w.icon_cell();
            let popup = Popup::new(items, cell.x, 0);
            let y = cell.y - popup.rect.h;
            Popup::new(popup.items, cell.x, y)
        } else {
            let b = w.style(true).control_box(w.rect());
            Popup::new(items, b.x, b.bottom() + 1)
        };
        self.menu = Some(OpenMenu { owner: MenuOwner::System(id), popup, armed: false });
    }

    fn open_task_list(&mut self) {
        let items: Vec<MenuItem> = self
            .windows
            .iter()
            .rev()
            .map(|w| MenuItem::new(w.id, w.app.title().replace('&', "")))
            .collect();
        if items.is_empty() {
            return;
        }
        let size = Popup::new(items.clone(), 0, 0).rect;
        let at = SCREEN.centered(size.w, size.h);
        let popup = Popup::new(items, at.x, at.y);
        self.menu = Some(OpenMenu { owner: MenuOwner::Tasks, popup, armed: false });
        self.hover_first();
    }

    /// Carries out item `index` of the open menu, closing it unless the item is disabled.
    fn choose(&mut self, index: usize) {
        let Some(open) = self.menu.take_if(|m| m.popup.items[index].enabled) else {
            return;
        };
        let item = open.popup.items[index].id;
        match (open.owner, item) {
            (MenuOwner::Bar { window, .. }, id) => self.send(window, &UiEvent::Menu(id)),
            (MenuOwner::Tasks, id) => self.activate(id),
            (MenuOwner::System(id), SYS_RESTORE) => match self.window(id).map(|w| w.state) {
                Some(State::Minimized) => self.activate(id),
                Some(State::Maximized) => self.toggle_maximize(id),
                _ => {}
            },
            (MenuOwner::System(id), SYS_MINIMIZE) => self.minimize(id),
            (MenuOwner::System(id), SYS_MAXIMIZE) => {
                self.activate(id);
                if self.window(id).is_some_and(|w| w.state == State::Normal) {
                    self.toggle_maximize(id);
                }
            }
            (MenuOwner::System(id), SYS_CLOSE) => {
                self.request_close(id);
            }
            (MenuOwner::System(_), _) | (MenuOwner::Desktop, DESK_TASKS) => self.open_task_list(),
            (MenuOwner::Desktop, DESK_RUN) => self.ctx.run_dialog(),
            (MenuOwner::Desktop, DESK_ARRANGE) => self.arrange_icons(),
            (MenuOwner::Desktop, DESK_WALLPAPER) => self.ctx.launch("desktop", ""),
            (MenuOwner::Desktop, DESK_COLOR) => self.ctx.launch("color", ""),
            (MenuOwner::Desktop, _) => self.ctx.launch("about", ""),
        }
    }

    // --- Windows ------------------------------------------------------------------------

    fn window(&self, id: u32) -> Option<&Window> {
        self.windows.iter().find(|w| w.id == id)
    }

    fn window_mut(&mut self, id: u32) -> Option<&mut Window> {
        self.windows.iter_mut().find(|w| w.id == id)
    }

    /// The window with keyboard focus: the frontmost one that is not minimized.
    fn active(&self) -> Option<u32> {
        self.windows.last().filter(|w| w.state != State::Minimized).map(|w| w.id)
    }

    fn window_at(&self, x: i32, y: i32) -> Option<usize> {
        self.windows.iter().rposition(|w| w.state != State::Minimized && w.rect().contains(x, y))
    }

    /// Brings a window to the front, restoring it if it was minimized.
    fn activate(&mut self, id: u32) {
        let Some(i) = self.windows.iter().position(|w| w.id == id) else {
            return;
        };
        let mut w = self.windows.remove(i);
        if w.state == State::Minimized {
            w.state = w.before;
        }
        self.windows.push(w);
    }

    fn minimize(&mut self, id: u32) {
        let Some(i) = self.windows.iter().position(|w| w.id == id) else {
            return;
        };
        if self.windows[i].state == State::Minimized {
            return;
        }
        let used: Vec<usize> =
            self.windows.iter().filter(|w| w.state == State::Minimized).map(|w| w.slot).collect();
        let mut w = self.windows.remove(i);
        w.before = w.state;
        w.state = State::Minimized;
        w.slot = (0..).find(|s| !used.contains(s)).unwrap_or(0);
        self.windows.insert(0, w);
    }

    fn toggle_maximize(&mut self, id: u32) {
        if let Some(w) = self.window_mut(id)
            && w.app.resizable()
        {
            w.state = if w.state == State::Maximized { State::Normal } else { State::Maximized };
        }
    }

    fn arrange_icons(&mut self) {
        let mut icons: Vec<&mut Window> =
            self.windows.iter_mut().filter(|w| w.state == State::Minimized).collect();
        icons.sort_by_key(|w| w.slot);
        for (slot, w) in icons.into_iter().enumerate() {
            w.slot = slot;
        }
    }

    fn launch(&mut self, app_id: &str, arg: &str) {
        if app_id == "run" {
            self.ctx.run_dialog();
            return;
        }
        if app_id == apps::DOS {
            self.ctx.run_real(PROMPT);
            return;
        }
        if apps::find(app_id).is_some_and(|a| a.single)
            && let Some(id) = self.windows.iter().find(|w| w.app_id == app_id).map(|w| w.id)
        {
            self.activate(id);
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        // Requests made while the app is being built belong to its window.
        self.ctx.window = id;
        self.ctx.active = true;
        let app = apps::launch_app(app_id, arg, &mut self.ctx);
        let mut w = Window {
            id,
            app_id: app_id.into(),
            app,
            normal: Rect::default(),
            state: State::Normal,
            before: State::Normal,
            slot: 0,
        };
        let (ow, oh) = w.outer_size(w.app.preferred_size());
        let (ow, oh) = (ow.min(SCREEN.w), oh.min(SCREEN.h));
        let (x, y) = if app_id == "progman" {
            ((SCREEN.w - ow) / 2, 12)
        } else {
            let step = self.cascade * 20;
            self.cascade = (self.cascade + 1) % 8;
            (24 + step, 24 + step)
        };
        w.normal = Rect::new(x.min(SCREEN.w - ow), y.min(SCREEN.h - oh), ow, oh);
        self.windows.push(w);
    }

    /// Closes a window if its app agrees. Returns whether it is gone.
    fn request_close(&mut self, id: u32) -> bool {
        let Some(i) = self.windows.iter().position(|w| w.id == id) else {
            return true;
        };
        self.ctx.window = id;
        self.ctx.active = true;
        if self.windows[i].app.can_close(&mut self.ctx) {
            self.close(id);
            true
        } else {
            false
        }
    }

    fn close(&mut self, id: u32) {
        self.windows.retain(|w| w.id != id);
        self.dialogs.retain(|d| d.owner != id);
    }

    /// Ends the session unless some application still has unsaved work.
    fn exit_windows(&mut self) {
        let ids: Vec<u32> =
            self.windows.iter().filter(|w| w.app_id != "progman").map(|w| w.id).collect();
        for id in ids {
            if !self.request_close(id) {
                self.activate(id);
                return;
            }
        }
        self.exited = true;
    }

    // --- Dispatch -----------------------------------------------------------------------

    fn send(&mut self, id: u32, ev: &UiEvent) {
        self.ctx.active = self.focused == Some(id);
        self.ctx.window = id;
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            let client = w.layout().1;
            w.app.event(ev, client, &mut self.ctx);
        }
    }

    fn dialog_event(&mut self, ev: &UiEvent) {
        let Some(dialog) = self.dialogs.last_mut() else {
            return;
        };
        let Some(result) = dialog.event(ev, &mut self.ctx.clipboard) else {
            return;
        };
        let (owner, tag) = (dialog.owner, dialog.tag());
        self.dialogs.pop();
        if owner != DESKTOP {
            self.send(owner, &UiEvent::Dialog { tag, result });
        } else if let (TAG_RUN, DialogResult::Ok(command)) = (tag, result) {
            self.ctx.run_command(&command);
        }
    }

    /// Carries out queued requests until none are left, then updates the focus.
    fn settle(&mut self) {
        // Bounded so that an app that keeps asking for things cannot hang the desktop.
        for _ in 0..100 {
            let requests = std::mem::take(&mut self.ctx.requests);
            if requests.is_empty() {
                break;
            }
            for request in requests {
                self.perform(request);
            }
        }
        self.sync_focus();
    }

    fn perform(&mut self, request: Request) {
        match request {
            Request::Launch { app, arg } => self.launch(&app, &arg),
            Request::OpenDocument(path) => apps::open_document(&path, &mut self.ctx),
            Request::RunCommand(command) => {
                self.ctx.window = DESKTOP;
                apps::run_command(&command, &mut self.ctx);
            }
            Request::RunReal(program) => self.real = Some(program),
            Request::RunDialog => self.open_dialog(
                DESKTOP,
                DialogSpec {
                    tag: TAG_RUN,
                    title: "Run".into(),
                    text: "Command Line:".into(),
                    icon: "",
                    buttons: Buttons::OkCancel,
                    input: Some(String::new()),
                },
            ),
            Request::Close { window, force: true } => self.close(window),
            Request::Close { window, force: false } => {
                self.request_close(window);
            }
            Request::Minimize(id) => self.minimize(id),
            Request::Fit(id) => {
                if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                    let (ow, oh) = w.outer_size(w.app.preferred_size());
                    let (ow, oh) = (ow.min(SCREEN.w), oh.min(SCREEN.h));
                    let (x, y) = (w.normal.x.min(SCREEN.w - ow), w.normal.y.min(SCREEN.h - oh));
                    w.normal = Rect::new(x, y, ow, oh);
                }
            }
            Request::Dialog { owner, spec } => self.open_dialog(owner, spec),
            Request::ExitWindows => self.exit_windows(),
        }
    }

    fn open_dialog(&mut self, owner: u32, spec: DialogSpec) {
        // A drag or open menu would never see its mouse release behind a modal dialog.
        self.menu = None;
        self.release_capture();
        self.dialogs.push(Dialog::new(owner, spec));
    }

    fn release_capture(&mut self) {
        if let Capture::Client(id) = std::mem::replace(&mut self.capture, Capture::None) {
            let (x, y) = (i32::MIN / 2, i32::MIN / 2);
            self.send(id, &UiEvent::MouseUp { x, y, button: MouseButton::Left });
        }
    }

    fn sync_focus(&mut self) {
        let now = self.active();
        if now == self.focused {
            return;
        }
        let old = std::mem::replace(&mut self.focused, now);
        if let Some(id) = old {
            self.send(id, &UiEvent::Focus(false));
        }
        if let Some(id) = now {
            self.send(id, &UiEvent::Focus(true));
        }
    }

    // --- Drawing ------------------------------------------------------------------------

    /// Draws the whole screen, including the mouse pointer if `pointer` is set.
    pub fn render(&mut self, fb: &mut FrameBuffer, pointer: bool) {
        self.draw_background(fb);
        for i in 0..self.windows.len() {
            self.draw_window(fb, i);
        }
        if let Capture::Frame { drag, .. } = &self.capture
            && drag.moved()
        {
            fb.invert_frame(drag.current);
        }
        if let Some(open) = &self.menu {
            open.popup.draw(fb);
        }
        self.ctx.active = true;
        let caret = self.ctx.caret_visible();
        for dialog in &self.dialogs {
            dialog.draw(fb, caret);
        }
        if pointer {
            let shape = self.pointer_shape();
            fb.cursor(shape, self.mouse.0, self.mouse.1);
        }
        self.settle();
    }

    fn draw_background(&self, fb: &mut FrameBuffer) {
        let settings = &self.ctx.settings;
        fb.fill(SCREEN, settings.color);
        let Some(img) = settings.wallpaper.as_deref().and_then(assets::image) else {
            return;
        };
        if settings.tile {
            fb.tile(img, SCREEN);
        } else {
            let at = SCREEN.centered(i32::from(img.width), i32::from(img.height));
            fb.image(img, at.x, at.y);
        }
    }

    fn draw_window(&mut self, fb: &mut FrameBuffer, i: usize) {
        let w = &mut self.windows[i];
        let title = w.app.title();
        if w.state == State::Minimized {
            let c = w.icon_cell();
            let back = self.ctx.settings.color;
            let luma = (back >> 16 & 255) * 3 + (back >> 8 & 255) * 6 + (back & 255);
            let fore = if luma > 1280 { BLACK } else { WHITE };
            draw_captioned_icon(fb, c.x, c.y, w.app.icon(), &title, false, Some((back, fore)));
            return;
        }
        let active = self.focused == Some(w.id);
        let pressed = match self.capture {
            Capture::Button { window, hit, over: true } if window == w.id => Some(hit),
            _ => match &self.menu {
                Some(OpenMenu { owner: MenuOwner::System(id), .. }) if *id == w.id => {
                    Some(FrameHit::ControlBox)
                }
                _ => None,
            },
        };
        w.style(active).draw(fb, w.rect(), &title, pressed);
        let (bar, client) = w.layout();
        let open = match &self.menu {
            Some(OpenMenu { owner: MenuOwner::Bar { window, index }, .. }) if *window == w.id => {
                Some(*index)
            }
            _ => None,
        };
        if bar.h > 0 {
            menu::draw_bar(fb, &w.app.menus(), bar, open);
        }
        self.ctx.window = w.id;
        self.ctx.active = active && self.dialogs.is_empty();
        let ctx = &mut self.ctx;
        fb.clipped(client, |fb| {
            fb.fill(client, WHITE);
            w.app.draw(fb, client, ctx);
        });
    }

    fn pointer_shape(&self) -> CursorShape {
        let (x, y) = self.mouse;
        if !self.dialogs.is_empty() || self.menu.is_some() {
            return CursorShape::Arrow;
        }
        let Some(w) = self.window_at(x, y).map(|i| &self.windows[i]) else {
            return CursorShape::Arrow;
        };
        match w.style(true).hit(w.rect(), x, y) {
            Some(FrameHit::Border(edges)) => frame::edge_cursor(edges),
            Some(FrameHit::Inside) => {
                let client = w.layout().1;
                if client.contains(x, y) { w.app.cursor(x, y, client) } else { CursorShape::Arrow }
            }
            _ => CursorShape::Arrow,
        }
    }
}

#[cfg(test)]
impl Desktop {
    /// Titles from back to front.
    pub fn titles(&self) -> Vec<String> {
        self.windows.iter().map(|w| w.app.title()).collect()
    }

    /// Outer rectangle and client area of the frontmost window.
    pub fn front(&self) -> (Rect, Rect) {
        let w = self.windows.last().unwrap();
        (w.rect(), w.layout().1)
    }

    pub fn front_is_minimized(&self) -> bool {
        self.windows.last().unwrap().state == State::Minimized
    }

    pub fn dialog(&self) -> Option<(String, String)> {
        self.dialogs.last().map(|d| d.describe()).map(|(a, b)| (a.into(), b.into()))
    }

    pub fn menu_is_open(&self) -> bool {
        self.menu.is_some()
    }

    pub fn first_icon(&self) -> Option<Rect> {
        self.windows.iter().find(|w| w.state == State::Minimized).map(Window::icon_cell)
    }
}
