//! The Laurel folder, its config (laurel.json), builds, and finding repos.
//!
//! Laurel/
//!   laurel.json      builds and settings
//!   xmem             the runtime: a git checkout of xmem (or a link to one)
//!   repos/           repos to build, or folders of them: each is a build
//!   patches/xmem/    our changes, applied to xmem after every update
//!   saves/           the game's saves and settings, shared by every build (VICTORY_DATA_DIR)
//!   backups/         zips of them
//!   presets/         presets, one file each
//!   cache/shared/    shader translations and made pipelines, shared by every build (VICTORY_CACHE_DIR)
//!   builds/<build>/  logs, sessions, what Laurel knows of the build
use crate::util::{self, read};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const XMEM_URL: &str = "https://github.com/lobomfz/VIctory-xmem";
/// The folder in cache/ every build shares (not a build's id, so cleanup and removing a build leave it).
pub const SHARED_CACHE: &str = "shared";

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Build {
    /// The prefix a build with its own runtime runs in, when not its runtime's own (empty).
    pub prefix: String,
    /// What it runs on: "" (decided from what the build brings), "xmem", "own" (its own run.sh and
    /// patches) or "proton" (a plain Proton, no xmem).
    pub runtime: String,
    pub id: String,
    pub name: String,
    /// "xmem": the runtime's own build; "repo": another repo's, run on the runtime; "exe": an exe
    /// built elsewhere (by its owner), only run: Laurel builds, updates and patches nothing of it.
    pub kind: String,
    pub source: String,
    pub exe: String,
    pub console: String,
    pub display: String,
    pub gs_size: String,
    pub gs_refresh: u32,
    pub hud: bool,
    /// How much MangoHud shows: "minimal", "standard" (also when empty), "detailed" or "full".
    pub hud_level: String,
    pub mute: bool,
    pub fg: u32,
    pub values: BTreeMap<String, String>,
    pub extra: String,
    pub preset: String,
    pub preset_sig: String,
    /// A repo with a diag profile built as that (its diagnostics feature: checks and logs for bug
    /// reports, slower in play) instead of release.
    pub diag: bool,
}

impl Default for Build {
    fn default() -> Self {
        Build {
            id: String::new(),
            prefix: String::new(),
            runtime: String::new(),
            name: String::new(),
            kind: "repo".into(),
            source: String::new(),
            exe: String::new(),
            console: "series-x".into(),
            display: "gamescope".into(),
            gs_size: "2560x1440".into(),
            gs_refresh: 240,
            hud: true,
            hud_level: String::new(),
            mute: false,
            fg: 1,
            values: BTreeMap::new(),
            extra: String::new(),
            preset: String::new(),
            preset_sig: String::new(),
            diag: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub current: String,
    pub game_dir: String,
    pub xmem_dir: String,
    pub auto_update: bool,
    pub auto_build: bool,
    pub builds: Vec<Build>,
    /// Repos removed from the list: not picked up again from repos/.
    pub ignored: Vec<String>,
    /// "amd" or "nvidia" (the launch path); empty until chosen (runtime::gpu reads an AMD setup as AMD).
    pub gpu: String,
    /// The Wine prefix AMD builds run in (empty: xmem's own); NVIDIA's, and the Proton NVIDIA uses.
    pub prefix: String,
    pub nv_prefix: String,
    pub nv_proton: String,
    /// AMD: "" (xmem) or "proton": builds on their own on a plain Proton, as on NVIDIA.
    pub amd_runtime: String,
    /// xmem's parts turned off: "radv", "vkd3d", "wineserver".
    pub xmem_off: Vec<String>,
    /// PlayStation controllers as XInput (winebus DisableHidraw=1), put into every prefix made.
    pub ps_xinput: bool,
    /// Every build in one prefix (xmem's): those with a runtime of their own too, unless their
    /// vkd3d-proton (whose DLLs are in the prefix) differs from xmem's.
    pub shared_prefix: bool,
    /// Z-ROX's mod menu put into the game at each start (its injector, mods/zrox/Z-ROX.exe).
    pub zrox: bool,
    /// Defaults applied once (so turning one back on sticks): "wineserver-off".
    pub defaults_applied: Vec<String>,
    /// Native pipeline folders of builds before are kept (by default they are removed once the
    /// build in use has run, except those of builds kept for turning a patch or PR back).
    pub keep_old_pipelines: bool,
    /// With gamescope, MangoHud as gamescope's own overlay (--mangoapp) instead of in the game: its
    /// window, once hidden with Shift_R+F12, did not come back.
    pub hud_mangoapp: bool,
    /// xmem's and repos' updates applied (pulled and built) by themselves; off: only downloaded,
    /// applied when Update is pressed (repos that take pull requests fast were rebuilt at every start).
    pub apply_updates: bool,
    /// Patches turned off, as "<target>/<file>" (target: "xmem" or a build's id).
    pub patches_off: Vec<String>,
    /// The Wine (or Proton) each prefix was made with, by path: a Wine change goes to a prefix of its
    /// own, and back to the old one when changed back.
    pub prefix_wine: BTreeMap<String, String>,
    /// Your notes on switches, shared by every build that reads them.
    pub notes: BTreeMap<String, String>,
    /// Folding sections (Status details, More options, Advanced…) by name: open or not, as last left.
    pub sections: BTreeMap<String, bool>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: 1,
            current: String::new(),
            game_dir: String::new(),
            xmem_dir: String::new(),
            auto_update: true,
            auto_build: true,
            builds: vec![],
            ignored: vec![],
            gpu: String::new(),
            prefix: String::new(),
            nv_prefix: String::new(),
            nv_proton: String::new(),
            amd_runtime: String::new(),
            xmem_off: vec![],
            defaults_applied: vec![],
            ps_xinput: false,
            zrox: false,
            shared_prefix: false,
            apply_updates: false,
            hud_mangoapp: false,
            keep_old_pipelines: false,
            patches_off: vec![],
            prefix_wine: BTreeMap::new(),
            notes: BTreeMap::new(),
            sections: BTreeMap::new(),
        }
    }
}

