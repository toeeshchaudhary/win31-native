use std::fs;

use super::*;
use crate::tests::TempDir;

struct Rig {
    m: Box<Machine>,
    dir: TempDir,
}

fn capture(files: &[(&str, &[u8])], lines: &[&str]) -> Rig {
    let dir = TempDir::new();
    for (name, data) in files {
        let path = dir.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    let drive =
        Drive { letter: b'C', root: dir.0.clone(), label: "Test".into(), capacity: 64 << 20 };
    let mut m = Box::new(Machine::new(vec![drive]));
    let variables = vec![("PATH".into(), "C:\\".into()), ("PROMPT".into(), "$P$G".into())];
    let lines = lines.iter().map(|l| l.to_string()).collect();
    m.start_shell(Shell::first(variables, lines)).unwrap();
    Rig { m, dir }
}

impl Rig {
    /// Runs until the machine is done, for at most ten seconds of its time.
    fn finish(&mut self) {
        for _ in 0..600 {
            if self.m.finished {
                break;
            }
            self.m.run(FRAME);
        }
        assert!(self.m.finished, "still running at {}\n{}", self.m.location(), self.screen());
        assert_eq!(self.m.failure, None);
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.m.run(FRAME);
        }
    }

    fn screen(&self) -> String {
        let text = &self.m.bus.ram[0xB_8000..][..4000];
        let rows = text.chunks(160).map(|row| {
            let codes: Vec<u8> = row.iter().step_by(2).copied().collect();
            disk::text(&codes).trim_end().to_string()
        });
        rows.collect::<Vec<_>>().join("\n").trim_end().to_string()
    }

    fn type_text(&mut self, what: &str) {
        for c in what.chars() {
            let code = match c {
                '\n' => 0x1C0D,
                c => u16::from(glyphs::from_unicode(c).unwrap()),
            };
            assert!(self.m.put_key(code));
            self.frames(1);
        }
        self.frames(3);
    }

    fn read(&self, name: &str) -> String {
        String::from_utf8(fs::read(self.dir.0.join(name)).unwrap()).unwrap()
    }
}

/// Runs lines as a batch file and returns the screen.
fn batch(files: &[(&str, &[u8])], lines: &[&str]) -> (Rig, String) {
    let mut rig = capture(files, &[&["@ECHO OFF"], lines].concat());
    rig.finish();
    let screen = rig.screen();
    (rig, screen)
}

#[test]
fn batch_language() {
    let (_, s) = batch(
        &[
            ("SUB.BAT", b"ECHO sub %1 %2\r\nSHIFT\r\nECHO now %1\r\n"),
            ("A.TXT", b"x"),
            ("B.TXT", b"y"),
        ],
        &[
            "ECHO hello  world",
            "ECHO.",
            "SET NAME=value",
            "ECHO [%name%] 100%%",
            "IF \"%NAME%\"==\"value\" ECHO equal",
            "IF NOT EXIST A.TXT ECHO wrong",
            "IF EXIST C:\\NUL ECHO root",
            "GOTO over",
            "ECHO skipped",
            ":over",
            "CALL SUB one two",
            "FOR %%f IN (*.TXT z) DO ECHO file %%f",
            "NOSUCH",
            "GOTO nowhere",
            "ECHO not reached",
        ],
    );
    assert_eq!(
        s,
        "hello  world\n\n[value] 100%\nequal\nroot\nsub one two\nnow two\nfile A.TXT\nfile B.TXT\n\
         file z\nBad command or file name\nLabel not found"
    );
}

