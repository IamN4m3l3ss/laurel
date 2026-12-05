//! What runs a build, piece by piece: the graphics card (which decides the launch path), the Wine
//! prefix, patches, and the NVIDIA path.
//!
//! AMD: builds go through xmem's run.sh (its patched RADV, vkd3d-proton, wineserver), each part of
//! which can be turned off; or, with no xmem at all, the plain path.
//! The plain path (always on NVIDIA: xmem is AMD-only): a plain Proton through umu-run (else
//! `proton run`), with the build's own `play` when it has one (the NVIDIA fork), else `run`.
use crate::backend::Cmd;
use crate::model::{self, Build, Laurel};
use crate::util::{self, read, win};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The NVIDIA fork offered when an NVIDIA PC has no NVIDIA build yet.
pub const NVIDIA_FORK: &str = "https://github.com/trustno1-coder/VIctory-NVIDIA";
/// The DirectX shader compiler xmem's setup.sh fetches (same release and checksum), for NVIDIA,
/// where there is no xmem: the fork looks for it at VICTORY_DXC / VICTORY_DXIL.
const DXC: (&str, &str) = (
    "https://github.com/microsoft/DirectXShaderCompiler/releases/download/v1.9.2609/dxc_2026_09_29.zip",
    "ad31b1fc8443175d204f77a611fdb3ef2ec42759bdc2f1167368de24a4a7e7f1",
);

// ------------------------------------------------------------------------------------- GPU
/// The display controllers on the PCI bus: (vendor, discrete). class 0x03xxxx is a display device;
/// 0x1002 AMD, 0x10de NVIDIA, 0x8086 Intel (integrated: what a laptop has beside its card).
pub fn detect() -> Vec<&'static str> {
    let mut out = vec![];
    for dev in std::fs::read_dir("/sys/bus/pci/devices").into_iter().flatten().flatten() {
        if !read(dev.path().join("class")).trim().starts_with("0x03") {
            continue;
        }
        out.push(match read(dev.path().join("vendor")).trim() {
            "0x1002" => "amd",
            "0x10de" => "nvidia",
            "0x8086" => "intel",
            _ => "other",
        });
    }
    out
}

/// What to pre-select: the discrete card when there is one.
pub fn suggested() -> &'static str {
    let found = detect();
    if found.contains(&"nvidia") && !found.contains(&"amd") {
        "nvidia"
    } else if found.contains(&"amd") {
        "amd"
    } else if found.contains(&"nvidia") {
        "nvidia"
    } else {
        ""
    }
}

/// The card Laurel runs for. An upgrade from before the choice existed has a working xmem: AMD.
pub fn gpu(l: &Laurel) -> &'static str {
    match l.cfg.gpu.as_str() {
        "nvidia" => "nvidia",
        "amd" => "amd",
        _ if crate::backend::runtime_built(l) => "amd",
        _ => "",
    }
}

pub fn nvidia(l: &Laurel) -> bool {
    gpu(l) == "nvidia"
}

/// What a build runs on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// xmem's run.sh and its patched RADV, vkd3d-proton and wineserver
    Xmem,
    /// the build's own run.sh, set up with its own patches (an xmem-like Linux fork)
    Own,
    /// a plain Proton, no xmem (NVIDIA always)
    Plain,
}

/// A build that is a Linux runtime itself: its own run.sh, env.sh and setup.sh (and patches).
pub fn has_own(src: &Path) -> bool {
    ["run.sh", "env.sh", "setup.sh"].iter().all(|f| src.join(f).is_file())
}

/// The runtime patches (mesa, vkd3d, wine …) a runtime is set up with: name and content.
fn runtime_patches(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = std::fs::read_dir(root.join("patches"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".patch"))
        .map(|e| (e.file_name().to_string_lossy().to_string(), std::fs::read(e.path()).unwrap_or_default()))
        .collect();
    v.sort();
    v
}

/// What the build brings decides, unless it was set: (kind, why).
pub fn auto(l: &Laurel, b: &Build) -> (Kind, &'static str) {
    let default = if l.cfg.amd_runtime == "proton" { Kind::Plain } else { Kind::Xmem };
    if nvidia(l) {
        return (Kind::Plain, "NVIDIA: a plain Proton");
    }
    if b.kind == "xmem" {
        return (default, "xmem's own build");
    }
    if b.kind == "exe" {
        return (default, if default == Kind::Xmem { "an exe of your own: on xmem" } else { "an exe of your own: on Proton (your default)" });
    }
    let src = l.source(b);
    if has_own(&src) {
        // the same patches as xmem: one runtime set up for both, not two
        return if runtime_patches(&src) == runtime_patches(&l.xmem()) && has_own(&l.xmem()) {
            (Kind::Xmem, "its runtime patches are xmem's: xmem's runtime is shared")
        } else {
            (Kind::Own, "it brings its own runtime and patches")
        };
    }
    if has_play(&src) {
        return (Kind::Plain, "it sets itself up (play)");
    }
    (default, if default == Kind::Xmem { "a Windows build: on xmem" } else { "a Windows build: on Proton (your default)" })
}

pub fn kind(l: &Laurel, b: &Build) -> Kind {
    if nvidia(l) {
        return Kind::Plain;
    }
    match b.runtime.as_str() {
        "xmem" => Kind::Xmem,
        "proton" => Kind::Plain,
        "own" if has_own(&l.source(b)) => Kind::Own,
        _ => auto(l, b).0,
    }
}

/// Where the build's runtime lives (run.sh, run.conf, deps, its prefix).
pub fn root(l: &Laurel, b: &Build) -> PathBuf {
    if kind(l, b) == Kind::Own { l.source(b) } else { l.xmem() }
}

/// The kind and root of the build Laurel shows (what the panels and Status act on).
pub fn kind_cur(l: &Laurel) -> Kind {
    match l.current() {
        Some(b) => kind(l, b),
        None if nvidia(l) || l.cfg.amd_runtime == "proton" => Kind::Plain,
        None => Kind::Xmem,
    }
}

pub fn rt(l: &Laurel) -> PathBuf {
    l.current().map(|b| root(l, b)).unwrap_or_else(|| l.xmem())
}

/// The current build runs without xmem, on a plain Proton.
pub fn plain(l: &Laurel) -> bool {
    kind_cur(l) == Kind::Plain
}

/// One of xmem's parts ("radv", "vkd3d", "wineserver") is in use (by the current build).
pub fn xmem_part(l: &Laurel, part: &str) -> bool {
    kind_cur(l) == Kind::Xmem && !l.cfg.xmem_off.iter().any(|p| p == part)
}

/// The system's RADV, for when xmem's is off.
pub fn system_radv() -> Option<PathBuf> {
    ["/usr/share/vulkan/icd.d/radeon_icd.json", "/usr/share/vulkan/icd.d/radeon_icd.x86_64.json"].into_iter().map(PathBuf::from).find(|p| p.exists())
}

/// A stock vkd3d-proton (x86_64 d3d12.dll and d3d12core.dll) from an installed Proton, for when
/// xmem's is off.
pub fn stock_vkd3d() -> Option<PathBuf> {
    crate::backend::protons().into_iter().rev().flat_map(|p| [p.join("files/lib/wine/vkd3d-proton/x86_64-windows"), p.join("files/lib64/wine/vkd3d-proton")]).find(|d| d.join("d3d12.dll").exists() && d.join("d3d12core.dll").exists())
}

/// What run.sh gets for the parts turned off and the prefix (it exports its arguments after its own
/// settings). A build with its own runtime gets none: its own parts and prefix are the point.
pub fn xmem_part_pairs(l: &Laurel, b: &Build) -> Vec<String> {
    let mut p = vec![];
    // a build with its own runtime: only the prefix it runs in when not its own (its parts are its
    // own)
    if kind(l, b) == Kind::Own {
        let pre = prefix_for(l, b);
        if pre != l.source(b).join("local/prefix") {
            p.push(format!("WINEPREFIX={}", pre.display()));
        }
    }
    if kind(l, b) != Kind::Xmem {
        return p;
    }
    let off = |part: &str| l.cfg.xmem_off.iter().any(|x| x == part);
    if off("radv") {
        if let Some(icd) = system_radv() {
            p.push(format!("VK_DRIVER_FILES={}", icd.display()));
        }
    }
    if off("wineserver") {
        p.push("VICTORY_WINE_VIEW_TREE=0".into());
    }
    let pre = prefix_for(l, b);
    if pre != l.xmem().join("local/prefix") {
        p.push(format!("WINEPREFIX={}", pre.display()));
    }
    p
}

/// Whether the build has the NVIDIA fork's `play` (it sets itself up); else it is started with `run`.
pub fn has_play(src: &Path) -> bool {
    read(src.join("apps/victory/src/main.rs")).contains("Play(play::Play)")
}

/// Whether a build is listed and used: all of them, but xmem's own on NVIDIA (it is AMD's runtime).
/// Nothing is guessed from a repo's name: a fork the guess put on the other card was built and then
/// shown nowhere.
pub fn fits(l: &Laurel, b: &Build) -> bool {
    !(nvidia(l) && b.kind == "xmem")
}

// ---------------------------------------------------------------------------------- prefixes
fn is_prefix(p: &Path) -> bool {
    p.join("system.reg").exists()
}

/// Where a new prefix of Laurel's is made.
pub fn prefixes_dir(l: &Laurel) -> PathBuf {
    l.home.join("prefixes")
}

/// The plain path's default prefix: one per Proton (a newer Proton upgrades a prefix, an older one
/// cannot use it), so changing Proton keeps the old prefix for changing back. Proton keeps a prefix
/// in <compat data>/pfx, so this works for umu-run (WINEPREFIX) and `proton run`.
fn plain_default(l: &Laurel) -> PathBuf {
    let name = nv_proton(l).and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_else(|| "proton".into());
    prefixes_dir(l).join(format!("proton-{}", slug(&name))).join("pfx")
}