pub struct Laurel {
    pub home: PathBuf,
    pub cfg: Config,
}

impl Laurel {
    pub fn load() -> Laurel {
        let home = util::laurel_home();
        for d in ["repos", "saves", "backups", "presets", "cache", "builds", "patches/xmem"] {
            let _ = std::fs::create_dir_all(home.join(d));
        }
        let cfg: Config = serde_json::from_str(&read(home.join("laurel.json"))).unwrap_or_default();
        let mut l = Laurel { home, cfg };
        l.move_old_cache();
        // xmem's patched wineserver is off by default: GE-Proton 11-15 (the default Wine) has the same
        // change in its own. Once, for setups from before too (turning it on again sticks).
        if !l.cfg.defaults_applied.iter().any(|d| d == "wineserver-off") {
            if !l.cfg.xmem_off.iter().any(|p| p == "wineserver") {
                l.cfg.xmem_off.push("wineserver".into());
            }
            l.cfg.defaults_applied.push("wineserver-off".into());
            l.save();
        }
        l
    }

    /// The cache used to be xmem's local/cache, inside the runtime's source tree; builds whose asset
    /// policy has no exception for local/ refuse it. Moved once (to the shared cache of earlier
    /// versions, which the split job then gives to the builds), so nothing is translated again.
    fn move_old_cache(&self) {
        let shared = self.home.join("cache").join(SHARED_CACHE);
        if shared.exists() || self.cfg.builds.iter().any(|b| self.home.join("cache").join(&b.id).exists()) {
            return;
        }
        let old = self.xmem().join("local/cache");
        if std::fs::read_dir(&old).map(|mut r| r.next().is_some()).unwrap_or(false) {
            let _ = std::fs::rename(&old, &shared);
        }
    }

    /// The shared cache of earlier versions, until the split job has given it to the builds.
    pub fn shared_cache(&self) -> Option<PathBuf> {
        let p = self.home.join("cache").join(SHARED_CACHE);
        p.is_dir().then_some(p)
    }

