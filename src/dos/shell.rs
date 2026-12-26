//! The command interpreter: prompt, batch files and built-in commands.
//!
//! It is a program with a memory block and handles like others, but its code is one trap in a
//! loop. Each trap runs one step here, so that programs can be started and keys waited for in
//! between.

use std::collections::VecDeque;

use super::Machine;
use super::disk::{self, Entry, bytes, text};
use super::files::{Device, Kind};
use super::process::{End, Launch};
use crate::ctx::RealProgram;

/// Batch files calling each other deeper than this are stopped.
const MAX_DEPTH: usize = 32;
const COMMANDS: &[&str] = &[
    "BREAK", "CALL", "CD", "CHDIR", "CHOICE", "CLS", "COPY", "DATE", "DEL", "DIR", "ECHO", "ERASE",
    "EXIT", "FOR", "GOTO", "HELP", "IF", "LH", "LOADHIGH", "MD", "MEM", "MKDIR", "MORE", "PATH",
    "PAUSE", "PROMPT", "RD", "REM", "REN", "RENAME", "RMDIR", "SET", "SHIFT", "TIME", "TRUENAME",
    "TYPE", "VER", "VERIFY", "VOL",
];

struct Batch {
    lines: Vec<String>,
    next: usize,
    /// %0, %1 and so on.
    arguments: Vec<String>,
    /// Made by us to start a program: neither replaced nor ended by Ctrl+C.
    fixed: bool,
}

struct Job {
    line: String,
    input: Option<String>,
    /// File, and whether to append to it.
    output: Option<(String, bool)>,
    /// A file between two commands of a pipe, to be deleted afterwards.
    temporary: Option<String>,
}

/// What the interpreter is waiting for.
enum State {
    Ready,
    /// The prompt is shown and a line is typed.
    Prompt,
    AnyKey,
    /// Lines to show page by page.
    Pages(VecDeque<Vec<u8>>),
    /// Typed text goes to this handle.
    CopyConsole(u16),
    /// Deleting all of a directory waits for a yes.
    Confirm(String),
    /// Keys that CHOICE accepts, and when to take which by itself.
    Choice(String, Option<(u64, u8)>),
}

/// How the shell goes on after a step.
enum Action {
    Continue,
    Exit,
    Run { path: Vec<u8>, tail: Vec<u8> },
}

type Outcome = Result<Action, String>;

pub struct Shell {
    pub psp: u16,
    variables: Vec<(String, String)>,
    batches: Vec<Batch>,
    queue: VecDeque<Job>,
    state: State,
    /// Leaves when there is nothing more to do.
    once: bool,
    greeting: bool,
    echo: bool,
    errorlevel: u8,
    /// Copies of standard input and output while they are redirected.
    saved: [Option<u16>; 2],
    temporary: Option<String>,
}

fn message(error: u16) -> String {
    match error {
        2 | 18 => "File not found",
        3 => "Path not found",
        4 => "Too many open files",
        5 => "Access denied",
        8 => "Program too big to fit in memory",
        11 => "Bad format",
        15 => "Invalid drive specification",
        16 => "Attempt to remove current directory",
        17 => "Not same device",
        _ => "Error",
    }
    .into()
}

/// Splits at blanks, and cuts off `/X` switches, which are returned in upper case.
fn arguments(rest: &str) -> (Vec<String>, Vec<String>) {
    let (mut names, mut switches) = (Vec::new(), Vec::new());
    for word in rest.split([' ', '\t', ',', ';', '=']).filter(|w| !w.is_empty()) {
        let mut parts = word.split('/');
        names.extend(parts.next().filter(|p| !p.is_empty()).map(String::from));
        switches.extend(parts.map(str::to_uppercase));
    }
    (names, switches)
}

fn wild(name: &str) -> bool {
    name.contains(['*', '?'])
}

/// Splits a line into its commands, joined by pipes, with their redirections.
fn jobs(line: &str) -> Result<Vec<Job>, String> {
    let new = || Job { line: String::new(), input: None, output: None, temporary: None };
    let mut out = vec![new()];
    let mut chars = line.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        let count = out.len();
        let job = &mut out[count - 1];
        match c {
            '"' => {
                quoted = !quoted;
                job.line.push(c);
            }
            '|' if !quoted => out.push(new()),
            '<' | '>' if !quoted => {
                let append = c == '>' && chars.next_if_eq(&'>').is_some();
                while chars.next_if(|c| c.is_whitespace()).is_some() {}
                let mut name = String::new();
                while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !"<>|".contains(*c)) {
                    name.push(c);
                }
                if name.is_empty() {
                    return Err("Syntax error".into());
                }
                if c == '<' {
                    job.input = Some(name);
                } else {
                    job.output = Some((name, append));
                }
            }
            _ => job.line.push(c),
        }
    }
    if out.len() > 1 && out.iter().any(|j| j.line.trim().is_empty()) {
        return Err("Syntax error".into());
    }
    Ok(out)
}

impl Shell {
    fn new(variables: Vec<(String, String)>) -> Self {
        Self {
            psp: 0,
            variables,
            batches: Vec::new(),
            queue: VecDeque::new(),
            state: State::Ready,
            once: false,
            greeting: false,
            echo: true,
            errorlevel: 0,
            saved: [None; 2],
            temporary: None,
        }
    }

    /// The first shell: it runs `lines` like a batch file and then ends; without any it
    /// prompts.
    pub fn first(variables: Vec<(String, String)>, lines: Vec<String>) -> Self {
        let mut shell = Self::new(variables);
        if lines.is_empty() {
            shell.greeting = true;
        } else {
            shell.once = true;
            shell.batches.push(Batch { lines, next: 0, arguments: Vec::new(), fixed: true });
        }
        shell
    }

