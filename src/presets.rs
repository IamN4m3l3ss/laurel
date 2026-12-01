//! Presets: a console profile and a set of switches. Built in, read from a repo's own
//! scripts/play.ps1 (what its authors play with), or the person's own (Laurel/presets/*.json).
use crate::model::Build;
use crate::util::read;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Preset {
    pub name: String,
    pub desc: String,
    pub console: String,
    pub values: BTreeMap<String, String>,
    pub extra: String,
    #[serde(skip)]
    pub origin: Origin,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Origin {
    #[default]
    Builtin,
    Repo,
    Own,
}

/// Switches that make the game work rather than choose how it looks: kept unless a preset sets them.
pub const KEEP: &[&str] = &["VICTORY_NATIVE_COMPUTE", "VICTORY_NATIVE_COMPUTE_ONLY", "VICTORY_NATIVE_GRAPHICS", "VICTORY_PAGES", "VICTORY_PIPELINE_BOOK"];

fn p(name: &str, desc: &str, console: &str, values: &[(&str, &str)]) -> Preset {
    Preset {
        name: name.into(),
        desc: desc.into(),
        console: console.into(),
        values: values.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        extra: String::new(),
        origin: Origin::Builtin,
    }
}

pub fn builtin() -> Vec<Preset> {
    vec![
        p("Repo defaults", "What the build's own launcher does: no switches of ours.", "series-x", &[]),
        p("xmem measured", "What xmem's README measured: Series X, 1080p, no ray tracing.", "series-x",
          &[("VICTORY_OUTPUT", "1920x1080"), ("VICTORY_BVH_BUILDER", "0")]),
        p("Performance", "Series S at 1080p, no ray tracing, no stats panel.", "series-s",
          &[("VICTORY_OUTPUT", "1920x1080"), ("VICTORY_BVH_BUILDER", "0"), ("VICTORY_PANEL", "0")]),
        p("Quality", "Series X at 1440p with ray tracing.", "series-x",
          &[("VICTORY_OUTPUT", "2560x1440"), ("VICTORY_BVH_BUILDER", "1")]),
        p("Debugging", "Device-lost data, a fuller log and the stats panel.", "series-x",
          &[("VICTORY_D3D12_DRED", "light"), ("VICTORY_LOG", "info"), ("VICTORY_PANEL", "1")]),
    ]
}

/// The presets a repo's scripts/play.ps1 describes: its base settings with its normal and -Safe
/// branches, and -RayTracing.
/// The body of the `{ ... }` block whose opening brace is at `open`, with the index after its `}`.
/// Braces inside quoted strings do not count.
fn block(text: &str, open: usize) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    let (mut depth, mut quote, mut comment) = (0usize, None::<u8>, false);
    for (i, &c) in bytes.iter().enumerate().skip(open) {
        // a # comment runs to the end of its line: its apostrophes ("the title's") are no strings
        if comment {
            comment = c != b'\n';
            continue;
        }
        match quote {
            None if c == b'#' => comment = true,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == b'\'' || c == b'"' => quote = Some(c),
            None if c == b'{' => depth += 1,
            None if c == b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[open + 1..i], i + 1));
                }
            }
            None => {}
        }
    }
    None
}

fn assignments(body: &str, into: &mut BTreeMap<String, String>) {
    // `$settings.VICTORY_X = '1'`, or `VICTORY_X = '1'` inside the `@{ }` hashtable; values that
    // are not quoted literals (paths the script works out) are left to the runtime
    // (not in # comments, which show other values: "-More @{VICTORY_X='1'}: on")
    let re = regex::Regex::new(r"(?:\$settings\.)?(VICTORY_[A-Z0-9_]+)\s*=\s*'([^']*)'").unwrap();
    for line in body.lines() {
        let code = line.split('#').next().unwrap_or("");
        for c in re.captures_iter(code) {
            into.insert(c[1].to_string(), c[2].to_string());
        }
    }
}

