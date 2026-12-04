//! What stands between a build and Play, in order. The main button names the first step left
//! ("Set up runtime", step 3 of 4) and does only that step: a 600 MB download or a long build
//! starts only when the button says so. "Prepare everything" in Status still does them all.
//!
//! The count stays the same while steps get done (a step can change its label, never vanish), so
//! "step 3 of 4" goes on to "step 4 of 4". The same steps for both ways of running: xmem's runtime
//! (AMD) and Proton (NVIDIA, or AMD without xmem).

/// What is there, read by `facts` in main.rs (the same tests play() makes before starting).
#[derive(Default, Clone, Debug)]
pub struct Facts {
    /// Runs on Proton (no xmem runtime): NVIDIA, or AMD set so.
    pub proton_way: bool,
    pub nvidia: bool,
    /// System packages that setup or building fails without (advice::missing's first list), when
    /// they are still needed (the runtime not set up, or the build not built).
    pub packages_missing: bool,
    pub game: bool,
    /// NVIDIA: the selected build is one that runs there.
    pub nvidia_build: bool,
    pub proton: bool,
    pub compiler: bool,
    /// xmem's runtime: downloaded (its run.sh there) and set up (its driver and prefix made).
    pub runtime_got: bool,
    pub runtime_ready: bool,
    /// An exe of the player's own (Laurel only runs it).
    pub own_exe: bool,
    pub cargo: bool,
    pub xwin: bool,
    pub exe: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// What the button sends: a Status key (main.rs on_fix), or "open:<sheet>".
    pub key: &'static str,
    pub label: &'static str,
    /// One line under the button: what the step is, and what it costs.
    pub hint: &'static str,
    pub done: bool,
}

pub fn plan(f: &Facts) -> Vec<Step> {
    let step = |key, label, hint, done| Step { key, label, hint, done };
    let mut v = vec![
        step("copydeps", "Copy install command", "Some system packages are missing: paste the command in a terminal", !f.packages_missing),
        step("game", "Choose game folder", "The folder of your game dump", f.game),
    ];
    // in Status's order: Proton, the compiler, then the build
    if f.proton_way {
        v.push(step("ge", "Get Proton", "GE-Proton (about 600 MB), into Steam's compatibility tools", f.proton));
        v.push(step("dxc", "Get shader compiler", "Microsoft's DirectX shader compiler: a small download", f.compiler));
        if f.nvidia {
            v.push(step("nvbuild", "Get NVIDIA build", "A build that runs on NVIDIA cards: downloaded, then built", f.nvidia_build));
        }
    } else {
        v.push(if f.runtime_got {
            step("runtime", "Set up runtime", "Builds the graphics driver and makes the Wine prefix: takes a while", f.runtime_ready)
        } else {
            step("runtime", "Get runtime", "xmem: Wine, the graphics driver and their patches, from GitHub", false)
        });
    }
    v.push(match () {
        _ if f.exe => step("build", "Build", "", true),
        _ if f.own_exe => step("open:builds", "Find your exe", "It is not where it was: choose it again under Builds", false),
        _ if !f.cargo => step("copydeps", "Copy install command", "Building needs Rust (cargo): paste the command in a terminal", false),
        _ if !f.xwin => step("xwin", "Install cargo-xwin", "Builds for Windows: runs cargo install cargo-xwin", false),
        _ => step("build", "Build", "Compiles this build: a few minutes", false),
    });
    v
}

/// The first step left, with its number (from 1) and the count: None when Play can start.
pub fn next(steps: &[Step]) -> Option<(usize, usize, &Step)> {
    steps.iter().position(|s| !s.done).map(|i| (i + 1, steps.len(), &steps[i]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amd() -> Facts {
        Facts { cargo: true, xwin: true, ..Default::default() }
    }

    /// AMD on xmem, from nothing to Play: each step in turn, the count staying 4.
    #[test]
    fn amd_runtime_in_order() {
        let mut f = amd();
        let at = |f: &Facts| next(&plan(f)).map(|(n, of, s)| (n, of, s.label));
        assert_eq!(at(&f), Some((2, 4, "Choose game folder")));
        f.game = true;
        assert_eq!(at(&f), Some((3, 4, "Get runtime")));
        f.runtime_got = true;
        assert_eq!(at(&f), Some((3, 4, "Set up runtime")));
        f.runtime_ready = true;
        assert_eq!(at(&f), Some((4, 4, "Build")));
        f.exe = true;
        assert_eq!(at(&f), None);
    }

    /// NVIDIA: Proton words only (no runtime, no xmem), and a build of its own.
    #[test]
    fn nvidia_steps_name_proton() {
        let f = Facts { proton_way: true, nvidia: true, game: true, ..amd() };
        let steps = plan(&f);
        let labels: Vec<&str> = steps.iter().map(|s| s.label).collect();
        assert_eq!(labels, ["Copy install command", "Choose game folder", "Get Proton", "Get shader compiler", "Get NVIDIA build", "Build"]);
        assert!(steps.iter().all(|s| !(s.label.to_lowercase() + s.hint).contains("runtime") && !s.hint.contains("xmem")));
        assert_eq!(next(&steps).map(|(n, of, s)| (n, of, s.key)), Some((3, 6, "ge")));
    }

    /// AMD without xmem runs on Proton too, without the NVIDIA build step.
    #[test]
    fn amd_on_proton() {
        let f = Facts { proton_way: true, game: true, proton: true, ..amd() };
        let steps = plan(&f);
        assert_eq!(steps.len(), 5);
        assert_eq!(next(&steps).map(|(_, _, s)| s.key), Some("dxc"));
    }

    /// What building needs comes before Build, in the same place (the count does not change).
    #[test]
    fn build_tools_first() {
        let base = Facts { game: true, runtime_got: true, runtime_ready: true, ..Default::default() };
        let key = |f: &Facts| next(&plan(f)).map(|(n, of, s)| (n, of, s.key));
        assert_eq!(key(&base), Some((4, 4, "copydeps")));
        assert_eq!(key(&Facts { cargo: true, ..base.clone() }), Some((4, 4, "xwin")));
        assert_eq!(key(&Facts { own_exe: true, ..base.clone() }), Some((4, 4, "open:builds")));
        // built already: no tools asked for
        assert_eq!(key(&Facts { exe: true, ..base }), None);
    }

    #[test]
    fn packages_first() {
        let f = Facts { packages_missing: true, ..amd() };
        assert_eq!(next(&plan(&f)).map(|(n, _, s)| (n, s.key)), Some((1, "copydeps")));
    }
}
