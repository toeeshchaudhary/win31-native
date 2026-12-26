//! INT 21h, the services of DOS, and its smaller siblings.

use std::os::unix::fs::PermissionsExt;

use super::Machine;
use super::cpu::{AX, BX, CS, CX, DI, DS, DX, ES, SI};
use super::disk::{self, Entry, FILE_NOT_FOUND, INVALID_DRIVE};
use super::files::{Device, INVALID_HANDLE, Kind, NO_MORE_FILES};
use super::process::{End, Launch, PSP_ENVIRONMENT};
use super::shell::Shell;
use crate::datetime::DateTime;

const INVALID_FUNCTION: u16 = 1;
/// The version we claim to be.
const VERSION: u16 = 0x1606; // 6.22, minor number first

/// Segment of the tables that programs may look at.
const TABLES: u16 = 0x0080;
const SYSTEM_VARIABLES: u16 = 0x0026;
/// The swappable data area. Its second byte tells that DOS is busy, which it never is.
const DATA_AREA: u16 = 0x00FF;
const IN_DOS: u16 = DATA_AREA + 1;
const DATA_AREA_SIZE: u16 = 0x1A;
/// Where in it the current program's prefix is. Debuggers change it there.
const CURRENT: u16 = 0x10;
const COUNTRY: u16 = 0x0120;
const UPPER_CASE: u16 = 0x0150;
const COLLATING: u16 = 0x0200;
const NAME_CHARACTERS: u16 = 0x0310;
const DOUBLE_BYTES: u16 = 0x0330;

fn day_number(t: &DateTime) -> u8 {
    (t.days() + 4).rem_euclid(7) as u8
}

impl Machine {
    pub(super) fn init_kernel(&mut self) {
        let base = u32::from(TABLES) * 16;
        // The list of lists. The word before it is the first memory block.
        let list = base + u32::from(SYSTEM_VARIABLES);
        self.bus.write16(list - 2, super::memory::FIRST);
        for at in [0, 4, 8, 0x0C, 0x12, 0x16, 0x1A] {
            self.bus.write32(list + at, 0xFFFF_FFFF);
        }
        self.bus.write16(list + 0x10, 512);
        self.bus.write8(list + 0x20, 1);
        self.bus.write8(list + 0x21, 26);
        self.bus.write32(list + 0x22, 0xFFFF_FFFF);
        self.bus.write16(list + 0x26, 0x8004);
        self.bus.write_bytes(list + 0x2C, b"NUL     ");

        // The United States: date order, $, separators and so on.
        let country = b"\0\0$\0\0\0\0,\0.\0-\0:\0\0\x02\0\0\0\0\0,\0";
        self.bus.write_bytes(base + u32::from(COUNTRY), country);
        // The routine that turns characters to upper case; it leaves them alone.
        let unchanged = 0xF000_0000 | u32::from(super::FAR_RETURN);
        self.bus.write32(base + u32::from(COUNTRY) + 0x12, unchanged);
        self.bus.write16(base + u32::from(UPPER_CASE), 128);
        self.bus.write16(base + u32::from(COLLATING), 256);
        for c in 0..=255_u8 {
            let upper = self.upper(c);
            if c >= 128 {
                self.bus.write8(base + u32::from(UPPER_CASE) + 2 + u32::from(c - 128), upper);
            }
            self.bus.write8(base + u32::from(COLLATING) + 2 + u32::from(c), upper);
        }
        self.bus.write_bytes(
            base + u32::from(NAME_CHARACTERS),
            b"\x16\0\x01\0\xFF\0\0\x20\x02\x0E.\"/\\[]:|<>+=;,",
        );
    }

    /// Copies the current program to where programs look for it.
    pub(super) fn publish_state(&mut self) {
        let at = self.table(DATA_AREA);
        self.bus.write16(at + u32::from(CURRENT), self.psp);
        self.bus.write8(at + 0x16, self.drive);
    }

    /// And takes over what they made of it.
    pub(super) fn adopt_state(&mut self) {
        let at = self.table(DATA_AREA);
        self.psp = self.bus.read16(at + u32::from(CURRENT));
    }

    fn upper(&self, c: u8) -> u8 {
        let mut upper = disk::text(&[c]);
        upper = upper.to_uppercase();
        match super::glyphs::from_unicode(upper.chars().next().unwrap_or(' ')) {
            Some(u) if upper.chars().count() == 1 => u,
            _ => c,
        }
    }

    // --- The console ----------------------------------------------------------------------

    pub(super) fn console(&mut self, c: u8) {
        if c == b'\t' {
            loop {
                self.teletype(b' ', None);
                if self.cursor_column().is_multiple_of(8) {
                    break;
                }
            }
        } else {
            self.teletype(c, None);
        }
    }

    /// Whether Ctrl+C is waiting; if so, INT 23h is entered and the service runs again later.
    fn interrupted(&mut self) -> bool {
        if self.peek_key().is_none_or(|k| k as u8 != 3) {
            return false;
        }
        self.take_key();
        for c in b"^C\r\n" {
            self.console(*c);
        }
        (self.editing, self.second) = (None, None);
        self.typed.clear();
        self.cpu.ip = self.cpu.ip.wrapping_sub(3);
        self.cpu.interrupt(&mut self.bus, 0x23);
        true
    }

    fn standard_input_is_console(&mut self) -> bool {
        matches!(self.open_file(0), Ok(f) if matches!(f.kind, Kind::Device(Device::Console)))
    }

    /// The next character of standard input. None: the service was put off.
    fn read_char(&mut self, check: bool) -> Option<u8> {
        if !self.standard_input_is_console() {
            let data = self.read_handle(0, 1).ok().flatten().unwrap_or_default();
            return Some(data.first().copied().unwrap_or(0x1A));
        }
        if let Some(code) = self.second.take() {
            return Some(code);
        }
        if check && self.interrupted() {
            return None;
        }
        let Some(key) = self.take_key() else {
            self.wait();
            return None;
        };
        let (c, code) = (key as u8, (key >> 8) as u8);
        if code != 0 && (c == 0 || c == 0xE0 && code != 0xE0) {
            self.second = Some(code);
            return Some(0);
        }
        Some(c)
    }