fn slug(s: &str) -> String {
    let s: String = s.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

/// The Wine the current build's prefix is made with: the Proton on the plain path, else what the
/// runtime's run.conf says.
pub fn wine_label(l: &Laurel) -> String {
    if plain(l) {
        return nv_proton(l).and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_else(|| "Proton".into());
    }
    let conf = crate::backend::run_conf(l);
    if conf.lines().any(|x| x.trim() == "USE_SYSTEM_WINE=1") {
        let v = crate::backend::system_wine();
        return if v.is_empty() { "System Wine".into() } else { v };
    }
    match crate::backend::conf_value(&conf, "PROTON") {
        Some(p) if !p.is_empty() => Path::new(&p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(p),
        _ => "Proton (found by xmem)".into(),
    }
}

/// A prefix made with this Wine before, still there.
pub fn prefix_for_wine(l: &Laurel, wine: &str) -> Option<PathBuf> {
    l.cfg.prefix_wine.iter().filter(|(_, w)| *w == wine).map(|(p, _)| PathBuf::from(p)).find(|p| is_prefix(p))
}

/// Where a new prefix for the current Wine is made (xmem's runtime).
pub fn wine_prefix_dir(l: &Laurel) -> PathBuf {
    prefixes_dir(l).join(format!("xmem-{}", slug(&wine_label(l))))
}

/// What deleting a prefix removes (Proton's compat folder around a pfx), when Laurel may: one of
/// its own (under prefixes/), not in use. xmem's own and prefixes elsewhere are left alone.
pub fn deletable(l: &Laurel, p: &Path) -> Option<PathBuf> {
    let target = if p.file_name().is_some_and(|n| n == "pfx") { p.parent()?.to_path_buf() } else { p.to_path_buf() };
    // and no build runs in it
    (target.starts_with(prefixes_dir(l)) && target != prefixes_dir(l) && !prefix(l).starts_with(&target) && used_by(l, p).is_empty()).then_some(target)
}

/// xmem's runtime with Proton's own vkd3d-proton: a prefix of its own holds it.
pub fn stock_prefix(l: &Laurel) -> PathBuf {
    prefixes_dir(l).join("stock-vkd3d")
}

/// The prefix the current build runs in.
pub fn prefix(l: &Laurel) -> PathBuf {
    match l.current() {
        Some(b) => prefix_for(l, b),
        None => l.xmem().join("local/prefix"),
    }
}

/// The prefix builds on xmem run in.
fn xmem_prefix(l: &Laurel) -> PathBuf {
    if l.cfg.xmem_off.iter().any(|x| x == "vkd3d") {
        stock_prefix(l)
    } else if !l.cfg.prefix.is_empty() {
        PathBuf::from(&l.cfg.prefix)
    } else {
        l.xmem().join("local/prefix")
    }
}

/// A build with its own runtime whose vkd3d-proton is xmem's (its DLLs are what a prefix holds of a
/// runtime): it can run in xmem's prefix.
pub fn vkd3d_as_xmem(l: &Laurel, b: &Build) -> bool {
    let vkd3d = |root: &Path| runtime_patches(root).into_iter().filter(|(n, _)| n.starts_with("vkd3d")).collect::<Vec<_>>();
    vkd3d(&l.source(b)) == vkd3d(&l.xmem())
}

/// The build runs in the one prefix all builds share (the switch on, and it can).
pub fn uses_shared(l: &Laurel, b: &Build) -> bool {
    l.cfg.shared_prefix && kind(l, b) == Kind::Own && vkd3d_as_xmem(l, b)
}

/// The builds that run in a prefix (by name).
pub fn used_by(l: &Laurel, p: &Path) -> Vec<String> {
    let real = |x: &Path| std::fs::canonicalize(x).unwrap_or(x.to_path_buf());
    let p = real(p);
    l.cfg.builds.iter().filter(|b| fits(l, b) && real(&prefix_for(l, b)) == p).map(|b| b.name.clone()).collect()
}

/// The prefix a build runs in: Proton's for the plain path, the build's own runtime's (with its own
/// vkd3d-proton) for its own, else the one chosen for xmem.
pub fn prefix_for(l: &Laurel, b: &Build) -> PathBuf {
    match kind(l, b) {
        Kind::Plain if !l.cfg.nv_prefix.is_empty() => PathBuf::from(&l.cfg.nv_prefix),
        Kind::Plain => plain_default(l),
        Kind::Own if uses_shared(l, b) => xmem_prefix(l),
        Kind::Own if !b.prefix.is_empty() => PathBuf::from(&b.prefix),
        Kind::Own => l.source(b).join("local/prefix"),
        Kind::Xmem => xmem_prefix(l),
    }
}

/// Prefixes on this PC to choose from: Laurel's, xmem's, and where Wine prefixes usually are.
/// (label, path); the current one is always listed.
pub fn list(l: &Laurel) -> Vec<(String, PathBuf)> {
    let h = util::home();
    let mut cands: Vec<(String, PathBuf)> = vec![];
    if plain(l) {
        cands.push(("Laurel's Proton prefix".into(), plain_default(l)));
    } else if kind_cur(l) == Kind::Own {
        if let Some(b) = l.current() {
            cands.push(("this build's own".into(), l.source(b).join("local/prefix")));
        }
        // xmem's too (made with its DLLs; the same vkd3d-proton where the patches match)
        cands.push(("xmem's own".into(), l.xmem().join("local/prefix")));
    } else {
        cands.push(("xmem's own".into(), l.xmem().join("local/prefix")));
    }
    let mut scan = |dir: PathBuf, label: &str| {
        let mut v: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        for p in v {
            let p = if p.join("pfx/system.reg").exists() { p.join("pfx") } else { p };
            if is_prefix(&p) {
                let name = p.components().rev().find(|c| c.as_os_str() != "pfx").map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_default();
                cands.push((format!("{label}{name}"), p));
            }
        }
    };
    scan(prefixes_dir(l), "");
    scan(h.join(".local/share/victory-xmem"), "xmem · ");
    scan(h.join("Games"), "Games · ");
    scan(h.join("Games/umu"), "umu · ");
    scan(h.join(".local/share/wineprefixes"), "");
    if is_prefix(&h.join(".wine")) {
        cands.push(("~/.wine".into(), h.join(".wine")));
    }
    let current = prefix(l);
    if !cands.iter().any(|(_, p)| p == &current) {
        cands.push((current.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), current));
    }
    let mut seen = vec![];
    cands.retain(|(_, p)| {
        let real = std::fs::canonicalize(p).unwrap_or(p.clone());
        let keep = !seen.contains(&real);
        seen.push(real);
        keep
    });
    cands
}

/// Whether the prefix can run a build: with xmem it needs the DLLs (vkd3d-proton's d3d12); on the
/// plain path Proton makes and fills it at the first start.
pub fn prefix_ready(l: &Laurel) -> bool {
    let p = prefix(l);
    if plain(l) {
        return true;
    }
    is_prefix(&p) && p.join("drive_c/windows/system32/d3d12.dll").exists()
}

/// A job that makes (or fills) an AMD prefix with the runtime's Wine and DLLs, as its setup.sh does
/// (xmem's, or the build's own); with xmem's vkd3d-proton off, Proton's own goes in instead.
pub fn prefix_command(l: &Laurel, path: &Path) -> Cmd {
    let root = rt(l);
    let vkd3d = if kind_cur(l) != Kind::Xmem || xmem_part(l, "vkd3d") { String::new() } else { stock_vkd3d().map(|d| d.display().to_string()).unwrap_or_else(|| "missing".into()) };
    let body = r#"set -e
source "$1/env.sh"
export WINEPREFIX="$2"
mkdir -p "$WINEPREFIX"
if [ -z "$3" ] && [ ! -f "$1/deps/vkd3d/build/libs/d3d12/d3d12.dll" ]; then
  echo "the runtime is not set up yet: press Set up on the Runtime line of Status (main page; under Details if folded) first"; exit 1
fi
if [ ! -f "$WINEPREFIX/system.reg" ]; then
  echo "creating the prefix $WINEPREFIX"
  WINEDLLOVERRIDES='mscoree,mshtml=d;winemenubuilder.exe=d' WINESERVER="$WINESERVER_BIN" "$WINE_BIN" wineboot -u
  "$WINESERVER_BIN" -w
fi
sys="$WINEPREFIX/drive_c/windows/system32"
mkdir -p "$sys"
d="$1/deps"
if [ -z "$3" ]; then
  cp "$d/vkd3d/build/libs/d3d12/d3d12.dll" "$d/vkd3d/build/libs/d3d12core/d3d12core.dll" "$sys/"
elif [ -f "$3/d3d12.dll" ]; then
  echo "vkd3d-proton: $3"
  cp "$3/d3d12.dll" "$3/d3d12core.dll" "$sys/"
else
  echo "no Proton with vkd3d-proton found: install one (Steam or GE-Proton)"; exit 1
fi
cp "$d/dxgi.dll" "$d/d3dcompiler_47.dll" "$sys/"
if [ -d "$d/fsr4/system32" ]; then cp "$d/fsr4/system32"/*.dll "$sys/"; fi
echo "prefix ready""#;
    Cmd {
        argv: vec!["bash".into(), "-c".into(), body.into(), "laurel".into(), root.display().to_string(), path.display().to_string(), vkd3d],
        env: vec![],
        cwd: root,
    }
}

/// Whether the prefix's winebus reads controllers through SDL instead of hidraw (DisableHidraw=1):
/// a DualSense or DualShock then shows up as an XInput (Xbox) controller, the kind the game reads.
/// None: the prefix is not made yet.
pub fn ps_xinput_on(l: &Laurel) -> Option<bool> {
    let reg = read(prefix(l).join("system.reg"));
    if reg.is_empty() {
        return None;
    }
    let mut inside = false;
    for line in reg.lines() {
        if line.starts_with('[') {
            // reg add writes CurrentControlSet, a link: the registry file holds ControlSet001
            let key = line.to_lowercase();
            inside = key.starts_with(r"[system\\controlset001\\services\\winebus]") || key.starts_with(r"[system\\currentcontrolset\\services\\winebus]");
        } else if inside && line.to_lowercase().starts_with("\"disablehidraw\"=") {
            return Some(line.trim().ends_with("00000001"));
        }
    }
    Some(false)
}

/// Sets winebus's DisableHidraw in the current prefix, with the Wine that prefix belongs to.
pub fn ps_xinput_command(l: &Laurel, on: bool) -> Cmd {
    let value = if on { "1" } else { "0" };
    let key = r"HKLM\System\CurrentControlSet\Services\winebus";
    let pre = prefix(l).display().to_string();
    if plain(l) {
        let proton = nv_proton(l).unwrap_or_default();
        let body = r#"set -e
if [ ! -f "$2/system.reg" ]; then echo "the prefix is made at the first start: play once, then set this"; exit 1; fi
export WINEPREFIX="$2" WINEDEBUG=-all
export LD_LIBRARY_PATH="$1/files/lib/x86_64-linux-gnu${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
"$1/files/bin/wine" reg add "$3" /v DisableHidraw /t REG_DWORD /d "$4" /f
"$1/files/bin/wineserver" -w
echo "controllers: DisableHidraw=$4""#;
        return Cmd { argv: vec!["bash".into(), "-c".into(), body.into(), "laurel".into(), proton.display().to_string(), pre, key.into(), value.into()], env: vec![], cwd: l.home.clone() };
    }
    let body = r#"set -e
source "$1/env.sh"
if [ ! -f "$2/system.reg" ]; then echo "the prefix is not made yet: Set up (Status) first"; exit 1; fi
export WINEPREFIX="$2" WINEDEBUG=-all
WINESERVER="$WINESERVER_BIN" "$WINE_BIN" reg add "$3" /v DisableHidraw /t REG_DWORD /d "$4" /f
"$WINESERVER_BIN" -w
echo "controllers: DisableHidraw=$4""#;
    Cmd { argv: vec!["bash".into(), "-c".into(), body.into(), "laurel".into(), rt(l).display().to_string(), pre, key.into(), value.into()], env: vec![], cwd: l.home.clone() }
}

// ---------------------------------------------------------------------- FSR frame generation
/// The switch a build turns on AMD's frame generation with (FidelityFX's, in the game, given the
/// game's depth and motion), when its code has one. Not on the NVIDIA fork: there it runs only
/// beside DLSS's upscaling, which Laurel starts it without.
pub fn fsr_fg_switch(l: &Laurel, b: &Build, catalog: &std::collections::BTreeMap<String, model::Switch>) -> Option<&'static str> {
    if has_play(&l.source(b)) {
        return None;
    }
    // larp's: LARP_FRAME_GENERATION=1 (one picture to each frame), its generator FSR (backend::own_names)
    ["VICTORY_FSR_FRAMEGEN", "VICTORY_FIDELITYFX_FRAMEGEN", "VICTORY_FRAME_GENERATION"].into_iter().find(|s| catalog.contains_key(*s))
}

/// Whether FSR frame generation is chosen for the build (its switch set).
pub fn fsr_fg_on(b: &Build) -> bool {
    ["VICTORY_FSR_FRAMEGEN", "VICTORY_FIDELITYFX_FRAMEGEN", "VICTORY_FRAME_GENERATION"].iter().any(|s| b.values.get(*s).is_some_and(|v| v == "1"))
}

/// AMD's FidelityFX files are needed: FSR frame generation, or larp's FSR upscaler (it loads them
/// from LARP_FSR_PATH; xmem's VICTORY_UPSCALER is a number, never "fsr…").
pub fn ffx_wanted(b: &Build) -> bool {
    fsr_fg_on(b) || b.values.get("VICTORY_UPSCALER").is_some_and(|v| v.starts_with("fsr"))
}

/// AMD's FidelityFX DLLs (loader, frame generation, upscaler) of the SDK release xmem takes FSR 4
/// from, checked by hash: the folder VICTORY_FIDELITYFX_DIR names when FSR frame generation is on.
const FIDELITYFX: &[(&str, &str)] = &[
    ("amd_fidelityfx_loader_dx12.dll", "e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb"),
    ("amd_fidelityfx_framegeneration_dx12.dll", "e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6"),
    ("amd_fidelityfx_upscaler_dx12.dll", "aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace"),
];
const FIDELITYFX_URL: &str = "https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/v2.4.0/Kits/FidelityFX/signedbin";

pub fn ffx_dir(l: &Laurel) -> PathBuf {
    l.home.join("deps/fidelityfx")
}

pub fn ffx_ready(l: &Laurel) -> bool {
    FIDELITYFX.iter().all(|(f, _)| ffx_dir(l).join(f).exists())
}

pub fn ffx_command(l: &Laurel) -> Cmd {
    let body = r#"set -e
mkdir -p "$1"; cd "$1"; url="$2"; shift 2
while [ $# -gt 0 ]; do
  echo "fetching $1"
  curl -fL --retry 3 -sS -o "$1.part" "$url/$1"
  echo "$2  $1.part" | sha256sum -c --status || { echo "$1 is not the file expected"; rm -f "$1.part"; exit 1; }
  mv "$1.part" "$1"; shift 2
done
echo "FidelityFX frame generation files in place""#;
    let mut argv: Vec<String> = vec!["bash".into(), "-c".into(), body.into(), "laurel".into(), ffx_dir(l).display().to_string(), FIDELITYFX_URL.into()];
    for (f, h) in FIDELITYFX {
        argv.push(f.to_string());
        argv.push(h.to_string());
    }
    Cmd { argv, env: vec![], cwd: l.home.clone() }
}

// ------------------------------------------------------------------------------- the folder
/// Moves Laurel's folder to another (empty) folder, as a job. What the target can hold is checked
/// first: links (FAT and exFAT have none: refused), and names with ':' (NTFS has none, and every
/// Wine prefix has c: and z:): there the prefixes stay on the drive they are on, under
/// ~/.local/share/laurel-prefixes, linked. The copy is compared with the original before the
/// original goes; a link takes its place, so paths inside builds (Mesa's driver file, run.conf)
/// and Laurel's own keep working.
pub fn move_command(l: &Laurel, to: &Path) -> Cmd {
    let keep = util::data_home().join("laurel-prefixes");
    let body = r#"set -e
link=$1; new=$2; keep=$3
command -v rsync >/dev/null || { echo "moving needs rsync: install it (e.g. sudo pacman -S rsync, sudo apt install rsync). Nothing was moved."; exit 1; }
real=$(readlink -f "$link")
mkdir -p "$new"
new=$(readlink -f "$new")
case "$new/" in "$real"/*) echo "$new is inside Laurel's folder: choose another"; exit 1 ;; esac
if [ -n "$(ls -A "$new")" ]; then echo "$new is not empty: choose an empty folder"; exit 1; fi
touch "$new/.laurel-test"
if ! ln -s .laurel-test "$new/.laurel-link" 2>/dev/null; then
  rm -f "$new/.laurel-test"; echo "$new cannot hold links (a FAT or exFAT drive): Laurel and Wine need them. Nothing was moved."; exit 1
fi
colon=yes; touch "$new/.laurel:test" 2>/dev/null || colon=no
rm -f "$new/.laurel-test" "$new/.laurel-link" "$new/.laurel:test"
need=$(du -sb "$real" | cut -f1); free=$(df -B1 --output=avail "$new" | tail -1 | tr -d ' ')
if [ "$free" -le "$need" ]; then echo "not enough room there: $((need/1048576)) MiB needed, $((free/1048576)) MiB free. Nothing was moved."; exit 1; fi
if [ "$colon" = no ]; then
  # NTFS and the like: no ':' in names, and Wine's prefixes have c: and z: in them: they stay
  echo "that drive cannot hold Wine's drive links (names with ':'): the prefixes stay where they are, linked"
  mkdir -p "$keep"
  find "$real" -maxdepth 5 -name system.reg -not -path '*/drive_c/*' -printf '%h
' | while read -r p; do
    [ -L "$p" ] && continue
    dest="$keep/$(printf '%s' "${p#$real/}" | tr '/' '_')"
    # one of that name there already (a move before): a name of its own, not inside that one
    if [ -e "$dest" ]; then dest="$dest-$(date +%s)"; fi
    case "$(df --output=source "$p" | tail -1)" in "$(df --output=source "$keep" | tail -1)") mv "$p" "$dest" ;; *) cp -a "$p" "$dest"; rm -rf "$p" ;; esac
    ln -s "$dest" "$p"; echo "prefix kept: ${p#$real/}"
  done
fi
echo "copying $((need/1048576)) MiB"
rsync -rlHt --info=progress2 "$real/" "$new/"
rsync -rlHt "$real/" "$new/"
if [ -n "$(rsync -rlHtn --itemize-changes "$real/" "$new/" | head -1)" ]; then echo "the copy is not the same as the original: the original is kept"; exit 1; fi
mv "$real" "$real.moving"
ln -sfn "$new" "$link"
rm -rf "$real.moving"
echo "Laurel's folder is in $new now"
"#;
    Cmd {
        argv: vec!["bash".into(), "-c".into(), body.into(), "laurel".into(), l.home.display().to_string(), to.display().to_string(), keep.display().to_string()],
        env: vec![],
        cwd: util::home(),
    }
}

// ------------------------------------------------------------------------------- mod menu
/// Z-ROX's injector, as added (it puts its mod menu into the running game: nothing on disk changes).
pub fn zrox_exe(l: &Laurel) -> PathBuf {
    l.home.join("mods/zrox/Z-ROX.exe")
}

/// Puts Z-ROX.exe in place from what was picked: the exe itself, or the zip it comes in (its
/// README and patch come along, for reading).
/// Z-ROX's version, as its exe says it ("Z-ROX 0.2.7 running").
pub fn zrox_version(l: &Laurel) -> Option<String> {
    let bytes = std::fs::read(zrox_exe(l)).ok()?;
    let re = regex::bytes::Regex::new(r"Z-ROX v?(\d+\.\d+(?:\.\d+)?)").unwrap();
    re.captures(&bytes).map(|c| String::from_utf8_lossy(&c[1]).to_string())
}

pub fn zrox_add(l: &Laurel, picked: &Path) -> Result<(), String> {
    let dir = l.home.join("mods/zrox");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if picked.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")) {
        let ok = Command::new("unzip")
            .args(["-o", "-j", "-q"])
            .arg(picked)
            .args(["*Z-ROX.exe", "*README.txt", "*.patch", "-x", "*/source/*", "-d"])
            .arg(&dir)
            .status()
            .is_ok_and(|s| s.success());
        if !ok || !zrox_exe(l).exists() {
            return Err("no Z-ROX.exe in that zip".into());
        }
        return Ok(());
    }
    std::fs::copy(picked, zrox_exe(l)).map(|_| ()).map_err(|e| e.to_string())
}

/// Starts Z-ROX.exe beside a game just launched, in the game's own Wine session: it waits for the
/// game process, then runs the injector with the same Wine, prefix and wineserver. xmem's run.sh
/// starts the game in a user namespace of its own (as root there, where Wine's server lives), so
/// the injector enters that namespace; on the plain path Proton runs it in the game's prefix.
pub fn zrox_command(l: &Laurel, b: &Build) -> Option<Cmd> {
    let exe = zrox_exe(l);
    if !l.cfg.zrox || !exe.exists() {
        return None;
    }
    let wait = r#"for i in $(seq 1 300); do pgrep -f '\.exe (run|play) [^ ]*\.exe' >/dev/null && break; sleep 1; done"#;
    if kind(l, b) == Kind::Plain {
        let game = nv_command(l, b, "play")?;
        let mut env = game.env;
        let proton = nv_proton(l)?;
        let runner = if umu() {
            env.push(("PROTON_VERB".into(), "runinprefix".into()));
            "umu-run \"$1\"".to_string()
        } else {
            format!("{} runinprefix \"$1\"", crate::backend::sh_quote(&proton.join("proton").display().to_string()))
        };
        let body = format!("{wait}\necho \"[laurel] starting Z-ROX\"\nsleep 5\nexec {runner}");
        // from the game folder: Z-ROX looks for the game file there
        return Some(Cmd { argv: vec!["bash".into(), "-c".into(), body, "laurel".into(), exe.display().to_string()], env, cwd: l.game() });
    }
    let body = format!(
        r#"{wait}
sleep 3
me=$(readlink /proc/self/ns/user)
target=""
for pid in $(pgrep -f '\.exe (run|play) [^ ]*\.exe'); do
  ns=$(readlink /proc/$pid/ns/user 2>/dev/null) || continue
  if [ "$ns" != "$me" ]; then target=$pid; break; fi
done
# from the game folder: Z-ROX looks for the game file there (else it asks with a file picker)
run='source "$1/env.sh" >/dev/null 2>&1; export WINEPREFIX="$2" WINEDEBUG=-all WINESERVER="$WINESERVER_BIN"; cd "$4"; exec "$WINE_BIN" "$3"'
echo "[laurel] starting Z-ROX${{target:+ inside the namespace of process $target}}"
if [ -n "$target" ]; then
  # as root there, like the game (Wine finds its server by user); unshare -r denies setgroups,
  # so the credentials are set, not dropped
  exec nsenter -t "$target" -U -m -n --preserve-credentials -S 0 -G 0 bash -c "$run" zrox "$1" "$2" "$3" "$4"
fi
exec bash -c "$run" zrox "$1" "$2" "$3" "$4""#
    );
    Some(Cmd {
        argv: vec!["bash".into(), "-c".into(), body, "laurel".into(), root(l, b).display().to_string(), prefix_for(l, b).display().to_string(), exe.display().to_string(), l.game().display().to_string()],
        env: vec![],
        cwd: l.game(),
    })
}

/// Applies a patch of Laurel's in a repo (bash, used by every job that applies them). A PR's patch
/// (pr-*.patch, its PR named on a "Laurel-PR: owner/repo#N" line) goes away once the PR is in:
/// its changes in the repo's history (the committed tree, not just the files), or, when it no
/// longer applies, GitHub saying it was merged. One that no longer applies otherwise is skipped,
/// not an error: an update goes on.
pub const APPLY_PATCH: &str = r#"
# A patch without git's header (no "index … 100755" line) is written back as 644 when core.fileMode
# is false, as git sets it on a repo cloned to NTFS under ntfs-3g; on ntfs3, which keeps modes, that
# left setup.sh unrunnable ("Permission denied"). Files the repo has as executable are made so again.
restore_exec() {
  local f
  git ls-files -s 2>/dev/null | awk -F '\t' '{ split($1, m, " "); if (m[1] == "100755") print $2 }' | while IFS= read -r f; do
    if [ -f "$f" ] && [ ! -x "$f" ]; then chmod +x "$f" && echo "$f: executable again"; fi
  done || true
}

apply_patch() {
  local p=$1 n pr
  n=$(basename "$1")
  if git apply --cached --check -R "$p" 2>/dev/null; then
    case "$n" in pr-*) echo "$n: merged, in the repo now: removed"; rm -f "$p" ;; *) echo "$n: in the repo already" ;; esac
    return 0
  fi
  if git apply --check -R "$p" 2>/dev/null; then echo "$n: applied already"; restore_exec; return 0; fi
  if git apply "$p" 2>/dev/null; then echo "applying $n"; restore_exec; return 0; fi
  case "$n" in
    pr-*)
      pr=$(sed -n 's/^Laurel-PR: //p' "$p" | head -1)
      if [ -n "$pr" ] && curl -fsS "https://api.github.com/repos/${pr%#*}/pulls/${pr#*#}" 2>/dev/null | grep -q '"merged": *true'; then
        echo "$n: PR merged: removed"; rm -f "$p"; return 0
      fi
      echo "$n no longer applies (the PR or this repo moved on): skipped"; return 0 ;;
  esac
  # an update goes on: the patch waits (Builds → Patches shows it does not apply)
  echo "$n does not apply to this version: skipped"; return 0
}

# PRs switched off (LAUREL_OFF_PRS, one per line) are not applied, but one merged since is removed
drop_merged_off() {
  local p n pr
  while IFS= read -r p; do
    [ -f "$p" ] || continue
    n=$(basename "$p")
    if git apply --cached --check -R "$p" 2>/dev/null; then echo "$n (off): merged, in the repo now: removed"; rm -f "$p"; continue; fi
    pr=$(sed -n 's/^Laurel-PR: //p' "$p" | head -1)
    if [ -n "$pr" ] && curl -fsS "https://api.github.com/repos/${pr%#*}/pulls/${pr#*#}" 2>/dev/null | grep -q '"merged": *true'; then
      echo "$n (off): PR merged: removed"; rm -f "$p"
    fi
  done <<< "${LAUREL_OFF_PRS:-}"
}
"#;

/// Before a runtime's setup.sh (bash, in the runtime's folder; PREFIXES and NAME given). A prefix
/// that works is left where it is. Only when the runtime's drive cannot hold one (no ':' in names,
/// as on NTFS: Wine's c: and z: links) and there is none yet, setup's prefix is made in Laurel's
/// prefixes folder (when that drive can hold one), else in ~/.local/share/laurel-prefixes, linked
/// from local/prefix. (Setup made a prefix on NTFS that Wine could not start in.)
pub const PREFIX_HOME: &str = r#"
mkdir -p local
if [ ! -L local/prefix ] && ! touch "local/.laurel:test" 2>/dev/null; then
  base="$HOME/.local/share/laurel-prefixes"
  if mkdir -p "$PREFIXES" 2>/dev/null && touch "$PREFIXES/.laurel:test" 2>/dev/null; then base=$PREFIXES; fi
  rm -f "$PREFIXES/.laurel:test"
  # a prefix Wine got as far as making here does not work (its drive links are missing): it goes
  if [ -d local/prefix ] && [ -z "$(ls -A local/prefix/dosdevices 2>/dev/null)" ]; then rm -rf local/prefix; fi
  if [ ! -e local/prefix ]; then
    mkdir -p "$base"
    dest="$base/$NAME"
    if [ -e "$dest" ]; then dest="$dest-$(date +%s)"; fi
    mkdir -p "$dest"
    ln -s "$dest" local/prefix
    echo "this drive cannot hold a Wine prefix: setup makes it in $dest (linked)"
  fi
fi
rm -f "local/.laurel:test"
"#;

/// Before a runtime's setup.sh (bash, run in the runtime's folder): xmem's patched() compares full
/// object ids since env.sh 16b8452, and a source set up before that recorded its patch with short
/// ones: the same changes then read as "deps/mesa has changes the patch does not" and setup
/// stopped. A recording that is exactly those changes in the short form is written again in the
/// full one; anything else (someone's own edits) is left for setup.sh to stop on, as it means to.
pub const MIGRATE_UM_PATCH: &str = r#"
for d in deps/*/; do
  [ -f "$d.git/um-patch" ] || continue
  grep -qE '^index [0-9a-f]{7,12}\.\.[0-9a-f]{7,12}' "$d.git/um-patch" || continue
  short=$( { git -C "$d" diff --ignore-submodules=dirty HEAD; git -C "$d" submodule -q foreach --recursive 'git diff --ignore-submodules=dirty HEAD'; } | sha256sum)
  if [ "$short" = "$(sha256sum < "$d.git/um-patch")" ]; then
    { git -C "$d" diff --full-index --ignore-submodules=dirty HEAD; git -C "$d" submodule -q foreach --recursive 'git diff --full-index --ignore-submodules=dirty HEAD'; } > "$d.git/um-patch.new"
    mv "$d.git/um-patch.new" "$d.git/um-patch"
    echo "${d%/}: its recorded patch written with full object ids (as setup.sh compares them now)"
  fi
done
"#;

// ------------------------------------------------------------------------------- pull requests
/// What "Test a PR" was given, read: (owner, repo, number). A number or #number is a PR of the
/// build's own repo (its origin on GitHub); a link names its repo.
pub fn pr_ref(l: &Laurel, target: &str, input: &str) -> Option<(String, String, u32)> {
    let t = input.trim().trim_start_matches('#');
    if let Ok(n) = t.parse::<u32>() {
        let url = if target == "xmem" {
            model::XMEM_URL.to_string()
        } else {
            let src = patch_repo(l, target)?;
            let o = Command::new("git").arg("-C").arg(&src).args(["remote", "get-url", "origin"]).output().ok()?;
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        let (owner, repo) = github_repo(&url)?;
        return Some((owner, repo, n));
    }
    let re = regex::Regex::new(r"github\.com[/:]([^/\s]+)/([^/\s]+)/pull/(\d+)").unwrap();
    let c = re.captures(t)?;
    Some((c[1].to_string(), c[2].trim_end_matches(".git").to_string(), c[3].parse().ok()?))
}

/// owner and repo of a GitHub remote (https or ssh).
fn github_repo(url: &str) -> Option<(String, String)> {
    let re = regex::Regex::new(r"github\.com[/:]([^/\s]+)/([^/\s]+?)(?:\.git)?/?$").unwrap();
    let c = re.captures(url.trim())?;
    Some((c[1].to_string(), c[2].to_string()))
}

/// The patch file a PR becomes for a build.
pub fn pr_file(l: &Laurel, target: &str, owner: &str, repo: &str, n: u32) -> PathBuf {
    let own = (target == "xmem" && model::XMEM_URL.ends_with(&format!("{owner}/{repo}"))) || patch_repo(l, target).is_some_and(|src| {
        Command::new("git").arg("-C").arg(&src).args(["remote", "get-url", "origin"]).output().ok().and_then(|o| github_repo(&String::from_utf8_lossy(&o.stdout))) == Some((owner.to_string(), repo.to_string()))
    });
    patch_dir(l, target).join(if own { format!("pr-{n}.patch") } else { format!("pr-{owner}-{repo}-{n}.patch") })
}

/// Downloads a PR's changes as a patch for a build and checks it applies there (else it is not
/// kept, and the job says so). The patches job then applies it; it can be turned off or deleted
/// under Builds → Patches.
pub fn pr_command(l: &Laurel, target: &str, owner: &str, repo: &str, n: u32) -> Option<Cmd> {
    let src = patch_repo(l, target)?;
    let file = pr_file(l, target, owner, repo, n);
    let body = r#"set -e
mkdir -p "$(dirname "$3")"
echo "fetching PR #$4 of $2"
curl -fsSL --retry 3 -o "$3.part" "https://github.com/$2/pull/$4.diff" || { echo "PR #$4 of $2 could not be fetched (does it exist?)"; rm -f "$3.part"; exit 1; }
if git -C "$1" apply --check --reverse "$3.part" 2>/dev/null; then echo "PR #$4 is in this build already"; rm -f "$3.part"; exit 0; fi
if ! git -C "$1" apply --check "$3.part"; then echo "PR #$4 does not apply to this build (it may be behind or ahead of it): nothing changed"; rm -f "$3.part"; exit 1; fi
# its PR, named: once merged, the patch is removed (see apply_patch)
{ echo "Laurel-PR: $2#$4"; cat "$3.part"; } > "$3"; rm -f "$3.part"
echo "PR #$4 added: $(basename "$3")""#;
    Some(Cmd {
        argv: vec!["bash".into(), "-c".into(), body.into(), "laurel".into(), src.display().to_string(), format!("{owner}/{repo}"), file.display().to_string(), n.to_string()],
        env: vec![],
        cwd: l.home.clone(),
    })
}

// ----------------------------------------------------------------------------------- patches
/// Patch folders: "xmem" for the runtime, a build's id for that build's repo.
pub fn patch_dir(l: &Laurel, target: &str) -> PathBuf {
    l.home.join("patches").join(target)
}

/// The repo a patch target changes.
pub fn patch_repo(l: &Laurel, target: &str) -> Option<PathBuf> {
    if target == "xmem" {
        return Some(l.xmem());
    }
    l.cfg.builds.iter().find(|b| b.id == target).map(|b| l.source(b))
}

pub fn patch_on(l: &Laurel, target: &str, name: &str) -> bool {
    !l.cfg.patches_off.iter().any(|x| x == &format!("{target}/{name}"))
}

pub struct Patch {
    pub name: String,
    pub on: bool,
    /// applied, applies, conflicts, no git
    pub state: &'static str,
}

fn git_apply(repo: &Path, args: &[&str], patch: &Path) -> bool {
    Command::new("git").arg("-C").arg(repo).arg("apply").args(args).arg(patch).output().is_ok_and(|o| o.status.success())
}

/// Patch states found, by patch file and its time: asking git again on every look at Settings →
/// Runtime took seconds on an NTFS drive. Forgotten when a job ends (any can change a repo).
static PATCH_STATES: std::sync::Mutex<Option<std::collections::HashMap<(PathBuf, u64), &'static str>>> = std::sync::Mutex::new(None);

pub fn forget_patch_states() {
    *PATCH_STATES.lock().unwrap() = None;
}

pub fn patches(l: &Laurel, target: &str) -> Vec<Patch> {
    let dir = patch_dir(l, target);
    let repo = patch_repo(l, target);
    let mut names: Vec<String> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".patch")).collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let p = dir.join(&name);
            let key = (p.clone(), util::mtime(&p) as u64);
            if let Some(state) = PATCH_STATES.lock().unwrap().as_ref().and_then(|m| m.get(&key).copied()) {
                return Patch { on: patch_on(l, target, &name), name, state };
            }
            let state = match &repo {
                Some(r) if r.join(".git").exists() => {
                    if git_apply(r, &["--check", "--reverse"], &p) {
                        "applied"
                    } else if git_apply(r, &["--check"], &p) {
                        "not applied"
                    } else {
                        "does not apply"
                    }
                }
                _ => "no git",
            };
            PATCH_STATES.lock().unwrap().get_or_insert_with(Default::default).insert(key, state);
            Patch { on: patch_on(l, target, &name), name, state }
        })
        .collect()
}

