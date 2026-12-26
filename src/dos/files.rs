//! Open files and searches. Each program has a table of handles, which lead to entries of the
//! system's table of open files.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::SystemTime;

use super::Machine;
use super::disk::{self, ACCESS_DENIED, Entry, FILE_NOT_FOUND, PATH_NOT_FOUND};

pub const NO_HANDLES: u16 = 4;
pub const INVALID_HANDLE: u16 = 6;
pub const NO_MORE_FILES: u16 = 18;
const FILE_EXISTS: u16 = 80;
const CURRENT_DIRECTORY: u16 = 16;
const OTHER_DRIVE: u16 = 17;

/// Offsets in the program segment prefix.
const HANDLES_COUNT: u32 = 0x32;
const HANDLES_POINTER: u32 = 0x34;

/// Files open at once, over all programs.
const MAX_OPEN: usize = 255;
/// Searches remembered; the oldest are forgotten.
const MAX_SEARCHES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Console,
    Null,
    /// AUX, PRN and their kind: nothing is connected.
    Absent,
}

pub enum Kind {
    Device(Device),
    File {
        file: File,
        /// 0 is A:.
        drive: u8,
        /// To be set when the file is closed.
        stamp: Option<SystemTime>,
        written: bool,
    },
}

pub struct Open {
    pub kind: Kind,
    /// How many handles lead here.
    pub uses: u32,
    /// The access mode: 0 reading, 1 writing, 2 both.
    pub mode: u8,
}

pub struct Search {
    id: u16,
    entries: Vec<Entry>,
}

/// The device with this name, whatever its directory or extension.
fn device(path: &[u8]) -> Option<(Device, &'static [u8])> {
    let name = path.rsplit(|c| b"\\/:".contains(c)).next()?;
    let stem = name.split(|c| *c == b'.').next()?.to_ascii_uppercase();
    Some(match &stem[..] {
        b"CON" => (Device::Console, b"CON"),
        b"NUL" => (Device::Null, b"NUL"),
        b"AUX" | b"COM1" | b"COM2" | b"COM3" | b"COM4" => (Device::Absent, b"AUX"),
        b"PRN" | b"LPT1" | b"LPT2" | b"LPT3" => (Device::Absent, b"PRN"),
        _ => return None,
    })
}

impl Machine {
    pub(super) fn init_files(&mut self) {
        // AUX, CON and PRN, in this order.
        for device in [Device::Absent, Device::Console, Device::Absent] {
            let kind = Kind::Device(device);
            // The system itself keeps them open.
            self.files.push(Some(Open { kind, uses: 1, mode: 2 }));
        }
    }

    // --- Handles ------------------------------------------------------------------------

    fn handle_address(&mut self, psp: u16, handle: u16) -> Option<u32> {
        let psp = u32::from(psp) * 16;
        if handle >= self.bus.read16(psp + HANDLES_COUNT) {
            return None;
        }
        let table = self.bus.read32(psp + HANDLES_POINTER);
        Some((table >> 16) * 16 + (table & 0xFFFF) + u32::from(handle))
    }

    /// Index of the open file behind a handle of the current program.
    pub(super) fn index(&mut self, handle: u16) -> Result<usize, u16> {
        let at = self.handle_address(self.psp, handle).ok_or(INVALID_HANDLE)?;
        let i = usize::from(self.bus.read8(at));
        match self.files.get(i) {
            Some(Some(_)) => Ok(i),
            _ => Err(INVALID_HANDLE),
        }
    }

    pub(super) fn open_file(&mut self, handle: u16) -> Result<&mut Open, u16> {
        let i = self.index(handle)?;
        self.files[i].as_mut().ok_or(INVALID_HANDLE)
    }

    fn free_handle(&mut self) -> Result<u32, u16> {
        let mut handle = 0;
        while let Some(at) = self.handle_address(self.psp, handle) {
            if self.bus.read8(at) == 0xFF {
                self.last_handle = handle;
                return Ok(at);
            }
            handle += 1;
        }
        Err(NO_HANDLES)
    }

