//! A scrolling grid of captioned icons, as in program groups and Control Panel.

use minifb::Key;

use crate::gfx::{FrameBuffer, ICON_CELL_H, ICON_CELL_W, Rect, draw_captioned_icon};
use crate::ui::{MouseButton, SCROLLBAR, ScrollBar, UiEvent};

const TOP: i32 = 6;

pub struct IconGrid {
    pub selected: usize,
    bar: ScrollBar,
}

impl IconGrid {
    pub fn new() -> Self {
        let mut bar = ScrollBar::vertical();
        bar.line = 16;
        Self { selected: 0, bar }
    }

    fn columns(width: i32) -> i32 {
        (width / ICON_CELL_W).max(1)
    }

    fn rows(count: usize, columns: i32) -> i32 {
        (count as i32 + columns - 1) / columns
    }

    /// Updates the scroll range; returns the column count and whether a bar is needed.
    fn sync(&mut self, area: Rect, count: usize) -> (i32, bool) {
        let height = |cols| TOP + Self::rows(count, cols) * ICON_CELL_H;
        let mut cols = Self::columns(area.w);
        let scrolls = height(cols) > area.h;
        if scrolls {
            cols = Self::columns(area.w - SCROLLBAR);
        }
        self.bar.set_range(if scrolls { height(cols) - area.h } else { 0 }, area.h / 2);
        (cols, scrolls)
    }

    fn bar_rect(area: Rect) -> Rect {
        Rect::new(area.right() - SCROLLBAR + 1, area.y - 1, SCROLLBAR, area.h + 2)
    }

    fn cell(&self, area: Rect, cols: i32, index: usize) -> Rect {
        let (col, row) = (index as i32 % cols, index as i32 / cols);
        let y = area.y + TOP + row * ICON_CELL_H - self.bar.pos;
        Rect::new(area.x + col * ICON_CELL_W, y, ICON_CELL_W, ICON_CELL_H)
    }

    /// `items` are (caption, icon) pairs; the selection is highlighted if `focused`.
    pub fn draw(
        &mut self,
        fb: &mut FrameBuffer,
        area: Rect,
        items: &[(&str, &str)],
        focused: bool,
    ) {
        let (cols, scrolls) = self.sync(area, items.len());
        fb.clipped(area, |fb| {
            for (i, (caption, icon)) in items.iter().enumerate() {
                let c = self.cell(area, cols, i);
                let selected = focused && i == self.selected;
                draw_captioned_icon(fb, c.x, c.y, icon, caption, selected, None);
            }
            if scrolls {
                self.bar.draw(fb, Self::bar_rect(area));
            }
        });
    }

    /// Returns the index of an item that was double-clicked or had Enter pressed on it.
    pub fn event(&mut self, ev: &UiEvent, area: Rect, count: usize) -> Option<usize> {
        let (cols, scrolls) = self.sync(area, count);
        if scrolls && self.bar.event(ev, Self::bar_rect(area)) {
            return None;
        }
        match *ev {
            UiEvent::MouseDown { x, y, button: MouseButton::Left, double, .. }
                if area.contains(x, y) =>
            {
                let hit = (0..count).find(|i| self.cell(area, cols, *i).contains(x, y))?;
                let again = self.selected == hit;
                self.selected = hit;
                return (double && again).then_some(hit);
            }
            UiEvent::Wheel { x, y, notches } if area.contains(x, y) => {
                self.bar.scroll(notches * 32);
            }
            UiEvent::Key { key, .. } if count > 0 => {
                let step = match key {
                    Key::Left => -1,
                    Key::Right => 1,
                    Key::Up => -cols,
                    Key::Down => cols,
                    Key::Enter => return Some(self.selected),
                    _ => return None,
                };
                let to = self.selected as i32 + step;
                if (0..count as i32).contains(&to) {
                    self.selected = to as usize;
                    let c = self.cell(area, cols, self.selected);
                    self.bar.scroll((c.y - area.y).min(0) + (c.bottom() - area.bottom()).max(0));
                }
            }
            _ => {}
        }
        None
    }
}
