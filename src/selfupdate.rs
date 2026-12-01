//! Laurel keeping itself up to date, the way it was installed:
//! - as an AppImage ($APPIMAGE): the newest GitHub release's AppImage replaces this one;
//! - from a git checkout (the binary is its target/release/laurel): pull, then build again.
//! Either way the new version is used after a restart, which the person chooses.
use crate::backend::Cmd;
use std::path::PathBuf;
use std::process::Command;

pub const REPO: &str = "IamN4m3l3ss/laurel";
const ASSET: &str = "Laurel-x86_64.AppImage";

pub enum Install {
    AppImage(PathBuf),
    Source(PathBuf),
    Unknown,
}

pub fn install() -> Install {
    if let Some(p) = std::env::var_os("APPIMAGE") {
        return Install::AppImage(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok().and_then(|p| std::fs::canonicalize(p).ok());
    // <checkout>/target/release/laurel
    if let Some(root) = exe.as_ref().and_then(|e| e.parent()?.parent()?.parent().map(PathBuf::from)) {
        if root.join(".git").exists() && crate::util::read(root.join("Cargo.toml")).contains("name = \"laurel\"") {
            return Install::Source(root);
        }
    }
    Install::Unknown
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn newer(tag: &str, than: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.trim_start_matches('v').split('.').map(|x| x.parse().unwrap_or(0)).collect() };
    parse(tag) > parse(than)
}

/// What there is to update to: (label for people, what to fetch). Blocking (network).
pub fn check() -> Option<(String, String)> {
    match install() {
        Install::AppImage(_) => {
            let out = Command::new("curl").args(["-fsSL", "-H", "Accept: application/vnd.github+json"]).arg(format!("https://api.github.com/repos/{REPO}/releases/latest")).output().ok()?;
            let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
            let tag = v["tag_name"].as_str()?.to_string();
            if !newer(&tag, current()) {
                return None;
            }
            let url = v["assets"].as_array()?.iter().find(|a| a["name"] == ASSET)?["browser_download_url"].as_str()?.to_string();
            Some((format!("Laurel {} is out", tag.trim_start_matches('v')), url))
        }
        Install::Source(root) => {
            let git = |args: &[&str]| Command::new("git").arg("-C").arg(&root).args(args).output().ok();
            if !git(&["fetch", "-q"])?.status.success() {
                return None;
            }
            let n: usize = String::from_utf8_lossy(&git(&["rev-list", "--count", "HEAD..@{u}"])?.stdout).trim().parse().unwrap_or(0);
            (n > 0).then(|| (format!("Laurel: {n} new commit{} on GitHub", if n == 1 { "" } else { "s" }), String::new()))
        }
        Install::Unknown => None,
    }
}

/// The job that fetches the new version (it is used after a restart).
pub fn command(url: &str) -> Option<Cmd> {
    match install() {
        Install::AppImage(path) => Some(Cmd {
            argv: vec![
                "bash".into(),
                "-c".into(),
                r#"set -e; echo "fetching the new Laurel"; curl -fL --progress-bar -o "$1.new" "$2"; if [ "$(head -c 4 "$1.new" | od -An -c | tr -d ' ')" != '177ELF' ]; then rm -f "$1.new"; echo "the download is not an AppImage: Laurel was not changed"; exit 1; fi; chmod 755 "$1.new"; mv -f "$1.new" "$1"; echo "Laurel updated""#.into(),
                "laurel".into(),
                path.display().to_string(),
                url.into(),
            ],
            env: vec![],
            cwd: path.parent().map(PathBuf::from).unwrap_or_else(crate::util::home),
        }),
        Install::Source(root) => Some(Cmd {
            argv: vec![
                "bash".into(),
                "-c".into(),
                r#"set -e; if ! git diff --quiet; then echo "local changes: not updating Laurel"; exit 1; fi; echo "fetching the new Laurel"; git pull -q --ff-only; cargo build --release"#.into(),
            ],
            env: vec![],
            cwd: root,
        }),
        Install::Unknown => None,
    }
}

/// Starts the (new) Laurel and leaves.
pub fn restart() {
    let path = match install() {
        Install::AppImage(p) => p,
        _ => std::env::current_exe().unwrap_or_default(),
    };
    use std::os::unix::process::CommandExt;
    let _ = Command::new(path).process_group(0).spawn();
    let _ = slint::quit_event_loop();
}
