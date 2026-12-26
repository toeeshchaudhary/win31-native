//! Virtual partitions: each DOS drive letter is a real directory below the data root.
//!
//! All paths taken and returned here are DOS paths (`C:\WINDOWS\WIN.INI`). They are resolved
//! case-insensitively, can never climb out of their partition, and never follow symlinks.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::{json, seed};

const TABLE: &str = "partitions.json";
const MB: u64 = 1024 * 1024;
pub const DEFAULT_CAPACITY: u64 = 40 * MB;
/// How long a measured partition size may be reused.
const USAGE_TTL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Partition {
    pub letter: char,
    pub label: String,
    /// Nominal size in bytes; writes beyond it fail like a full disk.
    pub capacity: u64,
}

#[derive(Clone, Debug)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// A failure, worded for a message box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsError(String);

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<io::Error> for FsError {
    fn from(e: io::Error) -> Self {
        FsError(match e.kind() {
            io::ErrorKind::NotFound => "The file or directory was not found.".into(),
            io::ErrorKind::PermissionDenied => "Access denied.".into(),
            io::ErrorKind::AlreadyExists => "A file with that name already exists.".into(),
            io::ErrorKind::StorageFull => "The disk is full.".into(),
            _ => format!("Disk error: {e}."),
        })
    }
}

pub type Result<T> = std::result::Result<T, FsError>;

fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(FsError(msg.into()))
}

pub struct FileSystem {
    root: PathBuf,
    partitions: Vec<Partition>,
    usage: RefCell<HashMap<char, (Instant, u64)>>,
    generation: u64,
}

impl FileSystem {
    /// Opens the data root, creating and seeding the default partitions if there are none.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        let mut this =
            Self { root, partitions: Vec::new(), usage: RefCell::default(), generation: 0 };
        let table = this.root.join(TABLE);
        let text = match fs::read_to_string(&table) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        match text.as_deref().map(parse_table) {
            Some(Some(parts)) => this.partitions = parts,
            damaged => {
                // Never discard an unreadable table: set it aside, then rebuild from directories.
                if damaged.is_some() {
                    fs::rename(&table, this.root.join("partitions.bad"))?;
                }
                this.partitions = this.scan();
                if this.partitions.is_empty() {
                    seed::seed(&mut this)?;
                }
                this.save_table()?;
            }
        }
        for p in &this.partitions {
            fs::create_dir_all(this.partition_dir(p.letter))?;
        }
        Ok(this)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Changes whenever something is modified through this object, so views know to refresh.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Notes that something else, such as a DOS program, may have changed files.
    pub fn refresh(&mut self) {
        self.changed();
    }

    // --- Partitions ---------------------------------------------------------------------

    pub fn partitions(&self) -> &[Partition] {
        &self.partitions
    }

    pub fn partition(&self, letter: char) -> Option<&Partition> {
        self.partitions.iter().find(|p| p.letter == letter.to_ascii_uppercase())
    }

