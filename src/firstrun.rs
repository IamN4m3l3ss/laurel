//! What every Laurel folder needs: its subfolders, the patches and HUD helper Laurel ships with
//! (each written once, so one you delete stays deleted), and the xmem runtime listed as a build.
use crate::model::{Build, Laurel};
use crate::util::read;

const PATCHES: &[(&str, &str)] = &[
    ("pipeline-book.patch", include_str!("../assets/patches/xmem/pipeline-book.patch")),
    ("start-warm.patch", include_str!("../assets/patches/xmem/start-warm.patch")),
    ("warm-all.patch", include_str!("../assets/patches/xmem/warm-all.patch")),
    ("mingw11.patch", include_str!("../assets/patches/xmem/mingw11.patch")),
];
const HUD: &str = include_str!("../assets/hud-stats.sh");

pub fn ensure(l: &mut Laurel) {
    let dir = l.home.join("patches/xmem");
    let shipped_file = dir.join(".shipped");
    let shipped = read(&shipped_file);
    let mut written = shipped.clone();
    for (name, text) in PATCHES {
        if !shipped.lines().any(|n| n == *name) {
            let _ = std::fs::write(dir.join(name), text);
            written.push_str(&format!("{name}\n"));
        }
    }
    if written != shipped {
        let _ = std::fs::write(&shipped_file, written);
    }
    let hud = l.home.join("hud-stats.sh");
    if read(&hud) != HUD {
        let _ = std::fs::write(&hud, HUD);
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&hud, std::fs::Permissions::from_mode(0o755));
    }
    shared_saves(l);
    if !l.cfg.builds.iter().any(|b| b.kind == "xmem") {
        l.cfg.builds.insert(0, Build { id: "xmem".into(), name: "xmem".into(), kind: "xmem".into(), ..Default::default() });
    }
    if l.cfg.current.is_empty() {
        l.cfg.current = l.cfg.builds[0].id.clone();
    }
}

/// Saves used to be kept per build (saves/<build>/<TITLE>): they move into the one shared folder.
/// The current build's go first; a second set is zipped into backups/ rather than mixed in.
fn shared_saves(l: &Laurel) {
    let saves = l.home.join("saves");
    let is_title = |n: &str| n.len() == 8 && n.chars().all(|c| c.is_ascii_hexdigit());
    let mut olds: Vec<std::path::PathBuf> = std::fs::read_dir(&saves)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && !p.file_name().is_some_and(|n| is_title(&n.to_string_lossy())))
        .collect();
    olds.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy() != l.cfg.current).unwrap_or(true));
    for old in olds {
        let titles: Vec<std::path::PathBuf> = std::fs::read_dir(&old).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        for t in titles {
            let name = t.file_name().unwrap().to_owned();
            let target = saves.join(&name);
            if !target.exists() {
                let _ = std::fs::rename(&t, &target);
            } else {
                let build = old.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let _ = crate::saves::backup(&old, &name.to_string_lossy(), &l.home.join("backups"), &format!("{build}-own-saves"));
                let _ = std::fs::remove_dir_all(&t);
            }
        }
        let _ = std::fs::remove_dir(&old);
    }
    // backups/<build>/*.zip → backups/
    for dir in std::fs::read_dir(l.home.join("backups")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        for z in std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()) {
            let _ = std::fs::rename(&z, l.home.join("backups").join(z.file_name().unwrap()));
        }
        let _ = std::fs::remove_dir(&dir);
    }
}
