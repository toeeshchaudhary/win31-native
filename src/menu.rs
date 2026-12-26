//! Menu descriptions, drop-down geometry and drawing, and keyboard shortcuts.

use minifb::Key;

use crate::gfx::{Font, FrameBuffer, Rect, SCREEN, color::*, split_mnemonic};
use crate::ui::Mods;

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub label: String,
    /// Shown right-aligned and active as a keyboard shortcut, e.g. `"Ctrl+S"`, `"F5"`, `"Del"`.
    pub shortcut: &'static str,
    /// Sent to the app as `UiEvent::Menu(id)`.
    pub id: u32,
    pub enabled: bool,
    pub checked: bool,
    pub separator: bool,
}

impl MenuItem {
    /// `&` in the label marks the mnemonic.
    pub fn new(id: u32, label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            shortcut: "",
            id,
            enabled: true,
            checked: false,
            separator: false,
        }
    }

    pub fn separator() -> Self {
        Self { separator: true, enabled: false, ..Self::new(0, "") }
    }

    pub fn key(self, shortcut: &'static str) -> Self {
        Self { shortcut, ..self }
    }

    pub fn enabled(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }

    pub fn checked(self, checked: bool) -> Self {
        Self { checked, ..self }
    }
}

#[derive(Clone, Debug)]
pub struct Menu {
    pub title: String,
    pub items: Vec<MenuItem>,
}

impl Menu {
    pub fn new(title: &str, items: Vec<MenuItem>) -> Self {
        Self { title: title.into(), items }
    }
}

/// Finds the enabled item whose shortcut is `key` with `mods`.
pub fn find_shortcut(menus: &[Menu], key: Key, mods: Mods) -> Option<u32> {
    menus
        .iter()
        .flat_map(|m| &m.items)
        .find(|i| i.enabled && shortcut_matches(i.shortcut, key, mods))
        .map(|i| i.id)
}

fn shortcut_matches(shortcut: &str, key: Key, mods: Mods) -> bool {
    let mut want = Mods::NONE;
    let mut name = "";
    for part in shortcut.split('+') {
        match part {
            "Ctrl" => want.ctrl = true,
            "Shift" => want.shift = true,
            "Alt" => want.alt = true,
            other => name = other,
        }
    }
    let actual = format!("{key:?}");
    let actual = match key {
        Key::Delete => "Del",
        Key::Insert => "Ins",
        Key::Escape => "Esc",
        _ => &actual,
    };
    want == mods && name == actual
}

/// The character that selects this label from the keyboard.
pub fn mnemonic(label: &str) -> Option<char> {
    let (text, at) = split_mnemonic(label);
    text.chars().nth(at?).map(|c| c.to_ascii_lowercase())
}

// --- Menu bar ---------------------------------------------------------------------------

/// Height of a menu bar including the line below it.
pub const MENU_BAR_H: i32 = 19;
const BAR_PAD: i32 = 8;

fn width(label: &str) -> i32 {
    Font::System.width(&label.replace('&', ""))
}

/// Clickable area of each title, given the bar's rectangle.
pub fn bar_titles(menus: &[Menu], bar: Rect) -> Vec<Rect> {
    let mut x = bar.x;
    menus
        .iter()
        .map(|m| {
            let w = width(&m.title) + 2 * BAR_PAD;
            let r = Rect::new(x, bar.y, w, bar.h - 1);
            x += w;
            r
        })
        .collect()
}

pub fn draw_bar(fb: &mut FrameBuffer, menus: &[Menu], bar: Rect, open: Option<usize>) {
    fb.clipped(bar, |fb| {
        fb.fill(bar, WHITE);
        fb.hline(bar.x, bar.bottom() - 1, bar.w, BLACK);
        for (i, (menu, r)) in menus.iter().zip(bar_titles(menus, bar)).enumerate() {
            let hot = open == Some(i);
            if hot {
                fb.fill(r, NAVY);
            }
            let color = if hot { WHITE } else { BLACK };
            fb.label(Font::System, r.x + BAR_PAD, r.y + 1, &menu.title, color);
        }
    });
}

// --- Drop-down --------------------------------------------------------------------------

const ITEM_H: i32 = 18;
const SEPARATOR_H: i32 = 8;
const CHECK_W: i32 = 18;

/// An open drop-down or pop-up list.
pub struct Popup {
    pub items: Vec<MenuItem>,
    pub rect: Rect,
    pub hover: Option<usize>,
}

