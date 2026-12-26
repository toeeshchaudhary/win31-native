//! Clipboard Viewer: shows the text that was last cut or copied.

use minifb::Key;

use crate::apps::App;
use crate::ctx::{Buttons, Ctx, DialogResult};
use crate::editor::Editor;
use crate::gfx::{FrameBuffer, Rect};
use crate::menu::{Menu, MenuItem};
use crate::ui::UiEvent;

const EXIT: u32 = 1;
const DELETE: u32 = 2;
const ABOUT: u32 = 3;
const TAG_CLEAR: u32 = 1;

struct Viewer {
    /// Contents of the clipboard when `view` was made.
    text: String,
    view: Editor,
}

pub fn launch(_arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let text = ctx.clipboard.clone();
    Box::new(Viewer { view: Editor::new(&text), text })
}

impl App for Viewer {
    fn title(&self) -> String {
        "Clipboard Viewer".into()
    }

    fn icon(&self) -> &'static str {
        "clipbrd"
    }

    fn menus(&self) -> Vec<Menu> {
        vec![
            Menu::new("&File", vec![MenuItem::new(EXIT, "E&xit")]),
            Menu::new(
                "&Edit",
                vec![MenuItem::new(DELETE, "&Delete").key("Del").enabled(!self.text.is_empty())],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Clipboard Viewer...")]),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        (312, 196)
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        if ctx.clipboard != self.text {
            self.text.clone_from(&ctx.clipboard);
            self.view = Editor::new(&self.text);
        }
        self.view.draw(fb, r, false);
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        match ev {
            UiEvent::Menu(EXIT) => ctx.request_close(),
            UiEvent::Menu(DELETE) => {
                let text = "Clear the contents of the Clipboard?";
                ctx.ask(TAG_CLEAR, "Clear Clipboard", text, "question", Buttons::YesNo);
            }
            UiEvent::Menu(ABOUT) => ctx.launch("about", ""),
            UiEvent::Dialog { tag: TAG_CLEAR, result: DialogResult::Yes } => ctx.clipboard.clear(),
            // The text can be looked at but not changed.
            UiEvent::Key { key, .. } => {
                use Key::{Down, End, Home, Left, PageDown, PageUp, Right, Up};
                if matches!(key, Up | Down | Left | Right | PageUp | PageDown | Home | End) {
                    self.view.event(ev, r, &mut String::new());
                }
            }
            UiEvent::MouseDown { .. }
            | UiEvent::MouseMove { .. }
            | UiEvent::MouseUp { .. }
            | UiEvent::Wheel { .. }
            | UiEvent::Tick => self.view.event(ev, r, &mut String::new()),
            _ => {}
        }
    }
}
