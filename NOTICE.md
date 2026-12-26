# Third-party notices and provenance

## Original Win31 Native code

The original source code of Win31 Native (Rust files under `src/`, scripts, docs) is licensed
under the MIT License; see `LICENSE`.

## Rust-DOS libretro core

`third_party/rust-dos-libretro/rust_dos_libretro.so` is unmodified Rust-DOS 1.11.0 (commit
`407b083`) under **GPL-2.0-or-later**. Its `LICENSE`, `THIRD-PARTY-NOTICES`, `README.md` and
`SOURCE.txt` are beside it. Source: <https://github.com/dividebysandwich/rust-dos>.

## Microsoft assets

The following are Microsoft's property and are included for compatibility/authenticity; they
are **not** licensed for redistribution under the MIT License:

- Extracted icons, bitmaps, wallpapers, sounds in `assets/` and the original Windows 3.1
  bitmap fonts in `assets/font_system.bin` / `assets/font_sans.bin`.
- The three pictures in `seed/PICTURES/`.
- The Windows 3.1 start-up picture, in `assets/pack.bin` and `website/boot-logo.png`.

They were extracted from the leaked Windows 3.1 source tree and from an installed Windows 3.1
copy. Remove them or verify the applicable licence before redistributing as a product.

No Microsoft programs are included. Windows and MS-DOS are trademarks of Microsoft; this project
is not affiliated with or endorsed by Microsoft.

## Leaked Windows 3.1 source code

The leaked Windows 3.1 source tree (IBM OS/2 v2.x implementation) was used only to extract icons,
bitmaps and fonts. **No Windows source code is committed to this repository.** `seed/SOURCE` and
`partitions/D/SOURCE` contain small original sample files written for this project.
