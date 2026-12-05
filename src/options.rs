//! Every option Laurel shows, and the one place it lives: the main screen's Launch grid or one group
//! of the Settings panel. Nothing is shown twice.
use crate::model::Build;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
pub enum Target {
    Var(&'static str),
    Console,
    Display,
    GsSize,
    GsRefresh,
    Hud,
    Mute,
    Fg,
}

#[derive(Clone, Copy)]
pub enum Kind {
    /// value when on / when off (None: leave unset), and whether unset means on
    Toggle(Option<&'static str>, Option<&'static str>),
    Choice(&'static [(&'static str, Option<&'static str>)]),
}

pub struct Def {
    pub place: &'static str,
    pub id: &'static str,
    pub label: &'static str,
    pub note: &'static str,
    pub target: Target,
    pub kind: Kind,
}

pub const MAIN: &str = "main";
const SIZES: &[(&str, Option<&str>)] = &[("1280x720", Some("1280x720")), ("1664x936", Some("1664x936")), ("1920x1080", Some("1920x1080")), ("2560x1440", Some("2560x1440")), ("3840x2160", Some("3840x2160"))];
/// An Upscaling label as this GPU has it: FSR 3 where FSR 4 doesn't run (see backend::gpu_fsr).
pub fn fsr_label(label: &str) -> String {
    if crate::backend::gpu_fsr() == 3 { label.replace("FSR 4", "FSR 3") } else { label.to_string() }
}

pub const FSR: &[(&str, Option<&str>)] = &[
    ("Off", None),
    ("FSR 4 Quality", Some("quality")),
    ("FSR 4 Balanced", Some("balanced")),
    ("FSR 4 Performance", Some("performance")),
    ("FSR 3 Quality", Some("3:quality")),
    ("FSR 3 Balanced", Some("3:balanced")),
    ("FSR 3 Performance", Some("3:performance")),
];
pub const FG: &[(&str, Option<&str>)] = &[("Off", Some("1")), ("2×", Some("2")), ("3×", Some("3")), ("4×", Some("4"))];

pub const DEFS: &[Def] = &[
    // ------------------------------------------------------------------- the main screen
    Def { place: MAIN, id: "console", label: "Console", note: "", target: Target::Console, kind: Kind::Choice(&[("Series X", Some("series-x")), ("Series S", Some("series-s"))]) },
    Def { place: MAIN, id: "display", label: "Display", note: "", target: Target::Display, kind: Kind::Choice(&[("Gamescope", Some("gamescope")), ("Borderless", Some("borderless")), ("Window", Some("window"))]) },
    Def { place: MAIN, id: "VICTORY_OUTPUT", label: "Resolution", note: "", target: Target::Var("VICTORY_OUTPUT"),
          kind: Kind::Choice(&[("Default", None), ("1280x720", Some("1280x720")), ("1664x936", Some("1664x936")), ("1920x1080", Some("1920x1080")), ("2560x1440", Some("2560x1440")), ("3840x2160", Some("3840x2160")), ("Native", Some("native"))]) },
    // larp's (a renamed fork, LARP_RESOLUTION): only for builds that read it (readable)
    Def { place: MAIN, id: "VICTORY_RESOLUTION", label: "Resolution", note: "", target: Target::Var("VICTORY_RESOLUTION"),
          kind: Kind::Choice(&[("Default", None), ("1280x720", Some("1280x720")), ("1664x936", Some("1664x936")), ("1920x1080", Some("1920x1080")), ("2560x1440", Some("2560x1440")), ("3840x2160", Some("3840x2160"))]) },
    Def { place: MAIN, id: "VICTORY_FRAME_INTERVAL_MS", label: "Frame cap", note: "", target: Target::Var("VICTORY_FRAME_INTERVAL_MS"),
          kind: Kind::Choice(&[("~100 fps", None), ("60 fps", Some("16.667")), ("40 fps", Some("25")), ("30 fps", Some("33.333")), ("Game's own", Some("title")), ("Unlocked", Some("0"))]) },
    Def { place: MAIN, id: "VICTORY_FRAME_RATE", label: "Frame cap", note: "", target: Target::Var("VICTORY_FRAME_RATE"),
          kind: Kind::Choice(&[("Default", None), ("30 fps", Some("30")), ("40 fps", Some("40")), ("60 fps", Some("60"))]) },
    Def { place: MAIN, id: "VICTORY_FSR_4K", label: "Upscaling", note: "", target: Target::Var("VICTORY_FSR_4K"), kind: Kind::Choice(FSR) },
    // larp's upscaler and its render size in one ("fsr:0.5" → LARP_UPSCALER=fsr, LARP_UPSCALER_SCALE=0.5:
    // backend::own_names). xmem reads a VICTORY_UPSCALER too, with numbers: shown only where the build
    // reads larp's UPSCALER_SCALE
    Def { place: MAIN, id: "larp-upscaler", label: "Upscaling", note: "AMD FSR (FSR 4 where the card has it, else 3.1)", target: Target::Var("VICTORY_UPSCALER"),
          kind: Kind::Choice(&[("Default", None), ("Off (the game's own)", Some("off")), ("FSR Quality", Some("fsr:0.667")), ("FSR Balanced", Some("fsr:0.58")), ("FSR Performance", Some("fsr:0.5")), ("FSR Ultra performance", Some("fsr:0.333"))]) },
    Def { place: MAIN, id: "fg", label: "Frame generation", note: "", target: Target::Fg, kind: Kind::Choice(FG) },
    Def { place: MAIN, id: "VICTORY_BVH_BUILDER", label: "Ray tracing", note: "", target: Target::Var("VICTORY_BVH_BUILDER"), kind: Kind::Toggle(Some("1"), Some("0")) },
    Def { place: MAIN, id: "hud", label: "MangoHud overlay", note: "", target: Target::Hud,
          kind: Kind::Choice(&[("Off", Some("off")), ("Minimal", Some("minimal")), ("Standard", Some("standard")), ("Detailed", Some("detailed")), ("Full", Some("full"))]) },
    Def { place: MAIN, id: "VICTORY_PIPELINE_BOOK", label: "Record pipelines", note: "", target: Target::Var("VICTORY_PIPELINE_BOOK"),
          kind: Kind::Choice(&[("Auto", None), ("On", Some("1")), ("Off", Some("0"))]) },
    Def { place: MAIN, id: "VICTORY_PANEL", label: "Stats panel", note: "", target: Target::Var("VICTORY_PANEL"), kind: Kind::Toggle(Some("1"), Some("0")) },
    Def { place: MAIN, id: "VICTORY_START_WARM", label: "Make pipelines first", note: "", target: Target::Var("VICTORY_START_WARM"), kind: Kind::Toggle(None, Some("0")) },
    // ------------------------------------------------------------------- the Settings panel
    Def { place: "DISPLAY", id: "gs_size", label: "Gamescope size", note: "Its output and the game window inside it.", target: Target::GsSize, kind: Kind::Choice(SIZES) },
    Def { place: "DISPLAY", id: "gs_refresh", label: "Gamescope refresh", note: "", target: Target::GsRefresh,
          kind: Kind::Choice(&[("60 Hz", Some("60")), ("120 Hz", Some("120")), ("144 Hz", Some("144")), ("165 Hz", Some("165")), ("240 Hz", Some("240"))]) },
    Def { place: "PICTURE", id: "VICTORY_RENDER_SCALE", label: "Render scale", note: "The game's own upscaler: lower is faster and softer.", target: Target::Var("VICTORY_RENDER_SCALE"),
          kind: Kind::Choice(&[("Default", None), ("100%", Some("1.0")), ("85%", Some("0.85")), ("75%", Some("0.75")), ("67%", Some("0.667")), ("50%", Some("0.5"))]) },
    Def { place: "PICTURE", id: "VICTORY_AMBIENT", label: "Ambient light", note: "Extra light for rooms lit only indirectly.", target: Target::Var("VICTORY_AMBIENT"),
          kind: Kind::Choice(&[("Default", None), ("Off", Some("0")), ("Low", Some("0.5")), ("High", Some("1.0"))]) },
    Def { place: "PICTURE", id: "VICTORY_BVH_HARDWARE", label: "Hardware ray tests", note: "The card's own ray/box instruction.", target: Target::Var("VICTORY_BVH_HARDWARE"), kind: Kind::Toggle(None, Some("0")) },
    Def { place: "PICTURE", id: "VICTORY_TITLE_FPS", label: "Game's target frame rate", note: "What its logic aims for; Frame cap is the cap.", target: Target::Var("VICTORY_TITLE_FPS"),
          kind: Kind::Choice(&[("Match the cap", None), ("30", Some("30")), ("60", Some("60")), ("Its own", Some("off"))]) },
    Def { place: "PERFORMANCE", id: "VICTORY_PAGES", label: "Move memory between RAM and card", note: "Off ended the stalls while driving.", target: Target::Var("VICTORY_PAGES"), kind: Kind::Toggle(None, Some("0")) },
    Def { place: "PERFORMANCE", id: "VICTORY_TEXTURE_ROOM_PERCENT", label: "Texture budget", note: "", target: Target::Var("VICTORY_TEXTURE_ROOM_PERCENT"),
          kind: Kind::Choice(&[("Default", None), ("70% of VRAM", Some("70")), ("80% of VRAM", Some("80")), ("90% of VRAM", Some("90"))]) },
    Def { place: "PERFORMANCE", id: "VICTORY_THIN", label: "Threaded command lists", note: "", target: Target::Var("VICTORY_THIN"), kind: Kind::Toggle(Some("1"), None) },
    Def { place: "PERFORMANCE", id: "VICTORY_EFFICIENCY_MODE", label: "Efficiency mode in background", note: "", target: Target::Var("VICTORY_EFFICIENCY_MODE"), kind: Kind::Toggle(Some("1"), None) },
    Def { place: "SOUND", id: "mute", label: "Mute", note: "The game's sound goes to a muted output.", target: Target::Mute, kind: Kind::Toggle(None, None) },
    Def { place: "CONTROLS", id: "VICTORY_KBM_PC", label: "PC keyboard & mouse", note: "", target: Target::Var("VICTORY_KBM_PC"), kind: Kind::Toggle(Some("1"), None) },
    Def { place: "CONTROLS", id: "VICTORY_MOUSE_SENS", label: "Mouse sensitivity", note: "", target: Target::Var("VICTORY_MOUSE_SENS"),
          kind: Kind::Choice(&[("0.5", Some("0.5")), ("0.75", Some("0.75")), ("1.0", None), ("1.25", Some("1.25")), ("1.5", Some("1.5")), ("2.0", Some("2.0"))]) },
    Def { place: "CONTROLS", id: "VICTORY_MOUSE_INVERT_Y", label: "Invert mouse Y", note: "", target: Target::Var("VICTORY_MOUSE_INVERT_Y"), kind: Kind::Toggle(Some("1"), None) },
    Def { place: "COMPATIBILITY", id: "VICTORY_NATIVE_COMPUTE", label: "Native compute pipelines", note: "Console-native compute programs; off looked better here.", target: Target::Var("VICTORY_NATIVE_COMPUTE"), kind: Kind::Toggle(Some("1"), None) },
    Def { place: "COMPATIBILITY", id: "VICTORY_NATIVE_COMPUTE_ONLY", label: "Native compute: which", note: "", target: Target::Var("VICTORY_NATIVE_COMPUTE_ONLY"),
          kind: Kind::Choice(&[("Tested list", None), ("All of them", Some("all"))]) },
    Def { place: "COMPATIBILITY", id: "VICTORY_NATIVE_GRAPHICS", label: "Native graphics pipelines", note: "Untested in xmem.", target: Target::Var("VICTORY_NATIVE_GRAPHICS"), kind: Kind::Toggle(Some("1"), None) },
    Def { place: "DIAGNOSTICS", id: "VICTORY_D3D12_DRED", label: "Device-lost data (DRED)", note: "", target: Target::Var("VICTORY_D3D12_DRED"),
          kind: Kind::Choice(&[("Off", None), ("Light", Some("light")), ("Full", Some("1"))]) },
    Def { place: "DIAGNOSTICS", id: "VICTORY_LOG", label: "Log level", note: "", target: Target::Var("VICTORY_LOG"),
          kind: Kind::Choice(&[("Default", None), ("Warnings", Some("warn")), ("Info", Some("info")), ("Debug", Some("debug"))]) },
];

pub const GROUPS: &[&str] = &["DISPLAY", "PICTURE", "PERFORMANCE", "SOUND", "CONTROLS", "COMPATIBILITY", "DIAGNOSTICS"];

pub fn def(id: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.id == id)
}

/// What run.sh (every build's launcher) sets when a switch is left alone.
pub fn runtime_default(b: &Build, var: &str) -> Option<&'static str> {
    match var {
        "VICTORY_BVH_BUILDER" => Some("1"),
        "VICTORY_PANEL" if b.kind == "xmem" => Some("1"),
        _ => None,
    }
}