    pub fn save(&self) {
        let tmp = self.home.join("laurel.json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(&self.cfg) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, self.home.join("laurel.json"));
            }
        }
    }

    pub fn xmem(&self) -> PathBuf {
        if !self.cfg.xmem_dir.is_empty() { PathBuf::from(&self.cfg.xmem_dir) } else { self.home.join("xmem") }
    }

    pub fn game(&self) -> PathBuf {
        PathBuf::from(&self.cfg.game_dir)
    }

    pub fn current(&self) -> Option<&Build> {
        self.cfg.builds.iter().find(|b| b.id == self.cfg.current).or(self.cfg.builds.first())
    }


    pub fn state_dir(&self, b: &Build) -> PathBuf {
        self.home.join("builds").join(&b.id)
    }
    pub fn logs(&self, b: &Build) -> PathBuf {
        self.state_dir(b).join("logs")
    }
    /// One saves folder for every build (the game's VICTORY_DATA_DIR): the same progress in all of them.
    pub fn saves(&self, _b: &Build) -> PathBuf {
        self.home.join("saves")
    }
    pub fn backups(&self, _b: &Build) -> PathBuf {
        self.home.join("backups")
    }
    /// One cache for every build: translations are keyed by the translator's own build and made
    /// pipelines by its fingerprint, so builds share what they can and keep apart what they cannot.
    /// Outside the xmem checkout: a build refuses game-derived data inside any VIctory source tree.
    /// The build's own shader and pipeline cache (VICTORY_CACHE_DIR): translations, the pipeline book
    /// and the pipelines made ahead are its own, not another build's. Until the shared cache of
    /// earlier versions is split (a job at start), a build without its own still uses that.
    pub fn cache(&self, b: &Build) -> PathBuf {
        let own = self.home.join("cache").join(&b.id);
        match self.shared_cache() {
            Some(shared) if !own.exists() => shared,
            _ => own,
        }
    }

    pub fn source(&self, b: &Build) -> PathBuf {
        if b.kind == "xmem" { self.xmem() } else { PathBuf::from(&b.source) }
    }

    /// The build's victory.exe (or its fork's name for it).
    pub fn exe(&self, b: &Build) -> PathBuf {
        if !b.exe.is_empty() {
            return PathBuf::from(&b.exe);
        }
        let src = self.source(b);
        let bin = bin_name(&src);
        // a repo's is its release build, or its diag build when chosen (the diagnostics feature, a
        // development build: its checks and logs cost frames): only the one chosen is played, so
        // switching asks for Build when that one is not there
        let profiles = if b.kind == "xmem" { vec!["release", "diag"] } else if b.diag && has_diag(&src) { vec!["diag"] } else { vec!["release"] };
        for p in &profiles {
            let f = src.join("target/x86_64-pc-windows-msvc").join(p).join(format!("{bin}.exe"));
            if f.exists() {
                return f;
            }
        }
        src.join("target/x86_64-pc-windows-msvc").join(profiles[0]).join(format!("{bin}.exe"))
    }

    pub fn unique_id(&self, name: &str) -> String {
        // never empty: a build's id names its cache and logs folders (an empty one, all of them)
        let base = Some(util::slug(name)).filter(|s| !s.is_empty()).unwrap_or_else(|| "build".into());
        let mut id = base.clone();
        let mut n = 2;
        while id == SHARED_CACHE || self.cfg.builds.iter().any(|b| b.id == id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        id
    }

    /// Repos in repos/ (a repo, or a folder of them) that are not builds yet. Returns the ids added
    /// (not names: two forks can both be called VIctory).
    pub fn discover(&mut self) -> Vec<String> {
        let mut found: Vec<PathBuf> = vec![];
        let Ok(rd) = std::fs::read_dir(self.home.join("repos")) else { return vec![] };
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for d in dirs {
            if is_repo(&d) {
                found.push(d);
            } else if let Ok(sub) = std::fs::read_dir(&d) {
                let mut subs: Vec<PathBuf> = sub.flatten().map(|e| e.path()).filter(|p| is_repo(p)).collect();
                subs.sort();
                found.extend(subs);
            }
        }
        let xmem = std::fs::canonicalize(self.xmem()).ok();
        let mut added = vec![];
        for d in found {
            let real = std::fs::canonicalize(&d).ok();
            if real.is_some() && real == xmem {
                continue;
            }
            let known = self.cfg.builds.iter().any(|b| {
                b.kind == "repo" && (std::fs::canonicalize(&b.source).ok() == real || Path::new(&b.source) == d.as_path())
            });
            if known || self.cfg.ignored.iter().any(|i| Path::new(i) == d.as_path() || std::fs::canonicalize(i).ok() == real) {
                continue;
            }
            let name = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let id = self.unique_id(&name);
            self.cfg.builds.push(Build { id: id.clone(), name, kind: "repo".into(), source: d.display().to_string(), ..Default::default() });
            added.push(id);
        }
        if self.cfg.current.is_empty() {
            if let Some(b) = self.cfg.builds.first() {
                self.cfg.current = b.id.clone();
            }
        }
        added
    }
}

