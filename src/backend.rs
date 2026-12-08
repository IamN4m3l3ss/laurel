//! Running builds on the xmem runtime: commands for each job, readiness, launching and stopping
//! the game, frame lines and sessions.
//!
//! Every build runs through the runtime's run.sh (its patched RADV, vkd3d-proton, Wine and patched
//! wineserver). run.sh takes another victory.exe through EXE=, and VAR=value arguments after the mode
//! override its own settings: every build gets Laurel's saves folder and a cache of its own, both outside xmem.
use crate::model::{self, Build, Laurel, XMEM_URL};
use crate::runtime;
use crate::util::{self, read, win};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

pub struct Cmd {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
}

// ------------------------------------------------------------------------------ build state
pub fn meta(l: &Laurel, b: &Build) -> Value {
    serde_json::from_str(&read(l.state_dir(b).join("meta.json"))).unwrap_or(json!({}))
}

pub fn set_meta(l: &Laurel, b: &Build, kv: &[(&str, Value)]) {
    let mut m = meta(l, b);
    for (k, v) in kv {
        m[*k] = v.clone();
    }
    let _ = std::fs::create_dir_all(l.state_dir(b));
    let _ = std::fs::write(l.state_dir(b).join("meta.json"), serde_json::to_string_pretty(&m).unwrap_or_default());
}

static HASHES: Mutex<Option<HashMap<(PathBuf, u64, u64), String>>> = Mutex::new(None);

pub fn exe_hash(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    let key = (p.to_path_buf(), m.len(), util::mtime(p) as u64);
    let mut g = HASHES.lock().unwrap();
    let cache = g.get_or_insert_with(HashMap::new);
    if let Some(h) = cache.get(&key) {
        return Some(h.clone());
    }
    let mut hasher = Sha256::new();
    let mut f = std::fs::File::open(p).ok()?;
    std::io::copy(&mut f, &mut hasher).ok()?;
    let h: String = hasher.finalize().iter().map(|x| format!("{x:02x}")).collect();
    cache.insert(key, h.clone());
    Some(h)
}

pub fn shaders_ready(l: &Laurel, b: &Build) -> bool {
    let Some(h) = exe_hash(&l.exe(b)) else { return false };
    meta(l, b)["shaders_for"].as_str() == Some(h.as_str())
}

pub fn native_dir(l: &Laurel, b: &Build) -> Option<PathBuf> {
    let p = l.cache(b).join("pipelines");
    std::fs::read_dir(&p)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|d| d.is_dir() && d.file_name().is_some_and(|n| n.to_string_lossy().starts_with("native-")))
        .max_by(|a, b| util::mtime(a).partial_cmp(&util::mtime(b)).unwrap())
}

/// The native pipelines folder this build made: its name holds a fingerprint of the build's translator
/// and the driver, so a build (and driver) has its own (in the build's cache).
fn own_native_dir(l: &Laurel, b: &Build) -> Option<PathBuf> {
    if let Some(name) = meta(l, b)["native_dir"].as_str() {
        let d = l.cache(b).join("pipelines").join(name);
        if d.is_dir() {
            return Some(d);
        }
    }
    // its own cache (not the shared one of earlier versions) holds only its own: the newest there,
    // also when the game made them (at its start) rather than a warm
    if l.shared_cache().is_none() { native_dir(l, b) } else { None }
}

/// The build has a list of the pipelines its runs used (warm --used makes those): a cache that
/// has only the book (recorded pipelines) gets all of it made instead, or nothing would be.
pub fn used_list(l: &Laurel, b: &Build) -> bool {
    std::fs::metadata(l.cache(b).join("pipelines/early-pipelines.txt")).is_ok_and(|m| m.len() > 0)
}

/// Record pipelines on Auto (not set): recorded until the build has a book and pipelines made
/// ahead from it (its first runs), then not (recording slows loading).
pub fn book_auto(l: &Laurel, b: &Build) -> bool {
    if b.values.contains_key("VICTORY_PIPELINE_BOOK") {
        return false;
    }
    // a renamed fork (larp) keeps its own pipeline list and has no book to switch on
    if b.kind == "repo" && model::switch_prefix(&l.source(b)) != "VICTORY_" {
        return false;
    }
    let (_, made, book) = pipelines(l, b);
    book == 0 || made == 0
}

/// (pipelines known, made ahead, book bytes). Made ahead counts only the build's own folder: a new
/// build is not credited with another's.
pub fn pipelines(l: &Laurel, b: &Build) -> (u64, u64, u64) {
    let m = meta(l, b);
    let book = std::fs::metadata(l.cache(b).join("pipelines/known-pipelines.bin")).map(|m| m.len()).unwrap_or(0);
    let counted = m["native_dir"].as_str().is_some_and(|k| k.starts_with("done:") && warm_done(l, b).is_some());
    let made = if counted || own_native_dir(l, b).is_some() { m["pipelines_on_disk"].as_u64().unwrap_or(0) } else { 0 };
    (m["pipelines_known"].as_u64().unwrap_or(0), made, book)
}

/// Builds that leave the pipelines they make to the driver's cache (no native-* folder) list them
/// in pipelines/warm-done.txt as "<fingerprint>/<how> <key>": those made for the current translator
/// and driver (the fingerprint of the newest line). (fingerprint, how many)
fn warm_done(l: &Laurel, b: &Build) -> Option<(String, u64)> {
    let text = read(l.cache(b).join("pipelines/warm-done.txt"));
    let fp = |line: &str| line.split_whitespace().next().map(|f| f.split('/').next().unwrap_or(f).to_string());
    let current = text.lines().rev().find_map(fp)?;
    let n = text.lines().filter(|line| fp(line).as_deref() == Some(current.as_str())).count() as u64;
    Some((current, n))
}

/// Counts the build's own folder; `just_ran`: the build has just made pipelines, so the newest folder
/// is its own (how a build's folder is first found).
pub fn count_native(l: &Laurel, b: &Build, just_ran: bool) {
    // the build as it is now: its exe's time (a build, or a kept one put back, is newer than the runs)
    let exe_t = util::mtime(l.exe(b));
    let counted_at = || ("pipelines_counted_at", json!(util::now()));
    if l.shared_cache().is_none() && exe_t > 0.0 {
        // the folder the last run of this build used, as its log names it; else the folder the game
        // last added to, when that was after the build. The fingerprint in a folder's name changes
        // with the translator and the driver, so a new build often starts a new one: the folder once
        // remembered is not taken on trust (it kept an old build's 94k counted for new ones).
        let pipes = l.cache(b).join("pipelines");
        // 1. the folder recorded for this very build (its source and patches: one put back too)
        let recorded = runtime::build_key(l, b).and_then(|k| meta(l, b)["native_for"][&k].as_str().map(|n| pipes.join(n))).filter(|d| d.is_dir());
        // 2. the folder written to since the build was made (a warm or a run writes only its own)
        let written = || newest_written(&pipes).filter(|(_, t)| *t >= exe_t).map(|(d, _)| d);
        // 3. the one its last run's log names
        // (named in a "missed" line; else, when it loaded pipelines it had and there is one folder, that one)
        let logged = || {
            let text = newest_log(l, b).filter(|(_, t)| *t >= exe_t).map(|(p, _)| read(&p))?;
            let folders = native_folders(&pipes);
            native_named(&text).map(|n| pipes.join(n)).filter(|d| d.is_dir()).or_else(|| (text.contains("native pipelines restored") && folders.len() == 1).then(|| folders[0].clone()))
        };
        let active = recorded.or_else(written).or_else(logged);
        match active {
            Some(d) => record_native(l, b, &d),
            // built since the last run or warm: which folder it uses is known at its next start
            None if std::fs::read_dir(l.cache(b).join("pipelines")).is_ok_and(|mut r| r.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().starts_with("native-")))) => {
                set_meta(l, b, &[("pipelines_on_disk", json!(0)), ("native_dir", Value::Null), ("pipelines_new_build", json!(true)), counted_at()]);
            }
            None => {}
        }
        if active_known(l, b) || meta(l, b)["pipelines_new_build"].as_bool() == Some(true) {
            return;
        }
    }
    let dir = own_native_dir(l, b).or_else(|| if just_ran { native_dir(l, b) } else { None });
    // no folder of its own: what its warm-done list says it made (in the driver's cache)
    if dir.is_none() && l.shared_cache().is_none() {
        if let Some((fp, n)) = warm_done(l, b) {
            set_meta(l, b, &[("pipelines_on_disk", json!(n)), ("native_dir", json!(format!("done:{fp}")))]);
            return;
        }
    }
    let Some(d) = dir else {
        // a folder named that is not in the build's cache (another build's, from when they shared one)
        if !meta(l, b)["native_dir"].is_null() {
            set_meta(l, b, &[("native_dir", Value::Null), ("pipelines_on_disk", json!(0))]);
        }
        return;
    };
    let mut n = 0u64;
    for sub in std::fs::read_dir(&d).into_iter().flatten().flatten() {
        n += std::fs::read_dir(sub.path()).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".pso")).count() as u64;
    }
    set_meta(l, b, &[("pipelines_on_disk", json!(n)), ("native_dir", json!(d.file_name().unwrap().to_string_lossy()))]);
}

/// The native-* folders in a pipelines folder.
fn native_folders(pipes: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(pipes).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| d.is_dir() && d.file_name().is_some_and(|n| n.to_string_lossy().starts_with("native-"))).collect()
}

/// The folder the build uses now, counted, and recorded for it (its source and patches: kept with a
/// kept build, so one put back has it at once).
fn record_native(l: &Laurel, b: &Build, d: &Path) {
    let n = count_pso(d);
    let name = d.file_name().unwrap().to_string_lossy().to_string();
    let key = runtime::build_key(l, b);
    let mut by = meta(l, b)["native_for"].as_object().cloned().unwrap_or_default();
    if let Some(k) = &key {
        by.insert(k.clone(), json!(name));
    }
    by.retain(|k, _| runtime::kept(l, b, k) || key.as_deref() == Some(k));
    set_meta(l, b, &[("pipelines_on_disk", json!(n)), ("native_dir", json!(name)), ("native_for", Value::Object(by)), ("pipelines_new_build", json!(false)), ("pipelines_counted_at", json!(util::now()))]);
}

/// Native pipeline folders a build no longer uses: all but the one it uses now and those of builds
/// kept for turning a patch or PR back. Nothing while that is not known (a new build not run yet).
pub fn old_pipelines(l: &Laurel, b: &Build) -> Vec<PathBuf> {
    if l.shared_cache().is_some() {
        return vec![];
    }
    let m = meta(l, b);
    let Some(active) = m["native_dir"].as_str().filter(|n| n.starts_with("native-")) else { return vec![] };
    let keep: Vec<String> = m["native_for"].as_object().map(|o| o.iter().filter(|(k, _)| runtime::kept(l, b, k)).filter_map(|(_, v)| v.as_str().map(String::from)).collect()).unwrap_or_default();
    let dir = l.cache(b).join("pipelines");
    let mut old: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter(|p| p.file_name().is_some_and(|n| { let n = n.to_string_lossy(); n.starts_with("native-") && n != active && !keep.iter().any(|k| *k == n) }))
        .collect();
    old.sort();
    old
}

/// Removes folders of old pipelines (a job: tens of thousands of files take a while on some drives).
pub fn prune_command(l: &Laurel, dirs: &[PathBuf]) -> Cmd {
    let body = r#"set -e
for d in "$@"; do
  case "$(basename "$d")" in native-*) ;; *) continue ;; esac
  echo "removing $(basename "$d") ($(du -sh "$d" 2>/dev/null | cut -f1))"
  rm -rf -- "$d"
done
echo "old pipelines removed""#;
    let mut argv = vec!["bash".to_string(), "-c".into(), body.into(), "laurel".into()];
    argv.extend(dirs.iter().map(|d| d.display().to_string()));
    Cmd { argv, env: vec![], cwd: l.home.clone() }
}

fn active_known(l: &Laurel, b: &Build) -> bool {
    meta(l, b)["native_dir"].as_str().is_some_and(|n| n.starts_with("native-"))
}

/// The .pso files in a native pipelines folder (in its two-letter subfolders).
fn count_pso(d: &Path) -> u64 {
    std::fs::read_dir(d).into_iter().flatten().flatten().map(|sub| std::fs::read_dir(sub.path()).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".pso")).count() as u64).sum()
}

/// When a native folder was last added to: pipelines go in its subfolders, whose times change.
fn folder_time(d: &Path) -> f64 {
    std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| util::mtime(e.path())).fold(util::mtime(d), f64::max)
}

/// The native folder written to last (path, when): by the subfolders the pipelines go in.
fn newest_written(pipes: &Path) -> Option<(PathBuf, f64)> {
    std::fs::read_dir(pipes).ok()?.flatten().map(|e| e.path()).filter(|d| d.is_dir() && d.file_name().is_some_and(|n| n.to_string_lossy().starts_with("native-"))).map(|d| { let t = folder_time(&d); (d, t) }).max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
}

/// The build's newest game log (path, time).
fn newest_log(l: &Laurel, b: &Build) -> Option<(PathBuf, f64)> {
    std::fs::read_dir(l.logs(b)).ok()?.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("run-"))).map(|p| { let t = util::mtime(&p); (p, t) }).max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
}

/// The native pipelines folder a game log names last (in its "native pipeline missed" lines).
pub fn native_named(log: &str) -> Option<String> {
    regex::Regex::new(r"native-[A-Za-z0-9+_.-]*-[0-9a-f]{16}").unwrap().find_iter(log).last().map(|m| m.as_str().to_string())
}

