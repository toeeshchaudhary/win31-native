# Win31 Native

**This is Windows 3.1, rebuilt from scratch in Rust, for any 64-bit Linux PC.**

It starts like it did in 1992, through the memory test, DOS and `win`, and it runs real MS-DOS
programs, too. It is a new program, not Microsoft's code compiled again.

It draws an authentic 640×480 Windows 3.1 desktop with Program Manager, overlapping windows,
drop-down menus, dialogs and a teal background in an ordinary resizable Linux window. The desktop
and its programs are written in Rust. So is the DOS inside it, which runs real DOS programs with
nothing to install. Real 16-bit *Windows* programs, and DOS programs that need protected mode,
are executed by a separate pure-Rust library ([Rust-DOS]), loaded in-process if it is there — no
DOSBox, QEMU, Wine or external process.

**Website:** <https://toeeshchaudhary.github.io/win31-native/>

![Win31 Native desktop](docs/screenshots/desktop.png)

## Contents

- [Quick start](#quick-start)
- [Real DOS and Windows 3.1 programs](#real-dos-and-windows-31-programs)
- [Native Rust apps](#native-rust-apps)
- [Partitions](#partitions)
- [Controls](#controls)
- [Screenshots](#screenshots)
- [Architecture](#architecture)
- [Testing](#testing)
- [What we did](docs/HISTORY.md)
- [Assets and provenance](#assets-and-provenance)
- [License](#license)

## Quick start

Requirements: x86-64 Linux with glibc, Rust (edition 2024; built with Rust 1.100), and network
access on the first build to fetch crates.

```bash
cd win31-native
cargo run --release          # or: scripts/run.sh
scripts/install.sh           # build + install binary, icon, desktop launcher, runtime core
```

The installed launcher appears as **Windows 3.1** in your application menu.

| Option | Meaning |
|---|---|
| `--data-dir PATH` | Directory holding the partitions (default: `$WIN31_DATA`, `./partitions`, or `~/.local/share/win31-native`) |
| `--real DOS_PATH` | Start a real program at once, e.g. `--real 'C:\WINDOWS\WINMINE.EXE'` |
| `--no-boot` | Go straight to the desktop. Any key or click also skips the start-up screens |
| `--frames N` | Exit after N frames (useful for screenshots and tests) |
| `--screenshot PATH` | Write the final 640×480 screen as a PPM image on exit |

`scripts/install.sh` installs the release binary to `~/.local/bin/win31-native`, adds the icon
and `.desktop` launcher under `~/.local/share`, copies the runtime core and its licenses, and
creates `~/.local/share/win31-native`, which the program fills at its first start.

## Real DOS and Windows 3.1 programs

```bash
cargo run --release -- --real 'C:\WINDOWS\WINMINE.EXE'
```

Or from the desktop:

- **DOS (Full Screen)** in Program Manager → Main, or `COMMAND.COM` in Run: the prompt of the
  built-in DOS. `EXIT` leaves it.
- **File Manager**: double-click any `.EXE`, `.COM` or `.BAT` file on C:, D: or E:.
- **Run** dialog: a plain name such as `calc` starts our own program; with its extension, as in
  `calc.exe`, or with a full path, a real program comes first. Names are searched in `C:\`,
  `C:\WINDOWS`, `D:\`, `D:\APPS` and `E:\`.
- **MS-DOS Prompt**: run any program in the current directory or the search paths, with
  arguments (e.g. `calc.exe`, `hello.com`).

The real program takes over the window. **`Ctrl+Alt+Q` returns to the Win31 Native desktop at
once**; unsaved work in the real program is lost. Closing the program normally also returns to
the desktop (after a DOS program, press a key).

Real programs operate on the real partition directories: what they save or delete is really
saved or deleted.

### The built-in DOS

`src/dos/` is a PC and an MS-DOS 6.22 compatible system of our own, compiled into the binary: a
386 processor in real mode, VGA, timers, keyboard and mouse, PC speaker, AdLib and Sound Blaster
16, BIOS and DOS services, XMS memory and a command interpreter with batch files, pipes and
redirection. It needs neither Microsoft
files nor the Rust-DOS library. `.COM`, `.EXE` and `.BAT` files for DOS run in it.

Tried with it: Microsoft's MSD and EXPAND; FreeDOS EDIT, DEBUG, SORT, FIND, FC, TREE, XCOPY,
MEM, DELTREE; the editors TDE and PG, the debugger Insight, ZIP (16-bit); the games Sudoku86,
Flappy Bird, Senet and Space Invaders (P. Reid); the MIDI player DOSMid; Wolfenstein 3D
(shareware) with music and digital sound.

The sound card is at the settings most programs expect: port 220h, IRQ 7, DMA 1 and 5
(`BLASTER=A220 I7 D1 H5 T6`), with an OPL3 synthesizer, also at 388h. Recording gives silence,
and there is no General MIDI port (MPU-401) or Gravis Ultrasound.

What it does not have:

- Protected mode. Programs with DOS/4GW and the like are handed to the Rust-DOS library, started
  again from the beginning; without the library they end with a message. Programs that look for a
  DPMI host (DJGPP programs, FASM) find none, in either.
- 16-bit Windows programs: these always need the Rust-DOS library.
- A floating point unit, EMS memory, serial ports, printers, joysticks and disk access by
  sectors.

### Verified real programs

| Program | Result |
|---|---|
| Windows 3.1 Minesweeper, Calculator, Notepad, Solitaire, Paintbrush, Cardfile, Character Map | start and draw correctly |
| Windows 3.1 Clock | works, but its window can take several seconds to appear |
| Windows 3.1 Write, File Manager, Control Panel, Print Manager, Program Manager | run inside real Windows (started automatically when a full `C:\WINDOWS` is present) |
| `C:\WINDOWS\WIN.COM` | boots actual Windows 3.1 |
| Calendar, PIF Editor, Recorder, RegEdit, Media Player, Sound Recorder, Help, Tutorial | start |
| `MSD.EXE`, `EXPAND.EXE`, `.COM` and `.BAT` files | work (e.g. `C:\WINDOWS\HELLO.COM`) |

The Rust-DOS library has its own DOS and built-in Windows, which are compatibility layers: **not
every program works**. When Windows lacks something a program needs, it ends with a message.
Limitations: no joystick or full clipboard exchange with the desktop, one real program at
a time, US keyboard layout only, x86-64 Linux with glibc only. `Ctrl+F12` opens the core's own
settings, reset at each start.

**No Microsoft programs are built into the binary or installed.** To run the originals, copy your
own Windows 3.1 to `C\WINDOWS` in the data directory. This repository has none either.

The core is searched for at `$WIN31_RUST_DOS_SO`, `./third_party/rust-dos-libretro/`, near the
executable, in `~/.local/share/win31-native/` and in the data directory. Its configuration is
written under `runtime/` in the data directory.

## Native Rust apps

Every one of these is written from scratch in Rust and rendered by our own software framebuffer:

- **Program Manager**: Main, Accessories, Games and System groups; real-app launcher.
- **File Manager**: browse all drives; create, rename, delete files and directories; open files
  with associated native apps or the real runtime.
- **Partition Manager**: create, label, format and delete drives.
- **Notepad**: selection, clipboard, undo, find; preserves line endings/encoding on save.
- **Control Panel**: desktop color and wallpaper (saved), date, system information.
- **About Windows**, **Run** dialog, **task list**, desktop right-click menu.
- **Calculator**: standard view with memory, percent, square root, reciprocal; scientific view with
  trigonometry, logarithms, powers, factorial and parentheses (no number bases or statistics).
- **Clock**: analog or digital, seconds optional.
- **MS-DOS Prompt**: virtual drives with `DIR`, `CD`, `MD`, `RD`, `TYPE`, `COPY`, `DEL`, `REN`,
  `ECHO`, redirection and more; runs native apps or real DOS/Win programs; history and scrollback.
- **Minesweeper**: three levels, flags, chording, safe first click, timer.
- **Paintbrush**: pencil, brush, eraser, fill, line, picker, rectangle, ellipse; opens
  uncompressed BMPs, saves 24-bit BMPs; undo.
- **Write**: word wrap, bold, italic, underline, alignment, find, undo (stores plain text).
- **Solitaire**: playable Klondike with drag/click moves, undo, scoring and timer.

- **Cardfile**: card and list views, search; reads and writes the original's `.CRD` format, except
  cards with pictures.
- **Calendar**: day and month views, notes and alarms. Its `.CAL` files are text, not the
  original's format.
- **Character Map** and **Clipboard Viewer**.
- **Sound Recorder**: plays, edits and saves WAVE files, with effects. It cannot record.
- **Media Player**: WAVE, and MIDI through a small built-in synthesizer.

Sound needs ALSA's `libasound.so.2`, loaded when first used.

## Partitions

Each drive is a real directory on your Linux disk:

```
partitions/
  partitions.json    letter, label and nominal capacity of each drive
  settings.ini       desktop color and wallpaper (created when changed)
  C/  WIN31          Windows and system files (cannot be deleted or formatted)
  D/  APPS           APPS, GAMES, SOURCE (original sample files)
  E/  DATA           DOCUMENTS, PICTURES
```

Use Partition Manager to add new drives (`F:`, `G:`, …), change labels, format, or delete them.
New drives get a nominal 40 MB capacity; edit `capacity` in `partitions.json` to change it.
DOS paths are case-insensitive, cannot escape their drive and do not follow symlinks.
**Deleting or formatting a drive really deletes its files.**

The data directory is the first of: `--data-dir`, `$WIN31_DATA`, `./partitions` if present,
`$XDG_DATA_HOME/win31-native`, `~/.local/share/win31-native`. An empty directory is filled from
the embedded seed on first use.

## Controls

| Input | Action |
|---|---|
| Double-click title bar / control box | Maximize or restore / close |
| Click a minimized icon | Restore |
| Right-click / double-click the desktop | Desktop menu / task list |
| `F10`, `Alt`+letter | Open a menu |
| `Alt+F4` | Close the active window |
| `Ctrl+Alt+Q` | Leave a real program |
| `Ctrl+Esc`, `Alt+Tab` | Task list, next window |
| `Ctrl+Tab`, `Ctrl+F4` | Next group, close group (Program Manager) |
| `Ctrl+N/O/S/F`, `F3` | New, open, save, find, find next (Notepad, Write) |
| `F5` | Time/date (Notepad) |
| `Del`, `F2`, `F5`, `Backspace` | Delete, rename, refresh, up (File Manager) |

Your Linux desktop may keep some of these (such as `Alt+Tab`) for itself.

## Screenshots

Native Rust apps:

![Native apps 1](docs/screenshots/native-apps-1.png)
![Native apps 2](docs/screenshots/native-apps-2.png)


## Architecture

| File | Role |
|---|---|
| `main.rs`, `input.rs`, `view.rs` | Window loop, minifb input/event recorder, integer scaling |
| `dos.rs`, `dos/` | The built-in DOS: processor, chips, VGA, BIOS, DOS services, command interpreter |
| `machine.rs` | Chooses between the built-in DOS and the Rust-DOS library |
| `runtime.rs` | In-process libretro frontend for real Win16 binaries (Rust-DOS) |
| `wm.rs` | Desktop: windows, focus, menus, dialogs, request dispatch |
| `ctx.rs` | Services available to apps: files, settings, clipboard, dialogs, launching |
| `gfx.rs`, `frame.rs`, `menu.rs`, `dialog.rs` | Software framebuffer primitives and window chrome |
| `ui.rs`, `editor.rs`, `icon_grid.rs` | Reusable controls |
| `fs.rs`, `json.rs`, `seed.rs`, `settings.rs` | Partitions, persistence, first-run seed |
| `assets.rs`, `font.rs` | Embedded images and original Windows 3.1 bitmap fonts |
| `apps/` | One module per native application; `apps/mod.rs` has the `App` trait and registry |
| `third_party/rust-dos-libretro/` | Vendored pure-Rust emulator core (GPL-2.0-or-later) |
| `docs/` | Architecture, testing, history and screenshots |

More detail: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

Dependencies are only `minifb` (window/input) and `libloading` (loading the Rust-DOS core).

## Testing

```bash
cargo test
```

**128 tests pass**, covering partitions, filesystem semantics, window management, menus, dialogs,
each native app, and headless real-runtime execution (`WINMINE.EXE`, `.COM`, `.BAT`, input and
video). Set `WIN31_SHOTS=DIR` while testing to save step-by-step PPM screenshots.

Manual smoke tests:

```bash
cargo run --release -- --real 'C:\WINDOWS\WINMINE.EXE' --frames 120 --screenshot /tmp/winmine.ppm
cargo run --release -- --real 'C:\WINDOWS\HELLO.COM'   --frames 60  --screenshot /tmp/hello.ppm
cargo run --release -- --real 'C:\WINDOWS\WIN.COM'     --frames 500 --screenshot /tmp/win31.ppm
```

See [docs/TESTING.md](docs/TESTING.md) for the verification matrix and screenshot commands.

## What we did

The project was built in stages, from a leaked Windows 3.1 source discovery to a working native
desktop and real-binary runtime. In order:

1. Found and downloaded the leaked Windows 3.1 source on the Internet Archive
   (`ibm-os2-v2.x-windows-3.1-source-code` and `win-3-1-os-2-source`), converted the raw CD dump
   to ISO, and extracted 15,071 files (the IBM OS/2 v2.x implementation of Windows 3.1).
2. Used the leaked source and an installed Windows 3.1 copy to extract authentic icons, bitmaps,
   wallpapers and the original System / MS Sans Serif bitmap fonts.
3. Built a native Rust 640×480 desktop: software framebuffer, Windows 3.1 window manager,
   Program Manager, File Manager, Notepad, Partition Manager, Control Panel and About.
4. Implemented the native accessor/game apps: Calculator, Clock, MS-DOS Prompt, Minesweeper,
   Paintbrush, Write and Solitaire.
5. Replaced an early DOSBox prototype with a pure-Rust design after the requirement to avoid
   DOSBox/QEMU and go native.
6. Embedded the pure-Rust [Rust-DOS] libretro core in-process to execute **real** MS-DOS and
   Windows 3.1 binaries in our own window, with in-process video, keyboard and mouse plumbing,
   and wired launching through File Manager, Run, the MS-DOS Prompt and the Real Windows 3.1 app.
7. Added 109 automated tests, packaging/install scripts, desktop launcher, licensing notices and
   documentation, and published the repository on GitHub.

Full timeline and commands: [docs/HISTORY.md](docs/HISTORY.md).

## Assets and provenance

- Icons, bitmaps, wallpapers, audio and fonts are Microsoft's originals, extracted by
  `scripts/extract_assets.py` from the leaked Windows 3.1 source tree and from
  `media/preinstalled/WINDOWS`. `notes/assets.md` lists every asset's source.
- **No Windows source code is committed to this repository.** The leaked source tree lives
  outside the repository and was used only to extract assets; `D:\SOURCE` / `seed/SOURCE` now
  contains small original sample files written for this project.
- No Microsoft programs are in this repository. `.gitignore` keeps out the folders where they
  may be on a developer's machine: `partitions/`, `media/` and `seed/WIN31APPS/`.
- The assets named above remain Microsoft's property and are **not** licensed for
  redistribution: `assets/`, `seed/PICTURES/` and `website/boot-logo.png`.

## License

- Original Win31 Native code: **MIT** — see [LICENSE](LICENSE).
- `third_party/rust-dos-libretro/rust_dos_libretro.so` is unmodified Rust-DOS 1.11.0 under
  **GPL-2.0-or-later**; see `third_party/rust-dos-libretro/LICENSE`,
  `THIRD-PARTY-NOTICES` and `SOURCE.txt`. Source: <https://github.com/dividebysandwich/rust-dos>
  (commit 407b083). If you distribute the core, or this program with it, comply with that
  licence (including offering source).
- Microsoft's assets are covered by their own terms; see [NOTICE.md](NOTICE.md).

Windows and MS-DOS are trademarks of Microsoft. This project is not affiliated with or endorsed
by Microsoft.

[Rust-DOS]: https://github.com/dividebysandwich/rust-dos
