//! Jobs (setup, update, clone, build, shaders, warm, FSR 4, lsfg check) as child processes whose output
//! becomes progress. A thread per job reads its output; the UI takes the events from a shared queue.
use crate::backend::{Cmd, strip_ansi};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub enum Event {
    Line(String),
    Progress { done: u64, total: u64, text: String },
    Done { ok: bool, message: String },
}

pub struct Job {
    pub mode: String,
    pub build: String,
    pub events: Arc<Mutex<VecDeque<Event>>>,
    child: Arc<Mutex<Option<Child>>>,
    pub cancelled: Arc<Mutex<bool>>,
}

pub fn title(mode: &str) -> &'static str {
    match mode {
        "setup" => "Setting up the runtime",
        "xwin" => "Installing cargo-xwin",
        "ge" => "Getting GE-Proton",
        "branch" => "Switching branch",
        "pr" => "Fetching the PR",
        "move" => "Moving Laurel's folder",
        "controller" => "Setting up controllers",
        "ffx" => "Getting AMD's frame generation",
        "splitcache" => "Giving every build its own cache",
        "prunepipes" => "Removing old pipelines",
        "prefix" => "Making the prefix",
        "dxc" => "Getting the shader compiler",
        "patches" => "Applying patches",
        "update" => "Updating",
        "clone" => "Downloading the repo",
        "build" => "Building",
        "shaders" => "Preparing shaders",
        "warm" => "Making pipelines ahead",
        "fsr4" => if crate::backend::gpu_fsr() == 3 { "Setting up FSR 3" } else { "Setting up FSR 4" },
        "lsfg" => "Checking lsfg-vk",
        _ => "Working",
    }
}

impl Job {
    pub fn start(mode: &str, build: &str, cmd: Cmd, shader_total: u64) -> Job {
        let events = Arc::new(Mutex::new(VecDeque::new()));
        let child = Arc::new(Mutex::new(None));
        let cancelled = Arc::new(Mutex::new(false));
        let job = Job { mode: mode.into(), build: build.into(), events: events.clone(), child: child.clone(), cancelled: cancelled.clone() };
        let mode = mode.to_string();
        std::thread::spawn(move || {
            let push = |e: Event| events.lock().unwrap().push_back(e);
            push(Event::Line(format!("$ {}", cmd.argv.join(" "))));
            push(Event::Progress { done: 0, total: if mode == "shaders" { shader_total } else { 0 }, text: format!("{}…", title(&mode)) });
            // stderr into stdout, so one reader sees the order things happened in
            let spawned = Command::new("bash")
                .args(["-c", r#""$@" 2>&1"#, "laurel"])
                .args(&cmd.argv)
                // a menu launch's PATH lacks ~/.cargo/bin: cargo and cargo-xwin are found anyway
                .env("PATH", crate::advice::path())
                .envs(cmd.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
                .current_dir(&cmd.cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .process_group(0)
                .spawn();
            let mut c = match spawned {
                Ok(c) => c,
                Err(e) => {
                    push(Event::Done { ok: false, message: format!("could not start: {e}") });
                    return;
                }
            };
            let out = c.stdout.take().unwrap();
            *child.lock().unwrap() = Some(c);
            let started = Instant::now();
            let mut p = Parser { mode: mode.clone(), total: shader_total, done: 0, compiled: 0, started };
            let mut last = String::new();
            for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
                for part in String::from_utf8_lossy(&line).split('\r') {
                    let line = strip_ansi(part).trim_end().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    if let Some(e) = p.parse(&line) {
                        push(e);
                    }
                    last = line.clone();
                    push(Event::Line(line));
                }
            }
            let status = child.lock().unwrap().as_mut().and_then(|c| c.wait().ok());
            let ok = status.is_some_and(|s| s.success()) && !*cancelled.lock().unwrap();
            let secs = started.elapsed().as_secs();
            let message = if *cancelled.lock().unwrap() {
                "cancelled".to_string()
            } else if ok {
                format!("done in {} min {} s", secs / 60, secs % 60)
            } else {
                format!("failed: {}", crate::util::clip(&last, 140))
            };
            push(Event::Done { ok, message });
        });
        job
    }

    pub fn cancel(&self) {
        *self.cancelled.lock().unwrap() = true;
        if let Some(c) = self.child.lock().unwrap().as_ref() {
            // the whole process group: wine, its children, cargo's
            unsafe { libc_kill(-(c.id() as i32), 15) };
        }
    }
}

unsafe extern "C" {
    #[link_name = "kill"]
    fn libc_kill(pid: i32, sig: i32) -> i32;
}

use std::os::unix::process::CommandExt;

struct Parser {
    mode: String,
    total: u64,
    done: u64,
    compiled: u64,
    started: Instant,
}

impl Parser {
    fn parse(&mut self, line: &str) -> Option<Event> {
        let cap = |re: &str| regex::Regex::new(re).unwrap().captures(line);
        if let Some(c) = cap(r"^\s*(\d+) shaders in the cache(?:, (\d+) do not translate)?") {
            self.done = c[1].parse().unwrap_or(0);
            let last = c.get(2).is_some();
            if last {
                self.total = self.done;
            }
            self.total = self.total.max(self.done);
            return Some(Event::Progress { done: self.done, total: self.total, text: format!("Preparing shaders · {} of {}{}", self.done, if last { "" } else { "about " }, self.total) });
        }
        if let Some(c) = cap(r"(\d+) pipelines known, .*; (\d+) to make, (\d+) processes") {
            self.total = c[2].parse().unwrap_or(0);
            self.done = 0;
            return Some(Event::Progress { done: 0, total: self.total, text: format!("Making pipelines · 0 of {} ({} at once)", self.total, &c[3]) });
        }
        if let Some(c) = cap(r"^\s*(\d+) of (\d+), (\d+) s") {
            self.done = c[1].parse().unwrap_or(0);
            self.total = c[2].parse().unwrap_or(0);
            let mut eta = String::new();
            if self.done > 0 {
                let left = self.started.elapsed().as_secs_f64() / self.done as f64 * (self.total - self.done.min(self.total)) as f64;
                eta = if left > 90.0 { format!(" · about {} min left", (left / 60.0) as u64 + 1) } else { format!(" · {} s left", left as u64) };
            }
            return Some(Event::Progress { done: self.done, total: self.total, text: format!("Making pipelines · {} of {}{eta}", self.done, self.total) });
        }
        if let Some(c) = cap(r"^\s*Compiling (\S+)") {
            self.compiled += 1;
            return Some(Event::Progress { done: 0, total: 0, text: format!("Building · {} crates · {}", self.compiled, &c[1]) });
        }
        if let Some(c) = cap(r"Receiving objects:\s+(\d+)%") {
            return Some(Event::Progress { done: c[1].parse().unwrap_or(0), total: 100, text: format!("Downloading · {}%", &c[1]) });
        }
        if ["setup", "update", "fsr4", "clone"].contains(&self.mode.as_str())
            && regex::Regex::new(r"^(fetching|building|creating|connecting|applying|xmem at|Cloning|using)").unwrap().is_match(line)
        {
            let mut t = line.to_string();
            if let Some(f) = t.get_mut(0..1) {
                f.make_ascii_uppercase();
            }
            return Some(Event::Progress { done: 0, total: 0, text: t });
        }
        None
    }
}