pub fn note_warm_line(l: &Laurel, b: &Build, line: &str) -> bool {
    // a warm's first line: "83548 pipelines known, 0 made before (84a89d9d99fa0e16) …"
    if let Some(c) = regex::Regex::new(r"^\s*(\d+) pipelines known, (\d+) made before").unwrap().captures(line) {
        set_meta(l, b, &[("pipelines_known", json!(c[1].parse::<u64>().unwrap_or(0)))]);
    }
    // its fingerprint names the build's folder exactly: recorded for this build (a new build whose
    // translator did not change uses the folder it had)
    if let Some(fp) = regex::Regex::new(r"made before \(([0-9a-f]{16})\)").unwrap().captures(line).map(|c| c[1].to_string()) {
        if let Some(d) = native_folders(&l.cache(b).join("pipelines")).into_iter().find(|d| d.to_string_lossy().ends_with(&format!("-{fp}"))) {
            record_native(l, b, &d);
        }
    }
    let re = regex::Regex::new(r"(\d+) of (\d+) native pipelines on disk").unwrap();
    if let Some(c) = re.captures(line) {
        // the folder this warm is writing (the build's own)
        let nd = meta(l, b)["native_dir"].as_str().filter(|n| l.cache(b).join("pipelines").join(n).is_dir()).map(String::from).or_else(|| newest_written(&l.cache(b).join("pipelines")).or_else(|| native_dir(l, b).map(|d| (d, 0.0))).map(|(d, _)| d.file_name().unwrap().to_string_lossy().to_string()));
        set_meta(l, b, &[("pipelines_on_disk", json!(c[1].parse::<u64>().unwrap_or(0))), ("pipelines_known", json!(c[2].parse::<u64>().unwrap_or(0))), ("native_dir", json!(nd)), ("pipelines_new_build", json!(false))]);
        return true;
    }
    false
}

// ---------------------------------------------------------------------------------- runtime
/// Installed Protons (Steam's compatibility tools and its own), newest names last.
pub fn protons() -> Vec<PathBuf> {
    let h = util::home();
    let mut out = vec![];
    for base in [h.join(".local/share/Steam/compatibilitytools.d"), PathBuf::from("/usr/share/steam/compatibilitytools.d"), h.join(".local/share/Steam/steamapps/common")] {
        let mut v: Vec<PathBuf> = std::fs::read_dir(&base).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.join("files/bin/wine").exists()).collect();
        v.sort();
        out.extend(v);
    }
    out
}

/// After a runtime was downloaded (xmem's, or a build's own before its setup): a run.conf, with the
/// system's Wine when there is one.
pub fn first_conf(l: &Laurel, root: &Path) {
    let path = root.join("run.conf");
    if path.exists() {
        return;
    }
    let mut text = String::new();
    if !l.cfg.game_dir.is_empty() {
        text.push_str(&format!("GAME={}\n", sh_quote(&l.cfg.game_dir)));
    }
    // GE-Proton 11-15 when it is there (its wineserver is patched), else the system's Wine
    if let Some(ge) = runtime::ge() {
        text.push_str(&format!("PROTON={}\n", sh_quote(&ge.display().to_string())));
    } else if !system_wine().is_empty() {
        text.push_str("USE_SYSTEM_WINE=1\n");
    }
    let _ = std::fs::write(path, text);
}

/// The current build's runtime's run.conf (xmem's, or its own).
pub fn run_conf(l: &Laurel) -> String {
    read(runtime::rt(l).join("run.conf"))
}

/// run.conf is sourced by bash: a value is written in single quotes when it needs them.
pub fn sh_quote(v: &str) -> String {
    if !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+:,@%".contains(c)) {
        v.to_string()
    } else {
        format!("'{}'", v.replace('\'', r"'\''"))
    }
}

/// A key's value in run.conf, unquoted (the last line for it wins, as in bash).
pub fn conf_value(conf: &str, key: &str) -> Option<String> {
    let re = regex::Regex::new(&format!(r"(?m)^{key}=(.*)$")).unwrap();
    let raw = re.captures_iter(conf).last()?[1].trim().to_string();
    Some(if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        raw[1..raw.len() - 1].replace(r"'\''", "'")
    } else if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        raw[1..raw.len() - 1].to_string()
    } else {
        raw
    })
}

/// Earlier Laurels wrote GAME and PROTON unquoted: a path with a space then ran its last word as
/// a command ("Latest: command not found") and the setting was lost. Quotes such lines.
pub fn repair_conf(l: &Laurel) {
    let path = runtime::rt(l).join("run.conf");
    let text = read(&path);
    let re = regex::Regex::new(r"(?m)^(GAME|PROTON)=([^'\x22\n]*[ \t][^\n]*?)[ \t]*$").unwrap();
    let fixed = re.replace_all(&text, |c: &regex::Captures| format!("{}={}", &c[1], sh_quote(c[2].trim()))).to_string();
    if fixed != text {
        let _ = std::fs::write(path, fixed);
    }
}

pub fn set_conf(l: &Laurel, key: &str, value: Option<&str>) {
    set_conf_at(&runtime::rt(l), key, value)
}

pub fn set_conf_at(root: &Path, key: &str, value: Option<&str>) {
    let path = root.join("run.conf");
    let text = read(&path);
    let re = regex::Regex::new(&format!(r"(?m)^{key}=.*\n?")).unwrap();
    let mut text = re.replace_all(&text, "").to_string();
    if let Some(v) = value {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!("{key}={}\n", sh_quote(v)));
    }
    let _ = std::fs::write(path, text);
}

/// The runtime's parts built from other patches than its setup.sh has now (Mesa, vkd3d-proton):
/// its update changed them and its setup did not run since (an update that stopped half way). As
/// setup.sh stamps them: "<pinned version> <sha256 of the patch and its sub-patches>  -".
pub fn runtime_stale(root: &Path) -> Vec<&'static str> {
    let setup = read(root.join("setup.sh"));
    let mut stale = vec![];
    for (name, var) in [("mesa", "MESA"), ("vkd3d", "VKD3D")] {
        let built = read(root.join("deps").join(name).join(".git/um-stamp"));
        if built.trim().is_empty() {
            continue;
        }
        let Some(pin) = setup.lines().find_map(|l| l.strip_prefix(&format!("{var}=("))).and_then(|v| v.trim_end_matches(')').split_whitespace().nth(1).map(String::from)) else { continue };
        let mut subs: Vec<PathBuf> = std::fs::read_dir(root.join("patches"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            // "<name>.*.patch" (as setup.sh's glob): not "<name>.patch" itself
            .filter(|p| p.file_name().is_some_and(|n| {
                let n = n.to_string_lossy();
                n.starts_with(&format!("{name}.")) && n.ends_with(".patch") && n != format!("{name}.patch")
            }))
            .collect();
        subs.sort();
        let mut h = Sha256::new();
        h.update(std::fs::read(root.join("patches").join(format!("{name}.patch"))).unwrap_or_default());
        for s in subs {
            h.update(std::fs::read(s).unwrap_or_default());
        }
        let want = format!("{pin} {:x}  -", h.finalize());
        if built.trim() != want {
            stale.push(if name == "mesa" { "Mesa (RADV)" } else { "vkd3d-proton" });
        }
    }
    stale
}

/// xmem is set up (also how an AMD setup from before the card choice is recognised).
pub fn runtime_built(l: &Laurel) -> bool {
    built_at(&l.xmem())
}

/// A runtime (xmem's or a build's own) is set up: its patched RADV and its prefix.
pub fn built_at(root: &Path) -> bool {
    root.join("deps/mesa-inst/share/vulkan/icd.d/radeon_icd.x86_64.json").exists() && root.join("local/prefix/system.reg").exists()
}

pub fn system_wine() -> String {
    Command::new("wine").arg("--version").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// The newest FSR this computer's GPU runs: 4 on RDNA 3 and 4 (gfx11, gfx12), 3 on anything else
/// found (RDNA 2, other vendors), 4 when no GPU could be read (as before). LAUREL_FSR=3 or 4
/// overrides it.
pub fn gpu_fsr() -> u8 {
    static FSR: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *FSR.get_or_init(|| match std::env::var("LAUREL_FSR").as_deref() {
        Ok("3") => 3,
        Ok("4") => 4,
        _ => fsr_of_gpus(Path::new("/sys")),
    })
}

/// RDNA 3 and 4 by PCI id (Navi 31, 32, 33, 48, 44), when the kernel has no KFD to say gfx11/12.
const FSR4_IDS: &[&str] = &["0x744c", "0x7448", "0x745e", "0x747e", "0x7480", "0x7483", "0x7489", "0x7550", "0x7551", "0x7590"];

pub fn fsr_of_gpus(sys: &Path) -> u8 {
    let mut found = false;
    // KFD: each AMD GPU's gfx target, 110000 and up for gfx11 (RDNA 3) and gfx12 (RDNA 4)
    for node in std::fs::read_dir(sys.join("class/kfd/kfd/topology/nodes")).into_iter().flatten().flatten() {
        let props = read(node.path().join("properties"));
        let gfx = props.lines().find_map(|l| l.strip_prefix("gfx_target_version ")).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0);
        if gfx >= 110000 {
            return 4;
        }
        found |= gfx > 0;
    }
    for card in std::fs::read_dir(sys.join("class/drm")).into_iter().flatten().flatten() {
        let name = card.file_name().to_string_lossy().to_string();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let dev = card.path().join("device");
        let (vendor, id) = (read(dev.join("vendor")).trim().to_string(), read(dev.join("device")).trim().to_string());
        if vendor == "0x1002" && FSR4_IDS.contains(&id.as_str()) {
            return 4;
        }
        found |= ["0x1002", "0x10de", "0x8086"].contains(&vendor.as_str());
    }
    if found { 3 } else { 4 }
}

/// The Upscaling choices for this GPU and build: FSR 4 on RDNA 3 and 4; FSR 3.1 on other GPUs, and
/// beside FSR 4 where the build has Laurel's fsr3 patch.
pub fn fsr_choices(l: &Laurel, b: &Build) -> Vec<(&'static str, Option<&'static str>)> {
    let (fsr4, fsr3) = (gpu_fsr() == 4, gpu_fsr() == 3 || fsr3_ready(l, b));
    crate::options::FSR.iter().copied().filter(|(_, v)| match v {
        None => true,
        Some(v) if v.starts_with("3:") => fsr3,
        Some(_) => fsr4,
    }).collect()
}

/// The build's xmem takes FSR 3.1 by itself where FSR 4.1 is not offered (upstream since PR 324).
pub fn fsr3_auto(l: &Laurel, b: &Build) -> bool {
    read(l.source(b).join("crates/victory-hle/src/modules/fidelityfx.rs")).contains("fallback_3_1")
}

/// The build's source has Laurel's fsr3 patch in it (xmem takes FSR 3.1 when asked).
pub fn fsr3_ready(l: &Laurel, b: &Build) -> bool {
    read(l.source(b).join("crates/victory-hle/src/modules/fidelityfx.rs")).contains("VICTORY_FSR_VERSION")
}

pub fn fsr4_ready(l: &Laurel) -> bool {
    runtime::rt(l).join("deps/fsr4/amd_fidelityfx_upscaler_dx12.dll").exists()
}

pub fn is_git(l: &Laurel) -> bool {
    l.xmem().join(".git").exists()
}

/// Commits on GitHub's main that the runtime does not have: (count, newest subjects). Fetches.
/// xmem's new commits: their count, the first subjects, and whether they change its runtime
/// (patches, run.sh, setup) rather than only its own exe.
pub fn check_update(xmem: &Path) -> Option<(usize, Vec<String>, bool)> {
    if !xmem.join(".git").exists() {
        return None;
    }
    // the branch it follows (a repo may be on another branch, or its default be master): its upstream
    let up = Command::new("git").arg("-C").arg(xmem).args(["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).output().ok();
    let up = up.filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let (remote, branch) = up.split_once('/').unwrap_or(("origin", "main"));
    // every branch of the remote (so a new one shows in Builds → Branch), then the one followed
    let _ = Command::new("git").arg("-C").arg(xmem).args(["fetch", "-q", "--prune", remote]).status();
    let ok = Command::new("git").args(["-C"]).arg(xmem).args(["fetch", "-q", remote, branch]).status().ok()?.success();
    if !ok {
        return None;
    }
    let out = Command::new("git").arg("-C").arg(xmem).args(["log", "--format=%s", "HEAD..FETCH_HEAD"]).output().ok()?;
    let subjects: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(String::from).collect();
    let files = Command::new("git").arg("-C").arg(xmem).args(["diff", "--name-only", "HEAD", "FETCH_HEAD"]).output().ok();
    let files = files.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    Some((subjects.len(), subjects.into_iter().take(3).collect(), files.lines().any(runtime_file)))
}

/// A file of xmem's runtime (what other builds run on), not of its own exe.
pub fn runtime_file(path: &str) -> bool {
    ["patches/", "tools/"].iter().any(|d| path.starts_with(d)) || ["run.sh", "setup.sh", "env.sh", "run.conf.default"].contains(&path)
}

/// A repo's branches on its remote (as last fetched) and the one checked out.
pub fn branches(src: &Path) -> (Vec<String>, String) {
    let git = |args: &[&str]| Command::new("git").arg("-C").arg(src).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let mut list: Vec<String> = git(&["branch", "-r", "--format=%(refname:short)"])
        .lines()
        .filter_map(|l| l.split_once('/').map(|(_, b)| b.to_string()))
        .filter(|b| b != "HEAD" && !b.is_empty())
        .collect();
    let current = git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim().to_string();
    if !current.is_empty() && current != "HEAD" && !list.contains(&current) {
        list.insert(0, current.clone());
    }
    list.sort();
    list.dedup();
    (list, current)
}

/// Switches a repo to a branch of its remote, following it from then on (updates pull it). Laurel's
/// patches (`patches`, the build's ones on) come off for the switch and go back on after, as at an
/// update; work of someone's own in the repo is never thrown away: with it the switch stops.
pub fn branch_command(src: &Path, branch: &str, patches: Vec<String>) -> Cmd {
    let body = format!(
        r#"set -e
{}
branch=$1; shift
for p in "$@"; do if git apply --check -R "$p" 2>/dev/null; then git apply -R "$p"; fi; done
if ! git diff --quiet || ! git diff --cached --quiet; then
  echo "this repo has local changes: commit or stash them first (nothing was switched)"
  for p in "$@"; do apply_patch "$p" >/dev/null || true; done
  exit 1
fi
echo "fetching $branch"
if ! git fetch -q origin "$branch"; then for p in "$@"; do apply_patch "$p" >/dev/null || true; done; exit 1; fi
if git show-ref --verify --quiet "refs/heads/$branch"; then git switch -q "$branch"; git branch -q --set-upstream-to="origin/$branch"; git merge -q --ff-only "origin/$branch" || true
else git switch -q -c "$branch" --track "origin/$branch"; fi
for p in "$@"; do apply_patch "$p"; done
drop_merged_off
echo "on $branch at $(git log -1 --format='%h %s')""#,
        runtime::APPLY_PATCH
    );
    let mut argv: Vec<String> = vec!["bash".into(), "-c".into(), body, "laurel".into(), branch.into()];
    argv.extend(patches);
    Cmd { argv, env: vec![], cwd: src.to_path_buf() }
}

// ----------------------------------------------------------------------------- frame gen
/// The DLL lsfg-vk reads its shaders from. lsfg-vk 2.0 needs lsfg-vk.dll, which Steam puts next to
/// Lossless.dll on Lossless Scaling's "lsfg-vk" beta branch; with only Lossless.dll it fails with
/// "Unable to find base shader 'mipmaps' in DLL". So lsfg-vk.dll first, Lossless.dll for lsfg-vk 1.x.
pub fn lossless_dll() -> Option<PathBuf> {
    let h = util::home();
    let dirs = [h.join(".local/share/Steam/steamapps/common/Lossless Scaling"), h.join(".steam/steam/steamapps/common/Lossless Scaling")];
    ["lsfg-vk.dll", "Lossless.dll"].iter().flat_map(|name| dirs.iter().map(move |d| d.join(name))).find(|p| p.exists())
}

/// The DLL's file name, for messages.
pub fn dll_name() -> String {
    lossless_dll().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_else(|| "Lossless.dll".into())
}

/// lsfg-vk's Vulkan layer: a package's (/usr/lib, lib64, Debian's and Ubuntu's x86_64-linux-gnu) or
/// the release tarball's, which its install guide unpacks into ~/.local.
pub fn lsfg_layer() -> Option<PathBuf> {
    let h = util::home();
    let dirs = [PathBuf::from("/usr/lib"), PathBuf::from("/usr/lib64"), PathBuf::from("/usr/lib/x86_64-linux-gnu"), PathBuf::from("/usr/local/lib"), h.join(".local/lib"), h.join(".local/lib64")];
    dirs.iter().map(|d| d.join("liblsfg-vk-layer.so")).find(|p| p.is_file())
}

/// lsfg-vk-cli on PATH, or in ~/.local/bin (the tarball's; often not on an AppImage's PATH).
pub fn lsfg_cli() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    path.into_iter().chain([util::home().join(".local/bin")]).map(|d| d.join("lsfg-vk-cli")).find(|p| p.is_file())
}

fn lsfg_key() -> Option<String> {
    let dll = lossless_dll()?;
    let layer = lsfg_layer()?;
    // the same form as the earlier (Python) Laurel's, so its check still counts
    Some(format!("{}:{}:{}:{}", std::fs::metadata(&dll).ok()?.len(), util::mtime(&dll) as u64, std::fs::metadata(&layer).ok()?.len(), util::mtime(&layer) as u64))
}

/// (usable, why not)
pub fn lsfg_status(l: &Laurel) -> (bool, String) {
    if lsfg_layer().is_none() {
        return (false, "lsfg-vk is not installed".into());
    }
    // the check runs lsfg-vk-cli (lsfg-vk 2.0): without it every check failed as if the DLL were at fault
    if lsfg_cli().is_none() {
        return (false, "lsfg-vk-cli is missing (lsfg-vk 2.0 or newer)".into());
    }
    if lossless_dll().is_none() {
        return (false, "needs Lossless Scaling (Steam)".into());
    }
    let st: Value = serde_json::from_str(&read(l.home.join("lsfg-check.json"))).unwrap_or(json!({}));
    if st["key"].as_str().map(String::from) != lsfg_key() {
        return (false, format!("not checked with this lsfg-vk and {}", dll_name()));
    }
    (st["ok"].as_bool().unwrap_or(false), st["message"].as_str().unwrap_or("").into())
}

pub fn lsfg_record(l: &Laurel, ok: bool, message: &str) {
    let _ = std::fs::write(l.home.join("lsfg-check.json"), json!({"key": lsfg_key(), "ok": ok, "message": message}).to_string());
}

// ---------------------------------------------------------------------------------- commands
pub fn vars(b: &Build) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = b.values.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.clone(), v.clone())).collect();
    // Upscaling "FSR 3 …" is 3:<preset>: xmem's preset, and FSR 3.1 asked for (Laurel's fsr3 patch)
    if let Some(i) = v.iter().position(|(k, x)| k == "VICTORY_FSR_4K" && x.starts_with("3:")) {
        v[i].1 = v[i].1[2..].to_string();
        if !b.values.contains_key("VICTORY_FSR_VERSION") {
            v.push(("VICTORY_FSR_VERSION".into(), "3".into()));
        }
    }
    for kv in b.extra.split_whitespace() {
        if let Some((k, val)) = kv.split_once('=') {
            v.push((k.into(), val.into()));
        }
    }
    // "Make pipelines first" off: by both names (xmem's own VICTORY_WARM, Laurel's patch's)
    if let Some(w) = b.values.get("VICTORY_START_WARM").filter(|w| !w.is_empty()) {
        if !b.values.contains_key("VICTORY_WARM") {
            v.push(("VICTORY_WARM".into(), w.clone()));
        }
    }
    v
}

