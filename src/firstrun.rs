//! What every Laurel folder needs: its subfolders, the patches and HUD helper Laurel ships with
//! (each written once, so one you delete stays deleted), and the xmem runtime listed as a build.
use crate::model::{Build, Laurel};
use crate::util::read;

const PATCHES: &[(&str, &str)] = &[
    ("pipeline-book.patch", include_str!("../assets/patches/xmem/pipeline-book.patch")),
    ("start-warm.patch", include_str!("../assets/patches/xmem/start-warm.patch")),
    ("warm-all.patch", include_str!("../assets/patches/xmem/warm-all.patch")),
    ("mingw11.patch", include_str!("../assets/patches/xmem/mingw11.patch")),
    ("fsr3.patch", include_str!("../assets/patches/xmem/fsr3.patch")),
    // faces in cutscenes: dxil-spirv's typed-buffer reads across a workgroup barrier (larp's Linux work)
    ("typed-uav-faces.patch", include_str!("../assets/patches/xmem/typed-uav-faces.patch")),
];

/// Laurel's patches for larp (a renamed fork of VIctory's), for every build of it where they apply.
const LARP_PATCHES: &[(&str, &str)] = &[
    // its allocations off Wine's process heap, which only grew (a run killed at 21 GB)
    ("mimalloc.patch", include_str!("../assets/patches/larp/mimalloc.patch")),
];