    /// Creates a partition on the next free letter from C: and returns that letter.
    pub fn create_partition(&mut self, label: &str) -> Result<char> {
        let label = clean_label(label)?;
        let Some(letter) = ('C'..='Z').find(|l| self.partition(*l).is_none()) else {
            return err("There are no free drive letters.");
        };
        let dir = self.partition_dir(letter);
        // Refuse to adopt a stray directory: its contents would silently appear on the drive.
        fs::create_dir(&dir).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => {
                FsError(format!("The directory {} already exists.", dir.display()))
            }
            _ => e.into(),
        })?;
        self.partitions.push(Partition { letter, label, capacity: DEFAULT_CAPACITY });
        self.partitions.sort_by_key(|p| p.letter);
        self.save_table()?;
        self.changed();
        Ok(letter)
    }

    pub fn set_label(&mut self, letter: char, label: &str) -> Result<()> {
        let label = clean_label(label)?;
        self.partition_mut(letter)?.label = label;
        self.save_table()?;
        self.changed();
        Ok(())
    }

    /// Deletes a partition and everything on it. C: holds the system and is protected.
    pub fn delete_partition(&mut self, letter: char) -> Result<()> {
        let letter = self.check_removable(letter)?;
        let dir = self.partition_dir(letter);
        if dir.is_symlink() {
            fs::remove_file(&dir)?; // only the link; its target is not ours
        } else {
            fs::remove_dir_all(&dir)?;
        }
        self.partitions.retain(|p| p.letter != letter);
        self.save_table()?;
        self.changed();
        Ok(())
    }

    /// Erases all files on a partition but keeps the partition itself.
    pub fn format_partition(&mut self, letter: char) -> Result<()> {
        let letter = self.check_removable(letter)?;
        let dir = self.partition_dir(letter);
        if dir.is_symlink() {
            return err("This drive is a link to another directory and cannot be formatted.");
        }
        self.changed();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
            } else {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }

    pub fn used_bytes(&self, letter: char) -> u64 {
        let letter = letter.to_ascii_uppercase();
        if let Some((at, size)) = self.usage.borrow().get(&letter)
            && at.elapsed() < USAGE_TTL
        {
            return *size;
        }
        let size = dir_size(&self.partition_dir(letter));
        self.usage.borrow_mut().insert(letter, (Instant::now(), size));
        size
    }

    pub fn free_bytes(&self, letter: char) -> u64 {
        let capacity = self.partition(letter).map_or(0, |p| p.capacity);
        capacity.saturating_sub(self.used_bytes(letter))
    }

    // --- Files --------------------------------------------------------------------------

    /// Directories first, then files, each sorted by name.
    pub fn list(&self, path: &str) -> Result<Vec<DirEntry>> {
        let mut entries = Vec::new();
        for entry in fs::read_dir(self.resolve(path)?)? {
            let entry = entry?;
            let (Ok(name), Ok(meta)) = (entry.file_name().into_string(), entry.metadata()) else {
                continue;
            };
            if name.starts_with('.') || meta.is_symlink() {
                continue;
            }
            let size = if meta.is_file() { meta.len() } else { 0 };
            let modified = meta.modified().ok();
            entries.push(DirEntry { name, is_dir: meta.is_dir(), size, modified });
        }
        entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
        Ok(entries)
    }

    pub fn exists(&self, path: &str) -> bool {
        self.resolve(path).is_ok_and(|p| p.exists())
    }

    pub fn is_dir(&self, path: &str) -> bool {
        self.resolve(path).is_ok_and(|p| p.is_dir())
    }

    pub fn size(&self, path: &str) -> Result<u64> {
        Ok(fs::metadata(self.resolve(path)?)?.len())
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        let real = self.resolve(path)?;
        if real.is_dir() {
            return err(format!("{path} is a directory."));
        }
        Ok(fs::read(real)?)
    }

    /// Creates or replaces a file. The old contents survive if writing fails.
    pub fn write(&mut self, path: &str, data: &[u8]) -> Result<()> {
        let (letter, _) = split(path)?;
        let real = self.resolve(path)?;
        if real.is_dir() || path.ends_with(['\\', '/', ':']) {
            return err(format!("{path} is a directory."));
        }
        let old = fs::metadata(&real).map_or(0, |m| m.len());
        if data.len() as u64 > self.free_bytes(letter) + old {
            return err(format!("There is not enough space on drive {letter}:."));
        }
        let mut temp = real.clone().into_os_string();
        temp.push(".~tmp");
        let temp = PathBuf::from(temp);
        let result = fs::write(&temp, data).and_then(|()| fs::rename(&temp, &real));
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        self.changed();
        Ok(result?)
    }

    /// Creates an empty file, failing if it already exists.
    pub fn create_file(&mut self, path: &str) -> Result<()> {
        if self.exists(path) {
            return err("A file with that name already exists.");
        }
        self.write(path, b"")
    }

    pub fn create_dir(&mut self, path: &str) -> Result<()> {
        fs::create_dir(self.resolve(path)?)?;
        self.changed();
        Ok(())
    }

    /// Deletes a file, or a directory with everything in it.
    pub fn delete(&mut self, path: &str) -> Result<()> {
        if split(path)?.1.is_empty() {
            return err("Cannot delete the root directory.");
        }
        let real = self.resolve(path)?;
        self.changed();
        if real.is_dir() {
            fs::remove_dir_all(real)?
        } else {
            fs::remove_file(real)?
        }
        Ok(())
    }

    /// Renames within the same directory.
    pub fn rename(&mut self, path: &str, new_name: &str) -> Result<()> {
        if split(path)?.1.is_empty() {
            return err("Cannot rename the root directory.");
        }
        check_name(new_name)?;
        let from = self.resolve(path)?;
        let to = self.resolve(&join(&parent(path), new_name))?;
        if to.exists() && to != from {
            return err("A file with that name already exists.");
        }
        // `to` resolves to `from` for case-only renames, so take the typed spelling.
        fs::rename(&from, from.with_file_name(new_name))?;
        self.changed();
        Ok(())
    }

    /// Maps a DOS path to the real one. Missing components keep their typed spelling.
    pub fn resolve(&self, path: &str) -> Result<PathBuf> {
        let (letter, parts) = split(path)?;
        if self.partition(letter).is_none() {
            return err(format!("Drive {letter}: does not exist."));
        }
        let mut real = self.partition_dir(letter);
        for part in parts {
            real.push(find_name(&real, part));
            if real.is_symlink() {
                return err("Access denied.");
            }
        }
        Ok(real)
    }

    /// Display form of a path: upper case drive, backslashes, no `.` or `..`, and the spelling
    /// used on disk for everything that exists.
    pub fn canonical(&self, path: &str) -> Result<String> {
        let real = self.resolve(path)?;
        let (letter, _) = split(path)?;
        let inside = real.strip_prefix(self.partition_dir(letter)).unwrap_or(Path::new(""));
        let parts: Vec<_> = inside.iter().map(|p| p.to_string_lossy()).collect();
        Ok(format!("{letter}:\\{}", parts.join("\\")))
    }

    // --- Internals ----------------------------------------------------------------------

    fn partition_dir(&self, letter: char) -> PathBuf {
        self.root.join(letter.to_ascii_uppercase().to_string())
    }

    fn partition_mut(&mut self, letter: char) -> Result<&mut Partition> {
        let letter = letter.to_ascii_uppercase();
        match self.partitions.iter_mut().find(|p| p.letter == letter) {
            Some(p) => Ok(p),
            None => err(format!("Drive {letter}: does not exist.")),
        }
    }

    /// Fails for C:, which must be neither deleted nor formatted. Returns the upper case letter.
    pub fn check_removable(&self, letter: char) -> Result<char> {
        match self.partition(letter) {
            None => err(format!("Drive {letter}: does not exist.")),
            Some(p) if p.letter == 'C' => {
                err("Drive C: contains Windows and cannot be deleted or formatted.")
            }
            Some(p) => Ok(p.letter),
        }
    }

    fn changed(&mut self) {
        self.usage.borrow_mut().clear();
        self.generation += 1;
    }

    /// Single-letter directories, used when the table is missing or damaged.
    fn scan(&self) -> Vec<Partition> {
        ('C'..='Z')
            .filter(|l| self.partition_dir(*l).is_dir())
            .map(|letter| Partition {
                letter,
                label: default_label(letter).into(),
                capacity: DEFAULT_CAPACITY,
            })
            .collect()
    }

    fn save_table(&self) -> Result<()> {
        let rows: Vec<String> = self
            .partitions
            .iter()
            .map(|p| {
                format!(
                    "    {{ \"letter\": \"{}\", \"label\": {}, \"capacity\": {} }}",
                    p.letter,
                    json::quote(&p.label),
                    p.capacity
                )
            })
            .collect();
        let text = format!("{{\n  \"partitions\": [\n{}\n  ]\n}}\n", rows.join(",\n"));
        let temp = self.root.join("partitions.json.tmp");
        fs::write(&temp, text)?;
        Ok(fs::rename(temp, self.root.join(TABLE))?)
    }
}

