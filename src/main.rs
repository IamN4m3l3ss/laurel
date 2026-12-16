//! Laurel: builds, runs and keeps track of game builds on Linux, all on the xmem runtime.
mod backend;
mod cleanup;
mod firstrun;
mod model;
mod options;
mod places;
mod advice;
mod presets;
mod runtime;
mod saves;
mod steps;
mod selfupdate;
mod tasks;
mod theme;
mod util;

slint::include_modules!();

use backend::Frame;
use model::{Build, Laurel};
use options::{DEFS, GROUPS, Kind, MAIN, Target};
use slint::{Image, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Catalog = BTreeMap<String, model::Switch>;

enum Async {
    GameDir(PathBuf),
    LinkRepo(PathBuf),
    SavesFolder(PathBuf),
    SavesFile(PathBuf),
    ExportTo(PathBuf),
    Leftovers(Vec<cleanup::Leftover>),
    Removed(String, Result<(), String>),
    PatchFile(PathBuf),
    PrefixRemoved(String, Result<(), String>),
    Notice(String),
    Sources(Vec<saves::SaveSet>),
    Sizes(Vec<(PathBuf, u64)>),
    AddExe(PathBuf),
    MoveTo(PathBuf),
    ZroxFile(PathBuf),
}

struct State {
    l: Laurel,
    job: Option<tasks::Job>,
    job_started: Option<Instant>,
    queue: VecDeque<(String, String)>,
    play_after: Option<String>,
    game: Option<std::process::Child>,
    game_state: &'static str,
    log_path: Option<PathBuf>,
    log_pos: u64,
    game_lines: VecDeque<String>,
    job_lines: VecDeque<String>,
    job_last: Vec<String>,
    frame: Option<Frame>,
    warm_t0: Option<(u64, u64)>,
    startup: bool,
    progress: Option<(f32, String, bool)>,
    hide_at: Option<Instant>,
    theme_stamp: String,
    catalogs: HashMap<String, Catalog>,
    preset_list: Vec<presets::Preset>,
    preset_offset: usize,
    updates: Arc<Mutex<HashMap<String, (usize, Vec<String>)>>>,
    asyncs: Arc<Mutex<VecDeque<Async>>>,
    sources: Vec<saves::SaveSet>,
    /// Saves to import are being looked for (in the background) / were looked for at.
    sources_looking: bool,
    sources_at: Option<Instant>,
    log_tab: i32,
    sel: usize,
    last_slow: Instant,
    last_update_check: Option<Instant>,
    leftovers: Vec<cleanup::Leftover>,
    leftovers_note: String,
    /// A new Laurel is in place: used after a restart.
    restart_ready: Option<String>,
    /// The builds offered in the top bar (those for this PC's card), by id.
    visible: Vec<String>,
    /// The switch manager's filter: "" (what you set), "*" (all) or a group.
    switch_group: String,
    /// The patch rows of the Runtime panel: (target, file) by row id.
    patch_rows: Vec<(String, String)>,
    /// Where an added patch goes (the picker answers later).
    patch_target: String,
    /// The prefix manager's rows (path by row) and sizes (counted once per opening of Runtime).
    prefix_rows: Vec<PathBuf>,
    prefix_sizes: HashMap<PathBuf, u64>,
    /// prefix sizes being counted
    sizing: bool,
    /// The command that installs what is missing (the banner's Copy).
    deps_cmd: String,
    /// The selected build's branches, as offered (those the branch search matches), and all of them
    /// with the one the repo is on.
    branch_list: Vec<String>,
    branch_all: Vec<String>,
    branch_current: String,
    /// What the branch list's search field holds (empty: every branch).
    branch_search: String,
    /// Laurel's own log lines.
    laurel_lines: VecDeque<String>,
}

type S = Rc<RefCell<State>>;

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// Puts rows into a list on screen, changing only the rows that differ. A list replaced as a whole
/// rebuilds every row, and a dropdown open in one of them then lost the click (the main screen's
/// dropdowns took no choice while a job ran and refreshed the screen).
fn sync<T: Clone + 'static>(cur: ModelRc<T>, new: Vec<T>, same: impl Fn(&T, &T) -> bool, set: impl FnOnce(ModelRc<T>)) {
    if cur.row_count() != new.len() {
        set(model(new));
        return;
    }
    for (i, n) in new.into_iter().enumerate() {
        if !cur.row_data(i).is_some_and(|c| same(&c, &n)) {
            cur.set_row_data(i, n);
        }
    }
}

fn same_strings(a: &ModelRc<SharedString>, b: &ModelRc<SharedString>) -> bool {
    a.row_count() == b.row_count() && (0..a.row_count()).all(|i| a.row_data(i) == b.row_data(i))
}

fn same_opt(a: &Opt, b: &Opt) -> bool {
    a.id == b.id && a.label == b.label && a.note == b.note && a.kind == b.kind && a.index == b.index && a.on == b.on && a.text == b.text && a.enabled == b.enabled && a.action == b.action && a.chip == b.chip && same_strings(&a.choices, &b.choices)
}

fn icon(name: &str) -> Image {
    let data: &[u8] = match name {
        "save" => include_bytes!("../ui/icons/save.svg"),
        "import" => include_bytes!("../ui/icons/import.svg"),
        "history" => include_bytes!("../ui/icons/history.svg"),
        "sliders" => include_bytes!("../ui/icons/sliders.svg"),
        "layers" => include_bytes!("../ui/icons/layers.svg"),
        "folder" => include_bytes!("../ui/icons/folder.svg"),
        "build" => include_bytes!("../ui/icons/build.svg"),
        "refresh" => include_bytes!("../ui/icons/refresh.svg"),
        "play" => include_bytes!("../ui/icons/play.svg"),
        "search" => include_bytes!("../ui/icons/search.svg"),
        _ => include_bytes!("../ui/icons/dot.svg"),
    };
    Image::load_from_svg_data(data).unwrap_or_default()
}

// ------------------------------------------------------------------------------- state helpers
impl State {
    fn build(&self) -> Option<Build> {
        let cur = self.l.current().cloned()?;
        if runtime::fits(&self.l, &cur) {
            return Some(cur);
        }
        // xmem's own build on NVIDIA: the first other build, else it (Status says why)
        self.l.cfg.builds.iter().find(|b| runtime::fits(&self.l, b)).cloned().or(Some(cur))
    }

    fn catalog(&mut self, b: &Build) -> Catalog {
        if let Some(c) = self.catalogs.get(&b.id) {
            return c.clone();
        }
        let src = self.l.source(b);
        let c = if src.join("crates").is_dir() { model::scan_catalog(&src, &self.l.state_dir(b).join("catalog.json")) } else { Catalog::new() };
        self.catalogs.insert(b.id.clone(), c.clone());
        c
    }

    /// Changes the build on screen. (That was the saved current build: when it does not fit the card,
    /// the screen shows the first that does, and changes went to the one not shown: a choice made
    /// in a list then never showed.)
    fn edit(&mut self, f: impl FnOnce(&mut Build)) {
        let Some(id) = self.build().map(|b| b.id) else { return };
        if let Some(b) = self.l.cfg.builds.iter_mut().find(|b| b.id == id) {
            f(b);
        }
        self.l.save();
    }

    fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn playing(&self) -> bool {
        self.game_state != "idle"
    }

    fn flash(&mut self, text: &str, ok: bool) {
        self.note(&format!("{} {text}", if ok { "·" } else { "!" }));
        self.progress = Some((if ok { 1.0 } else { 0.0 }, text.to_string(), false));
        self.hide_at = Some(Instant::now() + Duration::from_secs(if ok { 5 } else { 30 }));
    }

    /// Laurel's own log (Logs → Laurel, and laurel.log in its folder, kept under 1 MB): what it
    /// said, the jobs it ran and how they ended, for a report.
    fn note(&mut self, line: &str) {
        let line = format!("{} {line}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
        let path = self.l.home.join("laurel.log");
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000) {
            let _ = std::fs::rename(&path, self.l.home.join("laurel.old.log"));
        }
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{line}");
        }
        self.laurel_lines.push_back(line);
        if self.laurel_lines.len() > 1000 {
            self.laurel_lines.pop_front();
        }
    }

    /// Queues a job, once: one already waiting (a button pressed twice) is not queued again.
    fn enqueue(&mut self, mode: &str, build: &str) {
        if self.queue.iter().any(|(m, b)| m == mode && b == build) {
            return;
        }
        self.queue.push_back((mode.into(), build.into()));
    }
}

/// Frame generation's choices for a build: off, the game's own FSR (when its code has it), and
/// lsfg-vk's multipliers (when lsfg-vk was found to work). (label, value)
fn fg_choices(l: &Laurel, b: &Build, cat: &Catalog) -> Vec<(&'static str, &'static str)> {
    let mut v = vec![("Off", "1")];
    if runtime::fsr_fg_switch(l, b, cat).is_some() {
        v.push(("FSR (the game's)", "fsr"));
    }
    if backend::lsfg_status(l).0 {
        v.extend([("lsfg-vk 2×", "2"), ("lsfg-vk 3×", "3"), ("lsfg-vk 4×", "4")]);
    }
    v
}

// ----------------------------------------------------------------------------------- options
fn opt_row(st: &mut State, d: &options::Def, b: &Build, cat: &Catalog) -> Option<Opt> {
    let l = &st.l;
    let mut o = Opt {
        id: ss(d.id),
        label: ss(d.label),
        note: ss(d.note),
        kind: 0,
        choices: model(vec![]),
        index: 0,
        on: false,
        text: ss(""),
        enabled: true,
        action: ss(""),
        chip: ss(""),
    };
    if d.id == "VICTORY_PIPELINE_BOOK" && !cat.is_empty() && !cat.contains_key(d.id) {
        if l.source(b).join("crates/victory-gpu/src/pipeline/known.rs").exists() {
            o.kind = 4;
            o.chip = ss("always on");
            o.on = true;
            return Some(o);
        }
        return None;
    }
    if !options::readable(d, cat) || (d.id == "VICTORY_FSR_4K" && runtime::plain(l)) {
        return None;
    }
    if d.id == "VICTORY_FSR_4K" && !backend::fsr4_ready(l) {
        o.kind = 3;
        o.action = ss(if backend::gpu_fsr() == 3 { "Set up FSR 3" } else { "Set up FSR 4" });
        // it goes into the runtime's prefix: the runtime first
        let ready = backend::built_at(&runtime::root(l, b));
        o.enabled = ready;
        o.note = ss(if ready { "downloads AMD's FSR files" } else { "after Set up (Status)" });
        return Some(o);
    }
    if d.id == "fg" {
        // the build's own FSR frame generation (when it has it), then lsfg-vk's (when it works)
        let choices = fg_choices(l, b, cat);
        if choices.len() > 1 {
            o.kind = 1;
            let cur = if runtime::fsr_fg_on(b) { "fsr".to_string() } else { b.fg.to_string() };
            o.index = choices.iter().position(|(_, v)| *v == cur).unwrap_or(0) as i32;
            o.choices = model(choices.iter().map(|(t, _)| ss(t)).collect());
            if runtime::fsr_fg_on(b) {
                o.note = ss("the game's own, with its depth and motion");
            } else if !backend::lsfg_status(l).0 && runtime::fsr_fg_switch(l, b, cat).is_some() {
                o.note = ss("lsfg-vk: Check it in Settings → Game");
            }
            return Some(o);
        }
        let (ok, why) = backend::lsfg_status(l);
        if !ok {
            o.kind = 3;
            o.action = ss("Check lsfg-vk");
            let short = why.split(':').last().unwrap_or(&why).trim().to_string();
            o.note = ss(util::clip(&short, 60));
            return Some(o);
        }
    }
    match d.kind {
        Kind::Toggle(..) => {
            o.kind = 0;
            o.on = options::is_on(b, d);
        }
        Kind::Choice(list) => {
            let fsr_list;
            let list: &[(&str, Option<&str>)] = if d.id == "VICTORY_FSR_4K" {
                fsr_list = backend::fsr_choices(l, b);
                &fsr_list
            } else {
                list
            };
            o.kind = 1;
            let cur = options::current(b, d.target);
            let mut labels: Vec<SharedString> = list.iter().map(|(t, _)| if d.id == "VICTORY_FSR_4K" { ss(options::fsr_label(t)) } else { ss(t) }).collect();
            let cur = if d.id == "VICTORY_FSR_4K" && backend::gpu_fsr() == 3 && cur.as_deref().is_some_and(|c| !c.starts_with("3:")) {
                // an FSR 4 choice made before, on a GPU without it: runs as FSR 3 (shown so)
                cur.map(|c| format!("3:{c}"))
            } else {
                cur
            };
            let idx = list.iter().position(|(_, v)| v.map(String::from) == cur);
            o.index = match idx {
                Some(i) => i as i32,
                None if cur.is_none() => 0,
                None => {
                    labels.push(ss(format!("{}", cur.unwrap_or_default())));
                    labels.len() as i32 - 1
                }
            };
            o.choices = model(labels);
        }
    }
    if d.id == "VICTORY_FSR_4K" {
        o.enabled = b.console != "series-s";
        if !o.enabled {
            o.note = ss("Series X only");
        } else if backend::gpu_fsr() == 3 && !backend::fsr3_ready(l, b) && !backend::fsr3_auto(l, b) {
            o.note = ss("FSR 3 needs Laurel's fsr3 patch in this build (Builds → Patches)");
        } else if backend::gpu_fsr() == 3 {
            o.note = ss("your GPU has no FSR 4: AMD's FSR 3.1");
        } else if !backend::fsr3_ready(l, b) && b.kind == "xmem" {
            o.note = ss("FSR 3.1 too: turn on the fsr3 patch in Builds → Patches");
        }
    }
    if d.id == "VICTORY_PIPELINE_BOOK" {
        o.note = ss(match b.values.get(d.id).map(String::as_str) {
            Some("1") => "on: slower loading; Warm makes what it recorded".to_string(),
            Some(_) => "off".to_string(),
            None if backend::book_auto(l, b) => "Auto: recording until pipelines are made ahead".to_string(),
            None => {
                let (_, made, book) = backend::pipelines(l, b);
                format!("Auto: off (book {}, {made} made ahead)", util::human(book))
            }
        });
    }
    if d.id == "VICTORY_START_WARM" {
        o.note = ss(if o.on { "before the window opens (no stutter)" } else { "off: quick start, stutters at first" });
    }
    if d.id == "hud" {
        o.note = ss("right Shift + F12 in game");
    }
    Some(o)
}

fn launch_rows(st: &mut State, b: &Build) -> Vec<Opt> {
    let cat = st.catalog(b);
    let mut rows: Vec<Opt> = DEFS.iter().filter(|d| d.place == MAIN).filter_map(|d| opt_row(st, d, b, &cat)).collect();
    // the controller: the prefix's, for every build that runs in it
    let state = runtime::ps_xinput_on(&st.l);
    let mut pad = opt("r:controller", "PlayStation controller", if state.is_some() { "DualSense, DualShock as an Xbox one".into() } else { "set once the prefix is made".into() }, 0);
    pad.on = state.unwrap_or(st.l.cfg.ps_xinput);
    pad.enabled = state.is_some();
    rows.push(pad);
    // the mod menu: added once (its zip or exe), then on or off
    let mut menu = if runtime::zrox_exe(&st.l).exists() {
        let ver = runtime::zrox_version(&st.l).map(|v| format!(" {v}")).unwrap_or_default();
        let mut t = opt("r:zrox", &format!("Mod menu (Z-ROX{ver})"), "F4 or RB + D-pad left in game · a newer one: Settings → General".into(), 0);
        t.on = st.l.cfg.zrox;
        t
    } else {
        let mut a = opt("r:zrox-add", "Mod menu (Z-ROX)", "its zip or Z-ROX.exe".into(), 3);
        a.action = ss("Add…");
        a
    };
    menu.enabled = true;
    rows.push(menu);
    rows
}

fn matches(search: &str, parts: &[&str]) -> bool {
    let s = search.trim().to_lowercase();
    s.is_empty() || parts.iter().any(|p| p.to_lowercase().contains(&s))
}

fn settings_groups(st: &mut State, b: &Build, search: &str) -> Vec<Group> {
    let cat = st.catalog(b);
    let mut out = vec![];
    if !search.trim().is_empty() {
        let main: Vec<Opt> = DEFS
            .iter()
            .filter(|d| d.place == MAIN && matches(search, &[d.label, d.id]))
            .map(|d| Opt { id: ss(d.id), label: ss(d.label), note: ss(""), kind: 4, choices: model(vec![]), index: 0, on: false, text: ss(""), enabled: true, action: ss(""), chip: ss("on the main screen") })
            .collect();
        if !main.is_empty() {
            out.push(Group { title: ss("ON THE MAIN SCREEN"), note: ss(""), opts: model(main) });
        }
    }
    for g in GROUPS {
        let rows: Vec<Opt> = DEFS
            .iter()
            .filter(|d| d.place == *g && matches(search, &[d.label, d.note, d.id]))
            .filter_map(|d| opt_row(st, d, b, &cat))
            .collect();
        if !rows.is_empty() {
            out.push(Group { title: ss(*g), note: ss(""), opts: model(rows) });
        }
    }
    out
}

/// The switch manager: every switch the build's code reads (with the comment above where it reads
/// it) and the runtime's variables, by area, with your notes. Shows what you set, all, or one area.
/// The start of the build's own switch names: VICTORY_, or a renamed fork's (LARP_).
fn build_prefix(l: &Laurel, b: &Build) -> String {
    if b.kind == "repo" { model::switch_prefix(&l.source(b)) } else { "VICTORY_".into() }
}

/// A switch as the build calls it (Laurel keeps a renamed fork's under VICTORY_, its options' names).
fn shown_name(prefix: &str, k: &str) -> String {
    match k.strip_prefix("VICTORY_") {
        Some(rest) if prefix != "VICTORY_" => format!("{prefix}{rest}"),
        _ => k.to_string(),
    }
}

/// Back from the build's name to the one Laurel keeps it under.
fn stored_name(prefix: &str, name: &str) -> String {
    match name.strip_prefix(prefix) {
        Some(rest) if prefix != "VICTORY_" => format!("VICTORY_{rest}"),
        _ => name.to_string(),
    }
}

