# Testing and verification

## Automated tests

```bash
cargo test
```

**167 tests pass** (the suite takes about one second). Coverage includes:

- Filesystem and partitions: seeding, path canonicalisation, case-insensitivity, no escape via
  `..`/symlinks, create/delete/format drives, labels/capacities, `partitions.json` persistence.
- Window manager: hit testing, drag/resize limits, focus/z-order, minimize/maximize/restore,
  menus and shortcuts, dialogs, close protection, task switching, desktop menu.
- Native apps: Calculator state machine and mouse/keyboard input, Clock views, Minesweeper
  board generation/flood/win detection, Paintbrush drawing and BMP round-trip, Write formatting,
  Notepad editing/saving, Solitaire legality/dealing, MS-DOS Prompt commands and paths.
- Built-in DOS (`src/dos/`):
  - `cpu_recorded.bin`: 1413 random instructions whose results were recorded on a real processor;
    registers, defined flags and memory must match.
  - Timer, interrupt controller, keyboard, VGA write modes, line drawing characters.
  - Synthesizer pitch, envelope times and drums; Sound Blaster detection, single and repeated
    DMA transfers, 16 bits, stereo; a small driver program with its interrupt; the speaker.
  - Batch language, file commands, pipes, line editing, `.COM` and relocated `.EXE` programs,
    child programs, memory blocks, XMS, 8.3 aliases, no escape through symbolic links.
- Real runtime (`src/runtime/tests.rs`), headless:
  - `WINMINE.EXE` (skipped if it is not in `partitions/C/WINDOWS`) runs, draws a 640×480 frame, accepts a mouse click that uncovers a tile, and
    exits on Alt+F4.
  - Real DOS `.COM` execution in 640×400 text mode, including paths with spaces/quotes.
  - `.BAT` files see all mounted drives.
  - Config generation mounts D:/E: and sets the autoexec lines.
  - Bad/missing programs are refused cleanly.
- Integration: File Manager, Run dialog and prompt request real runtime execution.

Set `WIN31_SHOTS=/tmp/shots` when running tests to save step-by-step PPM screenshots.

## Headless runtime screenshots

The app can run a real binary and capture the final framebuffer without interactive input:

```bash
cargo run --release -- --real 'C:\WINDOWS\WINMINE.EXE' --frames 120 --screenshot /tmp/winmine.ppm
cargo run --release -- --real 'C:\WINDOWS\HELLO.COM'   --frames 60  --screenshot /tmp/hello.ppm
cargo run --release -- --real 'C:\WINDOWS\WIN.COM'     --frames 500 --screenshot /tmp/win31.ppm
# The same works through the installed binary:
~/.local/bin/win31-native --real 'C:\WINDOWS\SOL.EXE' --frames 120 --screenshot /tmp/sol.ppm
```

Convert PPM to PNG for viewing:

```python
from PIL import Image
Image.open("/tmp/winmine.ppm").save("/tmp/winmine.png")
```

## Verified real programs

Screenshots were captured and inspected for:

| Program | Evidence |
|---|---|
| `WINMINE.EXE` | Minesweeper window on the Windows 3.1 desktop |
| `CALC.EXE` | Real Calculator window and display |
| `NOTEPAD.EXE` | Real Notepad window |
| `SOL.EXE` | Real Solitaire deal |
| `PBRUSH.EXE` | Real Paintbrush with tools/palette |
| `WRITE.EXE` | Real Write inside real Windows (needs full `C:\WINDOWS`) |
| `CARDFILE.EXE`, `CHARMAP.EXE` | Real windows drawn |
| `CLOCK.EXE` | Real clock (window may take seconds to appear) |
| `CONTROL.EXE`, `PROGMAN.EXE`, `WINFILE.EXE` | Real Control Panel / Program Manager / File Manager inside Windows |
| `WIN.COM` | Boots actual Windows 3.1 Program Manager shell |
| `HELLO.COM` | Real DOS `.COM` prints in 640×400 text mode |
| `.BAT` files | Run and see all mounted drives |

Other real programs reported as starting: Calendar, PIF Editor, Recorder, RegEdit, Media Player,
Sound Recorder, Help, Tutorial, MSD, EXPAND.

## Manual window and input checks

- Real window opens on Wayland and X11; smoke-run exits cleanly.
- X11 hotkey `Ctrl+Alt+Q` was tested to leave a real program and return to the desktop.
- Runtime mouse input is covered by the automated Minesweeper click test; keyboard input by the
  DOS prompt/space tests and Alt+F4 exit test.
- Desktop launcher installed with `desktop-file-validate` success.

## Known limitations

- The built-in DOS has no protected mode, DPMI, FPU or EMS; see the README.
- Rust-DOS is a compatibility layer; not every classic program runs. Missing Windows APIs end
  with a message.
- In real programs: no joystick or full desktop clipboard exchange; one real program at a time; US keyboard.
- Fresh data directories have no Microsoft programs. To run the originals, copy your own Windows
  3.1 to `C:\WINDOWS`; Write and the shell programs need all of it.
- Real programs write directly to the partition directories.
- The target platform is x86-64 Linux with glibc (the vendored core is a Linux x86-64 `.so`).