/// What a switch of play.ps1 sets: (when it is given, when it is not). Every `if ($X) { }`
/// (with its `else { }`) and every `if (-not $X) { }` counts, nested ones too.
fn branch(text: &str, cond: &str) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let (mut yes, mut no) = (BTreeMap::new(), BTreeMap::new());
    let re = regex::Regex::new(&format!(r"if\s*\(\s*(-not\s+)?\${cond}\s*\)\s*\{{")).unwrap();
    for m in re.captures_iter(text) {
        let negated = m.get(1).is_some();
        let open = m.get(0).unwrap().end() - 1;
        let Some((body, after)) = block(text, open) else { continue };
        assignments(body, if negated { &mut no } else { &mut yes });
        let rest = &text[after..];
        let trimmed = rest.trim_start();
        if let Some(e) = trimmed.strip_prefix("else") {
            let e = e.trim_start();
            if e.starts_with('{') {
                let open = text.len() - e.len();
                if let Some((body, _)) = block(text, open) {
                    assignments(body, if negated { &mut yes } else { &mut no });
                }
            }
        }
    }
    (yes, no)
}

/// The presets a repo keeps as Windows batch files (presets/*.bat, *.cmd): each a list of
/// `set "VICTORY_X=value"` lines, named in its REM header ("PRESET 4: Safe Mode …"). Values with a
/// %VAR% in them are the script's own paths (game, cache, saves): Laurel sets those itself.
pub fn from_bat_presets(src: &Path, build_name: &str) -> Vec<Preset> {
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(src.join("presets"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bat") || x.eq_ignore_ascii_case("cmd")))
        .collect();
    files.sort();
    files.iter().filter_map(|f| parse_bat(&read(f), f.file_stem()?.to_string_lossy().as_ref(), build_name)).collect()
}

fn parse_bat(text: &str, stem: &str, build_name: &str) -> Option<Preset> {
    let set = regex::Regex::new(r#"(?i)^\s*set\s+"(VICTORY_[A-Z0-9_]+)=([^"]*)""#).unwrap();
    let mut values = BTreeMap::new();
    let (mut title, mut desc) = (String::new(), vec![]);
    for line in text.lines() {
        let t = line.trim();
        if let Some(rem) = t.strip_prefix("REM ").or_else(|| t.strip_prefix("rem ")).map(str::trim) {
            if rem.is_empty() || rem.chars().all(|c| c == '=' || c == '-') {
                continue;
            }
            match rem.split_once(':') {
                Some((head, rest)) if title.is_empty() && head.to_uppercase().starts_with("PRESET") => title = rest.trim().to_string(),
                _ if !title.is_empty() && values.is_empty() => desc.push(rem.to_string()),
                _ => {}
            }
        } else if let Some(c) = set.captures(t) {
            if !c[2].contains('%') {
                values.insert(c[1].to_string(), c[2].to_string());
            }
        }
    }
    if values.is_empty() {
        return None;
    }
    // "4_Safe_Mode_8GB_12GB_VRAM" when there is no header
    let name = if title.is_empty() { stem.trim_start_matches(|c: char| c.is_ascii_digit() || c == '_').replace('_', " ") } else { title };
    Some(Preset {
        name: format!("{build_name}: {name}"),
        desc: if desc.is_empty() { format!("from {stem}.bat") } else { desc.join(" ") },
        console: String::new(),
        values,
        extra: String::new(),
        origin: Origin::Repo,
    })
}

/// The presets a repo's scripts/play.ps1 describes: its base settings with its normal and -Safe
/// sides, -RayTracing and -S70 (which needs FSR 4, set up by Laurel's "Set up FSR 4").
pub fn from_play_ps1(src: &Path, build_name: &str, fsr4: bool) -> Vec<Preset> {
    parse_play_ps1(&read(src.join("scripts/play.ps1")), build_name, fsr4)
}

fn parse_play_ps1(text: &str, build_name: &str, fsr4: bool) -> Vec<Preset> {
    let text = text.replace('\r', "");
    let mut base = BTreeMap::new();
    if let Some(start) = text.find("$settings = @{") {
        if let Some((body, _)) = block(&text, start + "$settings = @".len()) {
            assignments(body, &mut base);
        }
    }
    if base.is_empty() {
        return vec![];
    }
    let preset = |name: String, desc: &str, values: BTreeMap<String, String>| Preset {
        name,
        desc: desc.into(),
        console: "series-x".into(),
        values,
        extra: String::new(),
        origin: Origin::Repo,
    };
    let (safe, mut normal) = branch(&text, "Safe");
    // switches the script turns on unless -Safe (`if (-not $Safe) { … $Fast = $true }`): what their
    // own blocks set is part of how it is played normally
    let on = regex::Regex::new(r"if\s*\(\s*-not\s+\$Safe\s*\)\s*\{").unwrap();
    let truthy = regex::Regex::new(r"\$(\w+)\s*=\s*\$true").unwrap();
    let mut defaults: Vec<String> = vec![];
    for m in on.find_iter(&text) {
        if let Some((body, _)) = block(&text, m.end() - 1) {
            defaults.extend(truthy.captures_iter(body).map(|c| c[1].to_string()).filter(|n| n != "Safe"));
        }
    }
    defaults.dedup();
    for d in &defaults {
        normal.extend(branch(&text, d).0);
    }
    let (rt, _) = branch(&text, "RayTracing");
    let (s70, _) = branch(&text, "S70");
    let mut normal_set = base.clone();
    normal_set.extend(normal);
    let mut out = vec![preset(format!("{build_name}: as its authors play"), "The settings of the repo's scripts/play.ps1.", normal_set.clone())];
    if !safe.is_empty() {
        let mut s = base.clone();
        s.extend(safe);
        out.push(preset(format!("{build_name}: safe"), "play.ps1 -Safe: without its newest, faster ways (try it when something breaks).", s));
    }
    if !rt.is_empty() {
        let mut s = normal_set.clone();
        s.extend(rt);
        out.push(preset(format!("{build_name}: ray tracing"), "play.ps1 -RayTracing.", s));
    }
    if !s70.is_empty() {
        let mut s = normal_set;
        s.extend(s70);
        // its FidelityFX folder is the runtime's FSR 4 files: without them the preset says so
        let name = if fsr4 { format!("{build_name}: S70") } else { format!("{build_name}: S70 (set up FSR 4 first)") };
        out.push(preset(name, "play.ps1 -S70: 1440p output, FSR 4 at 0.6667 scale, frame generation, info panel.", s));
    }
    out
}

pub fn own(dir: &Path) -> Vec<Preset> {
    let mut out: Vec<Preset> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_str::<Preset>(&read(e.path())).ok())
        .filter(|p| !p.name.is_empty())
        .map(|mut p| {
            p.origin = Origin::Own;
            p
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn file_for(dir: &Path, name: &str) -> std::path::PathBuf {
    dir.join(format!("{}.json", crate::util::slug(name)))
}

pub fn save_own(dir: &Path, p: &Preset) -> std::io::Result<()> {
    std::fs::write(file_for(dir, &p.name), serde_json::to_string_pretty(p).unwrap_or_default())
}

pub fn signature(b: &Build) -> String {
    let blob = serde_json::to_string(&(&b.console, &b.values, b.extra.trim())).unwrap_or_default();
    let h = Sha256::digest(blob.as_bytes());
    h.iter().take(6).map(|x| format!("{x:02x}")).collect()
}

/// Puts a preset on a build. Returns what was left out (switches the build does not read).
pub fn apply(b: &mut Build, p: &Preset, catalog: &BTreeMap<String, crate::model::Switch>) -> Vec<String> {
    let mut skipped = vec![];
    let mut values: BTreeMap<String, String> =
        b.values.iter().filter(|(k, _)| KEEP.contains(&k.as_str()) && !p.values.contains_key(*k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    for (k, v) in &p.values {
        if v.is_empty() {
            continue;
        }
        if !catalog.is_empty() && !catalog.contains_key(k) {
            skipped.push(k.clone());
            continue;
        }
        values.insert(k.clone(), v.clone());
    }
    b.values = values;
    b.extra = p.extra.clone();
    if !p.console.is_empty() {
        b.console = p.console.clone();
    }
    b.preset = p.name.clone();
    b.preset_sig = signature(b);
    skipped
}

pub fn label(b: &Build, all: &[Preset]) -> String {
    if b.preset.is_empty() || !all.iter().any(|p| p.name == b.preset) {
        "Custom".into()
    } else if b.preset_sig == signature(b) {
        b.preset.clone()
    } else {
        format!("{} (changed)", b.preset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // victory-proton's scripts/play.ps1, its settings part
    const PROTON: &str = r#"
$settings = @{
    VICTORY_TEXTURE_NO_WAIT = '1'; VICTORY_RELAY = '2'; VICTORY_WIDE_BACK = '1'; VICTORY_CARD_REHASH_RUNS = '1'
    VICTORY_JOIN_COPIES = '1'; VICTORY_INDIRECT_WINDOW = '1'; VICTORY_RELAY_COPY = '1'; VICTORY_CARD_STEPS = '2'
    VICTORY_INDIRECT_BATCH = '2'; VICTORY_MAP_THREADS = '1'; VICTORY_TITLE_PRIORITIES = '0'; VICTORY_CARD_AWAKE = '1'
    VICTORY_SHOW_AFTER = '1'; VICTORY_AMBIENT = '0.8'; VICTORY_D3D12_DRED = 'light'
    VICTORY_PORT_DESCRIPTORS = '1'; VICTORY_PORT_CONSTANTS = '1'; VICTORY_PORT_PRIVATE = '1'; VICTORY_PORT_CBV = '1'
    VICTORY_FRAME_INTERVAL_MS = '16.667'; VICTORY_PIPELINE_WAIT_MS = '30'
}
# Characters stretched to a point without it (the title writes skinning constants after it sends).
if (-not $Safe) { $settings.VICTORY_CARD_STEPS_LEARN = '1' }
if ($S70) {
    if (-not $FidelityFX -or -not (Test-Path (Join-Path $FidelityFX 'amd_fidelityfx_upscaler_dx12.dll'))) {
        Write-Host "-S70 needs -FidelityFX <folder with amd_fidelityfx_upscaler_dx12.dll>."; exit 1
    }
    $settings.VICTORY_OUTPUT = '2560x1440'; $settings.VICTORY_UPSCALER = '7'; $settings.VICTORY_FFX_SCALE = '0.6667'
    $settings.VICTORY_FIDELITYFX_DIR = (Resolve-Path $FidelityFX).Path; $settings.VICTORY_FIDELITYFX_FRAMEGEN = '1'
    $settings.VICTORY_AMBIENT_REFLECT = '1'; $settings.VICTORY_CARD_BUFFERS_MIN_KB = '64'; $settings.VICTORY_PANEL = '1'
}
if ($Safe) {
    $settings.VICTORY_UNDER_WIDE = '0'; $settings.VICTORY_LAND_ECHO = '0'
} else {
    $settings.VICTORY_THIN = '1'; $settings.VICTORY_JOIN_PARTS = '8'; $settings.VICTORY_UPLOAD_AHEAD = '1'
}
if ($RayTracing) { $settings.VICTORY_BVH_BUILDER = '1' }
"#;

    fn get<'a>(ps: &'a [Preset], suffix: &str) -> &'a BTreeMap<String, String> {
        &ps.iter().find(|p| p.name.ends_with(suffix)).unwrap_or_else(|| panic!("no preset {suffix}")).values
    }

    fn has(v: &BTreeMap<String, String>, pairs: &[(&str, &str)]) {
        for (k, val) in pairs {
            assert_eq!(v.get(&format!("VICTORY_{k}")).map(String::as_str), Some(*val), "VICTORY_{k}");
        }
    }

    fn lacks(v: &BTreeMap<String, String>, keys: &[&str]) {
        for k in keys {
            assert!(!v.contains_key(&format!("VICTORY_{k}")), "VICTORY_{k} should not be set");
        }
    }

    #[test]
    fn victory_proton_play_ps1() {
        let ps = parse_play_ps1(PROTON, "p", true);
        assert_eq!(ps.len(), 4);
        let base = [("TEXTURE_NO_WAIT", "1"), ("PIPELINE_WAIT_MS", "30"), ("FRAME_INTERVAL_MS", "16.667"), ("D3D12_DRED", "light")];
        let normal = get(&ps, "as its authors play");
        has(normal, &base);
        has(normal, &[("CARD_STEPS_LEARN", "1"), ("THIN", "1"), ("JOIN_PARTS", "8"), ("UPLOAD_AHEAD", "1")]);
        lacks(normal, &["UNDER_WIDE", "OUTPUT"]);
        let safe = get(&ps, ": safe");
        has(safe, &base);
        has(safe, &[("UNDER_WIDE", "0"), ("LAND_ECHO", "0")]);
        lacks(safe, &["CARD_STEPS_LEARN", "THIN"]);
        let rt = get(&ps, "ray tracing");
        has(rt, &[("CARD_STEPS_LEARN", "1"), ("THIN", "1"), ("BVH_BUILDER", "1")]);
        let s70 = get(&ps, ": S70");
        has(s70, &[("CARD_STEPS_LEARN", "1"), ("THIN", "1")]);
        has(s70, &[("OUTPUT", "2560x1440"), ("UPSCALER", "7"), ("FFX_SCALE", "0.6667"), ("FIDELITYFX_FRAMEGEN", "1"), ("AMBIENT_REFLECT", "1"), ("CARD_BUFFERS_MIN_KB", "64"), ("PANEL", "1")]);
        lacks(s70, &["FIDELITYFX_DIR"]);
    }

    #[test]
    fn s70_says_when_fsr4_is_missing() {
        let ps = parse_play_ps1(PROTON, "p", false);
        assert!(ps.iter().any(|p| p.name == "p: S70 (set up FSR 4 first)"));
    }

    #[test]
    fn comments_with_apostrophes_and_values() {
        let text = "$settings = @{\n    VICTORY_A = '1'\n    # the title's cap; -More @{VICTORY_B='1'}: on\n    VICTORY_B = '0'\n}\nif ($Safe) { $settings.VICTORY_A = '0' }\n";
        let out = parse_play_ps1(text, "b", true);
        assert_eq!(out[0].values["VICTORY_B"], "0");
        assert_eq!(out[1].values["VICTORY_A"], "0");
    }

    #[test]
    fn switches_on_unless_safe() {
        let text = "$settings = @{ VICTORY_A = '1' }\nif (-not $Safe) {\n    if (-not $NoFast) { $Fast = $true }\n}\nif ($Fast) { $settings.VICTORY_FAST = '1' }\nif ($Safe) { $settings.VICTORY_A = '0' }\n";
        let out = parse_play_ps1(text, "b", true);
        assert_eq!(out[0].values.get("VICTORY_FAST").map(String::as_str), Some("1"));
        assert!(!out[1].values.contains_key("VICTORY_FAST"), "safe leaves it out");
    }

    #[test]
    fn bat_presets() {
        let text = "@echo off\nREM ====\nREM  PRESET 4: Safe Mode (Stability)\nREM  Strict budgets.\nREM ====\nif not exist \"%ROOT%\\config.bat\" (\n  exit /b 1\n)\nset \"VICTORY_GAME_DIR=%GAME_DIR%\"\nset \"VICTORY_VSYNC=1\"\n  set \"VICTORY_AMBIENT=0.75\"\n\"%GAME_EXE%\"\n";
        let p = parse_bat(text, "4_Safe_Mode", "b").unwrap();
        assert_eq!(p.name, "b: Safe Mode (Stability)");
        assert_eq!(p.desc, "Strict budgets.");
        assert_eq!(p.values.len(), 2, "paths (%VAR%) are Laurel's: {:?}", p.values);
        assert_eq!(p.values["VICTORY_AMBIENT"], "0.75");
        assert_eq!(parse_bat("set \"VICTORY_X=1\"", "5_Wave_Test", "b").unwrap().name, "b: Wave Test");
        assert!(parse_bat("echo hi", "x", "b").is_none());
    }

    #[test]
    fn braces_in_strings_and_nesting() {
        let t = "$settings = @{ VICTORY_A = '1' }\nif ($X) {\n  Write-Host \"{not a block}\"\n  if ($Y) { $settings.VICTORY_B = '2' }\n  $settings.VICTORY_C = '3'\n}\n";
        let (yes, _) = branch(t, "X");
        assert_eq!(yes.get("VICTORY_B").map(String::as_str), Some("2"));
        assert_eq!(yes.get("VICTORY_C").map(String::as_str), Some("3"));
    }
}