fn switch_rows(st: &mut State, b: &Build, search: &str) -> (Vec<SwitchRow>, String, Vec<SharedString>, i32) {
    let cat = st.catalog(b);
    let prefix = build_prefix(&st.l, b);
    // those with a place of their own (main screen, Settings groups) are not listed twice
    let placed: Vec<&str> = DEFS.iter().filter_map(|d| if let Target::Var(v) = d.target { Some(v) } else { None }).collect();
    let mut all: Vec<(String, String, String, String)> = cat
        .iter()
        .filter(|(k, _)| !placed.contains(&k.as_str()))
        .map(|(k, (doc, def, group))| (k.clone(), doc.clone(), def.clone(), if group.is_empty() { "Other".into() } else { group.clone() }))
        .collect();
    for (k, group, doc) in options::ENV_DOCS {
        all.push((k.to_string(), doc.to_string(), String::new(), group.to_string()));
    }
    let area = |g: &str| g.split(" · ").next().unwrap_or(g).to_string();
    let mut areas: Vec<String> = all.iter().map(|(_, _, _, g)| area(g)).collect();
    areas.sort();
    areas.dedup();
    let mut choices = vec![ss("Set by you"), ss("All")];
    choices.extend(areas.iter().map(ss));
    let index = match st.switch_group.as_str() {
        "" => 0,
        "*" => 1,
        g => areas.iter().position(|a| a == g).map(|i| i as i32 + 2).unwrap_or(0),
    };
    let notes = &st.l.cfg.notes;
    let rows: Vec<SwitchRow> = all
        .iter()
        .filter(|(k, _, _, g)| match st.switch_group.as_str() {
            "" => b.values.contains_key(k) || !search.trim().is_empty(),
            "*" => true,
            sel => area(g) == sel,
        })
        .filter(|(k, doc, _, g)| matches(search, &[k, &shown_name(&prefix, k), doc, g, notes.get(k).map(String::as_str).unwrap_or("")]))
        .take(150)
        .map(|(k, doc, def, g)| {
            let doc = if doc.len() > 260 { format!("{}…", &doc[..doc.char_indices().nth(260).map(|(i, _)| i).unwrap_or(doc.len())]) } else { doc.clone() };
            SwitchRow {
                name: ss(shown_name(&prefix, k)),
                value: ss(b.values.get(k).cloned().unwrap_or_default()),
                doc: ss(if def.is_empty() { doc } else if doc.is_empty() { format!("default {def}") } else { format!("{doc} · default {def}") }),
                group: ss(g),
                note: ss(notes.get(k).cloned().unwrap_or_default()),
                set: b.values.contains_key(k),
            }
        })
        .collect();
    let note = if cat.is_empty() {
        "This build's own switches are not known (no source); the runtime's are.".to_string()
    } else if st.switch_group.is_empty() && search.trim().is_empty() {
        format!("{} switches here; those you set are listed. Pick All or an area, or search. Descriptions come from the build's own code, so a new build brings its own.", all.len())
    } else {
        format!("{} shown of {}.", rows.len(), all.len())
    };
    (rows, note, choices, index)
}

fn global_rows(st: &State) -> Vec<Opt> {
    let l = &st.l;
    let o = |id: &str, label: &str, note: String, kind: i32, on: bool, text: String, action: &str| Opt {
        id: ss(id),
        label: ss(label),
        note: ss(note),
        kind,
        choices: model(vec![]),
        index: 0,
        on,
        text: ss(text),
        enabled: true,
        action: ss(action),
        chip: ss(""),
    };
    vec![
        o("g:game", "Game folder", "your dump of the game".into(), 5, false, l.cfg.game_dir.clone(), ""),
        o("g:pickgame", "Choose the game folder", String::new(), 3, false, String::new(), "Choose…"),
        o("g:autoupdate", "Check for updates", "every 30 min: Laurel updates itself; xmem's and repos' are downloaded, built by Update in Status".to_string(), 0, l.cfg.auto_update, String::new(), ""),
        o("g:applyupdates", "Build updates by themselves", "off: a repo that takes PRs fast is not rebuilt at every start; on: xmem and repos are updated and built when idle".into(), 0, l.cfg.apply_updates, String::new(), ""),
        o("g:autobuild", "Build new repos", "as soon as they appear in repos/".into(), 0, l.cfg.auto_build, String::new(), ""),
        o("g:hudapp", "MangoHud as gamescope's overlay", "off: in the game (right Shift + F12 works); on: gamescope's mangoapp, may not come back once hidden".into(), 0, l.cfg.hud_mangoapp, String::new(), ""),
        o("g:zrox", &format!("Mod menu (Z-ROX{})", runtime::zrox_version(l).map(|v| format!(" {v}")).unwrap_or_default()), if runtime::zrox_exe(l).exists() { "a newer one: its zip or Z-ROX.exe (it replaces this one)".into() } else { "not added: its zip or Z-ROX.exe".into() }, 3, false, String::new(), if runtime::zrox_exe(l).exists() { "Update…" } else { "Add…" }),
        o("g:keeppipes", "Keep old pipelines", "off: once a build has run, the pipelines of builds before go (those of builds kept to turn a PR back stay)".into(), 0, l.cfg.keep_old_pipelines, String::new(), ""),
        o("g:prunepipes", "Old pipelines", "of builds before, in every build's cache".into(), 3, false, String::new(), "Remove now"),
        o("g:home", "Laurel folder", l.home.display().to_string(), 3, false, String::new(), "Open"),
        o("g:move", "Move it", "to an empty folder, on another drive too (a link stays here)".into(), 3, false, String::new(), "Move…"),
    ]
}

fn opt(id: &str, label: &str, note: String, kind: i32) -> Opt {
    Opt { id: ss(id), label: ss(label), note: ss(note), kind, choices: model(vec![]), index: 0, on: false, text: ss(""), enabled: true, action: ss(""), chip: ss("") }
}

/// The Runtime panel: the card, Wine or Proton, the prefix, patches, and xmem or the shader compiler.
/// What a build can run on: (Build.runtime value, label). Auto first, saying what it picked.
fn build_runtimes(l: &Laurel, b: &Build) -> Vec<(&'static str, String)> {
    let (auto, _) = runtime::auto(l, b);
    let mut v = vec![("", format!("Auto · {}", kind_label(auto))), ("xmem", "xmem".to_string())];
    if b.kind == "repo" && runtime::has_own(&l.source(b)) {
        v.push(("own", "Its own runtime".into()));
    }
    v.push(("proton", "Proton only".into()));
    v
}

fn kind_label(k: runtime::Kind) -> &'static str {
    match k {
        runtime::Kind::Xmem => "xmem",
        runtime::Kind::Own => "its own",
        runtime::Kind::Plain => "Proton",
    }
}

fn runtime_note(l: &Laurel, b: &Build) -> String {
    let (_, why) = runtime::auto(l, b);
    match (b.runtime.as_str(), runtime::kind(l, b)) {
        ("", _) => format!("auto: {why}"),
        (_, runtime::Kind::Own) => "its own run.sh, set up with its own patches".into(),
        (_, runtime::Kind::Xmem) => "xmem's runtime (its parts below)".into(),
        (_, runtime::Kind::Plain) => "a plain Proton: entirely on its own".into(),
    }
}

/// The plain path's Proton changes: it gets a prefix of its own (Proton makes it at the next start);
/// the old one stays for changing back.
fn set_proton(st: &mut State, p: &Path) {
    let (old, cur) = (runtime::wine_label(&st.l), runtime::prefix(&st.l).display().to_string());
    st.l.cfg.prefix_wine.entry(cur).or_insert(old);
    st.l.cfg.nv_proton = p.display().to_string();
    st.l.cfg.nv_prefix.clear();
    let (made, name) = (runtime::prefix(&st.l).display().to_string(), runtime::wine_label(&st.l));
    st.l.cfg.prefix_wine.entry(made).or_insert(name);
    st.l.save();
    st.flash("Proton changed: it gets a prefix of its own; the old one is kept", true);
}

/// The runtime's Wine changes (None: the system's): it moves to a prefix made with the new Wine
/// (the one made before, else a new one); the old prefix stays for changing back.
fn set_wine(st: &mut State, proton: Option<PathBuf>) {
    let (old, cur) = (runtime::wine_label(&st.l), runtime::prefix(&st.l).display().to_string());
    st.l.cfg.prefix_wine.entry(cur).or_insert(old);
    match &proton {
        None => {
            backend::set_conf(&st.l, "PROTON", None);
            backend::set_conf(&st.l, "USE_SYSTEM_WINE", Some("1"));
        }
        Some(p) => {
            backend::set_conf(&st.l, "USE_SYSTEM_WINE", None);
            backend::set_conf(&st.l, "PROTON", Some(&p.display().to_string()));
        }
    }
    // a build's own runtime keeps its one prefix
    if runtime::kind_cur(&st.l) != runtime::Kind::Xmem {
        st.flash("Wine changed: run Set up (Status) to make its prefix", true);
        return;
    }
    // not set up yet: setup makes the prefix, with this Wine
    if !backend::built_at(&st.l.xmem()) {
        st.l.save();
        st.flash("Wine changed: Set up (Status) makes the prefix with it", true);
        return;
    }
    let wine = runtime::wine_label(&st.l);
    match runtime::prefix_for_wine(&st.l, &wine) {
        Some(p) => {
            st.l.cfg.prefix = if p == st.l.xmem().join("local/prefix") { String::new() } else { p.display().to_string() };
            st.flash(&format!("{wine}: back to its prefix ({})", util::tilde(&p)), true);
        }
        None => {
            let dir = runtime::wine_prefix_dir(&st.l).display().to_string();
            st.enqueue("prefix", &dir);
            start_next(st);
            st.flash(&format!("{wine}: making a prefix for it; the old one is kept"), true);
        }
    }
    st.l.save();
}

/// A newer GE-Proton was downloaded: it replaces the one in use, and the prefix moves to it.
fn ge_updated(st: &mut State, id: &str) {
    let (tag, old) = id.split_once('\t').unwrap_or((id, ""));
    // its folder: the tag, or the tag with -x86_64 (as GE names them since 11)
    let new = backend::protons().into_iter().find(|p| p.file_name().is_some_and(|n| runtime::ge_version(&n.to_string_lossy()).is_some() && runtime::ge_version(&n.to_string_lossy()) == runtime::ge_version(tag)));
    let old = Some(PathBuf::from(old)).filter(|p| p.file_name().is_some_and(|n| runtime::ge_version(&n.to_string_lossy()).is_some()));
    let (Some(new), Some(old)) = (new, old) else {
        st.flash(&format!("{tag} is installed: choose it under Runtime"), true);
        return;
    };
    st.prefix_sizes.clear();
    if let Some(p) = runtime::move_to_ge(&mut st.l, &old, &new) {
        // the runtime's DLLs back into the prefix, over what the new Wine's first start puts there
        st.enqueue("prefix", &p.display().to_string());
        start_next(st);
    }
    st.l.save();
    st.flash(&format!("{tag} in use; your prefix moved to it ({} stays installed)", old.file_name().unwrap_or_default().to_string_lossy()), true);
}

/// GE-Proton 11-15 for the current build: chosen when installed, else downloaded (then chosen).
fn use_ge(st: &mut State) {
    match runtime::ge() {
        Some(ge) if runtime::plain(&st.l) => set_proton(st, &ge),
        Some(ge) => set_wine(st, Some(ge)),
        None => {
            st.enqueue("ge", "");
            start_next(st);
        }
    }
}

fn runtime_groups(st: &mut State) -> Vec<Group> {
    let l = &st.l;
    let nv = runtime::nvidia(l);
    let plain = runtime::plain(l);
    let mut groups = vec![];
    let found = runtime::detect();
    let mut gpu = opt("r:gpu", "Graphics card", format!("found here: {}. Changing it needs Set up again.", if found.is_empty() { "none".into() } else { found.join(", ") }), 1);
    gpu.choices = model(vec![ss("AMD · xmem"), ss("NVIDIA · Proton")]);
    gpu.index = if nv { 1 } else { 0 };
    groups.push(Group { title: ss("GRAPHICS CARD"), note: ss(""), opts: model(vec![gpu]) });

    // AMD: per build, what it runs on (decided from what it brings, unless set); xmem part by part
    if !nv {
        let mut rows = vec![];
        if let Some(b) = st.build() {
            let choices = build_runtimes(l, &b);
            let mut this = opt("r:buildruntime", &format!("{} runs on", b.name), runtime_note(l, &b), 1);
            this.choices = model(choices.iter().map(|(_, label)| ss(label)).collect());
            this.index = choices.iter().position(|(v, _)| *v == b.runtime).unwrap_or(0) as i32;
            rows.push(this);
        }
        let mut how = opt("r:amdruntime", "Windows builds run on", "builds without a runtime of their own, when set to Auto".into(), 1);
        how.choices = model(vec![ss("xmem"), ss("Proton only")]);
        how.index = if l.cfg.amd_runtime == "proton" { 1 } else { 0 };
        rows.push(how);
        if runtime::kind_cur(l) == runtime::Kind::Xmem {
            for (key, label, off) in [
                ("radv", "Patched RADV", if runtime::system_radv().is_some() { "off: the system's RADV" } else { "off needs the system's RADV (vulkan-radeon)" }),
                ("vkd3d", "Patched vkd3d-proton", if runtime::stock_vkd3d().is_some() { "off: Proton's own, in a prefix of its own" } else { "off needs a Proton with vkd3d-proton" }),
                ("wineserver", "Patched wineserver", "off by default: GE-Proton 11-15's has the change; only used with System Wine"),
            ] {
                let mut t = opt(&format!("r:part:{key}"), label, off.into(), 0);
                t.on = runtime::xmem_part(l, key);
                rows.push(t);
            }
        }
        groups.push(Group { title: ss("RUNTIME"), note: ss(""), opts: model(rows) });
    }

    let protons = backend::protons();
    let wine = if plain {
        let cur = runtime::nv_proton(l);
        let mut w = opt("r:nvproton", "Proton", if nv && cur.as_ref().is_some_and(|p| runtime::cachyos(p)) { "proton-cachyos crashed in NVIDIA's shader compiler before: GE-Proton 11-15 is the default".into() } else { "for every build".into() }, 1);
        w.choices = model(protons.iter().map(|p| ss(p.file_name().unwrap_or_default().to_string_lossy())).collect());
        w.index = cur.and_then(|c| protons.iter().position(|p| *p == c)).unwrap_or(0) as i32;
        w
    } else {
        let conf = backend::run_conf(l);
        let system = conf.lines().any(|x| x.trim() == "USE_SYSTEM_WINE=1");
        let current = backend::conf_value(&conf, "PROTON");
        let mut names = vec![ss("System Wine")];
        let mut index = 0;
        for (i, p) in protons.iter().enumerate() {
            names.push(ss(p.file_name().unwrap_or_default().to_string_lossy()));
            if !system && current.as_deref() == Some(p.display().to_string().as_str()) {
                index = i as i32 + 1;
            }
        }
        // a Proton set in run.conf from somewhere Laurel does not look: shown as it is, not as System Wine
        if let Some(c) = current.filter(|c| !system && index == 0 && !c.is_empty()) {
            names.push(ss(format!("{} (set in run.conf)", Path::new(&c).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(c.clone()))));
            index = names.len() as i32 - 1;
        }
        let mut w = opt("r:wine", "Wine", "for every build; another Wine wants its own prefix".into(), 1);
        w.choices = model(names);
        w.index = index;
        w
    };
    groups.push(Group { title: ss("WINE"), note: ss(""), opts: model(vec![wine]) });

    let list = runtime::list(l);
    let cur = runtime::prefix(l);
    let mut p = opt("r:prefix", "Prefix", util::tilde(&cur), 1);
    p.choices = model(list.iter().map(|(n, _)| ss(n)).collect());
    p.index = list.iter().position(|(_, path)| *path == cur).unwrap_or(0) as i32;
    let mut shared = opt("r:sharedprefix", "All builds in one prefix", "xmem's; a fork whose vkd3d-proton differs keeps its own".into(), 0);
    shared.on = l.cfg.shared_prefix;
    let mut new = opt("r:newprefix", "New prefix", if plain { "a fresh one; Proton fills it at the next start".into() } else { "a fresh one with xmem's Wine and DLLs, to try".into() }, 3);
    new.action = ss("New prefix");
    let mut open = opt("r:openprefix", "Open the prefix", String::new(), 3);
    open.action = ss("Open");
    let prefix_rows = if plain { vec![p, new, open] } else { vec![p, shared, new, open] };
    groups.push(Group { title: ss("PREFIX"), note: ss(""), opts: model(prefix_rows) });

    // every prefix: whose it is, which builds run in it, its size and Wine; Laurel's own that no
    // build uses can go
    let mut rows = vec![];
    st.prefix_rows.clear();
    for (_, path) in &list {
        // sizes are counted in the background (a prefix holds tens of thousands of files)
        let size = st.prefix_sizes.get(path).copied();
        if size.is_none() && !st.sizing {
            st.sizing = true;
            let (q, paths) = (st.asyncs.clone(), list.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>());
            std::thread::spawn(move || {
                let sizes = paths.into_iter().map(|p| { let n = util::dir_size(&p); (p, n) }).collect();
                q.lock().unwrap().push_back(Async::Sizes(sizes));
            });
        }
        let wine = st.l.cfg.prefix_wine.get(&path.display().to_string()).cloned();
        let users = runtime::used_by(&st.l, path);
        let laurels = path.starts_with(runtime::prefixes_dir(&st.l));
        let own_of = st.l.cfg.builds.iter().find(|b| b.kind == "repo" && *path == st.l.source(b).join("local/prefix")).map(|b| b.name.clone());
        let name = if *path == st.l.xmem().join("local/prefix") {
            "xmem's own".to_string()
        } else if let Some(n) = own_of {
            format!("{n}'s own")
        } else if laurels {
            format!("{} (made by Laurel)", wine.clone().unwrap_or_else(|| path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()))
        } else {
            format!("{} (not Laurel's)", util::tilde(path))
        };
        let i = st.prefix_rows.len();
        st.prefix_rows.push(path.clone());
        let mut note = vec![if users.is_empty() { "used by no build".to_string() } else { format!("used by {}", users.join(", ")) }, size.map(util::human).unwrap_or_else(|| "size…".into())];
        if let Some(w) = &wine {
            note.push(w.clone());
        }
        if laurels || *path == st.l.xmem().join("local/prefix") {
            note.push(util::tilde(path));
        }
        let can = runtime::deletable(&st.l, path).is_some();
        let mut o = opt(&format!("r:delprefix:{i}"), &name, note.join(" · "), if can { 3 } else { 4 });
        o.action = ss("Delete");
        // a runtime's own (xmem's, a build's) is kept too: its setup made it
        let runtimes = *path == st.l.xmem().join("local/prefix") || st.l.cfg.builds.iter().any(|b| b.kind == "repo" && *path == st.l.source(b).join("local/prefix"));
        o.chip = ss(if !users.is_empty() { "in use" } else if laurels || runtimes { "kept" } else { "left alone" });
        o.on = !users.is_empty();
        rows.push(o);
    }
    let l = &st.l;
    groups.push(Group {
        title: ss("PREFIXES"),
        note: ss("A Wine or Proton change makes a prefix for it and keeps the old one, to switch back. Laurel's own that no build uses can be deleted."),
        opts: model(rows),
    });

    if plain {
        let mut d = opt("r:dxc", "DirectX shader compiler", if runtime::dxc_ready(l) { util::tilde(runtime::dxc_dir(l)) } else { "needed by NVIDIA builds".into() }, if runtime::dxc_ready(l) { 4 } else { 3 });
        d.action = ss("Get");
        d.chip = ss("in place");
        d.on = true;
        groups.push(Group { title: ss("SHADER COMPILER"), note: ss(""), opts: model(vec![d]) });
    } else {
        let mut x = opt("r:xmem", "xmem", if backend::is_git(l) { "updates from GitHub".into() } else { "not connected to GitHub yet: Update (Status) connects it".into() }, 5);
        x.text = ss(util::tilde(l.xmem()));
        groups.push(Group { title: ss("XMEM"), note: ss(""), opts: model(vec![x]) });
    }
    groups
}

