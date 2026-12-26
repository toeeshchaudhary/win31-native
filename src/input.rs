//! Turns minifb's window state into desktop input events.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use minifb::{HasWindowHandle, InputCallback, Key, MouseMode, Window};

use crate::ui::{Mods, MouseButton};
use crate::view::Viewport;
use crate::wm::Input;

const REPEAT_DELAY: Duration = Duration::from_millis(400);
const REPEAT_RATE: Duration = Duration::from_millis(33);

enum Raw {
    Key(Key, bool),
    Char(char),
}

/// Records keyboard activity in order; characters follow the user's keyboard layout.
struct Recorder(Rc<RefCell<Vec<Raw>>>);

impl InputCallback for Recorder {
    fn add_char(&mut self, code: u32) {
        if let Some(c) = char::from_u32(code).filter(|c| !c.is_control()) {
            self.0.borrow_mut().push(Raw::Char(c));
        }
    }

    fn set_key_state(&mut self, key: Key, down: bool) {
        self.0.borrow_mut().push(Raw::Key(key, down));
    }
}

/// The most recently pressed key and what repeating it should produce.
struct Repeat {
    key: Key,
    char: Option<char>,
    due: Instant,
}

/// A key for a real program, which gets every press and release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RealKey {
    pub down: bool,
    pub key: Key,
    /// What it typed, if anything.
    pub char: Option<char>,
    pub mods: Mods,
}

/// Everything a real program needs to know since the last poll.
#[derive(Default)]
pub struct RealInput {
    pub keys: Vec<RealKey>,
    /// Ctrl+Alt+Q was pressed: back to the desktop.
    pub exit: bool,
    /// None while outside the window.
    pub mouse: Option<(i32, i32)>,
    /// Left, right, middle.
    pub buttons: [bool; 3],
    pub wheel: i32,
}

pub struct InputState {
    raw: Rc<RefCell<Vec<Raw>>>,
    held: Vec<Key>,
    repeat: Option<Repeat>,
    mouse: Option<(i32, i32)>,
    buttons: [bool; 2],
    /// Left, right, middle buttons that were down when a real program started. The click
    /// belonged to the desktop, so they do not count until released.
    stale: [bool; 3],
    wheel: f32,
    /// Raw scroll distance per wheel notch; the sign differs between display backends.
    notch: f32,
}

impl InputState {
    pub fn new(window: &mut Window) -> Self {
        let raw = Rc::new(RefCell::new(Vec::new()));
        window.set_input_callback(Box::new(Recorder(raw.clone())));
        let wayland = window
            .window_handle()
            .is_ok_and(|h| format!("{:?}", h.as_raw()).starts_with("Wayland"));
        Self {
            raw,
            held: Vec::new(),
            repeat: None,
            mouse: None,
            buttons: [false; 2],
            stale: [false; 3],
            wheel: 0.0,
            notch: if wayland { 10.0 } else { -1.0 },
        }
    }

    /// Whether the mouse is over the window.
    pub fn mouse_inside(&self) -> bool {
        self.mouse.is_some()
    }

    fn mods(&self) -> Mods {
        let down = |a, b| self.held.contains(&a) || self.held.contains(&b);
        Mods {
            shift: down(Key::LeftShift, Key::RightShift),
            ctrl: down(Key::LeftCtrl, Key::RightCtrl),
            // Right Alt is AltGr on many layouts and must not block characters.
            alt: self.held.contains(&Key::LeftAlt),
        }
    }

    /// Collects everything that happened since the last call.
    pub fn poll(&mut self, window: &Window, view: &Viewport, now: Instant) -> Vec<Input> {
        let mut out = Vec::new();
        self.keyboard(now, &mut out);
        if !window.is_active() {
            self.held.clear();
            self.repeat = None;
        }
        self.mouse(window, view, &mut out);
        out
    }

    /// Forgets what is under way, for switching between the desktop and a real program. Keys
    /// still held stay known, so their repeats and releases do not look like new presses.
    pub fn reset(&mut self) {
        self.raw.borrow_mut().clear();
        self.repeat = None;
        self.buttons = [false; 2];
        self.stale = [true; 3];
        self.wheel = 0.0;
    }

    /// Like `poll`, but for a real program. It repeats keys by itself.
    pub fn poll_real(&mut self, window: &Window, view: &Viewport) -> RealInput {
        let mut out = RealInput::default();
        self.real_keyboard(&mut out);
        if !window.is_active() {
            // Their releases go to another window.
            for key in std::mem::take(&mut self.held) {
                out.keys.push(RealKey { down: false, key, char: None, mods: Mods::NONE });
            }
        }
        let native =
            [minifb::MouseButton::Left, minifb::MouseButton::Right, minifb::MouseButton::Middle];
        for (i, button) in native.into_iter().enumerate() {
            let down = window.get_mouse_down(button);
            self.stale[i] &= down;
            out.buttons[i] = down && !self.stale[i];
        }
        let mode = if out.buttons.contains(&true) { MouseMode::Clamp } else { MouseMode::Discard };
        out.mouse = window.get_unscaled_mouse_pos(mode).map(|(x, y)| view.to_logical(x, y));
        self.mouse = out.mouse;
        out.wheel = self.notches(window);
        out
    }

