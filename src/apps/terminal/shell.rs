//! The command interpreter behind the MS-DOS Prompt: text in, text out.

use std::collections::BTreeMap;

use crate::apps;
use crate::ctx::RealProgram;
use crate::datetime::DateTime;
use crate::fs::{self, DirEntry, FileSystem};

const MAX_TYPE: u64 = 256 * 1024;
const HOME: &str = "C:\\WINDOWS";

const HELP: &str = "\
CD [path]         Displays or changes the current directory (also CHDIR).
CLS               Clears the screen.
COPY from to      Copies files.
DATE, TIME        Displays the date or time.
DEL files         Deletes files (also ERASE).
DIR [path] [/W]   Lists the contents of a directory.
ECHO text         Displays text; add > FILE to store it.
EXIT              Closes this window.
HELP              Displays this list.
MD path           Creates a directory (also MKDIR).
RD path           Removes an empty directory (also RMDIR).
REN file name     Renames a file or directory (also RENAME).
TYPE file         Displays a text file.
VER, VOL          Displays the Windows version or the drive's label.

C:, D:, ...       Changes the current drive.
NOTEPAD, CALC...  Starts a program of this desktop.
NAME.EXE [args]   Runs a real DOS or Windows program (.EXE, .COM, .BAT).
Names may contain * and ?. Put names with spaces in quotes.";

const INTERNAL: &[&str] = &[
    "HELP", "CLS", "EXIT", "VER", "VOL", "DATE", "TIME", "ECHO", "DIR", "CD", "CHDIR", "MD",
    "MKDIR", "RD", "RMDIR", "TYPE", "DEL", "ERASE", "COPY", "REN", "RENAME",
];

/// What the window must do besides printing.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Clear,
    Exit,
    /// Not an internal command: start this program with this argument, if there is one.
    Run(String, String),
}

/// Something that waits for a yes.
enum Pending {
    Delete(Vec<String>),
    /// Source and target paths.
    Copy(Vec<(String, String)>),
}

pub struct Shell {
    drive: char,
    /// Current directory of each drive visited so far.
    dirs: BTreeMap<char, String>,
    pending: Option<Pending>,
}

