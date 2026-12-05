//! What to do when something is missing or a job fails: a job's output is read for the failures
//! people meet (a tool not installed, a Rust toolchain or target missing, no network, too little
//! memory …) and the message says what to run or click, for this PC's package manager.
use std::path::PathBuf;

/// Where programs installed per user live: a menu launch's PATH often lacks them (rustup's cargo
/// and what `cargo install` puts in ~/.cargo/bin).
pub fn user_bins() -> Vec<PathBuf> {
    let h = crate::util::home();
    vec![h.join(".cargo/bin"), h.join(".local/bin")]
}

/// PATH with the per-user program folders added (jobs run with it, so a menu launch finds cargo).
pub fn path() -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    for d in user_bins() {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

pub fn has(program: &str) -> bool {
    std::env::split_paths(&path()).any(|d| d.join(program).is_file())
}

/// This PC's package manager: (install command, which distro family).
fn manager() -> Option<(&'static str, &'static str)> {
    [("pacman", "sudo pacman -S --needed", "arch"), ("apt", "sudo apt install", "debian"), ("dnf", "sudo dnf install", "fedora"), ("zypper", "sudo zypper install", "suse")]
        .into_iter()
        .find(|(bin, _, _)| std::path::Path::new("/usr/bin").join(bin).is_file())
        .map(|(_, cmd, family)| (cmd, family))
}

/// The libraries Mesa (RADV) is built against, as pkg-config names with the versions it needs (the
/// list xmem's setup.sh checks). A runtime set up from an older setup.sh (a fork) did not check them:
/// its Mesa step stopped part way, in Mesa's own configure, with no word of what to install.
pub const MESA_LIBS: [(&str, &str); 15] = [
    ("libdrm", "libdrm >= 2.4.133"),
    ("libdrm_amdgpu", "libdrm_amdgpu >= 2.4.133"),
    ("xcb", "xcb"),
    ("xcb-randr", "xcb-randr"),
    ("x11-xcb", "x11-xcb"),
    ("xcb-dri3", "xcb-dri3 >= 1.13"),
    ("xcb-present", "xcb-present >= 1.13"),
    ("xcb-shm", "xcb-shm"),
    ("xcb-sync", "xcb-sync"),
    ("xshmfence", "xshmfence >= 1.1"),
    ("xcb-xfixes", "xcb-xfixes"),
    ("xrandr", "xrandr >= 1.3"),
    ("wayland-client", "wayland-client >= 1.18"),
    ("wayland-server", "wayland-server >= 1.18"),
    ("wayland-protocols", "wayland-protocols >= 1.49"),
];

/// Mesa's libraries not there (or too old), by name; none checked without pkg-config (it is
/// asked for on its own then).
pub fn mesa_libs_missing() -> Vec<String> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    // asked on every refresh: the answer is kept 10 minutes (15 pkg-config runs each time made
    // Laurel slow), and asked again sooner only by a restart
    static LAST: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
    if let Some((at, v)) = LAST.lock().unwrap().as_ref() {
        if at.elapsed() < Duration::from_secs(600) {
            return v.clone();
        }
    }
    let v = mesa_libs_check();
    *LAST.lock().unwrap() = Some((Instant::now(), v.clone()));
    v
}

fn mesa_libs_check() -> Vec<String> {
    if !has("pkg-config") {
        return vec![];
    }
    MESA_LIBS.iter().filter(|(_, spec)| !std::process::Command::new("pkg-config").args(["--exists", spec]).status().is_ok_and(|s| s.success())).map(|(n, _)| n.to_string()).collect()
}