impl Popup {
    /// Opens at (`x`, `y`), shifted as needed to stay on screen.
    pub fn new(items: Vec<MenuItem>, x: i32, y: i32) -> Self {
        let label = items.iter().map(|i| width(&i.label)).max().unwrap_or(0);
        let key = items.iter().map(|i| width(i.shortcut)).max().unwrap_or(0);
        let w = CHECK_W + label + if key > 0 { 20 + key } else { 0 } + 14;
        let h = items.iter().map(item_h).sum::<i32>() + 2;
        let x = x.min(SCREEN.w - w).max(0);
        let y = y.min(SCREEN.h - h).max(0);
        Self { items, rect: Rect::new(x, y, w, h), hover: None }
    }

    pub fn item_rects(&self) -> Vec<Rect> {
        let mut y = self.rect.y + 1;
        self.items
            .iter()
            .map(|i| {
                let r = Rect::new(self.rect.x + 1, y, self.rect.w - 2, item_h(i));
                y += r.h;
                r
            })
            .collect()
    }

    /// Item under the mouse, ignoring separators.
    pub fn item_at(&self, x: i32, y: i32) -> Option<usize> {
        let hit = self.item_rects().iter().position(|r| r.contains(x, y))?;
        (!self.items[hit].separator).then_some(hit)
    }

    /// Moves the highlight by `step`, wrapping and skipping separators.
    pub fn move_hover(&mut self, step: i32) {
        let n = self.items.len() as i32;
        if self.items.iter().all(|i| i.separator) {
            return;
        }
        let mut at = self.hover.map_or(if step > 0 { -1 } else { n }, |h| h as i32);
        loop {
            at = (at + step).rem_euclid(n);
            if !self.items[at as usize].separator {
                self.hover = Some(at as usize);
                return;
            }
        }
    }

    pub fn by_mnemonic(&self, c: char) -> Option<usize> {
        let c = c.to_ascii_lowercase();
        self.items.iter().position(|i| !i.separator && mnemonic(&i.label) == Some(c))
    }

    pub fn draw(&self, fb: &mut FrameBuffer) {
        let r = self.rect;
        fb.fill(r, WHITE);
        fb.frame(r, BLACK);
        for (i, (item, ir)) in self.items.iter().zip(self.item_rects()).enumerate() {
            if item.separator {
                fb.hline(ir.x, ir.y + SEPARATOR_H / 2 - 1, ir.w, BLACK);
                continue;
            }
            let hot = self.hover == Some(i);
            if hot {
                fb.fill(ir, NAVY);
            }
            let color = match (item.enabled, hot) {
                (true, true) => WHITE,
                (true, false) => BLACK,
                (false, true) => FACE,
                (false, false) => SHADOW,
            };
            if item.checked {
                let check = ["       X", "      XX", "X    XX", "XX  XX", " XXXX", "  XX"];
                fb.art(&check, ir.x + 5, ir.y + 6, |c| (c == b'X').then_some(color));
            }
            fb.label(Font::System, ir.x + CHECK_W, ir.y + 1, &item.label, color);
            let kx = ir.right() - 10 - width(item.shortcut);
            fb.text(Font::System, kx, ir.y + 1, item.shortcut, color);
        }
    }
}

fn item_h(item: &MenuItem) -> i32 {
    if item.separator { SEPARATOR_H } else { ITEM_H }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts() {
        let menus = [Menu::new(
            "&File",
            vec![
                MenuItem::new(1, "&Save").key("Ctrl+S"),
                MenuItem::new(2, "Cu&t").key("Ctrl+X").enabled(false),
                MenuItem::new(3, "&Delete").key("Del"),
                MenuItem::new(4, "&Plain"),
            ],
        )];
        let ctrl = Mods { ctrl: true, ..Mods::NONE };
        assert_eq!(find_shortcut(&menus, Key::S, ctrl), Some(1));
        assert_eq!(find_shortcut(&menus, Key::S, Mods::NONE), None);
        assert_eq!(find_shortcut(&menus, Key::X, ctrl), None);
        assert_eq!(find_shortcut(&menus, Key::Delete, Mods::NONE), Some(3));
        assert_eq!(mnemonic("E&xit"), Some('x'));
    }

    #[test]
    fn popup_navigation_and_placement() {
        let items = vec![MenuItem::new(1, "&A"), MenuItem::separator(), MenuItem::new(2, "&B")];
        let mut p = Popup::new(items, 9999, 9999);
        assert_eq!((p.rect.right(), p.rect.bottom()), (640, 480));
        p.move_hover(1);
        p.move_hover(1);
        assert_eq!(p.hover, Some(2));
        p.move_hover(1);
        assert_eq!(p.hover, Some(0));
        assert_eq!(p.by_mnemonic('B'), Some(2));
        let sep = p.item_rects()[1];
        assert_eq!(p.item_at(sep.x, sep.y), None);
        let mut empty = Popup::new(vec![], 0, 0);
        empty.move_hover(1);
        assert_eq!(empty.hover, None);
    }
}