/// The source a build's exe is made from, as a key: its commit, its profile and the patches applied
/// (Laurel's and PRs). Two builds with the same key are the same build.
pub fn build_key(l: &Laurel, b: &Build) -> Option<String> {
    use sha2::{Digest, Sha256};
    let target = if b.kind == "xmem" { "xmem".to_string() } else { b.id.clone() };
    let repo = l.source(b);
    let head = Command::new("git").arg("-C").arg(&repo).args(["rev-parse", "HEAD"]).output().ok().filter(|o| o.status.success())?;
    let mut h = Sha256::new();
    h.update(&head.stdout);
    h.update(l.exe(b).display().to_string().as_bytes());
    for p in patches(l, &target).into_iter().filter(|p| p.state == "applied") {
        h.update(p.name.as_bytes());
        h.update(std::fs::read(patch_dir(l, &target).join(&p.name)).unwrap_or_default());
    }
    Some(format!("{:x}", h.finalize())[..16].to_string())
}

/// Builds kept by key (the last few), so turning a PR or patch off or on again puts back the build
/// made with those patches instead of building again.
fn exe_store(l: &Laurel, b: &Build) -> PathBuf {
    l.state_dir(b).join("exes")
}

/// Keeps the build's exe as the one for its key now (after a build, or before patches change).
pub fn keep_exe(l: &Laurel, b: &Build) {
    let (exe, Some(key)) = (l.exe(b), build_key(l, b)) else { return };
    // only a build made from this source: one older than its last commit is out of date
    let committed = Command::new("git").arg("-C").arg(l.source(b)).args(["log", "-1", "--format=%ct"]).output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().ok()).unwrap_or(0.0);
    if !exe.exists() || util::mtime(&exe) < committed {
        return;
    }
    let store = exe_store(l, b);
    let _ = std::fs::create_dir_all(&store);
    let _ = std::fs::copy(&exe, store.join(format!("{key}.exe")));
    // the newest 5
    let mut kept: Vec<PathBuf> = std::fs::read_dir(&store).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "exe")).collect();
    kept.sort_by(|a, b| util::mtime(b).partial_cmp(&util::mtime(a)).unwrap_or(std::cmp::Ordering::Equal));
    for old in kept.into_iter().skip(5) {
        let _ = std::fs::remove_file(old);
    }
}

