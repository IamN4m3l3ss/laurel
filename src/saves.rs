//! Saves: what a data folder (VICTORY_DATA_DIR) holds, where else saves are, import with a backup
//! first, export, restore.
//!
//! <data>/<TITLE>/saves/<XUID>/<config>/<Container>~<hash>/v<N>/{manifest, 0, 1, ...}   the game's saves
//! <data>/<TITLE>/storage/settings/...                                                  its own settings
//! A manifest is length-prefixed (u32 LE) strings: container name, display name, blob names.
use crate::util;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub struct Container {
    pub name: String,
    pub version: u32,
    pub size: u64,
    pub modified: f64,
}

pub struct SaveSet {
    pub label: String,
    pub root: PathBuf,
    pub containers: Vec<Container>,
    pub has_settings: bool,
}

impl SaveSet {
    pub fn newest(&self) -> f64 {
        self.containers.iter().map(|c| c.modified).fold(0.0, f64::max)
    }
    pub fn story(&self) -> usize {
        self.containers.iter().filter(|c| c.name.starts_with("SARC")).count()
    }
}

pub fn friendly(name: &str) -> String {
    if let Some(n) = name.strip_prefix("SARC") {
        let n = n.trim_start_matches('0');
        return format!("Story save · slot {}", if n.is_empty() { "0" } else { n });
    }
    match name {
        "Player" => "Player profile".into(),
        "SettingsProfileSettings" => "Game settings profile".into(),
        _ => name.into(),
    }
}

fn manifest_name(path: &Path) -> Option<String> {
    let b = std::fs::read(path).ok()?;
    let n = u32::from_le_bytes(b.get(0..4)?.try_into().ok()?) as usize;
    Some(String::from_utf8_lossy(b.get(4..4 + n)?).into_owned())
}

pub fn containers(root: &Path, title: &str) -> Vec<Container> {
    let mut out = vec![];
    let base = root.join(title).join("saves");
    let level = |p: &Path| -> Vec<PathBuf> { std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect() };
    for user in level(&base) {
        for config in level(&user) {
            for cdir in level(&config) {
                if !cdir.file_name().is_some_and(|n| n.to_string_lossy().contains('~')) {
                    continue;
                }
                let mut versions: Vec<(u32, PathBuf)> = level(&cdir)
                    .into_iter()
                    .filter_map(|v| {
                        let n = v.file_name()?.to_string_lossy().strip_prefix('v')?.parse().ok()?;
                        v.join("manifest").exists().then_some((n, v))
                    })
                    .collect();
                versions.sort();
                let Some((number, vdir)) = versions.pop() else { continue };
                let name = manifest_name(&vdir.join("manifest"))
                    .unwrap_or_else(|| cdir.file_name().unwrap().to_string_lossy().split('~').next().unwrap_or("").to_string());
                let size = std::fs::read_dir(&vdir).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum();
                out.push(Container { name, version: number, size, modified: util::mtime(vdir.join("manifest")) });
            }
        }
    }
    out.sort_by(|a, b| (!a.name.starts_with("SARC"), &a.name).cmp(&(!b.name.starts_with("SARC"), &b.name)));
    out
}

pub fn save_set(label: &str, root: &Path, title: &str) -> SaveSet {
    SaveSet { label: label.into(), root: root.into(), containers: containers(root, title), has_settings: root.join(title).join("storage/settings").is_dir() }
}

