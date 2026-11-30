#!/usr/bin/env bash
# Builds Laurel-x86_64.AppImage with linuxdeploy (fetched into packaging/.tools on first use).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --locked
tools=packaging/.tools
mkdir -p "$tools"
ld="$tools/linuxdeploy-x86_64.AppImage"
if [ ! -x "$ld" ]; then
  curl -fL -o "$ld" https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage
  chmod +x "$ld"
fi
rm -rf packaging/AppDir
sed 's#^Exec=.*#Exec=laurel#' laurel.desktop > packaging/laurel.desktop
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$ld" --appdir packaging/AppDir \
  -e target/release/laurel -d packaging/laurel.desktop -i assets/laurel.svg --output appimage
ls -la ./*.AppImage