fn default_label(letter: char) -> &'static str {
    match letter {
        'C' => "WIN31",
        'D' => "APPS",
        'E' => "DATA",
        _ => "UNLABELED",
    }
}

fn parse_table(text: &str) -> Option<Vec<Partition>> {
    let doc = json::parse(text)?;
    let mut parts: Vec<Partition> = Vec::new();
    for row in doc.get("partitions")?.as_array()? {
        let letter = row.get("letter")?.as_str()?.parse::<char>().ok()?.to_ascii_uppercase();
        if !letter.is_ascii_uppercase() || parts.iter().any(|p| p.letter == letter) {
            return None;
        }
        let label = row.get("label").and_then(|l| l.as_str()).unwrap_or(default_label(letter));
        let capacity = row.get("capacity").and_then(|c| c.as_u64()).unwrap_or(DEFAULT_CAPACITY);
        parts.push(Partition { letter, label: label.into(), capacity });
    }
    parts.sort_by_key(|p| p.letter);
    parts.iter().any(|p| p.letter == 'C').then_some(parts)
}

fn clean_label(label: &str) -> Result<String> {
    let label = label.trim().to_uppercase();
    if label.is_empty() {
        return err("Please type a label for the partition.");
    }
    if label.chars().count() > 11 {
        return err("A label can have at most 11 characters.");
    }
    if label.chars().any(|c| c.is_control() || "\\/:*?\"<>|".contains(c)) {
        return err("The label contains invalid characters.");
    }
    Ok(label)
}

