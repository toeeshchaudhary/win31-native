//! Starting and ending programs.

use super::Machine;
use super::cpu::{AX, BP, BX, CS, CX, Cpu, DI, DS, DX, ES, IF, SI, SP, SS};
use super::disk;
use super::memory::NO_MEMORY;
use super::shell::Shell;

const BAD_FORMAT: u16 = 11;
/// Offsets in the program segment prefix.
pub const PSP_PARENT: u32 = 0x16;
pub const PSP_ENVIRONMENT: u32 = 0x2C;
const PSP_STACK: u32 = 0x2E;
pub const PSP_TAIL: u32 = 0x80;

/// Registers in the order in which DOS has them on the stack; 8 and 9 stand for DS and ES.
const SAVED: [usize; 9] = [AX, BX, CX, DX, SI, DI, BP, 8, 9];

/// A program that waits for the one it started.
pub struct Waiting {
    cpu: Cpu,
    psp: u16,
    dta: (u16, u16),
    /// It is a debugger: it goes on where the prefix of the ended program says.
    debugger: bool,
}

pub struct Launch<'a> {
    pub path: &'a [u8],
    /// Command line behind the program's name.
    pub tail: &'a [u8],
    /// Variables, each ending in a zero byte.
    pub environment: &'a [u8],
    pub fcbs: [Vec<u8>; 2],
}

/// How a program ended, as function 4Dh reports it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum End {
    Normal = 0,
    Break = 1,
    Error = 2,
    Resident = 3,
}

struct Header {
    /// Where the image starts and ends in the file.
    start: usize,
    end: usize,
    relocations: Vec<(u16, u16)>,
    least: u16,
    most: u16,
    ss: u16,
    sp: u16,
    cs: u16,
    ip: u16,
}

fn parse(data: &[u8]) -> Option<Header> {
    let word = |at: usize| Some(u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]));
    if !matches!(data.get(..2)?, b"MZ" | b"ZM") {
        return None;
    }
    let (last, pages) = (usize::from(word(2)? & 511), usize::from(word(4)?));
    let end = pages * 512 - if last == 0 { 0 } else { 512 - last.min(pages * 512) };
    let start = usize::from(word(8)?) * 16;
    let table = usize::from(word(0x18)?);
    let relocations = (0..usize::from(word(6)?))
        .map(|i| Some((word(table + i * 4)?, word(table + i * 4 + 2)?)))
        .collect::<Option<_>>()?;
    Some(Header {
        start,
        end: end.min(data.len()).max(start),
        relocations,
        least: word(0x0A)?,
        most: word(0x0C)?,
        ss: word(0x0E)?,
        sp: word(0x10)?,
        ip: word(0x14)?,
        cs: word(0x16)?,
    })
    .filter(|h| h.start <= data.len())
}

/// Whether an EXE file has a program for Windows behind its DOS part.
fn for_windows(data: &[u8]) -> bool {
    let at = |i: usize| Some(u32::from_le_bytes(*data.get(i..)?.first_chunk()?) as usize);
    let Some(new) = at(0x3C).filter(|_| data.starts_with(b"MZ")) else { return false };
    match data.get(new..new.saturating_add(2)) {
        // Others are for OS/2, and their DOS parts are often complete programs.
        Some(b"NE") => data.get(new + 0x36) == Some(&2),
        Some(b"PE") => true,
        _ => false,
    }
}

impl Machine {
    /// Writes an image to memory and adds `base` where it refers to its own segments.
    fn place(&mut self, data: &[u8], h: &Header, segment: u16, base: u16) {
        let at = u32::from(segment) * 16;
        self.bus.write_bytes(at, &data[h.start..h.end]);
        for (offset, seg) in &h.relocations {
            let a = (u32::from(segment.wrapping_add(*seg)) * 16) + u32::from(*offset);
            let v = self.bus.read16(a).wrapping_add(base);
            self.bus.write16(a, v);
        }
    }