    /// A shell started by a program, with the command line `tail`.
    pub fn nested(tail: &str, environment: &[u8]) -> Self {
        let variables = environment
            .split(|c| *c == 0)
            .filter_map(|v| text(v).split_once('=').map(|(k, v)| (k.into(), v.into())))
            .collect();
        let mut shell = Self::new(variables);
        let upper = tail.to_uppercase();
        let command = ["/C", "/K"].iter().find_map(|s| Some((*s, upper.find(s)?)));
        match command {
            Some((switch, at)) => {
                shell.once = switch == "/C";
                let line = tail.get(at + 2..).unwrap_or_default().trim().into();
                shell.queue.push_back(Job { line, input: None, output: None, temporary: None });
            }
            None => shell.greeting = true,
        }
        shell
    }

    pub fn environment(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, value) in &self.variables {
            out.extend(bytes(&format!("{name}={value}")));
            out.push(0);
        }
        out
    }

    /// The program that the shell started has ended.
    pub fn ended(&mut self, code: u8, how: End) {
        self.errorlevel = code;
        if how == End::Break {
            self.stop();
        }
    }

    /// Ctrl+C: the batch file does not go on.
    fn stop(&mut self) {
        self.queue.clear();
        self.batches.retain(|b| b.fixed);
        self.state = State::Ready;
    }

    fn variable(&self, name: &str) -> Option<&str> {
        let found = self.variables.iter().find(|v| v.0.eq_ignore_ascii_case(name));
        found.map(|v| v.1.as_str())
    }

    fn set_variable(&mut self, name: &str, value: &str) {
        let name = name.to_uppercase();
        if value.is_empty() {
            self.variables.retain(|v| v.0 != name);
        } else if let Some(v) = self.variables.iter_mut().find(|v| v.0 == name) {
            v.1 = value.into();
        } else {
            self.variables.push((name, value.into()));
        }
    }

    /// Replaces %1, %NAME% and %% in a line of a batch file.
    fn expand(&self, line: &str, arguments: &[String]) -> String {
        let mut out = String::new();
        let mut rest = line;
        while let Some(at) = rest.find('%') {
            out += &rest[..at];
            rest = &rest[at + 1..];
            match rest.chars().next() {
                Some('%') => {
                    out.push('%');
                    rest = &rest[1..];
                }
                Some(d @ '0'..='9') => {
                    let i = d as usize - '0' as usize;
                    out += arguments.get(i).map_or("", String::as_str);
                    rest = &rest[1..];
                }
                _ => {
                    if let Some(end) = rest.find('%') {
                        out += self.variable(&rest[..end]).unwrap_or("");
                        rest = &rest[end + 1..];
                    }
                }
            }
        }
        out + rest
    }
}

impl Machine {
    /// Runs one step of the interpreter whose program is the current one.
    pub(super) fn shell_step(&mut self) {
        let Some(at) = self.shells.iter().rposition(|s| s.psp == self.psp) else {
            self.end(1, End::Error);
            return;
        };
        let mut shell = self.shells.remove(at);
        let action = self.step_shell(&mut shell);
        let environment = shell.environment();
        let code = shell.errorlevel;
        self.shells.insert(at, shell);
        match action {
            Action::Continue => {}
            Action::Exit => self.end(code, End::Normal),
            Action::Run { path, tail } => self.launch(&path, &tail, &environment),
        }
    }

    fn launch(&mut self, path: &[u8], tail: &[u8], environment: &[u8]) {
        if path.ends_with(b"\\COMMAND.COM") || path == b"COMMAND.COM" {
            let shell = Shell::nested(&text(tail), environment);
            if let Err(e) = self.start_shell(shell) {
                self.say(&format!("{}\n", message(e)));
            }
            return;
        }
        self.launched = Some(RealProgram {
            path: text(path),
            args: text(tail).trim().into(),
            dir: Some(self.current_directory(self.drive)),
        });
        let (first, used, _) = self.parse_fcb(tail, true);
        let (second, ..) = self.parse_fcb(&tail[used..], true);
        let fcbs = [first, second].map(|f| [&f[..], &[0; 4]].concat());
        let launch = Launch { path, tail, environment, fcbs };
        if let Err(e) = self.execute(&launch) {
            self.say(&format!("{}\n", message(e)));
        }
    }

    /// Writes to standard output.
    pub(super) fn say(&mut self, what: &str) {
        let _ = self.write_handle(1, &bytes(&what.replace('\n', "\r\n")));
    }

    /// Ctrl+C typed while the interpreter itself waits.
    fn shell_break(&mut self, shell: &mut Shell) -> bool {
        if self.peek_key().is_none_or(|k| k as u8 != 3) {
            return false;
        }
        self.take_key();
        self.editing = None;
        self.typed.clear();
        for c in b"^C\r\n" {
            self.console(*c);
        }
        if let State::CopyConsole(handle) = shell.state {
            let _ = self.close(handle);
        }
        shell.stop();
        true
    }