    fn input_ready(&mut self) -> bool {
        !self.standard_input_is_console() || self.second.is_some() || self.peek_key().is_some()
    }

    /// Lets the user type a line of at most `max` characters. None while it is not finished.
    pub(super) fn edit_line(&mut self, max: usize) -> Option<Vec<u8>> {
        let mut line = self.editing.take().unwrap_or_default();
        while let Some(key) = self.peek_key() {
            if key as u8 == 3 {
                break;
            }
            self.take_key();
            let mut replace = None;
            match (key as u8, key >> 8) {
                (13, _) => {
                    if !line.is_empty() && self.history.last() != Some(&line) {
                        self.history.push(line.clone());
                    }
                    self.recalled = 0;
                    return Some(line);
                }
                (8, _) | (_, 0x4B) => {
                    if let Some(c) = line.pop() {
                        // Control characters are shown as two.
                        for _ in 0..if c < 32 { 2 } else { 1 } {
                            self.erase();
                        }
                    }
                }
                (27, _) => replace = Some(Vec::new()),
                (0 | 0xE0, code @ (0x48 | 0x50 | 0x3D)) => {
                    let n = self.history.len();
                    self.recalled = match code {
                        0x50 => self.recalled.saturating_sub(1),
                        _ => (self.recalled + 1).min(n),
                    };
                    replace =
                        Some(self.history.get(n - self.recalled).cloned().unwrap_or_default());
                }
                (0 | 0xE0 | 10, _) => {}
                (c, _) if line.len() < max => {
                    line.push(c);
                    self.show_typed(c);
                }
                _ => {}
            }
            if let Some(new) = replace {
                for c in std::mem::replace(&mut line, new[..new.len().min(max)].to_vec()) {
                    for _ in 0..if c < 32 { 2 } else { 1 } {
                        self.erase();
                    }
                }
                for c in line.clone() {
                    self.show_typed(c);
                }
            }
        }
        self.editing = Some(line);
        None
    }

    fn show_typed(&mut self, c: u8) {
        if c < 32 {
            self.teletype(b'^', None);
            self.teletype(c + 64, None);
        } else {
            self.teletype(c, None);
        }
    }

    fn erase(&mut self) {
        for c in [8, b' ', 8] {
            self.teletype(c, None);
        }
    }

    /// Reads from the console by lines. None: the service was put off.
    pub(super) fn read_console(&mut self, size: usize) -> Option<Vec<u8>> {
        if self.typed.is_empty() {
            let Some(mut line) = self.edit_line(255) else {
                if !self.interrupted() {
                    self.wait();
                }
                return None;
            };
            for c in b"\r\n" {
                self.console(*c);
            }
            if line.first() == Some(&0x1A) {
                return Some(Vec::new());
            }
            line.extend(b"\r\n");
            self.typed = line;
        }
        let rest = self.typed.split_off(size.min(self.typed.len()));
        Some(std::mem::replace(&mut self.typed, rest))
    }

    /// Function 0Ah. Returns whether it is finished.
    fn buffered_input(&mut self) -> bool {
        let at = self.at(DS, DX);
        let max = usize::from(self.bus.read8(at));
        let line = if self.standard_input_is_console() {
            let Some(line) = self.edit_line(max.saturating_sub(1)) else {
                if !self.interrupted() {
                    self.wait();
                }
                return false;
            };
            line
        } else {
            let mut line = Vec::new();
            while let Ok(Some(c)) = self.read_handle(0, 1) {
                match c.first() {
                    None | Some(13) => break,
                    Some(10) => {}
                    Some(c) if line.len() + 1 < max => line.push(*c),
                    _ => {}
                }
            }
            line
        };
        self.console(13);
        self.bus.write8(at + 1, line.len() as u8);
        self.bus.write_bytes(at + 2, &line);
        self.bus.write8(at + 2 + line.len() as u32, 13);
        true
    }

    // --- INT 21h --------------------------------------------------------------------------

    pub(super) fn string(&mut self, mut at: u32) -> Vec<u8> {
        let mut out = Vec::new();
        while out.len() < 512 {
            let c = self.bus.read8(at);
            if c == 0 {
                break;
            }
            out.push(c);
            at += 1;
        }
        out
    }

    fn print(&mut self, data: &[u8]) {
        let _ = self.write_handle(1, data);
    }

