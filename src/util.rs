//! Small helpers: paths, files, sizes, times.
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()))
}

/// A path for showing: under home as ~/…
pub fn tilde(p: impl AsRef<std::path::Path>) -> String {
    let p = p.as_ref();
    match p.strip_prefix(home()) {
        Ok(rest) if home() != PathBuf::from("/") => format!("~/{}", rest.display()),
        _ => p.display().to_string(),
    }
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config"))
}

pub fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share"))
}

/// Laurel's folder: LAUREL_HOME, else the path written in ~/.config/laurel/home, else ~/Laurel.
pub fn laurel_home() -> PathBuf {
    if let Some(h) = std::env::var_os("LAUREL_HOME") {
        return PathBuf::from(h);
    }
    let pointer = read(config_dir().join("laurel/home"));
    if !pointer.trim().is_empty() {
        return PathBuf::from(pointer.trim());
    }
    home().join("Laurel")
}

/// At most `n` characters of a text, "…" added when cut (cut on a character, not a byte: slicing
/// "…" or "é" in half panicked).
pub fn clip(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

pub fn read(p: impl AsRef<Path>) -> String {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// The last `n` bytes of a file, as text.
pub fn tail(p: impl AsRef<Path>, n: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(p) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(n)));
    let mut b = Vec::new();
    let _ = f.read_to_end(&mut b);
    String::from_utf8_lossy(&b).into_owned()
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

pub fn mtime(p: impl AsRef<Path>) -> f64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn human(n: u64) -> String {
    let n = n as f64;
    if n < 1024.0 {
        format!("{n:.0} B")
    } else if n < 1024.0 * 1024.0 {
        format!("{:.0} KB", n / 1024.0)
    } else if n < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", n / 1048576.0)
    } else {
        format!("{:.1} GB", n / 1073741824.0)
    }
}

pub fn ago(t: f64) -> String {
    if t <= 0.0 {
        return "never".into();
    }
    let d = now() - t;
    if d < 90.0 {
        "just now".into()
    } else if d < 3600.0 {
        format!("{} min ago", (d / 60.0) as u64)
    } else if d < 86400.0 {
        format!("{} h ago", (d / 3600.0) as u64)
    } else if d < 86400.0 * 7.0 {
        format!("{} days ago", (d / 86400.0) as u64)
    } else {
        chrono::DateTime::from_timestamp(t as i64, 0)
            .map(|d| d.with_timezone(&chrono::Local).format("%d %b %Y").to_string())
            .unwrap_or_default()
    }
}

pub fn minutes(s: u64) -> String {
    if s >= 3600 { format!("{} h {} min", s / 3600, s % 3600 / 60) } else { format!("{} min", s / 60) }
}

pub fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// A Linux path as Wine sees it on drive Z:.
pub fn win(p: impl AsRef<Path>) -> String {
    format!("Z:{}", p.as_ref().display().to_string().replace('/', "\\"))
}

/// A name usable as a folder name.
pub fn slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "build".into() } else { s }
}

pub fn dir_size(p: impl AsRef<Path>) -> u64 {
    fn walk(p: &Path, total: &mut u64) {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                walk(&e.path(), total);
            } else if let Ok(m) = e.metadata() {
                *total += m.len();
            }
        }
    }
    let mut t = 0;
    walk(p.as_ref(), &mut t);
    t
}

pub fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), &target)?;
            if let Ok(t) = e.metadata().and_then(|m| m.modified()) {
                let _ = std::fs::File::options().write(true).open(&target).and_then(|f| f.set_modified(t));
            }
        }
    }
    Ok(())
}

/// Opens a folder or file with the desktop's handler.
pub fn open(p: impl AsRef<Path>) {
    let _ = std::process::Command::new("xdg-open").arg(p.as_ref()).spawn();
}

#[cfg(test)]
mod tests {
    /// A folder deleted later is gone from its place at once, and from the trash soon after.
    #[test]
    fn deletes_in_the_background() {
        let home = std::env::temp_dir().join(format!("laurel-trash-{}", std::process::id()));
        let d = home.join("repos/big");
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::write(d.join("a/b/f"), "x").unwrap();
        super::delete_later(&home, vec![d.clone(), home.join("missing")]);
        assert!(!d.exists());
        for _ in 0..100 {
            if std::fs::read_dir(home.join(".trash")).unwrap().next().is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(std::fs::read_dir(home.join(".trash")).unwrap().next().is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn clip_cuts_on_characters() {
        assert_eq!(super::clip("abc", 5), "abc");
        assert_eq!(super::clip("ééé", 2), "éé…");
        assert_eq!(super::clip("a…b…c", 3), "a…b…");
    }
}

/// Folders deleted without waiting: each is renamed into `<home>/.trash` (instant on the same drive)
/// and removed there by a thread of its own; one that cannot be renamed is removed by that thread
/// where it is. Deleting a clone or a cache took half a minute on an NTFS drive, the window frozen.
pub fn delete_later(home: &Path, paths: Vec<PathBuf>) {
    let trash = home.join(".trash");
    let _ = std::fs::create_dir_all(&trash);
    let moved: Vec<PathBuf> = paths
        .into_iter()
        .filter(|p| p.symlink_metadata().is_ok())
        .enumerate()
        .map(|(i, p)| {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let to = trash.join(format!("{name}-{}-{}-{i}", std::process::id(), now() as u64));
            if std::fs::rename(&p, &to).is_ok() { to } else { p }
        })
        .collect();
    std::thread::spawn(move || {
        for p in moved {
            let _ = if p.is_dir() && !p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
    });
}

/// What a delete left in `<home>/.trash` (Laurel closed before it was done): removed in the background.
pub fn empty_trash(home: &Path) {
    let left: Vec<PathBuf> = std::fs::read_dir(home.join(".trash")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    if !left.is_empty() {
        delete_later(home, left);
    }
}
