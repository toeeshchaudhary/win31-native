//! Our own DOS: a PC with its BIOS, MS-DOS compatible services and a command interpreter, all
//! in this program. It runs real-mode DOS programs without any file from Microsoft and without
//! the Rust-DOS core.
//!
//! The processor and the chips are emulated (`cpu`, `bus`, `video`). BIOS and DOS are not
//! machine code: their entry points hold an invalid instruction, the trap, which calls the
//! functions in `bios`, `kernel` and `shell`.

mod audio;
mod bios;
mod blaster;
mod bus;
mod cpu;
mod disk;
mod dma;
mod files;
mod fm;
mod glyphs;
mod kernel;
mod memory;
mod process;
mod shell;
mod video;

use minifb::Key;

use crate::ctx::RealProgram;
use crate::fs::{self, FileSystem};
use crate::gfx::FrameBuffer;
use crate::runtime;
use crate::sound::Stream;
use bus::Bus;
use cpu::{Cpu, Event, IF};
use disk::{Disk, Drive};
use process::End;
use shell::Shell;

/// Trap numbers above those of interrupts that have their own meaning here.
const SHELL: u8 = 0xF0;
const XMS: u8 = 0xF1;
const OLD_CALL: u8 = 0xF2;

/// Offsets in segment F000h. Below them are the entry points of all interrupts, 8 bytes each.
const TIMER_ENTRY: u16 = 0x0900;
const MOUSE_ENTRY: u16 = 0x0920;
const XMS_ENTRY: u16 = 0x0940;
const OLD_ENTRY: u16 = 0x0950;
const FAR_RETURN: u16 = 0x0958;
const MEDIA: u16 = 0x0960;
const KEYBOARD_ENTRY: u16 = 0x0970;

/// Instructions per tick of the timer chip: 19 million per second.
const SPEED: u64 = 16;
const FRAME: u64 = bus::PIT_RATE / 60;

pub struct Machine {
    cpu: Cpu,
    bus: Bus,
    disk: Disk,
    picture: video::Picture,
    /// Instructions not yet turned into time.
    spent: u64,
    pub finished: bool,
    /// The program that the first shell started last.
    launched: Option<RealProgram>,
    /// What the running program needs that we do not have; the machine has stopped.
    failure: Option<&'static str>,

    // The BIOS and the mouse driver.
    key_extended: bool,
    wait_until: Option<u64>,
    mouse: bios::Mouse,
    saved_mouse: Option<bios::Mouse>,

    // DOS.
    files: Vec<Option<files::Open>>,
    last_handle: u16,
    searches: Vec<files::Search>,
    next_search: u16,
    /// The current program, its disk transfer area, drive, and the directory on each drive.
    psp: u16,
    dta: (u16, u16),
    drive: u8,
    directories: Vec<Vec<u8>>,
    waiting: Vec<process::Waiting>,
    shells: Vec<Shell>,
    exit_code: u16,
    error: u16,
    strategy: u16,
    verify: u8,
    check_break: u8,
    xms: memory::Xms,

    // The console.
    /// A line that is being typed, and one that is typed but not all read.
    editing: Option<Vec<u8>>,
    typed: Vec<u8>,
    /// Second half of a key without a character.
    second: Option<u8>,
    history: Vec<Vec<u8>>,
    recalled: usize,
}

impl Machine {
    fn new(drives: Vec<Drive>) -> Self {
        let mut m = Self {
            cpu: Cpu::new(),
            bus: Bus::new(),
            disk: Disk { drives },
            picture: video::Picture::default(),
            spent: 0,
            finished: false,
            launched: None,
            failure: None,
            key_extended: false,
            wait_until: None,
            mouse: bios::Mouse::default(),
            saved_mouse: None,
            files: Vec::new(),
            last_handle: 0,
            searches: Vec::new(),
            next_search: 0,
            psp: 0,
            dta: (0, 0),
            drive: 2,
            directories: vec![Vec::new(); 26],
            waiting: Vec::new(),
            shells: Vec::new(),
            exit_code: 0,
            error: 0,
            strategy: 0,
            verify: 0,
            check_break: 0,
            xms: memory::Xms::default(),
            editing: None,
            typed: Vec::new(),
            second: None,
            history: Vec::new(),
            recalled: 0,
        };
        m.init_entries();
        m.init_bios();
        m.init_memory();
        m.init_files();
        m.init_kernel();
        m
    }