    pub(super) fn dos_service(&mut self) {
        self.save_call();
        let (ah, al) = (self.cpu.high(AX), self.cpu.low(AX));
        let dl = self.cpu.low(DX);
        match ah {
            0x00 => self.end(0, End::Normal),
            0x01 => {
                if let Some(c) = self.read_char(true) {
                    self.console(c);
                    self.cpu.set_low(AX, c);
                }
            }
            0x02 => {
                if !self.interrupted() {
                    self.print(&[dl]);
                    self.cpu.set_low(AX, dl);
                }
            }
            0x03 => self.cpu.set_low(AX, 0x1A),
            0x04 | 0x05 => {}
            0x06 if dl == 0xFF => {
                let ready = self.input_ready();
                let c = if ready { self.read_char(false).unwrap_or(0) } else { 0 };
                self.cpu.set_low(AX, c);
                self.set_zero(!ready);
            }
            0x06 => {
                self.print(&[dl]);
                self.cpu.set_low(AX, dl);
            }
            0x07 | 0x08 => {
                if let Some(c) = self.read_char(ah == 8) {
                    self.cpu.set_low(AX, c);
                }
            }
            0x09 => {
                if !self.interrupted() {
                    let mut at = self.at(DS, DX);
                    let mut text = Vec::new();
                    while text.len() < 0x10000 {
                        let c = self.bus.read8(at);
                        if c == b'$' {
                            break;
                        }
                        text.push(c);
                        at += 1;
                    }
                    self.print(&text);
                    self.cpu.set_low(AX, b'$');
                }
            }
            0x0A => {
                self.buffered_input();
            }
            0x0B => {
                if !self.interrupted() {
                    let ready = self.input_ready();
                    self.cpu.set_low(AX, if ready { 0xFF } else { 0 });
                }
            }
            0x0C => {
                // The buffer is emptied once; waiting comes back here with AH changed.
                while self.take_key().is_some() {}
                self.second = None;
                if matches!(al, 1 | 6 | 7 | 8 | 0x0A) {
                    self.cpu.set_high(AX, al);
                    self.dos_service();
                }
            }
            0x0D => {}
            0x0E => {
                if self.disk.drive(b'A' + dl).is_some() {
                    self.drive = dl;
                }
                self.cpu.set_low(AX, 26);
            }
            0x0F..=0x17 | 0x21..=0x24 | 0x27 | 0x28 => self.fcb_service(ah),
            0x19 => self.cpu.set_low(AX, self.drive),
            0x1A => self.dta = (self.cpu.s[DS], self.cpu.w(DX)),
            0x1B | 0x1C => {
                let drive = if ah == 0x1B { 0 } else { dl };
                match self.space(drive) {
                    Some((clusters, _)) => {
                        // A media byte for the pointer: there is a hard disk's in ROM.
                        self.cpu.set_low(AX, 64);
                        self.cpu.set_w(CX, 512);
                        self.cpu.set_w(DX, clusters);
                        self.cpu.s[DS] = 0xF000;
                        self.cpu.set_w(BX, super::MEDIA);
                    }
                    None => self.cpu.set_low(AX, 0xFF),
                }
            }
            0x1F | 0x32 => self.cpu.set_low(AX, 0xFF),
            0x25 => self.set_vector(al, self.cpu.s[DS], self.cpu.w(DX)),
            0x26 | 0x55 => {
                let (from, to) = (u32::from(self.psp) * 16, u32::from(self.cpu.w(DX)) * 16);
                let prefix = self.bus.read_bytes(from, 256);
                self.bus.write_bytes(to, &prefix);
                if ah == 0x55 {
                    self.bus.write16(to + 2, self.cpu.w(SI));
                    self.bus.write16(to + 0x16, self.psp);
                    self.bus.write16(to + 0x36, self.cpu.w(DX));
                    for i in 0..20 {
                        let file = self.bus.read8(to + 0x18 + i);
                        self.use_open(file.into());
                    }
                    self.psp = self.cpu.w(DX);
                }
            }
            0x29 => self.parse_name(),
            0x2A => {
                let t = DateTime::now();
                self.cpu.set_w(CX, t.year as u16);
                self.cpu.set_w(DX, (t.month << 8 | t.day) as u16);
                self.cpu.set_low(AX, day_number(&t));
            }
            0x2C => {
                let t = DateTime::now();
                let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                let hundredths = since.map_or(0, |d| d.subsec_millis() / 10);
                self.cpu.set_w(CX, (t.hour << 8 | t.minute) as u16);
                self.cpu.set_w(DX, (t.second << 8 | hundredths) as u16);
            }
            // The clock is the computer's and stays as it is.
            0x2B | 0x2D => self.cpu.set_low(AX, 0xFF),
            0x2E => self.verify = al & 1,
            0x2F => {
                self.cpu.s[ES] = self.dta.0;
                self.cpu.set_w(BX, self.dta.1);
            }
            0x30 => {
                self.cpu.set_w(AX, VERSION);
                self.cpu.set_w(BX, 0xFF00);
                self.cpu.set_w(CX, 0);
            }
            0x31 => {
                let size = self.cpu.w(DX).max(6);
                let _ = self.resize(self.psp, size);
                self.end(al, End::Resident);
            }
            0x33 => match al {
                0 => self.cpu.set_low(DX, self.check_break),
                1 => self.check_break = dl & 1,
                5 => self.cpu.set_low(DX, 3),
                6 => {
                    self.cpu.set_w(BX, VERSION);
                    self.cpu.set_w(DX, 0);
                }
                _ => self.cpu.set_low(AX, 0xFF),
            },
            0x34 => {
                self.cpu.s[ES] = TABLES;
                self.cpu.set_w(BX, IN_DOS);
            }
            0x35 => {
                let (segment, offset) = self.vector(al);
                self.cpu.s[ES] = segment;
                self.cpu.set_w(BX, offset);
            }
            0x36 => match self.space(dl) {
                Some((clusters, free)) => {
                    self.cpu.set_w(AX, 64);
                    self.cpu.set_w(BX, free);
                    self.cpu.set_w(CX, 512);
                    self.cpu.set_w(DX, clusters);
                }
                None => self.cpu.set_w(AX, 0xFFFF),
            },
            0x37 => {
                self.cpu.set_low(DX, b'/');
                self.cpu.set_low(AX, 0);
            }
            0x4C => self.end(al, End::Normal),
            0x4D => {
                self.cpu.set_w(AX, self.exit_code);
                self.exit_code = 0;
                self.set_carry(false);
            }
            0x50 => self.psp = self.cpu.w(BX),
            0x51 | 0x62 => self.cpu.set_w(BX, self.psp),
            0x52 => {
                self.cpu.s[ES] = TABLES;
                self.cpu.set_w(BX, SYSTEM_VARIABLES);
            }
            0x54 => self.cpu.set_low(AX, self.verify),
            0x59 => {
                let error = self.error;
                self.cpu.set_w(AX, error);
                // Kind of error, what to do, where.
                self.cpu.set_w(BX, if error == 0 { 0 } else { 0x0803 });
                self.cpu.set_high(CX, 2);
            }
            0x63 if al == 0 => {
                self.cpu.s[DS] = TABLES;
                self.cpu.set_w(SI, DOUBLE_BYTES);
                self.cpu.set_low(AX, 0);
            }
            0x71 => {
                // No long names.
                self.cpu.set_w(AX, 0x7100);
                self.set_carry(true);
            }
            _ => {
                let before = self.cpu.ip;
                match self.fallible(ah, al) {
                    // Put off: it runs again.
                    Ok(None) if self.cpu.ip != before => {}
                    // Another program is running now, and its flags are not ours.
                    Ok(None) if ah == 0x4B && al == 0 => {}
                    Ok(v) => {
                        if let Some(v) = v {
                            self.cpu.set_w(AX, v);
                        }
                        self.set_carry(false);
                    }
                    Err(e) => {
                        self.error = e;
                        self.cpu.set_w(AX, e);
                        self.set_carry(true);
                    }
                }
            }
        }
    }