    /// Puts a file into the system's table.
    pub(super) fn add_open(&mut self, kind: Kind, mode: u8) -> Result<usize, u16> {
        let open = Some(Open { kind, uses: 0, mode });
        if let Some(i) = self.files.iter().position(Option::is_none) {
            self.files[i] = open;
            return Ok(i);
        }
        if self.files.len() >= MAX_OPEN {
            return Err(NO_HANDLES);
        }
        self.files.push(open);
        Ok(self.files.len() - 1)
    }

    fn hand_out(&mut self, kind: Kind, mode: u8) -> Result<u16, u16> {
        let at = self.free_handle()?;
        let i = self.add_open(kind, mode)?;
        self.use_open(i);
        self.bus.write8(at, i as u8);
        Ok(self.last_handle)
    }

    pub(super) fn use_open(&mut self, i: usize) {
        if let Some(Some(open)) = self.files.get_mut(i) {
            open.uses += 1;
        }
    }

    /// Gives up one use of an open file; the last one closes it.
    pub(super) fn drop_open(&mut self, i: usize) {
        let Some(slot) = self.files.get_mut(i) else { return };
        let Some(open) = slot else { return };
        open.uses = open.uses.saturating_sub(1);
        if open.uses > 0 {
            return;
        }
        if let Kind::File { file, stamp: Some(t), .. } = &open.kind {
            let _ = file.set_modified(*t);
        }
        *slot = None;
    }

    pub(super) fn close(&mut self, handle: u16) -> Result<(), u16> {
        let i = self.index(handle)?;
        let at = self.handle_address(self.psp, handle).ok_or(INVALID_HANDLE)?;
        self.bus.write8(at, 0xFF);
        self.drop_open(i);
        Ok(())
    }

    pub(super) fn close_all(&mut self) {
        let mut handle = 0;
        while self.handle_address(self.psp, handle).is_some() {
            let _ = self.close(handle);
            handle += 1;
        }
    }

    pub(super) fn duplicate(&mut self, handle: u16) -> Result<u16, u16> {
        let i = self.index(handle)?;
        let at = self.free_handle()?;
        self.use_open(i);
        self.bus.write8(at, i as u8);
        Ok(self.last_handle)
    }

    /// Makes handle `to` lead where `from` does.
    pub(super) fn redirect(&mut self, from: u16, to: u16) -> Result<(), u16> {
        let i = self.index(from)?;
        let at = self.handle_address(self.psp, to).ok_or(INVALID_HANDLE)?;
        self.use_open(i);
        let _ = self.close(to);
        self.bus.write8(at, i as u8);
        Ok(())
    }

    // --- Files --------------------------------------------------------------------------

    pub(super) fn opened(&self, path: &[u8], mode: u8) -> Result<Kind, u16> {
        if let Some((device, _)) = device(path) {
            return Ok(Kind::Device(device));
        }
        let path = self.absolute(path)?;
        let e = self.disk.existing(&path)?;
        if e.is_dir() || mode & 3 != 0 && e.attributes & disk::READ_ONLY != 0 {
            return Err(ACCESS_DENIED);
        }
        let mut options = OpenOptions::new();
        options.read(mode & 3 != 1).write(mode & 3 != 0);
        let file = options.open(&e.path).map_err(|e| disk::error_code(&e))?;
        let drive = path[0] - b'A';
        Ok(Kind::File { file, drive, stamp: None, written: false })
    }