    /// Function 4B03h: loads a part of the running program.
    pub(super) fn load_overlay(&mut self, path: &[u8], segment: u16, base: u16) -> Result<(), u16> {
        let data = self.program(path)?;
        match parse(&data) {
            Some(h) => self.place(&data, &h, segment, base),
            None => self.bus.write_bytes(u32::from(segment) * 16, &data),
        }
        Ok(())
    }

    fn program(&self, path: &[u8]) -> Result<Vec<u8>, u16> {
        let e = self.disk.existing(&self.absolute(path)?)?;
        if e.is_dir() {
            return Err(disk::ACCESS_DENIED);
        }
        std::fs::read(&e.path).map_err(|e| disk::error_code(&e))
    }

    /// Reserves memory for a program that needs `least` and wants `most` paragraphs, with its
    /// environment. Returns the segments of the program and its size.
    fn reserve(&mut self, launch: &Launch, least: u32, most: u32) -> Result<(u16, u16), u16> {
        let mut environment = launch.environment.to_vec();
        if environment.is_empty() {
            environment.push(0);
        }
        environment.extend([0, 1, 0]);
        environment.extend(launch.path);
        environment.push(0);
        let env = self.allocate(environment.len().div_ceil(16) as u16, 8)?;
        self.bus.write_bytes(u32::from(env) * 16, &environment);

        let size = most.min(self.largest().into()).max(least);
        let size = u16::try_from(size).map_err(|_| NO_MEMORY);
        let psp = match size.and_then(|s| self.allocate(s, 8).map(|p| (p, s))) {
            Ok(p) => p,
            Err(e) => {
                self.release(env)?;
                return Err(e);
            }
        };
        let name = launch.path.rsplit(|c| *c == b'\\').next().unwrap_or_default();
        let stem = name.split(|c| *c == b'.').next().unwrap_or_default();
        self.set_owner(psp.0, psp.0, stem);
        self.set_owner(env, psp.0, b"");
        self.write_prefix(psp.0, psp.1, env, launch);
        Ok(psp)
    }

    fn write_prefix(&mut self, psp: u16, size: u16, env: u16, launch: &Launch) {
        let at = u32::from(psp) * 16;
        self.bus.write_bytes(at, &[0; 256]);
        self.bus.write_bytes(at, &[0xCD, 0x20]);
        self.bus.write16(at + 2, psp + size);
        // The old way to call DOS: CALL 5.
        self.bus.write_bytes(at + 5, &[0x9A, 0xC0, 0, 0, 0]);
        for i in 0..3 {
            let vector = self.bus.read32((0x22 + i) * 4);
            self.bus.write32(at + 0x0A + i * 4, vector);
        }
        self.bus.write16(at + PSP_PARENT, self.psp);
        self.bus.write16(at + PSP_ENVIRONMENT, env);
        self.bus.write16(at + 0x32, 20);
        self.bus.write16(at + 0x34, 0x18);
        self.bus.write16(at + 0x36, psp);
        self.bus.write32(at + 0x38, 0xFFFF_FFFF);
        self.bus.write_bytes(at + 0x50, &[0xCD, 0x21, 0xCB]);
        self.bus.write_bytes(at + 0x5C, &launch.fcbs[0]);
        self.bus.write_bytes(at + 0x6C, &launch.fcbs[1]);
        let tail = &launch.tail[..launch.tail.len().min(126)];
        self.bus.write8(at + PSP_TAIL, tail.len() as u8);
        self.bus.write_bytes(at + PSP_TAIL + 1, tail);
        self.bus.write8(at + PSP_TAIL + 1 + tail.len() as u32, 13);

        // Open files are inherited; the first program gets the devices.
        let mut handles = [0xFF; 20];
        if self.psp == 0 {
            handles[..5].copy_from_slice(&[1, 1, 1, 0, 2]);
        } else {
            for (i, h) in (0..).zip(&mut handles) {
                *h = self.index(i).map_or(0xFF, |i| i as u8);
            }
        }
        for h in handles {
            self.use_open(h.into());
        }
        self.bus.write_bytes(at + 0x18, &handles);
    }