#[test]
fn file_commands() {
    let (rig, s) = batch(
        &[("ONE.TXT", b"1\r\n"), ("TWO.TXT", b"2\r\n")],
        &[
            "MD SUB",
            "COPY *.TXT SUB",
            "COPY ONE.TXT+TWO.TXT ALL.DAT",
            "REN SUB\\*.TXT *.BAK",
            "DEL ONE.TXT",
            "CD SUB",
            "CD",
            "ECHO first> OUT.LOG",
            "ECHO second>> OUT.LOG",
            "TYPE OUT.LOG",
            "CD ..",
            "RD SUB",
            "TYPE SUB\\TWO.BAK | MORE > PIPED",
            "DIR /B > LIST",
        ],
    );
    assert_eq!(rig.read("ALL.DAT"), "1\r\n2\r\n");
    assert_eq!(rig.read("SUB/ONE.BAK"), "1\r\n");
    assert_eq!(rig.read("SUB/OUT.LOG"), "first\r\nsecond\r\n");
    assert!(rig.read("PIPED").starts_with("2\r\n"));
    assert_eq!(rig.read("LIST"), "ALL.DAT\r\nLIST\r\nPIPED\r\nSUB\r\nTWO.TXT\r\n");
    assert!(s.contains("        2 file(s) copied"), "{s}");
    assert!(s.contains("C:\\SUB\nfirst\nsecond\nInvalid path, not directory"), "{s}");
}

#[test]
fn directory_listing() {
    let (_, s) = batch(&[("LONG FILE NAME.TXT", &[b'x'; 1234]), ("D/X", b"")], &["DIR"]);
    assert!(s.contains(" Volume in drive C is TEST\n Directory of C:\\\n\n"), "{s}");
    assert!(s.contains("D            <DIR>"), "{s}");
    assert!(s.contains("LONGFI~1 TXT          1,234 "), "{s}");
    assert!(s.contains("        2 file(s)          1,234 bytes\n"), "{s}");
}

#[test]
fn nothing_outside_the_drive() {
    let secret = TempDir::new();
    fs::write(secret.0.join("S.TXT"), "secret").unwrap();
    let mut rig = capture(
        &[("A.TXT", b"a")],
        &[
            "@ECHO OFF",
            "TYPE LINK\\S.TXT",
            "TYPE ..\\S.TXT",
            "TYPE S.TXT",
            "COPY A.TXT S.TXT",
            "DIR /B",
        ],
    );
    std::os::unix::fs::symlink(&secret.0, rig.dir.0.join("LINK")).unwrap();
    std::os::unix::fs::symlink(secret.0.join("S.TXT"), rig.dir.0.join("S.TXT")).unwrap();
    rig.finish();
    let s = rig.screen();
    assert!(!s.contains("secret") && !s.contains("LINK"), "{s}");
    assert_eq!(fs::read_to_string(secret.0.join("S.TXT")).unwrap(), "secret");
}

#[test]
fn prompt_and_line_editing() {
    let mut rig = capture(&[], &[]);
    rig.frames(3);
    rig.type_text("ecoh\x08\x08ho hi\n");
    assert!(rig.screen().ends_with("C:\\>echo hi\nhi\n\nC:\\>"), "{}", rig.screen());
    // The previous line comes back.
    assert!(rig.m.put_key(0x4800));
    rig.frames(2);
    rig.type_text("!\n");
    assert!(rig.screen().ends_with("C:\\>echo hi!\nhi!\n\nC:\\>"), "{}", rig.screen());
    rig.type_text("copy con new.txt\nline 1\nline 2\n\x1A\n");
    assert_eq!(rig.read("NEW.TXT"), "line 1\r\nline 2\r\n");
    rig.type_text("exit\n");
    rig.finish();
}

#[test]
fn keys_arrive_through_the_hardware() {
    let mut rig = capture(&[], &[]);
    rig.frames(3);
    let mut press = |key: Key| {
        let (_, code) = scancode(key).unwrap();
        rig.m.bus.key(&[code, code | 0x80]);
        rig.m.run(FRAME);
    };
    for key in [Key::V, Key::E, Key::R, Key::Enter] {
        press(key);
    }
    rig.frames(3);
    assert!(rig.screen().contains("C:\\>ver\n\nWin31 Native DOS"), "{}", rig.screen());
}

