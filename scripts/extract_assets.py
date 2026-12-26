#!/usr/bin/env python3
"""Rebuild every generated asset from the original Windows 3.1 files.

    python3 -I scripts/extract_assets.py --source DIR [--windows DIR]

Outputs (deterministic: same inputs give identical bytes):
    assets/pack.bin         images, read by src/assets.rs
    assets/font_system.bin  System 10pt (VGASYS.FON), read by src/font.rs
    assets/font_sans.bin    MS Sans Serif 8pt (SSERIFE.FON), read by src/font.rs
    assets/wav/*.WAV        verbatim copies
    notes/assets.md         inventory

pack.bin:  "W31P", u32 count, then per image
           u16 name_len, name (UTF-8), u16 width, u16 height,
           width*height u32 0xAARRGGBB, row-major. All little-endian.
           Alpha is 0 or 255; transparent pixels are stored as 0.
font_*.bin: "W31F", u8 height, ascent, first, last, default (absolute codes),
           then (last-first+1) u8 advance widths, then for each glyph
           `height` u16 LE rows with bit 15 as the leftmost pixel.
"""
import argparse
import shutil
import struct
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
HYPER = "win31/core/shell/progman/icons/hyper/"
OBJECTS = "win31/core/shell/progman/icons/objects/"
CONTAIN = "win31/core/shell/progman/icons/contain/"
PROGMAN = "win31/core/shell/progman/"
CONTROL = "win31/core/shell/control/"
MSGBOX = "win31/drivers/display/4plane/rc_high/"  # VGA driver's MessageBox icons

ICONS = {
    "progman": PROGMAN + "PROGMAN.ICO",
    "winfile": "win31/core/shell/winfile/WINFILE.ICO",
    "calc": "win31/apps/calc/CALC.ICO",
    "notepad": "win31/apps/notepad/NOTEPAD.ICO",
    "pbrush": "win31/apps/pbrush/PBRUSH.ICO",
    "sol": "win31/apps/games/sol/SOL.ICO",
    "winmine": "win31/apps/games/winmine/bmp/WINMINE.ICO",
    "clock": "win31/apps/clock/CLOCK.ICO",
    "write": "win31/apps/write/WRITE.ICO",
    "terminal": "win31/apps/terminal/TERMINAL.ICO",
    "charmap": "win31/apps/charmap/CHARMAP.ICO",
    "cardfile": "win31/apps/cardfile/CARDFILE.ICO",
    "clipbrd": "win31/apps/clipbrd/CLIPBRD.ICO",
    "packager": "win31/apps/packager/PACKAGER.ICO",
    "recorder": "win31/apps/recorder/RECORDER.ICO",
    # WINVER.ICO is an unused 64x64 mono icon; WINVER.RC builds with WINDOWS.ICO.
    "winver": "win31/apps/setup/winver/WINDOWS.ICO",
    "about": "win31/apps/setup/winver/WINDOWS.ICO",
    "pifedit": "win31/win386r/pifedit/PIFEDIT.ICO",
    "soundrec": "sonic/soundrec/SOUNDREC.ICO",
    "setup": "win31/apps/setup/win/SETUP.ICO",
    "control": "win31/core/shell/cpl/CPL.ICO",
    "folders": PROGMAN + "PMGROUP.ICO",
    "folder": "win31/core/shell/winfile/WFDIR.ICO",
    "file": PROGMAN + "PMITEM.ICO",
    "drive": "win31/apps/setup/win/DRIVE01.ICO",
    "partition": CONTROL + "WIN386.ICO",
    "dos": PROGMAN + "MSDOS.ICO",
    "warning": HYPER + "ALERT.ICO",
    "exclamation": MSGBOX + "BANG.ICO",
    "question": MSGBOX + "QUES.ICO",
    "info": MSGBOX + "NOTE.ICO",
    "error": MSGBOX + "HAND.ICO",
    "group_main": PROGMAN + "PROGMAN.ICO",
    "group_accessories": CONTAIN + "HANDBAG.ICO",
    "group_games": CONTAIN + "CHEST.ICO",
    "group_system": OBJECTS + "MONITOR.ICO",
    # Not requested by name, but needed by the matching apps / Control Panel.
    "calendar": "win31/apps/calendar/CALENDAR.ICO",
    "printman": "win31/core/shell/printman/PRINTMAN.ICO",
    "mplayer": "sonic/mplayer/resource/MPLAYER.ICO",
    **{
        "cpl_" + n.lower(): CONTROL + n + ".ICO"
        for n in ("COLOR", "DATE", "DESKTOP", "FONT", "INTL", "KEYBD", "MOUSE",
                  "NETWORK", "PORTS", "PRINTER", "SOUND", "WIN386")
    },
}

BITMAPS = {
    "pbrush_bwtools": "win31/apps/pbrush/BWTOOLS.BMP",
    "pbrush_ctools": "win31/apps/pbrush/CTOOLS.BMP",
    "winmine_blocks": "win31/apps/games/winmine/bmp/BLOCKS.BMP",
    "winmine_button": "win31/apps/games/winmine/bmp/BUTTON.BMP",
    "winmine_led": "win31/apps/games/winmine/bmp/LED.BMP",
}