/// Log lines broken to `cols` characters, at a space where there is one.
fn wrap_log<'a>(lines: impl Iterator<Item = &'a String>, cols: usize) -> String {
    let mut out = String::new();
    for line in lines {
        let mut rest: Vec<char> = line.chars().collect();
        loop {
            if rest.len() <= cols {
                out.extend(rest.iter());
                out.push('\n');
                break;
            }
            let cut = rest[..cols].iter().rposition(|c| *c == ' ').filter(|&i| i > cols / 2).map(|i| i + 1).unwrap_or(cols);
            out.extend(rest[..cut].iter());
            out.push('\n');
            rest.drain(..cut);
        }
    }
    out.pop();
    out
}

// ----------------------------------------------------------------------------------- refresh
fn refresh(app: &App, st: &mut State) {
    let Some(b) = st.build() else {
        app.set_game_title(ss("No build"));
        app.set_game_sub(ss("Add a repo under Builds"));
        return;
    };
    let l = &st.l;
    // top bar
    let visible: Vec<&Build> = l.cfg.builds.iter().filter(|x| runtime::fits(l, x)).collect();
    sync(app.get_profiles(), visible.iter().map(|x| ss(&x.name)).collect(), |a, b| a == b, |m| app.set_profiles(m));
    app.set_profile_index(visible.iter().position(|x| x.id == b.id).unwrap_or(0) as i32);
    st.visible = visible.iter().map(|x| x.id.clone()).collect();
    let l = &st.l;
    // the build's own presets (its play.ps1, presets/*.bat), then yours
    let mut list = presets::from_play_ps1(&l.source(&b), backend::fsr4_ready(l));
    list.extend(presets::from_bat_presets(&l.source(&b)));
    list.extend(presets::own(&l.home.join("presets")));
    // a preset saved under its old name ("<build>: as its authors play") is the same one renamed
    if let Some(new) = presets::renamed(&b.name, &b.preset).filter(|n| !list.iter().any(|p| p.name == b.preset) && list.iter().any(|p| &p.name == n)) {
        if let Some(x) = st.l.cfg.builds.iter_mut().find(|x| x.id == b.id) {
            x.preset = new;
        }
        st.l.save();
        return refresh(app, st);
    }
    let label = presets::label(&b, &list);
    let mut names: Vec<SharedString> = list.iter().map(|p| ss(&p.name)).collect();
    // the chosen one, changed since: marked on its own entry (choosing it again puts it back);
    // none chosen: "Custom" first
    let index = match list.iter().position(|p| p.name == b.preset) {
        Some(i) => {
            names[i] = ss(&label);
            st.preset_offset = 0;
            i as i32
        }
        None => {
            names.insert(0, ss("Custom"));
            st.preset_offset = 1;
            0
        }
    };
    sync(app.get_presets(), names, |a, b| a == b, |m| app.set_presets(m));
    app.set_preset_index(index);
    app.set_preset_custom(list.iter().any(|p| p.name == b.preset && p.origin == presets::Origin::Own));
    st.preset_list = list;
    // banner
    let game = l.game();
    let (gname, _, _) = model::game_info(&game);
    app.set_game_title(ss(if l.cfg.game_dir.is_empty() { "No game chosen yet".to_string() } else { gname }));
    let nv_proton = runtime::nv_proton(l).and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_else(|| "no Proton".into());
    let wine = if runtime::plain(l) { nv_proton.as_str() } else if !l.xmem().join("run.sh").exists() { "no runtime yet" } else if backend::run_conf(l).lines().any(|x| x.trim() == "USE_SYSTEM_WINE=1") { "System Wine" } else { "Proton" };
    let console = if b.console == "series-s" { "Series S" } else { "Series X" };
    let kind = match runtime::kind(l, &b) {
        _ if runtime::nvidia(l) => "NVIDIA",
        runtime::Kind::Plain => "on Proton",
        runtime::Kind::Own => "its own runtime",
        runtime::Kind::Xmem if b.kind == "xmem" => "xmem",
        runtime::Kind::Xmem => "on xmem",
    };
    let kind = if b.name.eq_ignore_ascii_case(kind) { String::new() } else { format!(" · {kind}") };
    app.set_game_sub(ss(format!("{}{kind} · {wine} · {console}", b.name)));
    let art = game.join("xbs_splash.png");
    if art.exists() {
        app.set_art(Image::load_from_path(&art).unwrap_or_default());
        app.set_has_art(true);
    } else {
        app.set_has_art(false);
    }
    refresh_live(app, st);
    let launch = launch_rows(st, &b);
    sync(app.get_launch(), launch, same_opt, |m| app.set_launch(m));
    refresh_checks(app, st);
    refresh_sheet(app, st);
}

/// What changes every tick: buttons, status, progress, performance.
fn refresh_live(app: &App, st: &mut State) {
    let w = app.window();
    app.set_wide(w.size().width as f32 / w.scale_factor().max(0.1) >= 1000.0);
    let playing = st.playing();
    app.set_wait_reason(ss(wait_reason(st)));
    app.set_playing(playing);
    app.set_busy(st.busy());
    let (text, state) = if st.busy() {
        (tasks::title(&st.job.as_ref().unwrap().mode).to_string(), "busy")
    } else {
        match st.game_state {
            "starting" => ("Starting".into(), "busy"),
            "running" => ("● Playing".into(), "good"),
            "stopping" => ("Stopping".into(), "busy"),
            _ => ("Ready".into(), ""),
        }
    };
    app.set_status_text(ss(text));
    app.set_status_state(ss(state));
    app.set_play_text(ss(match st.game_state {
        "running" => "Playing",
        "starting" => "Starting…",
        _ => "Play",
    }));
    app.set_play_enabled(!playing && !st.busy());
    match &st.progress {
        Some((v, t, c)) => {
            app.set_progress_visible(true);
            app.set_progress_value(*v);
            app.set_progress_text(ss(t));
            app.set_progress_cancellable(*c);
        }
        None => app.set_progress_visible(false),
    }
    match (&st.frame, playing) {
        (Some(f), true) => {
            app.set_fps_big(ss(format!("{:.0} fps", f.fps)));
            app.set_fps_detail(ss(format!("{:.1} ms a frame · CPU {:.1} · GPU {:.1}\n{:.0} draws{}", f.ms, f.cpu, f.gpu, f.draws, if f.dropped > 0.0 { format!(" · {:.0} dropped", f.dropped) } else { String::new() })));
        }
        _ => {
            app.set_fps_big(ss("—"));
            app.set_fps_detail(ss(if playing { "waiting for the first frame" } else { "not running" }));
        }
    }
}

/// What play() tests before starting, for the steps the main button names (steps.rs).
fn step_facts(l: &Laurel, b: &Build) -> steps::Facts {
    let kind = runtime::kind(l, b);
    let root = runtime::root(l, b);
    let plain = kind == runtime::Kind::Plain;
    let ready = plain || backend::built_at(&root);
    let exe = l.exe(b).exists();
    let (need, _) = advice::missing(l, b);
    steps::Facts {
        proton_way: plain,
        nvidia: runtime::nvidia(l),
        packages_missing: !need.is_empty() && (!ready || !exe),
        game: !l.cfg.game_dir.is_empty(),
        nvidia_build: runtime::fits(l, b),
        // as Status has it: proton-cachyos crashed in NVIDIA's shader compiler, so it does not count there
        proton: runtime::nv_proton(l).is_some_and(|p| !(runtime::nvidia(l) && runtime::cachyos(&p))),
        compiler: runtime::dxc_ready(l),
        runtime_got: root.join("run.sh").exists(),
        runtime_ready: ready,
        own_exe: b.kind == "exe",
        cargo: advice::has("cargo"),
        xwin: advice::has("cargo-xwin"),
        exe,
    }
}

/// What a Status line is about, for its hover: the words there are Wine's and Vulkan's.
fn check_tip(title: &str) -> &'static str {
    match title {
        "Runtime" => "xmem's runtime: Wine with a patched graphics driver (RADV) and vkd3d-proton, which turns DirectX 12 into Vulkan",
        "Wine" => "What runs the Windows game on Linux",
        "Proton" => "Valve's Wine, as Steam uses it: what runs the Windows game on Linux",
        "Prefix" => "The Windows folder Wine makes for the game: its own C: drive and settings",
        "Game" => "Your dump of the game",
        "Build" => "The program that runs the game, built from its source",
        "Shaders" => "The game's console shaders, translated once for your card",
        "Pipelines" => "Made ahead of time, so the game does not stutter making them while you play",
        "Compiler" => "Microsoft's DirectX shader compiler, which builds on Proton need",
        _ => "",
    }
}

/// Why buttons that start work are off: a job runs (and what waits after it), or the game.
fn wait_reason(st: &State) -> String {
    if let Some(j) = &st.job {
        let more = st.queue.len();
        let then = if more > 0 { format!(", then {more} more") } else { String::new() };
        format!("Waiting for: {}{then}. Buttons that start more work come back when it ends.", tasks::title(&j.mode))
    } else if st.playing() {
        "The game is running: what would change it comes back when it stops.".into()
    } else {
        String::new()
    }
}

/// The folding sections, open as they were left (or as they start: `open`).
fn section_open(l: &Laurel, name: &str, open: bool) -> bool {
    l.cfg.sections.get(name).copied().unwrap_or(open)
}

fn refresh_checks(app: &App, st: &mut State) {
    let Some(b) = st.build() else { return };
    let rows: Vec<Check> = backend::checks(&st.l, &b)
        .into_iter()
        .map(|c| Check { tip: ss(check_tip(&c.title)), key: ss(c.key), ok: c.ok, title: ss(c.title), detail: ss(c.detail), action: ss(c.action) })
        .collect();
    app.set_checks_ok(rows.iter().all(|c| c.ok));
    sync(app.get_checks(), rows, |a, b| a == b, |m| app.set_checks(m));
    // the main button: the first step left before Play, or Play
    let plan = steps::plan(&step_facts(&st.l, &b));
    match steps::next(&plan) {
        Some((n, of, s)) => {
            app.set_next_key(ss(s.key));
            app.set_next_label(ss(s.label));
            app.set_next_note(ss(format!("Step {n} of {of} · {}", s.hint)));
        }
        None => {
            app.set_next_key(ss(""));
            app.set_next_label(ss(""));
            app.set_next_note(ss(""));
        }
    }
    // what is not installed: required first (setup and building fail without it), then optional
    let (need, want) = advice::missing(&st.l, &b);
    let note = match (need.is_empty(), want.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!("Missing or too old, needed: {}", need.join(", ")),
        (true, false) => format!("Not installed, for your settings: {}", want.join(", ")),
        (false, false) => format!("Missing or too old, needed: {} · for your settings: {}", need.join(", "), want.join(", ")),
    };
    st.deps_cmd = advice::install_all(&need.iter().chain(want.iter()).cloned().collect::<Vec<_>>());
    app.set_deps_note(ss(note));
    app.set_deps_cmd(ss(&st.deps_cmd));
    app.set_deps_needed(!need.is_empty());
    let ups = relevant_updates(st);
    let on_runtime = st.l.current().is_some_and(|b| b.kind != "xmem");
    let mut parts = vec![];
    if let Some(v) = &st.restart_ready {
        parts.push(format!("{v}: restart to use it"));
    } else if let Some((_, s)) = ups.get("laurel") {
        parts.push(s.first().cloned().unwrap_or_default());
    }
    if let Some((n, subj)) = ups.get("xmem") {
        // another build on xmem's runtime: what it gets is the runtime's change
        let what = if on_runtime { "xmem's runtime" } else { "xmem" };
        parts.push(format!("{what}: {n} new ({})", subj.first().cloned().unwrap_or_default()));
    }
    // xmem's own build is named above
    for x in st.l.cfg.builds.iter().filter(|x| x.kind == "repo") {
        if let Some((n, _)) = ups.get(&x.id) {
            parts.push(format!("{}: {n} new", x.name));
        }
    }
    if !backend::is_git(&st.l) && st.l.xmem().join("run.sh").exists() {
        parts.push("xmem is not connected to GitHub yet".into());
    }
    app.set_update_note(ss(parts.join(" · ")));
    app.set_update_can(!ups.is_empty() || (!backend::is_git(&st.l) && st.l.xmem().join("run.sh").exists()));
    app.set_restart_ready(st.restart_ready.is_some());
    let recent: Vec<SharedString> = backend::sessions(&st.l, &b, 4)
        .iter()
        .take(3)
        .map(|s| ss(format!("{} · {} · {} · {}", util::ago(s.when), util::minutes(s.seconds), if s.median_ms > 0.0 { format!("{:.0} fps median", 1000.0 / s.median_ms) } else { "no world frames".into() }, s.end)))
        .collect();
    app.set_recent(model(recent));
}

fn refresh_sheet(app: &App, st: &mut State) {
    let Some(b) = st.build() else { return };
    match app.get_sheet().as_str() {
        // Settings: what its open tab shows (Runtime counts prefixes and checks patches: only there)
        "settings" => match app.get_settings_tab() {
            0 | 1 => {
                let search = app.get_search().to_string();
                let g = settings_groups(st, &b, &search);
                app.set_groups(model(g));
                let (sw, note, groups, index) = switch_rows(st, &b, &search);
                app.set_switches(model(sw));
                app.set_switches_note(ss(note));
                app.set_switch_groups(model(groups));
                app.set_switch_group_index(index);
                app.set_extra_env(ss(&b.extra));
            }
            2 => {
                let g = runtime_groups(st);
                app.set_runtime_groups(model(g));
            }
            _ => refresh_laurel(app, st),
        },
        "saves" => refresh_saves(app, st, &b),
        "builds" => refresh_builds(app, st),
        "logs" => {
            app.set_log_tab(st.log_tab);
            let cols = app.get_log_chars().max(40) as usize;
            app.set_game_log(ss(wrap_log(st.game_lines.iter().rev().take(200).rev(), cols)));
            app.set_jobs_log(ss(wrap_log(st.job_lines.iter().rev().take(200).rev(), cols)));
            app.set_laurel_log(ss(wrap_log(st.laurel_lines.iter().rev().take(300).rev(), cols)));
            let items: Vec<Item> = backend::sessions(&st.l, &b, 30)
                .iter()
                .map(|s| Item {
                    key: ss(&s.log),
                    title: ss(format!("{} · {}", util::ago(s.when), util::minutes(s.seconds))),
                    detail: ss(format!("{} · best {} · {}", if s.median_ms > 0.0 { format!("{:.0} fps median", 1000.0 / s.median_ms) } else { "no world frames".into() }, if s.best_ms > 0.0 { format!("{:.0} fps", 1000.0 / s.best_ms) } else { "—".into() }, s.end)),
                    icon: icon("history"),
                    action: ss("Open"),
                    primary: false,
                    current: false,
                })
                .collect();
            app.set_sessions(model(items));
        }
        _ => {}
    }
}

fn title_id(l: &Laurel) -> String {
    model::game_info(&l.game()).2
}

fn refresh_saves(app: &App, st: &mut State, b: &Build) {
    let l = &st.l;
    let title = title_id(l);
    let mine = saves::save_set("Your saves", &l.saves(b), &title);
    let mut items: Vec<Item> = mine
        .containers
        .iter()
        .map(|c| Item { key: ss(""), title: ss(saves::friendly(&c.name)), detail: ss(format!("version {} · {} · saved {}", c.version, util::human(c.size), util::ago(c.modified))), icon: icon("save"), action: ss(""), primary: false, current: false })
        .collect();
    if mine.has_settings {
        items.push(Item { key: ss(""), title: ss("Game settings"), detail: ss("storage/settings"), icon: icon("sliders"), action: ss(""), primary: false, current: false });
    }
    if items.is_empty() {
        items.push(Item { key: ss(""), title: ss("No saves yet"), detail: ss("Import some below, or play."), icon: icon("save"), action: ss(""), primary: false, current: false });
    }
    app.set_saves_mine(model(items));
    let mut known: Vec<(String, PathBuf)> = vec![("xmem's own data folder".into(), l.xmem().join("local/data"))];
    for e in std::fs::read_dir(util::data_home().join("laurel")).into_iter().flatten().flatten() {
        known.push((format!("Old Laurel profile {}", e.file_name().to_string_lossy()), e.path().join("data")));
    }
    // looking for saves to import walks the Trash folders of every drive: in the background, once
    // per opening of the sheet (it was on every refresh, and the sheet waited for it)
    if !st.sources_looking && st.sources_at.is_none() {
        st.sources_looking = true;
        let (q, exclude) = (st.asyncs.clone(), l.saves(b));
        std::thread::spawn(move || {
            let found = saves::find_sources(&known, &title, &exclude);
            q.lock().unwrap().push_back(Async::Sources(found));
        });
    }
    let src: Vec<Item> = st
        .sources
        .iter()
        .enumerate()
        .map(|(i, s)| Item { key: ss(i.to_string()), title: ss(&s.label), detail: ss(format!("{} story save{} · newest {} · {}", s.story(), if s.story() == 1 { "" } else { "s" }, util::ago(s.newest()), s.root.display())), icon: icon("import"), action: ss("Import"), primary: false, current: false })
        .collect();
    let src = if src.is_empty() && st.sources_looking {
        vec![Item { key: ss(""), title: ss("Looking for saves to import…"), detail: ss("in data folders and the Trash"), icon: icon("search"), action: ss(""), primary: false, current: false }]
    } else {
        src
    };
    app.set_saves_sources(model(src));
    let bks: Vec<Item> = saves::backups(&st.l.backups(b))
        .iter()
        .take(12)
        .map(|p| Item {
            key: ss(p.display().to_string()),
            title: ss(p.file_stem().unwrap_or_default().to_string_lossy().replacen('-', " ", 2)),
            detail: ss(format!("{} · {}", util::human(std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)), util::ago(util::mtime(p)))),
            icon: icon("history"),
            action: ss("Restore"),
            primary: false,
            current: false,
        })
        .collect();
    app.set_saves_backups(model(bks));
}

/// Builds → Patches: the selected build's patches (xmem's for xmem), PRs among them, each on or off.
fn build_patch_rows(st: &mut State) -> (String, Vec<Opt>) {
    st.patch_rows.clear();
    let Some(b) = st.l.cfg.builds.get(st.sel).cloned() else { return (String::new(), vec![]) };
    if b.kind == "exe" {
        return (format!("{} (your exe: patch its source and build it yourself)", b.name), vec![]);
    }
    let target = if b.kind == "xmem" { "xmem".to_string() } else { b.id.clone() };
    let mut rows = vec![];
    for p in runtime::patches(&st.l, &target) {
        let i = st.patch_rows.len();
        st.patch_rows.push((target.clone(), p.name.clone()));
        let pr = util::read(runtime::patch_dir(&st.l, &target).join(&p.name)).lines().next().and_then(|l| l.strip_prefix("Laurel-PR: ").map(String::from));
        let label = match &pr {
            Some(r) => format!("PR {r}"),
            None => p.name.trim_end_matches(".patch").to_string(),
        };
        let mut r = opt(&format!("r:patch:{i}"), &label, p.state.to_string(), 0);
        r.on = p.on;
        rows.push(r);
    }
    let mut add = opt(&format!("r:addpatch:{target}"), "Add a patch", "a .patch file, applied with git apply".into(), 3);
    add.action = ss("Add…");
    let mut folder = opt(&format!("r:openpatches:{target}"), "Patch folder", util::tilde(runtime::patch_dir(&st.l, &target)), 3);
    folder.action = ss("Open");
    rows.push(add);
    rows.push(folder);
    (b.name, rows)
}