    fn step_shell(&mut self, shell: &mut Shell) -> Action {
        if self.shell_break(shell) {
            return Action::Continue;
        }
        match std::mem::replace(&mut shell.state, State::Ready) {
            State::Ready => {}
            State::Prompt => {
                let Some(line) = self.edit_line(127) else {
                    shell.state = State::Prompt;
                    if self.peek_key().is_none() {
                        self.wait();
                    }
                    return Action::Continue;
                };
                self.say("\n");
                self.submit(shell, &text(&line));
                return Action::Continue;
            }
            State::AnyKey => {
                if self.take_key().is_none() {
                    shell.state = State::AnyKey;
                    self.wait();
                } else {
                    self.say("\n");
                }
                return Action::Continue;
            }
            State::Pages(mut lines) => {
                if lines.is_empty() {
                    return Action::Continue;
                }
                if self.take_key().is_none() {
                    shell.state = State::Pages(lines);
                    self.wait();
                    return Action::Continue;
                }
                for c in b"\r            \r" {
                    self.console(*c);
                }
                self.show_page(&mut lines);
                shell.state = State::Pages(lines);
                return Action::Continue;
            }
            State::CopyConsole(handle) => {
                match self.read_console(512) {
                    None => shell.state = State::CopyConsole(handle),
                    Some(data) if data.is_empty() => {
                        let _ = self.close(handle);
                        self.say("        1 file(s) copied\n");
                    }
                    Some(data) => {
                        // Ctrl+Z ends the file wherever it is.
                        let end = data.iter().position(|c| *c == 0x1A);
                        let _ = self.write_handle(handle, &data[..end.unwrap_or(data.len())]);
                        if end.is_some() {
                            let _ = self.close(handle);
                            self.say("        1 file(s) copied\n");
                        } else {
                            shell.state = State::CopyConsole(handle);
                        }
                    }
                }
                return Action::Continue;
            }
            State::Confirm(path) => {
                match self.edit_line(8) {
                    None => {
                        shell.state = State::Confirm(path);
                        if self.peek_key().is_none() {
                            self.wait();
                        }
                    }
                    Some(answer) => {
                        self.say("\n");
                        if answer.first().is_some_and(|c| c.eq_ignore_ascii_case(&b'Y'))
                            && let Err(e) = self.delete_all(&path)
                        {
                            self.say(&format!("{e}\n"));
                        }
                    }
                }
                return Action::Continue;
            }
            State::Choice(keys, timeout) => {
                let key = match (self.take_key(), timeout) {
                    (Some(key), _) => key as u8,
                    (None, Some((at, key))) if self.bus.now >= at => key,
                    _ => {
                        shell.state = State::Choice(keys, timeout);
                        self.wait();
                        return Action::Continue;
                    }
                };
                let key = char::from(key.to_ascii_uppercase());
                match keys.find(key) {
                    Some(i) => {
                        shell.errorlevel = i as u8 + 1;
                        self.say(&format!("{key}\n"));
                    }
                    None => {
                        self.console(7);
                        shell.state = State::Choice(keys, timeout);
                    }
                }
                return Action::Continue;
            }
        }

        self.undo_redirection(shell);
        if let Some(job) = shell.queue.pop_front() {
            return self.run_job(shell, job);
        }
        if let Some(batch) = shell.batches.last_mut() {
            let Some(line) = batch.lines.get(batch.next).cloned() else {
                shell.batches.pop();
                shell.echo |= shell.batches.is_empty();
                return Action::Continue;
            };
            batch.next += 1;
            if line.trim_start().starts_with(':') {
                return Action::Continue;
            }
            let arguments = batch.arguments.clone();
            let line = shell.expand(&line, &arguments);
            let quiet = line.trim_start().strip_prefix('@');
            if shell.echo && quiet.is_none() && !line.trim().is_empty() {
                let prompt = self.prompt(shell);
                self.say(&format!("{prompt}{line}\n"));
            }
            let line = quiet.unwrap_or(&line).to_string();
            self.submit(shell, &line);
            return Action::Continue;
        }
        if shell.once {
            return Action::Exit;
        }
        if std::mem::take(&mut shell.greeting) {
            self.say("\nWin31 Native DOS\nType HELP for a list of commands, EXIT to leave.\n");
        }
        let prompt = self.prompt(shell);
        self.say(&format!("\n{prompt}"));
        shell.state = State::Prompt;
        Action::Continue
    }

    /// Queues the commands of a line.
    fn submit(&mut self, shell: &mut Shell, line: &str) {
        let mut jobs = match jobs(line) {
            Ok(jobs) => jobs,
            Err(e) => {
                self.say(&format!("{e}\n"));
                return;
            }
        };
        let dir = shell.variable("TEMP").unwrap_or("C:\\").trim_end_matches('\\').to_string();
        for i in 1..jobs.len() {
            let name = format!("{dir}\\PIPE{i}.$$$");
            jobs[i - 1].output.get_or_insert((name.clone(), false));
            jobs[i].input.get_or_insert(name.clone());
            jobs[i].temporary = Some(name);
        }
        for job in jobs.into_iter().rev() {
            shell.queue.push_front(job);
        }
    }

    fn undo_redirection(&mut self, shell: &mut Shell) {
        for (handle, saved) in (0..).zip(&mut shell.saved) {
            if let Some(saved) = saved.take() {
                let _ = self.redirect(saved, handle);
                let _ = self.close(saved);
            }
        }
        if let Some(name) = shell.temporary.take() {
            let _ = self.delete(&bytes(&name));
        }
    }

    fn run_job(&mut self, shell: &mut Shell, job: Job) -> Action {
        shell.temporary = job.temporary;
        let mut redirect = |machine: &mut Self, to: u16, file: Result<u16, u16>| {
            let file = file.map_err(message)?;
            let saved = machine.duplicate(to).map_err(message)?;
            shell.saved[usize::from(to)] = Some(saved);
            machine.redirect(file, to).and_then(|()| machine.close(file)).map_err(message)
        };
        let mut result = Ok(());
        if let Some(name) = job.input {
            let file = self.open(&bytes(&name), 0);
            result = redirect(self, 0, file);
        }
        if let (Ok(()), Some((name, append))) = (&result, job.output) {
            let name = bytes(&name);
            let file = match if append { self.open(&name, 1) } else { Err(2) } {
                Ok(file) => {
                    let end = self.index(file).and_then(|i| self.seek(i, 2, 0));
                    end.map(|_| file)
                }
                Err(_) => self.create(&name, false),
            };
            result = redirect(self, 1, file);
        }
        match result.and_then(|()| self.command(shell, job.line.trim_start())) {
            Ok(action) => action,
            Err(e) => {
                self.say(&format!("{e}\n"));
                Action::Continue
            }
        }
    }