/// Reads its own command line, asks for a key by INT 21h and ends with its code.
#[test]
fn com_programs() {
    let program: &[u8] = &[
        0xB4, 0x09, 0xBA, 0x1D, 0x01, 0xCD, 0x21, // mov ah,9; mov dx,msg; int 21h
        0xBE, 0x81, 0x00, 0xAC, 0x3C, 0x0D, 0x74,
        0x06, // mov si,81h; l: lodsb; cmp al,13; je e
        0xB4, 0x0E, 0xCD, 0x10, 0xEB, 0xF5, // mov ah,0Eh; int 10h; jmp l
        0xB4, 0x08, 0xCD, 0x21, // e: mov ah,8; int 21h
        0xB4, 0x4C, 0xCD, 0x21, // mov ah,4Ch; int 21h
        b'T', b'a', b'i', b'l', b':', b'$',
    ];
    let lines = ["@ECHO OFF", "P a b", "IF ERRORLEVEL 65 IF NOT ERRORLEVEL 66 ECHO  code A"];
    let mut rig = capture(&[("P.COM", program)], &lines);
    rig.frames(5);
    assert_eq!(rig.screen(), "Tail: a b");
    assert!(!rig.m.finished);
    rig.type_text("A");
    rig.finish();
    assert_eq!(rig.screen(), "Tail: a b code A");
}

#[test]
fn programs_may_change_keys() {
    let program: &[u8] = &[
        0xB8, 0x15, 0x25, 0xBA, 0x10, 0x01, 0xCD, 0x21, // mov ax,2515h; mov dx,h; int 21h
        0xB4, 0x08, 0xCD, 0x21, 0xB4, 0x4C, 0xCD,
        0x21, // mov ah,8; int 21h; mov ah,4Ch; int 21h
        0x80, 0xFC, 0x4F, 0x75, 0x02, 0xB0, 0x30,
        0xCF, // h: cmp ah,4Fh; jne i; mov al,30h; i: iret
    ];
    let lines = ["@ECHO OFF", "P", "IF ERRORLEVEL 98 IF NOT ERRORLEVEL 99 ECHO code b"];
    let mut rig = capture(&[("P.COM", program)], &lines);
    rig.frames(5);
    rig.m.bus.key(&[0x1E]);
    rig.finish();
    assert_eq!(rig.screen(), "code b");
}

/// A sound card driver in small: finds the card, plays a block by DMA, waits for its interrupt.
#[test]
fn sound_by_dma_and_interrupt() {
    let program: &[u8] = &[
        0xB8, 0x0F, 0x25, 0xBA, 0x4B, 0x01, 0xCD, 0x21, // mov ax,250Fh; mov dx,h; int 21h
        0xBE, 0x5B, 0x01, 0xAC, 0x3C, 0xFF, 0x74,
        0x08, // mov si,list; l: lodsb; cmp al,-1; je w
        0x88, 0xC2, 0xB6, 0x00, 0xAC, 0xEE, 0xEB,
        0xF3, // mov dl,al; mov dh,0; lodsb; out dx,al; jmp l
        0xB2, 0x2C, 0xB6, 0x02, 0xAC, 0x3C, 0xFF,
        0x74, // w: mov dx,22Ch; m: lodsb; cmp al,-1; je n
        0x03, 0xEE, 0xEB, 0xF8, // out dx,al; jmp m
        0xF4, 0x80, 0x3E, 0x5A, 0x01, 0x00, 0x74, 0xF8, // n: hlt; cmp byte [seen],0; je n
        0xB8, 0x07, 0x4C, 0xCD, 0x21, // mov ax,4C07h; int 21h
    ];
    let mut program = program.to_vec();
    program.resize(0x4B, 0x90);
    // h: push ax; push dx; mov dx,22Eh; in al,dx; mov al,20h; out 20h,al; inc [seen]; pop; pop; iret
    program.extend([0x50, 0x52, 0xBA, 0x2E, 0x02, 0xEC, 0xB0, 0x20, 0xE6, 0x20, 0x2E, 0xFE, 0x06]);
    program.extend([0x64, 0x01, 0x5A, 0x58, 0xCF]);
    // The list and the flag follow the handler; put their places into the code.
    let (list, seen) = (0x100 + program.len() as u16 + 1, 0x100 + program.len() as u16);
    program[9..11].copy_from_slice(&list.to_le_bytes());
    program[0x27..0x29].copy_from_slice(&seen.to_le_bytes());
    program[0x58..0x5A].copy_from_slice(&seen.to_le_bytes());
    program.push(0);
    // Channel 1 reads 100h bytes from the text screen, which is at B8000h.
    program
        .extend([0x0A, 5, 0x0C, 0, 0x0B, 0x49, 2, 0, 2, 0x80, 0x83, 0x0B, 3, 0xFF, 3, 0, 0x0A, 1]);
    program.extend([0xFF, 0x40, 156, 0x14, 0xFE, 0, 0xFF]);
    let mut rig = capture(&[("P.COM", &program)], &["@ECHO OFF", "P", "IF ERRORLEVEL 7 ECHO ok"]);
    rig.finish();
    assert_eq!(rig.screen(), "ok");
    // 255 bytes at 10 kHz, of which every second is the grey 7: nearly the lowest level.
    let loud = rig.m.bus.audio.out.iter().filter(|v| **v < -10000).count();
    assert!((2300..2700).contains(&loud), "{loud}");
}