    pub(super) fn created(&self, path: &[u8], new: bool) -> Result<Kind, u16> {
        if let Some((device, _)) = device(path) {
            return Ok(Kind::Device(device));
        }
        let path = self.absolute(path)?;
        let place = self.disk.locate(&path)?;
        match &place.entry {
            Some(_) if new => return Err(FILE_EXISTS),
            Some(e) if e.is_dir() || e.attributes & disk::READ_ONLY != 0 => {
                return Err(ACCESS_DENIED);
            }
            None if path.contains(&b'?') => return Err(PATH_NOT_FOUND),
            _ => {}
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).truncate(true);
        // What exists has been checked not to be a symbolic link.
        if place.entry.is_some() {
            &mut options
        } else {
            options.create_new(true)
        };
        let file = options.open(&place.path).map_err(|e| disk::error_code(&e))?;
        let drive = path[0] - b'A';
        Ok(Kind::File { file, drive, stamp: None, written: true })
    }

    pub(super) fn open(&mut self, path: &[u8], mode: u8) -> Result<u16, u16> {
        let kind = self.opened(path, mode)?;
        self.hand_out(kind, mode & 3)
    }

    pub(super) fn create(&mut self, path: &[u8], new: bool) -> Result<u16, u16> {
        let kind = self.created(path, new)?;
        self.hand_out(kind, 2)
    }

    /// A new file with a name of its own in the directory `path`.
    pub(super) fn create_temporary(&mut self, path: &[u8]) -> Result<(u16, Vec<u8>), u16> {
        let start = self.bus.now as u32;
        for i in 0..1000 {
            let mut name = path.to_vec();
            if !name.is_empty() && !name.ends_with(b"\\") && !name.ends_with(b":") {
                name.push(b'\\');
            }
            name.extend(format!("{:08X}", start.wrapping_add(i)).bytes());
            match self.create(&name, true) {
                Err(FILE_EXISTS) => {}
                Err(e) => return Err(e),
                Ok(handle) => return Ok((handle, name)),
            }
        }
        Err(ACCESS_DENIED)
    }

    /// Reads from a file; None means that the console has to be waited for.
    pub(super) fn read_handle(&mut self, handle: u16, size: usize) -> Result<Option<Vec<u8>>, u16> {
        let i = self.index(handle)?;
        self.read_open(i, size)
    }

    pub(super) fn read_open(&mut self, i: usize, size: usize) -> Result<Option<Vec<u8>>, u16> {
        let Some(Some(open)) = self.files.get_mut(i) else { return Err(INVALID_HANDLE) };
        if open.mode == 1 {
            return Err(ACCESS_DENIED);
        }
        match &mut open.kind {
            Kind::Device(Device::Console) => Ok(self.read_console(size)),
            Kind::Device(..) => Ok(Some(Vec::new())),
            Kind::File { file, .. } => {
                let mut data = Vec::new();
                file.take(size as u64).read_to_end(&mut data).map_err(|_| ACCESS_DENIED)?;
                Ok(Some(data))
            }
        }
    }

    pub(super) fn write_handle(&mut self, handle: u16, data: &[u8]) -> Result<usize, u16> {
        let i = self.index(handle)?;
        self.write_open(i, data)
    }

    /// Writes to a file. Nothing to write means to cut the file here.
    pub(super) fn write_open(&mut self, i: usize, data: &[u8]) -> Result<usize, u16> {
        let Some(Some(open)) = self.files.get_mut(i) else { return Err(INVALID_HANDLE) };
        if open.mode == 0 {
            return Err(ACCESS_DENIED);
        }
        match &mut open.kind {
            Kind::Device(Device::Console) => {
                for c in data {
                    self.console(*c);
                }
            }
            Kind::Device(Device::Null) => {}
            Kind::Device(Device::Absent) => return Err(ACCESS_DENIED),
            Kind::File { file, written, .. } => {
                *written = true;
                let done = if data.is_empty() {
                    file.stream_position().and_then(|at| file.set_len(at))
                } else {
                    file.write_all(data)
                };
                // A full disk is no error to DOS: less was written than asked.
                if done.is_err() {
                    return Ok(0);
                }
            }
        }
        Ok(data.len())
    }