#[cfg(test)]
pub fn pairs_for_test(l: &Laurel, b: &Build) -> Vec<String> {
    pairs(l, b)
}

/// The build prepares shaders and pipelines ahead (run.sh shaders, warm): VIctory and xmem do, a
/// renamed fork may not (larp makes them as the game starts).
pub fn has_prepare(l: &Laurel, b: &Build) -> bool {
    let src = l.source(b);
    b.kind == "xmem" || b.kind == "exe" || (model::has_command(&src, "Shaders") && model::has_command(&src, "Warm"))
}

/// A renamed fork reads its switches under its own name: VICTORY_X=… becomes LARP_X=…, with what
/// run.sh sets under VICTORY_ names given too (the game folder, dxil.dll; the cache and data
/// folders are among the pairs already). run.sh exports every NAME=value it is given.
/// The same for an environment (the Proton path sets the switches there, not through run.sh).
pub fn own_env(l: &Laurel, b: &Build, env: Vec<(String, String)>) -> Vec<(String, String)> {
    own_names(l, b, env.into_iter().map(|(k, v)| format!("{k}={v}")).collect())
        .into_iter()
        .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .collect()
}

fn own_names(l: &Laurel, b: &Build, pairs: Vec<String>) -> Vec<String> {
    let prefix = if b.kind == "repo" { model::switch_prefix(&l.source(b)) } else { "VICTORY_".to_string() };
    if prefix == "VICTORY_" {
        return pairs;
    }
    let mut pairs = pairs;
    // larp's upscaler with its render size ("fsr:0.5"): two of its switches
    if let Some(i) = pairs.iter().position(|kv| kv.starts_with("VICTORY_UPSCALER=") && kv.contains(':')) {
        let (up, scale) = pairs[i]["VICTORY_UPSCALER=".len()..].split_once(':').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_default();
        pairs[i] = format!("VICTORY_UPSCALER={up}");
        pairs.push(format!("VICTORY_UPSCALER_SCALE={scale}"));
    }
    // its frame generation is FSR's (the DLSS one is NVIDIA's own)
    if pairs.iter().any(|kv| kv == "VICTORY_FRAME_GENERATION=1") && !pairs.iter().any(|kv| kv.starts_with("VICTORY_FRAME_GENERATOR=")) {
        pairs.push("VICTORY_FRAME_GENERATOR=fsr".into());
    }
    let mut out: Vec<String> = pairs.into_iter().map(|kv| match kv.strip_prefix("VICTORY_") { Some(rest) => format!("{prefix}{rest}"), None => kv }).collect();
    // AMD's FidelityFX files (loader, upscaler, frame generation): where larp looks for FSR
    if runtime::ffx_ready(l) {
        out.insert(0, format!("{prefix}FSR_PATH={}", win(runtime::ffx_dir(l))));
    }
    if !l.cfg.game_dir.is_empty() {
        out.insert(0, format!("{prefix}GAME_DIR={}", win(Path::new(&l.cfg.game_dir))));
    }
    out.insert(0, format!("{prefix}DXIL={}", win(runtime::root(l, b).join("deps/dxc/dxil.dll"))));
    out
}

fn pairs(l: &Laurel, b: &Build) -> Vec<String> {
    // first, so a VICTORY_CACHE_DIR among the build's own values still wins
    let mut p = vec![format!("VICTORY_CACHE_DIR={}", win(l.cache(b)))];
    p.extend(driver_cache(l, b).into_iter().map(|(k, v)| format!("{k}={v}")));
    // the prefix chosen and xmem's parts turned off (run.sh exports these after its own settings)
    p.extend(runtime::xmem_part_pairs(l, b));
    p.extend(vars(b).into_iter().map(|(k, v)| format!("{k}={v}")));
    if book_auto(l, b) {
        p.push("VICTORY_PIPELINE_BOOK=1".into());
    }
    // a GPU without FSR 4: AMD's FSR 3.1 instead (Laurel's fsr3 patch), also for an FSR 4 choice made before
    if gpu_fsr() == 3 && b.values.get("VICTORY_FSR_4K").is_some_and(|v| !v.is_empty() && v != "0" && !v.starts_with("3:")) && !b.values.contains_key("VICTORY_FSR_VERSION") {
        p.push("VICTORY_FSR_VERSION=3".into());
    }
    // FSR frame generation: AMD's FidelityFX folder with its frame generation (the upscaler too)
    if runtime::fsr_fg_on(b) {
        p.push(format!("VICTORY_FIDELITYFX_DIR={}", win(runtime::ffx_dir(l))));
    }
    p.push(format!("VICTORY_DATA_DIR={}", win(l.saves(b))));
    p
}

/// The driver's caches of compiled shaders, in the build's cache beside its own: run.sh would put
/// Mesa's and vkd3d-proton's in xmem's local/ for every build, where Mesa's 1 GB cap made builds
/// push each other's out (compiled again on the next loading screen).
pub fn driver_cache(l: &Laurel, b: &Build) -> Vec<(String, String)> {
    let d = l.cache(b).join("driver");
    for sub in ["mesa", "vkd3d"] {
        let _ = std::fs::create_dir_all(d.join(sub));
    }
    vec![
        ("MESA_SHADER_CACHE_DIR".into(), d.join("mesa").display().to_string()),
        ("MESA_SHADER_CACHE_MAX_SIZE".into(), "8G".into()),
        ("VKD3D_SHADER_CACHE_PATH".into(), d.join("vkd3d").display().to_string()),
    ]
}

/// lsfg-vk set up by environment, when frame generation is on (a Vulkan layer: any card).
pub fn fg_env(l: &Laurel, b: &Build) -> Vec<(String, String)> {
    if b.fg <= 1 || !lsfg_status(l).0 {
        return vec![];
    }
    let s = |k: &str, v: String| (k.to_string(), v);
    vec![s("DISABLE_LSFGVK", "0".into()), s("LSFGVK_ENV", "1".into()), s("LSFGVK_MULTIPLIER", b.fg.to_string()), s("LSFGVK_DLL_PATH", lossless_dll().unwrap().display().to_string())]
}

fn fg_pairs(l: &Laurel, b: &Build) -> Vec<String> {
    fg_env(l, b).into_iter().map(|(k, v)| format!("{k}={v}")).collect()
}