fn check_name(name: &str) -> Result<()> {
    let bad = |c: char| c.is_control() || "\\/:*?\"<>|".contains(c);
    if name.trim().is_empty() || name.starts_with('.') || name.contains(bad) || name.len() > 200 {
        return err(format!("\"{name}\" is not a valid file name."));
    }
    Ok(())
}

/// Splits into upper case drive letter and sanitised components, applying `.` and `..`.
fn split(path: &str) -> Result<(char, Vec<&str>)> {
    let path = path.trim();
    let mut chars = path.chars();
    let (Some(letter), Some(':')) = (chars.next(), chars.next()) else {
        return err(format!("\"{path}\" is not a full path. Example: C:\\README.TXT"));
    };
    if !letter.is_ascii_alphabetic() {
        return err(format!("\"{path}\" is not a valid path."));
    }
    let mut parts = Vec::new();
    for part in chars.as_str().split(['\\', '/']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => {
                check_name(name)?;
                parts.push(name);
            }
        }
    }
    Ok((letter.to_ascii_uppercase(), parts))
}

/// The on-disk spelling of `name` inside `dir`, ignoring case.
fn find_name(dir: &Path, name: &str) -> String {
    if dir.join(name).symlink_metadata().is_ok() {
        return name.to_string();
    }
    let wanted = name.to_lowercase();
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .find(|n| n.to_lowercase() == wanted)
        .unwrap_or_else(|| name.to_string())
}

fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.metadata() {
            Ok(m) if m.is_dir() => total += dir_size(&entry.path()),
            Ok(m) if m.is_file() => total += m.len(),
            _ => {}
        }
    }
    total
}

// --- DOS path helpers -------------------------------------------------------------------

pub fn join(dir: &str, name: &str) -> String {
    format!("{}\\{name}", dir.trim_end_matches('\\'))
}

/// Containing directory; the root is its own parent.
pub fn parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('\\');
    match trimmed.rfind('\\') {
        Some(at) if at > 2 => trimmed[..at].to_string(),
        _ => format!("{}\\", trimmed.get(..2).unwrap_or("C:")),
    }
}

/// Last component of a path.
pub fn file_name(path: &str) -> &str {
    path.trim_end_matches('\\').rsplit('\\').next().unwrap_or(path)
}

/// Upper case extension without the dot, or "".
pub fn extension(path: &str) -> String {
    file_name(path).rsplit_once('.').map_or(String::new(), |(_, e)| e.to_ascii_uppercase())
}

/// Whether a file is a DOS or Windows program, by its extension.
pub fn is_program(path: &str) -> bool {
    matches!(extension(path).as_str(), "EXE" | "COM" | "BAT")
}

