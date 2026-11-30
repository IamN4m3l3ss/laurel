# Laurel

Build, run and switch between game builds on Linux, all on one patched runtime.

![Laurel](assets/screenshot.png)

## Features

- **Build menu:** add repos from GitHub or a folder. They build on their own and update when new
  commits land.
- **Quick switching:** every build shares one runtime and one shader and pipeline cache, so a new
  build starts in seconds.
- **Presets:** built-in ones, the settings a repo's own launch script uses, and your own.
- **Saves:** one set shared by every build, with import, backup, export and restore.
- **Live theming:** follows your Qt colour scheme through qtengine, so matugen and caelestia
  wallpaper colours apply, and changes with your wallpaper.
- **Extras:** gamescope, MangoHud, FSR 4 upscaling and lsfg-vk frame generation.
- **Clean up:** finds old logs, crash dumps and leftovers, with their sizes.
- **Updates itself:** the AppImage from the newest release, or a git checkout by pulling and building
  again; the new version starts when you press Restart.

## Install

Download `Laurel-x86_64.AppImage` from [Releases](../../releases), then:

```sh
chmod +x Laurel-x86_64.AppImage
./Laurel-x86_64.AppImage
```

Or build it yourself (needs Rust):

```sh
git clone https://github.com/IamN4m3l3ss/laurel
cd laurel
./install.sh                    # builds it and adds Laurel to your app menu
./install.sh ~/Games/Laurel     # the same, with Laurel's folder there (default: ~/Laurel)
```

`packaging/appimage.sh` builds the AppImage.

## First start

1. **Builds → Game folder:** choose your own copy of the game.
2. **Status → Get xmem**, then **Set up**: downloads the runtime and builds its patched Mesa (RADV),
   vkd3d-proton and Wine server. This takes a while, once. Set up accepts Microsoft's SDK license
   through xwin.
3. **Play.**

The runtime's set up needs `git curl unzip python3 ninja glslang clang lld mingw-w64-gcc rustup
make flex bison` and Wine. gamescope, MangoHud and zenity are optional.

## The Laurel folder

| Path | What |
|---|---|
| `repos/` | your builds' repos (links work too) |
| `saves/`, `backups/` | your saves, shared by every build, and zips of them |
| `presets/` | your presets, one file each |
| `patches/xmem/` | changes applied to the runtime after every update |
| `builds/` | logs and sessions |

## License

GPL-3.0-or-later