    pub(super) fn seek(&mut self, i: usize, from: u8, distance: u32) -> Result<u32, u16> {
        let Some(Some(open)) = self.files.get_mut(i) else { return Err(INVALID_HANDLE) };
        let Kind::File { file, .. } = &mut open.kind else { return Ok(0) };
        let signed = i64::from(distance as i32);
        let base = match from {
            0 => 0,
            1 => file.stream_position().map_err(|_| ACCESS_DENIED)?,
            2 => file.metadata().map_err(|_| ACCESS_DENIED)?.len(),
            _ => return Err(1),
        };
        let to = if from == 0 { distance.into() } else { base as i64 + signed };
        // DOS allows places before the start and fails later; none make sense.
        let to = u64::try_from(to).map_err(|_| 0x19_u16)?;
        file.seek(SeekFrom::Start(to)).map_err(|_| ACCESS_DENIED)?;
        Ok(to as u32)
    }

    // --- Directories ----------------------------------------------------------------------

    pub(super) fn delete(&mut self, path: &[u8]) -> Result<(), u16> {
        let e = self.disk.existing(&self.absolute(path)?)?;
        if e.attributes & (disk::READ_ONLY | disk::DIRECTORY) != 0 {
            return Err(ACCESS_DENIED);
        }
        fs::remove_file(&e.path).map_err(|e| disk::error_code(&e))
    }

    pub(super) fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<(), u16> {
        let (from, to) = (self.absolute(from)?, self.absolute(to)?);
        let source = self.disk.existing(&from)?;
        if from[0] != to[0] {
            return Err(OTHER_DRIVE);
        }
        let place = self.disk.locate(&to)?;
        if from.len() == 3 || to.contains(&b'?') || place.path.starts_with(&source.path) {
            return Err(ACCESS_DENIED);
        }
        if place.entry.is_some_and(|e| e.path != source.path) {
            return Err(ACCESS_DENIED);
        }
        fs::rename(&source.path, &place.path).map_err(|e| disk::error_code(&e))
    }

    pub(super) fn make_directory(&mut self, path: &[u8]) -> Result<(), u16> {
        let path = self.absolute(path)?;
        let place = self.disk.locate(&path)?;
        if place.entry.is_some() || path.contains(&b'?') || device(&path).is_some() {
            return Err(ACCESS_DENIED);
        }
        fs::create_dir(&place.path).map_err(|e| disk::error_code(&e))
    }

    pub(super) fn remove_directory(&mut self, path: &[u8]) -> Result<(), u16> {
        let path = self.absolute(path)?;
        let e = self.disk.locate(&path)?.entry.ok_or(PATH_NOT_FOUND)?;
        if !e.is_dir() || path.len() == 3 {
            return Err(ACCESS_DENIED);
        }
        if self.directories[usize::from(path[0] - b'A')] == path[3..] {
            return Err(CURRENT_DIRECTORY);
        }
        fs::remove_dir(&e.path).map_err(|_| ACCESS_DENIED)
    }

    pub(super) fn change_directory(&mut self, path: &[u8]) -> Result<(), u16> {
        let path = self.absolute(path)?;
        match self.disk.locate(&path)?.entry {
            Some(e) if e.is_dir() => {
                self.directories[usize::from(path[0] - b'A')] = path[3..].to_vec();
                Ok(())
            }
            _ => Err(PATH_NOT_FOUND),
        }
    }