/// The branches the search matches (all with an empty one), in the list, the repo's own marked.
fn show_branches(app: &App, st: &mut State) {
    st.branch_list = branch_matches(&st.branch_all, &st.branch_search);
    app.set_b_branch_index(st.branch_list.iter().position(|b| *b == st.branch_current).map_or(-1, |i| i as i32));
    app.set_b_branches(model(st.branch_list.iter().map(ss).collect()));
}

/// Branches whose name holds every word of `search`, case aside ("fix rt" finds fix/rt-shadows).
fn branch_matches(all: &[String], search: &str) -> Vec<String> {
    let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    all.iter().filter(|b| { let b = b.to_lowercase(); words.iter().all(|w| b.contains(w.as_str())) }).cloned().collect()
}

fn refresh_builds(app: &App, st: &mut State) {
    let mut branches = None;
    let l = &st.l;
    let ups = st.updates.lock().unwrap().clone();
    let items: Vec<Item> = l
        .cfg
        .builds
        .iter()
        .map(|x| {
            let src = l.source(x);
            let exe = l.exe(x);
            let up = ups.get(if x.kind == "xmem" { "xmem" } else { &x.id });
            let state = if x.kind == "exe" {
                if exe.exists() { format!("your exe · {}", util::tilde(&exe)) } else { format!("exe missing: {}", util::tilde(&exe)) }
            } else if !src.exists() {
                "source missing".to_string()
            } else if exe.exists() {
                format!("built · {}", exe.file_name().unwrap_or_default().to_string_lossy())
            } else {
                "not built".into()
            };
            let git = if src.join(".git").exists() { " · git" } else { "" };
            let (action, primary) = if x.kind == "exe" { ("", false) } else if up.is_some() { ("Update", true) } else if !exe.exists() && src.exists() { ("Build", true) } else { ("Rebuild", false) };
            Item {
                key: ss(&x.id),
                title: ss(format!("{}{}", x.name, match x.kind.as_str() { "xmem" => "  (the runtime)", "exe" => "  (your exe)", _ => "" })),
                detail: ss(format!("{state}{git}{}", up.map(|(n, _)| format!(" · {n} new on GitHub")).unwrap_or_default())),
                icon: icon(if x.kind == "xmem" { "layers" } else { "build" }),
                action: ss(action),
                primary,
                current: x.id == l.cfg.current,
            }
        })
        .collect();
    app.set_builds(model(items));
    st.sel = st.sel.min(l.cfg.builds.len().saturating_sub(1));
    if let Some(x) = l.cfg.builds.get(st.sel) {
        app.set_build_index(st.sel as i32);
        app.set_b_name(ss(&x.name));
        app.set_b_source(ss(if x.kind == "xmem" { l.xmem().display().to_string() } else { x.source.clone() }));
        app.set_b_exe(ss(&x.exe));
        // its branches (a repo of its own: xmem's runtime follows main)
        let (list, current) = if x.kind == "repo" && Path::new(&x.source).join(".git").exists() { backend::branches(Path::new(&x.source)) } else { (vec![], String::new()) };
        app.set_b_branch_current(ss(&current));
        branches = Some((list, current));
        let cloned = x.kind == "repo" && Path::new(&x.source).starts_with(l.home.join("repos")) && Path::new(&x.source).symlink_metadata().is_ok_and(|m| m.is_dir()) && !Path::new(&x.source).parent().is_some_and(|p| p != l.home.join("repos"));
        app.set_build_removable(x.kind != "xmem");
        app.set_remove_confirm(ss(if cloned { "Click again: remove and delete the clone" } else { "Click again to remove" }));
        app.set_b_detail(ss(format!("{} · saves in {} · exe {}", match x.kind.as_str() { "xmem" => "the xmem runtime's own build", "exe" => "an exe you build yourself: Laurel only runs it (no build, update or patches)", _ => "a repo, built and run by Laurel" }, l.saves(x).display(), l.exe(x).display())));
        app.set_b_own_exe(x.kind == "exe");
        app.set_b_has_diag(x.kind == "repo" && model::has_diag(&l.source(x)));
        app.set_b_diag(x.diag);
    }
    if let Some((list, current)) = branches {
        st.branch_all = list;
        st.branch_current = current;
        show_branches(app, st);
    }
    let (pname, prows) = build_patch_rows(st);
    app.set_patches_of(ss(pname));
    app.set_build_patches(model(prows));
}

/// Settings → General's groups: (title, ids).
const GENERAL: &[(&str, &[&str])] = &[
    ("GAME", &["g:game", "g:pickgame", "g:zrox"]),
    ("UPDATES", &["g:autoupdate", "g:applyupdates", "g:autobuild"]),
    ("OVERLAY", &["g:hudapp"]),
    ("PIPELINES OF EARLIER BUILDS", &["g:keeppipes", "g:prunepipes"]),
    ("LAUREL'S FOLDER", &["g:home", "g:move"]),
];

fn general_groups(rows: &[Opt], spec: &[(&str, &[&str])]) -> Vec<Group> {
    spec.iter()
        .map(|(title, ids)| Group { title: ss(*title), note: ss(""), opts: model(ids.iter().filter_map(|id| rows.iter().find(|o| o.id == *id).cloned()).collect()) })
        .collect()
}

/// Settings → General: the game folder, updates, Laurel's folder and the rest of its own, and Clean up.
fn refresh_laurel(app: &App, st: &mut State) {
    let rows = global_rows(st);
    app.set_general_groups(model(general_groups(&rows, GENERAL)));
    let left: Vec<Item> = st
        .leftovers
        .iter()
        .enumerate()
        .map(|(i, o)| Item { key: ss(i.to_string()), title: ss(format!("{} · {}", o.label, util::human(o.size))), detail: ss(&o.detail), icon: icon("folder"), action: ss("Remove"), primary: false, current: false })
        .collect();
    app.set_leftovers(model(left));
    app.set_leftovers_note(ss(&st.leftovers_note));
}

