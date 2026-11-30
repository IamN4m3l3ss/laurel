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
pub fn from_play_ps1(src: &Path, build_name: &str) -> Vec<Preset> {
    let text = read(src.join("scripts/play.ps1")).replace('\r', "");
    if text.is_empty() {
        return vec![];
    }
    let pair = regex::Regex::new(r"(VICTORY_[A-Z0-9_]+)\s*=\s*'([^']*)'").unwrap();
    let mut base = BTreeMap::new();
    if let Some(start) = text.find("$settings = @{") {
        let block = &text[start..];
        let end = block.find("\n}").unwrap_or(block.len());
        for c in pair.captures_iter(&block[..end]) {
            base.insert(c[1].to_string(), c[2].to_string());
        }
    }
    let branch = |cond: &str| -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        // if ($Cond) { ... } else { ... }
        let mut yes = BTreeMap::new();
        let mut no = BTreeMap::new();
        if let Some(i) = text.find(&format!("if (${cond})")) {
            let rest = &text[i..];
            let open = rest.find('{').unwrap_or(0);
            let close = rest[open..].find('}').map(|c| open + c).unwrap_or(rest.len());
            for c in regex::Regex::new(r"\$settings\.(VICTORY_[A-Z0-9_]+)\s*=\s*'([^']*)'").unwrap().captures_iter(&rest[open..close]) {
                yes.insert(c[1].to_string(), c[2].to_string());
            }
            let after = &rest[close..];
            if let Some(e) = after.find("else") {
                if e < 12 {
                    let o = after.find('{').unwrap_or(0);
                    let c2 = after[o..].find('}').map(|c| o + c).unwrap_or(after.len());
                    for c in regex::Regex::new(r"\$settings\.(VICTORY_[A-Z0-9_]+)\s*=\s*'([^']*)'").unwrap().captures_iter(&after[o..c2]) {
                        no.insert(c[1].to_string(), c[2].to_string());
                    }
                }
            }
        }
        (yes, no)
    };
    if base.is_empty() {
        return vec![];
    }
    let (safe, normal) = branch("Safe");
    let (rt, _) = branch("RayTracing");
    let mut out = vec![];
    let mut normal_set = base.clone();
    normal_set.extend(normal.clone());
    out.push(Preset { name: format!("{build_name}: as its authors play"), desc: "The settings of the repo's scripts/play.ps1.".into(), console: "series-x".into(), values: normal_set.clone(), extra: String::new(), origin: Origin::Repo });
    if !safe.is_empty() {
        let mut s = base.clone();
        s.extend(safe);
        out.push(Preset { name: format!("{build_name}: safe"), desc: "play.ps1 -Safe: without its newest, faster ways (try it when something breaks).".into(), console: "series-x".into(), values: s, extra: String::new(), origin: Origin::Repo });
    }
    if !rt.is_empty() {
        let mut s = normal_set;
        s.extend(rt);
        out.push(Preset { name: format!("{build_name}: ray tracing"), desc: "play.ps1 -RayTracing.".into(), console: "series-x".into(), values: s, extra: String::new(), origin: Origin::Repo });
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
pub fn apply(b: &mut Build, p: &Preset, catalog: &BTreeMap<String, (String, String)>) -> Vec<String> {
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