    /// Services that report errors by the carry flag. The value goes to AX.
    fn fallible(&mut self, ah: u8, al: u8) -> Result<Option<u16>, u16> {
        let (bx, cx, dx) = (self.cpu.w(BX), self.cpu.w(CX), self.cpu.w(DX));
        let name = self.at(DS, DX);
        match ah {
            0x38 if dx != 0xFFFF => {
                let from = self.table(COUNTRY);
                let info = self.bus.read_bytes(from, 34);
                self.bus.write_bytes(name, &info);
                self.cpu.set_w(BX, 1);
                Ok(Some(1))
            }
            0x39 => {
                let path = self.string(name);
                self.make_directory(&path).map(|()| None)
            }
            0x3A => {
                let path = self.string(name);
                self.remove_directory(&path).map(|()| None)
            }
            0x3B => {
                let path = self.string(name);
                self.change_directory(&path).map(|()| None)
            }
            0x3C | 0x5B => {
                let path = self.string(name);
                self.create(&path, ah == 0x5B).map(Some)
            }
            0x3D => {
                let path = self.string(name);
                if al & 3 == 3 {
                    return Err(12);
                }
                self.open(&path, al).map(Some)
            }
            0x3E => self.close(bx).map(|()| None),
            0x3F => {
                let Some(data) = self.read_handle(bx, cx.into())? else { return Ok(None) };
                self.bus.write_bytes(name, &data);
                Ok(Some(data.len() as u16))
            }
            0x40 => {
                let data = self.bus.read_bytes(name, cx.into());
                self.write_handle(bx, &data).map(|n| Some(n as u16))
            }
            0x41 => {
                let path = self.string(name);
                self.delete(&path).map(|()| None)
            }
            0x42 => {
                let i = self.index(bx)?;
                let to = self.seek(i, al, u32::from(cx) << 16 | u32::from(dx))?;
                self.cpu.set_w(DX, (to >> 16) as u16);
                Ok(Some(to as u16))
            }
            0x43 => {
                let path = self.string(name);
                let e = self.disk.existing(&self.absolute(&path)?)?;
                match al {
                    0 => {
                        self.cpu.set_w(CX, e.attributes.into());
                        Ok(Some(e.attributes.into()))
                    }
                    // Only "read only" exists on our disks.
                    1 => {
                        let m = e.path.metadata().map_err(|e| disk::error_code(&e))?;
                        let mut p = m.permissions();
                        let read_only = cx & u16::from(disk::READ_ONLY) != 0;
                        let mode = p.mode();
                        p.set_mode(if read_only { mode & !0o222 } else { mode | 0o200 });
                        std::fs::set_permissions(&e.path, p).map_err(|e| disk::error_code(&e))?;
                        Ok(None)
                    }
                    _ => Err(INVALID_FUNCTION),
                }
            }
            0x44 => self.control(al),
            0x45 => self.duplicate(bx).map(Some),
            0x46 => self.redirect(bx, cx).map(|()| None),
            0x47 => {
                let dl = self.cpu.low(DX);
                let drive = if dl == 0 { self.drive } else { dl - 1 };
                if self.disk.drive(b'A' + drive).is_none() {
                    return Err(INVALID_DRIVE);
                }
                let mut path = self.directories[usize::from(drive)].clone();
                path.push(0);
                let to = self.at(DS, SI);
                self.bus.write_bytes(to, &path);
                Ok(Some(0x0100))
            }
            0x48 => match self.allocate(bx, self.psp) {
                Ok(segment) => Ok(Some(segment)),
                Err(e) => {
                    let largest = self.largest();
                    self.cpu.set_w(BX, largest);
                    Err(e)
                }
            },
            0x49 => self.release(self.cpu.s[ES]).map(|()| None),
            0x4A => self.resize(self.cpu.s[ES], bx).map(|()| None).map_err(|(e, largest)| {
                self.cpu.set_w(BX, largest);
                e
            }),
            0x4B => self.start_program(al),
            0x4E => {
                let path = self.string(name);
                let (id, e) = self.find_first(&path, cx as u8)?;
                self.report_find(id, 1, &e);
                Ok(Some(0))
            }
            0x4F => {
                let at = self.address(self.dta);
                let (id, position) = (self.bus.read16(at + 13), self.bus.read16(at + 15));
                let e = self.find_next(id, position)?;
                self.report_find(id, position + 1, &e);
                Ok(Some(0))
            }
            0x56 => {
                let (from, to) = (self.string(name), self.at(ES, DI));
                let to = self.string(to);
                self.rename(&from, &to).map(|()| None)
            }
            0x57 => match &mut self.open_file(bx)?.kind {
                Kind::Device(..) => Ok(None),
                Kind::File { file, stamp, .. } if al == 0 => {
                    let real = file.metadata().and_then(|m| m.modified());
                    let t = stamp.or(real.ok()).unwrap_or(std::time::UNIX_EPOCH);
                    let (date, time) = disk::stamp(t);
                    self.cpu.set_w(CX, time);
                    self.cpu.set_w(DX, date);
                    Ok(None)
                }
                Kind::File { stamp, .. } => {
                    *stamp = Some(disk::from_stamp(dx, cx));
                    Ok(None)
                }
            },
            0x58 => match al {
                0 => Ok(Some(self.strategy)),
                1 => {
                    self.strategy = bx;
                    Ok(None)
                }
                2 => Ok(Some(0)),
                _ => Err(INVALID_FUNCTION),
            },
            0x5A => {
                let path = self.string(name);
                let (handle, path) = self.create_temporary(&path)?;
                self.bus.write_bytes(name, &path);
                self.bus.write8(name + path.len() as u32, 0);
                Ok(Some(handle))
            }
            // Locking: nobody else is there.
            0x5C => self.index(bx).map(|_| None),
            0x5D if al == 6 => {
                self.cpu.s[DS] = TABLES;
                self.cpu.set_w(SI, DATA_AREA);
                self.cpu.set_w(CX, DATA_AREA_SIZE);
                self.cpu.set_w(DX, DATA_AREA_SIZE);
                Ok(None)
            }
            0x60 => {
                let from = self.at(DS, SI);
                let path = self.string(from);
                let mut path = self.absolute(&path)?;
                path.push(0);
                let to = self.at(ES, DI);
                self.bus.write_bytes(to, &path);
                Ok(None)
            }
            0x65 => self.national(al),
            0x66 => match al {
                1 => {
                    self.cpu.set_w(BX, 437);
                    self.cpu.set_w(DX, 437);
                    Ok(None)
                }
                _ if bx == 437 => Ok(None),
                _ => Err(FILE_NOT_FOUND),
            },
            0x67 => self.more_handles(bx).map(|()| None),
            0x68 | 0x6A => {
                if let Kind::File { file, .. } = &self.open_file(bx)?.kind {
                    file.sync_data().map_err(|e| disk::error_code(&e))?;
                }
                Ok(None)
            }
            0x6C => {
                let from = self.at(DS, SI);
                let path = self.string(from);
                let exists = self.opened(&path, bx as u8 & 3);
                let (handle, action) = match (exists, dx & 0x0F, dx & 0xF0) {
                    (Ok(_), 1, _) => (self.open(&path, bx as u8)?, 1),
                    (Ok(_), 2, _) => (self.create(&path, false)?, 3),
                    (Ok(_), ..) => return Err(80),
                    (Err(FILE_NOT_FOUND), _, 0x10) => (self.create(&path, false)?, 2),
                    (Err(e), ..) => return Err(e),
                };
                self.cpu.set_w(CX, action);
                Ok(Some(handle))
            }
            _ => Err(INVALID_FUNCTION),
        }
    }