    fn prompt(&mut self, shell: &Shell) -> String {
        let format = shell.variable("PROMPT").unwrap_or("$P$G").to_string();
        let mut out = String::new();
        let mut chars = format.chars();
        while let Some(c) = chars.next() {
            if c != '$' {
                out.push(c);
                continue;
            }
            match chars.next().map(|c| c.to_ascii_uppercase()) {
                Some('P') => out += &self.current_directory(self.drive),
                Some('G') => out.push('>'),
                Some('L') => out.push('<'),
                Some('B') => out.push('|'),
                Some('Q') => out.push('='),
                Some('N') => out.push(char::from(b'A' + self.drive)),
                Some('_') => out.push('\n'),
                Some('$') => out.push('$'),
                Some('E') => out.push('\x1B'),
                Some('H') => out.push('\x08'),
                Some('D') => out += &date(),
                Some('T') => out += &time(),
                Some('V') => out += "Win31 Native DOS",
                _ => {}
            }
        }
        out
    }

    fn current_directory(&self, drive: u8) -> String {
        let path = text(&self.directories[usize::from(drive)]);
        format!("{}:\\{path}", char::from(b'A' + drive))
    }

    /// Shows lines until the screen is full.
    fn show_page(&mut self, lines: &mut VecDeque<Vec<u8>>) {
        for _ in 0..self.screen_rows() - 1 {
            let Some(line) = lines.pop_front() else { return };
            let _ = self.write_handle(1, &line);
            let _ = self.write_handle(1, b"\r\n");
        }
        if !lines.is_empty() {
            for c in b"-- More --" {
                self.console(*c);
            }
        }
    }

    // --- Commands -------------------------------------------------------------------------

    fn command(&mut self, shell: &mut Shell, line: &str) -> Outcome {
        let line = line.strip_prefix('@').unwrap_or(line).trim_start();
        if line.trim().is_empty() || line.starts_with(':') {
            return Ok(Action::Continue);
        }
        let end = line.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(line.len());
        let (name, rest) = (line[..end].to_uppercase(), &line[end..]);
        let separated = rest.chars().next().is_none_or(|c| " \t.\\/,;=:+[]\"".contains(c));
        if name.len() == 1 && rest.trim() == ":" {
            let letter = name.as_bytes()[0];
            self.disk.drive(letter).ok_or("Invalid drive specification")?;
            self.drive = letter - b'A';
            return Ok(Action::Continue);
        }
        let known = COMMANDS.contains(&name.as_str()) && separated;
        // These are programs elsewhere, and the user may have them.
        let replaced = matches!(name.as_str(), "CHOICE" | "HELP" | "MEM" | "MORE")
            && self.find_program(shell, &name).is_some();
        // CALL.COM or a directory's program is no command.
        if !known
            || replaced
            || rest.starts_with(':')
            || rest.starts_with('.') && self.is_program(line)
        {
            return self.program_line(shell, line, false);
        }
        self.built_in(shell, &name, rest)
    }

    fn is_program(&self, line: &str) -> bool {
        let word = line.split_whitespace().next().unwrap_or_default();
        self.absolute(&bytes(word)).is_ok_and(|p| self.disk.existing(&p).is_ok())
    }