    /// Makes a loaded program the current one.
    fn enter(&mut self, psp: u16, code: (u16, u16), stack: (u16, u16)) {
        self.waiting.push(Waiting {
            cpu: self.cpu.clone(),
            psp: self.psp,
            dta: self.dta,
            debugger: false,
        });
        self.psp = psp;
        self.publish_state();
        self.dta = (psp, PSP_TAIL as u16);
        let count = self.cpu.count;
        self.cpu = Cpu::new();
        self.cpu.count = count;
        self.cpu.flags |= IF;
        self.cpu.s = [psp, code.0, stack.0, psp, 0, 0];
        self.cpu.ip = code.1.into();
        for (register, v) in
            [(CX, 0xFF), (DX, psp), (SI, code.1), (DI, stack.1), (SP, stack.1), (BX, 0)]
        {
            self.cpu.set_w(register, v);
        }
    }

    /// Function 4B00h: loads a program and starts it.
    pub(super) fn execute(&mut self, launch: &Launch) -> Result<(), u16> {
        let path = self.absolute(launch.path)?;
        let data = self.program(&path)?;
        if for_windows(&data) || path.ends_with(b"\\WIN.COM") {
            self.failure = Some("Windows");
            self.finished = true;
            return Ok(());
        }
        let launch = &Launch { path: &path, fcbs: launch.fcbs.clone(), ..*launch };
        if path.ends_with(b".BAT") {
            return Err(BAD_FORMAT);
        }
        // Drives that the first two arguments name must exist; programs may ask.
        let drive = |fcb: &[u8]| match fcb.first() {
            Some(0) | None => 0,
            Some(n) if self.disk.drive(b'@' + n).is_some() => 0,
            _ => 0xFF,
        };
        let drives = u16::from_le_bytes([drive(&launch.fcbs[0]), drive(&launch.fcbs[1])]);
        if let Some(h) = parse(&data) {
            let image = (h.end - h.start).div_ceil(16) as u32;
            let least = 16 + image + u32::from(h.least);
            let most = 16 + image + u32::from(h.most.max(h.least));
            // Asking for nothing at all means the top of memory; all of it does as well.
            let most = if h.least == 0 && h.most == 0 { 0xFFFF } else { most };
            let (psp, _) = self.reserve(launch, least, most)?;
            let base = psp + 16;
            self.place(&data, &h, base, base);
            let stack = (base.wrapping_add(h.ss), h.sp);
            self.enter(psp, (base.wrapping_add(h.cs), h.ip), stack);
        } else {
            if data.len() > 0xFF00 {
                return Err(NO_MEMORY);
            }
            let (psp, size) =
                self.reserve(launch, 16 + data.len().div_ceil(16) as u32 + 16, 0xFFFF)?;
            self.bus.write_bytes(u32::from(psp) * 16 + 0x100, &data);
            let sp = (u32::from(size.min(0x1000)) * 16 - 2) as u16;
            self.bus.write16(u32::from(psp) * 16 + u32::from(sp), 0);
            self.enter(psp, (psp, 0x100), (psp, sp));
        }
        self.cpu.set_w(AX, drives);
        Ok(())
    }

    /// Function 4B01h: loads a program and leaves starting it to the debugger that asked. The
    /// addresses of its stack and its first instruction go to `result`.
    pub(super) fn load(&mut self, launch: &Launch, result: u32) -> Result<(), u16> {
        self.execute(launch)?;
        let Some(debugger) = self.waiting.last_mut() else { return Ok(()) };
        debugger.debugger = true;
        let mut child = std::mem::replace(&mut self.cpu, debugger.cpu.clone());
        // AX as it would be at the start is on the stack.
        let ax = child.r[AX];
        child.push(&mut self.bus, 2, ax);
        self.bus.write16(result, child.w(SP));
        self.bus.write16(result + 2, child.s[SS]);
        self.bus.write16(result + 4, child.ip as u16);
        self.bus.write16(result + 6, child.s[CS]);
        Ok(())
    }