    fn table(&self, offset: u16) -> u32 {
        self.address((TABLES, offset))
    }

    /// Clusters of 32 KB on a drive (0: the current one), and how many are free.
    fn space(&mut self, drive: u8) -> Option<(u16, u16)> {
        let letter = if drive == 0 { b'A' + self.drive } else { b'@' + drive };
        let drive = self.disk.drive(letter)?;
        let clusters = |bytes: u64| (bytes / 32768).min(0xFFF0) as u16;
        let free = drive.capacity.saturating_sub(used(&drive.root));
        Some((clusters(drive.capacity), clusters(free)))
    }

    pub(super) fn free_bytes(&self, letter: u8) -> u64 {
        self.disk.drive(letter).map_or(0, |d| d.capacity.saturating_sub(used(&d.root)))
    }

    /// Fills the disk transfer area for functions 4Eh and 4Fh.
    fn report_find(&mut self, id: u16, next: u16, e: &Entry) {
        let at = self.address(self.dta);
        self.bus.write_bytes(at, &[0; 43]);
        self.bus.write16(at + 13, id);
        self.bus.write16(at + 15, next);
        self.bus.write8(at + 0x15, e.attributes);
        self.bus.write16(at + 0x16, e.time);
        self.bus.write16(at + 0x18, e.date);
        self.bus.write32(at + 0x1A, e.size);
        self.bus.write_bytes(at + 0x1E, &e.name[..e.name.len().min(12)]);
    }

    /// Function 44h.
    fn control(&mut self, al: u8) -> Result<Option<u16>, u16> {
        let bx = self.cpu.w(BX);
        match al {
            0x00 => {
                let info = match &self.open_file(bx)?.kind {
                    Kind::Device(Device::Console) => 0x80D3,
                    Kind::Device(Device::Null) => 0x8084,
                    Kind::Device(Device::Absent) => 0x80C0,
                    Kind::File { drive, written, .. } => {
                        u16::from(*drive) | if *written { 0 } else { 0x40 }
                    }
                };
                self.cpu.set_w(DX, info);
                Ok(Some(info))
            }
            0x01 => self.index(bx).map(|_| None),
            0x06 => {
                let i = self.index(bx)?;
                let console = matches!(
                    &self.files[i],
                    Some(f) if matches!(f.kind, Kind::Device(Device::Console))
                );
                let ready = !console || !self.typed.is_empty() || self.peek_key().is_some();
                Ok(Some(if ready { 0xFF } else { 0 }))
            }
            0x07 => self.index(bx).map(|_| Some(0xFF)),
            // Neither removable, nor on a network.
            0x08 | 0x09 => {
                let bl = self.cpu.low(BX);
                let letter = if bl == 0 { b'A' + self.drive } else { b'@' + bl };
                self.disk.drive(letter).ok_or(INVALID_DRIVE)?;
                if al == 9 {
                    self.cpu.set_w(DX, 0);
                    return Ok(None);
                }
                Ok(Some(1))
            }
            0x0A => {
                self.index(bx)?;
                self.cpu.set_w(DX, 0);
                Ok(None)
            }
            0x0B => Ok(None),
            0x0E | 0x0F => Ok(Some(0)),
            _ => Err(INVALID_FUNCTION),
        }
    }

