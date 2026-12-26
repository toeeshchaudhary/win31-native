//! Control Panel and its Color, Desktop and system information applets.

use minifb::Key;

use crate::apps::App;
use crate::assets;
use crate::ctx::Ctx;
use crate::datetime::DateTime;
use crate::fs::kilobytes;
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::icon_grid::IconGrid;
use crate::menu::{Menu, MenuItem};
use crate::settings::Settings;
use crate::ui::{ButtonGroup, ListAction, ListView, MouseButton, UiEvent, draw_button};

// --- Control Panel ----------------------------------------------------------------------

struct Applet {
    name: &'static str,
    icon: &'static str,
    description: &'static str,
    /// App to launch; "" if the applet has nothing to configure in this build.
    app: &'static str,
}

const fn applet(
    name: &'static str,
    icon: &'static str,
    app: &'static str,
    description: &'static str,
) -> Applet {
    Applet { name, icon, description, app }
}

const APPLETS: &[Applet] = &[
    applet("Color", "cpl_color", "color", "Changes the desktop color"),
    applet("Desktop", "cpl_desktop", "desktop", "Changes the desktop wallpaper"),
    applet("System", "cpl_win386", "setup", "Shows system and drive information"),
    applet("Drives", "partition", "partmgr", "Manages the disk partitions"),
    applet("Date/Time", "cpl_date", DATE, "Shows the date and time of your computer"),
    applet("Fonts", "cpl_font", "", "Adds and removes fonts"),
    applet("Ports", "cpl_ports", "", "Specifies communication settings for serial ports"),
    applet("Mouse", "cpl_mouse", "", "Changes settings for your mouse"),
    applet("Keyboard", "cpl_keybd", "", "Specifies the keyboard repeat rate"),
    applet("Printers", "cpl_printer", "", "Installs and removes printers"),
    applet("International", "cpl_intl", "", "Specifies international settings"),
    applet("Network", "cpl_network", "", "Specifies settings for your network"),
    applet("Sound", "cpl_sound", "", "Assigns sounds to system events"),
    applet("About", "about", "about", "Shows version information"),
];
const DATE: &str = "date";

const EXIT: u32 = 90;
const ABOUT: u32 = 91;
const STATUS_H: i32 = 20;

struct ControlPanel {
    grid: IconGrid,
}

pub fn launch(_arg: &str, _ctx: &mut Ctx) -> Box<dyn App> {
    Box::new(ControlPanel { grid: IconGrid::new() })
}

fn open_applet(applet: &Applet, ctx: &mut Ctx) {
    match applet.app {
        "" => {
            let text = format!("{} settings are not installed in this build.", applet.name);
            ctx.message("Control Panel", &text, "info");
        }
        DATE => {
            let now = DateTime::now();
            let text = format!(
                "Date: {}\nTime: {}\n\nThe clock is set by your Linux system.",
                now.date(),
                now.time()
            );
            ctx.message("Date & Time", &text, "info");
        }
        app => ctx.launch(app, ""),
    }
}

impl ControlPanel {
    fn grid_rect(r: Rect) -> Rect {
        Rect::new(r.x, r.y, r.w, r.h - STATUS_H)
    }
}

impl App for ControlPanel {
    fn title(&self) -> String {
        "Control Panel".into()
    }

    fn icon(&self) -> &'static str {
        "control"
    }

    fn preferred_size(&self) -> (i32, i32) {
        (386, 224)
    }

    fn menus(&self) -> Vec<Menu> {
        let mut settings: Vec<MenuItem> =
            (0..).zip(APPLETS).map(|(i, a)| MenuItem::new(i, format!("{}...", a.name))).collect();
        settings.push(MenuItem::separator());
        settings.push(MenuItem::new(EXIT, "E&xit"));
        vec![
            Menu::new("&Settings", settings),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Control Panel...")]),
        ]
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        let items: Vec<(&str, &str)> = APPLETS.iter().map(|a| (a.name, a.icon)).collect();
        self.grid.draw(fb, Self::grid_rect(r), &items, ctx.active);
        let status = Rect::new(r.x, r.bottom() - STATUS_H, r.w, STATUS_H);
        fb.fill(status, FACE);
        fb.hline(status.x, status.y, status.w, BLACK);
        let text = APPLETS[self.grid.selected].description;
        fb.text(Font::Sans, status.x + 8, status.y + 4, text, BLACK);
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        match ev {
            UiEvent::Menu(EXIT) => ctx.request_close(),
            UiEvent::Menu(ABOUT) => ctx.launch("about", ""),
            UiEvent::Menu(id) => {
                if let Some(applet) = APPLETS.get(*id as usize) {
                    open_applet(applet, ctx);
                }
            }
            _ => {
                if let Some(i) = self.grid.event(ev, Self::grid_rect(r), APPLETS.len()) {
                    open_applet(&APPLETS[i], ctx);
                }
            }
        }
    }
}

