//! Drives: the partition directories seen through 8.3 names.
//!
//! Longer names get an alias such as `LETTER~1.TXT`. Symbolic links and names that begin with
//! a dot are not shown, so that nothing outside the partitions can be reached.

use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::glyphs::{from_unicode, to_unicode};
use crate::datetime::DateTime;

pub const FILE_NOT_FOUND: u16 = 2;
pub const PATH_NOT_FOUND: u16 = 3;
pub const ACCESS_DENIED: u16 = 5;
pub const INVALID_DRIVE: u16 = 15;

pub const READ_ONLY: u8 = 1;
pub const HIDDEN: u8 = 2;
pub const SYSTEM: u8 = 4;
pub const VOLUME: u8 = 8;
pub const DIRECTORY: u8 = 0x10;
pub const ARCHIVE: u8 = 0x20;

pub struct Drive {
    pub letter: u8,
    pub root: PathBuf,
    pub label: String,
    pub capacity: u64,
}

pub struct Disk {
    pub drives: Vec<Drive>,
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// `NAME.EXT` in upper case, in code page 437.
    pub name: Vec<u8>,
    pub path: PathBuf,
    pub attributes: u8,
    pub size: u32,
    pub date: u16,
    pub time: u16,
}

pub fn error_code(e: &std::io::Error) -> u16 {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => FILE_NOT_FOUND,
        NotADirectory => PATH_NOT_FOUND,
        _ => ACCESS_DENIED,
    }
}

pub fn text(bytes: &[u8]) -> String {
    bytes.iter().map(|b| to_unicode(*b)).collect()
}

pub fn bytes(text: &str) -> Vec<u8> {
    text.chars().map(|c| from_unicode(c).unwrap_or(b'_')).collect()
}

fn allowed(c: u8) -> bool {
    c > b' ' && !b"\"*+,./:;<=>?[\\]|".contains(&c)
}

/// Upper case and cut to 8.3. None if it has characters that names cannot have.
pub fn normalize(name: &[u8]) -> Option<Vec<u8>> {
    let mut parts = name.splitn(2, |c| *c == b'.');
    let (stem, ext) = (parts.next()?, parts.next().unwrap_or_default());
    if stem.is_empty() || !stem.iter().chain(ext).all(|c| allowed(*c)) {
        return None;
    }
    let mut out = stem[..stem.len().min(8)].to_ascii_uppercase();
    if !ext.is_empty() {
        out.push(b'.');
        out.extend(ext[..ext.len().min(3)].to_ascii_uppercase());
    }
    Some(out)
}

/// The 11 characters of a directory entry, `*` spelled out as `?`.
pub fn pattern(name: &[u8]) -> [u8; 11] {
    let mut out = [b' '; 11];
    let mut fill = |part: &[u8], from: usize, to: usize| {
        for (i, o) in out[from..to].iter_mut().enumerate() {
            match part.iter().position(|c| *c == b'*') {
                Some(star) if i >= star => *o = b'?',
                _ => *o = part.get(i).map_or(b' ', u8::to_ascii_uppercase),
            }
        }
    };
    match name.iter().rposition(|c| *c == b'.') {
        _ if name == b"." || name == b".." => fill(name, 0, 8),
        Some(dot) => {
            fill(&name[..dot], 0, 8);
            fill(&name[dot + 1..], 8, 11);
        }
        None => fill(name, 0, 8),
    }
    out
}

pub fn matches(pattern: &[u8; 11], name: &[u8]) -> bool {
    let name = self::pattern(name);
    pattern.iter().zip(name).all(|(p, c)| *p == b'?' || *p == c)
}

/// Date and time as directories store them.
pub fn stamp(t: SystemTime) -> (u16, u16) {
    let t = DateTime::from_system(t);
    if t.year < 1980 {
        return (0x21, 0);
    }
    let year = (t.year - 1980).min(127) as u32;
    let date = year << 9 | t.month << 5 | t.day;
    (date as u16, (t.hour << 11 | t.minute << 5 | (t.second / 2)) as u16)
}

