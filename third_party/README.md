# Third-party components

## Rust-DOS libretro core

`rust-dos-libretro/rust_dos_libretro.so` is the unmodified **Rust-DOS 1.11.0** libretro core
(commit `407b083`), a pure-Rust x86/DOS/Windows 3.x/9x emulator by dividebysandwich.

- Source: <https://github.com/dividebysandwich/rust-dos>
- Release asset: `rust-dos-v1.11.0-libretro-linux-x86_64.zip`
- Licence: **GPL-2.0-or-later**
- Included files:
  - `rust_dos_libretro.so` — Linux x86-64 core (loaded in-process by `src/runtime.rs`)
  - `LICENSE` — GPL-2.0 text
  - `THIRD-PARTY-NOTICES` — notices for code inside the core
  - `README.md` — upstream libretro usage notes
  - `rust_dos_libretro.info` — upstream core metadata
  - `SOURCE.txt` — version/source pointer

The core is loaded with `libloading`, not linked at build time. If you redistribute it (or the
app together with it), comply with GPL-2.0-or-later, including offering corresponding source.

No DOSBox, QEMU or Wine is bundled.