/// The value an option has on a build (None: not set).
pub fn current(b: &Build, t: Target) -> Option<String> {
    match t {
        Target::Var(v) => b.values.get(v).cloned(),
        Target::Console => Some(b.console.clone()),
        Target::Display => Some(b.display.clone()),
        Target::GsSize => Some(b.gs_size.clone()),
        Target::GsRefresh => Some(b.gs_refresh.to_string()),
        Target::Hud => Some(if !b.hud { "off".into() } else if b.hud_level.is_empty() { "standard".into() } else { b.hud_level.clone() }),
        Target::Mute => Some(if b.mute { "1".into() } else { "0".into() }),
        Target::Fg => Some(b.fg.to_string()),
    }
}

pub fn set(b: &mut Build, t: Target, v: Option<&str>) {
    match t {
        Target::Var(name) => match v {
            Some(v) if !v.is_empty() => {
                b.values.insert(name.into(), v.into());
            }
            _ => {
                b.values.remove(name);
            }
        },
        Target::Console => b.console = v.unwrap_or("series-x").into(),
        Target::Display => b.display = v.unwrap_or("gamescope").into(),
        Target::GsSize => b.gs_size = v.unwrap_or("2560x1440").into(),
        Target::GsRefresh => b.gs_refresh = v.and_then(|x| x.parse().ok()).unwrap_or(240),
        Target::Hud => {
            // "1"/"0": what presets and older settings say
            b.hud = !matches!(v, None | Some("off") | Some("0"));
            if let Some(level) = v.filter(|l| !["off", "0", "1"].contains(l)) {
                b.hud_level = level.to_string();
            }
        }
        Target::Mute => b.mute = v == Some("1"),
        Target::Fg => b.fg = v.and_then(|x| x.parse().ok()).unwrap_or(1),
    }
}

