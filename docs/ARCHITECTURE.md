# Architecture

Win31 Native is a single native Linux process. It contains:

1. a native Rust reimplementation of the Windows 3.1 desktop and apps, rendered by our own
   software framebuffer into a `minifb` window;
2. a DOS of our own (`dos/`) that runs real-mode MS-DOS programs;
3. an in-process libretro frontend that loads the pure-Rust Rust-DOS core, if present, for real
   Windows 3.1 binaries and DOS programs that need protected mode.

There is no external emulator process, no web view and no GUI toolkit besides `minifb`.

## Runtime data flow

```
minifb window (resizable, integer-scaled 640x480 logical screen)
        |
        v
main.rs main loop
  - InputState (minifb InputCallback) -> desktop events or real-runtime key/mouse events
  - 60 Hz frame tick
  - if real runtime active:
        Machine::run_frame() -> Dos::run_frame(), or RealRuntime -> libretro retro_run()
        video callback -> 640x480 XRGB8888 -> FrameBuffer (0x00RRGGBB)
        Machine::draw(&mut fb)
        view.present(&fb, &mut out)
    else:
        desktop.input/tick/render(&mut fb)
        view.present(&fb, &mut out)
        window.update_with_buffer(&out, ...)
        |
        +-- Desktop (wm.rs): windows, z-order, menus, dialogs, requests
              |
              +-- Ctx (ctx.rs): fs, settings, clipboard, dialogs, launch requests
              +-- apps/*.rs (App trait): native programs
              +-- fs.rs: partition table + host directory mapping
        |
        +-- take_real_request() -> Machine::start(...)
```

The logical screen is always 640×480. `view.rs` computes an integer nearest-neighbour scale and
centres the image; mouse coordinates are mapped back to logical pixels.

## Modules

| Module | Responsibility |
|---|---|
| `main.rs` | CLI parsing (`--data-dir`, `--real`, `--frames`, `--screenshot`), window creation, main loop, real-runtime mode |
| `input.rs` | Records minifb keyboard/mouse events in order; produces desktop `Input` events or runtime key/mouse state; handles key repeat and hotkey |
| `boot.rs` | The start-up screens |
| `view.rs` | Integer scaling and centring of the 640×480 framebuffer in the window |
| `gfx.rs` | `FrameBuffer` and primitives: fill, lines, bevels, panels, frames, clipping, image blit, icons, tiled wallpaper, text sizing/wrapping, software cursor |
| `font.rs` | Loads original Windows 3.1 bitmap fonts (`W31F` format) and renders 1-bit glyphs with clipping and synthetic bold |
| `assets.rs` | Loads `assets/pack.bin` (`W31P`) into a `LazyLock<HashMap>` of images (RGBA pixels) |
| `ui.rs` | Events and controls: `UiEvent`, `Mods`, `ButtonGroup`, `ScrollBar`, `TextField`, `ListView`, `draw_button` |
| `wm.rs` | `Desktop` and window manager: window frames, title bars, buttons, dragging/resizing, minimize/maximize/restore, focus, menus, modal dialogs, task icons, request processing |
| `frame.rs` | Window frame geometry, hit testing and drawing |
| `menu.rs` | Menu model, mnemonics, shortcut matching, popup geometry/drawing |
| `dialog.rs` | Modal dialog layout/event/draw |
| `ctx.rs` | Services passed to apps; request queue (`Launch`, `RunReal`, dialogs, close, exit, …) |
| `fs.rs` | Partition metadata (`partitions.json`), path canonicalisation, directory/file operations, disk usage |
| `settings.rs` | Desktop colour/wallpaper persistence (`settings.ini`) |
| `sound.rs`, `sound/midi.rs` | WAVE files, editing, ALSA playback, `Stream` for the sound of real programs, MIDI synthesizer |
| `seed.rs` | Embedded first-run partition contents (`seed/PICTURES`, `seed/SOURCE`) |
| `json.rs` | Minimal JSON reader/writer for `partitions.json` |
| `datetime.rs` | Local date/time helpers |
| `editor.rs` | Reusable text editor state, selection, clipboard, undo groups, find, scrolling, drawing |
| `icon_grid.rs` | Reusable captioned icon grid (Program Manager groups) |
| `machine.rs` | `Machine`: the running real program, in our DOS or in the core |
| `dos.rs`, `dos/` | The built-in DOS, see below |
| `glyphs.rs` | 8x8 text mode font shared by the MS-DOS Prompt and the DOS |
| `runtime.rs` | In-process libretro frontend for Rust-DOS: symbol loading, callbacks, config generation, video conversion, key/mouse mapping, cleanup |
| `assets.rs`, `font.rs` | Embedded images and fonts; no external crates |
| `apps/` | Native applications implementing `App` |

## Native app framework

`apps/mod.rs` defines the `App` trait:

- `title()`, `icon()`, `menus()`, `draw(fb, rect, ctx)`, `event(ev, rect, ctx)`,
  `can_close(ctx)`, `preferred_size()`, `min_size()`, `resizable()`, `cursor()`.
- `rect` is the client area in absolute 640×480 coordinates; drawing is clipped to it and
  pre-filled white.
- `menus()` returns `Menu` lists; selected items arrive as `UiEvent::Menu(id)`.
- Dialogs opened with `Ctx::dialog/prompt/ask/message/error` are asynchronous and reply as
  `UiEvent::Dialog { tag, result }`.
- `APPS` in `apps/mod.rs` is the registry used by Program Manager, Run and the command line.
- `open_document(path, ctx)` dispatches by extension: native apps for text/images, `run_real` for
  `.EXE/.COM/.BAT`.