    /// Function 65h.
    fn national(&mut self, al: u8) -> Result<Option<u16>, u16> {
        let to = self.at(ES, DI);
        let table = match al {
            1 => {
                let from = self.table(COUNTRY);
                let mut info = vec![1, 38, 0, 1, 0, 0xB5, 1];
                info.extend(self.bus.read_bytes(from, 34));
                info.truncate(self.cpu.w(CX).into());
                self.bus.write_bytes(to, &info);
                self.cpu.set_w(CX, info.len() as u16);
                return Ok(None);
            }
            2 | 4 => UPPER_CASE,
            5 => NAME_CHARACTERS,
            6 => COLLATING,
            7 => DOUBLE_BYTES,
            0x20 => {
                let c = self.upper(self.cpu.low(DX));
                self.cpu.set_low(DX, c);
                return Ok(None);
            }
            0x21 | 0x22 => {
                let at = self.at(DS, DX);
                let mut text = match al {
                    0x21 => self.bus.read_bytes(at, self.cpu.w(CX).into()),
                    _ => self.string(at),
                };
                for c in &mut text {
                    *c = self.upper(*c);
                }
                self.bus.write_bytes(at, &text);
                return Ok(None);
            }
            _ => return Err(INVALID_FUNCTION),
        };
        self.bus.write8(to, al);
        self.bus.write16(to + 1, table);
        self.bus.write16(to + 3, TABLES);
        self.cpu.set_w(CX, 5);
        Ok(None)
    }

    /// Function 67h: moves the handle table to where there is room.
    fn more_handles(&mut self, count: u16) -> Result<(), u16> {
        let psp = u32::from(self.psp) * 16;
        let old = self.bus.read16(psp + 0x32);
        if count <= old {
            return Ok(());
        }
        let table = self.bus.read32(psp + 0x34);
        let from = self.address(((table >> 16) as u16, table as u16));
        let mut handles = self.bus.read_bytes(from, old.into());
        handles.resize(count.into(), 0xFF);
        let segment = self.allocate(count.div_ceil(16), self.psp)?;
        self.bus.write_bytes(u32::from(segment) * 16, &handles);
        self.bus.write16(psp + 0x32, count);
        self.bus.write32(psp + 0x34, u32::from(segment) << 16);
        Ok(())
    }

    /// Function 4Bh.
    fn start_program(&mut self, al: u8) -> Result<Option<u16>, u16> {
        let name = self.at(DS, DX);
        let path = self.string(name);
        let block = self.at(ES, BX);
        if al == 3 {
            let (segment, base) = (self.bus.read16(block), self.bus.read16(block + 2));
            return self.load_overlay(&path, segment, base).map(|()| None);
        }
        if al > 1 {
            return Err(INVALID_FUNCTION);
        }
        let mut environment = self.bus.read16(block);
        if environment == 0 {
            environment = self.bus.read16(u32::from(self.psp) * 16 + PSP_ENVIRONMENT);
        }
        let environment = self.variables(environment);
        let mut far = |at: u32| {
            let p = self.bus.read32(block + at);
            (p >> 16) * 16 + (p & 0xFFFF)
        };
        let (tail, fcbs) = (far(2), [far(6), far(10)]);
        let length = usize::from(self.bus.read8(tail)).min(126);
        let tail = self.bus.read_bytes(tail + 1, length);
        let fcbs = fcbs.map(|at| self.bus.read_bytes(at, 16));
        // The parent sees success once the program has ended.
        let file = path.rsplit(|c| b"\\/:".contains(c)).next().unwrap_or_default();
        self.set_carry(false);
        if al == 0 && file.eq_ignore_ascii_case(b"COMMAND.COM") {
            let shell = Shell::nested(&disk::text(&tail), &environment);
            return self.start_shell(shell).map(|()| None);
        }
        let launch = Launch { path: &path, tail: &tail, environment: &environment, fcbs };
        if al == 1 {
            return self.load(&launch, block + 14).map(|()| None);
        }
        self.execute(&launch).map(|()| None)
    }

    /// The variables of an environment segment, each ending in a zero byte.
    pub(super) fn variables(&mut self, segment: u16) -> Vec<u8> {
        let at = u32::from(segment) * 16;
        let mut out = Vec::new();
        while segment != 0 && out.len() < 0x8000 {
            let c = self.bus.read8(at + out.len() as u32);
            if c == 0 && out.last().is_none_or(|l| *l == 0) {
                break;
            }
            out.push(c);
        }
        out
    }

    // --- File control blocks ----------------------------------------------------------------

    /// Function 29h: makes a file control block from a name in a command line.
    fn parse_name(&mut self) {
        let al = self.cpu.low(AX);
        let (from, to) = (self.at(DS, SI), self.at(ES, DI));
        let text = self.bus.read_bytes(from, 128);
        let (fcb, used, code) = self.parse_fcb(&text, al & 1 != 0);
        let old = self.bus.read_bytes(to, 12);
        let blank = |part: &[u8]| part.iter().all(|c| *c == b' ');
        let mut new = fcb;
        if al & 2 != 0 && new[0] == 0 {
            new[0] = old[0];
        }
        if al & 4 != 0 && blank(&new[1..9]) {
            new[1..9].copy_from_slice(&old[1..9]);
        }
        if al & 8 != 0 && blank(&new[9..12]) {
            new[9..12].copy_from_slice(&old[9..12]);
        }
        self.bus.write_bytes(to, &new);
        self.bus.write32(to + 12, 0);
        self.cpu.set_w(SI, self.cpu.w(SI).wrapping_add(used as u16));
        self.cpu.set_low(AX, code);
    }