    fn real_keyboard(&mut self, out: &mut RealInput) {
        let raw = std::mem::take(&mut *self.raw.borrow_mut());
        let mut raw = raw.into_iter().peekable();
        let mut typed = None;
        while let Some(event) = raw.next() {
            match event {
                // Belongs to the key that follows (Wayland).
                Raw::Char(c) => typed = Some(c),
                Raw::Key(key, down) => {
                    let repeated = down && self.held.contains(&key);
                    self.held.retain(|k| *k != key);
                    if down {
                        self.held.push(key);
                    }
                    // Or to the key before it (X11).
                    let mut char = typed.take().filter(|_| down);
                    if down
                        && char.is_none()
                        && let Some(Raw::Char(c)) = raw.next_if(|r| matches!(r, Raw::Char(_)))
                    {
                        char = Some(c);
                    }
                    let mods = self.mods();
                    let alt = mods.alt || self.held.contains(&Key::RightAlt);
                    if down && key == Key::Q && mods.ctrl && alt {
                        out.exit |= !repeated;
                    } else if !repeated {
                        out.keys.push(RealKey { down, key, char, mods });
                    }
                }
            }
        }
    }

    fn keyboard(&mut self, now: Instant, out: &mut Vec<Input>) {
        let raw = std::mem::take(&mut *self.raw.borrow_mut());
        let mut typed = None;
        let mut native_repeat = false;
        for event in raw {
            match event {
                Raw::Key(key, true) if self.held.contains(&key) => {
                    // X11 repeats keys by itself; the character that follows is a repeat too.
                    native_repeat = true;
                }
                Raw::Key(key, true) => {
                    native_repeat = false;
                    self.held.push(key);
                    if is_modifier(key) {
                        continue;
                    }
                    out.push(Input::Key(plain_key(key), self.mods()));
                    self.repeat = Some(Repeat { key, char: typed.take(), due: now + REPEAT_DELAY });
                }
                Raw::Key(key, false) => {
                    self.held.retain(|k| *k != key);
                    self.repeat.take_if(|r| r.key == key);
                }
                Raw::Char(_) if std::mem::take(&mut native_repeat) => {}
                Raw::Char(c) => {
                    let mods = self.mods();
                    if mods.ctrl || mods.alt {
                        continue;
                    }
                    // Wayland reports a character before its key, X11 after. Always deliver it
                    // first: a key that opens a dialog must not also type into it.
                    match &mut self.repeat {
                        Some(r) if r.char.is_none() && r.due == now + REPEAT_DELAY => {
                            r.char = Some(c);
                            let at = out.len().saturating_sub(1);
                            out.insert(at, Input::Char(c));
                        }
                        _ => {
                            typed = Some(c);
                            out.push(Input::Char(c));
                        }
                    }
                }
            }
        }
        let mods = self.mods();
        if let Some(r) = &mut self.repeat
            && now >= r.due
        {
            r.due = now + REPEAT_RATE;
            if let Some(c) = r.char
                && !mods.ctrl
                && !mods.alt
            {
                out.push(Input::Char(c));
            }
            out.push(Input::Key(plain_key(r.key), mods));
        }
    }

    fn mouse(&mut self, window: &Window, view: &Viewport, out: &mut Vec<Input>) {
        // Follow the mouse outside the window while a button is held.
        let mode = if self.buttons[0] { MouseMode::Clamp } else { MouseMode::Discard };
        let pos = window.get_unscaled_mouse_pos(mode).map(|(x, y)| view.to_logical(x, y));
        if let Some((x, y)) = pos
            && pos != self.mouse
        {
            out.push(Input::MouseMove(x, y));
        }
        self.mouse = pos;

        let sides = [
            (MouseButton::Left, minifb::MouseButton::Left),
            (MouseButton::Right, minifb::MouseButton::Right),
        ];
        for (i, (button, native)) in sides.into_iter().enumerate() {
            let down = window.get_mouse_down(native);
            if down != self.buttons[i] {
                self.buttons[i] = down;
                let mods = self.mods();
                out.push(if down {
                    Input::MouseDown(button, mods)
                } else {
                    Input::MouseUp(button)
                });
            }
        }

        match self.notches(window) {
            0 => {}
            notches => out.push(Input::Wheel(notches)),
        }
    }