/// Printed text, or an error message to print.
type Output = Result<String, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Shell {
    pub fn new(files: &FileSystem) -> Self {
        let dirs = files.canonical(HOME).ok().filter(|p| files.is_dir(p));
        Self { drive: 'C', dirs: dirs.map(|d| ('C', d)).into_iter().collect(), pending: None }
    }

    fn dir(&self, drive: char) -> String {
        self.dirs.get(&drive).cloned().unwrap_or(format!("{drive}:\\"))
    }

    pub fn prompt(&self) -> String {
        match self.pending {
            Some(Pending::Delete(_)) => "Are you sure (Y/N)?".into(),
            Some(Pending::Copy(_)) => "Overwrite existing files (Y/N)?".into(),
            None => format!("{}>", self.dir(self.drive)),
        }
    }

    /// Drops a question that was not answered.
    pub fn cancel(&mut self) {
        self.pending = None;
    }

    /// Completes a DOS path relative to the current drive and directory.
    fn absolute(&self, path: &str) -> String {
        let path = path.replace('/', "\\");
        let mut chars = path.chars();
        let (drive, rest) = match (chars.next(), chars.next()) {
            (Some(d), Some(':')) => (d.to_ascii_uppercase(), chars.as_str()),
            _ => (self.drive, path.as_str()),
        };
        if rest.starts_with('\\') {
            format!("{drive}:{rest}")
        } else {
            fs::join(&self.dir(drive), rest)
        }
    }

    /// Absolute path in its spelling on disk.
    fn locate(&self, path: &str, files: &FileSystem) -> Result<String, String> {
        files.canonical(&self.absolute(path)).map_err(text)
    }

    /// The real DOS or Windows program that a line starts, if it does. Internal commands come
    /// first, then programs of this desktop, unless the name has an extension or a path.
    pub fn program(&self, line: &str, files: &FileSystem) -> Option<RealProgram> {
        let line = line.trim();
        let (name, args) = match line.strip_prefix('"') {
            Some(rest) => rest.split_once('"')?,
            None => line.split_at(line.find([' ', '\t', '/', '>', '<', '|']).unwrap_or(line.len())),
        };
        if self.pending.is_some() || name.is_empty() {
            return None;
        }
        let path = if name.contains(['\\', ':']) {
            apps::find_program(&self.absolute(name), &[], files)
        } else {
            let ours = || apps::find(&name.to_lowercase()).is_some();
            if INTERNAL.contains(&name.to_uppercase().as_str()) || (!fs::is_program(name) && ours())
            {
                return None;
            }
            let current = self.dir(self.drive);
            let dirs = [&[current.as_str()], apps::PROGRAM_DIRS].concat();
            apps::find_program(name, &dirs, files)
        };
        let dir = Some(self.dir(self.drive)).filter(|d| files.is_dir(d));
        Some(RealProgram { path: path?, args: args.trim().into(), dir })
    }

    /// Runs one line of input.
    pub fn execute(&mut self, line: &str, files: &mut FileSystem) -> (String, Option<Action>) {
        if let Some(pending) = self.pending.take() {
            let yes = line.trim_start().starts_with(['y', 'Y']);
            let result = if yes { finish(pending, files) } else { Ok(String::new()) };
            return (result.unwrap_or_else(|e| e), None);
        }
        // The current directory may have been deleted by another program.
        for (drive, dir) in &mut self.dirs {
            while !files.is_dir(dir) && *dir != fs::parent(dir) {
                *dir = fs::parent(dir);
            }
            debug_assert!(dir.starts_with(*drive));
        }
        if files.partition(self.drive).is_none() {
            self.drive = 'C';
        }

        let (line, target) = split_redirection(line);
        let (name, rest) = split_command(line);
        let args = arguments(rest);
        let (switches, args): (Vec<String>, Vec<String>) =
            args.into_iter().partition(|a| a.starts_with('/'));
        let switches = switches.concat().to_uppercase();
        let arg = |i: usize| args.get(i).map(String::as_str);
        let need = |i: usize| arg(i).ok_or("Required parameter missing".to_string());

        let mut action = None;
        let result = match name.to_uppercase().as_str() {
            "" => Ok(String::new()),
            "HELP" | "?" => Ok(HELP.into()),
            "CLS" => {
                action = Some(Action::Clear);
                Ok(String::new())
            }
            "EXIT" => {
                action = Some(Action::Exit);
                Ok(String::new())
            }
            "VER" => Ok("\nWindows 3.1 [Version 3.10.103] Native Rust build\n".into()),
            "VOL" => Ok(self.volume(self.drive, files)),
            "DATE" => {
                let now = DateTime::now();
                Ok(format!("Current date is {:02}-{:02}-{}", now.month, now.day, now.year))
            }
            "TIME" => Ok(format!("Current time is {}", DateTime::now().time())),
            "ECHO" if rest == "." => Ok("\n".into()),
            "ECHO" if rest.trim().is_empty() => Ok("ECHO is on".into()),
            "ECHO" => Ok(rest.strip_prefix([' ', '.']).unwrap_or(rest).to_string()),
            "DIR" => self.list(arg(0).unwrap_or("."), switches.contains("/W"), files),
            // Spaces need no quotes here because there is only one parameter.
            "CD" | "CHDIR" => self.change_dir(rest.trim().trim_matches('"'), files),
            "MD" | "MKDIR" => need(0).and_then(|p| self.make_dir(p, files)),
            "RD" | "RMDIR" => need(0).and_then(|p| self.remove_dir(p, files)),
            "TYPE" => need(0).and_then(|p| self.type_file(p, files)),
            "DEL" | "ERASE" => need(0).and_then(|p| self.delete(p, files)),
            "COPY" => need(0).and_then(|p| self.copy(p, arg(1).unwrap_or("."), files)),
            "REN" | "RENAME" => {
                need(0).and_then(|p| need(1).and_then(|n| self.rename(p, n, files)))
            }
            drive if drive.len() == 2 && drive.ends_with(':') => {
                let letter = drive.chars().next().unwrap_or('C');
                if files.partition(letter).is_some() {
                    self.drive = letter;
                    Ok(String::new())
                } else {
                    Err("Invalid drive specification".into())
                }
            }
            _ => {
                action = Some(Action::Run(name.to_lowercase(), args.join(" ")));
                Ok(String::new())
            }
        };
        let output = match (result, target) {
            (Ok(out), Some((path, append))) if action.is_none() => {
                self.redirect(&out, path, append, files).err().unwrap_or_default()
            }
            (result, _) => result.unwrap_or_else(|e| e),
        };
        (output, action)
    }

    fn redirect(
        &self,
        out: &str,
        path: &str,
        append: bool,
        files: &mut FileSystem,
    ) -> Result<(), String> {
        if path.is_empty() {
            return Err("Syntax error".into());
        }
        let path = self.locate(path, files)?;
        let mut data = match append && files.exists(&path) {
            true => files.read(&path).map_err(text)?,
            false => Vec::new(),
        };
        data.extend(out.trim_end_matches('\n').replace('\n', "\r\n").bytes());
        data.extend(b"\r\n");
        files.write(&path, &data).map_err(text)
    }

    fn volume(&self, drive: char, files: &FileSystem) -> String {
        let label = files.partition(drive).map_or("", |p| p.label.as_str());
        format!("\n Volume in drive {drive} is {label}")
    }

    /// Files and directories matching a path that may end in a wildcard pattern.
    fn matching(&self, path: &str, files: &FileSystem) -> Result<(String, Vec<DirEntry>), String> {
        let path = self.absolute(path);
        let (dir, pattern) = match path.rsplit_once('\\') {
            Some((dir, name)) if name.contains(['*', '?']) => (format!("{dir}\\"), name),
            _ if files.is_dir(&path) => (path.clone(), "*"),
            Some((dir, name)) => (format!("{dir}\\"), name),
            None => (path.clone(), "*"),
        };
        let dir = files.canonical(&dir).map_err(text)?;
        if !files.is_dir(&dir) {
            return Err("Path not found".into());
        }
        let mut entries = files.list(&dir).map_err(text)?;
        entries.retain(|e| matches(pattern, &e.name));
        Ok((dir, entries))
    }

    fn list(&self, path: &str, wide: bool, files: &FileSystem) -> Output {
        let (dir, entries) = self.matching(path, files)?;
        let drive = dir.chars().next().unwrap_or('C');
        let mut out = self.volume(drive, files);
        out += &format!("\n Directory of {dir}\n\n");
        if entries.is_empty() {
            return Err(out + "File not found");
        }
        if wide {
            let show = |e: &DirEntry| {
                if e.is_dir { format!("[{}]", e.name) } else { e.name.clone() }
            };
            for row in entries.chunks(4) {
                let row: String = row.iter().map(|e| format!("{:<16} ", show(e))).collect();
                out += &format!("{}\n", row.trim_end());
            }
        } else {
            for e in &entries {
                let size = if e.is_dir { "<DIR>    ".into() } else { fs::commas(e.size) };
                let when = e.modified.map(DateTime::from_system).map_or(String::new(), |t| {
                    let half = if t.hour < 12 { 'a' } else { 'p' };
                    let (hour, year) = ((t.hour + 11) % 12 + 1, t.year.rem_euclid(100));
                    let date = format!("{:02}-{:02}-{year:02}", t.month, t.day);
                    format!("{date}  {hour:2}:{:02}{half}", t.minute)
                });
                out += &format!("{:<24} {size:>12}  {when}\n", e.name);
            }
        }
        let bytes = entries.iter().map(|e| e.size).sum();
        let count = format!("{} file(s)", entries.len());
        out += &format!("{count:>17} {:>19} bytes\n", fs::commas(bytes));
        out += &format!("{:>37} bytes free\n", fs::commas(files.free_bytes(drive)));
        Ok(out)
    }

    fn change_dir(&mut self, path: &str, files: &FileSystem) -> Output {
        if path.is_empty() {
            return Ok(self.dir(self.drive));
        }
        // "CD D:" only shows that drive's directory.
        if path.len() == 2 && path.ends_with(':') {
            return self.locate(path, files);
        }
        let path = self.locate(path, files).map_err(|_| "Invalid directory")?;
        if !files.is_dir(&path) {
            return Err("Invalid directory".into());
        }
        self.dirs.insert(path.chars().next().unwrap_or('C'), path);
        Ok(String::new())
    }

    fn make_dir(&self, path: &str, files: &mut FileSystem) -> Output {
        let path = self.locate(path, files)?;
        if files.exists(&path) {
            return Err("Directory already exists".into());
        }
        files.create_dir(&path).map_err(|_| "Unable to create directory")?;
        Ok(String::new())
    }

    fn remove_dir(&self, path: &str, files: &mut FileSystem) -> Output {
        let path = self.locate(path, files)?;
        // `list` leaves out hidden files, and `delete` would take them along.
        let empty = files.resolve(&path).ok().and_then(|p| std::fs::read_dir(p).ok());
        match empty.map(|mut entries| entries.next().is_none()) {
            Some(true) if self.dirs.values().any(|d| *d == path) => {
                Err("Attempt to remove current directory".into())
            }
            Some(true) => files.delete(&path).map(|()| String::new()).map_err(text),
            _ => Err("Invalid path, not directory,\nor directory not empty".into()),
        }
    }

    fn type_file(&self, path: &str, files: &FileSystem) -> Output {
        let path = self.locate(path, files)?;
        if files.is_dir(&path) {
            return Err("Access denied".into());
        }
        if !files.exists(&path) {
            return Err(format!("File not found - {}", fs::file_name(&path)));
        }
        if files.size(&path).map_err(text)? > MAX_TYPE {
            return Err("The file is too large to display".into());
        }
        let data = files.read(&path).map_err(text)?;
        // DOS text ends at Ctrl+Z.
        let data = data.split(|b| *b == 0x1A).next().unwrap_or_default();
        Ok(match std::str::from_utf8(data) {
            Ok(s) => s.to_string(),
            Err(_) => data.iter().map(|b| char::from(*b)).collect(),
        })
    }

    fn delete(&mut self, path: &str, files: &mut FileSystem) -> Output {
        let everything = files.is_dir(&self.absolute(path)) || path.ends_with("*.*");
        let (dir, mut entries) = self.matching(path, files)?;
        entries.retain(|e| !e.is_dir);
        if entries.is_empty() {
            return Err("File not found".into());
        }
        let paths = entries.iter().map(|e| fs::join(&dir, &e.name)).collect();
        if everything || path.ends_with('*') && entries.len() > 1 {
            self.pending = Some(Pending::Delete(paths));
            return Ok(format!("{} file(s) in {dir} will be deleted!", entries.len()));
        }
        finish(Pending::Delete(paths), files)
    }

    fn copy(&mut self, from: &str, to: &str, files: &mut FileSystem) -> Output {
        let (dir, mut entries) = self.matching(from, files)?;
        entries.retain(|e| !e.is_dir);
        if entries.is_empty() {
            return Err(format!("File not found - {from}"));
        }
        let to = self.locate(to, files)?;
        let into_dir = files.is_dir(&to);
        if !into_dir && entries.len() > 1 {
            return Err("The target of several files must be a directory".into());
        }
        let mut pairs = Vec::new();
        for e in &entries {
            let source = fs::join(&dir, &e.name);
            let target = if into_dir { fs::join(&to, &e.name) } else { to.clone() };
            let target = files.canonical(&target).map_err(text)?;
            if source == target {
                return Err("File cannot be copied onto itself".into());
            }
            pairs.push((source, target));
        }
        let existing: Vec<&str> =
            pairs.iter().filter(|p| files.exists(&p.1)).map(|p| p.1.as_str()).collect();
        if existing.is_empty() {
            return finish(Pending::Copy(pairs), files);
        }
        let out = existing.join("\n");
        self.pending = Some(Pending::Copy(pairs));
        Ok(out)
    }

    fn rename(&self, path: &str, name: &str, files: &mut FileSystem) -> Output {
        let path = self.locate(path, files)?;
        if !files.exists(&path) {
            return Err("File not found".into());
        }
        if self.dirs.values().any(|d| (d.clone() + "\\").starts_with(&(path.clone() + "\\"))) {
            return Err("Attempt to rename current directory".into());
        }
        files.rename(&path, name).map(|()| String::new()).map_err(text)
    }
}

