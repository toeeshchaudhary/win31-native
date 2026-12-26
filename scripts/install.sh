#!/bin/sh
# Build and install Win31 Native for the current user.
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
BIN_DIR=${BIN_DIR:-$HOME/.local/bin}
XDG_DATA=${XDG_DATA_HOME:-$HOME/.local/share}
APP_DIR="$XDG_DATA/applications"
ICON_DIR="$XDG_DATA/icons/hicolor/64x64/apps"
DATA_DIR="$XDG_DATA/win31-native"

cd "$ROOT"
cargo build --release
install -Dm755 target/release/win31-native "$BIN_DIR/win31-native"
install -Dm644 share/win31-native.png "$ICON_DIR/win31-native.png"
install -Dm644 share/win31-native.desktop "$APP_DIR/win31-native.desktop"
sed -i -e "s|^Exec=.*|Exec=$BIN_DIR/win31-native|" -e "s|^Path=.*|Path=$ROOT|" "$APP_DIR/win31-native.desktop"
if ! grep -q '^Path=' "$APP_DIR/win31-native.desktop"; then
    printf 'Path=%s\n' "$ROOT" >> "$APP_DIR/win31-native.desktop"
fi
# The program itself fills an empty data directory on its first start.
mkdir -p "$DATA_DIR"
# The library for 16-bit Windows programs and protected mode, with its license (GPL-2.0-or-later)
# beside it. Everything else works without it.
CORE="$ROOT/third_party/rust-dos-libretro"
if [ -f "$CORE/rust_dos_libretro.so" ]; then
    install -m644 "$CORE/rust_dos_libretro.so" "$DATA_DIR/rust_dos_libretro.so"
    install -m644 "$CORE/LICENSE" "$DATA_DIR/rust_dos_libretro.LICENSE"
    install -m644 "$CORE/THIRD-PARTY-NOTICES" "$DATA_DIR/rust_dos_libretro.THIRD-PARTY-NOTICES"
    install -m644 "$CORE/SOURCE.txt" "$DATA_DIR/rust_dos_libretro.SOURCE.txt"
fi
echo "Installed: $BIN_DIR/win31-native"
echo "Launcher:  $APP_DIR/win31-native.desktop"
echo "Data:      $DATA_DIR"
echo "To run the original Windows 3.1 programs, start Win31 Native once and then copy your own"
echo "Windows directory to $DATA_DIR/C/WINDOWS. None is included."