    /// Whole wheel notches scrolled since the last call.
    fn notches(&mut self, window: &Window) -> i32 {
        let Some((_, dy)) = window.get_scroll_wheel() else { return 0 };
        self.wheel += dy / self.notch;
        let notches = self.wheel.trunc();
        self.wheel -= notches;
        notches as i32
    }
}

fn is_modifier(key: Key) -> bool {
    use Key::*;
    matches!(
        key,
        LeftShift
            | RightShift
            | LeftCtrl
            | RightCtrl
            | LeftAlt
            | RightAlt
            | LeftSuper
            | RightSuper
            | CapsLock
            | NumLock
            | ScrollLock
    )
}

/// Apps need not care which Enter was pressed.
fn plain_key(key: Key) -> Key {
    if key == Key::NumPadEnter { Key::Enter } else { key }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> InputState {
        InputState {
            raw: Rc::default(),
            held: Vec::new(),
            repeat: None,
            mouse: None,
            buttons: [false; 2],
            stale: [false; 3],
            wheel: 0.0,
            notch: 1.0,
        }
    }

    fn feed(s: &mut InputState, now: Instant, raw: Vec<Raw>) -> String {
        *s.raw.borrow_mut() = raw;
        let mut out = Vec::new();
        s.keyboard(now, &mut out);
        let show = |i: &Input| match i {
            Input::Key(k, m) => format!("{}{k:?} ", if m.ctrl { "^" } else { "" }),
            Input::Char(c) => format!("'{c}' "),
            _ => unreachable!(),
        };
        out.iter().map(show).collect()
    }

    #[test]
    fn both_backends_give_the_same_events() {
        use Raw::{Char, Key as K};
        let now = Instant::now();
        let x11 = vec![K(Key::A, true), Char('a'), K(Key::F1, true), K(Key::B, true), Char('b')];
        assert_eq!(feed(&mut state(), now, x11), "'a' A F1 'b' B ");
        let wayland = vec![Char('a'), K(Key::A, true), Char('b'), K(Key::B, true)];
        assert_eq!(feed(&mut state(), now, wayland), "'a' A 'b' B ");
        let ctrl = vec![K(Key::LeftCtrl, true), Char('s'), K(Key::S, true)];
        assert_eq!(feed(&mut state(), now, ctrl), "^S ");
    }

    #[test]
    fn real_programs_get_every_key_once() {
        use Raw::{Char, Key as K};
        let feed = |s: &mut InputState, raw: Vec<Raw>| {
            *s.raw.borrow_mut() = raw;
            let mut out = RealInput::default();
            s.real_keyboard(&mut out);
            let show = |k: &RealKey| {
                let char = k.char.map_or(String::new(), |c| format!("'{c}'"));
                format!("{}{:?}{char} ", if k.down { "+" } else { "-" }, k.key)
            };
            (out.keys.iter().map(show).collect::<String>(), out.exit)
        };
        let up = |k| K(k, false);
        let x11 = vec![K(Key::A, true), Char('a'), K(Key::A, true), Char('a'), up(Key::A)];
        assert_eq!(feed(&mut state(), x11), ("+A'a' -A ".into(), false));
        let wayland = vec![Char('a'), K(Key::A, true), Char('b'), K(Key::B, true), up(Key::A)];
        assert_eq!(feed(&mut state(), wayland), ("+A'a' +B'b' -A ".into(), false));

        let mut s = state();
        let keys = vec![K(Key::LeftCtrl, true), K(Key::LeftAlt, true), K(Key::Q, true)];
        assert_eq!(feed(&mut s, keys), ("+LeftCtrl +LeftAlt ".into(), true));
        // Back on the desktop, the keys still held do nothing.
        s.reset();
        *s.raw.borrow_mut() = vec![K(Key::Q, true), Char('q'), up(Key::Q)];
        let mut out = Vec::new();
        s.keyboard(Instant::now(), &mut out);
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn keys_repeat_once_per_interval() {
        use Raw::{Char, Key as K};
        let (mut s, now) = (state(), Instant::now());
        feed(&mut s, now, vec![K(Key::Z, true), Char('z')]);
        // X11's own repeats are ignored in favour of ours.
        let native = vec![K(Key::Z, true), Char('z')];
        assert_eq!(feed(&mut s, now + REPEAT_RATE, native), "");
        assert_eq!(feed(&mut s, now + REPEAT_DELAY, vec![]), "'z' Z ");
        assert_eq!(feed(&mut s, now + REPEAT_DELAY, vec![]), "");
        feed(&mut s, now + REPEAT_DELAY, vec![K(Key::Z, false)]);
        assert_eq!(feed(&mut s, now + REPEAT_DELAY * 9, vec![]), "");
    }
}