// -------------------------------------------------------------------------------------- jobs
fn start_next(st: &mut State) {
    if st.job.is_some() {
        return;
    }
    let Some((mode, id)) = st.queue.pop_front() else {
        if let Some(pid) = st.play_after.take() {
            launch(st, &pid);
        }
        return;
    };
    let l = &st.l;
    let x = l.xmem();
    let cmd = match mode.as_str() {
        "clone" => {
            // a link to a branch (github.com/someone/fork/tree/branch) clones that branch
            let (url, branch) = match id.split_once("/tree/") {
                Some((u, b)) => (u.to_string(), Some(b.trim_end_matches('/').to_string())),
                None => (id.clone(), None),
            };
            let mut parts = url.trim_end_matches('/').trim_end_matches(".git").rsplit('/');
            let mut name = parts.next().unwrap_or("repo").to_string();
            let owner = parts.next().unwrap_or("").to_string();
            let taken = |n: &str| l.home.join("repos").join(n).symlink_metadata().is_ok();
            // this very repo (and branch) cloned already: said, not cloned twice
            let norm = |u: &str| u.trim().trim_end_matches('/').trim_end_matches(".git").to_lowercase();
            let same = |n: &str| {
                let dir = l.home.join("repos").join(n);
                let origin = std::process::Command::new("git").arg("-C").arg(&dir).args(["remote", "get-url", "origin"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string());
                let head = std::process::Command::new("git").arg("-C").arg(&dir).args(["rev-parse", "--abbrev-ref", "HEAD"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
                origin.is_some_and(|o| norm(&o) == norm(&url)) && branch.as_ref().is_none_or(|b| head.as_deref() == Some(b.as_str()))
            };
            let already = std::fs::read_dir(l.home.join("repos")).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).find(|n| same(n));
            // the same repo again, on another branch: a folder of its own beside the first
            if let Some(b) = &branch {
                if taken(&name) {
                    name = format!("{name}-{}", b.replace(['/', ' '], "-"));
                }
            }
            // another fork with the same name (many are called VIctory): named after its owner too,
            // instead of git failing on a folder that is there
            if taken(&name) && !owner.is_empty() {
                name = format!("{name}-{owner}");
            }
            let base = name.clone();
            let mut n = 2;
            while taken(&name) {
                name = format!("{base}-{n}");
                n += 1;
            }
            let mut argv: Vec<String> = vec!["git".into(), "clone".into(), "--progress".into(), "--filter=blob:none".into()];
            if let Some(b) = branch {
                argv.extend(["-b".into(), b]);
            }
            argv.extend([url, l.home.join("repos").join(name).display().to_string()]);
            match already {
                Some(n) => Some(backend::Cmd { argv: vec!["bash".into(), "-c".into(), r#"echo "$1 is added already (repos/$1)""#.into(), "laurel".into(), n], env: vec![], cwd: l.home.clone() }),
                None => Some(backend::Cmd { argv, env: vec![], cwd: l.home.clone() }),
            }
        }
        "branch" => {
            let (bid, branch) = id.split_once('\t').unwrap_or((&id, ""));
            l.cfg.builds.iter().find(|b| b.id == bid).map(|b| {
                let mut c = backend::branch_command(&l.source(b), branch, runtime::enabled_patches(l, &b.id));
                c.env.push(("LAUREL_OFF_PRS".into(), runtime::off_prs(l, &b.id)));
                c
            })
        }
        "selfupdate" => {
            let url = st.updates.lock().unwrap().get("laurel").and_then(|(_, s)| s.get(1).cloned()).unwrap_or_default();
            selfupdate::command(&url)
        }
        "prefix" => Some(runtime::prefix_command(l, Path::new(&id))),
        "dxc" => Some(runtime::dxc_command(l)),
        "patches" => {
            // the build as it is, kept for the patches it was made with (before they change)
            if let Some(b) = l.cfg.builds.iter().find(|b| (id == "xmem" && b.kind == "xmem") || b.id == id) {
                runtime::keep_exe(l, b);
            }
            runtime::patches_command(l, &id)
        }
        "splitcache" => backend::split_cache_command(l),
        // id: a build's, or empty for every build
        "prunepipes" => {
            let dirs: Vec<PathBuf> = l.cfg.builds.iter().filter(|b| id.is_empty() || b.id == id).flat_map(|b| backend::old_pipelines(l, b)).collect();
            (!dirs.is_empty()).then(|| backend::prune_command(l, &dirs))
        }
        "move" => Some(runtime::move_command(l, Path::new(&id))),
        "pr" => {
            // "<target>\t<owner>/<repo>\t<number>"
            let parts: Vec<&str> = id.split('\t').collect();
            match parts.as_slice() {
                [target, or, n] => or.split_once('/').and_then(|(o, r)| runtime::pr_command(l, target, o, r, n.parse().ok()?)),
                _ => None,
            }
        }
        "ffx" => Some(runtime::ffx_command(l)),
        "controller" => Some(runtime::ps_xinput_command(l, id == "1")),
        // id: the release to update to; empty for the download button (the newest seen, else GE-Proton 11-15)
        "ge" => Some(runtime::ge_command(&match id.split_once('\t') {
            Some((tag, _)) => tag.to_string(),
            None if id.is_empty() => runtime::ge_to_get(),
            None => id.clone(),
        })),
        "xwin" => Some(backend::Cmd { argv: vec!["cargo".into(), "install".into(), "--locked".into(), "cargo-xwin".into()], env: vec![], cwd: l.home.clone() }),
        "getxmem" => Some(backend::Cmd { argv: vec!["git".into(), "clone".into(), "--progress".into(), model::XMEM_URL.into(), l.home.join("xmem").display().to_string()], env: vec![], cwd: l.home.clone() }),
        "pull" => l.cfg.builds.iter().find(|b| b.id == id).map(|b| {
            // Laurel's patches come off for the update and go back on after (a merged PR's goes
            // away); changes of someone's own stop it, as before
            let body = format!(
                r#"set -e
{}
git fetch -q
for p in "$@"; do if git apply --check -R "$p" 2>/dev/null; then git apply -R "$p"; fi; done
if ! git diff --quiet; then
  echo "local changes: not updating"
  for p in "$@"; do apply_patch "$p" >/dev/null || true; done
  exit 1
fi
git merge -q --ff-only @{{u}}
for p in "$@"; do apply_patch "$p"; done
drop_merged_off
echo "at $(git log -1 --format='%h %s')""#,
                runtime::APPLY_PATCH
            );
            let mut argv: Vec<String> = vec!["bash".into(), "-c".into(), body, "laurel".into()];
            argv.extend(runtime::enabled_patches(l, &b.id));
            backend::Cmd { argv, env: vec![("LAUREL_OFF_PRS".into(), runtime::off_prs(l, &b.id))], cwd: l.source(b) }
        }),
        _ => {
            let b = l.cfg.builds.iter().find(|b| b.id == id).cloned().or_else(|| l.current().cloned());
            b.and_then(|b| {
                // the build's runtime (xmem's or its own) gets the game, and a run.conf before its setup
                let root = runtime::root(l, &b);
                if mode == "setup" {
                    backend::first_conf(l, &root);
                }
                if ["shaders", "warm", "play"].contains(&mode.as_str()) && !l.cfg.game_dir.is_empty() {
                    backend::set_conf_at(&root, "GAME", Some(&l.cfg.game_dir));
                }
                backend::command(l, &b, &mode)
            })
        }
    };
    let Some(cmd) = cmd else {
        st.flash(&format!("{mode}: not available here"), false);
        st.queue.clear();
        // (the game was to start after these: not now)
        st.play_after = None;
        return;
    };
    // a run left over (its scope still up) would make run.sh refuse: "already running"
    if ["shaders", "warm"].contains(&mode.as_str()) && !st.playing() {
        for u in backend::stop_stale_scopes(&st.l) {
            st.note(&format!("stopped {u}, left over from an earlier run"));
        }
    }
    let total = st.l.cfg.builds.iter().find(|b| b.id == id).map(|b| backend::meta(&st.l, b)["shader_total"].as_u64().unwrap_or(26000)).unwrap_or(26000);
    st.job_last.clear();
    st.note(&format!("job {mode} {id}: {}", cmd.argv.iter().take(3).cloned().collect::<Vec<_>>().join(" ")));
    st.job = Some(tasks::Job::start(&mode, &id, cmd, total));
    st.job_started = Some(Instant::now());
    let _ = x;
}

fn finish_job(st: &mut State, ok: bool, message: String) {
    // any job may have changed a repo: patch states are asked again
    runtime::forget_patch_states();
    let job = st.job.take().unwrap();
    let (mode, id) = (job.mode.clone(), job.build.clone());
    let b = st.l.cfg.builds.iter().find(|b| b.id == id).cloned();
    let mut ok = ok;
    let mut message = message;
    if mode == "lsfg" {
        let ran_long = st.job_started.is_some_and(|t| t.elapsed() > Duration::from_secs(8)) && *job.cancelled.lock().unwrap();
        let err = st.job_last.iter().rev().find(|l| l.trim_start().starts_with('-') && !l.contains("Unknown key")).map(|l| l.trim_start_matches([' ', '-']).to_string());
        let dll = backend::dll_name();
        if ran_long || (ok && err.is_none()) {
            backend::lsfg_record(&st.l, true, &format!("lsfg-vk works with your {dll}"));
            ok = true;
            message = "lsfg-vk works".into();
        } else {
            // lsfg-vk 2.0 given the plain Lossless.dll: it needs Steam's lsfg-vk branch (lsfg-vk.dll)
            let why = match err {
                Some(e) if e.contains("base shader") && dll == "Lossless.dll" => "switch Lossless Scaling to the lsfg-vk beta branch in Steam".to_string(),
                Some(e) => e,
                None => "it failed".into(),
            };
            backend::lsfg_record(&st.l, false, &format!("lsfg-vk cannot use your {dll}: {why}"));
            ok = false;
            message = format!("lsfg-vk cannot use your {dll}: {why}");
        }
    }
    // a build made: kept for its source and patches (turning one off later puts it back); its
    // pipelines counted again (a new translator starts a new folder)
    if ok && matches!(mode.as_str(), "build" | "patches") {
        if let Some(b) = st.l.cfg.builds.iter().find(|b| b.id == id || (id == "xmem" && b.kind == "xmem")).cloned() {
            if mode == "build" {
                runtime::keep_exe(&st.l, &b);
            }
            backend::count_native(&st.l, &b, false);
        }
    }
    if ok {
        match mode.as_str() {
            "shaders" => {
                if let Some(b) = &b {
                    if let Some(h) = backend::exe_hash(&st.l.exe(b)) {
                        backend::set_meta(&st.l, b, &[("shaders_for", serde_json::json!(h))]);
                    }
                }
            }
            "clone" | "getxmem" => {
                // a fork of xmem just added gets Laurel's xmem patches (applied by the next start)
                let added_forks = mode == "clone";
                if mode == "getxmem" {
                    st.l.cfg.xmem_dir = st.l.home.join("xmem").display().to_string();
                    backend::first_conf(&st.l, &st.l.xmem());
                    // next, before what was queued after it (shaders and the like need it)
                    st.queue.push_front(("setup".into(), "xmem".into()));
                }
                let added = st.l.discover();
                st.l.save();
                if added_forks && added.is_empty() {
                    // downloaded, but nothing Laurel can build in it: say so (it sat there silently before)
                    let name = id.trim_end_matches('/').trim_end_matches(".git").rsplit('/').next().unwrap_or_default().to_string();
                    let dir = st.l.home.join("repos").join(&name);
                    if dir.is_dir() && !model::is_repo(&dir) {
                        st.flash(&format!("Downloaded {name}, but it is not a build Laurel knows: no apps/<name>/Cargo.toml with a .<name>-root marker"), false);
                    }
                }
                if added_forks {
                    firstrun::git_file_modes(&st.l);
                    firstrun::ship_to_forks(&st.l);
                    let ids: Vec<String> = st.l.cfg.builds.iter().filter(|b| added.contains(&b.id)).map(|b| b.id.clone()).collect();
                    for id in ids {
                        if runtime::patches_pending(&st.l, &id) {
                            st.queue.push_back(("patches".into(), id));
                        }
                    }
                }
                if st.l.cfg.auto_build {
                    let new: Vec<String> = st.l.cfg.builds.iter().filter(|b| added.contains(&b.id) && runtime::fits(&st.l, b)).map(|b| b.id.clone()).collect();
                    for id in new {
                        st.enqueue("build", &id);
                    }
                }
            }
            "prefix" => {
                // the controller setting goes into every prefix made
                if st.l.cfg.ps_xinput {
                    st.queue.push_front(("controller".into(), "1".into()));
                }
                let wine = runtime::wine_label(&st.l);
                st.l.cfg.prefix_wine.insert(id.clone(), wine);
                st.prefix_sizes.clear();
                // made for a build with its own runtime: that build's
                if runtime::kind_cur(&st.l) == runtime::Kind::Own && Path::new(&id) != runtime::stock_prefix(&st.l) {
                    if let Some(b) = st.build() {
                        let own = st.l.source(&b).join("local/prefix");
                        if let Some(x) = st.l.cfg.builds.iter_mut().find(|x| x.id == b.id) {
                            x.prefix = if Path::new(&id) == own { String::new() } else { id.clone() };
                        }
                        st.l.save();
                    }
                } else if Path::new(&id) != runtime::stock_prefix(&st.l) {
                    // a prefix made here becomes the one builds run in (xmem's own is the default: no
                    // setting; the stock vkd3d-proton prefix is not chosen: it is used while xmem's
                    // vkd3d-proton is off)
                    st.l.cfg.prefix = if Path::new(&id) == st.l.xmem().join("local/prefix") { String::new() } else { id.clone() };
                    st.l.save();
                }
            }
            "ge" if !id.is_empty() => ge_updated(st, &id),
            // downloaded: chosen; never downloaded again from here (when it is still not found, that
            // is said: a loop of downloads came from a folder name not recognised)
            "ge" => match runtime::ge() {
                Some(_) => use_ge(st),
                None => st.flash("GE-Proton was downloaded but Laurel does not find it in Steam's compatibility tools: choose it under Settings → Runtime", false),
            },
            "controller" => st.prefix_sizes.clear(),
            "splitcache" => {
                // pipelines made ahead, counted again in each build's own cache
                for b in st.l.cfg.builds.clone() {
                    backend::count_native(&st.l, &b, false);
                }
                st.flash("Every build has its own shader and pipeline cache now", true);
            }
            "patches" => {
                // a build made before with the patches as they are now comes back; else the patched
                // repo is built again, unless its patches change scripts only (run.sh)
                let built = st.l.cfg.builds.iter().find(|b| (id == "xmem" && b.kind == "xmem") || b.id == id).cloned();
                let restored = built.as_ref().is_some_and(|b| runtime::restore_exe(&st.l, b));
                if restored {
                    st.note(&format!("{id}: the build made before with these patches put back (no build)"));
                }
                let code = !restored && runtime::patches(&st.l, &id).iter().filter(|p| p.on).any(|p| runtime::touches_code(&runtime::patch_dir(&st.l, &id).join(&p.name)));
                if let Some(b) = st.l.cfg.builds.iter().find(|b| code && ((id == "xmem" && b.kind == "xmem") || b.id == id)) {
                    let bid = b.id.clone();
                    st.queue.push_front(("build".into(), bid));
                }
            }
            "selfupdate" => {
                let label = st.updates.lock().unwrap().remove("laurel").and_then(|(_, s)| s.first().cloned()).unwrap_or_else(|| "Laurel updated".into());
                st.restart_ready = Some(label.replace(" is out", "").replace(" on GitHub", ""));
            }
            "update" | "pull" => {
                st.updates.lock().unwrap().remove(if mode == "update" { "xmem" } else { &id });
                if mode == "update" {
                    st.updates.lock().unwrap().remove(XMEM_RUNTIME);
                }
                st.catalogs.clear();
            }
            "warm" => {
                if let Some(b) = &b {
                    backend::count_native(&st.l, b, true);
                    prune_old(st, b);
                }
            }
            _ => {}
        }
    }
    // a failure people meet (a tool missing, no network …): what to do, not the job's last line
    if !ok && message != "cancelled" {
        if let Some(a) = advice::explain(&st.job_last) {
            message = a;
        }
    }
    let label = format!("{}: {message}", tasks::title(&mode));
    st.note(&format!("job {mode} {id} {}: {message}", if ok { "done" } else { "failed" }));
    if !ok {
        // the job's last lines, for whoever reads the report
        let tail: Vec<String> = st.job_last.iter().rev().take(8).rev().map(|l| format!("    {l}")).collect();
        for l in tail {
            st.note(&l);
        }
    }
    if ok {
        if st.queue.is_empty() && st.play_after.is_none() {
            st.flash(&label, true);
        }
    } else if mode == "pr" && st.queue.iter().any(|(m, _)| m == "patches") {
        // one of several PRs could not be fetched or does not apply: the others still go in
        st.flash(&label, false);
    } else {
        st.queue.clear();
        st.play_after = None;
        st.flash(&label, false);
    }
}

/// Once a build has run (its pipeline folder known), the folders of builds before are removed,
/// unless kept (Settings → General) or belonging to a build kept for turning a patch back.
fn prune_old(st: &mut State, b: &Build) {
    if !st.l.cfg.keep_old_pipelines && !backend::old_pipelines(&st.l, b).is_empty() {
        st.enqueue("prunepipes", &b.id);
        start_next(st);
    }
}

fn launch(st: &mut State, id: &str) {
    let Some(b) = st.l.cfg.builds.iter().find(|b| b.id == id).cloned() else { return };
    if !st.l.cfg.game_dir.is_empty() {
        backend::set_conf_at(&runtime::root(&st.l, &b), "GAME", Some(&st.l.cfg.game_dir));
    }
    if !st.busy() {
        for u in backend::stop_stale_scopes(&st.l) {
            st.note(&format!("stopped {u}, left over from an earlier run"));
        }
    }
    match backend::launch(&st.l, &b) {
        Ok((child, log)) => {
            st.game = Some(child);
            st.log_path = Some(log);
            st.log_pos = 0;
            st.game_state = "starting";
            st.frame = None;
            st.warm_t0 = None;
            st.game_lines.clear();
        }
        Err(e) => st.flash(&format!("Could not start: {e}"), false),
    }
}

fn play(st: &mut State) {
    let Some(b) = st.build() else { return };
    if st.busy() || st.playing() {
        return;
    }
    if st.l.cfg.game_dir.is_empty() {
        st.flash("Choose your game first: Choose game folder, on the main page (or Settings → General)", false);
        return;
    }
    if runtime::nvidia(&st.l) && !runtime::fits(&st.l, &b) {
        st.flash("No NVIDIA build yet: Status → Get one", false);
        return;
    }
    // what is missing, said before anything is tried
    let (need, _) = advice::missing(&st.l, &b);
    let kind = runtime::kind(&st.l, &b);
    let root = runtime::root(&st.l, &b);
    let ready = kind == runtime::Kind::Plain || backend::built_at(&root);
    if !need.is_empty() && (!ready || !st.l.exe(&b).exists()) {
        st.flash(&format!("Install first: {} (Copy in Status has the command)", need.join(", ")), false);
        return;
    }
    if kind != runtime::Kind::Plain && !root.join("run.sh").exists() {
        st.enqueue("getxmem", "xmem");
    } else if !ready {
        st.enqueue("setup", &b.id);
    }
    if kind == runtime::Kind::Plain && !runtime::dxc_ready(&st.l) {
        st.enqueue("dxc", &b.id);
    }
    if runtime::ffx_wanted(&b) && !runtime::ffx_ready(&st.l) {
        st.enqueue("ffx", &b.id);
    }
    if !st.l.exe(&b).exists() {
        st.enqueue("build", &b.id);
    }
    if st.queue.is_empty() {
        launch(st, &b.id);
        return;
    }
    st.play_after = Some(b.id.clone());
    start_next(st);
}

fn pick(st: &State, title: &str, dir: bool, then: fn(PathBuf) -> Async) {
    let q = st.asyncs.clone();
    let title = title.to_string();
    std::thread::spawn(move || {
        let mut c = std::process::Command::new("zenity");
        c.args(["--file-selection", &format!("--title={title}")]);
        if dir {
            c.arg("--directory");
        }
        if !advice::has("zenity") {
            q.lock().unwrap().push_back(Async::Notice(format!("Choosing a folder needs zenity: {}", advice::install("zenity"))));
            return;
        }
        if let Ok(out) = c.output() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if out.status.success() && !p.is_empty() {
                q.lock().unwrap().push_back(then(PathBuf::from(p)));
            }
        }
    });
}

fn save_to(st: &State, title: &str, name: &str, then: fn(PathBuf) -> Async) {
    let q = st.asyncs.clone();
    let (title, name) = (title.to_string(), name.to_string());
    std::thread::spawn(move || {
        if let Ok(out) = std::process::Command::new("zenity").args(["--file-selection", "--save", "--confirm-overwrite", &format!("--title={title}"), &format!("--filename={name}")]).output() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if out.status.success() && !p.is_empty() {
                q.lock().unwrap().push_back(then(PathBuf::from(p)));
            }
        }
    });
}

fn find_leftovers(st: &mut State) {
    st.leftovers_note = "Looking…".into();
    let q = st.asyncs.clone();
    let l = Laurel { home: st.l.home.clone(), cfg: st.l.cfg.clone() };
    std::thread::spawn(move || {
        let v = cleanup::find(&l);
        q.lock().unwrap().push_back(Async::Leftovers(v));
    });
}

/// In the updates found: xmem's new commits change its runtime (not only its exe).
const XMEM_RUNTIME: &str = "xmem:runtime";

/// The updates that matter to the selected build: Laurel's, its own repo's, and xmem's when it is
/// xmem's build or runs on xmem's runtime and the new commits change that runtime.
fn relevant_updates(st: &State) -> HashMap<String, (usize, Vec<String>)> {
    let ups = st.updates.lock().unwrap().clone();
    let cur = st.l.current().cloned();
    let xmem = match &cur {
        None => true,
        Some(b) if b.kind == "xmem" => true,
        Some(b) => runtime::kind(&st.l, b) == runtime::Kind::Xmem && ups.contains_key(XMEM_RUNTIME),
    };
    ups.into_iter()
        .filter(|(k, _)| k == "laurel" || (k == "xmem" && xmem) || cur.as_ref().is_some_and(|b| b.kind == "repo" && *k == b.id))
        .collect()
}

fn check_updates(st: &mut State) {
    st.last_update_check = Some(Instant::now());
    let ups = st.updates.clone();
    let x = st.l.xmem();
    let repos: Vec<(String, PathBuf)> = st.l.cfg.builds.iter().filter(|b| b.kind == "repo").map(|b| (b.id.clone(), st.l.source(b))).filter(|(_, p)| p.join(".git").exists()).collect();
    std::thread::spawn(move || {
        // GE-Proton: only looked up here; Status offers Update, nothing applies it by itself
        let _ = runtime::ge_check();
        match selfupdate::check() {
            Some((label, url)) => {
                ups.lock().unwrap().insert("laurel".into(), (1, vec![label, url]));
            }
            None => {
                ups.lock().unwrap().remove("laurel");
            }
        }
        if let Some((n, s, rt)) = backend::check_update(&x) {
            let mut g = ups.lock().unwrap();
            if n > 0 { g.insert("xmem".into(), (n, s)); } else { g.remove("xmem"); }
            // marks that the new commits change the runtime other builds run on
            if n > 0 && rt { g.insert(XMEM_RUNTIME.into(), (n, vec![])); } else { g.remove(XMEM_RUNTIME); }
        }
        for (id, p) in repos {
            let ok = std::process::Command::new("git").arg("-C").arg(&p).args(["fetch", "-q"]).status().is_ok_and(|s| s.success());
            if !ok {
                continue;
            }
            let out = std::process::Command::new("git").arg("-C").arg(&p).args(["log", "--format=%s", "HEAD..@{u}"]).output();
            let subjects: Vec<String> = out.map(|o| String::from_utf8_lossy(&o.stdout).lines().map(String::from).collect()).unwrap_or_default();
            let mut g = ups.lock().unwrap();
            if subjects.is_empty() { g.remove(&id); } else { g.insert(id, (subjects.len(), subjects.into_iter().take(3).collect())); }
        }
    });
}

// ---------------------------------------------------------------------------------- the tick
fn tick(app: &App, st: &mut State) {
    let mut changed = false;
    // job output
    if let Some(job) = &st.job {
        let events: Vec<tasks::Event> = job.events.lock().unwrap().drain(..).collect();
        let (mode, id) = (job.mode.clone(), job.build.clone());
        if mode == "lsfg" && st.job_started.is_some_and(|t| t.elapsed() > Duration::from_secs(8)) && !*job.cancelled.lock().unwrap() {
            job.cancel(); // still running after 8 s: it works
        }
        for e in events {
            match e {
                tasks::Event::Line(line) => {
                    if mode == "warm" || mode == "shaders" {
                        if let Some(b) = st.l.cfg.builds.iter().find(|b| b.id == id) {
                            backend::note_warm_line(&st.l, b, &line);
                            if let Some(c) = regex::Regex::new(r"(\d+) shaders in the cache, (\d+) do not translate").unwrap().captures(&line) {
                                let total = c[1].parse::<u64>().unwrap_or(0) + c[2].parse::<u64>().unwrap_or(0);
                                backend::set_meta(&st.l, b, &[("shader_total", serde_json::json!(total))]);
                            }
                        }
                    }
                    st.job_last.push(line.clone());
                    if st.job_last.len() > 40 {
                        st.job_last.remove(0);
                    }
                    st.job_lines.push_back(line);
                    if st.job_lines.len() > 2000 {
                        st.job_lines.pop_front();
                    }
                }
                tasks::Event::Progress { done, total, text } => {
                    st.progress = Some((if total > 0 { done as f32 / total as f32 } else { -1.0 }, text, true));
                    st.hide_at = None;
                }
                tasks::Event::Done { ok, message } => {
                    finish_job(st, ok, message);
                    start_next(st);
                    changed = true;
                    break;
                }
            }
        }
    }
    // async answers (pickers)
    let asyncs: Vec<Async> = st.asyncs.lock().unwrap().drain(..).collect();
    for a in asyncs {
        changed = true;
        let title = title_id(&st.l);
        let b = st.build();
        match a {
            Async::GameDir(p) => {
                st.l.cfg.game_dir = p.display().to_string();
                st.l.save();
            }
            Async::AddExe(p) => {
                if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")) {
                    st.flash("Choose the game's .exe (the build's own, e.g. target/…/release/victory.exe)", false);
                } else if let Some(b) = st.l.cfg.builds.iter().find(|b| b.kind == "exe" && Path::new(&b.exe) == p.as_path()) {
                    st.flash(&format!("{} is already a build: {}", p.display(), b.name), false);
                } else {
                    // named after its folder above target/ (the repo it was built in), else the exe's folder
                    let name = p.ancestors().find(|a| a.join("target").is_dir() || a.join(".git").exists()).and_then(|a| a.file_name()).or_else(|| p.parent().and_then(|d| d.file_name())).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "my build".into());
                    let id = st.l.unique_id(&name);
                    st.l.cfg.builds.push(Build { id: id.clone(), name: name.clone(), kind: "exe".into(), source: p.parent().unwrap_or(Path::new("/")).display().to_string(), exe: p.display().to_string(), ..Default::default() });
                    st.sel = st.l.cfg.builds.len() - 1;
                    st.l.cfg.current = id;
                    st.l.save();
                    st.flash(&format!("Added {name}: your exe, run with Laurel's settings (rebuild it yourself; Laurel uses the file as it is)"), true);
                }
            }
            Async::LinkRepo(p) => {
                let repos = st.l.home.join("repos");
                let real = std::fs::canonicalize(&p).ok();
                // removed earlier: it may come back now that it is asked for again
                st.l.cfg.ignored.retain(|i| std::fs::canonicalize(i).ok() != real && Path::new(i) != p.as_path());
                // a link to it already there, or a free name (another repo can have the same one)
                let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
                let mut at = repos.join(&name);
                let mut n = 2;
                while at.symlink_metadata().is_ok() && std::fs::canonicalize(&at).ok() != real {
                    at = repos.join(format!("{name}-{n}"));
                    n += 1;
                }
                if at.symlink_metadata().is_err() {
                    let _ = std::os::unix::fs::symlink(&p, &at);
                }
                let added = st.l.discover();
                st.l.save();
                let names: Vec<String> = st.l.cfg.builds.iter().filter(|b| added.contains(&b.id)).map(|b| b.name.clone()).collect();
                if st.l.cfg.auto_build {
                    for id in added.iter().filter(|id| st.l.cfg.builds.iter().any(|b| &&b.id == id && runtime::fits(&st.l, b))).cloned().collect::<Vec<_>>() {
                        st.enqueue("build", &id);
                    }
                    start_next(st);
                }
                st.flash(&if names.is_empty() { "No buildable repo found there".to_string() } else { format!("Added {}", names.join(", ")) }, !names.is_empty());
            }
            Async::SavesFolder(p) => {
                if let (Some(b), Some(root)) = (&b, saves::locate(&p, &title)) {
                    match saves::import_set(&root, &st.l.saves(b), &title, true, &st.l.backups(b)) {
                        Ok(_) => st.flash("Saves imported (yours were backed up first)", true),
                        Err(e) => st.flash(&format!("Import failed: {e}"), false),
                    }
                } else {
                    st.flash("No saves of this game in or around that folder", false);
                }
            }
            Async::SavesFile(p) => {
                if let Some(b) = &b {
                    match saves::import_archive(&p, &st.l.saves(b), &title, &st.l.backups(b)) {
                        Ok(_) => st.flash("Saves restored (yours were backed up first)", true),
                        Err(e) => st.flash(&format!("Restore failed: {e}"), false),
                    }
                }
            }
            Async::PatchFile(p) => {
                let dir = runtime::patch_dir(&st.l, &st.patch_target);
                let _ = std::fs::create_dir_all(&dir);
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let name = if name.ends_with(".patch") { name } else { format!("{name}.patch") };
                match std::fs::copy(&p, dir.join(&name)) {
                    Ok(_) => {
                        let target = st.patch_target.clone();
                        st.enqueue("patches", &target);
                        start_next(st);
                        st.flash(&format!("Added {name}: applying it"), true);
                    }
                    Err(e) => st.flash(&format!("Could not add the patch: {e}"), false),
                }
            }
            Async::Leftovers(v) => {
                let total: u64 = v.iter().map(|o| o.size).sum();
                st.leftovers_note = if v.is_empty() { "Nothing to clean up.".into() } else { format!("{} things, {} in all. Remove each with its button.", v.len(), util::human(total)) };
                st.leftovers = v;
            }
            Async::Notice(text) => st.flash(&text, false),
            Async::MoveTo(p) => {
                // Wine left running in the old place would hold it
                backend::reap(&st.l);
                st.enqueue("move", &p.display().to_string());
                start_next(st);
            }
            Async::Sizes(sizes) => {
                st.prefix_sizes.extend(sizes);
                st.sizing = false;
            }
            Async::Sources(found) => {
                st.sources = found;
                st.sources_looking = false;
                st.sources_at = Some(Instant::now());
            }
            Async::ZroxFile(p) => {
                let before = runtime::zrox_version(&st.l).filter(|_| runtime::zrox_exe(&st.l).exists());
                match runtime::zrox_add(&st.l, &p) {
                Ok(()) => {
                    st.l.cfg.zrox = true;
                    st.l.save();
                    let now = runtime::zrox_version(&st.l).unwrap_or_else(|| "?".into());
                    st.flash(&match before {
                        Some(b) if b == now => format!("Z-ROX {now} put in again (the same version)"),
                        Some(b) => format!("Z-ROX updated: {b} → {now}"),
                        None => "Z-ROX added: it goes into the game at each start (F4 opens it)".to_string(),
                    }, true);
                }
                Err(e) => st.flash(&format!("Could not add Z-ROX: {e}"), false),
                }
            }
            Async::PrefixRemoved(label, r) => {
                match r {
                    Ok(()) => st.flash(&format!("Deleted {label}"), true),
                    Err(e) => st.flash(&format!("Could not delete {label}: {e}"), false),
                }
                st.prefix_sizes.clear();
            }
            Async::Removed(label, r) => {
                match r {
                    Ok(()) => st.flash(&format!("Removed {label}"), true),
                    Err(e) => st.flash(&format!("Could not remove {label}: {e}"), false),
                }
                find_leftovers(st);
            }
            Async::ExportTo(p) => {
                if let Some(b) = &b {
                    let dir = p.parent().unwrap_or(Path::new("/")).to_path_buf();
                    match saves::backup(&st.l.saves(b), &title, &dir, "export") {
                        Ok(Some(made)) => {
                            let _ = std::fs::rename(&made, &p);
                            st.flash(&format!("Exported to {}", p.display()), true);
                        }
                        Ok(None) => st.flash("Nothing to export yet", false),
                        Err(e) => st.flash(&format!("Export failed: {e}"), false),
                    }
                }
            }
        }
    }
    // once a second: the game, its log, the theme
    if st.last_slow.elapsed() >= Duration::from_secs(1) {
        st.last_slow = Instant::now();
        let alive = st.game.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_none());
        let running = backend::game_running();
        let before = st.game_state;
        st.game_state = if running {
            "running"
        } else if alive {
            if st.game_state == "stopping" { "stopping" } else { "starting" }
        } else {
            st.game = None;
            "idle"
        };
        if before != st.game_state {
            changed = true;
            // a run that ended may have made pipelines (at its start, or as it went): counted again
            if st.game_state == "idle" {
                // what the game left running in its namespace (Wine's services, its wineserver); not
                // while a job runs (shaders and warm run Wine in a namespace of their own too)
                let n = if st.busy() { 0 } else { backend::reap(&st.l) };
                if n > 0 {
                    st.note(&format!("ended {n} Wine session(s) the game left running"));
                }
                if !st.busy() {
                    for u in backend::stop_stale_scopes(&st.l) {
                        st.note(&format!("stopped {u}: the game's run had ended"));
                    }
                }
                if let Some(b) = st.build() {
                    backend::count_native(&st.l, &b, false);
                    prune_old(st, &b);
                    // a start that failed at once (gamescope refusing an option, a missing file): said,
                    // from the end of its log, instead of nothing
                    if let Some(path) = st.log_path.clone().or_else(|| backend::latest_log(&st.l, &b)) {
                        let text = util::read(&path);
                        let tail: Vec<String> = text.lines().rev().take(40).collect::<Vec<_>>().into_iter().rev().map(|l| backend::strip_ansi(l)).collect();
                        let end = regex::Regex::new(r"\[laurel\] exit (\d+) after (\d+) s").unwrap();
                        if let Some(c) = tail.iter().rev().find_map(|l| end.captures(l)) {
                            let (code, secs): (i32, u64) = (c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0));
                            if code != 0 && secs < 30 {
                                let why = advice::explain(&tail).unwrap_or_else(|| {
                                    tail.iter().rev().find(|l| !l.starts_with("[laurel]") && !l.trim().is_empty()).cloned().unwrap_or_default()
                                });
                                st.note(&format!("game stopped at its start (exit {code}): {why}"));
                                // (startup over: its progress line is not cleared over this)
                                st.startup = false;
                                st.flash(&format!("The game stopped at its start: {why}"), false);
                            }
                        }
                    }
                }
            }
            if st.game_state == "idle" && st.startup {
                st.startup = false;
                st.progress = None;
            }
        }
        follow_log(st);
        let stamp = theme::stamp();
        if stamp != st.theme_stamp {
            st.theme_stamp = stamp;
            theme::apply(&app.global::<Theme>(), &theme::load());
        }
        if st.l.cfg.auto_update && st.last_update_check.is_none_or(|t| t.elapsed() > Duration::from_secs(1800)) {
            check_updates(st);
        }
        // updates found and nothing running: apply them
        if st.l.cfg.auto_update && !st.busy() && !st.playing() && st.queue.is_empty() {
            let ups = st.updates.lock().unwrap().clone();
            if ups.contains_key("laurel") && st.restart_ready.is_none() {
                st.enqueue("selfupdate", "laurel");
            }
            // xmem and repos: downloaded by the check; pulled and built here only when asked for
            // (else Update in Status does it)
            if st.l.cfg.apply_updates {
                if ups.contains_key("xmem") && backend::is_git(&st.l) {
                    st.enqueue("update", "xmem");
                }
                for b in st.l.cfg.builds.iter().filter(|b| b.kind == "repo" && ups.contains_key(&b.id)) {
                    st.queue.push_back(("pull".into(), b.id.clone()));
                    st.queue.push_back(("build".into(), b.id.clone()));
                }
            }
            if !st.queue.is_empty() {
                if st.l.cfg.apply_updates {
                    st.updates.lock().unwrap().retain(|k, _| k == "laurel");
                }
                start_next(st);
                changed = true;
            }
        }
        if changed || st.game_state != "idle" {
            refresh_checks(app, st);
        }
    }
    if st.hide_at.is_some_and(|t| Instant::now() >= t) && st.job.is_none() {
        st.progress = None;
        st.hide_at = None;
    }
    if changed {
        refresh(app, st);
    } else {
        refresh_live(app, st);
    }
}