/// What a fork calls the app: "victory", or the name a renamed fork gave it (larp: apps/larp, a
/// .larp-root marker, crates/larp-*, larp.exe and LARP_* switches).
pub fn app_name(src: &Path) -> String {
    if src.join("apps/victory/Cargo.toml").exists() {
        return "victory".into();
    }
    let mut names: Vec<String> = std::fs::read_dir(src)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().strip_prefix('.')?.strip_suffix("-root").map(String::from))
        .filter(|n| !n.is_empty() && src.join("apps").join(n).join("Cargo.toml").exists())
        .collect();
    names.sort();
    names.into_iter().next().unwrap_or_else(|| "victory".into())
}

/// The start of the switches the build reads: VICTORY_, or a renamed fork's (LARP_).
pub fn switch_prefix(src: &Path) -> String {
    format!("{}_", app_name(src).to_uppercase().replace('-', "_"))
}

/// The build's app has this subcommand (Shaders, Warm): a renamed fork may have left some out.
pub fn has_command(src: &Path, name: &str) -> bool {
    let text = read(src.join("apps").join(app_name(src)).join("src/main.rs"));
    let Some(start) = text.find("enum Command") else { return true };
    let body = &text[start..];
    let body = &body[..body.find("\n}").unwrap_or(body.len())];
    body.contains(&format!("\n    {name} {{")) || body.contains(&format!("\n    {name},"))
}

/// A repo Laurel can build: a Rust workspace with apps/victory (or a .victory-root marker), or a
/// renamed fork's app (apps/<name> with a .<name>-root marker).
pub fn is_repo(d: &Path) -> bool {
    d.join("Cargo.toml").exists() && (d.join(".victory-root").exists() || d.join("apps").join(app_name(d)).join("Cargo.toml").exists())
}

/// The name of the app's binary: [[bin]] name in apps/<app>/Cargo.toml, else the app's name.
pub fn bin_name(src: &Path) -> String {
    let app = app_name(src);
    let text = read(src.join("apps").join(&app).join("Cargo.toml"));
    if let Some(i) = text.find("[[bin]]") {
        if let Some(c) = regex::Regex::new(r#"name\s*=\s*"([^"]+)""#).unwrap().captures(&text[i..]) {
            return c[1].to_string();
        }
    }
    app
}


/// The repo has a diag profile (a development build with its diagnostics feature).
pub fn has_diag(src: &Path) -> bool {
    read(src.join("Cargo.toml")).contains("[profile.diag]")
}

