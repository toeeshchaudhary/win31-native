//! These run the vendored core for real, without a window.

use super::*;
use crate::tests::TempDir;

const TEAL: u32 = 0x00_8080;
/// Prints "Hello from DOS" and ends.
const HELLO: &[u8] = b"\xBA\x0C\x01\xB4\x09\xCD\x21\xB8\x00\x4C\xCD\x21Hello from DOS$";

struct Rig {
    files: FileSystem,
    dir: TempDir,
    // Tests run in parallel, but there is only one machine.
    _lock: MutexGuard<'static, ()>,
}

impl Rig {
    fn new() -> Self {
        static LOCK: Mutex<()> = Mutex::new(());
        let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDir::new();
        Self { files: FileSystem::open(&dir.0).unwrap(), dir, _lock: lock }
    }

    fn start(&self, path: &str) -> RealRuntime {
        RealRuntime::start(&self.files, path).unwrap()
    }
}

/// A program of the user's own Windows 3.1, which is not included. None if there is none.
fn original(name: &str) -> Option<Vec<u8>> {
    let found = std::fs::read(format!("partitions/C/WINDOWS/{name}")).ok();
    if found.is_none() {
        eprintln!("skipped: no {name} in partitions/C/WINDOWS");
    }
    found
}

fn frames(rt: &mut RealRuntime, n: usize) -> FrameBuffer {
    (0..n).for_each(|_| rt.run_frame());
    let mut fb = FrameBuffer::new(SCREEN_W, SCREEN_H);
    rt.draw(&mut fb);
    assert_eq!(fb.pixels.len(), 640 * 480);
    fb
}

fn count(fb: &FrameBuffer, color: u32) -> usize {
    fb.pixels.iter().filter(|p| **p == color).count()
}

fn runs_out(rt: &mut RealRuntime) -> bool {
    (0..200).any(|_| {
        rt.run_frame();
        rt.finished()
    })
}

#[test]
fn minesweeper_runs_and_takes_input() {
    let Some(winmine) = original("WINMINE.EXE") else { return };
    let mut t = Rig::new();
    t.files.write("C:\\WINDOWS\\WINMINE.EXE", &winmine).unwrap();
    let mut rt = t.start("C:\\WINDOWS\\WINMINE.EXE");
    rt.mouse_event(Some((600, 440)), [false; 3], 0);
    let before = frames(&mut rt, 90);
    assert_eq!(rt.mode, (640, 480));
    let teal = count(&before, TEAL);
    assert!((200_000..300_000).contains(&teal), "desktop and a window: {teal}");
    assert!(RealRuntime::start(&t.files, "C:\\WINDOWS\\CALC.EXE").is_err(), "one at a time");

    // A click shorter than a frame on the first tile, whose top left corner is at (91, 135).
    let tile = |fb: &FrameBuffer| -> Vec<u32> {
        (0..256).map(|i| fb.pixels[(136 + i / 16) * 640 + 92 + i % 16]).collect()
    };
    rt.mouse_event(Some((100, 143)), [false; 3], 0);
    frames(&mut rt, 10);
    rt.mouse_event(Some((100, 143)), [true, false, false], 0);
    rt.mouse_event(Some((600, 440)), [false; 3], 0);
    rt.mouse_event(Some((100, 143)), [false; 3], 0);
    frames(&mut rt, 5);
    rt.mouse_event(Some((600, 440)), [false; 3], 0);
    assert_ne!(tile(&before), tile(&frames(&mut rt, 10)), "the tile was not uncovered");

    let alt = Mods { alt: true, ..Mods::NONE };
    rt.key_event(true, Key::LeftAlt, None, alt);
    rt.key_event(true, Key::F4, None, alt);
    assert!(runs_out(&mut rt), "Alt+F4 ends the program and the machine");
}

#[test]
fn dos_programs_print_and_wait() {
    let mut t = Rig::new();
    // Names that need quoting; and the core can start again after another program.
    t.files.create_dir("D:\\My Games").unwrap();
    for path in ["C:\\WINDOWS\\HELLO.COM", "D:\\My Games\\hello 100%.com"] {
        t.files.write(path, HELLO).unwrap();
        let mut rt = t.start(path);
        let fb = frames(&mut rt, 60);
        assert_eq!(rt.mode, (640, 400), "text mode");
        let line = |y: usize| fb.pixels[y * 640..(y + 16) * 640].iter().filter(|p| **p != 0);
        assert!(line(0).count() > 200, "{path}");
        assert_eq!(count(&fb, 0) + line(0).count() + line(16).count(), 640 * 480, "no error text");
        assert!(!rt.finished());
        rt.key_event(true, Key::Space, Some(' '), Mods::NONE);
        assert!(runs_out(&mut rt));
    }
}

