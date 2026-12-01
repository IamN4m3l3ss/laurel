//! What runs a build, piece by piece: the graphics card (which decides the launch path), the Wine
//! prefix, patches, and the NVIDIA path.
//!
//! AMD: every build goes through xmem's run.sh (its patched RADV, vkd3d-proton, Wine).
//! NVIDIA: xmem is AMD-only (its RADV, its power and RADV settings, AMD's FSR 4 driver part), so NVIDIA
//! builds run on a plain Proton through umu-run (else `proton run`), with the fork's own `play`.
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

/// Whether a build belongs to the card Laurel runs for (the xmem build is AMD's runtime itself).
pub fn fits(l: &Laurel, b: &Build) -> bool {
    let nv = b.kind == "repo" && model::is_nvidia(&l.source(b));
    if nvidia(l) { nv } else { !nv }
}

// ---------------------------------------------------------------------------------- prefixes
fn is_prefix(p: &Path) -> bool {
    p.join("system.reg").exists()
}

/// Where a new prefix of Laurel's is made.
pub fn prefixes_dir(l: &Laurel) -> PathBuf {
    l.home.join("prefixes")
}

/// NVIDIA's default prefix: proton keeps a prefix in <compat data>/pfx, so this works for both
/// umu-run (WINEPREFIX) and `proton run` (STEAM_COMPAT_DATA_PATH).
fn nvidia_default(l: &Laurel) -> PathBuf {
    prefixes_dir(l).join("nvidia/pfx")
}

/// The prefix builds run in.
pub fn prefix(l: &Laurel) -> PathBuf {
    if nvidia(l) {
        if l.cfg.nv_prefix.is_empty() { nvidia_default(l) } else { PathBuf::from(&l.cfg.nv_prefix) }
    } else if l.cfg.prefix.is_empty() {
        l.xmem().join("local/prefix")
    } else {
        PathBuf::from(&l.cfg.prefix)
    }
}