pub fn is_on(b: &Build, d: &Def) -> bool {
    let Kind::Toggle(on, _) = d.kind else { return false };
    match d.target {
        Target::Hud => b.hud,
        Target::Mute => b.mute,
        Target::Var(v) => match b.values.get(v) {
            Some(cur) => Some(cur.as_str()) == on || (on.is_none() && !matches!(d.kind, Kind::Toggle(_, Some(off)) if off == cur)),
            None => on.is_none() || runtime_default(b, v) == on,
        },
        _ => false,
    }
}

/// Whether a build's code reads a switch (all of them, when nothing is known of the build).
pub fn readable(d: &Def, catalog: &BTreeMap<String, crate::model::Switch>) -> bool {
    // a renamed fork's own options: only where its code reads them (never as a guess)
    match d.id {
        "VICTORY_RESOLUTION" | "VICTORY_FRAME_RATE" => return catalog.contains_key(d.id),
        "larp-upscaler" => return catalog.contains_key("VICTORY_UPSCALER_SCALE"),
        _ => {}
    }
    match d.target {
        // "Make pipelines first": xmem reads VICTORY_WARM now (it took Laurel's change in), a fork
        // with Laurel's patch VICTORY_START_WARM
        Target::Var("VICTORY_START_WARM") => catalog.is_empty() || catalog.contains_key("VICTORY_START_WARM") || catalog.contains_key("VICTORY_WARM"),
        Target::Var(v) => catalog.is_empty() || catalog.contains_key(v),
        _ => true,
    }
}

