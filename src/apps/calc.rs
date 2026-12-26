//! Calculator, standard and scientific views.

mod functions;
mod machine;

use std::time::{Duration, Instant};

use minifb::Key;

use crate::apps::App;
use crate::ctx::Ctx;
use crate::gfx::{Font, FrameBuffer, Rect, color::*};
use crate::menu::{Menu, MenuItem};
use crate::ui::{ButtonGroup, UiEvent, draw_button};
use functions::{Angle, FUNCTIONS, Function};
use machine::{Calculator, Input, Op};

const COPY: u32 = 1;
const PASTE: u32 = 2;
const STANDARD: u32 = 10;
const SCIENTIFIC: u32 = 11;
const ABOUT: u32 = 20;

const RED: u32 = 0xC00000;
const BLUE: u32 = 0x0000FF;

const MARGIN: i32 = 7;
const BUTTON: i32 = 36;
const PITCH_X: i32 = 42;
const PITCH_Y: i32 = 43;
/// Width added by the scientific view, on the left.
const EXTRA: i32 = 4 * PITCH_X;
/// Button ids of `FUNCTIONS` and of `ANGLES` start here.
const FUNCTION: u32 = 100;
const ANGLE: u32 = 200;
const ANGLES: [(&str, Angle); 3] =
    [("Deg", Angle::Degrees), ("Rad", Angle::Radians), ("Grad", Angle::Gradients)];
/// How long a button pressed from the keyboard stays down.
const FLASH: Duration = Duration::from_millis(120);

/// Column, row, width in columns, label, colour and meaning of each button.
const BUTTONS: &[(i32, i32, i32, &str, u32, Input)] = &[
    (1, 0, 2, "Back", RED, Input::Backspace),
    (3, 0, 1, "CE", RED, Input::ClearEntry),
    (4, 0, 2, "C", RED, Input::Clear),
    (0, 1, 1, "MC", RED, Input::MemClear),
    (1, 1, 1, "7", BLUE, Input::Digit(7)),
    (2, 1, 1, "8", BLUE, Input::Digit(8)),
    (3, 1, 1, "9", BLUE, Input::Digit(9)),
    (4, 1, 1, "/", RED, Input::Op(Op::Div)),
    (5, 1, 1, "sqrt", BLUE, Input::Sqrt),
    (0, 2, 1, "MR", RED, Input::MemRecall),
    (1, 2, 1, "4", BLUE, Input::Digit(4)),
    (2, 2, 1, "5", BLUE, Input::Digit(5)),
    (3, 2, 1, "6", BLUE, Input::Digit(6)),
    (4, 2, 1, "*", RED, Input::Op(Op::Mul)),
    (5, 2, 1, "%", BLUE, Input::Percent),
    (0, 3, 1, "MS", RED, Input::MemStore),
    (1, 3, 1, "1", BLUE, Input::Digit(1)),
    (2, 3, 1, "2", BLUE, Input::Digit(2)),
    (3, 3, 1, "3", BLUE, Input::Digit(3)),
    (4, 3, 1, "-", RED, Input::Op(Op::Sub)),
    (5, 3, 1, "1/x", BLUE, Input::Reciprocal),
    (0, 4, 1, "M+", RED, Input::MemAdd),
    (1, 4, 1, "0", BLUE, Input::Digit(0)),
    (2, 4, 1, "+/-", BLUE, Input::Negate),
    (3, 4, 1, ".", BLUE, Input::Point),
    (4, 4, 1, "+", RED, Input::Op(Op::Add)),
    (5, 4, 1, "=", RED, Input::Equals),
];

struct Calc {
    calc: Calculator,
    buttons: ButtonGroup,
    /// Button with the keyboard focus, an index into `BUTTONS`.
    focus: usize,
    flash: Option<(usize, Instant)>,
    scientific: bool,
    inverse: bool,
    hyperbolic: bool,
    angle: Angle,
}

pub fn launch(_arg: &str, _ctx: &mut Ctx) -> Box<dyn App> {
    let focus = BUTTONS.len() - 1;
    let calc = Calculator::default();
    Box::new(Calc {
        calc,
        buttons: ButtonGroup::default(),
        focus,
        flash: None,
        scientific: false,
        inverse: false,
        hyperbolic: false,
        angle: Angle::Degrees,
    })
}

fn display_rect(r: Rect) -> Rect {
    Rect::new(r.x + MARGIN, r.y + 8, r.w - 2 * MARGIN, 26)
}

fn cell(r: Rect, col: i32, row: i32, span: i32) -> Rect {
    let (x, y) = (r.x + MARGIN + col * PITCH_X, r.y + 44 + row * PITCH_Y);
    Rect::new(x, y, BUTTON + (span - 1) * PITCH_X, BUTTON)
}