pub fn command(l: &Laurel, b: &Build, mode: &str) -> Option<Cmd> {
    let kind = runtime::kind(l, b);
    // a build without them (larp makes its shaders as the game starts), on any runtime
    if matches!(mode, "shaders" | "warm") && !has_prepare(l, b) {
        return None;
    }
    if kind == runtime::Kind::Plain && matches!(mode, "shaders" | "warm" | "play") {
        return runtime::nv_command(l, b, mode);
    }
    // setup, fsr4, shaders, warm and play: in the build's runtime (xmem's, or its own)
    let x = if matches!(mode, "update") { l.xmem() } else { runtime::root(l, b) };
    repair_conf(l);
    let _ = std::fs::create_dir_all(l.cache(b));
    let s = |v: &str| v.to_string();
    let base_env = vec![(s("EXE"), l.exe(b).display().to_string()), (s("CONSOLE"), b.console.clone()), (s("MUTE"), if b.mute { s("1") } else { s("0") })];
    let script = |body: &str, args: Vec<String>| {
        let mut argv = vec![s("bash"), s("-c"), body.to_string(), s("laurel")];
        argv.extend(args);
        argv
    };
    match mode {
        "setup" => Some(Cmd {
            argv: vec![s("bash"), s("-c"), format!("set -e\n{}\nrestore_exec\n{}\n{}\nexec bash ./setup.sh", runtime::APPLY_PATCH, runtime::PREFIX_HOME, runtime::MIGRATE_UM_PATCH)],
            env: vec![
                (s("XWIN_ACCEPT_LICENSE"), s("true")),
                (s("PREFIXES"), runtime::prefixes_dir(l).display().to_string()),
                (s("NAME"), if runtime::kind(l, b) == runtime::Kind::Own { b.id.clone() } else { s("xmem") }),
            ],
            cwd: x,
        }),
        "update" => Some(Cmd {
            argv: script(
                &format!(
                    r#"set -e
{}
cd "$1"
if [ ! -d .git ]; then echo "connecting $1 to $2"; git init -q; git remote add origin "$2"; fi
git remote set-url origin "$2"
echo "fetching xmem"
git fetch -q origin main
git reset -q --hard FETCH_HEAD
shift 2
for p in "$@"; do apply_patch "$p"; done
drop_merged_off
restore_exec
echo "xmem at $(git log -1 --format='%h %s')"
{}
{}
XWIN_ACCEPT_LICENSE=true bash ./setup.sh"#,
                    runtime::APPLY_PATCH,
                    runtime::PREFIX_HOME,
                    runtime::MIGRATE_UM_PATCH
                ),
                [vec![x.display().to_string(), s(XMEM_URL)], runtime::enabled_patches(l, "xmem")].concat(),
            ),
            env: vec![(s("PREFIXES"), runtime::prefixes_dir(l).display().to_string()), (s("NAME"), s("xmem")), (s("LAUREL_OFF_PRS"), runtime::off_prs(l, "xmem"))],
            cwd: x,
        }),
        // an exe of one's own is built by its owner
        "build" if b.kind == "exe" => None,
        "build" if b.kind == "xmem" => Some(Cmd { argv: vec![x.join("build.sh").display().to_string()], env: vec![], cwd: x }),
        "build" => {
            let src = l.source(b);
            let mut argv: Vec<String> = ["cargo", "xwin", "build", "--locked", "-p", &model::app_name(&src), "--target", "x86_64-pc-windows-msvc"].map(String::from).to_vec();
            // release, unless the development build is chosen: the diag profile with the
            // diagnostics feature's checks and logs (for bug reports; much slower in play)
            if b.diag && model::has_diag(&src) {
                argv.extend(["--profile", "diag", "--features", "diagnostics"].map(String::from));
            } else {
                argv.push(s("--release"));
            }
            let xwin_cache = std::env::var_os("XWIN_CACHE_DIR").map(PathBuf::from).unwrap_or_else(|| l.home.join(".xwin-cache"));
            Some(Cmd {
                argv,
                env: vec![
                    (s("XWIN_CACHE_DIR"), xwin_cache.display().to_string()),
                    (s("XWIN_ACCEPT_LICENSE"), s("1")),
                    (s("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS"), s("-C target-cpu=x86-64-v3")),
                ],
                cwd: src,
            })
        }
        "fsr4" => {
            // amdxc64.dll comes from a Proton; with PROTON set xmem's env.sh aims at another prefix,
            // so the files are fetched first and then put into the runtime's prefix without it.
            let mut protons = protons();
            protons.sort_by_key(|p| !p.to_string_lossy().contains("GE-Proton"));
            let proton = protons
                .into_iter()
                .find(|p| p.join("files/lib/wine/x86_64-windows/amdxc64.dll").exists())
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            Some(Cmd { argv: script(&format!("{}\nrestore_exec\nPROTON=\"$1\" bash ./setup.sh fsr4 && env -u PROTON bash ./setup.sh prefix", runtime::APPLY_PATCH), vec![proton]), env: vec![], cwd: x })
        }
        "lsfg" => Some(Cmd {
            argv: vec![lsfg_cli()?.display().to_string(), s("benchmark"), s("-d"), lossless_dll()?.display().to_string(), s("-w"), s("1280"), s("-h"), s("720"), s("-m"), s("2")],
            env: vec![],
            cwd: util::home(),
        }),
        "shaders" | "warm" => {
            let mut argv = vec![x.join("run.sh").display().to_string(), s(mode)];
            argv.extend(own_names(l, b, pairs(l, b)));
            if mode == "warm" && !used_list(l, b) {
                argv.push(s("WARM_ALL=1"));
            }
            Some(Cmd { argv, env: base_env, cwd: x })
        }
        "play" => {
            let mut argv = vec![x.join("run.sh").display().to_string(), s("play")];
            let mut p = pairs(l, b);
            p.extend(fg_pairs(l, b));
            if b.display == "borderless" {
                p.push(s("VICTORY_FULLSCREEN=1"));
            }
            argv.extend(own_names(l, b, p));
            Some(Cmd { argv, env: base_env, cwd: x })
        }
        _ => None,
    }
}

fn mangohud_conf(l: &Laurel, b: &Build) -> PathBuf {
    let dir = l.state_dir(b);
    let _ = std::fs::create_dir_all(&dir);
    let conf = dir.join("mangohud.conf");
    let _ = std::fs::write(&conf, hud_config(&b.hud_level, &l.home.join("hud-stats.sh"), &l.logs(b), &HudInfo::of(l, b)));
    conf
}

/// What the overlay says about a build's settings (it cannot read them from the game).
pub struct HudInfo {
    /// frame generation's multiplier (0: off), and whether it is the game's own FSR one
    pub fg: u32,
    pub fsr_fg: bool,
    pub upscaling: String,
    /// the size the game renders at, and the one it upscales to
    pub render: String,
    pub output: String,
    pub cap: String,
    pub build: String,
    pub console: String,
    pub rt: bool,
}

impl HudInfo {
    pub fn of(l: &Laurel, b: &Build) -> HudInfo {
        let v = |k: &str| b.values.get(k).map(String::as_str).filter(|x| !x.is_empty());
        let fsr = v("VICTORY_FSR_4K");
        let mut upscaling = crate::options::FSR.iter().find(|(_, x)| *x == fsr).map(|(label, _)| crate::options::fsr_label(label)).unwrap_or_else(|| "the game's".into());
        // larp's: its upscaler with the render scale ("fsr:0.58"), Resolution in VICTORY_RESOLUTION
        let larp = v("VICTORY_UPSCALER").filter(|_| fsr.is_none());
        let larp_scale = larp.and_then(|u| u.split_once(':')).and_then(|(_, x)| x.parse::<f64>().ok());
        if let Some(u) = larp {
            let labels = crate::options::def("larp-upscaler").and_then(|d| if let crate::options::Kind::Choice(list) = d.kind { list.iter().find(|(_, x)| *x == Some(u)).map(|(label, _)| label.to_string()) } else { None });
            upscaling = labels.unwrap_or_else(|| u.to_uppercase()).replace("Off (the game's own)", "the game's");
        }
        // the output: Resolution (VICTORY_OUTPUT, larp's VICTORY_RESOLUTION), else 4K, the game's (and FSR's) default
        let (ow, oh) = v("VICTORY_OUTPUT").or(v("VICTORY_RESOLUTION")).and_then(|o| o.split_once('x')).and_then(|(w, h)| Some((w.parse::<f64>().ok()?, h.parse::<f64>().ok()?))).unwrap_or((3840.0, 2160.0));
        // rendered at: FSR's preset scale, else the game's own upscaler at its render scale (2/3)
        let scale = match fsr.map(|x| x.trim_start_matches("3:")) {
            Some("quality") => 1.0 / 1.5,
            Some("balanced") => 1.0 / 1.7,
            Some("performance") => 0.5,
            _ if larp_scale.is_some() => larp_scale.unwrap_or(1.0),
            _ => v("VICTORY_RENDER_SCALE").and_then(|x| x.parse::<f64>().ok()).unwrap_or(2.0 / 3.0),
        };
        let cap_v = v("VICTORY_FRAME_INTERVAL_MS");
        let cap = crate::options::def("VICTORY_FRAME_INTERVAL_MS")
            .and_then(|d| if let crate::options::Kind::Choice(list) = d.kind { list.iter().find(|(_, x)| *x == cap_v).map(|(label, _)| label.to_string()) } else { None })
            .unwrap_or_else(|| cap_v.map(|ms| format!("{ms} ms")).unwrap_or_default());
        HudInfo {
            fg: if runtime::fsr_fg_on(b) { 2 } else if b.fg > 1 && lsfg_status(l).0 { b.fg } else { 0 },
            fsr_fg: runtime::fsr_fg_on(b),
            upscaling,
            // larp's render size goes to the nearest multiple of 16 pixels
            render: if larp_scale.is_some() { format!("{}x{}", (ow * scale / 16.0).round() * 16.0, (oh * scale / 16.0).round() * 16.0) } else { format!("{}x{}", (ow * scale).round(), (oh * scale).round()) },
            output: format!("{ow}x{oh}"),
            cap,
            build: b.name.clone(),
            console: if b.console == "series-s" { "Series S".into() } else { "Series X".into() },
            rt: v("VICTORY_BVH_BUILDER") != Some("0"),
        }
    }
}

/// MangoHud's config for a level of detail. Each row is short (its columns are narrow); the game's
/// own numbers come from its log through hud-stats.sh, the settings from Laurel.
pub fn hud_config(level: &str, stats: &Path, logs: &Path, info: &HudInfo) -> String {
    // MangoHud runs exec= through a shell: paths quoted, static text kept to what echo prints as is
    let (st, lg) = (sh_quote(&stats.display().to_string()), sh_quote(&logs.display().to_string()));
    let have = stats.exists();
    // settings that do not change during a run: plain text (an exec row is run again and again)
    let text = |label: &str, value: &str| {
        let value: String = value.chars().filter(|c| c.is_alphanumeric() || " .,:x×→/()+-~%".contains(*c)).collect();
        format!("custom_text={label}: {value}\n")
    };
    let field = |label: &str, what: &str, extra: &str| if have { format!("custom_text={label}\nexec={st} {what} {lg}{extra}\n") } else { String::new() };
    let common = "legacy_layout=false\nposition=top-left\nround_corners=8\ntoggle_hud=Shift_R+F12\nfps_sampling_period=500\n";
    // the picture: rendered, upscaled to, how; frame generation (its frames); the cap
    let fg = if info.fg > 1 && have {
        format!("custom_text={}\nexec={st} fg {lg} {}\n", if info.fsr_fg { "FG (FSR)" } else { "FG" }, info.fg)
    } else {
        text("FG", "off")
    };
    let picture = format!("{}{}{}{fg}{}", text("Render", &info.render), text("Output", &info.output), text("Upscaling", &info.upscaling), text("Cap", &info.cap));
    let standard = format!("fps\nframetime\nframe_timing\ngpu_stats\ngpu_temp\ncpu_stats\ncpu_temp\nvram\nram\n{}", field("Game mem", "mem", ""));
    let detailed = format!("gpu_core_clock\ngpu_mem_clock\ngpu_power\ncpu_mhz\nswap\n{}{}{}{}", field("Game CPU", "cpu", ""), field("GPU wait", "gpu", ""), field("Draws", "drawn", ""), field("Dropped", "dropped", ""));
    let full = format!("gpu_fan\ncore_load\nio_read\nio_write\nwine\nvulkan_driver\nframe_count\n{}{}{}", text("Build", &info.build), text("Console", &info.console), text("Ray tracing", if info.rt { "on" } else { "off" }));
    match level {
        "minimal" => format!("{common}font_size=18\nbackground_alpha=0.3\nhorizontal\nhud_compact\nfps\nframetime\n{}{fg}", text("Res", &format!("{} → {}", info.render, info.output))),
        "detailed" => format!("{common}font_size=20\nbackground_alpha=0.5\n{standard}{picture}{detailed}"),
        "full" => format!("{common}font_size=20\nbackground_alpha=0.5\n{standard}{picture}{detailed}{full}"),
        _ => format!("{common}font_size=20\nbackground_alpha=0.4\n{standard}{picture}"),
    }
}