    /// The block, how much of the text it took, and 1 for wildcards or 0xFF for no such drive.
    pub(super) fn parse_fcb(&self, text: &[u8], skip: bool) -> ([u8; 12], usize, u8) {
        let mut at = 0;
        let blank = |c: u8| c == b' ' || c == b'\t';
        while text.get(at).is_some_and(|c| blank(*c)) {
            at += 1;
        }
        if skip && text.get(at).is_some_and(|c| b":;.,=+".contains(c)) {
            at += 1;
            while text.get(at).is_some_and(|c| blank(*c)) {
                at += 1;
            }
        }
        let mut fcb = [b' '; 12];
        fcb[0] = 0;
        let mut code = 0;
        if text.get(at + 1) == Some(&b':') && text[at].is_ascii_alphabetic() {
            let letter = text[at].to_ascii_uppercase();
            fcb[0] = letter - b'@';
            if self.disk.drive(letter).is_none() {
                code = 0xFF;
            }
            at += 2;
        }
        let ends = |c: u8| c <= b' ' || b":;.,=+\"/\\[]<>|".contains(&c);
        let start = at;
        while text.get(at).is_some_and(|c| !ends(*c)) {
            at += 1;
        }
        let mut name = text[start..at].to_vec();
        if text.get(at) == Some(&b'.') {
            name.push(b'.');
            at += 1;
            let start = at;
            while text.get(at).is_some_and(|c| !ends(*c)) {
                at += 1;
            }
            name.extend(&text[start..at]);
        }
        fcb[1..].copy_from_slice(&disk::pattern(&name));
        if fcb[1..].contains(&b'?') && code == 0 {
            code = 1;
        }
        (fcb, at, code)
    }

    /// The path that a file control block names.
    fn fcb_path(&mut self, at: u32) -> Vec<u8> {
        let f = self.bus.read_bytes(at, 12);
        let letter = if f[0] == 0 { b'A' + self.drive } else { b'@' + f[0] };
        let mut path = vec![letter, b':'];
        path.extend(f[1..9].trim_ascii_end());
        path.push(b'.');
        path.extend(f[9..12].trim_ascii_end());
        if path.last() == Some(&b'.') {
            path.pop();
        }
        path
    }

    fn fcb_service(&mut self, ah: u8) {
        let mut at = self.at(DS, DX);
        let mut attributes = 0;
        if self.bus.read8(at) == 0xFF {
            attributes = self.bus.read8(at + 6);
            at += 7;
        }
        let result = match ah {
            0x0F | 0x16 => self.fcb_open(at, ah == 0x16),
            0x10 => self.fcb_file(at).map(|i| {
                self.drop_open(i);
                self.bus.write16(at + 0x18, 0);
                0
            }),
            0x11 | 0x12 => self.fcb_find(at, ah == 0x11, attributes),
            0x13 => {
                let path = self.fcb_path(at);
                self.matching(&path, 0).and_then(|found| {
                    let dir = &path[..2];
                    let mut any = Err(FILE_NOT_FOUND);
                    for e in found {
                        self.delete(&[dir, &e.name].concat())?;
                        any = Ok(0);
                    }
                    any
                })
            }
            0x17 => {
                let from = self.fcb_path(at);
                // The new name is where the second block would have it.
                let new = self.bus.read_bytes(at + 0x11, 11);
                self.matching(&from, 0).and_then(|found| {
                    let mut any = Err(FILE_NOT_FOUND);
                    for e in found {
                        let mut to = disk::pattern(&e.name);
                        for (t, n) in to.iter_mut().zip(&new) {
                            if *n != b'?' {
                                *t = *n;
                            }
                        }
                        let (stem, ext) = (to[..8].trim_ascii_end(), to[8..].trim_ascii_end());
                        let dot: &[u8] = if ext.is_empty() { b"" } else { b"." };
                        let to = [&from[..2], stem, dot, ext].concat();
                        self.rename(&[&from[..2], &e.name].concat(), &to)?;
                        any = Ok(0);
                    }
                    any
                })
            }
            0x23 => {
                let path = self.fcb_path(at);
                self.absolute(&path).and_then(|p| self.disk.existing(&p)).map(|e| {
                    let record = u32::from(self.bus.read16(at + 0x0E)).max(1);
                    self.bus.write32(at + 0x21, e.size.div_ceil(record));
                    0
                })
            }
            0x24 => {
                let block = u32::from(self.bus.read16(at + 0x0C));
                let record = u32::from(self.bus.read8(at + 0x20));
                self.bus.write32(at + 0x21, block * 128 + record);
                Ok(0)
            }
            _ => self.fcb_transfer(at, ah),
        };
        self.cpu.set_low(AX, result.unwrap_or(0xFF));
    }

    /// Index of the open file, kept in the reserved part of the block.
    fn fcb_file(&mut self, at: u32) -> Result<usize, u16> {
        match usize::from(self.bus.read16(at + 0x18)) {
            i if i > 0 && matches!(self.files.get(i - 1), Some(Some(_))) => Ok(i - 1),
            _ => Err(INVALID_HANDLE),
        }
    }

    fn fcb_open(&mut self, at: u32, create: bool) -> Result<u8, u16> {
        let path = self.fcb_path(at);
        let kind = if create {
            self.created(&path, false)?
        } else {
            self.opened(&path, 2).or_else(|_| self.opened(&path, 0))?
        };
        let (mut size, mut stamp) = (0, (0x21, 0));
        if let Kind::File { file, .. } = &kind {
            let m = file.metadata().map_err(|e| disk::error_code(&e))?;
            size = m.len() as u32;
            stamp = disk::stamp(m.modified().unwrap_or(std::time::UNIX_EPOCH));
        }
        let i = self.add_open(kind, 2)?;
        self.use_open(i);
        self.bus.write8(at, path[0] - b'@');
        self.bus.write16(at + 0x0C, 0);
        self.bus.write16(at + 0x0E, 128);
        self.bus.write32(at + 0x10, size);
        self.bus.write16(at + 0x14, stamp.0);
        self.bus.write16(at + 0x16, stamp.1);
        self.bus.write16(at + 0x18, i as u16 + 1);
        Ok(0)
    }