fn button_rects(r: Rect) -> Vec<(u32, Rect)> {
    (0..).zip(BUTTONS).map(|(i, b)| (i, cell(r, b.0, b.1, b.2))).collect()
}

fn function_rects(r: Rect) -> Vec<(u32, Rect)> {
    let functions = (FUNCTION..).zip(FUNCTIONS).map(|(i, f)| (i, cell(r, f.0, f.1, 1)));
    let angle = |i| Rect::new(r.x + MARGIN + i * 54, r.y + 53, 52, 18);
    functions.chain((0..3).map(|i| (ANGLE + i as u32, angle(i)))).collect()
}

/// The button a typed character stands for, with the original's shortcuts.
fn char_input(c: char) -> Option<Input> {
    Some(match c.to_ascii_lowercase() {
        '0'..='9' => Input::Digit(c as u8 - b'0'),
        '.' | ',' => Input::Point,
        '+' => Input::Op(Op::Add),
        '-' => Input::Op(Op::Sub),
        '*' => Input::Op(Op::Mul),
        '/' => Input::Op(Op::Div),
        '=' => Input::Equals,
        '%' => Input::Percent,
        '@' | 'r' => Input::Sqrt,
        'c' => Input::Clear,
        _ => return None,
    })
}

impl Calc {
    /// The part of the window that looks the same in both views.
    fn standard_part(&self, r: Rect) -> Rect {
        let extra = if self.scientific { EXTRA } else { 0 };
        Rect::new(r.x + extra, r.y, r.w - extra, r.h)
    }

    fn all_rects(&self, r: Rect) -> Vec<(u32, Rect)> {
        let mut rects = button_rects(self.standard_part(r));
        if self.scientific {
            rects.extend(function_rects(r));
        }
        rects
    }

    fn function(&mut self, f: Function) {
        let (inverse, hyperbolic, angle) = (self.inverse, self.hyperbolic, self.angle);
        match f {
            Function::Inverse => return self.inverse = !inverse,
            Function::Hyperbolic => return self.hyperbolic = !hyperbolic,
            Function::Input(input) => return self.calc.press(input),
            Function::Power => {
                self.calc.press(Input::Op(if inverse { Op::Root } else { Op::Pow }));
            }
            _ => self.calc.apply(|x| f.value(x, inverse, hyperbolic, angle)),
        }
        (self.inverse, self.hyperbolic) = (false, false);
    }

    fn click(&mut self, id: u32) {
        if let Some((_, angle)) = id.checked_sub(ANGLE).and_then(|i| ANGLES.get(i as usize)) {
            self.angle = *angle;
        } else if let Some(f) = id.checked_sub(FUNCTION).and_then(|i| FUNCTIONS.get(i as usize)) {
            self.function(f.4);
        } else {
            self.focus = id as usize;
            self.calc.press(BUTTONS[self.focus].5);
        }
    }

    fn draw_functions(&self, fb: &mut FrameBuffer, r: Rect) {
        let font = Font::System;
        for (id, b) in function_rects(r) {
            if let Some((name, angle)) = id.checked_sub(ANGLE).and_then(|i| ANGLES.get(i as usize))
            {
                let dot = Rect::new(b.x, b.y + 4, 10, 10);
                fb.fill(dot, WHITE);
                fb.frame(dot, BLACK);
                if self.angle == *angle {
                    fb.fill(dot.inset(3), BLACK);
                }
                fb.text(font, b.x + 14, b.y + 1, name, BLACK);
                continue;
            }
            let (_, _, label, _, f) = FUNCTIONS[(id - FUNCTION) as usize];
            let on = match f {
                Function::Inverse => self.inverse,
                Function::Hyperbolic => self.hyperbolic,
                _ => false,
            };
            let down = on || self.buttons.is_down(id);
            draw_button(fb, b, "", down, false, true);
            let shift = i32::from(down);
            let depth = self.calc.depth();
            let label = if label == "(" && depth > 0 { format!("({depth}") } else { label.into() };
            fb.text_centered(font, b.offset(shift, shift), &label, NAVY);
        }
    }

    fn press_key(&mut self, input: Input, ctx: &Ctx) {
        self.calc.press(input);
        if let Some(i) = BUTTONS.iter().position(|b| b.5 == input) {
            self.flash = Some((i, ctx.now));
        }
    }

    /// Moves the focus to the nearest button in a direction.
    fn move_focus(&mut self, dx: i32, dy: i32) {
        let (col, row, span, ..) = BUTTONS[self.focus];
        let from = if dx > 0 { col + span - 1 } else { col };
        let (col, row) = (from + dx, row + dy);
        let hit =
            |b: &(i32, i32, i32, &str, u32, Input)| b.1 == row && (b.0..b.0 + b.2).contains(&col);
        self.focus = BUTTONS.iter().position(hit).unwrap_or(self.focus);
    }