    /// Saves the registers on the stack of the calling program and where that is in its prefix,
    /// as DOS does. Debuggers use it: DOS goes back to their latest call, not to the one that
    /// loaded the program.
    pub(super) fn save_call(&mut self) {
        let sp = self.cpu.w(SP).wrapping_sub(2 * SAVED.len() as u16);
        let ss = self.cpu.s[SS];
        let segments = [self.cpu.s[DS], self.cpu.s[ES]];
        let values = SAVED.map(|r| if r < 8 { self.cpu.w(r) } else { segments[r - 8] });
        for (i, v) in (0..).zip(values) {
            self.bus.write16(u32::from(ss) * 16 + u32::from(sp.wrapping_add(i * 2)), v);
        }
        let prefix = u32::from(self.psp) * 16;
        self.bus.write16(prefix + PSP_STACK, sp);
        self.bus.write16(prefix + PSP_STACK + 2, ss);
    }

    /// Goes back to a debugger's latest call, but behind it at `address`.
    fn resume_debugger(&mut self, address: u32) {
        let stack = self.bus.read32(u32::from(self.psp) * 16 + PSP_STACK);
        let (ss, mut sp) = ((stack >> 16) as u16, stack as u16);
        for r in SAVED {
            let v = self.bus.read16(u32::from(ss) * 16 + u32::from(sp));
            match r {
                0..8 => self.cpu.set_w(r, v),
                8 => self.cpu.s[DS] = v,
                _ => self.cpu.s[ES] = v,
            }
            sp = sp.wrapping_add(2);
        }
        self.cpu.s[SS] = ss;
        self.cpu.set_w(SP, sp);
        self.bus.write32(u32::from(ss) * 16 + u32::from(sp), address);
        self.bus.write16(u32::from(ss) * 16 + u32::from(sp.wrapping_add(4)), IF as u16);
    }

    /// Starts a command interpreter as a program of its own.
    pub(super) fn start_shell(&mut self, mut shell: Shell) -> Result<(), u16> {
        let environment = shell.environment();
        let launch = Launch {
            path: b"C:\\COMMAND.COM",
            tail: b"",
            environment: &environment,
            fcbs: [vec![0; 16], vec![0; 16]],
        };
        let (psp, size) = self.reserve(&launch, 64, 64)?;
        shell.psp = psp;
        // The trap runs one step of the interpreter.
        let at = u32::from(psp) * 16 + 0x100;
        self.bus.write_bytes(at, &[0xFE, 0x38, super::SHELL, 0xEB, 0xFB]);
        self.enter(psp, (psp, 0x100), (psp, size * 16 - 2));
        self.shells.push(shell);
        Ok(())
    }

    /// Ends the current program and goes back to the one that started it.
    pub(super) fn end(&mut self, code: u8, how: End) {
        let psp = self.psp;
        let at = u32::from(psp) * 16;
        let back = self.bus.read32(at + 0x0A);
        for i in 0..3 {
            let vector = self.bus.read32(at + 0x0A + i * 4);
            self.bus.write32((0x22 + i) * 4, vector);
        }
        if how != End::Resident {
            self.close_all();
            self.release_all(psp);
        }
        self.exit_code = (how as u16) << 8 | u16::from(code);
        self.editing = None;
        self.typed.clear();
        self.mouse_off();
        self.shells.retain(|s| s.psp != psp);
        let Some(parent) = self.waiting.pop() else {
            self.finished = true;
            return;
        };
        let count = self.cpu.count;
        self.cpu = parent.cpu;
        self.cpu.count = count;
        (self.psp, self.dta) = (parent.psp, parent.dta);
        if self.psp == 0 {
            self.finished = true;
            return;
        }
        if parent.debugger {
            self.resume_debugger(back);
        }
        if let Some(shell) = self.shells.last_mut().filter(|s| s.psp == parent.psp) {
            shell.ended(code, how);
        }
    }

    /// Where the program is, for failed tests.
    #[cfg(test)]
    pub(super) fn location(&self) -> String {
        format!(
            "{:04X}:{:04X} (stack {:04X}:{:04X}, data {:04X}, {:04X})",
            self.cpu.s[CS],
            self.cpu.ip,
            self.cpu.s[SS],
            self.cpu.w(SP),
            self.cpu.s[DS],
            self.cpu.s[ES]
        )
    }
}