    /// Writes the entry points to read-only memory and points the interrupt vectors to them.
    fn init_entries(&mut self) {
        const ROM: usize = 0xF_0000;
        let [trap, form] = cpu::TRAP;
        for n in 0..=255_u8 {
            let at = u16::from(n) * 8;
            let code = match n {
                0x00
                | 0x06
                | 0x10..=0x17
                | 0x19..=0x1B
                | 0x20..=0x21
                | 0x23
                | 0x27
                | 0x29
                | 0x2F
                | 0x33 => [trap, form, n, 0xCF],
                // These leave the flags on the stack.
                0x25 | 0x26 => [trap, form, n, 0xCB],
                _ => [0xCF; 4],
            };
            self.bus.ram[ROM + usize::from(at)..][..4].copy_from_slice(&code);
            if (0x0A..=0x0F).contains(&n) {
                // Devices that nobody handles: push ax; mov al,20h; out 20h,al; pop ax; iret
                let done = [0x50, 0xB0, 0x20, 0xE6, 0x20, 0x58, 0xCF];
                self.bus.ram[ROM + usize::from(at)..][..7].copy_from_slice(&done);
            }
            self.set_vector(n, 0xF000, at);
        }
        let mut write = |at: u16, code: &[u8]| {
            self.bus.ram[ROM + usize::from(at)..][..code.len()].copy_from_slice(code);
        };
        // trap; int 1Ch; push ax; mov al,20h; out 20h,al; pop ax; iret
        write(TIMER_ENTRY, &[trap, form, 8, 0xCD, 0x1C, 0x50, 0xB0, 0x20, 0xE6, 0x20, 0x58, 0xCF]);
        // pusha; push ds; push es; trap, which may call the program; pop es; pop ds; popa; iret
        write(MOUSE_ENTRY, &[0x60, 0x1E, 0x06, trap, form, 0x74, 0x07, 0x1F, 0x61, 0xCF]);
        // jmp over the nops; trap; retf
        write(XMS_ENTRY, &[0xEB, 3, 0x90, 0x90, 0x90, trap, form, XMS, 0xCB]);
        write(OLD_ENTRY, &[trap, form, OLD_CALL]);
        write(FAR_RETURN, &[0xCB]);
        write(MEDIA, &[0xF8]);
        // Programs may change or swallow the key in INT 15h.
        // push ax; in al,60h; mov ah,4Fh; stc; int 15h; jnc e; trap; jmp f;
        // e: mov al,20h; out 20h,al; f: pop ax; iret
        write(KEYBOARD_ENTRY, &[0x50, 0xE4, 0x60, 0xB4, 0x4F, 0xF9, 0xCD, 0x15, 0x73, 5]);
        write(KEYBOARD_ENTRY + 10, &[trap, form, 9, 0xEB, 4, 0xB0, 0x20, 0xE6, 0x20, 0x58, 0xCF]);
        self.set_vector(0x08, 0xF000, TIMER_ENTRY);
        self.set_vector(0x09, 0xF000, KEYBOARD_ENTRY);
        self.set_vector(0x74, 0xF000, MOUSE_ENTRY);
        // CALL 5 leads to 0:C0h, where a jump is instead of two vectors.
        self.bus.write8(0xC0, 0xEA);
        self.bus.write16(0xC1, OLD_ENTRY);
        self.bus.write16(0xC3, 0xF000);
    }

    fn vector(&mut self, n: u8) -> (u16, u16) {
        let v = self.bus.read32(u32::from(n) * 4);
        ((v >> 16) as u16, v as u16)
    }