/// Whether a build is kept for this key (so its pipelines are worth keeping too).
pub fn kept(l: &Laurel, b: &Build, key: &str) -> bool {
    exe_store(l, b).join(format!("{key}.exe")).exists()
}

/// Puts back the build kept for the key the source has now; false when none was kept.
pub fn restore_exe(l: &Laurel, b: &Build) -> bool {
    let Some(key) = build_key(l, b) else { return false };
    let kept = exe_store(l, b).join(format!("{key}.exe"));
    if !kept.exists() {
        return false;
    }
    let exe = l.exe(b);
    if let Some(dir) = exe.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::copy(&kept, &exe).is_ok()
}

/// Whether a patch changes code (built) rather than scripts only (run.sh and the like).
pub fn touches_code(patch: &Path) -> bool {
    read(patch).lines().filter_map(|l| l.strip_prefix("+++ b/")).any(|f| !f.trim().ends_with(".sh"))
}

/// xmem has a patch that is on and applies but is not in it (a git checkout).
pub fn xmem_patches_pending(l: &Laurel) -> bool {
    patches_pending(l, "xmem")
}

/// A target (xmem, a build) has a patch that is on and applies but is not in it.
pub fn patches_pending(l: &Laurel, target: &str) -> bool {
    patch_repo(l, target).is_some_and(|r| r.join(".git").exists()) && patches(l, target).iter().any(|p| p.on && p.state == "not applied")
}

/// The patches of a target that are on, as paths (for xmem's update, which starts from a clean tree).
/// PR patches switched off, one per line (LAUREL_OFF_PRS): an update removes those merged since.
pub fn off_prs(l: &Laurel, target: &str) -> String {
    patches(l, target).into_iter().filter(|p| !p.on && p.name.starts_with("pr-")).map(|p| patch_dir(l, target).join(p.name).display().to_string()).collect::<Vec<_>>().join("\n")
}

pub fn enabled_patches(l: &Laurel, target: &str) -> Vec<String> {
    patches(l, target).into_iter().filter(|p| p.on).map(|p| patch_dir(l, target).join(p.name).display().to_string()).collect()
}