// --- Shared OK / Apply / Cancel column --------------------------------------------------

const OK: u32 = 1;
const CANCEL: u32 = 2;
const APPLY: u32 = 3;
const DIALOG_BUTTONS: [(u32, &str); 3] = [(OK, "OK"), (CANCEL, "Cancel"), (APPLY, "&Apply")];

/// Buttons down the right-hand side of an applet.
#[derive(Default)]
struct DialogButtons(ButtonGroup);

impl DialogButtons {
    fn rects(r: Rect) -> [(u32, Rect); 3] {
        let at = |i| Rect::new(r.right() - 88, r.y + 12 + i * 32, 76, 25);
        [(OK, at(0)), (CANCEL, at(1)), (APPLY, at(2))]
    }

    fn draw(&self, fb: &mut FrameBuffer, r: Rect, active: bool) {
        for ((id, b), (_, label)) in Self::rects(r).into_iter().zip(DIALOG_BUTTONS) {
            draw_button(fb, b, label, self.0.is_down(id), active && id == OK, true);
        }
    }

    /// Handles the buttons and their keys; `new` is what OK and Apply put into effect.
    fn event(&mut self, ev: &UiEvent, r: Rect, new: &Settings, ctx: &mut Ctx) {
        let id = match ev {
            UiEvent::Key { key: Key::Enter, .. } => Some(OK),
            UiEvent::Key { key: Key::Escape, .. } => Some(CANCEL),
            _ => self.0.event(ev, &Self::rects(r)),
        };
        if matches!(id, Some(OK | APPLY)) {
            ctx.settings = new.clone();
            ctx.save_settings();
        }
        if matches!(id, Some(OK | CANCEL)) {
            ctx.close();
        }
    }
}

// --- Color ------------------------------------------------------------------------------

/// The 16 VGA colors, then a few of the softer 256-color ones.
const PALETTE: [u32; 24] = [
    0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xC0C0C0, 0x808080,
    0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF, 0x004040, 0x400040,
    0x404080, 0x408080, 0x804040, 0xA0A0A4, 0xA6CAF0, 0xC0DCC0,
];
const SWATCH: i32 = 26;

struct ColorApplet {
    selected: usize,
    /// The setting on opening, kept if it is not in the palette and nothing is picked.
    color: u32,
    buttons: DialogButtons,
}

pub fn launch_color(_arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let color = ctx.settings.color;
    let selected = PALETTE.iter().position(|c| *c == color).unwrap_or(usize::MAX);
    Box::new(ColorApplet { selected, color, buttons: DialogButtons::default() })
}

fn swatch(r: Rect, i: usize) -> Rect {
    let (col, row) = (i as i32 % 8, i as i32 / 8);
    Rect::new(r.x + 14 + col * SWATCH, r.y + 32 + row * SWATCH, SWATCH - 4, SWATCH - 4)
}

impl App for ColorApplet {
    fn title(&self) -> String {
        "Color".into()
    }