    /// Everything that matches a path with wildcards.
    pub(super) fn matching(&self, path: &[u8], attributes: u8) -> Result<Vec<Entry>, u16> {
        if let Some((_, name)) = device(path) {
            let name = name.to_vec();
            let path = PathBuf::new();
            return Ok(vec![Entry { name, path, attributes: 0x40, size: 0, date: 0x21, time: 0 }]);
        }
        let path = self.absolute(path)?;
        let cut = path.iter().rposition(|c| *c == b'\\').unwrap_or(2);
        let (dir, name) = (&path[..cut.max(3).min(path.len())], &path[cut + 1..]);
        if attributes == disk::VOLUME {
            let drive = self.disk.drive(path[0]).ok_or(PATH_NOT_FOUND)?;
            let mut label = disk::bytes(&drive.label.to_uppercase());
            label.truncate(11);
            if label.is_empty() {
                return Ok(Vec::new());
            }
            if label.len() > 8 {
                label.insert(8, b'.');
            }
            let path = drive.root.clone();
            let attributes = disk::VOLUME;
            return Ok(vec![Entry { name: label, path, attributes, size: 0, date: 0x21, time: 0 }]);
        }
        let place = self.disk.locate(dir)?.entry.filter(Entry::is_dir).ok_or(PATH_NOT_FOUND)?;
        let mut all = disk::list(&place.path)?;
        if cut > 2 {
            let link = |name: &[u8]| Entry { name: name.to_vec(), ..place.clone() };
            all.splice(0..0, [link(b"."), link(b"..")]);
        }
        let pattern = disk::pattern(name);
        let special = disk::HIDDEN | disk::SYSTEM | disk::DIRECTORY;
        all.retain(|e| {
            e.attributes & special & !attributes == 0 && disk::matches(&pattern, &e.name)
        });
        Ok(all)
    }

    /// Starts a search and returns its first find.
    pub(super) fn find_first(&mut self, path: &[u8], attributes: u8) -> Result<(u16, Entry), u16> {
        let entries = self.matching(path, attributes)?;
        let first = entries.first().cloned();
        let first = first.ok_or(if path.contains(&b'*') || path.contains(&b'?') {
            NO_MORE_FILES
        } else {
            FILE_NOT_FOUND
        })?;
        self.next_search = self.next_search.wrapping_add(1);
        let id = self.next_search;
        if self.searches.len() >= MAX_SEARCHES {
            self.searches.remove(0);
        }
        self.searches.push(Search { id, entries });
        Ok((id, first))
    }

    pub(super) fn find_next(&self, id: u16, position: u16) -> Result<Entry, u16> {
        let search = self.searches.iter().find(|s| s.id == id).ok_or(NO_MORE_FILES)?;
        search.entries.get(usize::from(position)).cloned().ok_or(NO_MORE_FILES)
    }

    // --- Paths --------------------------------------------------------------------------

    /// `C:\DIR\NAME.EXT` for a path that may be relative. The last part may have wildcards.
    pub(super) fn absolute(&self, path: &[u8]) -> Result<Vec<u8>, u16> {
        let path = path.trim_ascii();
        let (drive, rest) = match path {
            [letter, b':', rest @ ..] => (letter.to_ascii_uppercase(), rest),
            _ => (b'A' + self.drive, path),
        };
        if self.disk.drive(drive).is_none() {
            return Err(PATH_NOT_FOUND);
        }
        let mut parts: Vec<Vec<u8>> = Vec::new();
        let slash = |c: &u8| *c == b'\\' || *c == b'/';
        if !rest.first().is_some_and(slash) {
            let current = &self.directories[usize::from(drive - b'A')];
            parts.extend(current.split(slash).filter(|p| !p.is_empty()).map(<[u8]>::to_vec));
        }
        let mut names = rest.split(slash).filter(|p| !p.is_empty()).peekable();
        while let Some(name) = names.next() {
            match name {
                b"." => {}
                b".." => {
                    parts.pop().ok_or(PATH_NOT_FOUND)?;
                }
                _ if names.peek().is_none() && name.iter().any(|c| b"*?".contains(c)) => {
                    let p = disk::pattern(name);
                    let mut spelled = p[..8].trim_ascii_end().to_vec();
                    let extension = p[8..].trim_ascii_end();
                    if !extension.is_empty() {
                        spelled.push(b'.');
                        spelled.extend(extension);
                    }
                    parts.push(spelled);
                }
                _ => parts.push(disk::normalize(name).ok_or(PATH_NOT_FOUND)?),
            }
        }
        let mut out = vec![drive, b':', b'\\'];
        out.extend(parts.join(&b'\\'));
        Ok(out)
    }
}
