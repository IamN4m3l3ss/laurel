#!/usr/bin/env bash
# Builds Laurel and puts it in the application menu. LAUREL_HOME (default: what ~/.config/laurel/home
# names, else ~/Laurel) is where its folder is made; it can be given as the first argument.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
cargo build --release
if [ -n "${1:-}" ]; then
  mkdir -p "$HOME/.config/laurel"
  printf '%s\n' "$1" > "$HOME/.config/laurel/home"
fi
install -Dm644 assets/laurel.svg "$HOME/.local/share/icons/hicolor/scalable/apps/laurel.svg"
sed "s#@EXEC@#$HERE/target/release/laurel#" laurel.desktop > "$HOME/.local/share/applications/laurel.desktop"
gtk-update-icon-cache -q "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "$HOME/.local/share/applications" 2>/dev/null || true
echo "Laurel is in the menu ($HERE/target/release/laurel); its folder: $(cat "$HOME/.config/laurel/home" 2>/dev/null || echo "$HOME/Laurel")"