    fn key(&mut self, key: Key, shift: bool, ctx: &Ctx) {
        let n = BUTTONS.len();
        match key {
            Key::Enter => self.press_key(Input::Equals, ctx),
            Key::Escape => self.press_key(Input::Clear, ctx),
            Key::Delete => self.press_key(Input::ClearEntry, ctx),
            Key::Backspace => self.press_key(Input::Backspace, ctx),
            Key::F9 => self.press_key(Input::Negate, ctx),
            Key::Space => self.press_key(BUTTONS[self.focus].5, ctx),
            Key::Tab => self.focus = (self.focus + if shift { n - 1 } else { 1 }) % n,
            Key::Left => self.move_focus(-1, 0),
            Key::Right => self.move_focus(1, 0),
            Key::Up => self.move_focus(0, -1),
            Key::Down => self.move_focus(0, 1),
            _ => {}
        }
    }
}

impl App for Calc {
    fn title(&self) -> String {
        "Calculator".into()
    }

    fn icon(&self) -> &'static str {
        "calc"
    }

    fn menus(&self) -> Vec<Menu> {
        vec![
            Menu::new(
                "&Edit",
                vec![
                    MenuItem::new(COPY, "&Copy").key("Ctrl+C").enabled(!self.calc.has_error()),
                    MenuItem::new(PASTE, "&Paste").key("Ctrl+V").enabled(!self.calc.has_error()),
                ],
            ),
            Menu::new(
                "&View",
                vec![
                    MenuItem::new(SCIENTIFIC, "&Scientific").checked(self.scientific),
                    MenuItem::new(STANDARD, "S&tandard").checked(!self.scientific),
                ],
            ),
            Menu::new("&Help", vec![MenuItem::new(ABOUT, "&About Calculator...")]),
        ]
    }

    fn preferred_size(&self) -> (i32, i32) {
        let extra = if self.scientific { EXTRA } else { 0 };
        (260 + extra, 44 + 4 * PITCH_Y + BUTTON + 9)
    }

    fn resizable(&self) -> bool {
        false
    }

    fn draw(&mut self, fb: &mut FrameBuffer, r: Rect, ctx: &mut Ctx) {
        let font = Font::System;
        fb.fill(r, FACE);
        let d = display_rect(r);
        fb.fill(d, WHITE);
        fb.bevel(d, false, 2);
        fb.frame(d.inset(1), BLACK);
        let text = self.calc.display();
        fb.text(font, d.right() - 7 - font.width(&text), d.y + 5, &text, BLACK);

        if self.scientific {
            self.draw_functions(fb, r);
        }
        let r = self.standard_part(r);
        let m = cell(r, 0, 0, 1).inset(4);
        fb.bevel(m, false, 2);
        if self.calc.has_memory() {
            fb.text_centered(font, m, "M", BLACK);
        }
        self.flash.take_if(|(_, at)| ctx.now.duration_since(*at) > FLASH);
        for (id, b) in button_rects(r) {
            let i = id as usize;
            let (_, _, _, label, color, _) = BUTTONS[i];
            let down = self.buttons.is_down(id) || self.flash.is_some_and(|f| f.0 == i);
            draw_button(fb, b, "", down, false, true);
            let shift = i32::from(down);
            fb.text_centered(font, b.offset(shift, shift), label, color);
            if ctx.active && self.focus == i {
                fb.dotted_frame(b.inset(4).offset(shift, shift), BLACK);
            }
        }
    }

    fn event(&mut self, ev: &UiEvent, r: Rect, ctx: &mut Ctx) {
        let rects = self.all_rects(r);
        if let Some(id) = self.buttons.event(ev, &rects) {
            self.click(id);
        }
        match *ev {
            UiEvent::Menu(COPY) => ctx.clipboard = self.calc.display(),
            UiEvent::Menu(PASTE) => {
                if !self.calc.paste(&ctx.clipboard) {
                    ctx.error("Calculator", "The Clipboard does not contain a number.");
                }
            }
            UiEvent::Menu(id @ (STANDARD | SCIENTIFIC)) => {
                self.scientific = id == SCIENTIFIC;
                ctx.fit_window();
            }
            UiEvent::Menu(ABOUT) => ctx.launch("about", ""),
            UiEvent::Char(c)
                if self.scientific
                    && let Some(f) = FUNCTIONS.iter().find(|f| f.3 == c.to_ascii_lowercase()) =>
            {
                self.function(f.4);
            }
            UiEvent::Char(c) => {
                if let Some(input) = char_input(c) {
                    self.press_key(input, ctx);
                }
            }
            UiEvent::Key { key, mods } if !mods.ctrl && !mods.alt => {
                self.key(key, mods.shift, ctx);
            }
            _ => {}
        }
    }
}