fn follow_log(st: &mut State) {
    let Some(b) = st.build() else { return };
    let path = st.log_path.clone().or_else(|| backend::latest_log(&st.l, &b));
    let Some(path) = path else { return };
    let Ok(meta) = std::fs::metadata(&path) else { return };
    if st.log_path.as_ref() != Some(&path) {
        st.log_path = Some(path.clone());
        st.log_pos = meta.len().saturating_sub(30000);
    }
    let size = meta.len();
    if size < st.log_pos {
        st.log_pos = 0;
    }
    if size == st.log_pos {
        return;
    }
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(&path) else { return };
    let _ = f.seek(SeekFrom::Start(st.log_pos));
    let mut buf = vec![];
    let _ = f.take(4_000_000).read_to_end(&mut buf);
    st.log_pos += buf.len() as u64;
    let text = String::from_utf8_lossy(&buf).into_owned();
    let warm = regex::Regex::new(r"^\s*(\d+) of (\d+), (\d+) s").unwrap();
    for raw in text.lines() {
        let line = backend::strip_ansi(raw);
        if let Some(fr) = backend::parse_frame(&line) {
            st.frame = Some(fr);
            if st.startup {
                st.startup = false;
                st.flash("In game", true);
            }
            continue;
        }
        if line.contains("native pipelines on disk") {
            backend::note_warm_line(&st.l, &b, &line);
        }
        if st.game_state != "idle" {
            if let Some(c) = warm.captures(&line) {
                let (d, t, s): (u64, u64, u64) = (c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(1), c[3].parse().unwrap_or(0));
                let (d0, s0) = *st.warm_t0.get_or_insert((d, s));
                let eta = if d > d0 && s > s0 { let left = (t - d.min(t)) as f64 / ((d - d0) as f64 / (s - s0) as f64); if left > 60.0 { format!(" · about {} min left", left as u64 / 60 + 1) } else { format!(" · {} s left", left as u64) } } else { String::new() };
                st.startup = true;
                st.progress = Some((d as f32 / t.max(1) as f32, format!("First start of this build: making the game's pipelines · {d} of {t}{eta}"), false));
                st.hide_at = None;
            }
        }
        if !line.contains(" TRACE ") && !line.contains(" DEBUG ") {
            st.game_lines.push_back(line);
            if st.game_lines.len() > 1500 {
                st.game_lines.pop_front();
            }
        }
    }
}