/// (display name, executable, title id) from a dump's MicrosoftGame.Config.
pub fn game_info(game: &Path) -> (String, String, String) {
    let text = read(game.join("MicrosoftGame.Config"));
    let cap = |re: &str| regex::Regex::new(re).unwrap().captures(&text).map(|c| c[1].to_string());
    let name = cap(r#"<ShellVisuals[^>]*DefaultDisplayName="([^"]+)""#)
        .or_else(|| cap(r#"DisplayName="([^"]+)""#))
        .unwrap_or_else(|| game.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    let exe = cap(r#"<Executable Name="([^"]+)""#).unwrap_or_else(|| "game.exe".into());
    let tid = cap(r"<TitleId>([0-9A-Fa-f]+)</TitleId>").map(|t| t.to_uppercase()).unwrap_or_else(|| "7952987A".into());
    (name, exe, tid)
}

// ------------------------------------------------------------------------ switches from source
/// Every VICTORY_* switch a repo's code reads, with the comment above where it is read and its default.
/// A switch a build's code reads: its comment (doc), its default, and where it is read (group).
pub type Switch = (String, String, String);

/// "crates/victory-gpu/src/memory.rs" → "Graphics · memory": the part of the program a switch belongs to.
pub fn group_of(src: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(src).unwrap_or(file);
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    let krate = parts.get(1).map(String::as_str).unwrap_or("");
    let app = format!("{}-", app_name(src));
    let area = match krate.trim_start_matches(app.as_str()) {
        "gpu" => "Graphics",
        "hle" => "System",
        "shader" => "Shaders",
        "loader" => "Loader",
        "core" => "Core",
        "pipeline" => "Pipelines",
        "formats" => "Formats",
        "game" => "Game",
        _ if parts.first().is_some_and(|p| p == "apps") => "App",
        other => other,
    };
    // the module: the file's folder below src/, else the file itself
    let module = parts.iter().skip_while(|p| *p != "src").nth(1).map(|m| m.trim_end_matches(".rs").to_string()).unwrap_or_default();
    if module.is_empty() || module == "lib" || module == "main" { area.to_string() } else { format!("{area} · {module}") }
}

pub fn scan_catalog(src: &Path, cache: &Path) -> BTreeMap<String, Switch> {
    let mut files = vec![];
    fn walk(p: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|n| n != "target") {
                    walk(&path, out);
                }
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push(path);
            }
        }
    }
    for d in ["crates", "apps"] {
        walk(&src.join(d), &mut files);
    }
    let stamp = files.iter().map(|f| util::mtime(f)).fold(0.0, f64::max);
    #[derive(Serialize, Deserialize)]
    struct Cached {
        stamp: f64,
        // what the scan finds changed (2: settings in a table, renamed forks): an older scan is redone
        #[serde(default)]
        scan: u32,
        vars: BTreeMap<String, Switch>,
    }
    const SCAN: u32 = 2;
    if let Ok(c) = serde_json::from_str::<Cached>(&read(cache)) {
        if c.stamp == stamp && c.scan == SCAN {
            return c.vars;
        }
    }
    // a renamed fork's switches (LARP_*) are kept under Laurel's names (VICTORY_*): the options know
    // those; they get the fork's names back when the game starts (backend::own_names)
    let prefix = switch_prefix(src);
    let p = regex::escape(&prefix);
    let var_re = regex::Regex::new(&format!(r#"var(?:_os)?\(\s*"({p}[A-Z0-9_]+)"\s*\)(?:[^;\n]{{0,120}}?unwrap_or(?:_else)?\(\s*(?:\|_\|\s*)?"([^"]*)")?"#)).unwrap();
    let mention_re = regex::Regex::new(&format!(r"`?({p}[A-Z0-9_]+)")).unwrap();
    let ours = |n: &str| format!("VICTORY_{}", &n[prefix.len()..]);
    let table_re = regex::Regex::new(&format!(r#"env:\s*Some\(\s*"({p}[A-Z0-9_]+)"\s*\)"#)).unwrap();
    let mut found: BTreeMap<String, Switch> = BTreeMap::new();
    let mut mentions: BTreeMap<String, String> = BTreeMap::new();
    for f in files {
        let text = read(&f);
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            for c in var_re.captures_iter(line) {
                let name = ours(&c[1]);
                let default = c.get(2).map(|m| m.as_str().to_string()).unwrap_or_default();
                let mut doc: Vec<String> = vec![];
                let mut j = i as isize - 1;
                while j >= 0 && (i as isize - j) <= 14 {
                    let s = lines[j as usize].trim();
                    if s.starts_with("//") {
                        doc.insert(0, s.trim_start_matches(['/', '!', ' ']).trim().to_string());
                    } else if !s.is_empty() && !["#[", "let ", "static ", "fn ", "pub ", "const ", "*", "}", "{", ".", "|"].iter().any(|p| s.starts_with(p)) {
                        break;
                    }
                    j -= 1;
                }
                let doc = doc.join(" ");
                let e = found.entry(name).or_default();
                if doc.len() > e.0.len() {
                    e.0 = doc;
                }
                if e.1.is_empty() {
                    e.1 = default;
                }
                if e.2.is_empty() {
                    e.2 = group_of(src, &f);
                }
            }
            // a setting in a table (larp's settings.rs): what it does is its about: text, above
            for c in table_re.captures_iter(line) {
                let about = lines[i.saturating_sub(40)..i]
                    .iter()
                    .rev()
                    .take_while(|l| !l.trim_start().starts_with("Setting {"))
                    .find_map(|l| l.trim().strip_prefix("about: \"").map(|t| t.trim_end_matches(',').trim_end_matches('"').to_string()))
                    .unwrap_or_default();
                let e = found.entry(ours(&c[1])).or_default();
                if e.0.is_empty() {
                    e.0 = about;
                }
                if e.2.is_empty() {
                    e.2 = group_of(src, &f);
                }
            }
            if line.trim_start().starts_with("//") && line.contains(prefix.as_str()) {
                for m in mention_re.captures_iter(line) {
                    mentions.entry(ours(&m[1])).or_insert_with(|| line.trim().trim_start_matches(['/', '!', ' ']).to_string());
                }
            }
        }
    }
    for (k, v) in found.iter_mut() {
        if v.0.is_empty() {
            if let Some(m) = mentions.get(k) {
                v.0 = m.clone();
            }
        }
    }
    if let Some(dir) = cache.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(cache, serde_json::to_string(&Cached { stamp, scan: SCAN, vars: found.clone() }).unwrap_or_default());
    found
}