/// Prefixes on this PC to choose from: Laurel's, xmem's, and where Wine prefixes usually are.
/// (label, path); the current one is always listed.
pub fn list(l: &Laurel) -> Vec<(String, PathBuf)> {
    let h = util::home();
    let mut cands: Vec<(String, PathBuf)> = vec![];
    if nvidia(l) {
        cands.push(("Laurel's NVIDIA prefix".into(), nvidia_default(l)));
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

/// Whether the prefix can run a build: on AMD it needs xmem's DLLs (vkd3d-proton's d3d12); on
/// NVIDIA Proton makes and fills it at the first start.
pub fn prefix_ready(l: &Laurel) -> bool {
    let p = prefix(l);
    if nvidia(l) {
        return true;
    }
    is_prefix(&p) && p.join("drive_c/windows/system32/d3d12.dll").exists()
}

/// A job that makes (or fills) an AMD prefix with xmem's Wine and DLLs, as xmem's setup.sh does.
pub fn prefix_command(l: &Laurel, path: &Path) -> Cmd {
    let body = r#"set -e
source "$1/env.sh"
export WINEPREFIX="$2"
mkdir -p "$WINEPREFIX"
if [ ! -f "$WINEPREFIX/system.reg" ]; then
  echo "creating the prefix $WINEPREFIX"
  WINEDLLOVERRIDES='mscoree,mshtml=d;winemenubuilder.exe=d' WINESERVER="$WINESERVER_BIN" "$WINE_BIN" wineboot -u
  "$WINESERVER_BIN" -w
fi
sys="$WINEPREFIX/drive_c/windows/system32"
mkdir -p "$sys"
d="$1/deps"
cp "$d/vkd3d/build/libs/d3d12/d3d12.dll" "$d/vkd3d/build/libs/d3d12core/d3d12core.dll" "$d/dxgi.dll" "$d/d3dcompiler_47.dll" "$sys/"
if [ -d "$d/fsr4/system32" ]; then cp "$d/fsr4/system32"/*.dll "$sys/"; fi
echo "prefix ready""#;
    Cmd {
        argv: vec!["bash".into(), "-c".into(), body.into(), "laurel".into(), l.xmem().display().to_string(), path.display().to_string()],
        env: vec![],
        cwd: l.xmem(),
    }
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

pub fn patches(l: &Laurel, target: &str) -> Vec<Patch> {
    let dir = patch_dir(l, target);
    let repo = patch_repo(l, target);
    let mut names: Vec<String> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".patch")).collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let p = dir.join(&name);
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
            Patch { on: patch_on(l, target, &name), name, state }
        })
        .collect()
}

/// The patches of a target that are on, as paths (for xmem's update, which starts from a clean tree).
pub fn enabled_patches(l: &Laurel, target: &str) -> Vec<String> {
    patches(l, target).into_iter().filter(|p| p.on).map(|p| patch_dir(l, target).join(p.name).display().to_string()).collect()
}

/// A job that brings a repo in line with its patches: each one on and not applied is applied, each one
/// off and applied is taken back. Nothing else in the repo is touched (no reset), so work in it stays.
pub fn patches_command(l: &Laurel, target: &str) -> Option<Cmd> {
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
    let body = r#"set -e
for p in "$@"; do
  case "$p" in
    +*) echo "applying $(basename "${p#+}")"; git apply "${p#+}" ;;
    -*) echo "taking back $(basename "${p#-}")"; git apply -R "${p#-}" ;;
  esac
done
echo "patches in place""#;
    let mut argv = vec!["bash".into(), "-c".into(), body.into(), "laurel".into()];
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

/// The Proton for NVIDIA: the one chosen, else Proton Experimental (proton-cachyos crashed inside
/// NVIDIA's shader compiler in the fork's own runs), else GE-Proton, else any.
pub fn nv_proton(l: &Laurel) -> Option<PathBuf> {
    if !l.cfg.nv_proton.is_empty() {
        return Some(PathBuf::from(&l.cfg.nv_proton));
    }
    let all = crate::backend::protons();
    let pick = |pat: &str| all.iter().find(|p| p.to_string_lossy().contains(pat)).cloned();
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

/// MiB a run may use: what is free now, less 8 GiB for the rest of the PC (as xmem's run.sh caps it).
fn memory_cap() -> u64 {
    let avail = read("/proc/meminfo").lines().find_map(|l| l.strip_prefix("MemAvailable:").and_then(|v| v.trim().trim_end_matches(" kB").parse::<u64>().ok())).unwrap_or(0) / 1024;
    avail.saturating_sub(8192).max(2048)
}

/// The NVIDIA path's jobs: shaders, warm and play, the fork's own commands under Proton.
pub fn nv_command(l: &Laurel, b: &Build, mode: &str) -> Option<Cmd> {
    let proton = nv_proton(l)?;
    let prefix = prefix(l);
    let game = l.game();
    let (_, game_exe, _) = model::game_info(&game);
    let exe = l.exe(b);
    let state = l.state_dir(b);
    let gl = l.home.join("cache/nvidia/gl");
    let vk = l.home.join("cache/nvidia/vkd3d");
    for d in [&gl, &vk, &state, &l.cache(b), &l.saves(b)] {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::create_dir_all(prefix.parent().unwrap_or(&prefix));
    let mut env: Vec<(String, String)> = vec![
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
    let vars = crate::backend::vars(b);
    let (victory, other): (Vec<_>, Vec<_>) = vars.into_iter().partition(|(k, _)| k.starts_with("VICTORY_"));
    env.extend(other);
    let dxc = [("VICTORY_DXC".to_string(), win(dxc_dir(l))), ("VICTORY_DXIL".to_string(), win(dxc_dir(l).join("dxil.dll")))];
    let mut argv = vec!["systemd-run".into(), "--user".into(), "--scope".into(), "--collect".into(), "-q".into(), "-p".into(), format!("MemoryMax={}M", memory_cap()), "-p".into(), "MemorySwapMax=2G".into(), "--".into()];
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
                argv.extend(["warm".into(), "--used".into()]);
            }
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
    Some(Cmd { argv, env, cwd: state })
}

/// Ends every Wine process of the NVIDIA prefix, with the chosen Proton's wineserver.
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