/// The package that has a program (or one of Mesa's libraries), per distro family.
fn package(program: &str, family: &str) -> Option<&'static str> {
    // Microsoft's shader compiler: packaged by Arch; elsewhere its release from GitHub (install())
    if program == "dxc" {
        return (family == "arch").then_some("directx-shader-compiler");
    }
    let row: [&str; 4] = match program {
        "libdrm" | "libdrm_amdgpu" => ["libdrm", "libdrm-dev", "libdrm-devel", "libdrm-devel"],
        "xcb" => ["libxcb", "libxcb1-dev", "libxcb-devel", "libxcb-devel"],
        "xcb-randr" => ["libxcb", "libxcb-randr0-dev", "libxcb-devel", "libxcb-devel"],
        "xcb-dri3" => ["libxcb", "libxcb-dri3-dev", "libxcb-devel", "libxcb-devel"],
        "xcb-present" => ["libxcb", "libxcb-present-dev", "libxcb-devel", "libxcb-devel"],
        "xcb-shm" => ["libxcb", "libxcb-shm0-dev", "libxcb-devel", "libxcb-devel"],
        "xcb-sync" => ["libxcb", "libxcb-sync-dev", "libxcb-devel", "libxcb-devel"],
        "xcb-xfixes" => ["libxcb", "libxcb-xfixes0-dev", "libxcb-devel", "libxcb-devel"],
        "x11-xcb" => ["libx11", "libx11-xcb-dev", "libX11-devel", "libX11-devel"],
        "xshmfence" => ["libxshmfence", "libxshmfence-dev", "libxshmfence-devel", "libxshmfence-devel"],
        "xrandr" => ["libxrandr", "libxrandr-dev", "libXrandr-devel", "libXrandr-devel"],
        "wayland-client" | "wayland-server" => ["wayland", "libwayland-dev", "wayland-devel", "wayland-devel"],
        "wayland-protocols" => ["wayland-protocols", "wayland-protocols", "wayland-protocols-devel", "wayland-protocols-devel"],
        "cargo" | "rustup" | "rustc" => ["rustup", "rustup", "rustup", "rustup"],
        "lld-link" | "ld.lld" | "lld" => ["lld", "lld", "lld", "lld"],
        "clang" | "clang-cl" => ["clang", "clang", "clang", "clang"],
        "ninja" => ["ninja", "ninja-build", "ninja-build", "ninja"],
        "meson" => ["meson", "meson", "meson", "meson"],
        "glslangValidator" | "glslang" => ["glslang", "glslang-tools", "glslang", "glslang-devel"],
        "x86_64-w64-mingw32-gcc" | "x86_64-w64-mingw32-strip" => ["mingw-w64-gcc", "gcc-mingw-w64-x86-64", "mingw64-gcc", "mingw64-cross-gcc"],
        "flex" => ["flex", "flex", "flex", "flex"],
        "bison" => ["bison", "bison", "bison", "bison"],
        "python3" | "python" => ["python", "python3", "python3", "python3"],
        "git" => ["git", "git", "git", "git"],
        "curl" => ["curl", "curl", "curl", "curl"],
        "unzip" => ["unzip", "unzip", "unzip", "unzip"],
        "zenity" => ["zenity", "zenity", "zenity", "zenity"],
        "umu-run" => ["umu-launcher", "umu-launcher", "umu-launcher", "umu-launcher"],
        "wine" | "wineserver" => ["wine", "wine", "wine", "wine"],
        "gamescope" => ["gamescope", "gamescope", "gamescope", "gamescope"],
        "mangohud" => ["mangohud", "mangohud", "mangohud", "mangohud"],
        "make" => ["make", "make", "make", "make"],
        "mingw-w64-headers" => ["mingw-w64-headers", "mingw-w64-x86-64-dev", "mingw64-headers", "mingw64-headers"],
        "wl-copy" => ["wl-clipboard", "wl-clipboard", "wl-clipboard", "wl-clipboard"],
        "xclip" => ["xclip", "xclip", "xclip", "xclip"],
        "llvm-lib" | "llvm-ar" => ["llvm", "llvm", "llvm", "llvm"],
        "widl" => ["mingw-w64-tools", "mingw-w64-tools", "mingw64-tools", "mingw64-tools"],
        "systemd-run" => ["systemd", "systemd", "systemd", "systemd"],
        "unshare" => ["util-linux", "util-linux", "util-linux", "util-linux"],
        "xz" => ["xz", "xz-utils", "xz", "xz"],
        "patch" => ["patch", "patch", "patch", "patch"],
        "tar" => ["tar", "tar", "tar", "tar"],
        "pkg-config" => ["pkgconf", "pkg-config", "pkgconf", "pkg-config"],
        _ => return None,
    };
    let i = ["arch", "debian", "fedora", "suse"].iter().position(|f| *f == family)?;
    Some(row[i])
}

