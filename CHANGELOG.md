# Changelog

## Unreleased

- Our own DOS, compiled into the binary: DOS programs and batch files run without any installed
  DOS or Windows and without the Rust-DOS library. **DOS (Full Screen)** in Program Manager opens
  its prompt. The library is still used for 16-bit Windows programs and for protected mode.
- Start-up screens: memory test, DOS, `win`, the original logo, the hourglass; `--no-boot` leaves them out.
- The **Real Windows 3.1** launcher is gone. Real programs still start from File Manager, Run and
  the prompt.
- Sound in real programs. Our DOS has a PC speaker, an OPL3 synthesizer (AdLib) and a Sound
  Blaster 16; what the Rust-DOS library plays is heard, too.
- DOS programs that wait for the blanking before the retrace (Wolfenstein 3D) or that change keys
  in INT 15h now run.
- The repository no longer contains Microsoft programs. About no longer speaks for Microsoft.
- New native apps: Cardfile, Calendar, Character Map, Clipboard Viewer, Sound Recorder and Media
  Player; scientific view in Calculator.
- Microsoft programs are no longer embedded in the binary or copied by the installer.
- A plain program name in Run starts the native app; `NAME.EXE` still prefers a real one.

## 0.1.0 — 2026-12-26

Initial release of **Win31 Native**.

### Native desktop

- 640×480 software-rendered Windows 3.1 desktop in a resizable `minifb` window.
- Authentic look: 2 px bevels, title bars, control menus, minimized icons, dialogs, menus with
  shortcuts, tiled wallpaper, software cursor.
- Window manager: drag, resize, focus, minimize, maximize/restore, cascade, task list.
- Program Manager groups (Main, Accessories, Games, System).
- File Manager, Notepad, Partition Manager, Control Panel, About, Run dialog.
- Multiple partitions C:, D:, E: backed by real host directories with `partitions.json`;
  create/label/format/delete drives.
- Native apps: Calculator, Clock, MS-DOS Prompt, Minesweeper, Paintbrush, Write, Solitaire.
- Original Windows 3.1 bitmap fonts and extracted icon/bitmap assets embedded in the binary.
- Embedded first-run seed; install script, desktop launcher and icon.

### Real DOS and Windows 3.1 execution

- In-process pure-Rust Rust-DOS 1.11.0 libretro core loaded with `libloading`; no DOSBox/QEMU.
- Runs real Windows 3.1 `.EXE` programs (Minesweeper, Calculator, Notepad, Solitaire, Paintbrush,
  Cardfile, Character Map, Clock, Write/Control Panel/etc. inside real Windows), `WIN.COM`,
  MS-DOS `.COM` and `.BAT` files.
- Launch from File Manager, Run dialog, MS-DOS Prompt, Program Manager's **Real Windows 3.1**
  launcher, or `--real 'C:\PATH\PROG.EXE'`.
- Keyboard, mouse and wheel input forwarded to the core; `Ctrl+Alt+Q` returns to the desktop.

### Quality

- 109 automated tests.
- Docs: README, `docs/ARCHITECTURE.md`, `docs/HISTORY.md`, `docs/TESTING.md`,
  `third_party/README.md`, `notes/README.md`, licence/notices, screenshots.
- Repository initialized and published on GitHub.