    fn built_in(&mut self, shell: &mut Shell, name: &str, rest: &str) -> Outcome {
        let trimmed = rest.trim();
        match name {
            "REM" | "BREAK" | "VERIFY" => {}
            "ECHO" => match trimmed.to_uppercase().as_str() {
                "ON" => shell.echo = true,
                "OFF" => shell.echo = false,
                "" => {
                    let state = if shell.echo { "on" } else { "off" };
                    self.say(&format!("ECHO is {state}\n"));
                }
                // The first character separates: ECHO. makes an empty line.
                _ => self.say(&format!("{}\n", rest.get(1..).unwrap_or_default())),
            },
            "CLS" => self.clear_screen(),
            "VER" => self.say("\nWin31 Native DOS, compatible with version 6.22\n\n"),
            "EXIT" => return Ok(Action::Exit),
            "PAUSE" => {
                self.say("Press any key to continue . . .");
                while self.take_key().is_some() {}
                shell.state = State::AnyKey;
            }
            "CD" | "CHDIR" => match arguments(rest).0.first() {
                None => {
                    let path = self.current_directory(self.drive);
                    self.say(&format!("{path}\n"));
                }
                Some(d) if d.len() == 2 && d.ends_with(':') => {
                    let letter = d.as_bytes()[0].to_ascii_uppercase();
                    self.disk.drive(letter).ok_or("Invalid drive specification")?;
                    let path = self.current_directory(letter - b'A');
                    self.say(&format!("{path}\n"));
                }
                Some(d) => {
                    self.change_directory(&bytes(d)).map_err(|_| "Invalid directory")?;
                }
            },
            "MD" | "MKDIR" => {
                let path =
                    arguments(rest).0.first().cloned().ok_or("Required parameter missing")?;
                self.make_directory(&bytes(&path)).map_err(|_| "Unable to create directory")?;
            }
            "RD" | "RMDIR" => {
                let path =
                    arguments(rest).0.first().cloned().ok_or("Required parameter missing")?;
                self.remove_directory(&bytes(&path)).map_err(|e| match e {
                    16 => message(e),
                    _ => "Invalid path, not directory,\nor directory not empty".into(),
                })?;
            }
            "DEL" | "ERASE" => {
                let path =
                    arguments(rest).0.first().cloned().ok_or("Required parameter missing")?;
                let full = self.absolute(&bytes(&path)).map_err(message)?;
                let is_dir = self.disk.existing(&full).is_ok_and(|e| e.is_dir());
                let path = if is_dir { format!("{path}\\*.*") } else { path };
                let last = path.rsplit(['\\', '/', ':']).next().unwrap_or_default();
                if last == "*.*" || last == "*" {
                    self.say("All files in directory will be deleted!\nAre you sure (Y/N)?");
                    shell.state = State::Confirm(path);
                } else {
                    self.delete_all(&path)?;
                }
            }
            "REN" | "RENAME" => self.rename_command(rest)?,
            "COPY" => {
                if let Some(state) = self.copy_command(rest)? {
                    shell.state = state;
                }
            }
            "TYPE" => {
                let path =
                    arguments(rest).0.first().cloned().ok_or("Required parameter missing")?;
                let data = self.contents(&bytes(&path))?;
                // Text ends at Ctrl+Z.
                let end = data.iter().position(|c| *c == 0x1A).unwrap_or(data.len());
                let _ = self.write_handle(1, &data[..end]);
            }
            "MORE" => {
                let path = arguments(rest).0.first().cloned();
                let data = match path {
                    Some(path) => self.contents(&bytes(&path))?,
                    None if self.is_console(0) => return Ok(Action::Continue),
                    None => self.read_handle(0, 1 << 20).map_err(message)?.unwrap_or_default(),
                };
                let lines = data.split(|c| *c == b'\n').map(|l| l.trim_ascii_end().to_vec());
                self.paged(shell, lines.collect());
            }
            "DIR" => self.directory(shell, rest)?,
            "DATE" => self.say(&format!("Current date is {}\n", date())),
            "TIME" => self.say(&format!("Current time is {}\n", time())),
            "VOL" => {
                let letter = trimmed.bytes().next().unwrap_or(b'A' + self.drive);
                let label = self.volume(letter)?;
                self.say(&format!("\n{label}\n"));
            }
            "MEM" => {
                let largest = u32::from(self.largest()) * 16;
                self.say(&format!(
                    "\n    655360 bytes total conventional memory\n{largest:>10} largest \
                     executable program size\n{:>10} bytes of XMS memory\n\n",
                    super::bus::EXTENDED - 0x10000
                ));
            }
            "SET" => match trimmed.split_once('=') {
                Some((name, value)) => shell.set_variable(name.trim_end(), value),
                None if trimmed.is_empty() => {
                    for (name, value) in shell.variables.clone() {
                        self.say(&format!("{name}={value}\n"));
                    }
                }
                None => return Err("Syntax error".into()),
            },
            "PATH" => match trimmed.trim_start_matches('=').trim() {
                "" => {
                    let path = shell.variable("PATH").map(|p| format!("PATH={p}\n"));
                    self.say(&path.unwrap_or("No Path\n".into()));
                }
                ";" => shell.set_variable("PATH", ""),
                path => shell.set_variable("PATH", &path.to_uppercase()),
            },
            "PROMPT" => shell.set_variable("PROMPT", trimmed.trim_start_matches('=').trim_start()),
            "TRUENAME" => {
                let path = self.absolute(&bytes(trimmed)).map_err(message)?;
                self.say(&format!("{}\n", text(&path)));
            }
            "SHIFT" => {
                if let Some(b) = shell.batches.last_mut().filter(|b| !b.arguments.is_empty()) {
                    b.arguments.remove(0);
                }
            }
            "GOTO" => {
                let label = |s: &str| -> String {
                    let word = s.trim().trim_start_matches(':');
                    let end = word.find([' ', '\t', ';', '=']).unwrap_or(word.len());
                    word[..end].chars().take(8).collect::<String>().to_uppercase()
                };
                let to = label(trimmed);
                let Some(batch) = shell.batches.last_mut() else { return Ok(Action::Continue) };
                let is_label = |l: &&String| l.trim_start().starts_with(':');
                let found = batch.lines.iter().position(|l| is_label(&l) && label(l) == to);
                batch.next = found.map_or(batch.lines.len(), |i| i + 1);
                shell.queue.clear();
                if found.is_none() {
                    return Err("Label not found".into());
                }
            }
            "CALL" => return self.program_line(shell, trimmed, true),
            "LH" | "LOADHIGH" => return self.command(shell, trimmed),
            "IF" => return self.if_command(shell, trimmed),
            "FOR" => self.for_command(shell, trimmed)?,
            "CHOICE" => self.choice_command(shell, trimmed),
            "HELP" => {
                let mut list = String::from("Commands:\n\n");
                for row in COMMANDS.chunks(8) {
                    for name in row {
                        list += &format!("{name:<10}");
                    }
                    list.push('\n');
                }
                list += "\nOther names start programs: .COM, .EXE and .BAT files.\n";
                self.say(&list);
            }
            _ => return Err("Bad command or file name".into()),
        }
        Ok(Action::Continue)
    }

    fn is_console(&mut self, handle: u16) -> bool {
        self.open_file(handle).is_ok_and(|f| matches!(f.kind, Kind::Device(Device::Console)))
    }

    fn contents(&mut self, path: &[u8]) -> Result<Vec<u8>, String> {
        let full = self.absolute(path).map_err(message)?;
        let e = self.disk.existing(&full).map_err(message)?;
        if e.is_dir() {
            return Err(message(disk::ACCESS_DENIED));
        }
        std::fs::read(&e.path).map_err(|e| message(disk::error_code(&e)))
    }

    /// Shows lines, by pages if they go to the screen.
    fn paged(&mut self, shell: &mut Shell, lines: Vec<Vec<u8>>) {
        let mut lines = VecDeque::from(lines);
        if self.is_console(1) {
            self.show_page(&mut lines);
            shell.state = State::Pages(lines);
        } else {
            while !lines.is_empty() {
                let line = lines.pop_front().unwrap_or_default();
                let _ = self.write_handle(1, &line);
                let _ = self.write_handle(1, b"\r\n");
            }
        }
    }