/// A job that brings a repo in line with its patches: each one on and not applied is applied, each one
/// off and applied is taken back. Nothing else in the repo is touched (no reset), so work in it stays.
pub fn patches_command(l: &Laurel, target: &str) -> Option<Cmd> {
    // what is applied now, asked afresh (the job acts on it)
    forget_patch_states();
    let repo = patch_repo(l, target)?;
    let mut args = vec![];
    for p in patches(l, target) {
        let path = patch_dir(l, target).join(&p.name).display().to_string();
        match (p.on, p.state) {
            (true, "not applied") => args.push(format!("+{path}")),
            (false, "applied") => args.push(format!("-{path}")),
            _ => {}
        }
    }
    let body = format!(
        r#"set -e
{APPLY_PATCH}
for p in "$@"; do
  case "$p" in
    +*) apply_patch "${{p#+}}" ;;
    -*) echo "taking back $(basename "${{p#-}}")"; git apply -R "${{p#-}}" ;;
  esac
done
echo "patches in place""#
    );
    let mut argv = vec!["bash".into(), "-c".into(), body, "laurel".into()];
    argv.extend(args);
    Some(Cmd { argv, env: vec![], cwd: repo })
}

// ------------------------------------------------------------------------------------ NVIDIA
pub fn dxc_dir(l: &Laurel) -> PathBuf {
    l.home.join("deps/dxc")
}

pub fn dxc_ready(l: &Laurel) -> bool {
    dxc_dir(l).join("dxcompiler.dll").exists() && dxc_dir(l).join("dxil.dll").exists()
}

pub fn dxc_command(l: &Laurel) -> Cmd {
    let body = r#"set -e
mkdir -p "$1"
echo "fetching the DirectX shader compiler"
curl -fL --retry 3 -sS -o "$1/dxc.zip" "$2"
echo "$3  $1/dxc.zip" | sha256sum -c --status || { echo "$2 is not the file expected"; exit 1; }
unzip -q -o -j "$1/dxc.zip" 'bin?x64?dxcompiler.dll' 'bin?x64?dxil.dll' -d "$1" 2>/dev/null || [ -f "$1/dxil.dll" ]
rm -f "$1/dxc.zip"
echo "shader compiler ready""#;
    Cmd {
        argv: vec!["bash".into(), "-c".into(), body.into(), "laurel".into(), dxc_dir(l).display().to_string(), DXC.0.into(), DXC.1.into()],
        env: vec![],
        cwd: l.home.clone(),
    }
}

/// The Wine AMD builds run on by default: GE-Proton 11-15 or newer, whose wineserver already has the
/// change xmem patches into one (so xmem's own wineserver is not needed with it).
pub const GE: &str = "GE-Proton11-15";
const GE_RELEASES: &str = "https://github.com/GloriousEggroll/proton-ge-custom/releases/download";

/// "GE-Proton11-15" → (11, 15); its folder's name ("GE-Proton11-15-x86_64", as GE names them
/// since 11) too.
pub fn ge_version(name: &str) -> Option<(u32, u32)> {
    let c = regex::Regex::new(r"^GE-Proton(\d+)-(\d+)(-x86_64)?$").unwrap().captures(name)?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}

/// A GE-Proton at least as new as GE (one whose wineserver has xmem's change).
pub fn ge_ok(name: &str) -> bool {
    ge_version(name).is_some_and(|v| Some(v) >= ge_version(GE))
}

/// The newest GE-Proton installed that is GE or newer.
pub fn ge() -> Option<PathBuf> {
    crate::backend::protons()
        .into_iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().to_string();
            ge_ok(&name).then(|| (ge_version(&name), p))
        })
        .max_by_key(|(v, _)| *v)
        .map(|(_, p)| p)
}

static GE_LATEST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// GE-Proton's newest release on GitHub (with an x86_64 build), when GE or newer. Blocking (network);
/// what it finds is kept for Status and the download button.
pub fn ge_check() -> Option<String> {
    let out = Command::new("curl").args(["-fsSL", "-H", "Accept: application/vnd.github+json", "https://api.github.com/repos/GloriousEggroll/proton-ge-custom/releases/latest"]).output().ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let tag = v["tag_name"].as_str()?.to_string();
    let has = v["assets"].as_array()?.iter().any(|a| a["name"].as_str() == Some(&format!("{tag}-x86_64.tar.gz")));
    let tag = (has && ge_ok(&tag)).then_some(tag);
    if tag.is_some() {
        *GE_LATEST.lock().unwrap() = tag.clone();
    }
    tag
}

/// "GE-Proton11-15" → "GE-Proton 11-15", as people read it.
pub fn ge_pretty(name: &str) -> String {
    match ge_version(name) {
        Some((a, b)) => format!("GE-Proton {a}-{b}"),
        None => name.to_string(),
    }
}

/// The GE-Proton button, saying what it does: switch to the newest one installed, else download one.
pub fn ge_action() -> String {
    match ge().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())) {
        Some(name) => format!("Switch to {}", ge_pretty(name.trim_end_matches("-x86_64"))),
        None => format!("Download {}", ge_pretty(&ge_to_get())),
    }
}

/// What the download button gets: the newest release seen on GitHub, else GE.
pub fn ge_to_get() -> String {
    GE_LATEST.lock().unwrap().clone().unwrap_or_else(|| GE.into())
}

/// The GE-Proton in use (the plain path's Proton, or the runtime's run.conf PROTON), when it is one.
pub fn ge_in_use(l: &Laurel) -> Option<PathBuf> {
    let p = if plain(l) { nv_proton(l)? } else { PathBuf::from(crate::backend::conf_value(&crate::backend::run_conf(l), "PROTON")?) };
    ge_version(&p.file_name()?.to_string_lossy()).map(|_| p)
}

/// A newer GE-Proton than the one in use, seen on GitHub: its tag. Never applied by itself (a new
/// Proton touches the prefix): Status offers Update.
pub fn ge_update(l: &Laurel) -> Option<String> {
    let latest = GE_LATEST.lock().unwrap().clone()?;
    let cur = ge_in_use(l)?;
    (ge_version(&latest) > ge_version(&cur.file_name()?.to_string_lossy())).then_some(latest)
}

/// Downloads a GE-Proton release into Steam's compatibility tools (where Steam and Laurel find it),
/// checked against its published SHA-512.
pub fn ge_command(tag: &str) -> Cmd {
    let dest = util::home().join(".local/share/Steam/compatibilitytools.d");
    let body = r#"set -e
mkdir -p "$1"; cd "$1"
for d in "$2" "$2-x86_64"; do
  if [ -x "$d/files/bin/wine" ]; then echo "$2 is installed already ($1/$d)"; exit 0; fi
done
echo "downloading $2 (about 600 MB)"
curl -fL --retry 3 -# -o "$2-x86_64.tar.gz" "$3/$2/$2-x86_64.tar.gz"
curl -fsSL --retry 3 -o "$2-x86_64.sha512sum" "$3/$2/$2-x86_64.sha512sum"
sha512sum -c "$2-x86_64.sha512sum" || { echo "the download is not the file expected"; exit 1; }
echo "unpacking"
tar -xzf "$2-x86_64.tar.gz"
rm -f "$2-x86_64.tar.gz" "$2-x86_64.sha512sum"
echo "$2 is installed""#;
    // only a real tag reaches the shell
    let tag = if ge_version(tag).is_some() { tag } else { GE };
    Cmd { argv: vec!["bash".into(), "-c".into(), body.into(), "laurel".into(), dest.display().to_string(), tag.into(), GE_RELEASES.into()], env: vec![], cwd: util::home() }
}

/// After an update to a newer GE-Proton: the prefix made with the old one moves to the new one
/// (its folder renamed where Laurel named it after the Proton, its record changed) instead of a new
/// prefix being made. Proton and Wine upgrade a prefix in place on its next start. The old GE-Proton
/// stays installed (Steam games may use it). Returns the prefix to fill again with the runtime's DLLs
/// (xmem's path: the new Wine's first start must not leave Wine's own d3d12 there).
pub fn move_to_ge(l: &mut Laurel, old: &Path, new: &Path) -> Option<PathBuf> {
    let (old_name, new_name) = (old.file_name()?.to_string_lossy().to_string(), new.file_name()?.to_string_lossy().to_string());
    let mut moved: Vec<(PathBuf, PathBuf)> = vec![];
    // the old prefix becomes the new version's: one Laurel already made under that name (a try of the
    // new GE before) is replaced, so no second prefix is left; only folders under prefixes/ are touched
    let dir = prefixes_dir(l);
    let mut rename = |from: PathBuf, to: PathBuf| {
        if !from.is_dir() || !from.starts_with(&dir) || !to.starts_with(&dir) {
            return;
        }
        if to.exists() && std::fs::remove_dir_all(&to).is_err() {
            return;
        }
        if std::fs::rename(&from, &to).is_ok() {
            moved.push((from, to));
        }
    };
    let refill;
    if plain(l) {
        // the default prefix is named after its Proton: prefixes/proton-<name>/pfx
        if l.cfg.nv_prefix.is_empty() {
            rename(prefixes_dir(l).join(format!("proton-{}", slug(&old_name))), prefixes_dir(l).join(format!("proton-{}", slug(&new_name))));
        }
        if !l.cfg.nv_proton.is_empty() {
            l.cfg.nv_proton = new.display().to_string();
        }
        refill = None;
    } else {
        // one made by Laurel for that Wine: prefixes/xmem-<name>
        let from = prefixes_dir(l).join(format!("xmem-{}", slug(&old_name)));
        if Path::new(&l.cfg.prefix) == from {
            let to = prefixes_dir(l).join(format!("xmem-{}", slug(&new_name)));
            rename(from, to.clone());
            if to.is_dir() {
                l.cfg.prefix = to.display().to_string();
            }
        }
        crate::backend::set_conf(l, "PROTON", Some(&new.display().to_string()));
        refill = Some(prefix(l));
    }
    // the record of which Wine made which prefix follows: moved paths, and the old Proton's name
    let fix = |p: &str| moved.iter().find_map(|(f, t)| Path::new(p).strip_prefix(f).ok().map(|rest| t.join(rest).display().to_string())).unwrap_or_else(|| p.to_string());
    let old_map = std::mem::take(&mut l.cfg.prefix_wine);
    for (p, w) in old_map {
        l.cfg.prefix_wine.insert(fix(&p), if w == old_name { new_name.clone() } else { w });
    }
    for b in l.cfg.builds.iter_mut().filter(|b| !b.prefix.is_empty()) {
        b.prefix = fix(&b.prefix);
    }
    if !l.cfg.nv_prefix.is_empty() {
        l.cfg.nv_prefix = fix(&l.cfg.nv_prefix);
    }
    refill
}

/// The Proton for the plain path: the one chosen, else GE-Proton 11-15, else Proton Experimental (proton-cachyos crashed inside
/// NVIDIA's shader compiler in the fork's own runs), else GE-Proton, else any.
pub fn nv_proton(l: &Laurel) -> Option<PathBuf> {
    if !l.cfg.nv_proton.is_empty() {
        return Some(PathBuf::from(&l.cfg.nv_proton));
    }
    let all = crate::backend::protons();
    let pick = |pat: &str| all.iter().find(|p| p.to_string_lossy().contains(pat)).cloned();
    // GE-Proton 11-15 first, on AMD and NVIDIA alike
    if let Some(g) = ge() {
        return Some(g);
    }
    pick("Proton - Experimental").or_else(|| pick("GE-Proton")).or_else(|| all.iter().find(|p| !p.to_string_lossy().contains("cachyos")).cloned()).or_else(|| all.first().cloned())
}

pub fn cachyos(p: &Path) -> bool {
    p.to_string_lossy().to_lowercase().contains("cachyos")
}

fn umu() -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("umu-run").is_file()))
}

fn steam_root() -> PathBuf {
    let h = util::home();
    [h.join(".local/share/Steam"), h.join(".steam/steam")].into_iter().find(|p| p.exists()).unwrap_or_else(|| h.join(".local/share/Steam"))
}

/// MiB a run may use: what is free now, less what is kept for the rest of the PC (as xmem's run.sh
/// caps it: 8 GiB, or `keep_free_mib` for a build that keeps the title's memory in RAM).
fn memory_cap(b: &Build) -> u64 {
    let avail = read("/proc/meminfo").lines().find_map(|l| l.strip_prefix("MemAvailable:").and_then(|v| v.trim().trim_end_matches(" kB").parse::<u64>().ok())).unwrap_or(0) / 1024;
    avail.saturating_sub(keep_free_mib(b).unwrap_or(8192)).max(2048)
}

