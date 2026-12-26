//! Paintbrush: a bitmap editor.

mod bmp;
mod canvas;

use minifb::Key;

use crate::apps::App;
use crate::apps::document::{Act, Document, Next};
use crate::assets;
use crate::ctx::Ctx;
use crate::gfx::{CursorShape, Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::{MouseButton, SCROLLBAR, ScrollBar, UiEvent};
use canvas::{Canvas, Dab};

const NEW: u32 = 1;
const OPEN: u32 = 2;
const SAVE: u32 = 3;
const SAVE_AS: u32 = 4;
const EXIT: u32 = 5;
const UNDO: u32 = 10;
const CLEAR: u32 = 11;
const TOOLS: u32 = 20;
const PALETTE: u32 = 21;
const ABOUT: u32 = 30;

const MAX_FILE: u64 = 20 * 1024 * 1024;
const NEW_SIZE: (i32, i32) = (320, 200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Pencil,
    Brush,
    Eraser,
    Fill,
    Line,
    Picker,
    Rect,
    FilledRect,
    Ellipse,
    FilledEllipse,
}

/// Toolbox order, two per row, each with the column and row of its picture in
/// `pbrush_ctools`. The original had no pencil or picker, so those are drawn here.
const TOOLBOX: [(Tool, Option<(i32, i32)>); 10] = [
    (Tool::Pencil, None),
    (Tool::Brush, Some((1, 3))),
    (Tool::Eraser, Some((1, 2))),
    (Tool::Fill, Some((0, 3))),
    (Tool::Line, Some((1, 4))),
    (Tool::Picker, None),
    (Tool::Rect, Some((0, 5))),
    (Tool::FilledRect, Some((1, 5))),
    (Tool::Ellipse, Some((0, 7))),
    (Tool::FilledEllipse, Some((1, 7))),
];
const TOOL_W: i32 = 29;
const TOOL_H: i32 = 31;
const TOOLS_W: i32 = 2 * TOOL_W + 6;
const WIDTHS: i32 = 5;
const WIDTH_H: i32 = 13;

const PALETTE_H: i32 = 42;
const SWATCH_W: i32 = 22;
const COLORS: [u32; 16] = [
    0x000000, 0x808080, 0x800000, 0x808000, 0x008000, 0x008080, 0x000080, 0x800080, 0xFFFFFF,
    0xC0C0C0, 0xFF0000, 0xFFFF00, 0x00FF00, 0x00FFFF, 0x0000FF, 0xFF00FF,
];

const PENCIL: &[&str] = &[
    "............XX..",
    "...........XRRX.",
    "..........XYXRRX",
    ".........XYYYXRX",
    "........XYYYYYX.",
    ".......XYYYYYX..",
    "......XYYYYYX...",
    ".....XYYYYYX....",
    "....XYYYYYX.....",
    "...XWYYYYX......",
    "..XWWWYYX.......",
    "..XWWWWX........",
    ".XXWWXX.........",
    ".XXXX...........",
    ".XX.............",
];
const PICKER: &[&str] = &[
    "...........XXX..",
    "..........XXXXX.",
    ".........XXXXXX.",
    ".......X.XXXXXX.",
    "........XXXXXX..",
    ".......XXXXXX...",
    "......XCCXXX....",
    ".....XCCCX.X....",
    "....XCCCX.......",
    "...XCCCX........",
    "..XCCCX.........",
    ".XCCCX..........",
    ".XCCX...........",
    ".XXX............",
    "X...............",
];

/// A drawing action in progress, in picture coordinates.
struct Stroke {
    from: (i32, i32),
    last: (i32, i32),
    /// The picture as it was, which shapes are previewed on.
    before: Canvas,
    was_modified: bool,
}

struct Paint {
    doc: Document,
    modified: bool,
    canvas: Canvas,
    /// The picture before the last action, or after it once that was undone.
    undo: Option<Canvas>,
    tool: Tool,
    /// Line width, 1 to 5 pixels.
    width: i32,
    fg: u32,
    bg: u32,
    stroke: Option<Stroke>,
    hbar: ScrollBar,
    vbar: ScrollBar,
    mouse: (i32, i32),
    show_tools: bool,
    show_palette: bool,
}

pub fn launch(arg: &str, ctx: &mut Ctx) -> Box<dyn App> {
    let mut app = Paint {
        doc: Document::new("Paintbrush", "E:\\PICTURES\\UNTITLED.BMP"),
        modified: false,
        canvas: Canvas::new(NEW_SIZE.0, NEW_SIZE.1, WHITE),
        undo: None,
        tool: Tool::Brush,
        width: 2,
        fg: BLACK,
        bg: WHITE,
        stroke: None,
        hbar: ScrollBar::horizontal(),
        vbar: ScrollBar::vertical(),
        mouse: (-1, -1),
        show_tools: true,
        show_palette: true,
    };
    (app.hbar.line, app.vbar.line) = (16, 16);
    if !arg.is_empty() {
        app.open(arg, ctx);
    }
    Box::new(app)
}

/// Where everything is.
struct Layout {
    tools: Rect,
    palette: Rect,
    view: Rect,
    vbar: Rect,
    hbar: Rect,
}

impl Layout {
    fn tool(&self, i: usize) -> Rect {
        let (col, row) = ((i % 2) as i32, (i / 2) as i32);
        let (x, y) = (self.tools.x + 3 + col * TOOL_W, self.tools.y + 3 + row * TOOL_H);
        Rect::new(x, y, TOOL_W, TOOL_H)
    }

    fn width_box(&self) -> Rect {
        let y = self.tool(TOOLBOX.len() - 1).bottom() + 6;
        Rect::new(self.tools.x + 3, y, 2 * TOOL_W, WIDTHS * WIDTH_H + 4)
    }

    /// Row for a line width of `n` pixels.
    fn width_row(&self, n: i32) -> Rect {
        let b = self.width_box().inset(2);
        Rect::new(b.x, b.y + (n - 1) * WIDTH_H, b.w, WIDTH_H)
    }

    fn swatch(&self) -> Rect {
        Rect::new(self.palette.x + 6, self.palette.y + 5, 44, 32)
    }

    fn color(&self, i: usize) -> Rect {
        let (col, row) = ((i % 8) as i32, (i / 8) as i32);
        let x = self.swatch().right() + 8 + col * SWATCH_W;
        Rect::new(x, self.palette.y + 5 + row * 16, SWATCH_W, 16)
    }
}

impl Paint {
    fn layout(&self, r: Rect) -> Layout {
        let tools_w = if self.show_tools { TOOLS_W } else { 0 };
        let palette_h = if self.show_palette { PALETTE_H } else { 0 };
        let (x, h) = (r.x + tools_w, r.h - palette_h);
        let (vw, vh) = (r.w - tools_w - SCROLLBAR, h - SCROLLBAR);
        Layout {
            tools: Rect::new(r.x, r.y, tools_w, h),
            palette: Rect::new(r.x, r.y + h, r.w, palette_h),
            view: Rect::new(x, r.y, vw.max(0), vh.max(0)),
            vbar: Rect::new(x + vw, r.y - 1, SCROLLBAR + 1, vh + 2),
            hbar: Rect::new(x - 1, r.y + vh, vw + 2, SCROLLBAR),
        }
    }

    fn sync(&mut self, view: Rect) {
        self.hbar.set_range(self.canvas.w - view.w, view.w - 16);
        self.vbar.set_range(self.canvas.h - view.h, view.h - 16);
    }

    fn to_canvas(&self, view: Rect, x: i32, y: i32) -> (i32, i32) {
        (x - view.x + self.hbar.pos, y - view.y + self.vbar.pos)
    }

    fn open(&mut self, path: &str, ctx: &mut Ctx) {
        let result = ctx.fs.canonical(path).and_then(|path| {
            let size = ctx.fs.size(&path)?;
            Ok((path.clone(), if size > MAX_FILE { None } else { Some(ctx.fs.read(&path)?) }))
        });
        let (path, data) = match result {
            Ok(found) => found,
            Err(e) => return ctx.error("Paintbrush", e),
        };
        match data.map_or(Err("The file is too large."), |data| bmp::decode(&data)) {
            Ok(canvas) => {
                self.set_picture(canvas);
                self.doc.path = Some(path);
            }
            Err(e) => ctx.error("Paintbrush", format!("{path}\n\n{e}")),
        }
    }

    fn set_picture(&mut self, canvas: Canvas) {
        self.canvas = canvas;
        self.undo = None;
        self.stroke = None;
        self.modified = false;
        (self.hbar.pos, self.vbar.pos) = (0, 0);
    }

    fn act(&mut self, act: Act, ctx: &mut Ctx) {
        match act {
            Act::None => {}
            Act::New => self.set_picture(Canvas::new(NEW_SIZE.0, NEW_SIZE.1, WHITE)),
            Act::Load(path) => self.open(&path, ctx),
            Act::Save(path) => match ctx.fs.write(&path, &bmp::encode(&self.canvas)) {
                Ok(()) => {
                    self.modified = false;
                    let next = self.doc.saved(path, ctx);
                    self.act(next, ctx);
                }
                Err(e) => {
                    self.doc.abandon();
                    ctx.error("Paintbrush", e);
                }
            },
        }
    }

    /// Remembers the picture for Undo before it is changed in one go.
    fn snapshot(&mut self) {
        self.undo = Some(self.canvas.clone());
        self.modified = true;
    }

    fn command(&mut self, id: u32, ctx: &mut Ctx) {
        if self.stroke.is_some() {
            self.cancel_stroke();
            if id == UNDO {
                return;
            }
        }
        let act = match id {
            NEW => self.doc.leave(Next::New, self.modified, ctx),
            OPEN => self.doc.leave(Next::Open, self.modified, ctx),
            SAVE => self.doc.save(ctx),
            SAVE_AS => {
                self.doc.save_as(ctx);
                Act::None
            }
            _ => Act::None,
        };
        self.act(act, ctx);
        match id {
            EXIT => ctx.request_close(),
            UNDO => {
                if let Some(other) = &mut self.undo {
                    std::mem::swap(other, &mut self.canvas);
                    self.modified = true;
                }
            }
            CLEAR => {
                self.snapshot();
                self.canvas.pixels.fill(self.bg);
            }
            TOOLS => self.show_tools = !self.show_tools,
            PALETTE => self.show_palette = !self.show_palette,
            ABOUT => ctx.launch("about", ""),
            _ => {}
        }
    }

    /// Starts drawing at a point of the picture.
    fn begin(&mut self, at: (i32, i32)) {
        match self.tool {
            Tool::Picker => {
                self.fg = self.canvas.get(at.0, at.1).unwrap_or(self.fg);
            }
            Tool::Fill => {
                if self.canvas.get(at.0, at.1) != Some(self.fg) {
                    self.snapshot();
                    self.canvas.fill(at.0, at.1, self.fg);
                }
            }
            _ => {
                let (before, was_modified) = (self.canvas.clone(), self.modified);
                self.stroke = Some(Stroke { from: at, last: at, before, was_modified });
                self.modified = true;
                self.draw_to(at);
            }
        }
    }

    /// Continues the stroke, or redraws the shape being dragged.
    fn draw_to(&mut self, to: (i32, i32)) {
        let Some(stroke) = &mut self.stroke else {
            return;
        };
        let (from, last) = (stroke.from, std::mem::replace(&mut stroke.last, to));
        let (canvas, w, fg) = (&mut self.canvas, self.width, self.fg);
        match self.tool {
            Tool::Pencil => return canvas.line(last, to, Dab::Square(1), fg),
            Tool::Brush => return canvas.line(last, to, Dab::Round(2 * w + 1), fg),
            Tool::Eraser => return canvas.line(last, to, Dab::Square(4 * w), self.bg),
            _ => canvas.pixels.copy_from_slice(&stroke.before.pixels),
        }
        match self.tool {
            Tool::Line => canvas.line(from, to, Dab::Round(w), fg),
            Tool::Rect => canvas.rectangle(from, to, Some(w), fg),
            Tool::FilledRect => canvas.rectangle(from, to, None, fg),
            Tool::Ellipse => canvas.ellipse(from, to, Some(w), fg),
            Tool::FilledEllipse => canvas.ellipse(from, to, None, fg),
            _ => {}
        }
    }

    fn cancel_stroke(&mut self) {
        if let Some(stroke) = self.stroke.take() {
            self.canvas = stroke.before;
            self.modified = stroke.was_modified;
        }
    }

    fn draw_tools(&self, fb: &mut FrameBuffer, l: &Layout) {
        fb.fill(l.tools, FACE);
        fb.vline(l.tools.right() - 1, l.tools.y, l.tools.h, BLACK);
        for (i, (tool, picture)) in TOOLBOX.iter().enumerate() {
            let b = l.tool(i);
            fb.fill(b, WHITE);
            match (picture, assets::image("pbrush_ctools")) {
                (Some((col, row)), Some(img)) => {
                    let src = Rect::new(col * TOOL_W, row * TOOL_H, TOOL_W, TOOL_H);
                    fb.image_part(img, src, b.x, b.y);
                }
                _ => {
                    let art = if *tool == Tool::Picker { PICKER } else { PENCIL };
                    fb.art(art, b.x + 7, b.y + 8, |c| match c {
                        b'X' => Some(BLACK),
                        b'Y' => Some(0xFFFF00),
                        b'R' => Some(0xFF00FF),
                        b'C' => Some(0x00FFFF),
                        b'W' => Some(0xC0C0C0),
                        _ => None,
                    });
                }
            }
            fb.frame(Rect::new(b.x, b.y, b.w + 1, b.h + 1), BLACK);
            if *tool == self.tool {
                fb.invert_frame(b.inset(1));
            }
        }
        let b = l.width_box();
        fb.fill(b, WHITE);
        fb.frame(b, BLACK);
        for n in 1..=WIDTHS {
            let row = l.width_row(n);
            let color = if n == self.width {
                fb.fill(row, NAVY);
                WHITE
            } else {
                BLACK
            };
            fb.fill(Rect::new(row.x + 8, row.y + (row.h - n) / 2, row.w - 16, n), color);
        }
    }

    fn draw_palette(&self, fb: &mut FrameBuffer, l: &Layout, view: Rect) {
        fb.fill(l.palette, FACE);
        fb.hline(l.palette.x, l.palette.y, l.palette.w, BLACK);
        let s = l.swatch();
        fb.fill(s, self.bg);
        fb.frame(s, BLACK);
        let inner = s.centered(24, 16);
        fb.fill(inner, self.fg);
        fb.frame(inner, BLACK);
        for (i, color) in COLORS.iter().enumerate() {
            let c = l.color(i);
            fb.fill(c, *color);
            fb.frame(Rect::new(c.x, c.y, c.w + 1, c.h + 1), BLACK);
        }
        let x = l.color(7).right() + 12;
        let size = format!("{} x {}", self.canvas.w, self.canvas.h);
        fb.text(Font::Sans, x, s.y + 2, &size, BLACK);
        let (cx, cy) = self.to_canvas(view, self.mouse.0, self.mouse.1);
        if view.contains(self.mouse.0, self.mouse.1) && self.canvas.get(cx, cy).is_some() {
            fb.text(Font::Sans, x, s.y + 17, &format!("{cx}, {cy}"), BLACK);
        }
    }

    fn mouse_down(&mut self, x: i32, y: i32, left: bool, l: &Layout) {
        if self.show_palette && l.palette.contains(x, y) {
            if let Some(i) = (0..COLORS.len()).find(|i| l.color(*i).contains(x, y)) {
                *(if left { &mut self.fg } else { &mut self.bg }) = COLORS[i];
            } else if l.swatch().contains(x, y) {
                std::mem::swap(&mut self.fg, &mut self.bg);
            }
        } else if !left {
            // A right click cancels the shape being drawn.
            self.cancel_stroke();
        } else if self.show_tools && l.tools.contains(x, y) {
            if let Some(i) = (0..TOOLBOX.len()).find(|i| l.tool(*i).contains(x, y)) {
                self.tool = TOOLBOX[i].0;
            }
            self.width =
                (1..=WIDTHS).find(|n| l.width_row(*n).contains(x, y)).unwrap_or(self.width);
        } else if l.view.contains(x, y) {
            let at = self.to_canvas(l.view, x, y);
            if self.canvas.get(at.0, at.1).is_some() {
                self.begin(at);
            }
        }
    }
}

impl App for Paint {
    fn title(&self) -> String {
        self.doc.title(self.modified)
    }

    fn icon(&self) -> &'static str {
        "pbrush"
    }

    fn menus(&self) -> Vec<Menu> {
        vec![
            Menu::new(
                "&File",
                vec![
                    MenuItem::new(NEW, "&New").key("Ctrl+N"),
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
                    MenuItem::new(UNDO, "&Undo").key("Ctrl+Z").enabled(self.undo.is_some()),
                    MenuItem::new(CLEAR, "&Clear"),
                ],
            ),
            Menu::new(
                "&View",
                vec![
                    MenuItem::new(TOOLS, "&Tools and Linesize").checked(self.show_tools),
                    MenuItem::new(PALETTE, "&Palette").checked(self.show_palette),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Paintbrush...")]),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        (520, 360)
    }

    fn min_size(&self) -> (i32, i32) {
        (330, 285)
    }

    fn cursor(&self, x: i32, y: i32, r: Rect) -> CursorShape {
        let view = self.layout(r).view;
        let (cx, cy) = self.to_canvas(view, x, y);
        if view.contains(x, y) && self.canvas.get(cx, cy).is_some() {
            CursorShape::Cross
        } else {
            CursorShape::Arrow
        }
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, _ctx: &mut Ctx) {
        let l = self.layout(r);
        self.sync(l.view);
        fb.fill(l.view, SHADOW);
        let origin = (l.view.x - self.hbar.pos, l.view.y - self.vbar.pos);
        let seen = Rect::new(origin.0, origin.1, self.canvas.w, self.canvas.h).intersect(l.view);
        for y in seen.y..seen.bottom() {
            let row = (y - origin.1) * self.canvas.w - origin.0;
            for x in seen.x..seen.right() {
                fb.pixel(x, y, self.canvas.pixels[(row + x) as usize]);
            }
        }
        self.vbar.draw(fb, l.vbar);
        self.hbar.draw(fb, l.hbar);
        fb.fill(Rect::new(l.vbar.x + 1, l.hbar.y + 1, SCROLLBAR, SCROLLBAR), FACE);
        if self.show_tools {
            self.draw_tools(fb, &l);
        }
        if self.show_palette {
            self.draw_palette(fb, &l, l.view);
        }
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        let l = self.layout(r);
        self.sync(l.view);
        if self.stroke.is_none() && (self.hbar.event(ev, l.hbar) || self.vbar.event(ev, l.vbar)) {
            return;
        }
        match *ev {
            UiEvent::Menu(id) => self.command(id, ctx),
            UiEvent::Dialog { tag, ref result } => {
                let act = self.doc.dialog(tag, result, ctx);
                self.act(act, ctx);
            }
            UiEvent::MouseDown { x, y, button, .. } => {
                self.mouse_down(x, y, button == MouseButton::Left, &l);
            }
            UiEvent::MouseMove { x, y, .. } => {
                self.mouse = (x, y);
                self.draw_to(self.to_canvas(l.view, x, y));
            }
            // Its position is not used: it is meaningless if a dialog ended the drag.
            UiEvent::MouseUp { button: MouseButton::Left, .. } => {
                if let Some(stroke) = self.stroke.take() {
                    self.undo = Some(stroke.before);
                }
            }
            UiEvent::Wheel { notches, .. } if self.stroke.is_none() => {
                self.vbar.scroll(notches * 32);
            }
            UiEvent::Key { key, .. } => match key {
                Key::Escape => self.cancel_stroke(),
                _ if self.stroke.is_some() => {}
                Key::Left => self.hbar.scroll(-16),
                Key::Right => self.hbar.scroll(16),
                Key::Up => self.vbar.scroll(-16),
                Key::Down => self.vbar.scroll(16),
                Key::PageUp => self.vbar.scroll(-self.vbar.page),
                Key::PageDown => self.vbar.scroll(self.vbar.page),
                _ => {}
            },
            _ => {}
        }
    }

    fn can_close(&mut self, ctx: &mut Ctx) -> bool {
        if self.modified {
            let act = self.doc.leave(Next::Close, true, ctx);
            self.act(act, ctx);
        }
        !self.modified
    }
}
