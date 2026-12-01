# Laurel

Build, run and switch between game builds on Linux, on AMD or NVIDIA.

![Laurel](assets/screenshot.png)

## Features

- **Build menu:** add repos from GitHub or a folder. They build on their own and update when new
  commits land.
- **Quick switching:** every build shares one runtime and one shader and pipeline cache, so a new
  build starts in seconds.
- **AMD and NVIDIA:** AMD runs on a patched runtime (RADV, vkd3d-proton, Wine); NVIDIA runs on
  Proton through umu-run. Laurel asks once, at the first start.
- **Runtime panel:** pick Wine or Proton, switch between the prefixes on your PC or make a new one,
  and turn patches for the runtime or any build on and off.
- **Switch manager:** every switch a build reads, grouped by area, with the description from the
  build's own code. A new build brings its own; your notes stay with the switch.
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

1. **Pick your graphics card.**
2. **Builds → Game folder:** choose your own copy of the game.
3. **AMD:** **Status → Get xmem**, then **Set up**: downloads the runtime and builds its patched Mesa
   (RADV), vkd3d-proton and Wine server. This takes a while, once.
   **NVIDIA:** **Status → Get one** fetches an NVIDIA build, and **Get** the shader compiler. Install
   Proton Experimental in Steam and `umu-launcher`.
4. **Play.**

Building needs `git curl unzip rustup` (and `cargo-xwin`, which accepts Microsoft's SDK license). The
AMD runtime also needs `python3 ninja glslang clang lld mingw-w64-gcc make flex bison` and Wine.
gamescope, MangoHud and zenity are optional.

![Runtime panel](assets/runtime.png)

## The Laurel folder

| Path | What |
|---|---|
| `repos/` | your builds' repos (links work too) |
| `saves/`, `backups/` | your saves, shared by every build, and zips of them |
| `presets/` | your presets, one file each |
| `patches/xmem/`, `patches/<build>/` | patches for the runtime or a build, each one on or off |
| `prefixes/` | prefixes made from the Runtime panel |
| `deps/` | the shader compiler for NVIDIA builds |
| `builds/` | logs and sessions |

## License

GPL-3.0-or-later
