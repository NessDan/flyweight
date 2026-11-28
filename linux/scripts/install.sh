#!/usr/bin/env bash
set -euo pipefail

# Builds Flyweight for Linux (release, size-optimized), installs it to ~/.local/bin/flyweight,
# and registers the XDG launcher + Dolphin/Nautilus right-click menus (no admin rights needed).
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
LINUX_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
BIN_DIR="${HOME}/.local/bin"

cd "$LINUX_DIR"
cargo build --release

mkdir -p "$BIN_DIR"
cp "$LINUX_DIR/target/release/flyweight" "$BIN_DIR/flyweight"
chmod +x "$BIN_DIR/flyweight"

"$BIN_DIR/flyweight" --install

SIZE_KB=$(( $(stat -c%s "$BIN_DIR/flyweight") / 1024 ))
echo "Installed $BIN_DIR/flyweight (${SIZE_KB} KB) and registered desktop/file manager menus."