/// "X is not installed: run …" for a program, the way this PC installs it.
pub fn install(program: &str) -> String {
    match program {
        "cargo-xwin" | "xwin" => return "cargo-xwin is not installed. Run `cargo install --locked cargo-xwin` in a terminal (or press Install on the Build row), then build again.".into(),
        "cargo" | "rustc" | "rustup" => {
            let pkg = manager().map(|(cmd, f)| format!("`{cmd} {}`, then ", package("rustup", f).unwrap_or("rustup"))).unwrap_or_else(|| "rustup (https://rustup.rs), then ".into());
            return format!("Rust is not installed. Install it with {pkg}`rustup default stable` in a terminal, and start Laurel again.");
        }
        _ => {}
    }
    if program == "dxc" && manager().and_then(|(_, f)| package("dxc", f)).is_none() {
        return "dxc (Microsoft's DirectX shader compiler) is not installed. Get the Linux release from https://github.com/microsoft/DirectXShaderCompiler/releases, put its bin/dxc on your PATH, then try again.".into();
    }
    match manager().and_then(|(cmd, f)| package(program, f).map(|p| (cmd, p))) {
        Some((cmd, pkg)) => format!("{program} is not installed. Run `{cmd} {pkg}` in a terminal, then try again."),
        None => format!("{program} is not installed. Install it with your distribution's package manager, then try again."),
    }
}

/// The programs this build's way of running needs that are not installed: (required, optional).
/// Required: what building, setting up and running need; optional: what a setting you chose uses
/// (gamescope, MangoHud, folder pickers, umu-run).
pub fn missing(l: &crate::model::Laurel, b: &crate::model::Build) -> (Vec<String>, Vec<String>) {
    use crate::runtime::{self, Kind};
    // (an exe of one's own is built elsewhere: no Rust needed for it, only for a runtime that is)
    let mut need: Vec<String> = if b.kind == "exe" { vec![] } else { ["git", "curl", "unzip", "tar", "cargo", "cargo-xwin"].map(String::from).to_vec() };
    let mut want: Vec<String> = vec!["zenity".into()];
    // a build whose build script compiles HLSL with dxc (larp's replacement shaders), unless DXC names one
    if b.kind == "repo" && std::env::var_os("DXC").is_none_or(|d| d.is_empty()) {
        let src = l.source(b);
        if crate::util::read(src.join("apps").join(crate::model::app_name(&src)).join("build.rs")).contains("\"DXC\"") {
            need.push("dxc".into());
        }
    }
    match runtime::kind(l, b) {
        Kind::Xmem | Kind::Own => {
            // what the runtime's own setup.sh checks for (exact for any version or fork of it)
            need.extend(setup_tools(&runtime::root(l, b)));
            need.push("meson".into());
            // a runtime that builds its own Mesa needs its libraries (checked here for any setup.sh,
            // also an older one that does not check them itself)
            if crate::util::read(runtime::root(l, b).join("setup.sh")).contains("step_mesa") {
                need.push("pkg-config".into());
                need.extend(mesa_libs_missing().into_iter().map(|n| format!("lib:{n}")));
            }
            // there but too old for vkd3d-proton: counted as missing (an upgrade installs it),
            // unless the runtime's setup works around it (Laurel's mingw11 patch defines the one
            // constant they lack)
            let works_around = crate::util::read(runtime::root(l, b).join("setup.sh")).contains("PATHCCH_NONE");
            if mingw_headers_ok() == Some(false) && !works_around {
                need.push("mingw-w64-headers".into());
            }
            if crate::backend::run_conf(l).lines().any(|x| x.trim() == "USE_SYSTEM_WINE=1") || crate::backend::conf_value(&crate::backend::run_conf(l), "PROTON").is_none() {
                need.push("wine".into());
            }
        }
        Kind::Plain => want.push("umu-run".into()),
    }
    if b.display == "gamescope" {
        want.push("gamescope".into());
    }
    if b.hud {
        want.push("mangohud".into());
    }
    let absent = |mut v: Vec<String>| {
        v.dedup();
        let mut seen = vec![];
        // ("lib:" names are Mesa's libraries, found missing already)
        v.retain(|p| !seen.contains(p) && { seen.push(p.clone()); true } && (p == "mingw-w64-headers" || p.starts_with("lib:") || !has(p)));
        v
    };
    (absent(need), absent(want))
}