/// `1,234,567`
pub fn commas(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `12,345KB`, rounded up like File Manager does.
pub fn kilobytes(bytes: u64) -> String {
    format!("{}KB", commas(bytes.div_ceil(1024)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::TempDir;

    fn open(dir: &TempDir) -> FileSystem {
        FileSystem::open(&dir.0).unwrap()
    }

    #[test]
    fn seeds_defaults_and_reopens() {
        let dir = TempDir::new();
        let fs = open(&dir);
        let names: Vec<_> = fs.partitions().iter().map(|p| (p.letter, p.label.as_str())).collect();
        assert_eq!(names, [('C', "WIN31"), ('D', "APPS"), ('E', "DATA")]);
        for file in [
            "C:\\WINDOWS\\WIN.INI",
            "C:\\AUTOEXEC.BAT",
            "D:\\SOURCE\\HELLO.C",
            "E:\\DOCUMENTS\\WELCOME.TXT",
            "E:\\PICTURES\\MARBLE.BMP",
        ] {
            assert!(!fs.read(file).unwrap().is_empty(), "{file}");
        }
        assert_eq!(open(&dir).partitions(), fs.partitions());
    }

    #[test]
    fn deleted_seed_files_stay_deleted() {
        let dir = TempDir::new();
        open(&dir).delete("C:\\README.TXT").unwrap();
        assert!(!open(&dir).exists("C:\\README.TXT"));
    }

    #[test]
    fn paths_cannot_escape() {
        let dir = TempDir::new();
        let mut fs = open(&dir);
        let root = dir.0.join("C");
        for p in ["C:\\..\\..\\etc", "c:/../../etc", "C:\\WINDOWS\\..\\..\\..\\etc"] {
            assert_eq!(fs.resolve(p).unwrap(), root.join("etc"), "{p}");
        }
        for p in ["/etc/passwd", "", "C", "Q:\\X", "C:\\a:b", "C:\\a\0b", "\u{e9}:\\x", "1:\\"] {
            assert!(fs.resolve(p).is_err(), "{p}");
        }
        std::os::unix::fs::symlink("/etc", root.join("LINK")).unwrap();
        assert!(fs.read("C:\\LINK\\passwd").is_err());
        assert!(fs.write("C:\\LINK\\x", b"").is_err());
        assert!(fs.list("C:\\").unwrap().iter().all(|e| e.name != "LINK"));
        assert!(fs.rename("C:\\README.TXT", "..\\X").is_err());
        assert!(fs.delete("C:\\WINDOWS\\..").is_err());
    }

    #[test]
    fn file_operations() {
        let dir = TempDir::new();
        let mut fs = open(&dir);
        fs.create_dir("E:\\Work").unwrap();
        assert_eq!(fs.canonical("c:/a/../b//c").unwrap(), "C:\\b\\c");
        assert_eq!(fs.canonical("d:").unwrap(), "D:\\");
        fs.write("e:\\WORK\\Note.txt", b"hi").unwrap();
        assert!(dir.0.join("E/Work/Note.txt").is_file());
        assert_eq!(fs.read("E:\\work\\NOTE.TXT").unwrap(), b"hi");
        assert!(fs.create_file("E:\\WORK\\NOTE.TXT").is_err());
        assert!(fs.write("E:\\WORK", b"").is_err());
        assert_eq!(fs.canonical("e:/WORK/note.TXT").unwrap(), "E:\\Work\\Note.txt");
        fs.rename("E:\\Work\\Note.txt", "NOTE.TXT").unwrap();
        fs.create_file("E:\\WORK\\B.TXT").unwrap();
        assert!(fs.rename("E:\\WORK\\B.TXT", "note.txt").is_err());
        let names: Vec<_> =
            fs.list("E:\\").unwrap().into_iter().map(|e| (e.name, e.is_dir)).collect();
        assert_eq!(names[0], ("DOCUMENTS".into(), true));
        assert_eq!(fs.list("E:\\WORK").unwrap().len(), 2);
        fs.delete("E:\\WORK").unwrap();
        assert!(!fs.exists("E:\\WORK"));
    }

    #[test]
    fn partition_life_cycle() {
        let dir = TempDir::new();
        let mut fs = open(&dir);
        assert_eq!(fs.create_partition("games \"1\"").ok(), None);
        assert_eq!(fs.create_partition(" games ").unwrap(), 'F');
        assert_eq!(fs.partition('f').unwrap().label, "GAMES");
        fs.write("F:\\A.TXT", &[7; 1000]).unwrap();
        assert_eq!(fs.used_bytes('F'), 1000);
        assert_eq!(fs.free_bytes('F'), DEFAULT_CAPACITY - 1000);
        fs.partition_mut('F').unwrap().capacity = 1500;
        assert!(fs.write("F:\\B.TXT", &[0; 600]).is_err());
        fs.write("F:\\A.TXT", &[0; 1400]).unwrap();
        fs.format_partition('F').unwrap();
        assert_eq!(fs.used_bytes('F'), 0);
        fs.delete_partition('D').unwrap();
        assert_eq!(fs.create_partition("NEW").unwrap(), 'D');
        assert_eq!(open(&dir).partitions().len(), 4);
        assert!(fs.delete_partition('C').is_err());
        assert!(fs.format_partition('c').is_err());
    }

    #[test]
    fn damaged_table_is_rebuilt() {
        let dir = TempDir::new();
        open(&dir).create_partition("X").unwrap();
        std::fs::write(dir.0.join(TABLE), "{ oops").unwrap();
        assert_eq!(open(&dir).partitions().len(), 4);
        assert!(dir.0.join("partitions.bad").exists());
    }

    #[test]
    fn helpers() {
        assert_eq!(join("C:\\", "A"), "C:\\A");
        assert_eq!(join("C:\\A", "B"), "C:\\A\\B");
        assert_eq!(parent("C:\\A\\B"), "C:\\A");
        assert_eq!(parent("C:\\A"), "C:\\");
        assert_eq!(parent("C:\\"), "C:\\");
        assert_eq!(file_name("C:\\A\\b.txt"), "b.txt");
        assert_eq!(extension("C:\\A.B\\readme"), "");
        assert_eq!(extension("C:\\a.txt"), "TXT");
        assert_eq!((commas(0), commas(1234567)), ("0".into(), "1,234,567".into()));
    }
}