fn finish(pending: Pending, files: &mut FileSystem) -> Output {
    match pending {
        Pending::Delete(paths) => {
            for path in &paths {
                files.delete(path).map_err(text)?;
            }
            Ok(String::new())
        }
        Pending::Copy(pairs) => {
            for (from, to) in &pairs {
                files.read(from).and_then(|data| files.write(to, &data)).map_err(text)?;
            }
            Ok(format!("{:>9} file(s) copied", pairs.len()))
        }
    }
}

/// Separates the command from its parameters, which may follow without a space: `CD\`,
/// `CD..`, `DIR/W`.
fn split_command(line: &str) -> (&str, &str) {
    let line = line.trim();
    if line.get(1..2) == Some(":") {
        return (line, "");
    }
    let end = line.find([' ', '\t', '\\', '/', '"']).unwrap_or(line.len());
    let end = match line.find('.') {
        // NOTEPAD.EXE is one word, but CD.. and ECHO. are not.
        Some(dot) if dot < end => {
            let word = line[..dot].to_uppercase();
            if ["CD", "CHDIR", "ECHO", "DIR"].contains(&word.as_str()) { dot } else { end }
        }
        _ => end,
    };
    line.split_at(end)
}

/// Splits off `> FILE` or `>> FILE`; the flag tells whether to append.
fn split_redirection(line: &str) -> (&str, Option<(&str, bool)>) {
    let mut quoted = false;
    for (at, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '>' if !quoted => {
                let rest = &line[at + 1..];
                let (append, rest) = rest.strip_prefix('>').map_or((false, rest), |r| (true, r));
                return (line[..at].trim_end(), Some((rest.trim().trim_matches('"'), append)));
            }
            _ => {}
        }
    }
    (line, None)
}