Native apps live in `src/apps/<name>.rs`, with larger logic in `src/apps/<name>/`.

## Partitions

A data directory is a set of partitions plus metadata:

```
partitions.json       {"partitions":[{"letter":"C","label":"WIN31","capacity":41943040},...]}
C/ D/ E/ ...          real host directories (one per drive)
runtime/              generated Rust-DOS config/saves (ignored by git)
settings.ini          native desktop settings
```

`fs.rs` maps DOS paths (`C:\WINDOWS\WIN.INI`) case-insensitively to host paths inside the drive
root, rejects `..` escapes and symlinks, and does not allow deleting/formatting C:. New drives
take the next free letter. Because drives are host directories, files are directly editable
outside the app as well.

## The built-in DOS

| Module | Responsibility |
|---|---|
| `dos.rs` | `Machine` (all state), entry points, time slices; `Dos`, its face to the main loop |
| `dos/cpu.rs` | Interpreter for the 80386 in real mode, no FPU |
| `dos/bus.rs` | Memory, address line 20, timer, interrupt controllers, keyboard, clock |
| `dos/video.rs` | VGA registers and planes; draws text, CGA, 16 and 256 colour modes |
| `dos/audio.rs` | Mixes speaker, synthesizer and digital sound: one sample every 24 timer ticks |
| `dos/fm.rs` | OPL2/OPL3 synthesizer |
| `dos/blaster.rs`, `dos/dma.rs` | Sound Blaster 16 signal processor and mixer; DMA controllers |
| `dos/glyphs.rs` | Code page 437 |
| `dos/bios.rs` | INT 9, 10h, 13h, 15h, 16h, 1Ah and the mouse driver, INT 33h |
| `dos/memory.rs` | Memory blocks below 640 KB, XMS |
| `dos/disk.rs`, `dos/files.rs` | 8.3 names over the partition directories; handles and searches |
| `dos/process.rs` | Loading, starting and ending programs |
| `dos/kernel.rs` | INT 21h, 2Fh and file control blocks |
| `dos/shell.rs` | Command interpreter and batch files |

BIOS and DOS are Rust functions, not machine code. Each interrupt vector points to an invalid
instruction (`FE 38 nn`, the *trap*) followed by `IRET`; the interpreter reports it and
`Machine::serve` runs service `nn`. A service that has to wait, as for a key, sets the
instruction pointer back to the trap and halts the processor, so that it runs again after the
next interrupt. The command interpreter is a small program whose code is one trap in a loop.

The machine runs about 19 million instructions per second in slices of 1/60 s; time inside it is
counted by instructions. Symbolic links and hidden files of the host are not visible, so
programs cannot leave the partitions.

`machine.rs` sends Windows programs to the Rust-DOS core at once. Others start in our DOS; when
one enters protected mode or starts a Windows program, it is started again in the core.

## Real Win16 runtime

`runtime.rs` loads the vendored libretro core at runtime with `libloading`:

1. `retro_set_environment`, `retro_set_video_refresh`, `retro_set_audio_sample_batch`,
   `retro_set_input_poll`, `retro_set_input_state`, then `retro_init`.
2. Generate `runtime/system/rust-dos/rust-dos.conf`:
   - `[emulator]`: `builtin_windows=auto`, `windows_resolution=640x480`,
     `windows_shims=win31`, `keyboard_layout=us`, `version_check=never`.
   - `[drives]`: every partition except C: mounted from its host directory.
   - `[autoexec]`: select the program's drive, `CD` to its directory, run its file name.
3. `retro_load_game` with `path = <partitions>/C` (the C: folder). `runtime/` holds saves.
4. Each frame: `run_frame()` calls `retro_run()`; the video callback copies XRGB8888 pixels
   (`& 0x00FF_FFFF`) into a 640×480 buffer. Smaller frames (e.g. 640×400 DOS text) are drawn at
   the top-left over black.
5. Input: keyboard callback from libretro is invoked with `(down, RETROK_*, character, mods)`;
   mouse is served through `retro_input_state` port 0, `RETRO_DEVICE_MOUSE` with relative X/Y
   deltas, buttons and wheel. `InputState` records raw minifb key down/up plus characters, so
   both Wayland (char-before-key) and X11 (key-before-char) orders are paired correctly.
6. `Ctrl+Alt+Q` exits: `retro_unload_game`/`retro_deinit`, drop the library, reset input and
   return to the native desktop.

The core search order is `$WIN31_RUST_DOS_SO`, `./third_party/rust-dos-libretro/`, near the
executable, `~/.local/share/win31-native/`, and the data directory.

## Asset pipeline

`scripts/extract_assets.py` (Pillow) reads:

- the leaked Windows 3.1 source tree (outside this repo) for icons and bitmaps,
- `media/preinstalled/WINDOWS` for wallpapers, fonts and sounds.

Outputs:

- `assets/pack.bin` (`W31P`): image name → dimensions + RGBA pixels,
- `assets/font_system.bin`, `assets/font_sans.bin` (`W31F`): 1-bit glyph atlases and widths,
- `assets/wav/` and `notes/assets.md`.

`src/assets.rs` and `src/font.rs` load these with `include_bytes!` and only `std`.

## Build and install

- `Cargo.toml`: `minifb = "0.29.1"`, `libloading = "0.8"`, edition 2024.
- `scripts/install.sh`: builds release, installs binary/icon/desktop file under `~/.local`,
  copies the Rust-DOS core and licences, and creates `~/.local/share/win31-native`,
  which the program fills on its first start. No Microsoft programs are copied.
- `scripts/run.sh`: builds and runs from the repository (`./partitions`).