    fn set_vector(&mut self, n: u8, segment: u16, offset: u16) {
        self.bus.write32(u32::from(n) * 4, u32::from(segment) << 16 | u32::from(offset));
    }

    fn address(&self, (segment, offset): (u16, u16)) -> u32 {
        u32::from(segment) * 16 + u32::from(offset)
    }

    /// The address that a segment and a general register form.
    fn at(&self, segment: usize, register: usize) -> u32 {
        self.address((self.cpu.s[segment], self.cpu.w(register)))
    }

    /// Lets the current trap run again after the next interrupt.
    fn wait(&mut self) {
        self.cpu.ip = self.cpu.ip.wrapping_sub(3) & 0xFFFF;
        self.cpu.flags |= IF;
        self.cpu.halted = true;
    }

    /// The pointer and the handler of a program go with it.
    fn mouse_off(&mut self) {
        self.mouse = bios::Mouse::default();
        self.reset_mouse();
    }

    fn trap(&mut self, n: u8) {
        self.adopt_state();
        self.serve(n);
        self.publish_state();
    }

    /// Does what the entry point `n` is for.
    fn serve(&mut self, n: u8) {
        match n {
            0x00 => self.crash("Divide overflow"),
            0x06 => self.crash("Invalid instruction"),
            0x08 => self.timer_tick(),
            0x09 => self.keyboard_interrupt(),
            0x10 => self.video_service(),
            0x11 => {
                let v = self.bus.read16(0x410);
                self.cpu.set_w(cpu::AX, v);
            }
            0x12 => self.cpu.set_w(cpu::AX, 640),
            0x13 => self.disk_service(),
            // No serial port and no printer: they never get ready.
            0x14 => self.cpu.set_w(cpu::AX, 0x8000),
            0x15 => self.system_service(),
            0x16 => self.keyboard_service(),
            0x17 => self.cpu.set_high(cpu::AX, 0x29),
            0x19 => self.finished = true,
            0x1A => self.clock_service(),
            0x1B => {
                self.put_key(0x2E03);
            }
            0x20 => self.end(0, End::Normal),
            0x21 => self.dos_service(),
            0x23 => self.end(0, End::Break),
            0x25 | 0x26 => {
                self.cpu.set_w(cpu::AX, 0x0207);
                self.cpu.set_flag(cpu::CF, true);
            }
            0x27 => {
                let size = u32::from(self.cpu.w(cpu::DX)).div_ceil(16) as u16;
                let _ = self.resize(self.psp, size.max(6));
                self.end(0, End::Resident);
            }
            0x29 => self.console(self.cpu.low(cpu::AX)),
            0x2F => self.multiplex(),
            0x33 => self.mouse_service(),
            0x74 => self.mouse_interrupt(),
            SHELL => self.shell_step(),
            XMS => self.xms_call(),
            OLD_CALL => self.old_call(),
            _ => {}
        }
    }

    /// Ends a program that made a mistake.
    fn crash(&mut self, what: &str) {
        self.say(&format!("\n{what}\n"));
        self.end(255, End::Error);
    }

    /// Runs the machine for a number of ticks of the timer chip.
    fn run(&mut self, ticks: u64) {
        let end = self.bus.now + ticks;
        while self.bus.now < end && !self.finished {
            if self.cpu.accepts_interrupts()
                && let Some(n) = self.bus.take_interrupt()
            {
                self.cpu.interrupt(&mut self.bus, n);
            }
            if self.cpu.halted {
                self.bus.advance(16);
                continue;
            }
            let start = self.cpu.count;
            for _ in 0..SPEED {
                match self.cpu.step(&mut self.bus) {
                    Event::None if self.cpu.halted => break,
                    Event::None => {}
                    Event::Trap(n) => {
                        self.trap(n);
                        break;
                    }
                    Event::Unsupported(what) => {
                        self.failure = Some(what);
                        self.finished = true;
                        return;
                    }
                }
                if self.bus.interrupt_waits() && self.cpu.accepts_interrupts() {
                    break;
                }
            }
            self.spent += self.cpu.count.wrapping_sub(start);
            self.bus.advance(self.spent / SPEED);
            self.spent %= SPEED;
        }
    }
}