// ------------------------------------------------------------------------------------ wiring
fn wire(app: &App, s: &S) {
    // what the widgets did, into Laurel's own log (try: never while Laurel itself is busy with it)
    {
        let s = s.clone();
        app.global::<UiLog>().on_event(move |e| {
            if let Ok(mut st) = s.try_borrow_mut() {
                st.note(&format!("ui: {e}"));
            }
        });
    }
    macro_rules! cb {
        ($method:ident, |$st:ident, $app:ident $(, $arg:ident : $t:ty)*| $body:block) => {{
            let s = s.clone();
            let w = app.as_weak();
            app.$method(move |$($arg: $t),*| {
                let Some($app) = w.upgrade() else { return };
                let mut guard = s.borrow_mut();
                let $st: &mut State = &mut guard;
                $body
            });
        }};
    }
    {
        let st = s.borrow();
        app.set_status_open(section_open(&st.l, "status", false));
        app.set_patches_open(section_open(&st.l, "patches", false));
    }
    cb!(on_section_toggled, |st, _app, name: SharedString, open: bool| {
        st.l.cfg.sections.insert(name.to_string(), open);
        st.l.save();
    });
    cb!(on_profile_chosen, |st, app, i: i32| {
        st.note(&format!("ui: build chosen: {i}"));
        if let Some(id) = st.visible.get(i as usize).cloned() {
            st.l.cfg.current = id;
            st.l.save();
            if let Some(b) = st.build() {
                recount_if_stale(&st.l, &b);
            }
            st.log_path = None;
            st.frame = None;
            st.game_lines.clear();
        }
        refresh(&app, st);
    });
    cb!(on_preset_chosen, |st, app, i: i32| {
        st.note(&format!("ui: preset chosen: {i}"));
        let i = i as usize;
        if i >= st.preset_offset {
            if let (Some(p), Some(b)) = (st.preset_list.get(i - st.preset_offset).cloned(), st.build()) {
                let cat = st.catalog(&b);
                let mut skipped = vec![];
                st.edit(|b| skipped = presets::apply(b, &p, &cat));
                st.flash(&format!("Preset {} applied{}", p.name, if skipped.is_empty() { String::new() } else { format!(" · left out: {}", skipped.join(", ")) }), true);
            }
        }
        refresh(&app, st);
    });
    cb!(on_play, |st, app| {
        st.note("ui: Play pressed");
        play(st);
        refresh(&app, st);
    });
    cb!(on_stop, |st, app| {
        st.game_state = "stopping";
        backend::stop(&st.l);
        refresh_live(&app, st);
    });
    cb!(on_cancel, |st, app| {
        st.queue.clear();
        st.play_after = None;
        if let Some(j) = &st.job {
            if j.mode == "shaders" || j.mode == "warm" {
                backend::stop(&st.l);
            }
            j.cancel();
        }
        refresh_live(&app, st);
    });
    cb!(on_opened, |st, app, which: SharedString| {
        if which.as_str() == "saves" {
            st.sources_at = None; // looked for again on each opening
        }
        if which.as_str() == "runtime" {
            st.prefix_sizes.clear();
        }
        refresh_sheet(&app, st);
    });
    cb!(on_opt_toggled, |st, app, id: SharedString, v: bool| {
        st.note(&format!("ui: {id} set to {v}"));
        if id.as_str() == "r:sharedprefix" {
            st.l.cfg.shared_prefix = v;
            st.l.save();
            st.prefix_sizes.clear();
            st.flash(if v { "Builds share xmem's prefix (a fork with its own vkd3d-proton keeps its own)" } else { "Builds use their own prefixes again" }, true);
        }
        if id.as_str() == "r:zrox" {
            st.l.cfg.zrox = v;
            st.l.save();
            st.flash(if v { "Z-ROX goes into the game at its next start (F4 opens it)" } else { "Z-ROX off" }, true);
        }
        if id.as_str() == "r:controller" {
            st.l.cfg.ps_xinput = v;
            st.l.save();
            st.enqueue("controller", if v { "1" } else { "0" });
            start_next(st);
        }
        if let Some(part) = id.strip_prefix("r:part:") {
            st.l.cfg.xmem_off.retain(|p| p != part);
            if !v {
                st.l.cfg.xmem_off.push(part.to_string());
            }
            st.l.save();
            // Proton's vkd3d-proton goes in a prefix of its own: made now if it is not there
            if !runtime::prefix_ready(&st.l) {
                let p = runtime::prefix(&st.l).display().to_string();
                st.enqueue("prefix", &p);
                start_next(st);
            }
        }
        if let Some(i) = id.strip_prefix("r:patch:").and_then(|i| i.parse::<usize>().ok()) {
            if let Some((target, name)) = st.patch_rows.get(i).cloned() {
                let key = format!("{target}/{name}");
                st.l.cfg.patches_off.retain(|x| x != &key);
                if !v {
                    st.l.cfg.patches_off.push(key);
                }
                st.l.save();
                st.enqueue("patches", &target);
                start_next(st);
            }
        }
        match id.as_str() {
            "g:autoupdate" => st.l.cfg.auto_update = v,
            "g:keeppipes" => st.l.cfg.keep_old_pipelines = v,
            "g:applyupdates" => st.l.cfg.apply_updates = v,
            "g:hudapp" => st.l.cfg.hud_mangoapp = v,
            "g:autobuild" => st.l.cfg.auto_build = v,
            _ => {
                if let Some(d) = options::def(&id) {
                    if let Kind::Toggle(on, off) = d.kind {
                        let val = match d.target {
                            Target::Hud | Target::Mute => Some(if v { "1" } else { "0" }),
                            _ => if v { on } else { off },
                        };
                        st.edit(|b| options::set(b, d.target, val));
                    }
                }
            }
        }
        st.l.save();
        refresh(&app, st);
    });
    cb!(on_opt_chosen, |st, app, id: SharedString, i: i32| {
        st.note(&format!("ui: {id} chosen: {i}"));
        match id.as_str() {
            "r:gpu" => {
                st.l.cfg.gpu = if i == 1 { "nvidia".into() } else { "amd".into() };
                st.flash(if i == 1 { "NVIDIA: builds run on Proton (Status shows what is needed)" } else { "AMD: builds run on xmem (Status shows what is needed)" }, true);
            }
            "r:nvproton" => {
                if let Some(p) = backend::protons().get(i as usize).cloned() {
                    set_proton(st, &p);
                }
            }
            "r:buildruntime" => {
                if let Some(b) = st.build() {
                    let v = build_runtimes(&st.l, &b).get(i as usize).map(|(v, _)| v.to_string()).unwrap_or_default();
                    if let Some(x) = st.l.cfg.builds.iter_mut().find(|x| x.id == b.id) {
                        x.runtime = v;
                    }
                    let b = st.build().unwrap();
                    st.flash(&format!("{} runs on {}", b.name, kind_label(runtime::kind(&st.l, &b))), true);
                }
            }
            "r:amdruntime" => {
                st.l.cfg.amd_runtime = if i == 1 { "proton".into() } else { String::new() };
                st.flash(if i == 1 { "Builds run on their own on Proton (Status shows what is needed)" } else { "Builds run on xmem" }, true);
            }
            "r:prefix" => {
                if let Some((_, p)) = runtime::list(&st.l).get(i as usize).cloned() {
                    if runtime::plain(&st.l) {
                        st.l.cfg.nv_prefix = p.display().to_string();
                    } else if runtime::kind_cur(&st.l) == runtime::Kind::Own && !st.build().is_some_and(|b| runtime::uses_shared(&st.l, &b)) {
                        // the build's own choice (its runtime's own prefix: none)
                        if let Some(b) = st.build() {
                            let own = st.l.source(&b).join("local/prefix");
                            if let Some(x) = st.l.cfg.builds.iter_mut().find(|x| x.id == b.id) {
                                x.prefix = if p == own { String::new() } else { p.display().to_string() };
                            }
                        }
                    } else {
                        st.l.cfg.prefix = if p == st.l.xmem().join("local/prefix") { String::new() } else { p.display().to_string() };
                    }
                }
            }
            _ => {}
        }
        st.l.save();
        if id.as_str() == "g:wine" || id.as_str() == "r:wine" {
            // (the entry for a Proton set in run.conf, past the list, keeps it)
            match (i, backend::protons().get((i as usize).saturating_sub(1)).cloned()) {
                (0, _) => set_wine(st, None),
                (_, Some(p)) => set_wine(st, Some(p)),
                _ => {}
            }
        }
        // frame generation: its own list (FSR where the build has it)
        if id.as_str() == "fg" {
            if let Some(b) = st.build() {
                let cat = st.catalog(&b);
                let choices = fg_choices(&st.l, &b, &cat);
                let switch = runtime::fsr_fg_switch(&st.l, &b, &cat);
                if let Some((_, v)) = choices.get(i as usize).copied() {
                    st.edit(|x| {
                        x.values.remove("VICTORY_FSR_FRAMEGEN");
                        x.values.remove("VICTORY_FIDELITYFX_FRAMEGEN");
                        x.values.remove("VICTORY_FRAME_GENERATION");
                        if v == "fsr" {
                            x.fg = 1;
                            if let Some(s) = switch {
                                x.values.insert(s.into(), "1".into());
                            }
                        } else {
                            x.fg = v.parse().unwrap_or(1);
                        }
                    });
                    if v == "fsr" && !runtime::ffx_ready(&st.l) {
                        st.enqueue("ffx", &b.id);
                        start_next(st);
                    }
                }
            }
            refresh(&app, st);
            return;
        }
        if let Some(d) = options::def(&id) {
            if let Kind::Choice(list) = d.kind {
                let fsr_list;
                let list: &[(&str, Option<&str>)] = match st.build() {
                    Some(b) if d.id == "VICTORY_FSR_4K" => {
                        fsr_list = backend::fsr_choices(&st.l, &b);
                        &fsr_list
                    }
                    _ => list,
                };
                if let Some((_, v)) = list.get(i as usize) {
                    st.edit(|b| options::set(b, d.target, *v));
                }
            }
        }
        refresh(&app, st);
    });
    cb!(on_opt_text, |st, app, id: SharedString, t: SharedString| {
        match id.as_str() {
            "g:game" => st.l.cfg.game_dir = t.trim().to_string(),
            "g:xmem" | "r:xmem" => {
                let t = t.trim();
                st.l.cfg.xmem_dir = match t.strip_prefix("~/") { Some(rest) => util::home().join(rest).display().to_string(), None => t.to_string() };
            }
            _ => {}
        }
        st.l.save();
        refresh(&app, st);
    });
    cb!(on_opt_action, |st, app, id: SharedString| {
        st.note(&format!("ui: {id} pressed"));
        match id.as_str() {
            "VICTORY_FSR_4K" => {
                st.enqueue("fsr4", &st.l.cfg.current.clone());
                start_next(st);
            }
            "fg" => {
                st.enqueue("lsfg", &st.l.cfg.current.clone());
                start_next(st);
            }
            "g:pickgame" => pick(st, "Your dump of the game", true, Async::GameDir),
            "g:zrox" => pick(st, "Z-ROX: its zip or Z-ROX.exe", false, Async::ZroxFile),
            "g:prunepipes" => {
                if st.busy() || st.playing() {
                    st.flash("Wait until nothing runs", false);
                } else if st.l.cfg.builds.iter().all(|b| backend::old_pipelines(&st.l, b).is_empty()) {
                    st.flash("No old pipelines (a new build's are known once it has run)", true);
                } else {
                    st.enqueue("prunepipes", "");
                    start_next(st);
                }
            }
            "g:move" => {
                if st.playing() || st.busy() {
                    st.flash("Wait until nothing runs", false);
                } else {
                    pick(st, "Move Laurel's folder to (an empty folder)", true, Async::MoveTo);
                }
            }
            "r:newprefix" => {
                let dir = runtime::prefixes_dir(&st.l).join(format!("prefix-{}", util::stamp()));
                if runtime::plain(&st.l) {
                    st.l.cfg.nv_prefix = dir.join("pfx").display().to_string();
                    st.l.save();
                    st.flash("New prefix: Proton makes it at the next start", true);
                } else {
                    st.enqueue("prefix", &dir.display().to_string());
                    start_next(st);
                }
            }
            "r:openprefix" => {
                let p = runtime::prefix(&st.l);
                util::open(if p.exists() { p } else { runtime::prefixes_dir(&st.l) });
            }
            "r:dxc" => {
                st.enqueue("dxc", &st.l.cfg.current.clone());
                start_next(st);
            }
            "r:zrox-add" => pick(st, "Z-ROX: its zip or Z-ROX.exe", false, Async::ZroxFile),
            x if x.starts_with("r:delprefix:") => {
                let path = x["r:delprefix:".len()..].parse::<usize>().ok().and_then(|i| st.prefix_rows.get(i).cloned());
                if let Some(target) = path.as_ref().and_then(|p| runtime::deletable(&st.l, p)) {
                    if st.playing() || st.busy() {
                        st.flash("Wait until nothing runs", false);
                    } else {
                        let label = util::tilde(&target);
                        st.flash(&format!("Deleting {label}…"), true);
                        let q = st.asyncs.clone();
                        let key = path.unwrap().display().to_string();
                        st.l.cfg.prefix_wine.remove(&key);
                        st.l.save();
                        std::thread::spawn(move || {
                            let r = std::fs::remove_dir_all(&target).map_err(|e| e.to_string());
                            q.lock().unwrap().push_back(Async::PrefixRemoved(label, r));
                        });
                    }
                }
            }
            x if x.starts_with("r:addpatch:") => {
                st.patch_target = x["r:addpatch:".len()..].to_string();
                pick(st, "A patch (.patch)", false, Async::PatchFile);
            }
            x if x.starts_with("r:openpatches:") => {
                let d = runtime::patch_dir(&st.l, &x["r:openpatches:".len()..]);
                let _ = std::fs::create_dir_all(&d);
                util::open(&d);
            }
            "g:home" => util::open(&st.l.home),
            _ => {}
        }
        refresh(&app, st);
    });
    cb!(on_fix, |st, app, key: SharedString| {
        st.note(&format!("ui: Status {key} pressed"));
        let cur = st.l.cfg.current.clone();
        match key.as_str() {
            "all" => {
                // Status in order: what is missing first, then each step not done yet
                if let Some(b) = st.build() {
                    let (need, _) = advice::missing(&st.l, &b);
                    if !need.is_empty() {
                        st.flash(&format!("Install first: {} (Copy in Status has the command)", need.join(", ")), false);
                    } else {
                        let kind = runtime::kind(&st.l, &b);
                        let root = runtime::root(&st.l, &b);
                        if kind != runtime::Kind::Plain && !root.join("run.sh").exists() {
                            st.enqueue("getxmem", "xmem"); // its setup follows
                        } else if kind != runtime::Kind::Plain && !backend::built_at(&root) {
                            st.enqueue("setup", &b.id);
                        }
                        if kind == runtime::Kind::Plain && !runtime::dxc_ready(&st.l) {
                            st.enqueue("dxc", &b.id);
                        }
                        if !st.l.exe(&b).exists() {
                            st.enqueue("build", &b.id);
                        }
                        if backend::has_prepare(&st.l, &b) {
                            st.enqueue("shaders", &b.id);
                            st.enqueue("warm", &b.id);
                        }
                    }
                }
            }
            "restart" => selfupdate::restart(),
            "update" => {
                // what Status offered: the selected build's (others keep theirs for when selected)
                let ups = relevant_updates(st);
                if ups.contains_key("laurel") && st.restart_ready.is_none() {
                    st.enqueue("selfupdate", "laurel");
                }
                if !backend::is_git(&st.l) || ups.contains_key("xmem") {
                    st.enqueue("update", "xmem");
                }
                for b in st.l.cfg.builds.iter().filter(|b| b.kind == "repo" && ups.contains_key(&b.id)) {
                    st.queue.push_back(("pull".into(), b.id.clone()));
                    st.queue.push_back(("build".into(), b.id.clone()));
                }
                // handled: what was offered (and xmem's runtime mark with xmem); Laurel's stays
                let handled = |k: &str| ups.contains_key(k) || (k == XMEM_RUNTIME && ups.contains_key("xmem"));
                st.updates.lock().unwrap().retain(|k, _| k == "laurel" || !handled(k));
            }
            "runtime" if !runtime::rt(&st.l).join("run.sh").exists() => st.enqueue("getxmem", "xmem"),
            "runtime" | "wine" => st.enqueue("setup", &cur),
            "game" => pick(st, "Your dump of the game", true, Async::GameDir),
            "prefix" => {
                let p = runtime::prefix(&st.l).display().to_string();
                st.enqueue("prefix", &p);
            }
            "dxc" => st.enqueue("dxc", &cur),
            "xwin" => st.enqueue("xwin", &cur),
            "ge" => use_ge(st),
            // only from this button: a new Proton touches the prefix, so never by itself
            "geupdate" => {
                // the one in use now, kept with the job: on Auto the newest installed is "in use",
                // which is the new one once it is downloaded
                if let (Some(tag), Some(old)) = (runtime::ge_update(&st.l), runtime::ge_in_use(&st.l)) {
                    st.enqueue("ge", &format!("{tag}\t{}", old.display()));
                    start_next(st);
                }
            }
            "copydeps" => {
                let cmd = st.deps_cmd.clone();
                copy_text(st, &cmd, "Copied: paste it in a terminal and run it, then come back");
            }
            "nvbuild" => st.enqueue("clone", runtime::NVIDIA_FORK),
            "build" | "shaders" | "warm" => {
                let id = st.build().map(|b| b.id).unwrap_or(cur);
                st.enqueue(&key, &id);
            }
            _ => {}
        }
        start_next(st);
        refresh(&app, st);
    });
    cb!(on_searched, |st, app, _t: SharedString| {
        refresh_sheet(&app, st);
    });
    cb!(on_switch_edited, |st, app, name: SharedString, v: SharedString| {
        let name: SharedString = match st.build() {
            Some(b) => ss(stored_name(&build_prefix(&st.l, &b), &name)),
            None => name,
        };
        st.edit(|b| {
            if v.trim().is_empty() {
                b.values.remove(name.as_str());
            } else {
                b.values.insert(name.to_string(), v.trim().to_string());
            }
        });
        refresh(&app, st);
    });
    cb!(on_switch_group, |st, app, i: i32| {
        st.switch_group = match i {
            0 => String::new(),
            1 => "*".into(),
            _ => app.get_switch_groups().row_data(i as usize).map(|g| g.to_string()).unwrap_or_default(),
        };
        refresh_sheet(&app, st);
    });
    cb!(on_switch_note, |st, app, name: SharedString, note: SharedString| {
        let name: SharedString = match st.build() {
            Some(b) => ss(stored_name(&build_prefix(&st.l, &b), &name)),
            None => name,
        };
        if note.trim().is_empty() {
            st.l.cfg.notes.remove(name.as_str());
        } else {
            st.l.cfg.notes.insert(name.to_string(), note.trim().to_string());
        }
        st.l.save();
        refresh_sheet(&app, st);
    });
    cb!(on_extra_edited, |st, app, v: SharedString| {
        st.edit(|b| b.extra = v.trim().to_string());
        refresh(&app, st);
    });
    cb!(on_preset_save, |st, app, name: SharedString| {
        if let Some(b) = st.build() {
            let p = presets::Preset { name: name.trim().to_string(), desc: String::new(), console: b.console.clone(), values: b.values.clone(), extra: b.extra.clone(), origin: presets::Origin::Own };
            let _ = presets::save_own(&st.l.home.join("presets"), &p);
            st.edit(|b| {
                b.preset = p.name.clone();
                b.preset_sig = presets::signature(b);
            });
            st.flash(&format!("Saved preset {}", p.name), true);
        }
        refresh(&app, st);
    });
    cb!(on_preset_delete, |st, app| {
        if let Some(b) = st.build() {
            let _ = std::fs::remove_file(presets::file_for(&st.l.home.join("presets"), &b.preset));
            st.edit(|b| b.preset.clear());
        }
        refresh(&app, st);
    });
    cb!(on_item_act, |st, app, panel: SharedString, key: SharedString| {
        let b = st.build();
        let title = title_id(&st.l);
        match (panel.as_str(), key.as_str()) {
            ("saves", "backup") => {
                if let Some(b) = &b {
                    match saves::backup(&st.l.saves(b), &title, &st.l.backups(b), "manual") {
                        Ok(Some(_)) => st.flash("Backed up", true),
                        Ok(None) => st.flash("Nothing to back up yet", false),
                        Err(e) => st.flash(&format!("Backup failed: {e}"), false),
                    }
                }
            }
            ("saves", "export") => {
                let name = format!("{}-saves.zip", b.as_ref().map(|b| b.id.clone()).unwrap_or_default());
                save_to(st, "Export saves", &name, Async::ExportTo);
            }
            ("saves", "folder") => pick(st, "A folder with saves", true, Async::SavesFolder),
            ("saves", "file") => pick(st, "A Laurel backup or export (.zip)", false, Async::SavesFile),
            ("import", i) => {
                if let (Some(b), Some(src)) = (&b, i.parse::<usize>().ok().and_then(|i| st.sources.get(i))) {
                    let root = src.root.clone();
                    let label = src.label.clone();
                    match saves::import_set(&root, &st.l.saves(b), &title, true, &st.l.backups(b)) {
                        Ok(_) => st.flash(&format!("Imported {label} (yours were backed up first)"), true),
                        Err(e) => st.flash(&format!("Import failed: {e}"), false),
                    }
                }
            }
            ("restore", path) => {
                if let Some(b) = &b {
                    match saves::import_archive(Path::new(path), &st.l.saves(b), &title, &st.l.backups(b)) {
                        Ok(_) => st.flash("Restored (yours were backed up first)", true),
                        Err(e) => st.flash(&format!("Restore failed: {e}"), false),
                    }
                }
            }
            ("builds", "link") => pick(st, "A repo (or a folder of them)", true, Async::LinkRepo),
            ("builds", "exe") => pick(st, "Your build's .exe", false, Async::AddExe),
            ("builds", "rescan") => {
                let added = st.l.discover();
                st.l.save();
                if st.l.cfg.auto_build {
                    let new: Vec<String> = st.l.cfg.builds.iter().filter(|b| added.contains(&b.id) && runtime::fits(&st.l, b)).map(|b| b.id.clone()).collect();
                    for id in new {
                        st.enqueue("build", &id);
                    }
                    start_next(st);
                }
                st.flash(&if added.is_empty() { "Nothing new in repos/".to_string() } else { format!("Added {}", added.join(", ")) }, true);
            }
            ("github", url) => {
                let url = url.trim().to_string();
                if url.starts_with("http") || url.starts_with("git@") {
                    st.enqueue("clone", &url);
                    start_next(st);
                } else {
                    st.flash("That is not a repo link", false);
                }
            }
            ("build", id) => {
                let ups = st.updates.lock().unwrap().clone();
                if let Some(x) = st.l.cfg.builds.iter().find(|x| x.id == id).cloned() {
                    if x.kind == "xmem" && ups.contains_key("xmem") {
                        st.enqueue("update", "xmem");
                    } else if ups.contains_key(id) {
                        st.enqueue("pull", id);
                        st.enqueue("build", id);
                    } else {
                        st.enqueue("build", id);
                    }
                    start_next(st);
                }
            }
            ("session", path) => util::open(path),
            ("gpu", g) => {
                st.l.cfg.gpu = g.to_string();
                st.l.save();
                app.set_sheet(ss(""));
                st.flash(if g == "nvidia" { "NVIDIA: next, choose your game (Builds), then Status → Get one" } else { "AMD: next, choose your game (Builds), then Status → Get xmem" }, true);
            }
            ("clean", "find") => find_leftovers(st),
            ("clean", i) => {
                if let Some(item) = i.parse::<usize>().ok().and_then(|i| st.leftovers.get(i)).cloned() {
                    if st.playing() || st.busy() {
                        st.flash("Wait until nothing runs", false);
                    } else {
                        st.leftovers.retain(|o| o.label != item.label);
                        st.leftovers_note = format!("Removing {}…", item.label);
                        let q = st.asyncs.clone();
                        std::thread::spawn(move || {
                            let r = cleanup::remove(&item).map_err(|e| e.to_string());
                            q.lock().unwrap().push_back(Async::Removed(item.label.clone(), r));
                        });
                    }
                }
            }
            _ => {}
        }
        refresh(&app, st);
    });
    cb!(on_build_pr, |st, app, input: SharedString| {
        if st.l.cfg.builds.get(st.sel).is_some_and(|b| b.kind == "exe") {
            st.flash("An exe of your own has no source here: apply the PR in your repo and build it", false);
        } else if let Some(b) = st.l.cfg.builds.get(st.sel).cloned() {
            let target = if b.kind == "xmem" { "xmem".to_string() } else { b.id.clone() };
            // several at once: "163, 166", "163 166" or links, each fetched, then all applied in one go
            let asked: Vec<&str> = input.split([',', ' ', ';', '\n']).map(str::trim).filter(|t| !t.is_empty()).collect();
            let refs: Vec<_> = asked.iter().map(|t| runtime::pr_ref(&st.l, &target, t)).collect();
            if let Some(bad) = asked.iter().zip(&refs).find(|(_, r)| r.is_none()).map(|(t, _)| *t) {
                st.flash(&format!("\"{bad}\": not a PR number (of this build's GitHub repo) or a link like github.com/owner/repo/pull/63"), false);
            } else if refs.is_empty() {
                st.flash("A PR number, several (163, 166) or links", false);
            } else if st.busy() || st.playing() {
                st.flash("Wait until nothing runs", false);
            } else {
                let mut names = vec![];
                for (o, r, n) in refs.into_iter().flatten() {
                    st.enqueue("pr", &format!("{target}\t{o}/{r}\t{n}"));
                    names.push(format!("#{n}"));
                }
                // then applied (and the build built again when it changes code)
                st.enqueue("patches", &target);
                start_next(st);
                st.flash(&format!("{}: testing PR {}", b.name, names.join(", ")), true);
            }
        }
        refresh(&app, st);
    });
    cb!(on_branch_search, |st, app, text: slint::SharedString| {
        st.branch_search = text.to_string();
        show_branches(&app, st);
    });
    cb!(on_build_branch, |st, app, i: i32| {
        if let (Some(b), Some(branch)) = (st.l.cfg.builds.get(st.sel).cloned(), st.branch_list.get(i as usize).cloned()) {
            if !st.busy() && !st.playing() {
                st.enqueue("branch", &format!("{}\t{branch}", b.id));
                st.enqueue("build", &b.id);
                start_next(st);
                st.flash(&format!("{}: switching to {branch}, then building", b.name), true);
            }
        }
        refresh(&app, st);
    });
    // the development build or the release one: built when the one chosen is not there yet
    cb!(on_build_diag, |st, app, v: bool| {
        if let Some(x) = st.l.cfg.builds.get_mut(st.sel) {
            x.diag = v;
            let b = x.clone();
            st.l.save();
            if !st.l.exe(&b).exists() && !st.busy() && !st.playing() {
                st.enqueue("build", &b.id);
                start_next(st);
                st.flash(&format!("{}: building its {} build", b.name, if v { "development" } else { "release" }), true);
            }
        }
        refresh(&app, st);
    });
    cb!(on_build_select, |st, app, i: i32| {
        st.sel = i as usize;
        refresh_sheet(&app, st);
    });
    cb!(on_build_save, |st, app| {
        let (name, source, exe) = (app.get_b_name().to_string(), app.get_b_source().to_string(), app.get_b_exe().to_string());
        if let Some(x) = st.l.cfg.builds.get_mut(st.sel) {
            if !name.trim().is_empty() {
                x.name = name.trim().into();
            }
            if x.kind != "xmem" {
                x.source = source.trim().into();
            }
            x.exe = exe.trim().into();
        }
        st.catalogs.clear();
        st.l.save();
        st.flash("Build saved", true);
        refresh(&app, st);
    });
    cb!(on_build_remove, |st, app| {
        if st.l.cfg.builds.get(st.sel).is_some_and(|x| x.kind != "xmem") && !st.busy() && !st.playing() {
            let gone = st.l.cfg.builds.remove(st.sel);
            let home = st.l.home.clone();
            let src = PathBuf::from(&gone.source);
            // a clone Laurel made (a real folder right in repos/) goes; a linked repo stays where it is
            let in_repos = src.parent() == Some(home.join("repos").as_path());
            let cloned = in_repos && src.symlink_metadata().is_ok_and(|m| m.is_dir());
            let linked = in_repos && src.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink());
            // (deleted in the background: a clone and a cache are many files)
            let mut gone_dirs = vec![];
            if cloned {
                gone_dirs.push(src.clone());
            } else if linked {
                // the link only (remove_file never follows it): the folder stays where it is
                let _ = std::fs::remove_file(&src);
            } else {
                st.l.cfg.ignored.push(gone.source.clone());
            }
            // (an id that is empty or a path would name all of cache/ or builds/, or more)
            if !gone.id.is_empty() && !gone.id.contains(['/', '\\']) && gone.id != ".." && gone.id != "." && gone.id != model::SHARED_CACHE {
                gone_dirs.push(home.join("cache").join(&gone.id));
                gone_dirs.push(home.join("builds").join(&gone.id));
            }
            util::delete_later(&home, gone_dirs);
            if st.l.cfg.current == gone.id {
                st.l.cfg.current = st.l.cfg.builds.first().map(|b| b.id.clone()).unwrap_or_default();
            }
            st.catalogs.remove(&gone.id);
            st.sel = 0;
            st.l.save();
            st.flash(&format!("{} removed{}; its saves stay (Clean up lists them)", gone.name, if cloned { " and its clone deleted" } else { "" }), true);
        }
        refresh(&app, st);
    });
    cb!(on_logs_copy, |st, app| {
        // the whole tab, as written (not as wrapped on screen)
        let text = match st.log_tab {
            0 => st.game_lines.iter().cloned().collect::<Vec<_>>().join("\n"),
            1 => st.job_lines.iter().cloned().collect::<Vec<_>>().join("\n"),
            _ => st.laurel_lines.iter().cloned().collect::<Vec<_>>().join("\n"),
        };
        copy_text(st, &text, "Copied the log");
        refresh_live(&app, st);
    });
    cb!(on_settings_tab_chosen, |st, app, i: i32| {
        app.set_settings_tab(i);
        if i == 2 {
            st.prefix_sizes.clear();
        }
        refresh_sheet(&app, st);
    });
    cb!(on_logs_tab, |st, app, i: i32| {
        st.log_tab = i;
        refresh_sheet(&app, st);
    });
    cb!(on_open_folder, |st, app, which: SharedString| {
        let b = st.build();
        let p = match (which.as_str(), &b) {
            ("saves", Some(b)) => st.l.saves(b),
            ("logs", Some(b)) => st.l.logs(b),
            ("repos", _) => st.l.home.join("repos"),
            _ => st.l.home.clone(),
        };
        let _ = std::fs::create_dir_all(&p);
        util::open(&p);
        let _ = &app;
    });
}