    /// Finds the program that a command line names, and starts it.
    fn program_line(&mut self, shell: &mut Shell, line: &str, call: bool) -> Outcome {
        const UNKNOWN: &str = "Bad command or file name";
        let (word, tail) = match line.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => {
                let end = line.find([' ', '\t', '/', ',', ';', '=', '"']).unwrap_or(line.len());
                line.split_at(end)
            }
        };
        if word.is_empty() || wild(word) {
            return Err(UNKNOWN.into());
        }
        let path = self.find_program(shell, word).ok_or(UNKNOWN)?;
        if !path.ends_with(b".BAT") {
            return Ok(Action::Run { path, tail: bytes(tail) });
        }
        let data = self.contents(&path)?;
        let end = data.iter().position(|c| *c == 0x1A).unwrap_or(data.len());
        let lines = text(&data[..end]).lines().map(|l| l.trim_end_matches('\r').into()).collect();
        let words = tail.split([' ', '\t', ',', ';', '=']).filter(|w| !w.is_empty());
        let arguments = [word].into_iter().chain(words).map(String::from).collect();
        // Without CALL there is no way back to the batch file that names it.
        if !call && shell.batches.last().is_some_and(|b| !b.fixed) {
            shell.batches.pop();
        }
        if shell.batches.len() >= MAX_DEPTH {
            return Err("Batch files nested too deeply".into());
        }
        shell.batches.push(Batch { lines, next: 0, arguments, fixed: false });
        Ok(Action::Continue)
    }

    fn find_program(&self, shell: &Shell, word: &str) -> Option<Vec<u8>> {
        let last = word.rsplit(['\\', '/', ':']).next()?;
        let upper = last.to_uppercase();
        let names: Vec<String> = if last.contains('.') {
            let known = [".COM", ".EXE", ".BAT"].iter().any(|e| upper.ends_with(e));
            known.then(String::new).into_iter().collect()
        } else {
            [".COM", ".EXE", ".BAT"].map(String::from).into()
        };
        let mut places = vec![String::new()];
        if !word.contains(['\\', '/', ':']) {
            let path = shell.variable("PATH").unwrap_or_default();
            let dirs = path.split(';').map(str::trim).filter(|d| !d.is_empty());
            places.extend(dirs.map(|d| format!("{}\\", d.trim_end_matches('\\'))));
        }
        for place in &places {
            for extension in &names {
                let path = bytes(&format!("{place}{word}{extension}"));
                if let Ok(path) = self.absolute(&path)
                    && self.disk.existing(&path).is_ok_and(|e| !e.is_dir())
                {
                    return Some(path);
                }
            }
        }
        // It is part of the system, not a file.
        matches!(upper.as_str(), "COMMAND" | "COMMAND.COM").then(|| b"COMMAND.COM".to_vec())
    }

    fn if_command(&mut self, shell: &mut Shell, line: &str) -> Outcome {
        const SYNTAX: &str = "Syntax error";
        fn word(s: &str) -> (&str, &str) {
            let s = s.trim_start();
            s.split_at(s.find([' ', '\t']).unwrap_or(s.len()))
        }
        let (first, after) = word(line);
        let (wanted, line) = match first.eq_ignore_ascii_case("NOT") {
            true => (false, after.trim_start()),
            false => (true, line),
        };
        let (first, after) = word(line);
        let (holds, rest) = match first.to_uppercase().as_str() {
            "EXIST" => {
                let (name, rest) = word(after);
                let found = self.matching(&bytes(name), 0);
                // NUL exists in every directory that does.
                let special = name.to_uppercase();
                let holds = match special.strip_suffix("\\NUL") {
                    Some(dir) => {
                        let dir = if dir.ends_with(':') { format!("{dir}\\") } else { dir.into() };
                        let path = self.absolute(&bytes(&dir));
                        path.and_then(|p| self.disk.existing(&p)).is_ok_and(|e| e.is_dir())
                    }
                    None => found.is_ok_and(|f| !f.is_empty()),
                };
                (holds, rest)
            }
            "ERRORLEVEL" => {
                let (level, rest) = word(after.trim_start_matches([' ', '\t', '=']));
                (u32::from(shell.errorlevel) >= level.parse().map_err(|_| SYNTAX)?, rest)
            }
            _ => {
                let (left, after) = line.split_once("==").ok_or(SYNTAX)?;
                let (right, rest) = word(after);
                (left.trim() == right, rest)
            }
        };
        if holds == wanted { self.command(shell, rest.trim_start()) } else { Ok(Action::Continue) }
    }

    fn for_command(&mut self, shell: &mut Shell, line: &str) -> Result<(), String> {
        const SYNTAX: &str = "Syntax error";
        let mut parts = line.splitn(2, char::is_whitespace);
        let variable = parts.next().filter(|v| v.len() == 2 && v.starts_with('%')).ok_or(SYNTAX)?;
        let rest = parts.next().ok_or(SYNTAX)?;
        let (before, rest) = rest.split_once('(').ok_or(SYNTAX)?;
        let (set, command) = rest.split_once(')').ok_or(SYNTAX)?;
        let command = command.trim_start();
        if !before.trim().eq_ignore_ascii_case("IN")
            || !command.get(..3).is_some_and(|d| d.eq_ignore_ascii_case("DO "))
        {
            return Err(SYNTAX.into());
        }
        let mut lines = Vec::new();
        for item in set.split([' ', '\t', ',', ';', '=']).filter(|i| !i.is_empty()) {
            if !wild(item) {
                lines.push(command[3..].replace(variable, item));
                continue;
            }
            let cut = item.rfind(['\\', '/', ':']).map_or(0, |i| i + 1);
            for e in self.matching(&bytes(item), 0).unwrap_or_default() {
                let name = format!("{}{}", &item[..cut], text(&e.name));
                lines.push(command[3..].replace(variable, &name));
            }
        }
        for line in lines.into_iter().rev() {
            let job = Job { line, input: None, output: None, temporary: None };
            shell.queue.push_front(job);
        }
        Ok(())
    }

    fn choice_command(&mut self, shell: &mut Shell, line: &str) {
        let (mut keys, mut quiet, mut timeout) = (String::from("YN"), false, None);
        let mut prompt = Vec::new();
        for word in line.split_whitespace() {
            let upper = word.to_uppercase();
            let value =
                |s: &str| upper.strip_prefix(s).map(|v| v.trim_start_matches(':').to_string());
            if let Some(v) = value("/C") {
                keys = v;
            } else if let Some(v) = value("/T") {
                let (key, seconds) = v.split_once(',').unwrap_or((&v, "0"));
                let seconds: u64 = seconds.parse().unwrap_or(0);
                let at = self.bus.now + seconds.min(99) * super::bus::PIT_RATE;
                timeout = key.bytes().next().map(|k| (at, k));
            } else if upper == "/N" {
                quiet = true;
            } else if upper != "/S" {
                prompt.push(word);
            }
        }
        let mut shown = prompt.join(" ").trim_matches('"').to_string();
        if !quiet {
            let list: Vec<String> = keys.chars().map(String::from).collect();
            shown += &format!("[{}]?", list.join(","));
        }
        self.say(&shown);
        shell.state = State::Choice(keys, timeout);
    }

    fn delete_all(&mut self, path: &str) -> Result<(), String> {
        let path = bytes(path);
        let found = self.matching(&path, 0).map_err(message)?;
        if found.is_empty() {
            return Err("File not found".into());
        }
        let dir = self.directory_of(&path)?;
        for e in found {
            self.delete(&[&dir[..], &e.name].concat()).map_err(message)?;
        }
        Ok(())
    }

    /// The directory part of a path, ending in a backslash.
    fn directory_of(&self, path: &[u8]) -> Result<Vec<u8>, String> {
        let full = self.absolute(path).map_err(message)?;
        let cut = full.iter().rposition(|c| *c == b'\\').unwrap_or(2);
        Ok(full[..=cut].to_vec())
    }

    fn rename_command(&mut self, rest: &str) -> Result<(), String> {
        let (names, _) = arguments(rest);
        let [from, to] = &names[..] else { return Err("Required parameter missing".into()) };
        if to.contains(['\\', '/', ':']) {
            return Err("Invalid parameter".into());
        }
        let from = bytes(from);
        let found = self.matching(&from, 0).map_err(message)?;
        if found.is_empty() {
            return Err("File not found".into());
        }
        let dir = self.directory_of(&from)?;
        for e in found {
            let to = [&dir[..], &fill(&disk::pattern(&bytes(to)), &e.name)].concat();
            let result = self.rename(&[&dir[..], &e.name].concat(), &to);
            result.map_err(|_| "Duplicate file name or file not found")?;
        }
        Ok(())
    }

    fn copy_command(&mut self, rest: &str) -> Result<Option<State>, String> {
        let (mut names, switches) = arguments(&rest.replace('+', " + "));
        // Behind these the names are to be read as text or as they are; we do not change them.
        if switches.iter().any(|s| !matches!(s.as_str(), "A" | "B" | "V" | "Y" | "-Y")) {
            return Err("Invalid switch".into());
        }
        let joined = names.iter().any(|n| n == "+");
        let last_is_source = names.len() >= 2 && names[names.len() - 2] == "+" || names.len() == 1;
        let to = if last_is_source { None } else { names.pop() };
        names.retain(|n| n != "+");
        let first = names.first().cloned().ok_or("Required parameter missing")?;
        if first.eq_ignore_ascii_case("CON") {
            let to = to.ok_or("File cannot be copied onto itself")?;
            let handle = self.create(&bytes(&to), false).map_err(message)?;
            return Ok(Some(State::CopyConsole(handle)));
        }

        let mut sources: Vec<(Vec<u8>, Entry)> = Vec::new();
        for name in &names {
            let mut name = bytes(name);
            let full = self.absolute(&name).map_err(message)?;
            if self.disk.existing(&full).is_ok_and(|e| e.is_dir()) {
                name = [&full[..], if full.ends_with(b"\\") { b"*.*" } else { b"\\*.*" }].concat();
            }
            let found = self.matching(&name, 0).map_err(message)?;
            if found.is_empty() {
                return Err(format!("File not found - {}", text(&name)));
            }
            let dir = self.directory_of(&name)?;
            sources.extend(found.into_iter().map(|e| ([&dir[..], &e.name].concat(), e)));
        }

        let to = match &to {
            Some(to) => bytes(to),
            None if joined => sources[0].0.clone(),
            None => bytes("."),
        };
        let is_device = matches!(self.opened(&to, 1), Ok(Kind::Device(..)));
        let full = if is_device { to.clone() } else { self.absolute(&to).map_err(message)? };
        let into_dir = !is_device && self.disk.existing(&full).is_ok_and(|e| e.is_dir());
        let (dir, pattern) = if into_dir {
            let slash: &[u8] = if full.ends_with(b"\\") { b"" } else { b"\\" };
            ([&full[..], slash].concat(), [b'?'; 11])
        } else if is_device {
            (Vec::new(), [b' '; 11])
        } else {
            let dir = self.directory_of(&full)?;
            let pattern = disk::pattern(&full[dir.len()..]);
            (dir, pattern)
        };
        let target = |e: &Entry| match is_device {
            true => to.clone(),
            false => [&dir[..], &fill(&pattern, &e.name)].concat(),
        };

        // Several sources and one plain name: they are joined.
        let one =
            joined || sources.len() > 1 && !into_dir && !pattern.contains(&b'?') && !is_device;
        let mut copied = 0;
        if one {
            let mut data = Vec::new();
            for (path, e) in &sources {
                self.say(&format!("{}\n", text(&e.name)));
                data.extend(self.contents(path)?);
            }
            self.store(&target(&sources[0].1), &data)?;
            copied = 1;
        } else {
            for (path, e) in &sources {
                let to = target(e);
                if sources.len() > 1 {
                    self.say(&format!("{}\n", text(&e.name)));
                }
                if to == *path {
                    self.say("File cannot be copied onto itself\n");
                    break;
                }
                let data = self.contents(path)?;
                self.store(&to, &data)?;
                copied += 1;
            }
        }
        self.say(&format!("{copied:>9} file(s) copied\n"));
        Ok(None)
    }

    fn store(&mut self, path: &[u8], data: &[u8]) -> Result<(), String> {
        let handle = self.create(path, false).map_err(message)?;
        let written = if data.is_empty() { Ok(0) } else { self.write_handle(handle, data) };
        let _ = self.close(handle);
        match written.map_err(message)? {
            n if n == data.len() => Ok(()),
            _ => Err("Insufficient disk space".into()),
        }
    }

    fn volume(&self, letter: u8) -> Result<String, String> {
        let drive = self.disk.drive(letter).ok_or("Invalid drive specification")?;
        let letter = char::from(drive.letter);
        Ok(match drive.label.as_str() {
            "" => format!(" Volume in drive {letter} has no label"),
            label => format!(" Volume in drive {letter} is {}", label.to_uppercase()),
        })
    }

    fn directory(&mut self, shell: &mut Shell, rest: &str) -> Result<(), String> {
        let (names, switches) = arguments(rest);
        let on = |s: &str| switches.iter().any(|x| x == s);
        let mut path = names.first().map_or(b".".to_vec(), |n| bytes(n));
        let full = self.absolute(&path).map_err(message)?;
        if self.disk.existing(&full).is_ok_and(|e| e.is_dir()) {
            path = [&full[..], if full.ends_with(b"\\") { b"*.*" } else { b"\\*.*" }].concat();
        } else if !full.rsplit(|c| *c == b'\\').next().is_some_and(|n| n.contains(&b'.')) {
            // A name alone stands for all extensions.
            path = [&full[..], b".*"].concat();
        }
        let found = self.matching(&path, disk::DIRECTORY).map_err(message)?;
        let dir = self.directory_of(&path)?;
        let shown = if dir.len() > 3 { &dir[..dir.len() - 1] } else { &dir[..] };

        let mut lines = Vec::new();
        if !on("B") {
            let label = self.volume(dir[0])?;
            lines.extend([String::new(), label, format!(" Directory of {}", text(shown))]);
            lines.push(String::new());
        }
        let (mut count, mut total) = (0, 0_u64);
        let mut wide = Vec::new();
        for e in &found {
            let name = text(&e.name);
            (count, total) = (count + 1, total + u64::from(e.size));
            if on("B") {
                if !name.starts_with('.') {
                    lines.push(name);
                }
            } else if on("W") {
                let name = if e.is_dir() { format!("[{name}]") } else { name };
                wide.push(format!("{name:<16}"));
            } else {
                let dots = name.starts_with('.');
                let (stem, ext) = match name.split_once('.') {
                    Some(parts) if !dots => parts,
                    _ => (name.as_str(), ""),
                };
                let size = match e.is_dir() {
                    true => "<DIR>         ".into(),
                    false => crate::fs::commas(e.size.into()),
                };
                let (year, month, day) = (e.date >> 9, e.date >> 5 & 15, e.date & 31);
                let (hour, minute) = (e.time >> 11, e.time >> 5 & 63);
                let half = if hour < 12 { 'a' } else { 'p' };
                lines.push(format!(
                    "{stem:<8} {ext:<3} {size:>14} {month:02}-{day:02}-{:02} {:>3}:{minute:02}{half}",
                    (80 + year) % 100,
                    (hour + 11) % 12 + 1,
                ));
            }
        }
        lines.extend(wide.chunks(5).map(|row| row.concat().trim_end().to_string()));
        if !on("B") {
            if found.is_empty() {
                return Err(format!("{}\n\nFile not found", lines[..3].join("\n")));
            }
            let free = self.free_bytes(dir[0]);
            let commas = crate::fs::commas;
            lines.push(format!("{count:>9} file(s) {:>14} bytes", commas(total)));
            lines.push(format!("{:>32} bytes free", commas(free)));
        }
        let lines: Vec<Vec<u8>> = lines.iter().map(|l| bytes(l)).collect();
        if on("P") {
            self.paged(shell, lines);
        } else {
            for line in lines {
                let _ = self.write_handle(1, &[&line[..], b"\r\n"].concat());
            }
        }
        Ok(())
    }
}

/// A file name where the pattern's wildcards are filled from `name`.
fn fill(pattern: &[u8; 11], name: &[u8]) -> Vec<u8> {
    let mut out = *pattern;
    for (o, n) in out.iter_mut().zip(disk::pattern(name)) {
        if *o == b'?' {
            *o = n;
        }
    }
    let (stem, ext) = (out[..8].trim_ascii_end(), out[8..].trim_ascii_end());
    if ext.is_empty() { stem.to_vec() } else { [stem, b".", ext].concat() }
}

fn date() -> String {
    let t = crate::datetime::DateTime::now();
    format!("{:02}-{:02}-{}", t.month, t.day, t.year)
}

fn time() -> String {
    let t = crate::datetime::DateTime::now();
    format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second)
}