/// Whether the installed gamescope lists an option in its --help: an older one (Ubuntu's, Mint's)
/// stops on one it does not know ("unrecognized option '--mangoapp'"). Its help is read once.
fn gamescope_has(option: &str) -> bool {
    static HELP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HELP.get_or_init(|| {
        Command::new("gamescope")
            .arg("--help")
            .stdin(Stdio::null())
            .output()
            .map(|o| format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
            .unwrap_or_default()
    })
    .split(|c: char| c.is_whitespace() || c == ',')
    .any(|w| w == option)
}

/// --mangoapp needs a gamescope that has it (3.11 on) and MangoHud's mangoapp.
fn gamescope_mangoapp() -> bool {
    crate::advice::has("mangoapp") && gamescope_has("--mangoapp")
}

/// Starts the game detached (it outlives Laurel); output to a new log. (child, log)
pub fn launch(l: &Laurel, b: &Build) -> std::io::Result<(Child, PathBuf)> {
    let cmd = command(l, b, "play").ok_or_else(|| std::io::Error::other("cannot play"))?;
    let logs = l.logs(b);
    std::fs::create_dir_all(&logs)?;
    std::fs::create_dir_all(l.saves(b))?;
    let log = logs.join(format!("run-{}.log", util::stamp()));
    std::fs::write(logs.join("latest.txt"), format!("{}\n", log.display()))?;
    let mut argv = cmd.argv.clone();
    let mut env = cmd.env.clone();
    if b.hud {
        env.push(("MANGOHUD_CONFIGFILE".into(), mangohud_conf(l, b).display().to_string()));
    } else {
        // off is off: a MangoHud turned on for the whole session (MANGOHUD=1, its layer) showed
        // anyway, with the last config Laurel wrote
        env.extend([("MANGOHUD".into(), "0".into()), ("DISABLE_MANGOHUD".into(), "1".into())]);
    }
    let (w, h) = b.gs_size.split_once('x').unwrap_or(("2560", "1440"));
    if b.display == "gamescope" {
        let mut gs: Vec<String> = ["gamescope", "-W", w, "-H", h, "-w", w, "-h", h, "-r", &b.gs_refresh.max(30).to_string(), "-f"].map(String::from).to_vec();
        if gamescope_has("--force-grab-cursor") {
            gs.push("--force-grab-cursor".into());
        }
        if b.hud {
            // MangoHud in the game (its layer) by default: Shift_R+F12 hides and shows it. As
            // gamescope's overlay (mangoapp), when chosen and there: hidden once, it did not come back
            if l.cfg.hud_mangoapp && gamescope_mangoapp() {
                gs.push("--mangoapp".into());
            } else {
                env.push(("MANGOHUD".into(), "1".into()));
            }
        }
        gs.push("--".into());
        gs.extend(argv);
        argv = gs;
    } else if b.hud {
        env.push(("MANGOHUD".into(), "1".into()));
    }
    let _ = std::fs::write(logs.join("last-command.txt"), format!("{}\n", argv.join(" ")));
    let out = std::fs::OpenOptions::new().create(true).append(true).open(&log)?;
    let err = out.try_clone()?;
    use std::os::unix::process::CommandExt;
    let child = Command::new("bash")
        .args(["-c", r#"start=$(date +%s); "$@"; s=$?; echo "[laurel] exit $s after $(( $(date +%s) - start )) s"; exit $s"#, "laurel"])
        .args(&argv)
        .envs(env)
        .current_dir(&cmd.cwd)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .process_group(0)
        .spawn()?;
    // the mod menu, beside it in the game's Wine session (its output in the same log)
    if let Some(z) = runtime::zrox_command(l, b) {
        if let (Ok(o), Ok(e)) = (std::fs::OpenOptions::new().append(true).open(&log), std::fs::OpenOptions::new().append(true).open(&log)) {
            let _ = Command::new(&z.argv[0]).args(&z.argv[1..]).envs(z.env).current_dir(&z.cwd).stdin(Stdio::null()).stdout(o).stderr(e).process_group(0).spawn();
        }
    }
    set_meta(l, b, &[("last_played", json!(util::now()))]);
    Ok((child, log))
}

/// Wine processes a game of Laurel's left running in its namespace after it ended (a winedevice.exe
/// and the namespace's wineserver stayed, and gamescope's reaper with them, for hours): found by the
/// prefix in their environment (one under Laurel's folder) and a user namespace not Laurel's, and
/// ended with `wineserver -k` inside that namespace (a wineserver outside it is another one).
/// Never while a game runs. Returns how many sessions were ended.
/// xmem's runs (run.sh) go in a systemd scope each (um-shaders-…, um-warm-…, um-play-…), and newer
/// xmem refuses to start while one is active ("already running"). A scope outlives its run when Wine
/// processes stay behind; with no game running, one whose processes use a Laurel prefix is left
/// over: it is stopped. Returns the scopes stopped.
pub fn stop_stale_scopes(l: &Laurel) -> Vec<String> {
    if game_running() {
        return vec![];
    }
    let out = Command::new("systemctl").args(["--user", "list-units", "--state=active", "--no-legend", "--plain", "um-*.scope"]).output();
    let units: Vec<String> = out.map(|o| String::from_utf8_lossy(&o.stdout).lines().filter_map(|x| x.split_whitespace().next().map(String::from)).collect()).unwrap_or_default();
    let mut stopped = vec![];
    for u in units.into_iter().filter(|u| regex::Regex::new(r"^um-(shaders|warm|play)-\d+\.scope$").unwrap().is_match(u)) {
        let cg = Command::new("systemctl").args(["--user", "show", "-p", "ControlGroup", "--value", &u]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        let procs = read(format!("/sys/fs/cgroup{cg}/cgroup.procs"));
        let ours = !cg.is_empty()
            && procs.lines().any(|pid| {
                let env = std::fs::read(format!("/proc/{}/environ", pid.trim())).unwrap_or_default();
                env.split(|b| *b == 0).find_map(|kv| kv.strip_prefix(b"WINEPREFIX=")).is_some_and(|p| laurel_prefix(l, &String::from_utf8_lossy(p)))
            });
        if ours && Command::new("systemctl").args(["--user", "stop", &u]).status().is_ok_and(|s| s.success()) {
            stopped.push(u);
        }
    }
    stopped
}

pub fn reap(l: &Laurel) -> usize {
    if game_running() {
        return 0;
    }
    let me = std::fs::read_link("/proc/self/ns/user").ok();
    let mut done: Vec<std::path::PathBuf> = vec![];
    let mut n = 0;
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let pid = e.file_name().to_string_lossy().to_string();
        if !pid.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let ns = std::fs::read_link(e.path().join("ns/user")).ok();
        if ns.is_none() || ns == me || ns.as_ref().is_some_and(|x| done.contains(x)) {
            continue;
        }
        let env = std::fs::read(e.path().join("environ")).unwrap_or_default();
        let var = |k: &str| env.split(|b| *b == 0).find_map(|kv| kv.strip_prefix(format!("{k}=").as_bytes()).map(|v| String::from_utf8_lossy(v).to_string()));
        let (Some(prefix), Some(server)) = (var("WINEPREFIX"), var("WINESERVER").or_else(|| var("WINESERVER_BIN"))) else { continue };
        if !laurel_prefix(l, &prefix) {
            continue;
        }
        let ok = Command::new("nsenter")
            .args(["-t", &pid, "-U", "-m", "-n", "--preserve-credentials", "-S", "0", "-G", "0"])
            .arg(&server)
            .arg("-k")
            .env("WINEPREFIX", &prefix)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        done.push(ns.unwrap());
        if ok {
            n += 1;
        }
    }
    n
}

/// A prefix of Laurel's (where Wine sessions may be ended): in its folder, in its prefixes folder or
/// where prefixes are kept off an NTFS drive (both may be links elsewhere), or one a build runs in.
fn laurel_prefix(l: &Laurel, prefix: &str) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or(p.to_path_buf());
    let p = real(Path::new(prefix));
    [l.home.clone(), runtime::prefixes_dir(l), util::data_home().join("laurel-prefixes")].iter().any(|d| p.starts_with(real(d)))
        || l.cfg.builds.iter().any(|b| real(&runtime::prefix_for(l, b)) == p)
}

/// A game a build runs, as its command line shows it (pgrep -f): the build's exe (whatever it is
/// called: a fork names it its own way) started with run or play and the game's .exe.
pub const GAME_PROCESS: &str = r"\.exe (run|play) [^ ]*\.exe";

/// Stop: like reap, also while the game runs (it is what is being stopped).
fn reap_running(l: &Laurel) {
    let me = std::fs::read_link("/proc/self/ns/user").ok();
    let out = Command::new("pgrep").args(["-f", GAME_PROCESS]).output().ok();
    for pid in out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default().split_whitespace() {
        let p = std::path::Path::new("/proc").join(pid);
        if std::fs::read_link(p.join("ns/user")).ok() == me {
            continue;
        }
        let env = std::fs::read(p.join("environ")).unwrap_or_default();
        let var = |k: &str| env.split(|b| *b == 0).find_map(|kv| kv.strip_prefix(format!("{k}=").as_bytes()).map(|v| String::from_utf8_lossy(v).to_string()));
        if let (Some(prefix), Some(server)) = (var("WINEPREFIX"), var("WINESERVER").or_else(|| var("WINESERVER_BIN"))) {
            if laurel_prefix(l, &prefix) {
                let _ = Command::new("nsenter").args(["-t", pid, "-U", "-m", "-n", "--preserve-credentials", "-S", "0", "-G", "0"]).arg(&server).arg("-k").env("WINEPREFIX", &prefix).status();
            }
        }
    }
}

pub fn stop(l: &Laurel) {
    // the game's own wineserver is in its namespace: ended there (and leftovers with it)
    reap_running(l);
    if runtime::plain(l) {
        runtime::nv_stop(l);
        return;
    }
    let _ = Command::new("bash")
        .args(["-c", r#"source "$1/env.sh" >/dev/null 2>&1; export WINEPREFIX="$2"; "$WINESERVER_BIN" -k"#, "laurel"])
        .arg(runtime::rt(l))
        .arg(runtime::prefix(l))
        .status();
}

pub fn game_running() -> bool {
    // run: xmem's way; play: the NVIDIA fork's
    Command::new("pgrep").args(["-f", GAME_PROCESS]).stdout(Stdio::null()).status().is_ok_and(|s| s.success())
}

pub fn latest_log(l: &Laurel, b: &Build) -> Option<PathBuf> {
    let p = read(l.logs(b).join("latest.txt"));
    (!p.trim().is_empty()).then(|| PathBuf::from(p.trim()))
}

// --------------------------------------------------------------------------- frames, sessions
#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub fps: f64,
    pub ms: f64,
    pub cpu: f64,
    pub gpu: f64,
    pub draws: f64,
    pub dropped: f64,
}

pub fn strip_ansi(s: &str) -> String {
    let re = regex::Regex::new(r"\x1b\[[0-9;]*m").unwrap();
    re.replace_all(s, "").into_owned()
}

pub fn parse_frame(line: &str) -> Option<Frame> {
    if line.contains(" frame fps=") {
        let re = regex::Regex::new(r"(\w+)=([0-9.]+)").unwrap();
        let kv: HashMap<String, f64> = re.captures_iter(line).filter_map(|c| Some((c[1].to_string(), c[2].parse().ok()?))).collect();
        let g = |k: &str| kv.get(k).copied().unwrap_or(0.0);
        return Some(Frame { fps: g("fps"), ms: g("frame_ms"), cpu: g("preparing_ms"), gpu: g("gpu_wait_ms"), draws: g("draws"), dropped: g("dropped") });
    }
    if line.contains(" fps, ") && line.contains("ms/frame") {
        let g = |re: &str| regex::Regex::new(re).unwrap().captures(line).and_then(|c| c[1].parse().ok()).unwrap_or(0.0);
        return Some(Frame { fps: g(r"([0-9.]+) fps,"), ms: g(r"([0-9.]+) ms/frame"), cpu: g(r"\(([0-9.]+) preparing"), gpu: g(r"([0-9.]+) on the GPU"), draws: g(r"([0-9]+) draws/frame"), dropped: g(r"dropped ([0-9]+)") });
    }
    None
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Session {
    pub log: String,
    pub when: f64,
    pub seconds: u64,
    pub end: String,
    pub median_ms: f64,
    pub best_ms: f64,
}

fn summarize(log: &Path) -> Session {
    use std::io::BufRead;
    let mut ms = vec![];
    let mut end = "closed".to_string();
    if let Ok(f) = std::fs::File::open(log) {
        for line in std::io::BufReader::new(f).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            if line.contains("fps") {
                if let Some(fr) = parse_frame(&strip_ansi(&line)) {
                    if fr.draws >= 1000.0 {
                        ms.push(fr.ms);
                    }
                }
            } else if end == "closed" {
                if line.contains("GPUVM fault") {
                    end = "GPU fault".into();
                } else if line.contains("unhandled exception") {
                    end = "crash".into();
                } else if line.contains("DEVICE_LOST") {
                    end = "device lost".into();
                }
            }
        }
    }
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let secs = regex::Regex::new(r"\[laurel\] exit \d+ after (\d+) s").unwrap().captures(&util::tail(log, 8000)).and_then(|c| c[1].parse().ok()).unwrap_or(0);
    Session { log: log.display().to_string(), when: util::mtime(log), seconds: secs, end, median_ms: ms.get(ms.len() / 2).copied().unwrap_or(0.0), best_ms: ms.first().copied().unwrap_or(0.0) }
}

pub fn sessions(l: &Laurel, b: &Build, limit: usize) -> Vec<Session> {
    let dir = l.logs(b);
    let file = dir.join("sessions.json");
    let mut cache: HashMap<String, Session> = serde_json::from_str(&read(&file)).unwrap_or_default();
    let mut logs: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("run-") && n.to_string_lossy().ends_with(".log"))).collect();
    logs.sort();
    logs.reverse();
    let mut out = vec![];
    let mut dirty = false;
    for log in logs.into_iter().take(limit) {
        let key = log.file_name().unwrap().to_string_lossy().to_string();
        if let Some(s) = cache.get(&key) {
            out.push(s.clone());
            continue;
        }
        if !util::tail(&log, 8000).contains("[laurel] exit") {
            continue;
        }
        let s = summarize(&log);
        cache.insert(key, s.clone());
        out.push(s);
        dirty = true;
    }
    if dirty {
        let _ = std::fs::write(file, serde_json::to_string(&cache).unwrap_or_default());
    }
    out
}

// ---------------------------------------------------------------------------------- checks
pub struct CheckRow {
    pub key: String,
    pub ok: bool,
    pub title: String,
    pub detail: String,
    pub action: String,
}

/// Gives the shared cache of earlier versions to the builds that used it, each its own: the build
/// played last takes it (a rename), the others get a copy that shares its blocks (reflinks: no
/// space); where the filesystem cannot share blocks, they start with an empty one instead of a full
/// copy. Builds that never ran start empty.
pub fn split_cache_command(l: &Laurel) -> Option<Cmd> {
    l.shared_cache()?;
    let last_played = |b: &Build| {
        let logs = std::fs::read_dir(l.logs(b)).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("run-")).map(|e| util::mtime(e.path())).fold(0.0, f64::max);
        meta(l, b)["last_played"].as_f64().unwrap_or(0.0).max(logs)
    };
    let mut played: Vec<(f64, String)> = l.cfg.builds.iter().map(|b| (last_played(b), b.id.clone())).filter(|(t, _)| *t > 0.0).collect();
    played.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let mut ids: Vec<String> = played.into_iter().map(|(_, id)| id).collect();
    if ids.is_empty() {
        ids.push(l.current().map(|b| b.id.clone()).unwrap_or_else(|| "xmem".into()));
    }
    let last = ids.pop().unwrap();
    let body = r#"set -e
cd "$1"; last="$2"; shift 2
for id in "$@"; do
  [ -e "$id" ] && continue
  echo "$id: a copy of the shared cache (its blocks are shared: no extra space)"
  if cp -a --reflink=always shared "$id.part" 2>/dev/null; then mv "$id.part" "$id"
  else rm -rf "$id.part"; echo "$id: this filesystem cannot share blocks, so it starts with an empty cache"; fi
done
if [ -e "$last" ]; then mv shared shared.old; echo "$last has a cache already: the shared one is kept as shared.old (Clean up)"
else mv shared "$last"; echo "$last: the shared cache, as it was"; fi
# the driver's compiled shaders were in xmem's local/ for every build: each that ran gets them
for id in "$last" "$@"; do
  for pair in mesa-cache:mesa vkd3d-cache:vkd3d; do
    from="$XMEM_LOCAL/${pair%%:*}"; to="$id/driver/${pair##*:}"
    [ -d "$from" ] && [ -d "$id" ] && [ ! -e "$to" ] || continue
    mkdir -p "$id/driver"
    cp -a --reflink=always "$from" "$to" 2>/dev/null && echo "$id: the driver's compiled shaders (${pair##*:})" || rm -rf "$to"
  done
done
echo "every build has a cache of its own now""#;
    let mut argv = vec!["bash".into(), "-c".into(), body.into(), "laurel".into(), l.home.join("cache").display().to_string(), last];
    argv.extend(ids);
    Some(Cmd { argv, env: vec![("XMEM_LOCAL".into(), l.xmem().join("local").display().to_string())], cwd: l.home.clone() })
}

