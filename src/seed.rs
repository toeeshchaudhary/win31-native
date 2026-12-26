//! First-run contents of the default partitions.

use crate::fs::{FileSystem, Result};

const FILES: &[(&str, &[u8])] = &[
    (r"C:\AUTOEXEC.BAT", b"@ECHO OFF\r\nPROMPT $P$G\r\nPATH C:\\WINDOWS;C:\\;D:\\APPS\r\nSET TEMP=C:\\WINDOWS\\TEMP\r\n"),
    (r"C:\CONFIG.SYS", b"DEVICE=C:\\WINDOWS\\HIMEM.SYS\r\nDOS=HIGH,UMB\r\nFILES=40\r\nBUFFERS=20\r\nSTACKS=9,256\r\n"),
    (r"C:\README.TXT", README.as_bytes()),
    (r"C:\WINDOWS\WIN.INI", b"[windows]\r\nspooler=yes\r\nBeep=yes\r\nBorderWidth=3\r\nCursorBlinkRate=530\r\nDoubleClickSpeed=452\r\nPrograms=com exe bat pif\r\n\r\n[Desktop]\r\nPattern=(None)\r\nIconSpacing=75\r\n\r\n[Extensions]\r\ntxt=notepad.exe ^.txt\r\nini=notepad.exe ^.ini\r\nbmp=pbrush.exe ^.bmp\r\nwri=write.exe ^.wri\r\n\r\n; Win31 Native keeps its own desktop settings in settings.ini\r\n; next to the partition directories.\r\n"),
    (r"C:\WINDOWS\SYSTEM.INI", b"[boot]\r\nshell=progman.exe\r\nsystem.drv=system.drv\r\ndisplay.drv=vga.drv\r\nkeyboard.drv=keyboard.drv\r\nmouse.drv=mouse.drv\r\n\r\n[boot.description]\r\ndisplay.drv=VGA 640x480\r\nsystem.drv=Linux (native)\r\n\r\n[386Enh]\r\n32BitDiskAccess=OFF\r\ndevice=*vpicd\r\n"),
    (r"C:\WINDOWS\README.TXT", b"This directory holds sample Windows system files.\r\n\r\nThey are plain text and safe to edit; nothing here is needed for\r\nWin31 Native to run.\r\n"),
    (r"C:\WINDOWS\TADA.WAV", include_bytes!("../assets/wav/TADA.WAV")),
    (r"C:\WINDOWS\DING.WAV", include_bytes!("../assets/wav/DING.WAV")),
    (r"C:\WINDOWS\CHIMES.WAV", include_bytes!("../assets/wav/CHIMES.WAV")),
    (r"D:\APPS\README.TXT", b"Install your applications here.\r\n"),
    (r"D:\GAMES\README.TXT", b"Minesweeper and Solitaire live in the Games group\r\nof Program Manager. Good luck!\r\n"),
    (r"D:\SOURCE\HELLO.C", include_bytes!("../seed/SOURCE/HELLO.C")),
    (r"D:\SOURCE\README.TXT", include_bytes!("../seed/SOURCE/README.TXT")),
    (r"D:\SOURCE\NOTES.TXT", include_bytes!("../seed/SOURCE/NOTES.TXT")),
    (r"E:\DOCUMENTS\WELCOME.TXT", WELCOME.as_bytes()),
    (r"E:\PICTURES\MARBLE.BMP", include_bytes!("../seed/PICTURES/MARBLE.BMP")),
    (r"E:\PICTURES\CASTLE.BMP", include_bytes!("../seed/PICTURES/CASTLE.BMP")),
    (r"E:\PICTURES\WINLOGO.BMP", include_bytes!("../seed/PICTURES/WINLOGO.BMP")),
];

const README: &str = "Win31 Native - native Rust build for Linux\r\n\
\r\n\
Drives\r\n\
------\r\n\
C:  WIN31   Windows and system files\r\n\
D:  APPS    applications, games and sample source code\r\n\
E:  DATA    your documents and pictures\r\n\
\r\n\
Use Partition Manager in the Main group to add more drives.\r\n\
Every drive is an ordinary directory on your Linux disk.\r\n";

const WELCOME: &str = "Welcome to Windows!\r\n\
\r\n\
Things to try:\r\n\
\r\n\
\x20 * Double-click an icon in Program Manager to start a program.\r\n\
\x20 * Open File Manager and look around drives C:, D: and E:.\r\n\
\x20 * Choose a wallpaper with the Desktop icon in Control Panel.\r\n\
\x20 * Press Ctrl+Esc to switch between running programs.\r\n\
\r\n\
Edit this file and press Ctrl+S to save it.\r\n";

const DIRS: &[&str] = &[
    r"C:\WINDOWS",
    r"C:\WINDOWS\TEMP",
    r"C:\WINDOWS\SYSTEM",
    r"D:\APPS",
    r"D:\GAMES",
    r"D:\SOURCE",
    r"E:\DOCUMENTS",
    r"E:\PICTURES",
];

/// Creates C:, D: and E: with their sample files. Expects a file system without partitions.
pub fn seed(fs: &mut FileSystem) -> Result<()> {
    debug_assert!(fs.partitions().is_empty());
    for label in ["WIN31", "APPS", "DATA"] {
        fs.create_partition(label)?;
    }
    for dir in DIRS {
        fs.create_dir(dir)?;
    }
    for (path, data) in FILES {
        fs.write(path, data)?;
    }
    Ok(())
}