/// Runtime variables (drivers, Wine, overlays) with what they do: offered with every build's own
/// switches, in the switch manager. (name, group, description)
pub const ENV_DOCS: &[(&str, &str, &str)] = &[
    ("RADV_PERFTEST", "Runtime · RADV", "Experimental RADV features, comma-separated. xmem's run.sh already adds nosam."),
    ("RADV_DEBUG", "Runtime · RADV", "RADV debugging options, comma-separated (for example nocache or hang)."),
    ("MESA_SHADER_CACHE_DISABLE", "Runtime · RADV", "true: no shader cache on disk for Mesa (every run compiles again)."),
    ("VKD3D_CONFIG", "Runtime · vkd3d-proton", "vkd3d-proton options, comma-separated."),
    ("VKD3D_DEBUG", "Runtime · vkd3d-proton", "vkd3d-proton's log level: none, err, warn, fixme, info or trace."),
    ("VKD3D_SHADER_DEBUG", "Runtime · vkd3d-proton", "The log level of vkd3d-proton's shader compiler."),
    ("WINEDEBUG", "Runtime · Wine", "Wine's log channels, for example -all (quiet) or +seh."),
    ("WINEFSYNC", "Runtime · Wine", "1: fsync for Wine's waits (xmem's env.sh turns it on)."),
    ("PROTON_LOG", "Runtime · Proton", "1: Proton writes a log to ~/steam-<id>.log (NVIDIA path). It grows fast."),
    ("MANGOHUD_CONFIG", "Runtime · Overlay", "MangoHud settings inline, over its config file (for example fps_limit=60)."),
    ("LSFGVK_FLOW_SCALE", "Runtime · Frame generation", "lsfg-vk: the scale motion is estimated at, 0.25 to 1 (lower is faster)."),
    ("LSFGVK_PERFORMANCE_MODE", "Runtime · Frame generation", "lsfg-vk: 1 uses its lighter model."),
    ("LSFGVK_PACING_MODE", "Runtime · Frame generation", "lsfg-vk: how generated frames are paced."),
];