pub fn checks(l: &Laurel, b: &Build) -> Vec<CheckRow> {
    let kind = runtime::kind(l, b);
    if kind == runtime::Kind::Plain {
        return nv_checks(l, b);
    }
    let own = kind == runtime::Kind::Own;
    let row = |key: &str, ok: bool, title: &str, detail: String, action: &str| CheckRow { key: key.into(), ok, title: title.into(), detail, action: action.into() };
    let mut out = vec![];
    let x = runtime::root(l, b);
    if !x.join("run.sh").exists() {
        out.push(row("runtime", false, "Runtime", format!("no xmem at {}", util::tilde(&x)), "Get xmem"));
        return out;
    }
    let built = built_at(&x);
    // xmem's parts in use; those turned off (Runtime) are named
    // (the wineserver part only counts with the system's Wine: a Proton brings its own)
    let system = run_conf(l).lines().any(|x| x.trim() == "USE_SYSTEM_WINE=1");
    let off: Vec<&str> = [("radv", "RADV"), ("vkd3d", "vkd3d-proton"), ("wineserver", "wineserver")]
        .into_iter()
        .filter(|(k, _)| !runtime::xmem_part(l, k) && (*k != "wineserver" || system))
        .map(|(_, n)| n)
        .collect();
    let radv_missing = off.contains(&"RADV") && runtime::system_radv().is_none();
    let detail = if own && !built {
        "its own runtime (its patches) is not set up yet".to_string()
    } else if !runtime_stale(&x).is_empty() {
        format!("{} built from older patches than it has now: Set up builds it again", runtime_stale(&x).join(" and "))
    } else if own {
        "its own runtime: RADV, vkd3d-proton and Wine with its patches".into()
    } else if !built {
        "xmem is not set up yet".to_string()
    } else if radv_missing {
        "xmem's RADV is off, but no system RADV (vulkan-radeon) is installed".into()
    } else if off.is_empty() {
        "xmem: patched RADV, vkd3d-proton, prefix".into()
    } else {
        format!("xmem · stock {} (Settings → Runtime)", off.join(", "))
    };
    let stale = built && !runtime_stale(&x).is_empty();
    out.push(row("runtime", built && !radv_missing && !stale, "Runtime", detail, if !built || stale {
        "Set up"
    } else if radv_missing {
        ""
    } else {
        // always a button: a runtime that looks ready can still miss a part a script asks for
        // (its SDK, vkd3d-proton), and the advice for that sends people here
        "Set up again"
    }));
    let conf = run_conf(l);
    if conf.lines().any(|line| line.trim() == "USE_SYSTEM_WINE=1") {
        let ver = system_wine();
        // As tools/play-wine.sh decides: a patched wineserver is used only when one was built and
        // its version matches. setup.sh builds none when xmem's wine.patch does not apply to this Wine
        // (11.x after the mapped-view refactor) and the game then runs on Wine's own; that is not an error.
        let built = x.join("deps/wineserver/server/wineserver").exists();
        let server = read(x.join("deps/wineserver/version")).trim().to_string();
        let (ok, detail) = if ver.is_empty() {
            (false, "no wine found".to_string())
        } else if !runtime::xmem_part(l, "wineserver") {
            (true, format!("{ver} with its own wineserver (xmem's is off)"))
        } else if !built {
            (true, format!("{ver} with its own wineserver (xmem's patch is not used for this Wine)"))
        } else if server == ver {
            (true, format!("{ver} with {} wineserver", if own { "its own" } else { "xmem's" }))
        } else {
            (false, format!("{ver}: xmem's wineserver is for {}", if server.is_empty() { "an unknown Wine" } else { &server }))
        };
        // GE-Proton 11-15 is the recommended Wine: offered when it is not the one in use
        let (detail, action) = match (ok, runtime::ge()) {
            (true, _) => (format!("{detail} · recommended: GE-Proton 11-15 or newer (its wineserver has xmem's change)"), runtime::ge_action()),
            _ => (detail, "Set up".to_string()),
        };
        out.push(row(if action == "Set up" { "wine" } else { "ge" }, ok, "Wine", detail, &action));
    } else {
        let proton = conf_value(&conf, "PROTON").and_then(|p| Path::new(&p).file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_else(|| "auto".into());
        if let Some(tag) = runtime::ge_update(l) {
            out.push(row("geupdate", true, "Wine", format!("Proton: {} · {} is out (download about 600 MB; your prefix moves to it)", runtime::ge_pretty(proton.trim_end_matches("-x86_64")), runtime::ge_pretty(&tag)), &format!("Update to {}", runtime::ge_pretty(&tag))));
        } else if runtime::ge_ok(&proton) {
            out.push(row("wine", true, "Wine", format!("Proton: {proton} (its wineserver has xmem's change)"), ""));
        } else {
            out.push(row("ge", true, "Wine", format!("Proton: {proton} · recommended: GE-Proton 11-15 or newer (its wineserver has xmem's change)"), &runtime::ge_action()));
        }
    }
    let pre = runtime::prefix(l);
    let pok = runtime::prefix_ready(l);
    out.push(row("prefix", pok, "Prefix", if pok { util::tilde(&pre) } else { format!("{}: not made or without its DLLs", util::tilde(&pre)) }, if pok { "" } else { "Make" }));
    game_and_build(l, b, &mut out);
    out
}

/// The rows both paths have: the game, the build, shaders and pipelines.
fn game_and_build(l: &Laurel, b: &Build, out: &mut Vec<CheckRow>) {
    let row = |key: &str, ok: bool, title: &str, detail: String, action: &str| CheckRow { key: key.into(), ok, title: title.into(), detail, action: action.into() };
    let game = l.game();
    let (_, gexe, _) = model::game_info(&game);
    let gok = !l.cfg.game_dir.is_empty() && game.join(&gexe).exists();
    out.push(row("game", gok, "Game", if gok { util::tilde(&game) } else { "choose your dump".into() }, if gok { "" } else { "Choose" }));
    let exe = l.exe(b);
    let have = exe.exists();
    let detail = if have {
        format!("built {}", chrono::DateTime::from_timestamp(util::mtime(&exe) as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%d %b %H:%M").to_string()).unwrap_or_default())
    } else {
        "not built yet".into()
    };
    // an exe of one's own: built by its owner, only run here
    if b.kind == "exe" {
        let when = detail.trim_start_matches("built ").to_string();
        out.push(row("build", have, "Build", if have { format!("your exe, from {when}: {}", util::tilde(&exe)) } else { format!("{} is not there: build it, or choose it again under Builds", util::tilde(&exe)) }, ""));
    } else if !crate::advice::has("cargo") {
        out.push(row("build", have, "Build", crate::advice::install("cargo"), ""));
    } else if !crate::advice::has("cargo-xwin") {
        out.push(row("xwin", have, "Build", "cargo-xwin is not installed (it builds for Windows): Install runs `cargo install --locked cargo-xwin`".into(), "Install"));
    } else {
        out.push(row("build", have, "Build", detail, if have { "Rebuild" } else { "Build" }));
    }
    if !has_prepare(l, b) {
        out.push(row("shaders", true, "Shaders", "made by the game as it starts (this build has no step for it ahead)".into(), ""));
        return;
    }
    let sh = have && shaders_ready(l, b);
    let earlier = std::fs::read_dir(l.cache(b).join("shaders")).map(|mut r| r.next().is_some()).unwrap_or(false);
    let (ok, detail) = if sh {
        (true, "all translated for this build".to_string())
    } else if earlier {
        (true, "from earlier runs of this build: what is new is translated as you play".to_string())
    } else {
        (false, "nothing translated yet: the first run stutters".to_string())
    };
    out.push(row("shaders", ok, "Shaders", detail, if sh { "Redo" } else { "Prepare" }));
    let (known, made, book) = pipelines(l, b);
    let new_build = meta(l, b)["pipelines_new_build"].as_bool() == Some(true);
    // a new build often has a new translator: its pipelines then start over (in a folder of their own)
    let short = known > 0 && made < known * 9 / 10;
    let detail = if new_build {
        "new build since the last run: if its shader translator changed, its pipelines start over (stutter at first): Warm makes them".to_string()
    } else if known > 0 {
        format!("{} of {} made ahead{}", made.min(known), known, if short { ": Warm recommended (a new build starts over when its translator changed)" } else { "" })
    } else if made > 0 {
        format!("{made} made ahead")
    } else {
        "none made ahead".into()
    };
    let detail = match (book > 0, used_list(l, b)) {
        _ if new_build || short => detail,
        (true, true) => format!("{detail} · book {}", util::human(book)),
        (true, false) => format!("{detail} · book {}: Warm makes all of it", util::human(book)),
        _ => format!("{detail} · nothing recorded"),
    };
    out.push(row("warm", (made > 0 && !short && !new_build) || book == 0, "Pipelines", detail, if book > 0 { "Warm" } else { "" }));
}

/// No xmem (NVIDIA, or AMD with Proton only): Proton, the launcher, the shader compiler, then what
/// every build has.
fn nv_checks(l: &Laurel, b: &Build) -> Vec<CheckRow> {
    let row = |key: &str, ok: bool, title: &str, detail: String, action: &str| CheckRow { key: key.into(), ok, title: title.into(), detail, action: action.into() };
    let mut out = vec![];
    // one row for Proton and how it is started (the panel has room for seven)
    let umu = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("umu-run").is_file()));
    let via = if umu { "umu-run" } else { "proton run (umu-launcher is the usual way)" };
    match runtime::nv_proton(l) {
        Some(p) if runtime::nvidia(l) && runtime::cachyos(&p) => out.push(row("ge", false, "Proton", format!("{}: crashed in NVIDIA's shader compiler before; GE-Proton 11-15 is the default", p.file_name().unwrap_or_default().to_string_lossy()), &runtime::ge_action())),
        Some(p) if runtime::ge_update(l).is_some() => out.push(row("geupdate", true, "Proton", format!("{} · {} is out (download about 600 MB; your prefix moves to it)", runtime::ge_pretty(p.file_name().unwrap_or_default().to_string_lossy().trim_end_matches("-x86_64")), runtime::ge_pretty(&runtime::ge_update(l).unwrap_or_default())), &format!("Update to {}", runtime::ge_pretty(&runtime::ge_update(l).unwrap_or_default())))),
        Some(p) if p.file_name().is_some_and(|n| runtime::ge_ok(&n.to_string_lossy())) => out.push(row("proton", true, "Proton", format!("{} · {via}", p.file_name().unwrap_or_default().to_string_lossy()), "")),
        Some(p) => out.push(row("ge", true, "Proton", format!("{} · {via} · recommended: GE-Proton 11-15 or newer", p.file_name().unwrap_or_default().to_string_lossy()), &runtime::ge_action())),
        None => out.push(row("ge", false, "Proton", format!("none installed: {} (about 600 MB) into Steam's compatibility tools", runtime::ge_action()), &runtime::ge_action())),
    }
    let dxc = runtime::dxc_ready(l);
    out.push(row("dxc", dxc, "Compiler", if dxc { "DirectX shader compiler in place".into() } else { "the DirectX shader compiler is needed".into() }, if dxc { "" } else { "Get" }));
    out.push(row("prefix", true, "Prefix", util::tilde(runtime::prefix(l)), ""));
    if runtime::nvidia(l) && !runtime::fits(l, b) {
        out.push(row("nvbuild", false, "Build", "no NVIDIA build yet".into(), "Get one"));
        return out;
    }
    game_and_build(l, b, &mut out);
    out
}

#[cfg(test)]
mod conf_tests {
    use super::*;
    #[test]
    fn quoting_round_trips() {
        for v in ["/usr/share/steam/compatibilitytools.d/proton-cachyos-slr", "/home/x/Steam/GE-Proton Latest", "it's", ""] {
            let conf = format!("A=1\nPROTON={}\nB=2\n", sh_quote(v));
            assert_eq!(conf_value(&conf, "PROTON").as_deref(), Some(v));
        }
        assert_eq!(sh_quote("/a/b"), "/a/b");
        assert_eq!(sh_quote("/a/b c"), "'/a/b c'");
    }
    #[test]
    fn repair_only_touches_unquoted_spaces() {
        let re = regex::Regex::new(r"(?m)^(GAME|PROTON)=([^'\x22\n]*[ \t][^\n]*?)[ \t]*$").unwrap();
        let fix = |t: &str| re.replace_all(t, |c: &regex::Captures| format!("{}={}", &c[1], sh_quote(c[2].trim()))).to_string();
        assert_eq!(fix("PROTON=/s/GE-Proton Latest\nGAME=/g\n"), "PROTON='/s/GE-Proton Latest'\nGAME=/g\n");
        assert_eq!(fix("PROTON='/s/a b'\nGAME=/g\nX=a b\n"), "PROTON='/s/a b'\nGAME=/g\nX=a b\n");
    }
}

#[cfg(test)]
mod branch_tests {
    use super::*;

    /// A branch added on the remote shows after an update check; switching follows it (updates
    /// then compare with it); local changes stop a switch and are kept.
    #[test]
    fn branches_follow_the_remote() {
        let dir = std::env::temp_dir().join(format!("laurel-branch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let git = |cwd: &Path, args: &[&str]| {
            let o = Command::new("git").arg("-C").arg(cwd).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"]).args(args).output().unwrap();
            assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        };
        let (work, origin, clone) = (dir.join("work"), dir.join("origin.git"), dir.join("clone"));
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "-q"]);
        std::fs::write(work.join("a"), "1").unwrap();
        git(&work, &["add", "a"]);
        git(&work, &["commit", "-qm", "one"]);
        git(&dir, &["clone", "-q", "--bare", work.to_str().unwrap(), origin.to_str().unwrap()]);
        git(&dir, &["clone", "-q", origin.to_str().unwrap(), clone.to_str().unwrap()]);
        assert_eq!(branches(&clone).0, vec!["main".to_string()]);
        // a new branch on the remote, with a commit
        git(&work, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(work.join("a"), "2").unwrap();
        git(&work, &["commit", "-qam", "two"]);
        git(&work, &["push", "-q", origin.to_str().unwrap(), "feature"]);
        check_update(&clone);
        assert!(branches(&clone).0.contains(&"feature".to_string()), "{:?}", branches(&clone).0);
        // switch: followed from then on
        let run = |c: Cmd| Command::new(&c.argv[0]).args(&c.argv[1..]).current_dir(&c.cwd).output().unwrap();
        assert!(run(branch_command(&clone, "feature", vec![])).status.success());
        assert_eq!(branches(&clone).1, "feature");
        assert_eq!(std::fs::read_to_string(clone.join("a")).unwrap(), "2");
        std::fs::write(work.join("a"), "3").unwrap();
        git(&work, &["commit", "-qam", "three"]);
        git(&work, &["push", "-q", origin.to_str().unwrap(), "feature"]);
        assert_eq!(check_update(&clone).map(|u| (u.0, u.2)), Some((1, false)), "one new commit on feature, not of the runtime");
        assert!(runtime_file("patches/vkd3d.patch") && runtime_file("run.sh") && runtime_file("tools/play-wine.sh"));
        assert!(!runtime_file("crates/victory-gpu/src/um.rs") && !runtime_file("build.sh") && !runtime_file("README.md"));
        // a Laurel patch applied in the repo is not someone's change: off for the switch, on after
        std::fs::write(clone.join("b"), "x\n").unwrap();
        git(&clone, &["add", "b"]);
        git(&clone, &["commit", "-qm", "b"]);
        let patch = dir.join("p.patch");
        std::fs::write(&patch, "--- a/b\n+++ b/b\n@@ -1 +1,2 @@\n x\n+laurel\n").unwrap();
        git(&clone, &["apply", patch.to_str().unwrap()]);
        git(&work, &["checkout", "-q", "main"]);
        git(&clone, &["branch", "-q", "--set-upstream-to=origin/feature"]);
        let o = run(branch_command(&clone, "feature", vec![patch.display().to_string()]));
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
        assert_eq!(std::fs::read_to_string(clone.join("b")).unwrap(), "x\nlaurel\n", "the patch is on again");
        git(&clone, &["checkout", "-q", "b"]);
        // local changes: no switch, and they stay
        std::fs::write(clone.join("a"), "mine").unwrap();
        let o = run(branch_command(&clone, "main", vec![]));
        assert!(!o.status.success() && String::from_utf8_lossy(&o.stdout).contains("local changes"));
        assert_eq!(std::fs::read_to_string(clone.join("a")).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod stale_tests {
    use super::*;

    /// A part built from the patches setup.sh has: not stale; its patch changed since: stale.
    #[test]
    fn runtime_parts_built_from_older_patches() {
        let root = std::env::temp_dir().join(format!("laurel-stale-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("patches")).unwrap();
        std::fs::create_dir_all(root.join("deps/mesa/.git")).unwrap();
        std::fs::write(root.join("setup.sh"), "MESA=(https://x/mesa.git mesa-26.3.1)\n").unwrap();
        std::fs::write(root.join("patches/mesa.patch"), "one").unwrap();
        // as setup.sh stamps it: the pin, then sha256sum of the patch ("<hash>  -")
        let stamp = |patch: &str| format!("mesa-26.3.1 {:x}  -\n", Sha256::digest(patch.as_bytes()));
        std::fs::write(root.join("deps/mesa/.git/um-stamp"), stamp("one")).unwrap();
        assert!(runtime_stale(&root).is_empty());
        std::fs::write(root.join("patches/mesa.patch"), "two").unwrap();
        assert_eq!(runtime_stale(&root), vec!["Mesa (RADV)"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod reap_tests {
    use super::*;

    /// A Wine session left in a namespace of its own, its prefix under Laurel's folder: ended.
    /// (LAUREL_WINE_TEST=1: makes a prefix with the system's Wine.)
    #[test]
    fn ends_wine_left_in_a_namespace() {
        if std::env::var_os("LAUREL_WINE_TEST").is_none() {
            return;
        }
        let home = std::env::temp_dir().join(format!("laurel-reap-test-{}", std::process::id()));
        let pfx = home.join("prefixes/t");
        std::fs::create_dir_all(&pfx).unwrap();
        let wine = |args: &[&str]| Command::new("wine").args(args).env("WINEPREFIX", &pfx).env("WINEDEBUG", "-all").env("WINEDLLOVERRIDES", "mscoree,mshtml=d").stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap();
        wine(&["wineboot", "-u"]);
        let _ = Command::new("wineserver").arg("-w").env("WINEPREFIX", &pfx).status();
        // as a game leaves it: Wine in a user namespace of its own
        let mut left = Command::new("unshare")
            .args(["-rnm", "--propagation", "private", "wine", "ping", "-n", "120", "127.0.0.1"])
            .env("WINEPREFIX", &pfx)
            .env("WINESERVER", "/usr/bin/wineserver")
            .env("WINEDEBUG", "-all")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(6));
        // the Windows process itself (a shell's command line may hold the same words)
        let alive = || Command::new("pgrep").args(["-f", r"^C:\\windows\\system32\\ping\.exe -n 120"]).status().is_ok_and(|s| s.success());
        assert!(alive());
        let l = Laurel { home: home.clone(), cfg: Default::default() };
        assert!(reap(&l) >= 1);
        for _ in 0..20 {
            if !alive() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        assert!(!alive(), "still running");
        let _ = left.wait();
        let _ = std::fs::remove_dir_all(&home);
    }
}

#[cfg(test)]
mod gamescope_tests {
    /// This PC's gamescope: its options are read from its help, as a word each.
    #[test]
    fn reads_options() {
        if crate::advice::has("gamescope") {
            assert!(super::gamescope_has("-W"));
            assert!(!super::gamescope_has("--no-such-option"));
        }
    }
}

#[cfg(test)]
mod hud_tests {
    use super::*;

    /// A run's scope left behind (processes in a Laurel prefix, no game) is stopped; another's stays.
    /// Starts real user scopes: only with LAUREL_SCOPE_TEST=1.
    #[test]
    fn stale_scopes_stopped() {
        if std::env::var("LAUREL_SCOPE_TEST").as_deref() != Ok("1") {
            return;
        }
        let home = std::env::temp_dir().join(format!("laurel-scope-{}", std::process::id()));
        std::fs::create_dir_all(home.join("prefixes/x")).unwrap();
        let l = Laurel { home: home.clone(), cfg: Default::default() };
        let start = |unit: &str, prefix: &Path| {
            Command::new("systemd-run").args(["--user", "--scope", "--collect", "-q", "--unit", unit, "--", "sleep", "120"]).env("WINEPREFIX", prefix).spawn().unwrap()
        };
        let mut ours = start("um-play-990001", &home.join("prefixes/x"));
        let mut other = start("um-play-990002", Path::new("/tmp/not-laurel"));
        std::thread::sleep(std::time::Duration::from_secs(1));
        let stopped = stop_stale_scopes(&l);
        assert_eq!(stopped, vec!["um-play-990001.scope".to_string()]);
        let _ = Command::new("systemctl").args(["--user", "stop", "um-play-990002.scope"]).status();
        let _ = (ours.wait(), other.wait());
        let _ = std::fs::remove_dir_all(&home);
    }

    /// An "FSR 3 …" choice runs as xmem's preset with FSR 3.1 asked for; an FSR 4 one as it was.
    #[test]
    fn fsr3_choice_vars() {
        let mut b = Build::default();
        b.values.insert("VICTORY_FSR_4K".into(), "3:balanced".into());
        let v = vars(&b);
        assert!(v.contains(&("VICTORY_FSR_4K".into(), "balanced".into())));
        assert!(v.contains(&("VICTORY_FSR_VERSION".into(), "3".into())));
        b.values.insert("VICTORY_FSR_4K".into(), "quality".into());
        let v = vars(&b);
        assert!(v.contains(&("VICTORY_FSR_4K".into(), "quality".into())));
        assert!(!v.iter().any(|(k, _)| k == "VICTORY_FSR_VERSION"));
    }

    /// RDNA 3/4 by KFD's gfx target or by PCI id: FSR 4; RDNA 2 or another vendor: FSR 3; nothing read: 4.
    #[test]
    fn fsr_by_gpu() {
        let sys = std::env::temp_dir().join(format!("laurel-gpu-{}", std::process::id()));
        let node = |n: &str, gfx: &str| {
            let d = sys.join("class/kfd/kfd/topology/nodes").join(n);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("properties"), format!("simd_count 128\ngfx_target_version {gfx}\n")).unwrap();
        };
        let card = |n: &str, vendor: &str, id: &str| {
            let d = sys.join("class/drm").join(n).join("device");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("vendor"), format!("{vendor}\n")).unwrap();
            std::fs::write(d.join("device"), format!("{id}\n")).unwrap();
        };
        assert_eq!(fsr_of_gpus(&sys), 4);
        node("0", "0");
        node("1", "100300");
        assert_eq!(fsr_of_gpus(&sys), 3);
        // RDNA 3 runs FSR 4 too
        node("2", "110000");
        assert_eq!(fsr_of_gpus(&sys), 4);
        let _ = std::fs::remove_dir_all(&sys);
        card("card0", "0x10de", "0x2684");
        assert_eq!(fsr_of_gpus(&sys), 3);
        card("card1", "0x1002", "0x7550");
        assert_eq!(fsr_of_gpus(&sys), 4);
        let _ = std::fs::remove_dir_all(&sys);
    }

    /// Old pipeline folders: all but the one in use and those of builds kept for turning a PR back.
    #[test]
    fn old_pipeline_folders() {
        let home = std::env::temp_dir().join(format!("laurel-prune-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let mut l = Laurel { home: home.clone(), cfg: Default::default() };
        let b = Build { id: "b".into(), kind: "repo".into(), source: home.join("src").display().to_string(), ..Default::default() };
        l.cfg.builds.push(b.clone());
        let pipes = l.cache(&b).join("pipelines");
        for n in ["native-x-now", "native-x-pr", "native-x-old"] {
            std::fs::create_dir_all(pipes.join(n).join("00")).unwrap();
        }
        // nothing while the folder in use is not known (a new build not run yet)
        assert!(old_pipelines(&l, &b).is_empty());
        std::fs::create_dir_all(l.state_dir(&b).join("exes")).unwrap();
        std::fs::write(l.state_dir(&b).join("exes/k1.exe"), "kept").unwrap();
        set_meta(&l, &b, &[("native_dir", json!("native-x-now")), ("native_for", json!({"k1": "native-x-pr", "gone": "native-x-old"}))]);
        assert_eq!(old_pipelines(&l, &b), vec![pipes.join("native-x-old")]);
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A warm's fingerprint names the build's folder: a new build whose translator did not change
    /// is known to use the folder it had (no warning), and a run that loaded pipelines from the one
    /// folder there is uses that one.
    #[test]
    fn folder_from_warm_and_restored_run() {
        let home = std::env::temp_dir().join(format!("laurel-fp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let mut l = Laurel { home: home.clone(), cfg: Default::default() };
        let exe = home.join("game.exe");
        let b = Build { id: "b".into(), kind: "repo".into(), source: home.join("src").display().to_string(), exe: exe.display().to_string(), ..Default::default() };
        l.cfg.builds.push(b.clone());
        let pipes = l.cache(&b).join("pipelines");
        let folder = pipes.join("native-x-84a89d9d99fa0e16");
        std::fs::create_dir_all(folder.join("00")).unwrap();
        std::fs::write(folder.join("00/a.pso"), vec![0u8; 100]).unwrap();
        // a new build: not known yet
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&exe, "new").unwrap();
        set_meta(&l, &b, &[("pipelines_new_build", json!(true)), ("native_dir", Value::Null)]);
        note_warm_line(&l, &b, "94197 pipelines known, 94197 made before (84a89d9d99fa0e16), 0 bad, 0 refused by the host; 0 to make, 13 processes");
        let m = meta(&l, &b);
        assert_eq!(m["native_dir"].as_str(), Some("native-x-84a89d9d99fa0e16"));
        assert_eq!(m["pipelines_new_build"].as_bool(), Some(false));
        assert_eq!(m["pipelines_on_disk"].as_u64(), Some(1));
        // a run that only loaded what it had, after another new build
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&exe, "newer").unwrap();
        set_meta(&l, &b, &[("native_dir", Value::Null), ("native_for", json!({}))]);
        std::fs::create_dir_all(l.logs(&b)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(l.logs(&b).join("run-1.log"), "INFO victory_gpu::pipeline::prepared: native pipelines restored n=64\n").unwrap();
        count_native(&l, &b, false);
        assert_eq!(meta(&l, &b)["native_dir"].as_str(), Some("native-x-84a89d9d99fa0e16"));
        assert_eq!(meta(&l, &b)["pipelines_new_build"].as_bool(), Some(false));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// The folder a warm or run writes to is the build's: the one whose subfolders changed last.
    #[test]
    fn folder_written_last() {
        let dir = std::env::temp_dir().join(format!("laurel-written-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for n in ["native-a", "native-b"] {
            std::fs::create_dir_all(dir.join(n).join("00")).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
        // a pipeline made in a's subfolder: a's newer, though b's own folder was made last
        std::fs::write(dir.join("native-a/00/x.pso"), "p").unwrap();
        assert_eq!(newest_written(&dir).map(|(d, _)| d), Some(dir.join("native-a")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The pipeline folder a run used, read from its log: the last one named.
    #[test]
    fn native_folder_from_log() {
        let log = "WARN native pipeline missed at first use name=\"0b47\" file=Z:\\home\\x\\cache\\xmem\\pipelines\\native-shadow-bounds-1+cull-write-pages-1-3b7fe1b9825b965b\\0b\\0b47.pso\n\
                   WARN native pipeline missed at first use name=\"8b22\" file=Z:\\home\\x\\cache\\xmem\\pipelines\\native-shadow-bounds-1+cull-write-pages-1-84a89d9d99fa0e16\\8b\\8b22.pso\n";
        assert_eq!(native_named(log).as_deref(), Some("native-shadow-bounds-1+cull-write-pages-1-84a89d9d99fa0e16"));
        assert_eq!(native_named("nothing here"), None);
    }

    fn info(fg: u32) -> HudInfo {
        HudInfo { fg, fsr_fg: false, upscaling: "FSR 4 Quality".into(), render: "1707x960".into(), output: "2560x1440".into(), cap: "30 fps".into(), build: "xmem".into(), console: "Series X".into(), rt: true }
    }

    /// Every level shows the picture (render and output size, upscaling, frame generation); the
    /// game's own numbers and procmem's wrong one are where they belong.
    #[test]
    fn hud_levels() {
        let (stats, logs) = (Path::new("/bin/sh"), Path::new("/x/logs"));
        for level in ["minimal", "standard", "detailed", "full"] {
            let off = hud_config(level, stats, logs, &info(0));
            assert!(off.contains("custom_text=FG: off\n"), "{level}");
            // settings are plain text: only the game's live numbers run a command
            assert!(!off.contains("exec=echo"), "{level}");
            assert!(off.contains("1707x960") && off.contains("2560x1440"), "{level}");
            assert!(!off.contains("procmem"), "{level}");
            let on = hud_config(level, stats, logs, &info(3));
            assert!(on.contains("exec=/bin/sh fg /x/logs 3\n"), "{level}");
            assert_eq!(on.contains("custom_text=Draws"), level == "detailed" || level == "full", "{level}");
            assert_eq!(on.contains("Game mem"), level != "minimal", "{level}");
        }
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    /// The shared cache of earlier versions: the build played last takes it, one played before gets a
    /// copy (or, where blocks cannot be shared, an empty one), one never played starts empty and is
    /// not credited with the others' pipelines.
    #[test]
    fn shared_cache_is_split_by_build() {
        let dir = std::env::temp_dir().join(format!("laurel-split-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let native = dir.join("cache/shared/pipelines/native-1-abc/ab");
        std::fs::create_dir_all(&native).unwrap();
        std::fs::write(native.join("k.pso"), [0u8; 100]).unwrap();
        std::fs::write(dir.join("cache/shared/pipelines/known-pipelines.bin"), [1u8; 10]).unwrap();
        let mut l = Laurel { home: dir.clone(), cfg: Default::default() };
        for (id, played) in [("old", Some(1.0)), ("last", Some(2.0)), ("new", None)] {
            l.cfg.builds.push(Build { id: id.into(), name: id.into(), ..Default::default() });
            let b = l.cfg.builds.last().unwrap().clone();
            if let Some(t) = played {
                set_meta(&l, &b, &[("last_played", json!(t)), ("native_dir", json!("native-1-abc")), ("pipelines_on_disk", json!(1))]);
            }
        }
        // until it is split, every build uses the shared one
        assert_eq!(l.cache(&l.cfg.builds[2]), dir.join("cache/shared"));
        let c = split_cache_command(&l).unwrap();
        assert_eq!(c.argv[5], "last");
        assert!(Command::new(&c.argv[0]).args(&c.argv[1..]).current_dir(&c.cwd).status().unwrap().success());
        assert!(l.shared_cache().is_none());
        let (old, last, new) = (&l.cfg.builds[0], &l.cfg.builds[1], &l.cfg.builds[2]);
        assert_eq!(l.cache(last), dir.join("cache/last"));
        assert!(dir.join("cache/last/pipelines/known-pipelines.bin").exists());
        assert_eq!(pipelines(&l, last).1, 1);
        // a copy where the filesystem shares blocks, else nothing (it starts empty)
        assert_eq!(dir.join("cache/old").exists(), dir.join("cache/old/pipelines/native-1-abc/ab/k.pso").exists());
        let _ = old;
        assert_eq!(pipelines(&l, new), (0, 0, 0));
        // a never-played build credited with the shared folder before is cleared
        set_meta(&l, new, &[("native_dir", json!("native-1-abc")), ("pipelines_on_disk", json!(5))]);
        count_native(&l, new, false);
        assert!(meta(&l, new)["native_dir"].is_null());
        count_native(&l, last, false);
        assert_eq!(meta(&l, last)["pipelines_on_disk"], json!(1));
        assert!(split_cache_command(&l).is_none(), "once");
        // the driver's caches are the build's own too
        let env: Vec<String> = pairs(&l, last);
        assert!(env.contains(&format!("MESA_SHADER_CACHE_DIR={}", dir.join("cache/last/driver/mesa").display())));
        assert!(env.iter().any(|p| p == "MESA_SHADER_CACHE_MAX_SIZE=8G"));
        // a build that leaves its pipelines to the driver: counted from warm-done.txt, current
        // fingerprint only; a second warm with nothing to make keeps the count
        std::fs::create_dir_all(dir.join("cache/new/pipelines")).unwrap();
        std::fs::write(dir.join("cache/new/pipelines/warm-done.txt"), "old/kept a\nold/kept b\nfp1/kept c\nfp1/kept d\nfp1/kept e\n").unwrap();
        count_native(&l, new, true);
        assert_eq!(pipelines(&l, new).1, 3);
        note_warm_line(&l, new, "83548 pipelines known, 3 made before (fp1/kept), 0 bad; 0 to make");
        assert_eq!(pipelines(&l, new).0, 83548);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod renamed_fork_tests {
    use super::*;

    /// A fork that renamed VIctory (larp): found in repos/, built as its own package, its switches
    /// read under Laurel's names and given back under its own, and no shaders/warm steps it lacks.
    #[test]
    fn larp_style_fork() {
        let home = std::env::temp_dir().join(format!("laurel-renamed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let src = home.join("repos/larp-amd");
        std::fs::create_dir_all(src.join("apps/larp/src")).unwrap();
        std::fs::create_dir_all(src.join("crates/larp-gpu/src")).unwrap();
        std::fs::write(src.join("Cargo.toml"), "[workspace]\n").unwrap();
        std::fs::write(src.join(".larp-root"), "marker").unwrap();
        std::fs::write(src.join("apps/larp/Cargo.toml"), "[package]\nname = \"larp\"\n").unwrap();
        std::fs::write(src.join("apps/larp/src/main.rs"), "enum Command {\n    Inspect {\n    },\n    Run {\n    },\n    Config,\n}\n").unwrap();
        std::fs::write(src.join("crates/larp-gpu/src/frame.rs"), "// How long a frame waits.\nlet ms = std::env::var(\"LARP_FRAME_INTERVAL_MS\").unwrap_or_else(|_| \"16\".into());\n").unwrap();
        assert!(model::is_repo(&src));
        assert_eq!(model::app_name(&src), "larp");
        assert_eq!(model::bin_name(&src), "larp");
        assert_eq!(model::switch_prefix(&src), "LARP_");
        assert!(!model::has_command(&src, "Warm") && model::has_command(&src, "Run"));

        let mut l = Laurel { home: home.clone(), cfg: Default::default() };
        l.cfg.game_dir = "/games/dump".into();
        assert_eq!(l.discover().len(), 1);
        let b = l.cfg.builds[0].clone();
        assert_eq!((b.kind.as_str(), b.name.as_str()), ("repo", "larp-amd"));
        assert!(l.exe(&b).ends_with("target/x86_64-pc-windows-msvc/release/larp.exe"));
        assert!(!has_prepare(&l, &b));
        assert!(!book_auto(&l, &b), "larp has no pipeline book");
        // the overlay says larp's upscaler, its output and its render size (to 16 pixels, as larp)
        let mut hb = b.clone();
        hb.values.insert("VICTORY_UPSCALER".into(), "fsr:0.58".into());
        hb.values.insert("VICTORY_RESOLUTION".into(), "2560x1440".into());
        let hud = HudInfo::of(&l, &hb);
        assert_eq!((hud.upscaling.as_str(), hud.render.as_str(), hud.output.as_str()), ("FSR Balanced", "1488x832", "2560x1440"));
        hb.values.insert("VICTORY_UPSCALER".into(), "off".into());
        assert_eq!(HudInfo::of(&l, &hb).upscaling, "the game's");
        // a diag build (the diagnostics feature) is not played: Build makes the release one
        std::fs::write(src.join("Cargo.toml"), "[workspace]\n[profile.diag]\ninherits = \"release\"\n").unwrap();
        let diag = src.join("target/x86_64-pc-windows-msvc/diag/larp.exe");
        std::fs::create_dir_all(diag.parent().unwrap()).unwrap();
        std::fs::write(&diag, "").unwrap();
        assert!(l.exe(&b).ends_with("release/larp.exe"));
        let argv = command(&l, &b, "build").map(|c| c.argv).unwrap_or_default();
        assert!(argv.contains(&"--release".to_string()) && !argv.iter().any(|a| a == "diagnostics"), "{argv:?}");
        // unless the development build is chosen for it
        let dev = Build { diag: true, ..b.clone() };
        assert!(l.exe(&dev).ends_with("diag/larp.exe"));
        let argv = command(&l, &dev, "build").map(|c| c.argv).unwrap_or_default();
        assert!(argv.windows(2).any(|w| w == ["--profile", "diag"]) && argv.contains(&"diagnostics".to_string()), "{argv:?}");

        let cat = model::scan_catalog(&src, &home.join("catalog.json"));
        let (doc, default, group) = &cat["VICTORY_FRAME_INTERVAL_MS"];
        assert_eq!((doc.as_str(), default.as_str(), group.as_str()), ("How long a frame waits.", "16", "Graphics · frame"));

        let out = own_names(&l, &b, vec!["VICTORY_CACHE_DIR=C:\\c".into(), "PREFIX=/p".into()]);
        assert!(out.contains(&"LARP_CACHE_DIR=C:\\c".to_string()) && out.contains(&"PREFIX=/p".to_string()));
        assert!(out.iter().any(|kv| kv.starts_with("LARP_GAME_DIR=")) && out.iter().any(|kv| kv.starts_with("LARP_DXIL=")));
        assert!(!out.iter().any(|kv| kv.starts_with("VICTORY_")));
        // settings in a table (larp's settings.rs), with their about: text
        std::fs::write(src.join("crates/larp-gpu/src/settings.rs"), "    Setting {\n        key: \"upscaler\",\n        about: \"What upscales the picture.\",\n        env: Some(\"LARP_UPSCALER\"),\n    },\n    Setting {\n        about: \"Render size.\",\n        env: Some(\"LARP_UPSCALER_SCALE\"),\n    },\n").unwrap();
        let cat = model::scan_catalog(&src, &home.join("catalog2.json"));
        assert_eq!(cat["VICTORY_UPSCALER"].0, "What upscales the picture.");
        assert_eq!(cat["VICTORY_UPSCALER_SCALE"].0, "Render size.");
        let larp_up = crate::options::DEFS.iter().find(|d| d.id == "larp-upscaler").unwrap();
        assert!(crate::options::readable(larp_up, &cat));
        // xmem reads a VICTORY_UPSCALER of its own (numbers): larp's choice is not offered there
        let xmem_cat: std::collections::BTreeMap<String, model::Switch> = [("VICTORY_UPSCALER".to_string(), Default::default())].into();
        assert!(!crate::options::readable(larp_up, &xmem_cat));
        let res = crate::options::DEFS.iter().find(|d| d.id == "VICTORY_RESOLUTION").unwrap();
        assert!(!crate::options::readable(res, &Default::default()), "not a guess for a build nothing is known of");
        // the choice becomes larp's two switches; frame generation is FSR's; FSR's files are named
        let out = own_names(&l, &b, vec!["VICTORY_UPSCALER=fsr:0.5".into(), "VICTORY_FRAME_GENERATION=1".into()]);
        for kv in ["LARP_UPSCALER=fsr", "LARP_UPSCALER_SCALE=0.5", "LARP_FRAME_GENERATION=1", "LARP_FRAME_GENERATOR=fsr"] {
            assert!(out.contains(&kv.to_string()), "{kv} in {out:?}");
        }
        let mut fsr = b.clone();
        fsr.values.insert("VICTORY_UPSCALER".into(), "fsr:0.667".into());
        assert!(runtime::ffx_wanted(&fsr) && !runtime::ffx_wanted(&b));
        // on Proton too: the environment it is started with has larp's names
        let env = own_env(&l, &fsr, vec![("VICTORY_UPSCALER".into(), "fsr:0.667".into()), ("WINEPREFIX".into(), "/p".into())]);
        assert!(env.contains(&("LARP_UPSCALER".into(), "fsr".into())) && env.contains(&("LARP_UPSCALER_SCALE".into(), "0.667".into())));
        assert!(env.contains(&("WINEPREFIX".into(), "/p".into())) && !env.iter().any(|(k, _)| k.starts_with("VICTORY_")));
        // a build command for its own package; none for the steps it does not have
        let cmd = command(&l, &b, "build").unwrap();
        assert!(cmd.argv.windows(2).any(|w| w == ["-p", "larp"]));
        assert!(command(&l, &b, "warm").is_none());
        // its build script compiles shaders with dxc: asked for when it is not installed
        std::fs::write(src.join("apps/larp/build.rs"), "std::env::var_os(\"DXC\")").unwrap();
        if !crate::advice::has("dxc") && std::env::var_os("DXC").is_none() {
            assert!(crate::advice::missing(&l, &b).0.contains(&"dxc".to_string()));
        }
        assert!(crate::advice::explain(&["dxc (dxc) did not start: No such file or directory (os error 2); name the compiler in DXC".into()]).unwrap().contains("dxc"));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// VIctory itself is unchanged: VICTORY_ names, its own package.
    #[test]
    fn victory_fork_keeps_its_names() {
        let src = std::env::temp_dir().join(format!("laurel-victory-{}", std::process::id()));
        std::fs::create_dir_all(src.join("apps/victory")).unwrap();
        std::fs::write(src.join("Cargo.toml"), "").unwrap();
        std::fs::write(src.join("apps/victory/Cargo.toml"), "").unwrap();
        assert!(model::is_repo(&src));
        assert_eq!((model::app_name(&src).as_str(), model::switch_prefix(&src).as_str()), ("victory", "VICTORY_"));
        assert!(model::has_command(&src, "Warm"), "no main.rs to read: assumed there");
        let _ = std::fs::remove_dir_all(&src);
    }
}
