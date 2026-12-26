//! Stand-in window for programs that are not implemented yet.

use crate::apps::App;
use crate::ctx::Ctx;
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::ui::{ButtonGroup, UiEvent, draw_button};

struct Placeholder {
    name: String,
    icon: &'static str,
    arg: String,
    buttons: ButtonGroup,
}

pub fn create(name: &str, icon: &'static str, arg: &str) -> Box<dyn App> {
    let buttons = ButtonGroup::default();
    Box::new(Placeholder { name: name.into(), icon, arg: arg.into(), buttons })
}

fn ok_button(r: Rect) -> Rect {
    Rect::new(r.x + (r.w - 76) / 2, r.bottom() - 38, 76, 25)
}

impl App for Placeholder {
    fn title(&self) -> String {
        self.name.clone()
    }

    fn icon(&self) -> &'static str {
        self.icon
    }

    fn preferred_size(&self) -> (i32, i32) {
        (320, 130)
    }

    fn resizable(&self) -> bool {
        false
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        fb.icon(self.icon, r.x + 16, r.y + 16);
        let text = format!("{} is not installed in this build.", self.name);
        let (x, w) = (r.x + 62, r.w - 74);
        let mut y = r.y + 16;
        let mut lines = Font::System.wrap(&text, w);
        if !self.arg.is_empty() {
            let size = ctx.fs.size(&self.arg).map(|n| format!(" ({} bytes)", crate::fs::commas(n)));
            lines.push(Font::System.fit(&format!("{}{}", self.arg, size.unwrap_or_default()), w));
        }
        for line in lines {
            fb.text(Font::System, x, y, &line, BLACK);
            y += Font::System.height();
        }
        draw_button(fb, ok_button(r), "OK", self.buttons.is_down(0), ctx.active, true);
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        let enter =
            matches!(ev, UiEvent::Key { key: minifb::Key::Enter | minifb::Key::Escape, .. });
        if self.buttons.event(ev, &[(0, ok_button(r))]).is_some() || enter {
            ctx.close();
        }
    }
}
