# What we did — project history

This is the full story of **Win31 Native**, from finding the leaked Windows 3.1 source to running
real Windows 3.1 and MS-DOS programs in a native Rust Linux window.

## 1. Found the leaked Windows 3.1 source

- Searched the Internet Archive after a request for “the leaked Windows 3.1 source”.
- Found two items containing the **IBM OS/2 v2.x implementation of Windows 3.1**:
  - `https://archive.org/details/ibm-os2-v2.x-windows-3.1-source-code` — full raw CloneCD dump
    (`Win31.bin`, `Win31.cue`, `.scram`, `.state`, `.subcode`, `.toc`, `.log`), linked from
    Hacker News item 51046210.
  - `https://archive.org/details/win-3-1-os-2-source` — alternate upload, same `Win31.bin`/`.cue`.
- Downloaded `Win31.bin` (236,361,888 bytes) and `Win31.cue`.
- Converted the raw Mode-1/2352 CD image to a normal 2048-byte-sector ISO with a small Python
  script, giving `Win31.iso` (205,811,712 bytes, volume label `970720_0047`, `OS2_SRC`).
- Extracted the ISO: **15,071 files, ~181 MB**, containing `dos/`, `sonic/`, `win31/` and
  `winhelp/` source trees, plus the Microsoft C/MASM toolchain.
- SHA-256 of the original image:
  - `Win31.bin`: `5ee54d3584d5895f794acbfc34d308fea6d14563520e4b261739ef80b67c4b5f`
  - `Win31.iso`: `6676e3b8d593c93ff910754ad7e8e0cd6feebdc04e12ae8fed6465598fc2c234`
- The source tree is kept outside this repository. **No Windows
  source code is committed to this repository.**

## 2. First approach: emulation, then native Rust

The first request was a version of Windows 3.1 that runs as a windowed Linux app with different
partitions. We started testing DOSBox as a launcher backend and downloaded its packages.

The requirement then became strict: **no DOSBox, no QEMU, no emulator process — a native build in
Rust.** The DOSBox packages were removed from the project and replaced by a pure-Rust desktop.

An initial plan was to use a small x86/DOS environment written inside the app, and to grow that
toward Win16 support. After building the native desktop and apps, the remaining requirement was
to actually run real Windows 3.1 and MS-DOS binaries, not only reimplementations. We integrated
the pure-Rust **Rust-DOS** libretro core in-process to provide real binary compatibility.

## 3. Asset pipeline

`scripts/extract_assets.py`:

- Extracted **75 images** into `assets/pack.bin`:
  - application and system icons from the leaked source (`.ICO`),
  - original Windows 3.1 wallpapers and Paintbrush/Minesweeper bitmaps,
  - splash image.
- Extracted the original Windows 3.1 bitmap fonts (`VGASYS.FON`, `MS Sans Serif`) from
  `media/preinstalled/WINDOWS/SYSTEM` into `assets/font_system.bin` and
  `assets/font_sans.bin`.
- Copied sounds (`TADA.WAV`, `DING.WAV`, `CHIMES.WAV`) into `assets/wav/`.
- Wrote `src/assets.rs` and `src/font.rs` (std-only) to embed and render the bitmaps and bitmap
  fonts with no external crates.
- Documented every asset's origin in `notes/assets.md`.

## 4. Native Rust desktop (core)

The core:

- 640×480 logical framebuffer rendered pixel-perfect and scaled by an integer factor in a
  resizable `minifb` window.
- Authentic Windows 3.1 look: 2 px bevels, navy active title bars, white inactive title bars,
  teal desktop, drop shadows, no gradients or rounded corners, software mouse cursor.
- Window manager: drag, resize, minimize to desktop icons, maximize/restore, focus/z-order,
  control menu, cascade, task list, Alt+Tab/Ctrl+Esc, wallpaper.
- Program Manager with Main/Accessories/Games/System groups; File Manager; Notepad; Partition
  Manager; Control Panel; About; Run dialog.