/// A running DOS, as the main loop sees it.
pub struct Dos {
    machine: Box<Machine>,
    /// The mouse on our screen, and its buttons.
    at: Option<(i32, i32)>,
    buttons: u16,
    clicked: u16,
    sound: Stream,
}

impl Dos {
    /// Starts a program or, without one, the prompt.
    pub fn start(files: &FileSystem, program: Option<&RealProgram>) -> Result<Self, String> {
        let mut drives = Vec::new();
        for p in files.partitions() {
            drives.push(Drive {
                letter: p.letter as u8,
                root: runtime::host_dir(files, p.letter)?,
                label: p.label.clone(),
                capacity: p.capacity,
            });
        }
        let lines = match program {
            Some(program) => start_lines(files, program)?,
            None => Vec::new(),
        };
        let mut variables = vec![
            ("COMSPEC", "C:\\COMMAND.COM"),
            ("PATH", "C:\\;C:\\DOS;C:\\WINDOWS"),
            ("PROMPT", "$P$G"),
            ("BLASTER", blaster::SETTINGS),
        ];
        if let Some(dir) = ["C:\\TEMP", "C:\\WINDOWS\\TEMP"].into_iter().find(|d| files.is_dir(d)) {
            variables.push(("TEMP", dir));
        }
        let variables = variables.into_iter().map(|(n, v)| (n.into(), v.into())).collect();
        let mut machine = Box::new(Machine::new(drives));
        machine
            .start_shell(Shell::first(variables, lines))
            .map_err(|e| format!("DOS could not start (error {e})."))?;
        Ok(Self { machine, at: None, buttons: 0, clicked: 0, sound: Stream::new(audio::RATE) })
    }

    /// If a program cannot run here: which one, and what it needs.
    pub fn beyond(&self) -> Option<(RealProgram, &'static str)> {
        let program = self.machine.launched.clone().unwrap_or(RealProgram::new("The program"));
        self.machine.failure.map(|why| (program, why))
    }

    pub fn finished(&self) -> bool {
        self.machine.finished
    }

    /// Runs for a 60th of a second.
    pub fn run_frame(&mut self) {
        let m = &mut self.machine;
        if let Some((x, y)) = self.at {
            let (width, height) =
                runtime::shown_size(m.picture.width.max(1), m.picture.height.max(1));
            let place = |v: i32, size: usize| ((v.max(0) << 16) / size as i32).min(0xFFFF);
            m.move_mouse((place(x, width), place(y, height)), self.buttons | self.clicked);
        }
        self.clicked = 0;
        m.run(FRAME);
        self.sound.push(&m.bus.audio.out);
        m.bus.audio.out.clear();
    }

    pub fn draw(&mut self, fb: &mut FrameBuffer) {
        let m = &mut self.machine;
        let base = if m.bus.vga.mode == 7 { 0xB_0000 } else { 0xB_8000 };
        let flash = m.bus.now % bus::PIT_RATE < bus::PIT_RATE / 2;
        m.bus.vga.draw(&m.bus.ram[base..base + 0x8000], flash, &mut m.picture);
        m.draw_pointer();
        runtime::show(&m.picture.pixels, m.picture.width, m.picture.height, fb);
    }

    pub fn key_event(&mut self, down: bool, key: Key) {
        let Some((extended, code)) = scancode(key) else { return };
        let code = if down { code } else { code | 0x80 };
        if extended {
            self.machine.bus.key(&[0xE0, code]);
        } else {
            self.machine.bus.key(&[code]);
        }
    }

    pub fn mouse_event(&mut self, at: Option<(i32, i32)>, buttons: [bool; 3]) {
        self.buttons = (0..).zip(buttons).map(|(i, b)| u16::from(b) << i).sum();
        self.clicked |= self.buttons;
        self.at = at.or(self.at);
    }
}

