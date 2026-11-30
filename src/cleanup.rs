//! Leftovers Laurel can remove: old logs and backups, crash dumps, what removed builds left behind,
//! and things earlier setups left outside the Laurel folder. Each is listed with its size; nothing is
//! removed unless asked.
use crate::model::Laurel;
use crate::util;
use std::path::PathBuf;

#[derive(Clone)]
pub struct Leftover {
    pub label: String,
    pub detail: String,
    pub paths: Vec<PathBuf>,
    pub size: u64,
}

fn files(dir: &PathBuf, pred: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.file_name().is_some_and(|n| pred(&n.to_string_lossy())))
        .collect();
    v.sort();
    v
}

fn size_of(paths: &[PathBuf]) -> u64 {
    paths.iter().map(|p| if p.is_dir() { util::dir_size(p) } else { std::fs::metadata(p).map(|m| m.len()).unwrap_or(0) }).sum()
}

fn push(out: &mut Vec<Leftover>, label: &str, detail: String, paths: Vec<PathBuf>) {
    let paths: Vec<PathBuf> = paths.into_iter().filter(|p| p.exists() || p.symlink_metadata().is_ok()).collect();
    if paths.is_empty() {
        return;
    }
    let size = size_of(&paths);
    out.push(Leftover { label: label.into(), detail, paths, size });
}

/// Keeps the newest `keep` of a sorted list (names start with a date).
fn older(mut v: Vec<PathBuf>, keep: usize) -> Vec<PathBuf> {
    v.reverse();
    v.into_iter().skip(keep).collect()
}

pub fn find(l: &Laurel) -> Vec<Leftover> {
    let mut out = vec![];
    let ids: Vec<String> = l.cfg.builds.iter().map(|b| b.id.clone()).collect();
    let title = crate::model::game_info(&l.game()).2;
    for b in &l.cfg.builds {
        let logs = older(files(&l.logs(b), |n| n.starts_with("run-") && n.ends_with(".log")), 10);
        push(&mut out, &format!("{}: old session logs", b.name), format!("{} logs older than the newest 10", logs.len()), logs);
        let bks = older(files(&l.backups(b), |n| n.ends_with(".zip")), 10);
        push(&mut out, &format!("{}: old save backups", b.name), format!("{} backups older than the newest 10", bks.len()), bks);
        let temp = l.saves(b).join(&title).join("temp");
        let dumps = files(&temp, |n| n.ends_with(".dmp") || n.ends_with(".crash.log"));
        push(&mut out, &format!("{}: crash dumps", b.name), format!("{} files the game wrote when it crashed", dumps.len()), dumps);
    }
    for (dir, what) in [("cache", "caches"), ("builds", "logs and state"), ("saves", "saves")] {
        let gone: Vec<PathBuf> = std::fs::read_dir(l.home.join(dir))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| !ids.contains(&e.file_name().to_string_lossy().to_string()))
            .map(|e| e.path())
            .collect();
        let names: Vec<String> = gone.iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).collect();
        if what == "saves" {
            // saves of a removed build are kept unless asked separately: listed, named plainly
            push(&mut out, "Saves of builds no longer listed", format!("{} (back them up first if you want them)", names.join(", ")), gone);
        } else {
            push(&mut out, &format!("{what} of builds no longer listed"), names.join(", "), gone);
        }
    }
    let x = l.xmem();
    let runs = older(files(&x.join("local/run"), |n| n.ends_with(".log")), 5);
    push(&mut out, "xmem: old run.sh logs", format!("{} logs in local/run older than the newest 5", runs.len()), runs);

    out.retain(|o| o.size > 0 || o.paths.iter().any(|p| p.is_file()));
    out
}

pub fn remove(item: &Leftover) -> std::io::Result<()> {
    for p in &item.paths {
        let meta = p.symlink_metadata()?;
        if meta.is_dir() {
            std::fs::remove_dir_all(p)?;
        } else {
            std::fs::remove_file(p)?;
        }
    }
    Ok(())
}