/// Puts text on the clipboard: wl-copy on Wayland, xclip on X11; without either, says so.
fn copy_text(st: &mut State, text: &str, done: &str) {
    let copied = [("wl-copy", vec![]), ("xclip", vec!["-selection", "clipboard"])].into_iter().any(|(prog, args)| {
        advice::has(prog)
            && std::process::Command::new(prog).args(args).stdin(std::process::Stdio::piped()).spawn().is_ok_and(|mut c| {
                use std::io::Write;
                c.stdin.take().is_some_and(|mut i| i.write_all(text.as_bytes()).is_ok()) && c.wait().is_ok_and(|s| s.success())
            })
    });
    if copied {
        st.flash(done, true);
    } else {
        st.flash(&format!("Copying needs wl-clipboard (Wayland) or xclip: {}", advice::install("wl-copy")), false);
    }
}

/// First start, card not chosen: the choice comes before anything is fetched or set up.
fn ask_gpu(app: &App, st: &State, force: bool) {
    if force || runtime::gpu(&st.l).is_empty() {
        let found = runtime::detect();
        app.set_gpu_suggested(ss(runtime::suggested()));
        app.set_gpu_note(ss(if found.is_empty() {
            "No graphics card was found on the PCI bus.".to_string()
        } else if found.iter().all(|g| *g == "intel" || *g == "other") {
            format!("Found: {}. Only AMD and NVIDIA cards are supported.", found.join(", "))
        } else {
            format!("Found: {}.", found.join(", "))
        }));
        app.set_sheet(ss("gpu"));
    }
}

/// A build's pipelines counted again when the count is missing or older than its exe (a build made
/// since may use a new folder): at start, and when the build is chosen, so Status asks for Warm
/// before the first run rather than after it.
fn recount_if_stale(l: &Laurel, b: &Build) {
    let m = backend::meta(l, b);
    if m["pipelines_on_disk"].is_null() || m["pipelines_new_build"].as_bool() == Some(true) || util::mtime(l.exe(b)) > m["pipelines_counted_at"].as_f64().unwrap_or(0.0) {
        backend::count_native(l, b, false);
    }
}

fn new_state() -> State {
    let mut l = Laurel::load();
    let first = l.cfg.builds.is_empty();
    let _ = first;
    firstrun::ensure(&mut l);
    util::empty_trash(&l.home);
    l.discover();
    firstrun::git_file_modes(&l);
    firstrun::ship_to_forks(&l);
    firstrun::fsr3_by_gpu(&mut l, backend::gpu_fsr());
    l.save();
    // the prefix in use was made with the Wine set now (as good a guess as there is, once)
    if runtime::prefix(&l).join("system.reg").exists() {
        let (p, w) = (runtime::prefix(&l).display().to_string(), runtime::wine_label(&l));
        if !l.cfg.prefix_wine.contains_key(&p) {
            l.cfg.prefix_wine.insert(p, w);
            l.save();
        }
    }
    // pipelines made ahead: counted at start only for a build without a count yet (it is counted
    // again after a warm and after a game; on NTFS counting 94k files took seconds)
    for b in l.cfg.builds.clone() {
        recount_if_stale(&l, &b);
    }
    State {
        l,
        job: None,
        job_started: None,
        queue: VecDeque::new(),
        play_after: None,
        game: None,
        game_state: "idle",
        log_path: None,
        log_pos: 0,
        game_lines: VecDeque::new(),
        job_lines: VecDeque::new(),
        job_last: vec![],
        frame: None,
        warm_t0: None,
        startup: false,
        progress: None,
        hide_at: None,
        theme_stamp: String::new(),
        catalogs: HashMap::new(),
        preset_list: vec![],
        preset_offset: 0,
        updates: Arc::new(Mutex::new(HashMap::new())),
        asyncs: Arc::new(Mutex::new(VecDeque::new())),
        sources: vec![],
        sources_looking: false,
        sources_at: None,
        log_tab: 0,
        sel: 0,
        last_slow: Instant::now() - Duration::from_secs(5),
        last_update_check: None,
        restart_ready: None,
        visible: vec![],
        switch_group: String::new(),
        patch_rows: vec![],
        patch_target: String::new(),
        prefix_rows: vec![],
        prefix_sizes: HashMap::new(),
        sizing: false,
        deps_cmd: String::new(),
        branch_list: vec![],
        branch_all: vec![],
        branch_current: String::new(),
        branch_search: String::new(),
        laurel_lines: VecDeque::new(),
        leftovers: vec![],
        leftovers_note: "Look for old logs, crash dumps, what removed builds left, and old setups' prefixes and folders.".into(),
    }
}

// ------------------------------------------------------------------------ headless snapshots
mod headless {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType};
    use std::rc::Rc;
    pub struct Platform(pub Rc<MinimalSoftwareWindow>);
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(&self) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
    }
    pub fn render(w: &MinimalSoftwareWindow, width: usize, height: usize, out: &str) {
        let mut buf = vec![PremultipliedRgbaColor::default(); width * height];
        slint::platform::update_timers_and_animations();
        w.request_redraw();
        w.draw_if_needed(|r| {
            r.render(&mut buf, width);
        });
        let bytes: Vec<u8> = buf.iter().flat_map(|p| [p.red, p.green, p.blue, p.alpha]).collect();
        image::save_buffer(out, &bytes, width as u32, height as u32, image::ExtendedColorType::Rgba8).unwrap();
    }
    pub fn window() -> Rc<MinimalSoftwareWindow> {
        MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer)
    }
}

fn main() -> Result<(), slint::PlatformError> {
    // git never asks for a password (update checks of private remotes just fail quietly)
    unsafe { std::env::set_var("GIT_TERMINAL_PROMPT", "0") };
    let args: Vec<String> = std::env::args().collect();
    // laurel --presets <repo>: the presets a repo's scripts/play.ps1 gives (to check the parser)
    if args.get(1).map(String::as_str) == Some("--presets") {
        let repo = PathBuf::from(args.get(2).cloned().unwrap_or_default());
        for p in presets::from_play_ps1(&repo, true).into_iter().chain(presets::from_bat_presets(&repo)) {
            println!("{}\t{}", p.name, p.values.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" "));
        }
        return Ok(());
    }
    // laurel --runtimes: what each build runs on, and why (reads only)
    if args.get(1).map(String::as_str) == Some("--runtimes") {
        let l = Laurel::load();
        println!("card: {}", if runtime::gpu(&l).is_empty() { "not chosen" } else { runtime::gpu(&l) });
        for b in &l.cfg.builds {
            let (_, why) = runtime::auto(&l, b);
            let set = if b.runtime.is_empty() { format!("auto ({why})") } else { format!("set to {}", b.runtime) };
            println!(
                "{}	{}	{}	prefix {}	{}",
                b.name,
                kind_label(runtime::kind(&l, b)),
                if runtime::fits(&l, b) { "shown" } else { "hidden (xmem on NVIDIA)" },
                util::tilde(runtime::prefix_for(&l, b)),
                set
            );
        }
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--check-update") {
        let how = match selfupdate::install() {
            selfupdate::Install::AppImage(p) => format!("AppImage {}", p.display()),
            selfupdate::Install::Source(p) => format!("git checkout {}", p.display()),
            selfupdate::Install::Unknown => "unknown (no updates)".into(),
        };
        println!("Laurel {} · {how}", selfupdate::current());
        match selfupdate::check() {
            Some((label, url)) => println!("{label} {url}"),
            None => println!("up to date"),
        }
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--leftovers") {
        let st = new_state();
        for o in cleanup::find(&st.l) {
            println!("{:>10}  {}  — {}", util::human(o.size), o.label, o.detail);
        }
        return Ok(());
    }
    // laurel --play [build]: direct-launch a build (or the current one) without opening the GUI
    if args.get(1).map(String::as_str) == Some("--play") {
        let l = Laurel::load();
        let target = args.get(2).map(String::as_str);
        let b = match target {
            Some(name) => l.cfg.builds.iter().find(|b| b.id == name || b.name == name).cloned(),
            None => l.current().cloned(),
        };
        let Some(b) = b else {
            eprintln!("laurel --play: build not found");
            std::process::exit(1);
        };
        if !l.cfg.game_dir.is_empty() {
            backend::set_conf_at(&runtime::root(&l, &b), "GAME", Some(&l.cfg.game_dir));
        }
        for u in backend::stop_stale_scopes(&l) {
            eprintln!("stopped {u}, left over from an earlier run");
        }
        match backend::launch(&l, &b) {
            Ok((mut child, log)) => {
                println!("laurel: launched {} (log: {})", b.name, log.display());
                let code = child.wait().map(|s| s.code().unwrap_or(0)).unwrap_or(1);
                std::process::exit(code);
            }
            Err(e) => {
                eprintln!("laurel --play: could not start: {e}");
                std::process::exit(1);
            }
        }
    }
    // laurel --click-test <dir> <width> <height> "<steps>": plays mouse steps on the window without a
    // display (scroll:x,y,dy · click:x,y · move:x,y · type:text · wait:ms · shot:name), saving a picture per shot, and prints what
    // Laurel's log got: to reproduce a click that is lost
    if args.get(1).map(String::as_str) == Some("--click-test") {
        use slint::platform::{PointerEventButton, WindowEvent};
        use slint::LogicalPosition;
        let dir = PathBuf::from(&args[2]);
        let (w, h): (usize, usize) = (args[3].parse().unwrap(), args[4].parse().unwrap());
        let win = headless::window();
        slint::platform::set_platform(Box::new(headless::Platform(win.clone()))).unwrap();
        let app = App::new()?;
        theme::apply(&app.global::<Theme>(), &theme::load());
        let s: S = Rc::new(RefCell::new(new_state()));
        wire(&app, &s);
        // LAUREL_TEST_SCALE=1.5: a display scaled as many are (fractional scaling)
        if let Some(sc) = std::env::var("LAUREL_TEST_SCALE").ok().and_then(|v| v.parse::<f32>().ok()) {
            win.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: sc });
        }
        win.set_size(slint::PhysicalSize::new(w as u32, h as u32));
        refresh(&app, &mut s.borrow_mut());
        app.show()?;
        headless::render(&win, w, h, &dir.join("0-start.png").display().to_string());
        let xy = |v: &str| -> (f32, f32, f32) {
            let n: Vec<f32> = v.split(',').map(|x| x.parse().unwrap()).collect();
            (n[0], n[1], n.get(2).copied().unwrap_or(0.0))
        };
        for step in args[5].split(';').map(str::trim).filter(|x| !x.is_empty()) {
            let (what, v) = step.split_once(':').unwrap();
            match what {
                "click" => {
                    let (x, y, _) = xy(v);
                    let position = LogicalPosition::new(x, y);
                    win.dispatch_event(WindowEvent::PointerMoved { position });
                    win.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
                    win.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
                }
                "scroll" => {
                    let (x, y, dy) = xy(v);
                    let position = LogicalPosition::new(x, y);
                    win.dispatch_event(WindowEvent::PointerMoved { position });
                    win.dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: dy });
                }
                // move:x,y hovers (tooltips); wait:ms lets their delay pass
                "move" => {
                    let (x, y, _) = xy(v);
                    win.dispatch_event(WindowEvent::PointerMoved { position: LogicalPosition::new(x, y) });
                }
                "wait" => std::thread::sleep(Duration::from_millis(v.parse().unwrap_or(0))),
                // type:text types into what has focus
                "type" => {
                    for c in v.chars() {
                        win.dispatch_event(WindowEvent::KeyPressed { text: c.into() });
                        win.dispatch_event(WindowEvent::KeyReleased { text: c.into() });
                    }
                }
                "shot" => headless::render(&win, w, h, &dir.join(format!("{v}.png")).display().to_string()),
                _ => {}
            }
            slint::platform::update_timers_and_animations();
            println!("{step}");
        }
        for l in s.borrow().laurel_lines.iter().filter(|l| l.contains("ui")) {
            println!("  {l}");
        }
        let launch = app.get_launch();
        let console = (0..launch.row_count()).filter_map(|i| launch.row_data(i)).find(|o| o.id == "console");
        println!("console row index now: {:?}", console.map(|o| o.index));
        return Ok(());
    }
    // laurel --snapshot <out.png> [panel] [search]: renders the window without a display (for tests)
    if args.get(1).map(String::as_str) == Some("--snapshot") {
        let (w, h) = (1100usize, 720usize);
        let win = headless::window();
        slint::platform::set_platform(Box::new(headless::Platform(win.clone()))).unwrap();
        let app = App::new()?;
        theme::apply(&app.global::<Theme>(), &theme::load());
        let s: S = Rc::new(RefCell::new(new_state()));
        wire(&app, &s);
        win.set_size(slint::PhysicalSize::new(w as u32, h as u32));
        app.set_app_version(ss(selfupdate::current()));
        // "runtime", "switches", "laurel": Settings on that tab
        let sheet = args.get(3).cloned().unwrap_or_default();
        let tab = ["game", "switches", "runtime", "general"].iter().position(|t| *t == sheet).or((sheet == "laurel").then_some(3));
        if let Some(t) = tab {
            app.set_settings_tab(t as i32);
        }
        app.set_sheet(ss(if tab.is_some() { "settings".into() } else { sheet }));
        if args.get(3).map(String::as_str) == Some("gpu") {
            ask_gpu(&app, &s.borrow(), true);
        }
        app.set_search(ss(args.get(4).cloned().unwrap_or_default()));
        if args.get(3).map(String::as_str) == Some("logs") {
            // LAUREL_TEST_LOG=<file>: show that log instead of the current build's newest
            if let Some(p) = std::env::var_os("LAUREL_TEST_LOG").map(PathBuf::from) {
                let mut st = s.borrow_mut();
                st.log_pos = std::fs::metadata(&p).map(|m| m.len().saturating_sub(30000)).unwrap_or(0);
                st.log_path = Some(p);
            }
            follow_log(&mut s.borrow_mut());
        }
        refresh(&app, &mut s.borrow_mut());
        app.show()?;
        headless::render(&win, w, h, &args[2]);
        println!("snapshot written: {}", args[2]);
        // LAUREL_TEST_SCHEME=<file>: rewrite the colour scheme with it, let a tick see it, render again
        if let Some(new) = std::env::var_os("LAUREL_TEST_SCHEME") {
            let scheme = theme::files().into_iter().nth(1).expect("a colour scheme");
            std::fs::copy(new, &scheme).unwrap();
            {
                let mut st = s.borrow_mut();
                st.theme_stamp = String::from("old");
                st.last_slow = Instant::now() - Duration::from_secs(5);
                st.l.cfg.auto_update = false;
                tick(&app, &mut st);
            }
            let second = args[2].replace(".png", "-after.png");
            headless::render(&win, w, h, &second);
            println!("snapshot written: {second}");
        }
        return Ok(());
    }
    let app = App::new()?;
    // the Wayland app id (Hyprland's class, matching laurel.desktop): needs Slint running, and is
    // read when the window is made at show()
    if let Err(e) = slint::set_xdg_app_id("laurel") {
        eprintln!("app id not set: {e}");
    }
    theme::apply(&app.global::<Theme>(), &theme::load());
    let s: S = Rc::new(RefCell::new(new_state()));
    wire(&app, &s);
    app.set_app_version(ss(selfupdate::current()));
    refresh(&app, &mut s.borrow_mut());
    ask_gpu(&app, &s.borrow(), false);
    // once, after an update from a version with one shared cache: each build gets its own first
    {
        let mut st = s.borrow_mut();
        // Wine sessions earlier games left running (before Laurel ended them itself)
        let n = backend::reap(&st.l);
        if n > 0 {
            st.note(&format!("ended {n} Wine session(s) earlier games left running"));
        }
        let card = runtime::gpu(&st.l);
        let builds: Vec<String> = st.l.cfg.builds.iter().map(|b| format!("{} ({})", b.name, kind_label(runtime::kind(&st.l, b)))).collect();
        st.note(&format!("Laurel {} started · card {} · {}", selfupdate::current(), if card.is_empty() { "not chosen" } else { card }, builds.join(", ")));
        if st.l.shared_cache().is_some() {
            st.queue.push_back(("splitcache".into(), String::new()));
        }
        // a patch Laurel ships, turned on and not in xmem (or a fork of it) yet: applied now
        if runtime::xmem_patches_pending(&st.l) {
            st.queue.push_back(("patches".into(), "xmem".into()));
        }
        let ids: Vec<String> = st.l.cfg.builds.iter().filter(|b| b.kind == "repo").map(|b| b.id.clone()).collect();
        for id in ids {
            if runtime::patches_pending(&st.l, &id) {
                st.queue.push_back(("patches".into(), id));
            }
        }
        if !st.queue.is_empty() {
            start_next(&mut st);
        }
    }
    let timer = slint::Timer::default();
    {
        let s = s.clone();
        let w = app.as_weak();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(200), move || {
            if let Some(app) = w.upgrade() {
                tick(&app, &mut s.borrow_mut());
            }
        });
    }
    let _ = Model::row_count(&app.get_launch());
    app.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A renamed fork's switches are shown and taken under its own names, kept under Laurel's.
    #[test]
    fn branch_search_matches_words() {
        let all: Vec<String> = ["main", "linux-test", "fix/RT-shadows", "feature/linux-audio"].map(String::from).to_vec();
        assert_eq!(branch_matches(&all, ""), all);
        assert_eq!(branch_matches(&all, "LINUX"), vec!["linux-test", "feature/linux-audio"]);
        assert_eq!(branch_matches(&all, "fix rt"), vec!["fix/RT-shadows"]);
        assert!(branch_matches(&all, "nothing").is_empty());
    }

    #[test]
    fn switch_names_follow_the_fork() {
        assert_eq!(shown_name("LARP_", "VICTORY_LOG"), "LARP_LOG");
        assert_eq!(stored_name("LARP_", "LARP_LOG"), "VICTORY_LOG");
        assert_eq!(shown_name("LARP_", "WINEDEBUG"), "WINEDEBUG");
        assert_eq!(stored_name("LARP_", "WINEDEBUG"), "WINEDEBUG");
        assert_eq!(shown_name("VICTORY_", "VICTORY_LOG"), "VICTORY_LOG");
        assert_eq!(stored_name("VICTORY_", "VICTORY_LOG"), "VICTORY_LOG");
    }

    /// Settings → General shows every option of Laurel's own once: none lost in the regrouping.
    #[test]
    fn general_has_every_global_once() {
        let src = include_str!("main.rs");
        let body = &src[src.find("fn global_rows").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let ids: Vec<&str> = body.match_indices("o(\"g:").map(|(i, _)| body[i + 3..].split('"').next().unwrap()).collect();
        assert!(ids.len() >= 10, "{ids:?}");
        let placed: Vec<&str> = GENERAL.iter().flat_map(|(_, v)| v.iter().copied()).collect();
        for id in &ids {
            assert_eq!(placed.iter().filter(|p| *p == id).count(), 1, "{id} is not in Settings → General exactly once");
        }
        assert_eq!(placed.len(), ids.len(), "General lists an option global_rows does not make");
    }
}