/// The batch file that starts a program the way the desktop wants it.
fn start_lines(files: &FileSystem, program: &RealProgram) -> Result<Vec<String>, String> {
    let path = files.canonical(&program.path).map_err(|e| e.to_string())?;
    let real = files.resolve(&path).map_err(|e| e.to_string())?;
    if !real.is_file() {
        return Err(format!("{path}\n\nThe file was not found."));
    }
    let dir = match &program.dir {
        Some(dir) => files.canonical(dir).map_err(|e| e.to_string())?,
        None => fs::parent(&path),
    };
    if program.args.contains(char::is_control) {
        return Err(format!("{path}\n\nThe command contains invalid characters."));
    }
    let short =
        |path: &str| short_path(files, path).ok_or(format!("{path}\n\nDOS cannot reach it."));
    let (path, dir) = (short(&path)?, short(&dir)?);
    let line = format!("CALL {path} {}", program.args).trim_end().replace('%', "%%");
    let drive = &dir[..2];
    Ok(["@ECHO OFF", drive, &format!("CD {}", dir.replace('%', "%%")), &line, "PAUSE", "EXIT"]
        .map(String::from)
        .into())
}

/// A path with 8.3 names.
fn short_path(files: &FileSystem, path: &str) -> Option<String> {
    let mut out = path.get(..2)?.to_string();
    let mut real = runtime::host_dir(files, path.chars().next()?).ok()?;
    for name in path.get(2..)?.split('\\').filter(|n| !n.is_empty()) {
        let entries = disk::list(&real).ok()?;
        let named = |e: &&disk::Entry| {
            e.path.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
        };
        let e = entries.iter().find(named)?;
        out += "\\";
        out += &disk::text(&e.name);
        real = e.path.clone();
    }
    Some(if out.len() == 2 { out + "\\" } else { out })
}

/// Whether the code follows an E0h byte, and the code.
fn scancode(key: Key) -> Option<(bool, u8)> {
    use Key::*;
    const ROWS: [(u8, &[Key]); 5] = [
        (0x01, &[Escape, Key1, Key2, Key3, Key4, Key5, Key6, Key7, Key8, Key9, Key0, Minus, Equal]),
        (0x0E, &[Backspace, Tab, Q, W, E, R, T, Y, U, I, O, P, LeftBracket, RightBracket, Enter]),
        (0x1D, &[LeftCtrl, A, S, D, F, G, H, J, K, L, Semicolon, Apostrophe, Backquote, LeftShift]),
        (0x2B, &[Backslash, Z, X, C, V, B, N, M, Comma, Period, Slash, RightShift, NumPadAsterisk]),
        (0x38, &[LeftAlt, Space, CapsLock, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, NumLock]),
    ];
    const LAST: (u8, &[Key]) = (
        0x46,
        &[
            ScrollLock,
            NumPad7,
            NumPad8,
            NumPad9,
            NumPadMinus,
            NumPad4,
            NumPad5,
            NumPad6,
            NumPadPlus,
            NumPad1,
            NumPad2,
            NumPad3,
            NumPad0,
            NumPadDot,
        ],
    );
    for (first, keys) in ROWS.into_iter().chain([LAST]) {
        if let Some(i) = keys.iter().position(|k| *k == key) {
            return Some((false, first + i as u8));
        }
    }
    let grey = |code| Some((true, code));
    match key {
        F11 => Some((false, 0x57)),
        F12 => Some((false, 0x58)),
        NumPadEnter => grey(0x1C),
        RightCtrl => grey(0x1D),
        NumPadSlash => grey(0x35),
        RightAlt => grey(0x38),
        Home => grey(0x47),
        Up => grey(0x48),
        PageUp => grey(0x49),
        Left => grey(0x4B),
        Right => grey(0x4D),
        End => grey(0x4F),
        Down => grey(0x50),
        PageDown => grey(0x51),
        Insert => grey(0x52),
        Delete => grey(0x53),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