/// The tools a runtime's setup.sh checks for (its `for t in …; do command -v` list); xmem's list as
/// it was when the runtime has none.
pub fn setup_tools(root: &std::path::Path) -> Vec<String> {
    let text = crate::util::read(root.join("setup.sh"));
    let re = regex::Regex::new(r"for t in ([^;\n]+); do\s*\n\s*command -v").unwrap();
    match re.captures(&text) {
        Some(c) => c[1].split_whitespace().map(String::from).collect(),
        None => "git curl unzip tar xz python3 ninja glslangValidator clang-cl lld-link llvm-lib x86_64-w64-mingw32-gcc x86_64-w64-mingw32-strip widl cargo rustup make flex bison systemd-run unshare"
            .split_whitespace()
            .map(String::from)
            .collect(),
    }
}

/// Whether MinGW's headers are new enough for vkd3d-proton (it uses PATHCCH_NONE, which older
/// headers lack): one line compiled, as vkd3d-proton's build does. None without MinGW's compiler.
/// Checked again after a minute (an upgrade while Laurel runs is seen).
pub fn mingw_headers_ok() -> Option<bool> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    // (checked at, result); checked in the background (a compile): None until it is known
    static LAST: Mutex<Option<(Instant, Option<bool>)>> = Mutex::new(None);
    static CHECKING: Mutex<bool> = Mutex::new(false);
    let last = *LAST.lock().unwrap();
    let fresh = last.is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(600));
    if !fresh && !*CHECKING.lock().unwrap() {
        *CHECKING.lock().unwrap() = true;
        std::thread::spawn(|| {
            let v = has("x86_64-w64-mingw32-gcc").then(|| {
                let test = "#include <windows.h>\n#include <pathcch.h>\nint x = PATHCCH_NONE;\n";
                std::process::Command::new("bash")
                    .args(["-c", r#"printf "$1" | x86_64-w64-mingw32-gcc -x c -c - -o /dev/null"#, "laurel", test])
                    .env("PATH", path())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success())
            });
            *LAST.lock().unwrap() = Some((Instant::now(), v));
            *CHECKING.lock().unwrap() = false;
        });
    }
    last.and_then(|(_, v)| v)
}

/// One line that installs them all: the distribution's packages, then cargo-xwin (cargo's own).
pub fn install_all<S: AsRef<str>>(programs: &[S]) -> String {
    let mut pkgs: Vec<&str> = vec![];
    let mut after: Vec<String> = vec![];
    let fam = manager();
    for p in programs {
        match p.as_ref() {
            "cargo-xwin" => after.push("cargo install --locked cargo-xwin".into()),
            "cargo" => {
                if let Some((_, f)) = fam {
                    pkgs.push(package("rustup", f).unwrap_or("rustup"));
                }
                after.insert(0, "rustup default stable".into());
            }
            other => {
                if let Some(pkg) = fam.and_then(|(_, f)| package(other.trim_start_matches("lib:"), f)) {
                    if !pkgs.contains(&pkg) {
                        pkgs.push(pkg);
                    }
                }
            }
        }
    }
    let mut parts = vec![];
    if let (Some((cmd, _)), false) = (fam, pkgs.is_empty()) {
        parts.push(format!("{cmd} {}", pkgs.join(" ")));
    }
    parts.extend(after);
    parts.join(" && ")
}