WALLPAPERS = ("WINLOGO ARCADE ARCHES ARGYLE CARS CASTLE CHITZ EGYPT HONEY LEAVES "
              "MARBLE REDBRICK RIVETS SQUARES TARTAN THATCH ZIGZAG 256COLOR").split()
WAVS = ("TADA.WAV", "DING.WAV", "CHIMES.WAV")

# output stem -> (FON file, pixel height of the size to extract)
FONTS = {"font_system": ("VGASYS.FON", 16), "font_sans": ("SSERIFE.FON", 13)}


def load_icon(path):
    """Decode the best image <= 32x32: largest first, then most colours.

    Done by hand because these files hold 8- and 16-colour variants of the same
    size, both stored as 4bpp, distinguished only by the directory entry.
    """
    data = path.read_bytes()
    reserved, kind, count = struct.unpack_from("<3H", data)
    if (reserved, kind) != (0, 1):
        raise ValueError(f"{path}: not a Windows 3.x icon")
    entries = [struct.unpack_from("<BBBBHHII", data, 6 + 16 * i) for i in range(count)]
    entries = [e for e in entries if 0 < e[0] <= 32 and 0 < e[1] <= 32]
    if not entries:
        raise ValueError(f"{path}: no image <= 32x32")
    base = max(entries, key=lambda e: (e[0] * e[1], e[2]))[7]

    hdr, w, h2, _, bpp, comp = struct.unpack_from("<IiiHHI", data, base)
    if hdr != 40 or comp != 0 or bpp not in (1, 4, 8):
        raise ValueError(f"{path}: unsupported DIB")
    h = h2 // 2
    ncol = struct.unpack_from("<I", data, base + 32)[0] or 1 << bpp
    pal = [data[base + 40 + 4 * i:][:3] for i in range(ncol)]
    xor = base + 40 + 4 * ncol
    xor_stride = (w * bpp + 31) // 32 * 4
    mask = xor + xor_stride * h
    mask_stride = (w + 31) // 32 * 4
    out = []
    for y in range(h - 1, -1, -1):  # DIBs are bottom-up
        for x in range(w):
            bit = x * bpp
            idx = data[xor + y * xor_stride + bit // 8] >> (8 - bpp - bit % 8) & (1 << bpp) - 1
            b, g, r = pal[idx]
            rgb = r << 16 | g << 8 | b
            if data[mask + y * mask_stride + x // 8] >> (7 - x % 8) & 1:
                if rgb:
                    raise ValueError(f"{path}: screen-inverting pixel not representable")
                out.append(0)
            else:
                out.append(0xFF000000 | rgb)
    return w, h, out


def load_bmp(path):
    with Image.open(path) as im:
        rgb = im.convert("RGB")
    raw = rgb.tobytes()
    return *rgb.size, [0xFF000000 | raw[i] << 16 | raw[i + 1] << 8 | raw[i + 2]
                       for i in range(0, len(raw), 3)]


def fon_faces(data):
    """Yield each RT_FONT resource of an NE .FON file."""
    ne = struct.unpack_from("<H", data, 0x3C)[0]
    if data[ne:ne + 2] != b"NE":
        raise ValueError("not an NE executable")
    pos = ne + struct.unpack_from("<H", data, ne + 0x24)[0]
    shift = struct.unpack_from("<H", data, pos)[0]
    pos += 2
    while True:
        kind, count = struct.unpack_from("<HH", data, pos)
        if kind == 0:
            return
        pos += 8
        for _ in range(count):
            off, length = struct.unpack_from("<HH", data, pos)
            pos += 12
            if kind == 0x8008:
                yield data[off << shift:(off + length) << shift]


def build_font(path, want_height):
    for fnt in fon_faces(path.read_bytes()):
        height = struct.unpack_from("<H", fnt, 88)[0]
        if height == want_height:
            break
    else:
        raise ValueError(f"{path}: no {want_height}px face")
    if struct.unpack_from("<H", fnt)[0] != 0x200:
        raise ValueError(f"{path}: expected FNT 2.0")
    ascent = struct.unpack_from("<H", fnt, 74)[0]
    first, last, default = fnt[95], fnt[96], fnt[97]
    widths, rows = bytearray(), bytearray()
    for i in range(last - first + 1):
        w, off = struct.unpack_from("<HH", fnt, 118 + 4 * i)
        if w > 16:
            raise ValueError(f"{path}: glyph wider than 16px")
        widths.append(w)
        for y in range(height):
            # FNT glyphs are stored as 8px-wide vertical strips.
            bits = fnt[off + y] << 8 | (fnt[off + height + y] if w > 8 else 0)
            rows += struct.pack("<H", bits & (0xFFFF << (16 - w)) & 0xFFFF)
    face_off = struct.unpack_from("<I", fnt, 105)[0]
    face = fnt[face_off:].split(b"\0")[0].decode("ascii")
    points = struct.unpack_from("<H", fnt, 68)[0]
    blob = b"W31F" + bytes((height, ascent, first, last, first + default)) + widths + rows
    return blob, f"{face} {points}pt, {height}px high, ascent {ascent}, codes {first}-{last}"


def load_boot_logo(path):
    """The picture that WIN.COM shows, a run-length encoded DIB (Pillow misreads it).

    Our copy is the edition for Central and Eastern Europe, which says so in one line. That line
    is removed, and "Version 3.1" moved into the middle of the gap.
    """
    data = path.read_bytes()
    at, = struct.unpack_from("<I", data, 10)
    w, h = struct.unpack_from("<ii", data, 18)
    pal = [0xFF000000 | int.from_bytes(data[54 + 4 * i:57 + 4 * i], "little") for i in range(16)]
    rows = [[pal[0]] * w for _ in range(h)]
    x, y = 0, h - 1
    while True:
        count, v = data[at], data[at + 1]
        at += 2
        if count == 0 and v == 0:
            x, y = 0, y - 1
            continue
        if count == 0 and v == 1:
            break
        if count == 0 and v == 2:
            x, y, at = x + data[at], y - data[at + 1], at + 2
            continue
        codes = [v] * count
        if count == 0:
            count, codes = v, [data[at + i // 2] for i in range(v)]
            at += ((v + 1) // 2 + 1) // 2 * 2
        for i in range(count):
            if x < w:
                rows[y][x] = pal[codes[i] >> 4 if i % 2 == 0 else codes[i] & 15]
            x += 1
    # Rows without text, whose pattern repeats every second row.
    plain = {y % 2: rows[y][30:w - 30] for y in (358, 359)}
    version = [rows[y][30:w - 30] for y in range(308, 334)]
    for y in range(308, 358):
        rows[y][30:w - 30] = plain[y % 2]
    for y, row in enumerate(version, 318):
        rows[y][30:w - 30] = row
    return w, h, [p for row in rows for p in row]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--source", type=Path, required=True)
    ap.add_argument("--windows", type=Path, default=ROOT / "media/preinstalled/WINDOWS")
    args = ap.parse_args()
    assets = ROOT / "assets"
    (assets / "wav").mkdir(parents=True, exist_ok=True)
    (ROOT / "notes").mkdir(exist_ok=True)

    images = []  # (name, (w, h, pixels), source label)
    for name, rel in ICONS.items():
        images.append((name, load_icon(args.source / rel), "src:" + rel))
    for name, rel in BITMAPS.items():
        images.append((name, load_bmp(args.source / rel), "src:" + rel))
    for name in WALLPAPERS:
        images.append(("wallpaper_" + name.lower(), load_bmp(args.windows / f"{name}.BMP"),
                       f"win:{name}.BMP"))
    images.append(("splash", load_bmp(args.windows / "WINLOGO.BMP"), "win:WINLOGO.BMP"))
    images.append(("boot_logo", load_boot_logo(args.windows / "SYSTEM/VGALOGO.RLE"),
                   "win:SYSTEM/VGALOGO.RLE, less one line"))

    pack = bytearray(b"W31P" + struct.pack("<I", len(images)))
    for name, (w, h, px), _ in images:
        n = name.encode()
        pack += struct.pack("<H", len(n)) + n + struct.pack(f"<HH{w * h}I", w, h, *px)
    (assets / "pack.bin").write_bytes(pack)

    md = ["# Generated assets", "",
          "Generated by `scripts/extract_assets.py`; do not edit by hand.", "",
          "`src:` is the leaked source tree (`win31-source/extracted/win31`), "
          "`win:` is `media/preinstalled/WINDOWS`.", "",
          f"## assets/pack.bin ({len(images)} images, {len(pack)} bytes)", "",
          "Wallpapers keep their original size. All are tiles except `wallpaper_winlogo` "
          "(320x240), which is meant to be centred.", "",
          "| Name | Size | Source |", "|---|---|---|"]
    md += [f"| {n} | {w}x{h} | {s} |" for n, (w, h, _), s in images]
    md += ["", "## Fonts", "", "| File | Bytes | Contents | Source |", "|---|---|---|---|"]
    for stem, (fon, height) in FONTS.items():
        blob, desc = build_font(args.windows / "SYSTEM" / fon, height)
        (assets / f"{stem}.bin").write_bytes(blob)
        md.append(f"| assets/{stem}.bin | {len(blob)} | {desc} | win:SYSTEM/{fon} |")
    md += ["", "## Sounds", "", "| File | Bytes | Source |", "|---|---|---|"]
    for wav in WAVS:
        dst = assets / "wav" / wav
        shutil.copyfile(args.windows / wav, dst)
        md.append(f"| assets/wav/{wav} | {dst.stat().st_size} | win:{wav} |")
    (ROOT / "notes/assets.md").write_text("\n".join(md) + "\n")
    print(f"packed {len(images)} images, {len(pack)} bytes")


if __name__ == "__main__":
    main()