/// The fsr3 patch on where the GPU has no FSR 4 (RDNA 2, other vendors), off on RDNA 3 and 4 where
/// FSR 4 is used. Set for each runtime and fork that has it, again only when the GPU found changes:
/// a switch made by hand in Builds → Patches stays.
pub fn fsr3_by_gpu(l: &mut Laurel, gpu: u8) {
    let mut targets = vec!["xmem".to_string()];
    targets.extend(l.cfg.builds.iter().filter(|b| b.kind == "repo").map(|b| b.id.clone()));
    for t in targets {
        let dir = l.home.join("patches").join(&t);
        let mark = dir.join(".fsr3-gpu");
        if !dir.join("fsr3.patch").exists() || read(&mark).trim() == gpu.to_string() {
            continue;
        }
        let key = format!("{t}/fsr3.patch");
        l.cfg.patches_off.retain(|x| x != &key);
        if gpu == 4 {
            l.cfg.patches_off.push(key);
        }
        let _ = std::fs::write(&mark, gpu.to_string());
    }
}
/// Patches shipped before in another form: a copy still as shipped then (not edited since) is
/// replaced by today's (xmem moved on under it).
const REPLACED: &[(&str, &str)] = &[("fsr3.patch", include_str!("../assets/patches/old/fsr3-0.11.19.patch"))];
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
    for (name, old) in REPLACED {
        let p = dir.join(name);
        if read(&p) == *old {
            if let Some((_, text)) = PATCHES.iter().find(|(n, _)| n == name) {
                let _ = std::fs::write(&p, text);
            }
        }
    }
    // xmem took "Make pipelines first" in itself (VICTORY_WARM): Laurel's patch for it goes
    if read(l.xmem().join("apps/victory/src/run.rs")).contains("VICTORY_WARM\")") {
        let _ = std::fs::remove_file(dir.join("start-warm.patch"));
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
                // its own saves go only once they are in a backup
                if crate::saves::backup(&old, &name.to_string_lossy(), &l.home.join("backups"), &format!("{build}-own-saves")).is_ok() {
                    let _ = std::fs::remove_dir_all(&t);
                }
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

/// Laurel's xmem patches for xmem's forks too (builds with a runtime of their own): the fork's code
/// is xmem's with changes, so they usually apply (pipeline recording made optional, warm on a cache
/// without a used list, …). Each one that applies is added to the build's patches once (one
/// deleted stays deleted); one that does not apply yet is tried again at the next start.
pub fn ship_to_forks(l: &Laurel) {
    for b in l.cfg.builds.iter().filter(|b| b.kind == "repo") {
        let src = l.source(b);
        if !src.join(".git").exists() {
            continue;
        }
        // xmem's patches for a fork with xmem's runtime in it; larp's for larp
        let mut offered: Vec<(&str, &str)> = vec![];
        if crate::runtime::has_own(&src) {
            offered.extend(PATCHES);
        }
        if crate::model::app_name(&src) == "larp" {
            offered.extend(LARP_PATCHES);
        }
        if offered.is_empty() {
            continue;
        }
        let dir = l.home.join("patches").join(&b.id);
        let shipped_file = dir.join(".shipped");
        let shipped = read(&shipped_file);
        let mut written = shipped.clone();
        for (name, text) in offered {
            let git = |args: &[&str], patch: &std::path::Path| std::process::Command::new("git").arg("-C").arg(&src).args(args).arg(patch).output().is_ok_and(|o| o.status.success());
            if shipped.lines().any(|n| n == name) {
                // one shipped before that the fork's updates left behind (it applies neither way):
                // this Laurel's text in its place, where that applies
                let had = dir.join(name);
                let kept = std::fs::read_to_string(&had).ok();
                if kept.is_none_or(|k| k == text) || git(&["apply", "--check"], &had) || git(&["apply", "--check", "-R"], &had) {
                    continue;
                }
                let tmp = dir.join(format!(".{name}.check"));
                let _ = std::fs::write(&tmp, text);
                if git(&["apply", "--check"], &tmp) || git(&["apply", "--check", "-R"], &tmp) {
                    let _ = std::fs::write(&had, text);
                }
                let _ = std::fs::remove_file(&tmp);
                continue;
            }
            let _ = std::fs::create_dir_all(&dir);
            let tmp = dir.join(format!(".{name}.check"));
            let _ = std::fs::write(&tmp, text);
            let git = |args: &[&str]| git(args, &tmp);
            if git(&["apply", "--check"]) {
                let _ = std::fs::write(dir.join(name), text);
                written.push_str(&format!("{name}\n"));
            } else if git(&["apply", "--check", "-R"]) {
                // in the fork already
                written.push_str(&format!("{name}\n"));
            }
            let _ = std::fs::remove_file(&tmp);
        }
        if written != shipped {
            let _ = std::fs::write(&shipped_file, written);
        }
    }
}

/// Repos on a drive that keeps no Unix permissions (NTFS, exFAT, FAT: every file shows as
/// executable there): git is told to leave permissions out, or every file counts as changed
/// (an update then stops at "local changes", and patches look like they touch everything).
pub fn git_file_modes(l: &Laurel) {
    let mut repos = vec![l.xmem()];
    repos.extend(l.cfg.builds.iter().filter(|b| b.kind == "repo").map(|b| l.source(b)));
    // and the runtimes' sources (Mesa, vkd3d-proton, Wine under deps/): setup.sh keeps them only
    // while they hold nothing but its patch, and every file "changed" read as edits of someone's
    let deps: Vec<std::path::PathBuf> = repos
        .iter()
        .flat_map(|r| std::fs::read_dir(r.join("deps")).into_iter().flatten().flatten().map(|e| e.path()))
        .collect();
    repos.extend(deps);
    for r in repos.into_iter().filter(|r| r.join(".git").exists()) {
        // set once already (read from its config, no git started: on NTFS each git call is slow,
        // and this ran over every submodule at every start)
        if read(r.join(".git/config")).lines().any(|l| l.trim().replace([' ', '\t'], "").to_lowercase() == "filemode=false") {
            continue;
        }
        // findmnt names the filesystem (stat says only "fuse" for ntfs-3g's fuseblk)
        let fs = std::process::Command::new("findmnt").args(["-no", "FSTYPE", "--target"]).arg(&r).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        if ["fuseblk", "ntfs", "ntfs3", "exfat", "vfat", "msdos"].contains(&fs.as_str()) {
            let _ = std::process::Command::new("git").arg("-C").arg(&r).args(["config", "core.fileMode", "false"]).status();
            // its submodules each have their own (vkd3d-proton's dxil-spirv, SPIRV-Tools, …)
            let _ = std::process::Command::new("git").arg("-C").arg(&r).args(["submodule", "-q", "foreach", "--recursive", "git config core.fileMode false"]).status();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// larp's allocator patch: release builds only (a diagnostics build has its own counting one),
    /// with its dependency locked.
    #[test]
    fn larp_allocator_patch_is_whole() {
        let (_, text) = LARP_PATCHES.iter().find(|(n, _)| *n == "mimalloc.patch").unwrap();
        assert!(text.contains("+#[cfg(not(feature = \"diagnostics\"))]\n+#[global_allocator]"));
        assert!(text.contains("+++ b/Cargo.lock") && text.contains("+name = \"mimalloc\"") && text.contains("+++ b/apps/larp/Cargo.toml"));
        // the lockfile's new packages go before the next one by its name, not after a neighbour's
        // version and checksum (those change with each of larp's dependency updates)
        assert!(text.contains("+\n [[package]]\n name = \"log\"\n") && text.contains("+\n [[package]]\n name = \"nu-ansi-term\"\n"));
    }

    /// The faces fix changes xmem's two vkd3d patch files (vkd3d is rebuilt by Set up again), and
    /// keeps xmem's own changes in them.
    #[test]
    fn faces_patch_is_whole() {
        let (_, text) = PATCHES.iter().find(|(n, _)| *n == "typed-uav-faces.patch").unwrap();
        assert!(text.contains("+++ b/patches/vkd3d.dxil-spirv.patch") && text.contains("+++ b/patches/vkd3d.patch"));
        assert!(text.contains("++\t\t\t     annotation->resource_kind == DXIL::ResourceKind::TypedBuffer))"));
        assert!(text.contains("0x54425546u"));
        assert!(!text.lines().any(|l| l.starts_with("index ") && l.ends_with("100755")), "xmem has them as 644");
    }

    /// fsr3 is switched by the GPU found, once per GPU: a hand switch stays until the GPU changes.
    #[test]
    fn fsr3_patch_follows_the_gpu() {
        let home = std::env::temp_dir().join(format!("laurel-fsr3-{}", std::process::id()));
        std::fs::create_dir_all(home.join("patches/xmem")).unwrap();
        std::fs::write(home.join("patches/xmem/fsr3.patch"), "x").unwrap();
        let mut l = Laurel { home: home.clone(), cfg: Default::default() };
        let off = |l: &Laurel| l.cfg.patches_off.contains(&"xmem/fsr3.patch".to_string());
        fsr3_by_gpu(&mut l, 4);
        assert!(off(&l));
        // turned on by hand: stays on with the same GPU
        l.cfg.patches_off.clear();
        fsr3_by_gpu(&mut l, 4);
        assert!(!off(&l));
        // an RDNA 3 card now: on; RDNA 4 again: off
        l.cfg.patches_off.push("xmem/fsr3.patch".into());
        fsr3_by_gpu(&mut l, 3);
        assert!(!off(&l));
        fsr3_by_gpu(&mut l, 4);
        assert!(off(&l));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A repo (and a runtime source under deps/) on an NTFS drive (LAUREL_NTFS_TEST=a folder on
    /// one): git told to leave permissions out.
    #[test]
    fn git_leaves_permissions_out_on_ntfs() {
        let Some(ntfs) = std::env::var_os("LAUREL_NTFS_TEST").map(std::path::PathBuf::from) else { return };
        let x = ntfs.join(format!("laurel-modes-test-{}", std::process::id()));
        let git = |d: &std::path::Path, args: &[&str]| std::process::Command::new("git").arg("-C").arg(d).args(args).output().unwrap();
        std::fs::create_dir_all(x.join("deps/mesa")).unwrap();
        git(&x, &["init", "-q"]);
        git(&x.join("deps/mesa"), &["init", "-q"]);
        git(&x, &["config", "core.fileMode", "true"]);
        git(&x.join("deps/mesa"), &["config", "core.fileMode", "true"]);
        let mut l = Laurel { home: ntfs.clone(), cfg: Default::default() };
        l.cfg.xmem_dir = x.display().to_string();
        git_file_modes(&l);
        for d in [x.clone(), x.join("deps/mesa")] {
            assert_eq!(String::from_utf8_lossy(&git(&d, &["config", "core.fileMode"]).stdout).trim(), "false", "{}", d.display());
        }
        let _ = std::fs::remove_dir_all(&x);
    }

    /// On this PC's xmem fork (LAUREL_FORK_TEST=its repo): Laurel's xmem patches that apply to it are
    /// shipped to its patch folder (in a Laurel folder of the test's; the fork is only read).
    #[test]
    fn ships_xmem_patches_to_a_fork() {
        let Some(fork) = std::env::var_os("LAUREL_FORK_TEST").map(std::path::PathBuf::from) else { return };
        let home = std::env::temp_dir().join(format!("laurel-fork-test-{}", std::process::id()));
        let mut l = Laurel { home: home.clone(), cfg: Default::default() };
        l.cfg.builds.push(Build { id: "fork".into(), name: "fork".into(), kind: "repo".into(), source: fork.display().to_string(), ..Default::default() });
        ship_to_forks(&l);
        let shipped: Vec<String> = std::fs::read_dir(home.join("patches/fork")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".patch")).collect();
        eprintln!("shipped: {shipped:?}");
        assert!(shipped.contains(&"pipeline-book.patch".to_string()));
        let _ = std::fs::remove_dir_all(&home);
    }
}