- **Partitions:** C:, D:, E: are real host directories with `partitions.json` metadata. Partition
  Manager can create (`F:`, …), label, format and delete drives. DOS path rules are enforced.
- First-run seed data embedded from `src/seed.rs`.
- 49 tests at the end of the core phase.

## 5. Native apps

The remaining native apps:

- **Calculator** with memory, percent, square root, reciprocal, keyboard/mouse input.
- **Clock** analog/digital with optional seconds.
- **MS-DOS Prompt** with a virtual shell (`DIR`, `CD`, `MD`, `RD`, `TYPE`, `COPY`, `DEL`, `REN`,
  `ECHO`, redirection, history, scrollback, program launching).
- **Minesweeper** (Beginner/Intermediate/Expert, flags, chording, safe first click, timer).
- **Paintbrush** (pencil, brush, eraser, fill, line, picker, rectangle, ellipse, BMP open/save,
  undo, 16-colour palette).
- **Write** (word-wrap, styles, alignment, find, undo).
- **Solitaire** (Klondike, click/drag moves, foundations, undo, scoring).
- 50 more tests (99 total at that stage).

## 6. Real MS-DOS and Windows 3.1 execution

Real binary execution:

- Vendored the prebuilt pure-Rust **Rust-DOS 1.11.0** libretro core at
  `third_party/rust-dos-libretro/rust_dos_libretro.so` (61 MB, GPL-2.0-or-later, commit 407b083).
- Loaded it in-process with `libloading`; no external process, no DOSBox, no QEMU.
- Implemented `src/runtime.rs`: libretro environment/video/keyboard/mouse callbacks, config
  generation mapping all partitions, content = `partitions/C`, autoexec launching the requested
  DOS path, frame conversion to our 640×480 framebuffer, cleanup on exit.
- Added `--real DOS_PATH` CLI option and wired launching from:
  - **File Manager** (double-click `.EXE`, `.COM`, `.BAT`),
  - **Run** dialog (search C:/C:\WINDOWS/D:/D:\APPS/E: for real executables),
  - **MS-DOS Prompt**,
  - new **Real Windows 3.1** launcher in Program Manager (icons for real apps).
- Input: raw minifb key events paired with typed characters to libretro keycodes/modifiers,
  relative mouse movement/buttons/wheel via `retro_input_state`, `Ctrl+Alt+Q` exits back to the
  native desktop.
- Copied the real Windows 3.1 program files from `media/preinstalled/WINDOWS` into
  `partitions/C/WINDOWS`; embedded a subset plus real `WIN.COM` in `seed/WIN31APPS`.
- Verified real programs in screenshots:
  - Minesweeper, Calculator, Notepad, Solitaire, Paintbrush, Cardfile, Character Map, Clock.
  - Write, File Manager, Control Panel, Print Manager, Program Manager inside real Windows.
  - `C:\WINDOWS\WIN.COM` boots actual Windows 3.1.
  - DOS `.COM` (our `HELLO.COM`) and `.BAT` files run in text mode.
- Added 10 runtime tests (109 total), including headless execution of real `WINMINE.EXE` and DOS
  binaries, and fixed the clock test flakiness.
- Updated `scripts/install.sh` to install the core, its licences, partitions and real Windows
  files for the current user.

## 7. Repository

- Removed leaked source files from the repository data; `D:\SOURCE` / `seed/SOURCE` now contains
  original sample files (`HELLO.C`, `README.TXT`, `NOTES.TXT`) written for this project.
- Added documentation: this history, `docs/ARCHITECTURE.md`, `docs/TESTING.md`, `third_party/
  README.md`, `notes/README.md`, `LICENSE`, `NOTICE.md`, `CHANGELOG.md`.
- Added screenshots under `docs/screenshots/`.
- Initialized Git and published the repository on GitHub (private by default because it contains
  Microsoft binaries/assets that are not licensed for redistribution).

## Tools used

- Rust 1.100, Cargo, `minifb` 0.29.1, `libloading` 0.8.
- Python 3 + Pillow for asset extraction and screenshots.
- Git / GitHub CLI.