    fn fcb_find(&mut self, at: u32, first: bool, attributes: u8) -> Result<u8, u16> {
        let extended = attributes != 0;
        let (id, position, e) = if first {
            let path = self.fcb_path(at);
            let (id, e) = self.find_first(&path, attributes)?;
            (id, 1, e)
        } else {
            let (id, position) = (self.bus.read16(at + 0x18), self.bus.read16(at + 0x1A));
            let e = self.find_next(id, position).map_err(|_| NO_MORE_FILES)?;
            (id, position + 1, e)
        };
        self.bus.write16(at + 0x18, id);
        self.bus.write16(at + 0x1A, position);
        let drive = match self.bus.read8(at) {
            0 => self.drive + 1,
            n => n,
        };
        let mut out = Vec::new();
        if extended {
            out.extend([0xFF, 0, 0, 0, 0, 0, attributes]);
        }
        out.push(drive);
        out.extend(disk::pattern(&e.name));
        out.push(e.attributes);
        out.extend([0; 10]);
        out.extend(e.time.to_le_bytes());
        out.extend(e.date.to_le_bytes());
        out.extend([0; 2]);
        out.extend(e.size.to_le_bytes());
        let to = self.address(self.dta);
        self.bus.write_bytes(to, &out);
        Ok(0)
    }

    /// Reading and writing: 14h, 15h in sequence, 21h, 22h one record, 27h, 28h many.
    fn fcb_transfer(&mut self, at: u32, ah: u8) -> Result<u8, u16> {
        let i = self.fcb_file(at)?;
        let record = u32::from(self.bus.read16(at + 0x0E)).max(1);
        let sequential = ah < 0x20;
        let number = if sequential {
            u32::from(self.bus.read16(at + 0x0C)) * 128 + u32::from(self.bus.read8(at + 0x20))
        } else {
            self.bus.read32(at + 0x21)
        };
        let count = if ah >= 0x27 { u32::from(self.cpu.w(CX)) } else { 1 };
        let (memory, bytes) = (self.address(self.dta), (count * record).min(0x10000));
        self.seek(i, 0, number.saturating_mul(record))?;
        let reading = matches!(ah, 0x14 | 0x21 | 0x27);
        let (done, code) = if reading {
            let mut data = self.read_open(i, bytes as usize)?.unwrap_or_default();
            let n = data.len() as u32;
            let part = !n.is_multiple_of(record);
            data.resize(n.next_multiple_of(record) as usize, 0);
            self.bus.write_bytes(memory, &data);
            let code = if n == bytes {
                0
            } else if part {
                3
            } else {
                1
            };
            (n.div_ceil(record), code)
        } else {
            let data = self.bus.read_bytes(memory, bytes as usize);
            let n = self.write_open(i, &data)?;
            let end = self.seek(i, 2, 0)?;
            self.bus.write32(at + 0x10, end);
            (count, u8::from(n < data.len()))
        };
        let next = match ah {
            0x21 | 0x22 => number,
            _ => number + done,
        };
        if ah >= 0x27 {
            self.bus.write32(at + 0x21, next);
            self.cpu.set_w(CX, done as u16);
        }
        self.bus.write16(at + 0x0C, (next / 128) as u16);
        self.bus.write8(at + 0x20, (next % 128) as u8);
        Ok(code)
    }

    // --- Smaller services -------------------------------------------------------------------

    /// INT 2Fh: which extensions are there.
    pub(super) fn multiplex(&mut self) {
        match self.cpu.w(AX) {
            // Given to waiting: programs call this in a loop while they have nothing to do.
            0x1680 => {
                self.cpu.set_low(AX, 0);
                self.cpu.flags |= super::cpu::IF;
                self.cpu.halted = true;
            }
            0x4300 => self.cpu.set_low(AX, 0x80),
            0x4310 => {
                self.cpu.s[ES] = 0xF000;
                self.cpu.set_w(BX, super::XMS_ENTRY);
            }
            0x4A01 | 0x4A02 => {
                self.cpu.set_w(BX, 0);
                self.cpu.s[ES] = 0xFFFF;
                self.cpu.set_w(DI, 0xFFFF);
            }
            _ => {}
        }
    }

    /// CALL 5, as in CP/M: the function is in CL.
    pub(super) fn old_call(&mut self) {
        // On the stack are the far address of the prefix and the caller's offset. Make it
        // look like an interrupt: flags, segment, offset.
        let ss = self.cpu.s[super::cpu::SS];
        let sp = self.cpu.w(super::cpu::SP);
        let at = |i: u16| u32::from(ss) * 16 + u32::from(sp.wrapping_add(i));
        let caller = self.bus.read16(at(4));
        let segment = self.bus.read16(at(2));
        self.bus.write16(at(0), caller);
        self.bus.write16(at(2), segment);
        self.bus.write16(at(4), self.cpu.flags as u16);
        let function = self.cpu.low(CX);
        self.cpu.set_high(AX, function);
        self.cpu.s[CS] = 0xF000;
        self.cpu.ip = 0x21 * 8;
    }
}

/// Bytes below a directory.
fn used(dir: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let size = |e: std::fs::DirEntry| match e.file_type() {
        Ok(t) if t.is_dir() => used(&e.path()),
        Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
        _ => 0,
    };
    entries.flatten().map(size).sum()
}