/// MiB kept free for the rest of the PC, when not xmem's 8 GiB: a renamed fork (larp) keeps the
/// title's 16 GB of console memory in the process's own RAM, which the cap counts (xmem's exe has
/// it in the card driver's pages, which it does not), and past 8 GiB kept free it reaches the cap
/// in play and is killed (larp: 16 GB of RAM and 2 GB of swap after 47 min, a 16.5 GB cap).
pub fn keep_free_mib(b: &Build) -> Option<u64> {
    (b.kind == "repo" && crate::model::switch_prefix(Path::new(&b.source)) != "VICTORY_").then_some(2048)
}

/// The plain path's jobs: shaders, warm and play, the build's own commands under Proton.
pub fn nv_command(l: &Laurel, b: &Build, mode: &str) -> Option<Cmd> {
    let proton = nv_proton(l)?;
    let prefix = prefix_for(l, b);
    let game = l.game();
    let (_, game_exe, _) = model::game_info(&game);
    let exe = l.exe(b);
    let state = l.state_dir(b);
    // the driver's caches in the build's own cache (NVIDIA's, and Mesa's for AMD without xmem)
    let gl = l.cache(b).join("driver/gl");
    let vk = l.cache(b).join("driver/vkd3d");
    for d in [&gl, &vk, &state, &l.cache(b), &l.saves(b)] {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::create_dir_all(prefix.parent().unwrap_or(&prefix));
    let mut env: Vec<(String, String)> = vec![
        // what xmem's run.sh sets for every build (a build's own values come after and win)
        ("VICTORY_BVH_BUILDER".into(), "1".into()),
        ("VICTORY_BVH_IN_PLACE".into(), "1".into()),
        ("VICTORY_GAME_DIR".into(), win(&game)),
        ("VICTORY_CACHE_DIR".into(), win(l.cache(b))),
        ("VICTORY_DATA_DIR".into(), win(l.saves(b))),
        // the fork keeps its settings menu and logs in VICTORY_HOME: per build, beside Laurel's
        ("VICTORY_HOME".into(), win(state.join("home"))),
        // under umu nothing turns NVIDIA's disk cache on: every run compiled everything again;
        // a size of 16 GiB read as 0, so just under 4 GiB
        ("__GL_SHADER_DISK_CACHE".into(), "1".into()),
        ("__GL_SHADER_DISK_CACHE_PATH".into(), gl.display().to_string()),
        ("__GL_SHADER_DISK_CACHE_SIZE".into(), "4294967295".into()),
        ("__GL_SHADER_DISK_CACHE_SKIP_CLEANUP".into(), "1".into()),
        ("VKD3D_SHADER_CACHE_PATH".into(), vk.display().to_string()),
    ];
    env.extend(crate::backend::driver_cache(l, b).into_iter().filter(|(k, _)| k.starts_with("MESA_")));
    let runner: Vec<String> = if umu() {
        env.push(("PROTONPATH".into(), proton.display().to_string()));
        env.push(("WINEPREFIX".into(), prefix.display().to_string()));
        env.push(("GAMEID".into(), "umu-default".into()));
        vec!["umu-run".into()]
    } else {
        // proton keeps its prefix in <compat data>/pfx
        let compat = if prefix.file_name().is_some_and(|n| n == "pfx") { prefix.parent().unwrap().to_path_buf() } else { prefix.clone() };
        env.push(("STEAM_COMPAT_DATA_PATH".into(), compat.display().to_string()));
        env.push(("STEAM_COMPAT_CLIENT_INSTALL_PATH".into(), steam_root().display().to_string()));
        vec![proton.join("proton").display().to_string(), "run".into()]
    };
    // switches: VICTORY_* through `play --set` (play clears others it finds in the environment),
    // the rest (driver, Wine, layer settings) through the environment
    let mut vars = crate::backend::vars(b);
    if crate::backend::book_auto(l, b) {
        vars.push(("VICTORY_PIPELINE_BOOK".into(), "1".into()));
    }
    if fsr_fg_on(b) {
        vars.push(("VICTORY_FIDELITYFX_DIR".into(), win(ffx_dir(l))));
    }
    let (victory, other): (Vec<_>, Vec<_>) = vars.into_iter().partition(|(k, _)| k.starts_with("VICTORY_"));
    env.extend(other);
    let dxc = [("VICTORY_DXC".to_string(), win(dxc_dir(l))), ("VICTORY_DXIL".to_string(), win(dxc_dir(l).join("dxil.dll")))];
    let mut argv = vec!["systemd-run".into(), "--user".into(), "--scope".into(), "--collect".into(), "-q".into(), "-p".into(), format!("MemoryMax={}M", memory_cap(b)), "-p".into(), "MemorySwapMax=2G".into(), "--".into()];
    argv.extend(runner);
    argv.push(exe.display().to_string());
    match mode {
        "shaders" | "warm" => {
            // these fill in the fork's play settings for what is unset (part of the cache key); ours as env
            env.extend(victory.iter().cloned());
            env.extend(dxc.iter().cloned());
            if mode == "shaders" {
                argv.extend(["shaders".into(), win(game.join("shaders.rpf"))]);
            } else {
                argv.push("warm".into());
                if crate::backend::used_list(l, b) {
                    argv.push("--used".into());
                }
            }
        }
        "play" if !has_play(&l.source(b)) => {
            // a build without play (made for xmem): run, as xmem's run.sh starts it, settings as env
            argv.extend(["run".into(), win(game.join(&game_exe)), "--execute".into(), "--console".into(), if b.console == "series-s" { "series-s".into() } else { "series-x".into() }]);
            env.extend(victory);
            env.extend(dxc.iter().cloned());
            if b.display == "borderless" {
                env.push(("VICTORY_FULLSCREEN".into(), "1".into()));
            }
            env.extend(crate::backend::fg_env(l, b));
        }
        "play" => {
            argv.extend(["play".into(), win(game.join(&game_exe)), "--dlss".into(), "off".into(), "--no-framegen-ready".into()]);
            if b.console == "series-s" {
                argv.push("--series-s".into());
            }
            let mut sets: Vec<(String, String)> = victory;
            sets.extend(dxc.iter().cloned());
            if b.display == "borderless" {
                sets.push(("VICTORY_FULLSCREEN".into(), "1".into()));
            }
            for (k, v) in sets {
                argv.push("--set".into());
                argv.push(format!("{k}={v}"));
            }
            env.extend(crate::backend::fg_env(l, b));
        }
        _ => return None,
    }
    // a renamed fork (larp) reads them as LARP_*
    let env = crate::backend::own_env(l, b, env);
    Some(Cmd { argv, env, cwd: state })
}

/// Ends every Wine process of the plain path's prefix, with the chosen Proton's wineserver.
pub fn nv_stop(l: &Laurel) {
    if let Some(p) = nv_proton(l) {
        let _ = Command::new(p.join("files/bin/wineserver")).arg("-k").env("WINEPREFIX", prefix(l)).status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_groups_come_from_where_they_are_read() {
        let src = Path::new("/r");
        assert_eq!(model::group_of(src, Path::new("/r/crates/victory-gpu/src/memory.rs")), "Graphics · memory");
        assert_eq!(model::group_of(src, Path::new("/r/crates/victory-shader/src/emit/mod.rs")), "Shaders · emit");
        assert_eq!(model::group_of(src, Path::new("/r/crates/victory-hle/src/lib.rs")), "System");
        assert_eq!(model::group_of(src, Path::new("/r/apps/victory/src/main.rs")), "App");
    }

    #[test]
    fn paths_under_home_are_short() {
        let h = util::home();
        assert_eq!(util::tilde(h.join("Laurel/xmem")), "~/Laurel/xmem");
        assert_eq!(util::tilde("/opt/x"), "/opt/x");
    }

    #[test]
    fn xmem_parts_turned_off() {
        let mut l = Laurel { home: PathBuf::from("/nonexistent/laurel"), cfg: Default::default() };
        l.cfg.gpu = "amd".into();
        let x = Build { id: "xmem".into(), kind: "xmem".into(), ..Default::default() };
        assert!(xmem_part_pairs(&l, &x).is_empty());
        l.cfg.xmem_off = vec!["radv".into(), "wineserver".into()];
        let p = xmem_part_pairs(&l, &x);
        assert_eq!(p.iter().any(|x| x.starts_with("VK_DRIVER_FILES=")), system_radv().is_some());
        assert!(p.contains(&"VICTORY_WINE_VIEW_TREE=0".to_string()));
        assert!(!p.iter().any(|x| x.starts_with("WINEPREFIX=")));
        l.cfg.xmem_off.push("vkd3d".into());
        assert!(xmem_part_pairs(&l, &x).contains(&format!("WINEPREFIX={}", stock_prefix(&l).display())));
        // with no xmem at all, no part of it is in use
        l.cfg.xmem_off.clear();
        l.cfg.amd_runtime = "proton".into();
        assert!(plain(&l) && !xmem_part(&l, "radv"));
    }

    /// Without xmem, a build made for it (no `play`) starts with `run`, its settings as env.
    #[test]
    fn plain_path_runs_builds_without_play() {
        let dir = std::env::temp_dir().join(format!("laurel-plain-test-{}", std::process::id()));
        let mut l = Laurel { home: dir.clone(), cfg: Default::default() };
        l.cfg.gpu = "amd".into();
        l.cfg.amd_runtime = "proton".into();
        if nv_proton(&l).is_none() {
            return; // no Proton on this machine
        }
        let mut b = Build::default();
        b.id = "x".into();
        b.kind = "repo".into();
        b.source = dir.join("src").display().to_string();
        b.values.insert("VICTORY_TEST".into(), "1".into());
        let c = nv_command(&l, &b, "play").unwrap();
        let i = c.argv.iter().position(|a| a == "run").expect("run");
        assert_eq!(c.argv[i + 2..i + 5], ["--execute", "--console", "series-x"]);
        assert!(!c.argv.iter().any(|a| a == "--set" || a.contains("xmem")));
        assert!(c.env.iter().any(|(k, v)| k == "VICTORY_TEST" && v == "1"));
        assert!(c.env.iter().any(|(k, _)| k == "VICTORY_DXC"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Auto: a build with its own runtime runs on it, unless its patches are xmem's; a build with
    /// `play` sets itself up; a Windows build goes on the default.
    #[test]
    fn each_build_runs_on_what_it_brings() {
        let dir = std::env::temp_dir().join(format!("laurel-kind-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = |d: &Path, patch: &str| {
            std::fs::create_dir_all(d.join("patches")).unwrap();
            for f in ["run.sh", "env.sh", "setup.sh"] {
                std::fs::write(d.join(f), "").unwrap();
            }
            std::fs::write(d.join("patches/mesa.patch"), patch).unwrap();
        };
        runtime(&dir.join("xmem"), "one");
        runtime(&dir.join("same"), "one");
        runtime(&dir.join("own"), "two");
        std::fs::create_dir_all(dir.join("nv/apps/victory/src")).unwrap();
        std::fs::write(dir.join("nv/apps/victory/src/main.rs"), "Play(play::Play)").unwrap();
        std::fs::create_dir_all(dir.join("win")).unwrap();
        let mut l = Laurel { home: dir.clone(), cfg: Default::default() };
        l.cfg.gpu = "amd".into();
        l.cfg.xmem_dir = dir.join("xmem").display().to_string();
        let b = |name: &str, runtime: &str| Build { id: name.into(), kind: "repo".into(), source: dir.join(name).display().to_string(), runtime: runtime.into(), ..Default::default() };
        assert_eq!(kind(&l, &b("same", "")), Kind::Xmem);
        assert_eq!(kind(&l, &b("own", "")), Kind::Own);
        assert_eq!(root(&l, &b("own", "")), dir.join("own"));
        assert_eq!(prefix_for(&l, &b("own", "")), dir.join("own/local/prefix"));
        assert_eq!(kind(&l, &b("nv", "")), Kind::Plain);
        assert_eq!(kind(&l, &b("win", "")), Kind::Xmem);
        assert_eq!(kind(&l, &b("own", "xmem")), Kind::Xmem);
        assert_eq!(kind(&l, &b("win", "own")), Kind::Xmem, "no runtime of its own to run on");
        l.cfg.amd_runtime = "proton".into();
        assert_eq!(kind(&l, &b("win", "")), Kind::Plain);
        assert_eq!(kind(&l, &b("own", "")), Kind::Own, "its own runtime is not the Windows default");
        // an own runtime gets none of xmem's part settings or prefix
        l.cfg.xmem_off = vec!["radv".into(), "vkd3d".into()];
        assert!(xmem_part_pairs(&l, &b("own", "")).is_empty());
        // unless a prefix was chosen for it: then that one, passed to its run.sh
        let mut chosen = b("own", "");
        chosen.prefix = dir.join("prefixes/other").display().to_string();
        assert_eq!(prefix_for(&l, &chosen), dir.join("prefixes/other"));
        assert_eq!(xmem_part_pairs(&l, &chosen), vec![format!("WINEPREFIX={}", chosen.prefix)]);
        // all builds in one prefix: a fork with xmem's vkd3d-proton joins xmem's; one whose
        // vkd3d-proton differs keeps its own
        l.cfg.shared_prefix = true;
        l.cfg.xmem_off.clear();
        assert_eq!(prefix_for(&l, &b("own", "")), dir.join("xmem/local/prefix"));
        std::fs::write(dir.join("own/patches/vkd3d.patch"), "different").unwrap();
        assert_eq!(prefix_for(&l, &b("own", "")), dir.join("own/local/prefix"));
        std::fs::remove_file(dir.join("own/patches/vkd3d.patch")).unwrap();
        l.cfg.shared_prefix = false;
        // its list offers its own and xmem's
        l.cfg.builds = vec![b("own", "")];
        l.cfg.current = "own".into();
        let listed: Vec<PathBuf> = list(&l).into_iter().map(|(_, p)| p).collect();
        assert!(listed.contains(&dir.join("own/local/prefix")) && listed.contains(&dir.join("xmem/local/prefix")), "{listed:?}");
        // only Laurel's own prefixes, not in use, can be deleted (a Proton one with its compat folder)
        assert_eq!(deletable(&l, &dir.join("prefixes/proton-ge/pfx")), Some(dir.join("prefixes/proton-ge")));
        assert_eq!(deletable(&l, &dir.join("xmem/local/prefix")), None);
        assert_eq!(slug("GE-Proton10-34"), "ge-proton10-34");
        assert_eq!(slug("Proton - Experimental"), "proton-experimental");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_the_controller_setting() {
        let dir = std::env::temp_dir().join(format!("laurel-pad-test-{}", std::process::id()));
        let pfx = dir.join("pfx");
        std::fs::create_dir_all(&pfx).unwrap();
        let mut l = Laurel { home: dir.clone(), cfg: Default::default() };
        l.cfg.gpu = "amd".into();
        l.cfg.prefix = pfx.display().to_string();
        l.cfg.builds.push(Build { id: "x".into(), kind: "xmem".into(), ..Default::default() });
        l.cfg.current = "x".into();
        assert_eq!(ps_xinput_on(&l), None);
        std::fs::write(pfx.join("system.reg"), "WINE REGISTRY Version 2\n\n[System\\\\CurrentControlSet\\\\Services\\\\winebus] 1700000000\n#time=1\n\"DisableHidraw\"=dword:00000001\n\n[System\\\\Other] 1\n\"DisableHidraw\"=dword:00000000\n").unwrap();
        assert_eq!(ps_xinput_on(&l), Some(true));
        std::fs::write(pfx.join("system.reg"), "[System\\\\CurrentControlSet\\\\Services\\\\winebus] 1\n\"Enable SDL\"=dword:00000001\n").unwrap();
        assert_eq!(ps_xinput_on(&l), Some(false));
        // as Wine keeps it on disk
        std::fs::write(pfx.join("system.reg"), "[System\\\\ControlSet001\\\\Services\\\\winebus] 1796070165\n#time=1\n\"DisableHidraw\"=dword:00000001\n").unwrap();
        assert_eq!(ps_xinput_on(&l), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// GE-Proton versions: 11-15 and newer have xmem's wineserver change; other names are not GE.
    #[test]
    fn ge_versions() {
        assert_eq!(ge_version("GE-Proton11-15"), Some((11, 15)));
        // the folder GE unpacks to since 11
        assert_eq!(ge_version("GE-Proton11-16-x86_64"), Some((11, 16)));
        assert_eq!(ge_pretty("GE-Proton11-16-x86_64"), "GE-Proton 11-16");
        assert!(ge_ok("GE-Proton11-15") && ge_ok("GE-Proton11-16") && ge_ok("GE-Proton12-1"));
        assert!(!ge_ok("GE-Proton11-9") && !ge_ok("GE-Proton10-30") && !ge_ok("Proton - Experimental") && !ge_ok("GE-Proton11-15-rc"));
        // a tag that is not GE's never reaches the download script
        assert!(ge_command("x; rm -rf ~").argv.contains(&GE.to_string()));
        assert_eq!(ge_pretty("GE-Proton11-20"), "GE-Proton 11-20");
        assert_eq!(ge_pretty("Proton - Experimental"), "Proton - Experimental");
    }

    /// Updating GE on the Proton path: the prefix named after the old one becomes the new one's,
    /// replacing a leftover of the new one, and the record of which Wine made it follows.
    #[test]
    fn ge_update_moves_the_prefix() {
        let home = std::env::temp_dir().join(format!("laurel-ge-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let (old_dir, new_dir) = (home.join("prefixes/proton-ge-proton11-15"), home.join("prefixes/proton-ge-proton11-16"));
        std::fs::create_dir_all(old_dir.join("pfx")).unwrap();
        std::fs::write(old_dir.join("pfx/system.reg"), "old").unwrap();
        std::fs::create_dir_all(new_dir.join("pfx")).unwrap();
        std::fs::write(new_dir.join("pfx/leftover"), "x").unwrap();
        let mut l = Laurel { home: home.clone(), cfg: Default::default() };
        l.cfg.gpu = "nvidia".into();
        l.cfg.nv_proton = "/c/GE-Proton11-15".into();
        l.cfg.prefix_wine.insert(old_dir.join("pfx").display().to_string(), "GE-Proton11-15".into());
        let refill = move_to_ge(&mut l, Path::new("/c/GE-Proton11-15"), Path::new("/c/GE-Proton11-16"));
        assert!(refill.is_none() && !old_dir.exists());
        assert_eq!(std::fs::read_to_string(new_dir.join("pfx/system.reg")).unwrap(), "old");
        assert!(!new_dir.join("pfx/leftover").exists());
        assert_eq!(l.cfg.nv_proton, "/c/GE-Proton11-16");
        assert_eq!(l.cfg.prefix_wine.get(&new_dir.join("pfx").display().to_string()).map(String::as_str), Some("GE-Proton11-16"));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Every build is shown on either card, whatever its name; only xmem's own is hidden on NVIDIA.
    #[test]
    fn only_xmem_is_hidden_and_only_on_nvidia() {
        let mut l = Laurel { home: PathBuf::from("/nonexistent"), cfg: Default::default() };
        let x = Build { id: "xmem".into(), kind: "xmem".into(), ..Default::default() };
        let nv = Build { id: "nv".into(), kind: "repo".into(), source: "/home/nvidia/VIctory-NVIDIA".into(), ..Default::default() };
        let amd = Build { id: "amd".into(), kind: "repo".into(), source: "/x/victory-amd".into(), ..Default::default() };
        l.cfg.gpu = "amd".into();
        assert!(fits(&l, &x) && fits(&l, &nv) && fits(&l, &amd));
        l.cfg.gpu = "nvidia".into();
        assert!(!fits(&l, &x) && fits(&l, &nv) && fits(&l, &amd));
    }

    /// The mod menu's helper: a valid script on both paths, entering the game's namespace on xmem's.
    #[test]
    fn mod_menu_helper() {
        let dir = std::env::temp_dir().join(format!("laurel-zrox-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("mods/zrox")).unwrap();
        std::fs::write(dir.join("mods/zrox/Z-ROX.exe"), b"MZ").unwrap();
        let mut l = Laurel { home: dir.clone(), cfg: Default::default() };
        l.cfg.gpu = "amd".into();
        let b = Build { id: "x".into(), kind: "xmem".into(), ..Default::default() };
        l.cfg.builds.push(b.clone());
        assert!(zrox_command(&l, &b).is_none(), "off");
        l.cfg.zrox = true;
        let check = |c: &Cmd| {
            let ok = Command::new("bash").args(["-n", "-c", &c.argv[2]]).status().unwrap().success();
            assert!(ok, "{}", c.argv[2]);
        };
        let c = zrox_command(&l, &b).unwrap();
        check(&c);
        assert!(c.argv[2].contains("nsenter -t \"$target\" -U -m -n --preserve-credentials -S 0 -G 0"));
        l.cfg.amd_runtime = "proton".into();
        if let Some(c) = zrox_command(&l, &b) {
            check(&c);
            assert!(c.argv[2].contains("runinprefix") || c.env.iter().any(|(k, v)| k == "PROTON_VERB" && v == "runinprefix"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FSR frame generation: offered where the build's code has its switch (not on the NVIDIA fork),
    /// and then its switch and AMD's folder go to the launch.
    #[test]
    fn fsr_frame_generation() {
        let dir = std::env::temp_dir().join(format!("laurel-ffx-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("fork/apps/victory/src")).unwrap();
        std::fs::write(dir.join("fork/apps/victory/src/main.rs"), "Play(play::Play)").unwrap();
        let mut l = Laurel { home: dir.clone(), cfg: Default::default() };
        l.cfg.gpu = "amd".into();
        let mut cat = std::collections::BTreeMap::new();
        let amd = Build { id: "a".into(), kind: "repo".into(), source: dir.join("amd").display().to_string(), ..Default::default() };
        assert_eq!(fsr_fg_switch(&l, &amd, &cat), None);
        cat.insert("VICTORY_FIDELITYFX_FRAMEGEN".to_string(), Default::default());
        assert_eq!(fsr_fg_switch(&l, &amd, &cat), Some("VICTORY_FIDELITYFX_FRAMEGEN"));
        let fork = Build { id: "f".into(), kind: "repo".into(), source: dir.join("fork").display().to_string(), ..Default::default() };
        assert_eq!(fsr_fg_switch(&l, &fork, &cat), None, "needs DLSS there");
        let mut on = amd.clone();
        on.values.insert("VICTORY_FIDELITYFX_FRAMEGEN".into(), "1".into());
        assert!(fsr_fg_on(&on) && !fsr_fg_on(&amd));
        l.cfg.builds.push(on.clone());
        let pairs = crate::backend::pairs_for_test(&l, &on);
        assert!(pairs.iter().any(|p| p == "VICTORY_FIDELITYFX_FRAMEGEN=1"));
        assert!(pairs.iter().any(|p| p.starts_with("VICTORY_FIDELITYFX_DIR=") && p.contains("fidelityfx")));
        assert!(Command::new("bash").args(["-n", "-c", &ffx_command(&l).argv[2]]).status().unwrap().success());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The download itself, against AMD's files (LAUREL_NET_TEST=1: it fetches about 85 MB).
    #[test]
    fn ffx_download() {
        if std::env::var_os("LAUREL_NET_TEST").is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("laurel-ffx-net-{}", std::process::id()));
        let l = Laurel { home: dir.clone(), cfg: Default::default() };
        let c = ffx_command(&l);
        assert!(Command::new(&c.argv[0]).args(&c.argv[1..]).status().unwrap().success());
        assert!(ffx_ready(&l));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A patch without git's header, applied where core.fileMode is off (a repo cloned under
    /// ntfs-3g), comes out 644: apply_patch makes the repo's executables executable again.
    #[test]
    fn patched_scripts_stay_executable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("laurel-exec-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap().status.success());
        git(&["init", "-q"]);
        let script = dir.join("setup.sh");
        std::fs::write(&script, "#!/bin/sh\necho a\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        git(&["add", "setup.sh"]);
        git(&["commit", "-qm", "one"]);
        git(&["config", "core.fileMode", "false"]);
        let patch = dir.join("fix.patch");
        std::fs::write(&patch, "--- a/setup.sh\n+++ b/setup.sh\n@@ -1,2 +1,2 @@\n #!/bin/sh\n-echo a\n+echo b\n").unwrap();
        let o = Command::new("bash").args(["-c", &format!("set -e\n{APPLY_PATCH}\napply_patch \"$1\""), "t", patch.to_str().unwrap()]).current_dir(&dir).env("PATH", "/usr/bin:/bin").output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        assert_eq!(std::fs::read_to_string(&script).unwrap(), "#!/bin/sh\necho b\n");
        assert_ne!(std::fs::metadata(&script).unwrap().permissions().mode() & 0o111, 0, "setup.sh lost its execute bit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A PR tested on a build: read from a number or a link; applied; removed once merged (its
    /// change in the repo's history); one that no longer applies is skipped, not an error.
    #[test]
    fn pull_request_patches() {
        let l = Laurel { home: PathBuf::from("/nonexistent"), cfg: Default::default() };
        assert_eq!(pr_ref(&l, "xmem", "#63"), Some(("lobomfz".into(), "VIctory-xmem".into(), 63)));
        assert_eq!(pr_ref(&l, "xmem", "https://github.com/someone/fork/pull/7/files"), Some(("someone".into(), "fork".into(), 7)));
        assert_eq!(pr_ref(&l, "xmem", "hello"), None);

        let dir = std::env::temp_dir().join(format!("laurel-pr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap().status.success());
        git(&["init", "-q"]);
        std::fs::write(dir.join("a"), "1\n").unwrap();
        git(&["add", "a"]);
        git(&["commit", "-qm", "one"]);
        let pr = dir.join("pr-5.patch");
        std::fs::write(&pr, "Laurel-PR: o/r#5\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-1\n+2\n").unwrap();
        let other = dir.join("pr-6.patch");
        std::fs::write(&other, "Laurel-PR: o/r#6\n--- a/zzz\n+++ b/zzz\n@@ -1 +1 @@\n-x\n+y\n").unwrap();
        let apply = |p: &Path| {
            let o = Command::new("bash").args(["-c", &format!("{APPLY_PATCH}\napply_patch \"$1\""), "t", p.to_str().unwrap()]).current_dir(&dir).env("PATH", "/usr/bin:/bin").output().unwrap();
            (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string())
        };
        assert!(apply(&pr).0);
        assert_eq!(std::fs::read_to_string(dir.join("a")).unwrap(), "2\n");
        // skipped, not an error (no network here for "merged?": it is not removed)
        let (ok, out) = apply(&other);
        assert!(ok && out.contains("skipped"), "{out}");
        assert!(other.exists());
        // merged upstream: the change is in the history now; the patch goes away
        git(&["commit", "-qam", "PR 5"]);
        let (ok, out) = apply(&pr);
        assert!(ok && out.contains("removed"), "{out}");
        assert!(!pr.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Moving Laurel's folder: everything goes where names with ':' can be; on NTFS (LAUREL_NTFS_TEST
    /// = a folder on such a drive) the prefixes stay, linked. Either way the old path is a link.
    #[test]
    fn moving_the_folder() {
        if Command::new("sh").args(["-c", "command -v rsync"]).output().map(|o| !o.status.success()).unwrap_or(true) {
            eprintln!("skipped: no rsync here (the move says so and stops)");
            return;
        }
        let base = std::env::temp_dir().join(format!("laurel-move-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let make = |home: &Path| {
            std::fs::create_dir_all(home.join("prefixes/p/dosdevices")).unwrap();
            std::fs::write(home.join("prefixes/p/system.reg"), "reg").unwrap();
            std::os::unix::fs::symlink("../drive_c", home.join("prefixes/p/dosdevices/c:")).unwrap();
            std::fs::create_dir_all(home.join("cache")).unwrap();
            std::fs::write(home.join("cache/a"), "cached").unwrap();
        };
        let run = |home: &Path, to: &Path, keep: &Path| {
            let l = Laurel { home: home.to_path_buf(), cfg: Default::default() };
            let mut c = move_command(&l, to);
            c.argv[6] = keep.display().to_string();
            let o = Command::new(&c.argv[0]).args(&c.argv[1..]).output().unwrap();
            (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string())
        };
        // to a Linux folder: all of it
        let (home, to, keep) = (base.join("Laurel"), base.join("new"), base.join("keep"));
        make(&home);
        let (ok, out) = run(&home, &to, &keep);
        assert!(ok, "{out}");
        assert!(home.is_symlink() && std::fs::read_to_string(home.join("cache/a")).unwrap() == "cached");
        assert!(to.join("prefixes/p/dosdevices/c:").is_symlink() && !to.join("prefixes/p").is_symlink());
        // not empty: refused
        let other = base.join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("x"), "").unwrap();
        assert!(!run(&home, &other, &keep).0);
        // to NTFS: the prefix stays, linked
        if let Some(ntfs) = std::env::var_os("LAUREL_NTFS_TEST").map(PathBuf::from) {
            let home2 = base.join("Laurel2");
            make(&home2);
            let to2 = ntfs.join(format!("laurel-move-test-{}", std::process::id()));
            let (ok, out) = run(&home2, &to2, &keep);
            assert!(ok, "{out}");
            assert!(out.contains("prefix kept"), "{out}");
            assert!(to2.join("prefixes/p").is_symlink());
            assert!(home2.join("prefixes/p/dosdevices/c:").is_symlink(), "reached through the links");
            assert_eq!(std::fs::read_to_string(home2.join("cache/a")).unwrap(), "cached");
            let _ = std::fs::remove_dir_all(&to2);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A runtime source's patch recorded with short object ids (before xmem's env.sh 16b8452) is
    /// written again with full ones when it is exactly the changes there; an edit of someone's
    /// beyond it is left (setup.sh then stops, as it means to).
    #[test]
    fn old_patch_recordings() {
        let root = std::env::temp_dir().join(format!("laurel-um-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let d = root.join("deps/mesa");
        std::fs::create_dir_all(&d).unwrap();
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(&d).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
        git(&["init", "-q"]);
        std::fs::write(d.join("a"), "1\n").unwrap();
        git(&["add", "a"]);
        git(&["commit", "-qm", "one"]);
        std::fs::write(d.join("a"), "2\n").unwrap();
        // as the older setup.sh recorded it
        std::fs::write(d.join(".git/um-patch"), git(&["diff", "HEAD"]).stdout).unwrap();
        let run = || Command::new("bash").args(["-c", &format!("set -e\n{MIGRATE_UM_PATCH}")]).current_dir(&root).output().unwrap();
        assert!(run().status.success());
        let full = String::from_utf8_lossy(&git(&["diff", "--full-index", "HEAD"]).stdout).to_string();
        assert_eq!(std::fs::read_to_string(d.join(".git/um-patch")).unwrap(), full);
        // someone's edit beyond the patch: the recording stays as it was
        std::fs::write(d.join(".git/um-patch"), git(&["diff", "HEAD"]).stdout).unwrap();
        let before = std::fs::read_to_string(d.join(".git/um-patch")).unwrap();
        std::fs::write(d.join("a"), "3\n").unwrap();
        assert!(run().status.success());
        assert_eq!(std::fs::read_to_string(d.join(".git/um-patch")).unwrap(), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A PR switched off that is in the repo now (merged) is removed by an update; one that is not
    /// stays, as does a patch of Laurel's own.
    #[test]
    fn merged_prs_switched_off_go() {
        let dir = std::env::temp_dir().join(format!("laurel-offpr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&repo).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap().status.success());
        git(&["init", "-q"]);
        std::fs::write(repo.join("a"), "2\n").unwrap();
        std::fs::write(repo.join("b"), "1\n").unwrap();
        git(&["add", "a", "b"]);
        git(&["commit", "-qm", "the PR's change is in"]);
        // merged: a 1 → 2 is in the repo; open: b 1 → 3 is not (no Laurel-PR line, so no network)
        let merged = dir.join("pr-1.patch");
        std::fs::write(&merged, "--- a/a\n+++ b/a\n@@ -1 +1 @@\n-1\n+2\n").unwrap();
        let open = dir.join("pr-2.patch");
        std::fs::write(&open, "--- a/b\n+++ b/b\n@@ -1 +1 @@\n-1\n+3\n").unwrap();
        let out = Command::new("bash")
            .args(["-c", &format!("{APPLY_PATCH}\ndrop_merged_off")])
            .env("LAUREL_OFF_PRS", format!("{}\n{}", merged.display(), open.display()))
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(!merged.exists() && open.exists(), "{}", String::from_utf8_lossy(&out.stdout));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Z-ROX's version is read from its exe (shown, and said on an update).
    #[test]
    fn zrox_version_read() {
        let home = std::env::temp_dir().join(format!("laurel-zrox-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let l = Laurel { home: home.clone(), cfg: Default::default() };
        std::fs::create_dir_all(home.join("mods/zrox")).unwrap();
        std::fs::write(zrox_exe(&l), b"MZ\0\0junk\0Z-ROX 0.2.7 running\0more").unwrap();
        assert_eq!(zrox_version(&l).as_deref(), Some("0.2.7"));
        // the user's own copy, when there is one
        let real = Laurel { home: crate::util::home().join("Laurel"), cfg: Default::default() };
        if zrox_exe(&real).exists() {
            assert!(zrox_version(&real).is_some());
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    /// An exe built elsewhere: run on the default runtime, never built, updated or patched by Laurel.
    #[test]
    fn own_exe_build() {
        let home = std::env::temp_dir().join(format!("laurel-ownexe-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let mut l = Laurel { home: home.clone(), cfg: Default::default() };
        l.cfg.gpu = "amd".into();
        let b = Build { id: "darner".into(), name: "darner".into(), kind: "exe".into(), source: "/somewhere/target/release".into(), exe: "/somewhere/target/release/victory.exe".into(), ..Default::default() };
        l.cfg.builds.push(b.clone());
        assert_eq!(auto(&l, &b).0, Kind::Xmem);
        assert_eq!(l.exe(&b), PathBuf::from("/somewhere/target/release/victory.exe"));
        assert!(crate::backend::command(&l, &b, "build").is_none());
        // no source here: nothing to patch or key
        assert!(build_key(&l, &b).is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A build kept per patch set: turning a patch off and on again puts back the build made with
    /// it, without building.
    #[test]
    fn builds_kept_per_patch_set() {
        let dir = std::env::temp_dir().join(format!("laurel-exes-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&repo).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap().status.success());
        git(&["init", "-q"]);
        std::fs::write(repo.join("a"), "1\n").unwrap();
        git(&["add", "a"]);
        git(&["commit", "-qm", "one"]);
        let mut l = Laurel { home: dir.clone(), cfg: Default::default() };
        let exe = dir.join("game.exe");
        let b = Build { id: "b".into(), kind: "repo".into(), source: repo.display().to_string(), exe: exe.display().to_string(), ..Default::default() };
        l.cfg.builds.push(b.clone());
        std::fs::create_dir_all(dir.join("patches/b")).unwrap();
        std::fs::write(dir.join("patches/b/pr-5.patch"), "Laurel-PR: o/r#5\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-1\n+2\n").unwrap();
        // the build without the PR, kept
        std::fs::write(&exe, "built without").unwrap();
        forget_patch_states();
        keep_exe(&l, &b);
        // the PR on, built, kept
        git(&["apply", dir.join("patches/b/pr-5.patch").to_str().unwrap()]);
        forget_patch_states();
        std::fs::write(&exe, "built with").unwrap();
        keep_exe(&l, &b);
        // the PR off: the build without it comes back
        git(&["apply", "-R", dir.join("patches/b/pr-5.patch").to_str().unwrap()]);
        forget_patch_states();
        assert!(restore_exe(&l, &b));
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "built without");
        // and on again: the one with it
        git(&["apply", dir.join("patches/b/pr-5.patch").to_str().unwrap()]);
        forget_patch_states();
        assert!(restore_exe(&l, &b));
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "built with");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A patch turned on is applied, turned off is taken back, and the rest of the repo is left alone.
    #[test]
    fn patches_apply_and_come_back() {
        let dir = std::env::temp_dir().join(format!("laurel-patch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("xmem");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap().status.success());
        git(&["init", "-q"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        std::fs::write(repo.join("mine.txt"), "untouched\n").unwrap();
        git(&["add", "a.txt"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "a"]);
        std::fs::create_dir_all(dir.join("patches/xmem")).unwrap();
        std::fs::write(dir.join("patches/xmem/two.patch"), "--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-one\n+two\n").unwrap();
        let mut l = Laurel { home: dir.clone(), cfg: Default::default() };
        l.cfg.xmem_dir = repo.display().to_string();
        let run = |l: &Laurel| {
            let c = patches_command(l, "xmem").unwrap();
            assert!(Command::new(&c.argv[0]).args(&c.argv[1..]).current_dir(&c.cwd).status().unwrap().success());
            // as a job's end does
            forget_patch_states();
        };
        assert_eq!(patches(&l, "xmem")[0].state, "not applied");
        run(&l);
        assert_eq!(read(repo.join("a.txt")), "two\n");
        assert_eq!(patches(&l, "xmem")[0].state, "applied");
        l.cfg.patches_off.push("xmem/two.patch".into());
        assert_eq!(enabled_patches(&l, "xmem").len(), 0);
        run(&l);
        assert_eq!(read(repo.join("a.txt")), "one\n");
        assert_eq!(read(repo.join("mine.txt")), "untouched\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