    fn icon(&self) -> &'static str {
        "cpl_color"
    }

    fn preferred_size(&self) -> (i32, i32) {
        (330, 200)
    }

    fn resizable(&self) -> bool {
        false
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        fb.text(Font::System, r.x + 14, r.y + 10, "Desktop Color:", BLACK);
        for (i, color) in PALETTE.iter().enumerate() {
            let s = swatch(r, i);
            if self.selected == i {
                fb.frame(s.inset(-2), BLACK);
                fb.frame(s.inset(-1), BLACK);
            }
            fb.fill(s, *color);
            fb.frame(s, BLACK);
        }
        let sample = Rect::new(r.x + 14, r.y + 118, 8 * SWATCH - 4, 66);
        fb.fill(sample, self.color);
        fb.frame(sample, BLACK);
        let window = Rect::new(sample.x + 20, sample.y + 12, 110, 40);
        fb.fill(window, WHITE);
        fb.fill(Rect::new(window.x, window.y, window.w, 16), NAVY);
        fb.frame(window, BLACK);
        fb.text(Font::Sans, window.x + 26, window.y + 2, "Sample", WHITE);
        self.buttons.draw(fb, r, ctx.active);
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        let pick = match *ev {
            UiEvent::MouseDown { x, y, button: MouseButton::Left, .. } => {
                (0..PALETTE.len()).find(|i| swatch(r, *i).contains(x, y))
            }
            UiEvent::Key { key, .. } => {
                let at = if self.selected < PALETTE.len() { self.selected as i32 } else { 0 };
                let step = match key {
                    Key::Left => -1,
                    Key::Right => 1,
                    Key::Up => -8,
                    Key::Down => 8,
                    _ => 0,
                };
                let to = at + step;
                (step != 0 && (0..PALETTE.len() as i32).contains(&to)).then_some(to as usize)
            }
            _ => None,
        };
        if let Some(i) = pick {
            (self.selected, self.color) = (i, PALETTE[i]);
        }
        let new = Settings { color: self.color, ..ctx.settings.clone() };
        self.buttons.event(ev, r, &new, ctx);
    }
}

// --- Desktop ----------------------------------------------------------------------------

struct DesktopApplet {
    /// None is "(None)", followed by all wallpapers.
    choices: Vec<Option<&'static str>>,
    list: ListView,
    tile: bool,
    buttons: DialogButtons,
}

pub fn launch_desktop(_arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let mut choices = vec![None];
    choices.extend(assets::wallpaper_names().into_iter().map(Some));
    let current = choices.iter().position(|c| *c == ctx.settings.wallpaper.as_deref());
    let mut list = ListView::new(18);
    list.set_count(choices.len());
    list.select(current.unwrap_or(0), wallpaper_list(Rect::default()));
    let tile = ctx.settings.tile;
    Box::new(DesktopApplet { choices, list, tile, buttons: DialogButtons::default() })
}

fn wallpaper_list(r: Rect) -> Rect {
    Rect::new(r.x + 14, r.y + 32, 150, 146)
}

fn radio_rects(r: Rect) -> [Rect; 2] {
    [0, 1].map(|i| Rect::new(r.x + 184 + i * 78, r.y + 160, 74, 16))
}

/// `wallpaper_marble` -> `Marble`
fn wallpaper_title(name: Option<&str>) -> String {
    let Some(name) = name else {
        return "(None)".into();
    };
    let name = name.trim_start_matches("wallpaper_");
    name[..1].to_uppercase() + &name[1..]
}

impl DesktopApplet {
    fn choice(&self) -> Option<&'static str> {
        self.list.selected.and_then(|i| self.choices[i])
    }

    /// Quarter-scale picture of the desktop on a monitor.
    fn draw_preview(&self, fb: &mut FrameBuffer, r: Rect, color: u32) {
        let case = Rect::new(r.x + 184, r.y + 32, 144, 114);
        fb.panel(case, true);
        fb.frame(case, BLACK);
        let screen = case.inset(8);
        fb.fill(screen, color);
        if let Some(img) = self.choice().and_then(assets::image) {
            let (w, h) = (i32::from(img.width) / 2, i32::from(img.height) / 2);
            fb.clipped(screen, |fb| {
                if self.tile {
                    for y in (0..screen.h).step_by(h.max(1) as usize) {
                        for x in (0..screen.w).step_by(w.max(1) as usize) {
                            fb.image_half(img, screen.x + x, screen.y + y);
                        }
                    }
                } else {
                    let at = screen.centered(w, h);
                    fb.image_half(img, at.x, at.y);
                }
            });
        }
        fb.frame(screen, BLACK);
    }
}

impl App for DesktopApplet {
    fn title(&self) -> String {
        "Desktop".into()
    }

