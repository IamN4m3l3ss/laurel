# Laurel

Build, run and switch between game builds on Linux, on AMD or NVIDIA.

![Laurel](assets/screenshot.png)

## Features

- **Build menu:** add repos from GitHub or a folder, on any branch (a `/tree/<branch>` link works
  too). They build on their own and update when new commits land on their branch. Test a pull
  request on any build: its changes go on as a patch, and come off by themselves once it is merged.
- **Quick switching:** builds share the runtime and your saves; each keeps its own shader,
  pipeline and driver caches, so switching back to a build finds everything it made before.
- **AMD and NVIDIA:** AMD runs on a patched runtime (RADV, vkd3d-proton, Wine); NVIDIA runs on
  Proton through umu-run. Laurel asks once, at the first start.
- **Runtime per build:** each build runs on what it brings. One with its own Linux runtime and
  patches is set up and run with those; one that sets itself up runs on Proton; a Windows build runs on
  the patched runtime, or on a plain Proton if you prefer. Any build can be set by hand.
- **Settings in tabs:** General (the game folder, updates, Laurel itself), the build's own settings, the runtime, and every switch it reads.
  Under Runtime: pick Wine or Proton, turn off the patched RADV, vkd3d-proton or wineserver one at a
  time, and turn patches for the runtime or any build on and off.
- **Mod menu:** add Z-ROX once (its zip or exe) and a switch on the main screen puts its menu into
  the game at each start, in the game's own Wine session.
- **Controllers:** one switch on the main screen makes DualSense and DualShock show up as the Xbox
  controller the game reads.
- **Prefixes:** changing Wine or Proton moves to a prefix made with it and keeps the old one for
  changing back. Run every build in one prefix, or each in its own. See every prefix with the builds
  using it, its size and Wine, and delete the ones you no longer need.
- **Switch manager:** every switch a build reads, grouped by area, with the description from the
  build's own code. A new build brings its own; your notes stay with the switch.
- **Presets:** each build's own (from its launch scripts and preset files) and your own.
- **Saves:** one set shared by every build, with import, backup, export and restore.
- **Live theming:** follows your Qt colour scheme through qtengine, so matugen and caelestia
  wallpaper colours apply, and changes with your wallpaper.
- **Extras:** gamescope, MangoHud (minimal to full detail, with frame generation and upscaling
  shown), FSR 4 upscaling (FSR 3.1 on RDNA 2 and other GPUs, and beside FSR 4 with the fsr3 patch), and frame generation: the build's own FSR frame generation where its code
  has it, else lsfg-vk.
- **Logs:** the game's, the jobs' and Laurel's own, each with a Copy button for reports.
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
2. **Press the big button until it says Play.** Until the game can start, it names the one step
   left ("Choose game folder", then on AMD "Get runtime" and "Set up runtime", which builds the
   patched Mesa (RADV) and vkd3d-proton once and takes a while; on NVIDIA "Get Proton", "Get shader
   compiler" and "Get NVIDIA build"), with "Step 2 of 4" under the title. It does only that step;
   **Prepare everything** in Status does them all.
3. **Play.**

GE-Proton 11-15 is the default Wine on both (Status offers **Download GE-Proton …**, or **Switch to …** when one is installed). Status lists any
program that is missing, with the one command that installs them all (**Copy**), and a job that
fails says what to do about it.

![Settings → Runtime](assets/runtime.png)

## The Laurel folder

Settings → General → **Move…** puts it on another drive (a link stays in its place). On an NTFS drive
the Wine prefixes stay where they are, since NTFS cannot hold their drive links.

| Path | What |
|---|---|
| `repos/` | your builds' repos (links work too) |
| `saves/`, `backups/` | your saves, shared by every build, and zips of them |
| `presets/` | your presets, one file each |
| `cache/<build>/` | a build's translated shaders, pipelines and driver caches |
| `patches/xmem/`, `patches/<build>/` | patches for the runtime or a build, each one on or off |
| `prefixes/` | prefixes made in Settings → Runtime |
| `deps/` | the shader compiler for NVIDIA builds |
| `mods/` | the mod menu, once added |
| `builds/` | logs and sessions |

## License

GPL-3.0-or-later