/// What a failed job's output says to do, when it is one of the failures people meet.
pub fn explain(lines: &[String]) -> Option<String> {
    let text = lines.join("\n");
    let find = |re: &str| regex::Regex::new(re).unwrap().captures(&text).map(|c| c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default());
    // Mesa's configure (meson) missing a library: the runtime's setup did not check for it first
    if let Some(dep) = find(r#"(?:Dependency|Run-time dependency) "?([A-Za-z0-9_+.-]+)"?[^\n]*(?:not found|found: NO)"#) {
        let pkg = manager().and_then(|(cmd, f)| package(&dep, f).map(|p| format!(": run `{cmd} {p}`"))).unwrap_or_default();
        return Some(format!("Building the runtime's Mesa stopped: the library {dep} is not installed (its development package){pkg}, then Set up again. Status lists every library Mesa needs."));
    }
    // an old gamescope (Ubuntu's, Mint's) that does not know an option Laurel passed
    if let Some(opt) = find(r"gamescope: unrecognized option '([^']+)'") {
        return Some(format!("Your gamescope is too old for {opt}. Laurel leaves out the options it does not list, so this one was needed: update gamescope, or set Display to Borderless or Window."));
    }
    // vkd3d-proton with MinGW headers older than it needs
    if text.contains("PATHCCH_NONE") && text.contains("undeclared") {
        let how = match manager() {
            Some((_, "arch")) => "Run `sudo pacman -Syu mingw-w64-headers mingw-w64-crt mingw-w64-gcc`".to_string(),
            Some((cmd, f)) => format!("Upgrade them (`{cmd} {}`, from a newer release if yours has no newer one)", package("mingw-w64-headers", f).unwrap_or("mingw-w64-headers")),
            None => "Upgrade them".to_string(),
        };
        return Some(format!("Your MinGW-w64 headers are older than 12 (Ubuntu 24.04 and Mint 22 ship 11) and lack PATHCCH_NONE, which vkd3d-proton uses. Laurel's mingw11 patch for xmem works around it: check it is on (Builds → Patches), then Set up again. Or: {how}; or run builds without xmem (Settings → Runtime → Windows builds run on: Proton only)."));
    }
    // a runtime's setup.sh: "install first: clang-cl flex bison"
    if let Some(list) = find(r"install first: ([^\n]+)") {
        let tools: Vec<&str> = list.split_whitespace().collect();
        return Some(format!("Setting up needs programs that are not installed ({}). Run `{}` in a terminal (Copy in Status has it), then Set up again.", tools.join(", "), install_all(&tools)));
    }
    // cargo's own "no such command: `xwin`" (it then suggests `cargo search`)
    if let Some(sub) = find(r"no such command: `([\w-]+)`") {
        return Some(if sub == "xwin" { install("cargo-xwin") } else { format!("cargo-{sub} is not installed. Run `cargo install --locked cargo-{sub}` in a terminal, then try again.") });
    }
    if let Some(prog) = find(r"(?m)(?:^|: )([\w.+-]+): command not found") {
        return Some(install(&prog));
    }
    if let Some(prog) = find(r#"(?:linker|program|tool) `([\w.+-]+)` not found"#) {
        return Some(install(&prog));
    }
    if let Some(tc) = find(r"toolchain '([^']+)' is not installed") {
        let short = tc.trim_end_matches("-x86_64-unknown-linux-gnu");
        return Some(format!("The Rust toolchain this build needs is not installed. Run `rustup toolchain install {short}` in a terminal, then build again."));
    }
    if text.contains("target may not be installed") || text.contains("can't find crate for `core`") || text.contains("can't find crate for `std`") {
        return Some("Rust cannot build for Windows yet. Run `rustup target add x86_64-pc-windows-msvc` in a terminal, then build again.".into());
    }
    if text.contains("Could not resolve host") || text.contains("Temporary failure in name resolution") || text.contains("Network is unreachable") {
        return Some("No connection to the internet (or to GitHub). Check your network, then try again.".into());
    }
    if text.contains("Repository not found") || text.contains("repository '") && text.contains("' not found") {
        return Some("That repository does not exist or is private. Check the address (it should open in a browser), then add it again.".into());
    }
    if let Some(mib) = find(r"not enough free memory: (\d+) MiB available") {
        return Some(format!("Too little free memory ({mib} MiB). Close other programs (browsers, other games), then try again."));
    }
    if text.contains("no game: write GAME=") {
        return Some("No game folder is set. Press Choose game folder on the main page (or set it in Settings → General), then try again.".into());
    }
    if text.contains("name the compiler in DXC") {
        return Some(install("dxc"));
    }
    if text.contains("the runtime is not set up yet") || text.contains("no sdk: run") || text.contains("not built yet: run") && text.contains("setup.sh") {
        return Some("The runtime is not fully set up yet. On the main page, the Status panel (right) has a Runtime line (under Details when everything looked fine): press its Set up (or Set up again) button, then try again.".into());
    }
    if text.contains("is not the file expected") {
        return Some("A download came out damaged. Try again; if it keeps happening, the file on the server has changed.".into());
    }
    if text.contains("No space left on device") {
        return Some("The disk is full. Free some space (Clean up shows old logs and caches), then try again.".into());
    }
    if text.contains("could not compile") || text.contains("error[E") {
        return Some("The build's code does not compile as it is now (its authors may be in the middle of a change). Pull again later, or pick another build; Logs → Jobs has the details.".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(String::from).collect()
    }

    #[test]
    fn one_line_installs_all() {
        let line = install_all(&["ninja", "cargo-xwin", "flex", "lld-link"]);
        assert!(line.ends_with("cargo install --locked cargo-xwin"), "{line}");
        if manager().is_some() {
            assert!(line.contains("flex") && line.contains("lld"), "{line}");
        }
        assert_eq!(install_all::<&str>(&[]), "");
    }

    #[test]
    fn says_what_to_run() {
        let xwin = lines("error: no such command: `xwin`\n\n\tView all installed commands with `cargo --list`\n\tFind a package to install `xwin` with `cargo search cargo-xwin`");
        assert!(explain(&xwin).unwrap().contains("cargo install --locked cargo-xwin"));
        let missing = lines("laurel: line 1: ninja: command not found");
        assert!(explain(&missing).unwrap().starts_with("ninja is not installed"));
        let cargo = lines("laurel: line 1: cargo: command not found");
        assert!(explain(&cargo).unwrap().contains("rustup default stable"));
        let tc = lines("error: toolchain 'nightly-2026-11-01-x86_64-unknown-linux-gnu' is not installed");
        assert!(explain(&tc).unwrap().contains("rustup toolchain install nightly-2026-11-01`"));
        let target = lines("error[E0463]: can't find crate for `core`\n  = note: the `x86_64-pc-windows-msvc` target may not be installed");
        assert!(explain(&target).unwrap().contains("rustup target add x86_64-pc-windows-msvc"));
        let net = lines("fatal: unable to access 'https://github.com/x/y/': Could not resolve host: github.com");
        assert!(explain(&net).unwrap().starts_with("No connection"));
        let mem = lines("not enough free memory: 5000 MiB available");
        assert!(explain(&mem).unwrap().contains("5000 MiB"));
        assert_eq!(explain(&lines("something else went wrong")), None);
        let old = explain(&lines("../libs/vkd3d-common/platform.c:302:76: error: ‘PATHCCH_NONE’ undeclared (first use in this function)")).unwrap();
        assert!(old.starts_with("Your MinGW-w64 headers are older than 12"), "{old}");
        // checked in the background: known after a moment
        let mut known = mingw_headers_ok();
        for _ in 0..100 {
            if known.is_some() || !has("x86_64-w64-mingw32-gcc") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            known = mingw_headers_ok();
        }
        assert_eq!(known.is_some(), has("x86_64-w64-mingw32-gcc"));
        // Mesa's configure stopping on a library: named, with its package
        let said = explain(&["meson.build:2003:15: ERROR: Dependency \"libdrm_amdgpu\" not found, tried pkgconfig".to_string()]).unwrap();
        assert!(said.contains("libdrm_amdgpu"), "{said}");
        assert!(explain(&lines("gamescope: unrecognized option '--foo'")).unwrap().contains("too old for --foo"));
        let first = explain(&lines("install first: clang-cl flex bison")).unwrap();
        assert!(first.contains("clang-cl, flex, bison"), "{first}");
        if manager().is_some_and(|(_, f)| f == "arch") {
            assert!(first.contains("clang flex bison"), "{first}");
        }
    }
}