#[test]
fn speaker() {
    // mov al,0B6h; out 43h,al; mov al,A9h; out 42h,al; mov al,4; out 42h,al: 1000 Hz
    // mov al,3; out 61h,al; hlt six times; mov al,0; out 61h,al; ret
    let program = [
        0xB0, 0xB6, 0xE6, 0x43, 0xB0, 0xA9, 0xE6, 0x42, 0xB0, 0x04, 0xE6, 0x42, 0xB0, 0x03, 0xE6,
        0x61, 0xF4, 0xF4, 0xF4, 0xF4, 0xF4, 0xF4, 0xB0, 0x00, 0xE6, 0x61, 0xC3,
    ];
    let (rig, _) = batch(&[("P.COM", &program)], &["P"]);
    let left: Vec<i16> = rig.m.bus.audio.out.iter().step_by(2).copied().collect();
    let rises = left.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    // Six ticks of 55 ms, the first of which may be short.
    assert!((270..=335).contains(&rises), "{rises}");
}

#[test]
fn memory_blocks() {
    let mut rig = capture(&[], &["REM"]);
    let m = &mut rig.m;
    let all = m.largest();
    assert!(u32::from(all) * 16 > 600 * 1024);
    let a = m.allocate(100, 7).unwrap();
    let b = m.allocate(200, 7).unwrap();
    assert_eq!(b, a + 101);
    assert_eq!(m.resize(a, 101).unwrap_err(), (8, 100));
    m.resize(a, 40).unwrap();
    m.release(b).unwrap();
    assert_eq!(m.release(b), Err(9));
    m.resize(a, 300).unwrap();
    m.strategy = 2;
    let high = m.allocate(16, 7).unwrap();
    assert_eq!(high, 0xA000 - 16);
    m.release_all(7);
    assert_eq!(m.largest(), all);
}

#[test]
fn a_program_in_a_loop_can_be_broken_off() {
    let looping: &[u8] = &[0xB4, 0x0B, 0xCD, 0x21, 0xEB, 0xFA]; // l: mov ah,0Bh; int 21h; jmp l
    let mut rig = capture(&[("L.COM", looping)], &["@ECHO OFF", "L", "ECHO after"]);
    rig.frames(5);
    assert!(!rig.m.finished);
    rig.type_text("\x03");
    rig.finish();
    assert_eq!(rig.screen(), "^C\nafter");
}

/// An EXE file whose data segment has to be relocated. It loads TOOL.COM with 4B01h, prints
/// what is at its first instruction, and then runs it through COMMAND.COM.
#[test]
fn exe_files_and_child_programs() {
    let code: &[u8] = &[
        0xB8, 0x05, 0x00, 0x8E, 0xD8, // mov ax,DATA; mov ds,ax
        0xB4, 0x4A, 0xBB, 0x40, 0x00, 0xCD, 0x21, // mov ah,4Ah; mov bx,40h; int 21h
        0x1E, 0x07, 0xBB, 0x20, 0x00, // push ds; pop es; mov bx,20h
        0x8C, 0x5F, 0x04, // mov [bx+4],ds
        0xBA, 0x00, 0x00, 0xB8, 0x00, 0x4B, 0xCD, 0x21, // mov dx,0; mov ax,4B00h; int 21h
        0x72, 0x0A, // jc e
        0xB4, 0x4D, 0xCD, 0x21, // mov ah,4Dh; int 21h
        0xB4, 0x4C, 0xCD, 0x21, // mov ah,4Ch; int 21h
        0x90, 0x90, // nop; nop
        0xB8, 0xFF, 0x4C, 0xCD, 0x21, // e: mov ax,4CFFh; int 21h
    ];
    let mut image = code.to_vec();
    image.resize(0x50, 0);
    image.extend(b"\\COMMAND.COM\0");
    image.resize(0x70, 0);
    image.extend([0, 0, 0x40, 0, 0, 0]); // same environment, tail at DATA:40h
    image.resize(0x90, 0);
    image.extend(b"\x07/C TOOL\r");
    let words = [0x5A4D, 32 + image.len() as u16, 1, 1, 2, 32, 0xFFFF, 0x10, 0x100, 0, 0, 0, 0x1C];
    let mut exe: Vec<u8> = words.into_iter().flat_map(u16::to_le_bytes).collect();
    exe.extend([0, 0, 1, 0, 0, 0]); // relocation: the word at 0:1
    exe.extend(image);
    // mov ax,4C07h; int 21h
    let (_, s) = batch(
        &[("P.EXE", &exe), ("TOOL.COM", &[0xB0, b'T', 0xCD, 0x29, 0xB8, 7, 0x4C, 0xCD, 0x21])],
        &["P", "IF ERRORLEVEL 7 IF NOT ERRORLEVEL 8 ECHO  seven"],
    );
    assert_eq!(s, "T seven");
}

