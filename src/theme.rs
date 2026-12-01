//! Laurel's colours and font from qtengine: its config names a KDE colour scheme (caelestia rewrites
//! it from the wallpaper) and a font. Without qtengine, from KDE Plasma's kdeglobals, where Plasma
//! writes the active colour scheme (the same [Colors:*] sections) and the font ([General] font=).
//! Watched by modification time, so a new wallpaper or scheme recolours Laurel while it runs.
use crate::util::{self, read};
use slint::Color;
use std::collections::HashMap;
use std::path::PathBuf;

pub struct Scheme {
    pub window: Color,
    pub base: Color,
    pub text: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub good: Color,
    pub warn: Color,
    pub font: String,
}

fn qtengine_config() -> serde_json::Value {
    serde_json::from_str(&read(util::config_dir().join("qtengine/config.json"))).unwrap_or_default()
}

pub fn files() -> Vec<PathBuf> {
    let mut v = vec![util::config_dir().join("qtengine/config.json")];
    if let Some(p) = scheme_path() {
        v.push(p);
    }
    v
}

fn kdeglobals() -> PathBuf {
    util::config_dir().join("kdeglobals")
}

/// qtengine's colour scheme when it names one that exists, else kdeglobals when it holds colours.
fn scheme_path() -> Option<PathBuf> {
    if let Some(p) = qtengine_config()["theme"]["colorScheme"].as_str() {
        let p = PathBuf::from(p.replacen('~', &util::home().display().to_string(), 1));
        if p.is_file() {
            return Some(p);
        }
    }
    let k = kdeglobals();
    read(&k).contains("[Colors:Window]").then_some(k)
}

/// A key's text in an INI-style file (KDE config), first match in the section.
fn ini_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == format!("[{section}]");
        } else if inside {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == key {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

fn parse_color(v: &str) -> Option<Color> {
    let v = v.trim();
    if let Some(h) = v.strip_prefix('#') {
        let n = u32::from_str_radix(h, 16).ok()?;
        return Some(Color::from_rgb_u8((n >> 16) as u8, (n >> 8) as u8, n as u8));
    }
    let p: Vec<u8> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (p.len() >= 3).then(|| Color::from_rgb_u8(p[0], p[1], p[2]))
}

/// The KDE colour scheme as section -> key -> colour.
fn sections() -> HashMap<String, HashMap<String, Color>> {
    let mut out: HashMap<String, HashMap<String, Color>> = HashMap::new();
    let Some(path) = scheme_path() else { return out };
    let mut section = String::new();
    for line in read(path).lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].to_string();
        } else if let Some((k, v)) = line.split_once('=') {
            if let Some(c) = parse_color(v) {
                out.entry(section.clone()).or_default().insert(k.trim().to_string(), c);
            }
        }
    }
    out
}

pub fn load() -> Scheme {
    let s = sections();
    let get = |sec: &str, key: &str, fallback: Color| s.get(sec).and_then(|m| m.get(key)).copied().unwrap_or(fallback);
    let window = get("Colors:Window", "BackgroundNormal", Color::from_rgb_u8(0x1a, 0x1a, 0x11));
    let text = get("Colors:Window", "ForegroundNormal", Color::from_rgb_u8(0xe9, 0xe6, 0xd3));
    let base = get("Colors:View", "BackgroundNormal", Color::from_rgb_u8(0x0f, 0x0e, 0x08));
    let accent = get("Colors:Selection", "BackgroundNormal", Color::from_rgb_u8(0xcb, 0xca, 0x8e));
    let on_accent = get("Colors:Selection", "ForegroundNormal", Color::from_rgb_u8(0x42, 0x42, 0x14));
    let good = get("Colors:View", "ForegroundPositive", Color::from_rgb_u8(0x9d, 0xb3, 0x21));
    let warn = get("Colors:View", "ForegroundNeutral", Color::from_rgb_u8(0xc5, 0xa9, 0x00));
    let mut family = qtengine_config()["theme"]["font"]["family"].as_str().unwrap_or("").to_string();
    if family.is_empty() {
        // Qt's font string: "Noto Sans,10,-1,5,400,..."
        family = ini_value(&read(kdeglobals()), "General", "font").and_then(|f| f.split(',').next().map(|x| x.trim().to_string())).unwrap_or_default();
    }
    // generic names are left to the system's default
    let font = if ["Sans Serif", "sans-serif", "Sans"].contains(&family.as_str()) { String::new() } else { family };
    Scheme { window, base, text, accent, on_accent, good, warn, font }
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color::from_rgb_u8(m(a.red(), b.red()), m(a.green(), b.green()), m(a.blue(), b.blue()))
}

pub fn apply(t: &crate::Theme, s: &Scheme) {
    t.set_window(s.window);
    t.set_base(s.base);
    t.set_card(mix(s.window, s.text, 0.035));
    t.set_card_hi(mix(s.window, s.text, 0.075));
    t.set_border(mix(s.window, s.text, 0.11));
    t.set_text(s.text);
    t.set_muted(mix(s.text, s.window, 0.42));
    t.set_accent(s.accent);
    t.set_on_accent(s.on_accent);
    t.set_accent_soft(mix(s.window, s.accent, 0.18));
    t.set_good(s.good);
    t.set_warn(s.warn);
    t.set_font(s.font.clone().into());
}

/// A fingerprint of the theme files: changes when either is rewritten.
pub fn stamp() -> String {
    files().iter().map(|p| format!("{}:{}", p.display(), util::mtime(p))).collect::<Vec<_>>().join("|")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kde_font_and_colours() {
        let text = "[Colors:Window]\nBackgroundNormal=49,54,59\n\n[General]\nColorScheme=BreezeDark\nfont=Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1\n";
        assert_eq!(ini_value(text, "General", "font").unwrap().split(',').next(), Some("Noto Sans"));
        assert_eq!(ini_value(text, "Colors:Window", "font"), None);
        assert_eq!(parse_color("49,54,59"), Some(Color::from_rgb_u8(49, 54, 59)));
    }
}