#[test]
fn sound_comes_out() {
    // mov al,3; out 61h,al; mov ah,8; int 21h; ret: the speaker hums until a key is pressed.
    let hum = b"\xB0\x03\xE6\x61\xB4\x08\xCD\x21\xC3";
    let mut t = Rig::new();
    t.files.write("C:\\HUM.COM", hum).unwrap();
    let mut rt = t.start("C:\\HUM.COM");
    frames(&mut rt, 60);
    assert!(rt.sound.started());
}

#[test]
fn batch_files_see_all_drives() {
    let mut t = Rig::new();
    t.files.write("E:\\GO.BAT", b"@ECHO %1> D:\\OUT.TXT\r\n").unwrap();
    let mut program = RealProgram::new("E:\\GO.BAT");
    program.args = "works".into();
    let mut rt = RealRuntime::start_program(&t.files, &program).unwrap();
    frames(&mut rt, 60);
    rt.shutdown();
    assert_eq!(t.files.read("D:\\OUT.TXT").unwrap().trim_ascii(), b"works");
}

#[test]
fn bad_programs_are_refused() {
    let mut t = Rig::new();
    // Earlier versions made this stub.
    t.files
        .write("C:\\WINDOWS\\WIN.COM", b"This is a placeholder. Windows is already running.\r\n")
        .unwrap();
    for (path, why) in [
        ("C:\\NOPE.EXE", "not found"),
        ("C:\\WINDOWS", "not found"),
        ("Q:\\X.EXE", "Drive Q:"),
        ("C:\\README.TXT", "Only .EXE"),
        ("C:\\WINDOWS\\WIN.COM", "placeholder"),
    ] {
        let error = RealRuntime::start(&t.files, path).err().unwrap();
        assert!(error.contains(why), "{path}: {error}");
    }
    assert!(!t.dir.0.join("runtime").exists());
}

#[test]
fn configuration() {
    let mut t = Rig::new();
    // Just enough to be recognized as a Windows program.
    let mut stub = [0; 0x42];
    stub[..2].copy_from_slice(b"MZ");
    stub[0x3C] = 0x40;
    stub[0x40..].copy_from_slice(b"NE");
    for name in ["WINMINE.EXE", "NOTEPAD.EXE", "WRITE.EXE", "WIN.COM"] {
        t.files.write(&format!("C:\\WINDOWS\\{name}"), &stub).unwrap();
    }
    let text = config(&t.files, &RealProgram::new("c:/windows/winmine.exe")).unwrap();
    let root = host::canonicalize(&t.dir.0).unwrap();
    assert!(text.contains(&format!("\nD={0}/D\nE={0}/E\n", root.display())), "{text}");
    assert!(!text.contains("\nC="));
    assert!(text.contains("\nC:\nCD \\WINDOWS\nWINMINE.EXE\nIF ERRORLEVEL"), "{text}");
    // Started from elsewhere, with arguments.
    let program = RealProgram {
        path: "C:\\WINDOWS\\NOTEPAD.EXE".into(),
        args: "README.TXT".into(),
        dir: Some("D:\\GAMES".into()),
    };
    let text = config(&t.files, &program).unwrap();
    assert!(text.contains("\nD:\nCD \\GAMES\nC:\\WINDOWS\\NOTEPAD.EXE README.TXT\n"), "{text}");

    // Write needs Windows itself.
    let write = RealProgram::new("C:\\WINDOWS\\WRITE.EXE");
    assert_eq!(through_windows(&t.files, &write), write);
    t.files.write("C:\\WINDOWS\\SYSTEM\\KRNL386.EXE", b"").unwrap();
    let through = through_windows(&t.files, &write);
    assert_eq!((through.path.as_str(), through.args), ("C:\\WINDOWS\\WIN.COM", write.path));
}

#[test]
fn mouse_acceleration_is_undone() {
    let b = Ballistics { speed: 1, thresholds: (2, 0), interval: 3 };
    for distance in [0, 1, 2, 3, 5, 6, 7, 399, -399, 640] {
        let (mut left, mut steps) = (distance, 0);
        while left != 0 {
            left -= b.step(left).1;
            steps += 1;
        }
        assert!(steps <= 5, "{distance}: {steps}");
    }
    assert_eq!((b.step(10), b.step(-2), b.step(1000)), ((5, 10), (-2, -2), (120, 240)));
    assert_eq!(Ballistics::NONE.step(-50), (-50, -50));
}

#[test]
fn pictures_fit_the_screen() {
    assert_eq!(shown_size(640, 400), (640, 400));
    assert_eq!(shown_size(320, 200), (640, 400));
    assert_eq!(shown_size(720, 400), (640, 355));
    assert_eq!(shown_size(1024, 768), (640, 480));
}