#[test]
fn xms_memory() {
    let mut rig = capture(&[], &["REM"]);
    let m = &mut rig.m;
    let call = |m: &mut Machine, ax: u16, dx: u16| {
        m.cpu.set_w(cpu::AX, ax);
        m.cpu.set_w(cpu::DX, dx);
        m.xms_call();
        (m.cpu.w(cpu::AX), m.cpu.w(cpu::DX))
    };
    let (total, _) = call(m, 0x0800, 0);
    assert_eq!(total, 16 * 1024 - 64);
    let (ok, handle) = call(m, 0x0900, 100);
    assert_eq!((ok, call(m, 0x0800, 0).0), (1, total - 100));
    // There and back again.
    m.bus.write_bytes(0x5_0000, b"some data!");
    let table = |m: &mut Machine, from: (u16, u32), to: (u16, u32)| {
        m.bus.write32(0x6_0000, 10);
        m.bus.write16(0x6_0004, from.0);
        m.bus.write32(0x6_0006, from.1);
        m.bus.write16(0x6_000A, to.0);
        m.bus.write32(0x6_000C, to.1);
        m.cpu.s[cpu::DS] = 0x6000;
        m.cpu.set_w(cpu::SI, 0);
    };
    table(m, (0, 0x5000_0000), (handle, 102_390));
    assert_eq!(call(m, 0x0B00, 0).0, 1);
    table(m, (handle, 102_390), (0, 0x5000_0100));
    assert_eq!(call(m, 0x0B00, 0).0, 1);
    assert_eq!(m.bus.read_bytes(0x5_0100, 10), b"some data!");
    table(m, (handle, 102_391), (0, 0x5000_0100));
    assert_eq!((call(m, 0x0B00, 0).0, m.cpu.low(cpu::BX)), (0, 0xA4));
    assert_eq!(call(m, 0x0A00, handle).0, 1);
    assert_eq!(call(m, 0x0A00, handle).0, 0);
}

#[test]
fn programs_beyond_this_dos() {
    let mut windows = b"MZ".to_vec();
    windows.resize(0x3C, 0);
    windows.extend([0x40, 0, 0, 0]);
    windows.extend(b"NE");
    windows.resize(0x40 + 0x36, 0);
    windows.push(2);
    // smsw ax; or al,1; lmsw ax
    let protected: &[u8] = &[0x0F, 0x01, 0xE0, 0x0C, 0x01, 0x0F, 0x01, 0xF0, 0xEB, 0xFE];
    for (name, data, why) in
        [("W.EXE", &windows[..], "Windows"), ("P.COM", protected, "protected mode")]
    {
        let line = format!("{name} /x");
        let mut rig = capture(&[(name, data)], &["@ECHO OFF", &line]);
        rig.frames(5);
        assert!(rig.m.finished);
        assert_eq!(rig.m.failure, Some(why));
        let program = rig.m.launched.clone().unwrap();
        assert_eq!((program.path, program.args), (format!("C:\\{name}"), "/x".to_string()));
    }
}