/// Saves elsewhere: the given (label, data folder) pairs, and data folders in the trash.
pub fn find_sources(known: &[(String, PathBuf)], title: &str, exclude: &Path) -> Vec<SaveSet> {
    let mut out: Vec<SaveSet> = vec![];
    let mut seen: Vec<PathBuf> = vec![std::fs::canonicalize(exclude).unwrap_or_else(|_| exclude.into())];
    let mut add = |label: String, root: PathBuf, out: &mut Vec<SaveSet>| {
        let real = std::fs::canonicalize(&root).unwrap_or(root.clone());
        if seen.contains(&real) || !root.join(title).join("saves").is_dir() {
            return;
        }
        let s = save_set(&label, &root, title);
        if !s.containers.is_empty() {
            seen.push(real);
            out.push(s);
        }
    };
    for (label, root) in known {
        add(label.clone(), root.clone(), &mut out);
    }
    for trash in trash_folders() {
        let mut stack = vec![(trash.clone(), 0)];
        while let Some((d, depth)) = stack.pop() {
            if depth > 5 {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if !p.is_dir() {
                    continue;
                }
                if p.file_name().is_some_and(|n| n == title) && p.join("saves").is_dir() {
                    let root = p.parent().unwrap().to_path_buf();
                    let parent = root.parent().and_then(|r| r.strip_prefix(&trash).ok()).map(|r| r.display().to_string()).unwrap_or_default();
                    let rel = if parent.is_empty() { root.strip_prefix(&trash).map(|r| r.display().to_string()).unwrap_or_default() } else { parent };
                    add(format!("Trash · {rel}"), root, &mut out);
                } else if p.file_name().is_some_and(|n| !n.to_string_lossy().starts_with('.')) {
                    stack.push((p, depth + 1));
                }
            }
        }
    }
    out.sort_by(|a, b| b.newest().partial_cmp(&a.newest()).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// The trash: the home one and each mounted drive's (.Trash-<uid>/files).
fn trash_folders() -> Vec<PathBuf> {
    let uid = util::read("/proc/self/status").lines().find_map(|l| l.strip_prefix("Uid:")).and_then(|v| v.split_whitespace().next().map(String::from)).unwrap_or_default();
    let mut v = vec![util::home().join(".local/share/Trash/files")];
    for line in util::read("/proc/mounts").lines() {
        if let Some(mp) = line.split_whitespace().nth(1) {
            let t = PathBuf::from(mp.replace("\\040", " ")).join(format!(".Trash-{uid}/files"));
            if t.is_dir() {
                v.push(t);
            }
        }
    }
    v
}

/// The data folder at or around a folder someone picked.
pub fn locate(folder: &Path, title: &str) -> Option<PathBuf> {
    let cands = [folder.to_path_buf(), folder.join("state"), folder.join("data"), folder.join("local/data")];
    let mut ups = vec![];
    let mut p = folder;
    for _ in 0..3 {
        if let Some(q) = p.parent() {
            ups.push(q.to_path_buf());
            p = q;
        }
    }
    cands.into_iter().chain(ups).find(|c| c.join(title).join("saves").is_dir())
}

fn zip_dir(z: &mut zip::ZipWriter<std::fs::File>, root: &Path, dir: &Path) -> std::io::Result<()> {
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for e in std::fs::read_dir(dir)?.flatten() {
        let p = e.path();
        if p.is_dir() {
            zip_dir(z, root, &p)?;
        } else {
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            z.start_file(rel, opts).map_err(std::io::Error::other)?;
            let mut buf = vec![];
            std::fs::File::open(&p)?.read_to_end(&mut buf)?;
            z.write_all(&buf)?;
        }
    }
    Ok(())
}

/// Zips <root>/<TITLE>/saves and storage/settings into `folder`; None when there is nothing.
pub fn backup(root: &Path, title: &str, folder: &Path, reason: &str) -> std::io::Result<Option<PathBuf>> {
    let parts = [root.join(title).join("saves"), root.join(title).join("storage/settings")];
    if !parts.iter().any(|p| p.is_dir() && util::dir_size(p) > 0) {
        return Ok(None);
    }
    std::fs::create_dir_all(folder)?;
    let base = format!("{}-{reason}", util::stamp());
    let mut out = folder.join(format!("{base}.zip"));
    let mut n = 2;
    while out.exists() {
        out = folder.join(format!("{base}-{n}.zip"));
        n += 1;
    }
    let mut z = zip::ZipWriter::new(std::fs::File::create(&out)?);
    let opts = zip::write::SimpleFileOptions::default();
    z.start_file("LAUREL-SAVES", opts).map_err(std::io::Error::other)?;
    z.write_all(format!("title={title}\n").as_bytes())?;
    for p in parts.iter().filter(|p| p.is_dir()) {
        zip_dir(&mut z, root, p)?;
    }
    z.finish().map_err(std::io::Error::other)?;
    Ok(Some(out))
}

pub fn backups(folder: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "zip")).collect();
    v.sort();
    v.reverse();
    v
}

/// Replaces the destination's saves (and the game's settings) with the source's, after a backup.
pub fn import_set(src: &Path, dst: &Path, title: &str, settings: bool, backup_folder: &Path) -> std::io::Result<Option<PathBuf>> {
    // the saves in use as the source: deleting the destination's first would delete the source
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (rs, rd) = (real(&src.join(title)), real(&dst.join(title)));
    if rs.starts_with(&rd) || rd.starts_with(&rs) {
        return Err(std::io::Error::other("those are the saves in use already"));
    }
    let made = backup(dst, title, backup_folder, "before-import")?;
    let (s, d) = (src.join(title), dst.join(title));
    if s.join("saves").is_dir() {
        let _ = std::fs::remove_dir_all(d.join("saves"));
        util::copy_dir(&s.join("saves"), &d.join("saves"))?;
    }
    if settings && s.join("storage/settings").is_dir() {
        let _ = std::fs::remove_dir_all(d.join("storage/settings"));
        util::copy_dir(&s.join("storage/settings"), &d.join("storage/settings"))?;
    }
    Ok(made)
}

/// Restores an archive made by `backup` (paths <TITLE>/saves/..., <TITLE>/storage/settings/...).
pub fn import_archive(archive: &Path, dst: &Path, title: &str, backup_folder: &Path) -> std::io::Result<()> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(archive)?).map_err(std::io::Error::other)?;
    let names: Vec<String> = (0..z.len()).filter_map(|i| z.by_index(i).ok().map(|f| f.name().to_string())).filter(|n| n.starts_with(&format!("{title}/"))).collect();
    if names.is_empty() {
        return Err(std::io::Error::other(format!("no saves of title {title} in it")));
    }
    backup(dst, title, backup_folder, "before-restore")?;
    for part in ["saves", "storage/settings"] {
        if names.iter().any(|n| n.starts_with(&format!("{title}/{part}/"))) {
            let _ = std::fs::remove_dir_all(dst.join(title).join(part));
        }
    }
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(std::io::Error::other)?;
        let Some(rel) = f.enclosed_name() else { continue };
        if !rel.starts_with(title) || f.is_dir() {
            continue;
        }
        let target = dst.join(rel);
        if let Some(p) = target.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut buf = vec![];
        f.read_to_end(&mut buf)?;
        std::fs::write(target, buf)?;
    }
    Ok(())
}