    fn icon(&self) -> &'static str {
        "cpl_desktop"
    }

    fn preferred_size(&self) -> (i32, i32) {
        (436, 192)
    }

    fn resizable(&self) -> bool {
        false
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        fb.text(Font::System, r.x + 14, r.y + 10, "Wallpaper:", BLACK);
        let choices = &self.choices;
        self.list.draw(fb, wallpaper_list(r), |fb, i, row, selected| {
            let color = if selected { WHITE } else { BLACK };
            fb.text(Font::System, row.x + 4, row.y + 1, &wallpaper_title(choices[i]), color);
        });
        self.draw_preview(fb, r, ctx.settings.color);
        for ((b, label), on) in
            radio_rects(r).into_iter().zip(["Center", "Tile"]).zip([!self.tile, self.tile])
        {
            fb.art(RADIO, b.x, b.y + 2, |c| match c {
                b'X' => Some(BLACK),
                b'o' if on => Some(BLACK),
                _ => None,
            });
            fb.text(Font::System, b.x + 18, b.y, label, BLACK);
        }
        self.buttons.draw(fb, r, ctx.active);
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        let before = self.list.selected;
        // Enter belongs to OK, so only the mouse can activate a row.
        let enter = matches!(ev, UiEvent::Key { key: Key::Enter, .. });
        let mut apply = false;
        if !enter {
            apply = matches!(self.list.event(ev, wallpaper_list(r)), ListAction::Activated(_));
        }
        if self.list.selected != before && self.choice() == Some("wallpaper_winlogo") {
            self.tile = false; // a picture rather than a pattern
        }
        if let UiEvent::MouseDown { x, y, button: MouseButton::Left, .. } = *ev
            && let Some(i) = radio_rects(r).iter().position(|b| b.contains(x, y))
        {
            self.tile = i == 1;
        }
        let new = Settings {
            wallpaper: self.choice().map(String::from),
            tile: self.tile,
            ..ctx.settings.clone()
        };
        if apply {
            ctx.settings = new.clone();
            ctx.save_settings();
        }
        self.buttons.event(ev, r, &new, ctx);
    }
}

const RADIO: &[&str] = &[
    "    XXXX",
    "  XX    XX",
    " X        X",
    " X  oooo  X",
    "X  oooooo  X",
    "X  oooooo  X",
    "X  oooooo  X",
    "X  oooooo  X",
    " X  oooo  X",
    " X        X",
    "  XX    XX",
    "    XXXX",
];

// --- System information -----------------------------------------------------------------

struct SystemInfo;

pub fn launch_system(_arg: &str, _ctx: &mut Ctx) -> Box<dyn App> {
    Box::new(SystemInfo)
}

impl App for SystemInfo {
    fn title(&self) -> String {
        "Windows Setup".into()
    }

    fn icon(&self) -> &'static str {
        "setup"
    }

    fn preferred_size(&self) -> (i32, i32) {
        (400, 220)
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        let data = ctx.fs.root().display().to_string();
        let mut rows: Vec<(String, String)> = [
            ("Computer:", format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH)),
            ("Display:", "VGA 640x480, True Color".into()),
            ("Mouse:", "Two or three buttons".into()),
            ("Data directory:", data),
            ("", String::new()),
        ]
        .map(|(a, b)| (a.to_string(), b))
        .into();
        for p in ctx.fs.partitions() {
            let free = kilobytes(ctx.fs.free_bytes(p.letter));
            let text = format!("{}, {free} free of {}", p.label, kilobytes(p.capacity));
            rows.push((format!("Drive {}:", p.letter), text));
        }
        for (i, (name, value)) in (0..).zip(&rows) {
            let y = r.y + 10 + i * 20;
            fb.text(Font::System, r.x + 12, y, name, BLACK);
            let value = Font::System.fit(value, r.w - 142);
            fb.text(Font::System, r.x + 134, y, &value, BLACK);
        }
    }

    fn event(&mut self, ev: &UiEvent, _r: Rect, ctx: &mut Ctx) {
        if let UiEvent::Key { key: Key::Enter | Key::Escape, .. } = ev {
            ctx.close();
        }
    }
}