/// Splits parameters at spaces outside quotes and before each `/`.
fn arguments(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            ' ' | '\t' if !quoted => out.push(std::mem::take(&mut current)),
            '/' if !quoted => {
                out.push(std::mem::take(&mut current));
                current.push(c);
            }
            _ => current.push(c),
        }
    }
    out.push(current);
    out.retain(|a| !a.is_empty());
    out
}

/// DOS wildcards: `*` is any text, `?` any one character, `*.*` everything.
fn matches(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match (p.split_first(), n.split_first()) {
            (None, _) => n.is_empty(),
            (Some(('*', rest)), _) => (0..=n.len()).any(|i| go(rest, &n[i..])),
            (Some((a, p)), Some((b, n))) => (*a == '?' || a == b) && go(p, n),
            (Some(_), None) => false,
        }
    }
    // Names without an extension count as ending in a dot.
    let fold = |s: &str| s.to_lowercase().chars().collect::<Vec<char>>();
    let name = if name.contains('.') { name.to_string() } else { format!("{name}.") };
    let mut pattern = pattern.to_string();
    if !pattern.contains('.') {
        pattern.push_str(if pattern.ends_with('*') { ".*" } else { "." });
    }
    // Collapsed, because every star multiplies the work.
    while pattern.contains("**") {
        pattern = pattern.replace("**", "*");
    }
    pattern.len() <= 100 && go(&fold(&pattern), &fold(&name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::TempDir;

    struct Rig(Shell, FileSystem, #[allow(dead_code)] TempDir);

    impl Rig {
        fn new() -> Self {
            let dir = TempDir::new();
            let files = FileSystem::open(&dir.0).unwrap();
            Rig(Shell::new(&files), files, dir)
        }

        fn run(&mut self, line: &str) -> String {
            self.0.execute(line, &mut self.1).0
        }

        /// Runs a command that should print nothing.
        fn quiet(&mut self, line: &str) {
            assert_eq!(self.run(line), "", "{line}");
        }
    }

    #[test]
    fn relative_and_absolute_paths() {
        let mut t = Rig::new();
        assert_eq!(t.0.prompt(), "C:\\WINDOWS>");
        for (path, want) in [
            ("WIN.INI", "C:\\WINDOWS\\WIN.INI"),
            ("system/x.drv", "C:\\WINDOWS\\SYSTEM\\x.drv"),
            ("..", "C:\\"),
            ("..\\readme.txt", "C:\\README.TXT"),
            ("\\", "C:\\"),
            ("\\config.sys", "C:\\CONFIG.SYS"),
            ("..\\..\\..", "C:\\"),
            (".", "C:\\WINDOWS"),
            ("d:source", "D:\\SOURCE"),
            ("e:\\documents\\..\\pictures", "E:\\PICTURES"),
            ("C:", "C:\\WINDOWS"),
        ] {
            assert_eq!(t.0.locate(path, &t.1).as_deref(), Ok(want), "{path}");
        }
        assert!(t.0.locate("q:\\x", &t.1).is_err());
        t.quiet("cd d:\\source"); // does not change the drive
        assert_eq!(t.0.prompt(), "C:\\WINDOWS>");
        assert_eq!(t.0.locate("d:hello.c", &t.1).unwrap(), "D:\\SOURCE\\HELLO.C");
    }

    #[test]
    fn navigation() {
        let mut t = Rig::new();
        t.quiet("cd..");
        assert_eq!(t.0.prompt(), "C:\\>");
        t.quiet("cd windows\\temp");
        t.quiet("CD\\");
        assert_eq!(t.run("cd nowhere"), "Invalid directory");
        assert_eq!(t.run("cd readme.txt"), "Invalid directory");
        t.quiet("e:");
        t.quiet("cd documents");
        assert_eq!(t.run("cd"), "E:\\DOCUMENTS");
        assert_eq!(t.run("x:"), "Invalid drive specification");
        // The directory and then the whole drive disappear.
        t.1.delete("E:\\DOCUMENTS").unwrap();
        t.quiet("");
        assert_eq!(t.0.prompt(), "E:\\>");
        t.1.delete_partition('E').unwrap();
        t.quiet("");
        assert_eq!(t.0.prompt(), "C:\\>");
    }

    #[test]
    fn listing() {
        let mut t = Rig::new();
        let out = t.run("dir \\");
        assert!(out.contains("Directory of C:\\\n") && out.contains("WIN31"), "{out}");
        assert!(out.contains("WINDOWS") && out.contains("<DIR>") && out.contains("4 file(s)"));
        assert!(t.run("dir *.ini").contains("2 file(s)"));
        assert!(t.run("dir win.ini").contains("1 file(s)"));
        assert!(t.run("dir *.xyz").ends_with("File not found"));
        assert_eq!(t.run("dir nowhere\\*.*"), "Path not found");
        assert!(t.run("dir/w").contains("[TEMP]"));
    }

    #[test]
    fn files_and_directories() {
        let mut t = Rig::new();
        t.quiet("e:");
        t.quiet("md \"My Files\"");
        assert_eq!(t.run("md \"My Files\""), "Directory already exists");
        t.quiet("cd My Files");
        t.quiet("echo hello > a.txt");
        t.quiet("echo world >> A.TXT");
        assert_eq!(t.run("type a.txt"), "hello\r\nworld\r\n");
        assert!(t.run("copy a.txt b.txt").ends_with("1 file(s) copied"));
        assert_eq!(t.run("copy a.txt a.txt"), "File cannot be copied onto itself");
        t.quiet("ren b.txt c.txt");
        t.quiet("echo new > a.txt");
        // Overwriting needs a yes.
        t.run("copy a.txt c.txt");
        assert_eq!(t.0.prompt(), "Overwrite existing files (Y/N)?");
        t.quiet("n");
        assert_eq!(t.run("type c.txt"), "hello\r\nworld\r\n");
        t.run("copy a.txt c.txt");
        t.run("y");
        assert_eq!(t.run("type c.txt"), "new\r\n");
        assert!(t.run("copy *.txt \\documents").ends_with("2 file(s) copied"));
        assert!(t.run("copy *.txt nowhere").contains("must be a directory"));
        t.quiet("cd ..");
        assert!(t.run("rd \"My Files\"").contains("not empty"));
        t.run("del \"My Files\"");
        assert_eq!(t.0.prompt(), "Are you sure (Y/N)?");
        t.quiet("yes");
        t.quiet("rd \"My Files\"");
        t.quiet("del documents\\a.txt");
        assert_eq!(t.run("del documents\\a.txt"), "File not found");
        assert!(t.run("rd documents").contains("not empty"));
        assert_eq!(t.run("rd"), "Required parameter missing");
        assert_eq!(t.run("type nope"), "File not found - nope");
    }

    #[test]
    fn hidden_files_protect_their_directory() {
        let mut t = Rig::new();
        t.quiet("md e:\\x");
        std::fs::write(t.1.resolve("E:\\x").unwrap().join(".keep"), "").unwrap();
        assert!(t.run("rd e:\\x").contains("not empty"));
        assert!(t.1.exists("E:\\x"));
        t.quiet("md \\windows\\y");
        t.quiet("cd y");
        assert!(t.run("rd ..\\y").contains("current directory"));
        assert!(t.run("ren \\windows z").contains("current directory"));
    }

    #[test]
    fn actions() {
        let mut t = Rig::new();
        let mut run = |line: &str| t.0.execute(line, &mut t.1).1;
        assert_eq!(run("Cls"), Some(Action::Clear));
        assert_eq!(run("exit"), Some(Action::Exit));
        let run_action = |a: &str, b: &str| Some(Action::Run(a.into(), b.into()));
        assert_eq!(run("Notepad.exe c:\\x"), run_action("notepad.exe", "c:\\x"));
        assert_eq!(run("foo"), run_action("foo", ""));
        assert_eq!(run("é: é\"/>"), run_action("é:", "é/>"));
        assert_eq!(t.run("ECHO."), "\n");
        assert_eq!(t.run("echo  Hi, There"), " Hi, There");
        assert!(t.run("ver").contains("Version 3.10.103"));
    }

    #[test]
    fn real_programs() {
        let mut t = Rig::new();
        let program = |t: &Rig, line: &str| {
            t.0.program(line, &t.1).map(|p| format!("{} [{}] {}", p.path, p.args, p.dir.unwrap()))
        };
        for path in [
            "C:\\WINDOWS\\DIR.COM",
            "C:\\WINDOWS\\CALC.EXE",
            "C:\\WINDOWS\\MSD.EXE",
            "D:\\GAMES\\MY GAME.EXE",
            "D:\\GAMES\\GO.BAT",
        ] {
            t.1.write(path, b"x").unwrap();
        }
        let expect = |s: &str| Some(s.to_string());
        assert_eq!(program(&t, "dir"), None);
        assert_eq!(program(&t, "dir.com /w"), expect("C:\\WINDOWS\\DIR.COM [/w] C:\\WINDOWS"));
        assert_eq!(program(&t, "calc"), None, "ours");
        assert_eq!(program(&t, "calc.exe"), expect("C:\\WINDOWS\\CALC.EXE [] C:\\WINDOWS"));
        assert_eq!(program(&t, "msd"), expect("C:\\WINDOWS\\MSD.EXE [] C:\\WINDOWS"));
        t.quiet("d:");
        assert_eq!(program(&t, "go"), None);
        assert_eq!(program(&t, "games\\go a/b"), expect("D:\\GAMES\\GO.BAT [a/b] D:\\"));
        assert_eq!(program(&t, "\"\\games\\my game\""), expect("D:\\GAMES\\MY GAME.EXE [] D:\\"));
        t.quiet("cd games");
        assert_eq!(program(&t, "go /x"), expect("D:\\GAMES\\GO.BAT [/x] D:\\GAMES"));
        assert_eq!(program(&t, "readme.txt"), None);
    }

    #[test]
    fn wildcards() {
        for (pattern, name, want) in [
            ("*.*", "README", true),
            ("*", "a.b", true),
            ("*.txt", "A.TXT", true),
            ("*.txt", "A.TXTX", false),
            ("?.c", "ab.c", false),
            ("a*c.?", "abc.h", true),
            ("readme", "README", true),
            ("readme", "README.TXT", false),
            ("*.", "README", true),
            ("*.", "A.B", false),
        ] {
            assert_eq!(matches(pattern, name), want, "{pattern} {name}");
        }
    }
}