pub fn from_stamp(date: u16, time: u16) -> SystemTime {
    let (date, time) = (u32::from(date), u32::from(time));
    let t = DateTime {
        year: i64::from(date >> 9) + 1980,
        month: (date >> 5 & 15).clamp(1, 12),
        day: (date & 31).max(1),
        hour: 0,
        minute: 0,
        second: 0,
    };
    let seconds = (time >> 11) * 3600 + (time >> 5 & 63) * 60 + (time & 31) * 2;
    let local = t.days() * 86400 + i64::from(seconds);
    UNIX_EPOCH + Duration::from_secs((local - crate::datetime::utc_offset()).max(0) as u64)
}

pub fn attributes(m: &Metadata) -> u8 {
    let kind = if m.is_dir() { DIRECTORY } else { ARCHIVE };
    kind | if m.permissions().readonly() { READ_ONLY } else { 0 }
}

impl Entry {
    fn new(name: Vec<u8>, path: PathBuf, m: &Metadata) -> Self {
        let (date, time) = stamp(m.modified().unwrap_or(UNIX_EPOCH));
        let size = if m.is_dir() { 0 } else { m.len().min(u32::MAX.into()) as u32 };
        Self { name, path, attributes: attributes(m), size, date, time }
    }

    pub fn is_dir(&self) -> bool {
        self.attributes & DIRECTORY != 0
    }
}

/// All of a directory, sorted by name so that aliases stay the same.
pub fn list(dir: &Path) -> Result<Vec<Entry>, u16> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .map_err(|_| PATH_NOT_FOUND)?
        .flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .filter(|(name, _)| !name.starts_with('.'))
        .collect();
    files.sort();
    let short = |name: &str| {
        let raw: Option<Vec<u8>> = name.chars().map(from_unicode).collect();
        raw.filter(|r| normalize(r).is_some_and(|n| n == r.to_ascii_uppercase()))
            .map(|r| r.to_ascii_uppercase())
    };
    let mut taken: Vec<Vec<u8>> = files.iter().filter_map(|(name, _)| short(name)).collect();
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut out = Vec::new();
    for (name, path) in files {
        let Ok(m) = path.symlink_metadata() else { continue };
        if !m.is_file() && !m.is_dir() {
            continue;
        }
        let name = match short(&name) {
            // Two names that differ in case only: the second gets an alias.
            Some(n) if !seen.contains(&n) => n,
            _ => {
                let clean = |s: &str, n: usize| -> Vec<u8> {
                    let valid = s.chars().filter(|c| *c != ' ' && *c != '.');
                    let codes =
                        valid.map(|c| from_unicode(c).filter(|b| allowed(*b)).unwrap_or(b'_'));
                    codes.take(n).map(|b| b.to_ascii_uppercase()).collect()
                };
                let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
                let ext = clean(ext, 3);
                let alias = (1..).map(|n: u32| {
                    let tail = format!("~{n}");
                    let mut a = clean(stem, 8 - tail.len());
                    a.extend(tail.bytes());
                    if !ext.is_empty() {
                        a.push(b'.');
                        a.extend(&ext);
                    }
                    a
                });
                let mut alias = alias.skip_while(|a| taken.contains(a));
                let alias = alias.next().unwrap_or_default();
                taken.push(alias.clone());
                alias
            }
        };
        seen.push(name.clone());
        out.push(Entry::new(name, path, &m));
    }
    Ok(out)
}

/// Where a DOS path leads.
pub struct Place {
    /// The real path; for something new, with its 8.3 name.
    pub path: PathBuf,
    /// None if nothing is there yet.
    pub entry: Option<Entry>,
}

impl Disk {
    pub fn drive(&self, letter: u8) -> Option<&Drive> {
        self.drives.iter().find(|d| d.letter == letter.to_ascii_uppercase())
    }

    fn find(dir: &Path, name: &[u8]) -> Option<Entry> {
        // The usual spellings first; reading a large directory takes longer.
        let upper = text(name);
        for spelling in [upper.clone(), upper.to_lowercase()] {
            let path = dir.join(&spelling);
            if let Ok(m) = path.symlink_metadata() {
                return (m.is_file() || m.is_dir()).then(|| Entry::new(name.to_vec(), path, &m));
            }
        }
        list(dir).ok()?.into_iter().find(|e| e.name == name)
    }

