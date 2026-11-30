//! What every Laurel folder needs: its subfolders, the patches and HUD helper Laurel ships with
//! (each written once, so one you delete stays deleted), and the xmem runtime listed as a build.
use crate::model::{Build, Laurel};
use crate::util::read;

const PATCHES: &[(&str, &str)] = &[
    ("pipeline-book.patch", include_str!("../assets/patches/xmem/pipeline-book.patch")),
    ("start-warm.patch", include_str!("../assets/patches/xmem/start-warm.patch")),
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
    if !l.cfg.builds.iter().any(|b| b.kind == "xmem") {
        l.cfg.builds.insert(0, Build { id: "xmem".into(), name: "xmem".into(), kind: "xmem".into(), ..Default::default() });
    }
    if l.cfg.current.is_empty() {
        l.cfg.current = l.cfg.builds[0].id.clone();
    }
}