    /// Follows an absolute path as made by `Dos::absolute`: `C:\DIR\NAME.EXT`.
    pub fn locate(&self, path: &[u8]) -> Result<Place, u16> {
        let drive = path.first().and_then(|l| self.drive(*l)).ok_or(PATH_NOT_FOUND)?;
        let mut real = drive.root.clone();
        let m = real.metadata().map_err(|_| PATH_NOT_FOUND)?;
        let mut entry = Some(Entry::new(Vec::new(), real.clone(), &m));
        let mut parts = path[2..].split(|c| *c == b'\\').filter(|p| !p.is_empty()).peekable();
        while let Some(part) = parts.next() {
            let name = normalize(part).ok_or(PATH_NOT_FOUND)?;
            entry = Self::find(&real, &name);
            match &entry {
                Some(e) if parts.peek().is_none() || e.is_dir() => real.clone_from(&e.path),
                None if parts.peek().is_none() => real.push(text(&name)),
                _ => return Err(PATH_NOT_FOUND),
            }
        }
        Ok(Place { path: real, entry })
    }

    pub fn existing(&self, path: &[u8]) -> Result<Entry, u16> {
        self.locate(path)?.entry.ok_or(FILE_NOT_FOUND)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::TempDir;

    #[test]
    fn names() {
        let n = |s: &str| normalize(s.as_bytes()).map(|v| String::from_utf8(v).unwrap());
        assert_eq!(n("readme.text"), Some("README.TEX".into()));
        assert_eq!(n("averylongname"), Some("AVERYLON".into()));
        assert_eq!((n("a.b.c"), n(".x"), n("a b"), n("a*")), (None, None, None, None));
        assert_eq!(&pattern(b"a*.?"), b"A????????  ");
        assert!(matches(&pattern(b"*.*"), b"README"));
        assert!(matches(&pattern(b"*.C"), b"A.C") && !matches(&pattern(b"*.C"), b"A.CC"));
        assert!(!matches(&pattern(b"*"), b"A.TXT") && matches(&pattern(b"?B"), b"AB"));
    }

    #[test]
    fn aliases_and_paths() {
        let dir = TempDir::new();
        let root = dir.0.clone();
        for name in ["Long File Name.text", "LONGFI~1.TEX", "small.txt", ".hidden"] {
            fs::write(root.join(name), "x").unwrap();
        }
        fs::create_dir(root.join("Sub Dir")).unwrap();
        std::os::unix::fs::symlink("/etc", root.join("LINK")).unwrap();
        let names: Vec<String> = list(&root).unwrap().iter().map(|e| text(&e.name)).collect();
        assert_eq!(names, ["LONGFI~1.TEX", "LONGFI~2.TEX", "SUBDIR~1", "SMALL.TXT"]);
        let disk = Disk {
            drives: vec![Drive {
                letter: b'C',
                root: root.clone(),
                label: "X".into(),
                capacity: 0,
            }],
        };
        let e = disk.existing(b"C:\\LONGFI~2.TEX").unwrap();
        assert_eq!(e.path, root.join("Long File Name.text"));
        assert_eq!(disk.existing(b"C:\\SMALL.TXT").unwrap().path, root.join("small.txt"));
        assert_eq!(
            disk.locate(b"C:\\SUBDIR~1\\NEW.TXT").unwrap().path,
            root.join("Sub Dir/NEW.TXT")
        );
        assert_eq!(disk.existing(b"C:\\NO\\NEW.TXT").unwrap_err(), PATH_NOT_FOUND);
        assert_eq!(disk.existing(b"C:\\NEW.TXT").unwrap_err(), FILE_NOT_FOUND);
        assert!(disk.existing(b"C:\\LINK\\PASSWD").is_err());
    }

    #[test]
    fn stamps() {
        let t = UNIX_EPOCH + Duration::from_secs(702_788_400);
        let (date, time) = stamp(t);
        assert_eq!(from_stamp(date, time), t);
        assert_eq!(stamp(UNIX_EPOCH), (0x21, 0));
    }
}
