//! The long jobs going on on this Mac, test runs, builds, installs, big copies:
//! which tool, for which project, started by which session, and how far along. Few
//! tools tell other programs how far they are, so that comes from how long the same
//! one took before.
//!
//! Sent: the tool's name, the project's name, times and how many tests. A command
//! line is only looked at to know such a job when it is one; of its options, only a
//! number made from them is kept, to know the same job again.

use super::keep;
use super::tally::Tally;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, c_void};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Shorter ones are over before anybody has read them. Not so for tests: how the
/// quickest one seen went is still news.
const WORTH: i64 = 5_000;
/// A finished one stays this long.
const LINGER: i64 = 20_000;
/// Later than this a program is what it is: it has replaced the shell it came from.
const SETTLED: i64 = 2_000;
const SHOWN: usize = 6;
/// Runs remembered, and how many times each.
const KNOWN: usize = 400;
const TIMES: usize = 5;
const FILE: &str = "tasks.json";
const GOOD_FOR: Duration = Duration::from_secs(90 * 24 * 3600);

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: i32,
    pub parent: i32,
    pub started: i64,
    pub name: String,
    pub terminal: bool,
}

type Id = (i32, i64);

impl Proc {
    fn id(&self) -> Id {
        (self.pid, self.started)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Task {
    kind: &'static str,
    tool: &'static str,
    project: String,
    /// The same for the same run of the same project.
    same: String,
    started: i64,
    /// The session's number on the display; 0 for none.
    session: usize,
}

#[derive(Default)]
pub struct Tasks {
    /// What each program was found to be, by its name too: a shell becomes the
    /// last program it runs.
    seen: HashMap<Id, (String, Option<Task>)>,
    running: HashMap<Id, Task>,
    tallies: HashMap<Id, Tally>,
    ended: Vec<(Task, i64, Option<Tally>)>,
    known: HashMap<String, Known>,
}

/// What the last few times of a run were like.
#[derive(Default)]
struct Known {
    seconds: Vec<i64>,
    /// How many tests there were.
    tests: Vec<i64>,
    at: i64,
}

impl Task {
    fn worth(&self, now: i64) -> bool {
        self.kind == "test" || now - self.started >= WORTH
    }
}

impl Tasks {
    pub fn new() -> Self {
        let old = keep::load(FILE, GOOD_FOR).map(|(v, _)| v).unwrap_or_default();
        let list = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        let one = |v: &Value| Known { seconds: list(&v["s"]), tests: list(&v["n"]), at: v["at"].as_i64().unwrap_or(0) };
        let known = old.as_object().into_iter().flatten().map(|(k, v)| (k.clone(), one(v))).collect();
        Tasks { known, ..Default::default() }
    }

    /// Looks again. `sessions`: the process and number of each on the display.
    pub fn sample(&mut self, sessions: &[(i64, usize)], now: i64) {
        let all = processes();
        if all.is_empty() {
            // Could not look, which is not the same as nothing there.
            return;
        }
        let alive: HashSet<Id> = all.iter().map(Proc::id).collect();
        self.seen.retain(|id, _| alive.contains(id));
        let mut found = HashMap::new();
        for p in &all {
            let run = match self.seen.get(&p.id()) {
                Some((name, run)) if *name == p.name => run.clone(),
                _ => {
                    let run = recognize(p);
                    if now - p.started > SETTLED {
                        self.seen.insert(p.id(), (p.name.clone(), run.clone()));
                    }
                    run
                }
            };
            if let Some(run) = run {
                found.insert(p.id(), run);
            }
        }
        let found = outermost(&all, found, sessions);
        for (id, run) in &found {
            if !self.running.contains_key(id) {
                self.tallies.extend(Tally::of(id.0, run.tool, run.started).map(|t| (*id, t)));
            }
        }
        for (id, tally) in &mut self.tallies {
            tally.read(!found.contains_key(id));
        }
        if self.update(found, now) {
            self.save();
        }
    }

    /// Takes what runs now; true if one ended that is worth remembering.
    fn update(&mut self, found: HashMap<Id, Task>, now: i64) -> bool {
        let before = std::mem::replace(&mut self.running, found);
        self.ended.retain(|(_, at, _)| now - at < LINGER);
        let mut learned = false;
        for (id, run) in before {
            if self.running.contains_key(&id) {
                continue;
            }
            let tally = self.tallies.remove(&id);
            if !run.worth(now) {
                continue;
            }
            // It broke before the first test: no measure of how long they take.
            if run.kind == "test" && tally.as_ref().is_some_and(|t| t.done() == 0) {
                self.ended.push((run, now, tally));
                continue;
            }
            let known = self.known.entry(run.same.clone()).or_default();
            let learn = |list: &mut Vec<i64>, new: i64| {
                list.push(new);
                list.drain(..list.len().saturating_sub(TIMES));
            };
            // Under a second says more of how it was found than of how long it takes.
            if now - run.started >= 1_000 {
                learn(&mut known.seconds, (now - run.started) / 1000);
            }
            if let Some(n) = tally.as_ref().map(Tally::done).filter(|n| *n > 0) {
                learn(&mut known.tests, n as i64);
            }
            known.at = now;
            learned = true;
            self.ended.push((run, now, tally));
        }
        learned
    }

    fn save(&mut self) {
        if self.known.len() > KNOWN {
            let mut ages: Vec<i64> = self.known.values().map(|k| k.at).collect();
            ages.sort_unstable_by(|a, b| b.cmp(a));
            let oldest = ages[KNOWN - 1];
            self.known.retain(|_, k| k.at >= oldest);
        }
        let one = |k: &Known| json!({ "s": k.seconds, "n": k.tests, "at": k.at });
        let all: serde_json::Map<_, _> = self.known.iter().map(|(name, k)| (name.clone(), one(k))).collect();
        keep::save(FILE, &Value::Object(all));
    }

    /// How long it takes, usually: the middle one of the last few.
    fn typical(&self, run: &Task) -> Option<i64> {
        let mut times = self.known.get(&run.same)?.seconds.clone();
        times.sort_unstable();
        times.get(times.len() / 2).copied()
    }

    /// Tasks done (None when that can't be seen), failed, and how many there are:
    /// as announced, or as it was the last times when that is more, for a tool may
    /// say it bit by bit. Then whether every one of them is known to have passed.
    fn count(&self, run: &Task, tally: Option<&Tally>, over: bool) -> Value {
        let before = self.known.get(&run.same).and_then(|k| k.tests.iter().max()).map_or(0, |n| *n as usize);
        let Some(t) = tally else {
            return json!({ "done": null, "failed": 0, "total": before, "passed": false });
        };
        let (done, said) = (t.done(), t.total());
        let total = match (said, before) {
            // The first time, and the tool doesn't say: 0, for nobody knows yet.
            (0, 0) if !over => 0,
            (said, _) if over && said > 0 => said.max(done),
            _ => said.max(before).max(done),
        };
        let passed = over && said > 0 && done >= said && t.failed() == 0;
        json!({ "done": done, "failed": t.failed(), "total": total, "passed": passed })
    }

    pub fn json(&self, now: i64) -> Value {
        let going = self.running.iter().filter(|(_, r)| r.worth(now));
        let going = going.map(|(id, r)| (r, None, id.0, self.tallies.get(id)));
        // Started again, the last time is no news.
        let again = |r: &Task| self.running.values().any(|now| now.same == r.same);
        let ended = self.ended.iter().filter(|(r, ..)| !again(r)).map(|(r, at, t)| (r, Some(*at), 0, t.as_ref()));
        let mut list: Vec<_> = going.chain(ended).collect();
        // Running ones first, in the order they started, then the newest finished.
        list.sort_by_key(|(r, ended, pid, _)| (ended.is_some(), ended.map_or(r.started, |at| -at), *pid));
        let running = list.iter().filter(|r| r.1.is_none()).count();
        let one = |(r, ended, _, tally): &(&Task, Option<i64>, i32, Option<&Tally>)| {
            json!({
                "kind": r.kind, "tool": r.tool, "project": r.project, "n": r.session,
                "started": r.started, "ended": ended, "typical": self.typical(r),
                "tests": self.count(r, *tally, ended.is_some()),
            })
        };
        json!({ "running": running, "list": list.iter().take(SHOWN).map(one).collect::<Vec<_>>() })
    }
}

/// Without those another test run started, as tests that test a tool do; and with
/// the session each belongs to.
fn outermost(all: &[Proc], found: HashMap<Id, Task>, sessions: &[(i64, usize)]) -> HashMap<Id, Task> {
    let parent: HashMap<i32, i32> = all.iter().map(|p| (p.pid, p.parent)).collect();
    let tests: HashSet<i32> = found.keys().map(|id| id.0).collect();
    let up = |pid: i32| std::iter::successors(parent.get(&pid), |p| parent.get(p)).take(64);
    found
        .into_iter()
        .filter(|(id, _)| !up(id.0).any(|p| tests.contains(p)))
        .map(|(id, mut run)| {
            let mine = |p: &i32| sessions.iter().find(|s| s.0 == i64::from(*p)).map(|s| s.1);
            run.session = up(id.0).find_map(mine).unwrap_or(0);
            (id, run)
        })
        .collect()
}

fn recognize(p: &Proc) -> Option<Task> {
    let args = arguments(p.pid)?;
    let (kind, tool) = tool(&args, p.terminal)?;
    let project = folder(p.pid).map(|dir| project(&dir)).unwrap_or_default();
    let same = same(tool, &project, &args);
    Some(Task { kind, tool, project, same, started: p.started, session: 0 })
}

/// What kind of job these are the arguments of, and its tool. One that waits for
/// files to change, or serves, never ends, and is none.
fn tool(args: &[String], terminal: bool) -> Option<(&'static str, &'static str)> {
    // Some programs write a title over their arguments: `npm install x`.
    let title: Vec<String>;
    let args = match args.first()? {
        first if first.contains(' ') && !first.contains('/') => {
            title = first.split_whitespace().map(str::to_owned).collect();
            &title[..]
        }
        _ => args,
    };
    let base = |path: &str| path.rsplit('/').next().unwrap_or("").to_owned();
    let (program, rest) = (base(args.first()?), &args[1..]);
    let has = |word: &str| rest.iter().any(|a| a == word);
    let plain = |from: usize| rest.iter().skip(from).find(|a| !a.starts_with(['-', '+'])).map(String::as_str);
    let word = plain(0).unwrap_or("");
    let watches = has("watch") || has("-w") || rest.iter().any(|a| a.starts_with("--watch"));
    if has("--help") || has("--version") || has("--server") || watches {
        return None;
    }
    let test = |name| Some(("test", name));
    let build = |name| Some(("build", name));
    let copy = |name| Some(("copy", name));
    match (program.as_str(), word) {
        ("cargo", "test" | "t") if !has("--no-run") => test("cargo test"),
        ("cargo" | "cargo-nextest", "nextest") if has("run") => test("cargo nextest"),
        ("cargo", "build" | "b" | "test" | "t") => build("cargo build"),
        ("cargo", "check" | "c") => build("cargo check"),
        ("cargo" | "cargo-clippy", "clippy") => build("cargo clippy"),
        ("cargo", "doc") => build("cargo doc"),
        ("cargo", "install") => build("cargo install"),
        ("xcodebuild", _) if has("test") || has("test-without-building") => test("xcodebuild test"),
        ("xcodebuild", _) if rest.iter().any(|a| a.starts_with("-show") || a == "-list" || a == "-version") => None,
        ("xcodebuild", _) if has("archive") => build("xcodebuild archive"),
        ("xcodebuild", _) => build("xcodebuild"),
        ("swift-test", _) | ("swift", "test") => test("swift test"),
        ("swift-build", _) | ("swift", "build") => build("swift build"),
        ("go", "test") => test("go test"),
        ("go", "build") => build("go build"),
        ("bun", "test") => test("bun test"),
        ("bun", "install") => build("bun install"),
        ("deno", "test") => test("deno test"),
        ("dart" | "dartvm", _) => match rest.iter().position(|a| a.ends_with("flutter_tools.snapshot")) {
            Some(at) => match plain(at + 1) {
                Some("test") => test("flutter test"),
                Some("build") => build("flutter build"),
                _ => None,
            },
            None => (word == "test").then_some(("test", "dart test")),
        },
        ("node", _) => match base(word).trim_end_matches("-cli.js").trim_end_matches(".mjs").trim_end_matches(".js") {
            // With a terminal and no "run", it stays and watches.
            "vitest" if has("run") || !terminal => test("vitest"),
            "jest" => test("jest"),
            "playwright" | "cli" if word.contains("playwright") && has("test") => test("playwright"),
            "next" if has("build") => build("next build"),
            "vite" if has("build") => build("vite build"),
            "webpack" if !has("serve") => build("webpack"),
            "tsc" => build("tsc"),
            "eslint" => build("eslint"),
            "npm" if has("install") || has("ci") || has("i") => build("npm install"),
            "pnpm" if has("install") || has("i") || has("add") => build("pnpm install"),
            _ => has("--test").then_some(("test", "node --test")),
        },
        ("npm", "install" | "ci" | "i") => build("npm install"),
        ("next", "build") => build("next build"),
        ("make" | "gmake", _) => build("make"),
        ("ninja", _) => build("ninja"),
        ("cmake", _) if has("--build") => build("cmake"),
        ("docker" | "docker-buildx", _) if has("build") => build("docker build"),
        ("docker", "pull") => copy("docker pull"),
        ("ruby", _) if word.ends_with("/brew.rb") && (has("install") || has("upgrade")) => build("brew install"),
        ("rsync", _) => copy("rsync"),
        ("scp", _) => copy("scp"),
        ("git", _) if has("clone") => copy("git clone"),
        ("curl", _) if rest.iter().any(|a| a == "--output" || a == "--remote-name" || short(a, ['o', 'O'])) => {
            copy("curl")
        }
        ("ffmpeg", _) if has("-i") => Some(("render", "ffmpeg")),
        ("blender" | "Blender", _) if has("-b") || has("--background") => Some(("render", "blender")),
        (p, _) if p.to_lowercase().starts_with("python") => {
            let module = rest.windows(2).any(|w| w[0] == "-m" && w[1] == "pytest");
            (module || matches!(base(word).as_str(), "pytest" | "py.test")).then_some(("test", "pytest"))
        }
        _ => None,
    }
}

/// Whether one of these letters is among options written together, as in `-fsSLo`.
fn short(arg: &str, letters: [char; 2]) -> bool {
    arg.strip_prefix('-')
        .is_some_and(|a| !a.starts_with('-') && a.chars().all(char::is_alphabetic) && a.contains(letters))
}

/// Names a run by its tool, project and what it was asked to test, leaving out
/// what only changes how it looks or where it builds.
fn same(tool: &str, project: &str, args: &[String]) -> String {
    const LOOKS: [&str; 9] =
        ["-q", "--quiet", "-v", "--verbose", "-quiet", "--nocapture", "--locked", "--offline", "--no-pub"];
    const PLACES: [&str; 4] = ["--target-dir", "-derivedDataPath", "-resultBundlePath", "--color"];
    let mut words = Vec::new();
    let mut skip = false;
    for arg in args.iter().skip(1) {
        if std::mem::take(&mut skip) {
            continue;
        }
        skip = PLACES.contains(&arg.as_str());
        let where_to = PLACES.iter().any(|p| arg.strip_prefix(p).is_some_and(|rest| rest.starts_with('=')));
        if !(skip || where_to || arg.starts_with('+') || LOOKS.contains(&arg.as_str())) {
            words.push(arg.as_str());
        }
    }
    // FNV-1a: the same number after an update of Rust, which its own does not promise.
    let number = words
        .join("\0")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{tool}|{project}|{number:016x}")
}

/// The repository's name, the same in each of its worktrees; without one, the
/// folder's.
fn project(dir: &Path) -> String {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    for up in dir.ancestors() {
        let git = up.join(".git");
        if git.is_dir() {
            return name(up);
        }
        if let Ok(text) = crate::limits::read_file(&git, crate::limits::SMALL_FILE) {
            let text = String::from_utf8_lossy(&text);
            let main = text.trim().strip_prefix("gitdir: ").and_then(|to| to.split_once("/.git/worktrees/"));
            return main.map_or_else(|| name(up), |(main, _)| name(Path::new(main)));
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if home.as_deref() == Some(dir) {
        String::new()
    } else {
        name(dir)
    }
}

/// Every process of yours.
pub fn processes() -> Vec<Proc> {
    let mut pids = vec![0i32; 8192];
    let room = (pids.len() * size_of::<i32>()) as c_int;
    // SAFETY: told how much room there is.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), room) };
    pids.truncate(usize::try_from(count).unwrap_or(0));
    pids.into_iter().filter(|pid| *pid > 0).filter_map(process).collect()
}

fn process(pid: i32) -> Option<Proc> {
    let info: libc::proc_bsdinfo = ask(pid, libc::PROC_PIDTBSDINFO)?;
    let name = info.pbi_comm.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect::<Vec<_>>();
    Some(Proc {
        pid,
        parent: i32::try_from(info.pbi_ppid).ok()?,
        started: (info.pbi_start_tvsec * 1000 + info.pbi_start_tvusec / 1000) as i64,
        name: String::from_utf8_lossy(&name).into_owned(),
        terminal: info.e_tdev != u32::MAX,
    })
}

/// The folder it works in.
pub fn folder(pid: i32) -> Option<PathBuf> {
    let info: libc::proc_vnodepathinfo = ask(pid, libc::PROC_PIDVNODEPATHINFO)?;
    let path: Vec<u8> = info.pvi_cdir.vip_path.iter().flatten().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    (!path.is_empty()).then(|| PathBuf::from(String::from_utf8_lossy(&path).into_owned()))
}

/// None for a process that is gone or somebody else's.
fn ask<T>(pid: i32, what: c_int) -> Option<T> {
    let size = size_of::<T>() as c_int;
    // SAFETY: both kinds asked for are plain numbers and text, valid as zeros, and
    // it is only used when all of it was filled.
    unsafe {
        let mut info: T = std::mem::zeroed();
        let got = libc::proc_pidinfo(pid, what, 0, (&raw mut info).cast::<c_void>(), size);
        (got == size).then_some(info)
    }
}

fn arguments(pid: i32) -> Option<Vec<String>> {
    // As much as the arguments of one program can be.
    let mut out = vec![0u8; 1 << 20];
    let mut len = out.len();
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: told how much room there is, and says how much it used.
    let ok =
        unsafe { libc::sysctl(name.as_mut_ptr(), 3, out.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) == 0 };
    ok.then(|| split(&out[..len.min(out.len())]))?
}

/// How many there are, the program's path, zeros, then each argument. The
/// environment follows, and is left alone.
fn split(all: &[u8]) -> Option<Vec<String>> {
    let (count, rest) = all.split_first_chunk::<4>()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let path = rest.iter().position(|b| *b == 0)?;
    let start = path + rest[path..].iter().position(|b| *b != 0)?;
    let args: Vec<String> =
        rest[start..].split(|b| *b == 0).take(count).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    (!args.is_empty()).then_some(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    fn proc(pid: i32, parent: i32) -> Proc {
        Proc { pid, parent, started: 0, name: String::new(), terminal: false }
    }

    fn run(project: &str, started: i64) -> Task {
        Task { kind: "test", tool: "cargo test", project: project.into(), same: project.into(), started, session: 0 }
    }

    #[test]
    fn long_jobs_are_told_from_the_rest() {
        let of = |line: &str| tool(&args(line), false).map(|t| t.1);
        assert_eq!(of("/x/bin/cargo +1.99.1 test --quiet"), Some("cargo test"));
        assert_eq!(of("cargo nextest run"), Some("cargo nextest"));
        assert_eq!(of("/usr/bin/xcodebuild -scheme A test"), Some("xcodebuild test"));
        assert_eq!(of("dart --packages=x /f/flutter_tools.snapshot --no-color test --no-pub"), Some("flutter test"));
        assert_eq!(of("node /p/node_modules/vitest/vitest.mjs run"), Some("vitest"));
        assert_eq!(of("node /p/node_modules/@playwright/test/cli.js test"), Some("playwright"));
        assert_eq!(of("/usr/bin/python3 -m pytest tests"), Some("pytest"));
        assert_eq!(of("cargo test --no-run"), Some("cargo build"));
        assert_eq!(of("cargo +1.99.1 clippy --all-targets"), Some("cargo clippy"));
        assert_eq!(of("/x/cargo-clippy clippy --all-targets"), Some("cargo clippy"));
        assert_eq!(of("/usr/bin/xcodebuild -scheme A build"), Some("xcodebuild"));
        assert_eq!(of("node /p/node_modules/.bin/next build"), Some("next build"));
        assert_eq!(of("node /p/node_modules/typescript/bin/tsc --noEmit"), Some("tsc"));
        assert_eq!(tool(&["npm install left-pad".to_owned()], false), Some(("build", "npm install")));
        assert_eq!(of("rsync -a a b:c"), Some("rsync"));
        assert_eq!(of("curl -fsSLo x.zip https://x"), Some("curl"));
        for other in [
            "node /p/node_modules/.bin/next dev",
            "node /p/node_modules/.bin/tsc -w",
            "vite",
            "cargo run --release",
            "cargo --version",
            "xcodebuild -version",
            "rsync --server -a . x",
            "curl -s https://x",
            "node /x/.bin/playwright-mcp",
            "node /p/vitest.mjs watch",
            "node server.js",
            "zsh -c cargo test",
            "grep cargo test",
        ] {
            assert_eq!(of(other), None, "{other}");
        }
        assert_eq!(tool(&args("node /p/vitest.mjs"), true), None);
    }

    #[test]
    fn the_same_run_is_known_again_and_another_is_not() {
        let of = |line: &str| same("cargo test", "temino", &args(line));
        let whole = of("cargo test");
        assert_eq!(whole, of("/x/cargo +1.99.1 test --quiet --target-dir /tmp/a --color=never"));
        assert_ne!(whole, of("cargo test one_of_them"));
        assert_ne!(whole, same("cargo test", "kigo", &args("cargo test")));
    }

    #[test]
    fn a_run_inside_another_is_part_of_it() {
        let all = [proc(1, 0), proc(10, 1), proc(20, 10), proc(30, 20), proc(40, 1)];
        let found = [20, 30, 40].map(|pid| ((pid, 0), run("a", 0))).into();
        let left = outermost(&all, found, &[(10, 3)]);
        assert_eq!(left.len(), 2);
        assert_eq!((left[&(20, 0)].session, left[&(40, 0)].session), (3, 0));
    }

    #[test]
    fn how_long_it_takes_is_learned_from_runs_that_ended() {
        let mut t = Tasks::default();
        for (n, secs) in [40, 44, 300].into_iter().enumerate() {
            let start = n as i64 * 1_000_000;
            t.update([((7, start), run("temino", start))].into(), start + 5_000);
            assert_eq!(t.json(start + 5_000)["running"], 1);
            assert!(t.update(HashMap::new(), start + secs * 1000));
            assert_eq!(t.json(start + secs * 1000)["list"][0]["ended"], start + secs * 1000);
        }
        let again = 2_301_000;
        t.update([((8, again), run("temino", again))].into(), again);
        assert_eq!(t.json(again + WORTH)["list"].as_array().unwrap().len(), 1);
        t.update(HashMap::new(), again + 1);
        // One slow day does not count for much.
        let now = 3_000_000;
        t.update([((8, now), run("temino", now)), ((9, now), run("new", now))].into(), now);
        let v = t.json(now + WORTH);
        assert_eq!((&v["list"][0]["typical"], &v["list"][1]["typical"]), (&json!(44), &Value::Null));
    }

    #[test]
    fn a_quick_test_shows_and_a_quick_build_does_not() {
        let mut t = Tasks::default();
        let build = Task { kind: "build", tool: "tsc", ..run("web", 0) };
        t.update([((7, 0), run("api", 0)), ((8, 0), build)].into(), 200);
        let shown = |t: &Tasks, now| -> Vec<Value> {
            t.json(now)["list"].as_array().unwrap().iter().map(|j| j["project"].clone()).collect()
        };
        assert_eq!(shown(&t, 400), ["api"]);
        t.update(HashMap::new(), 600);
        assert_eq!(shown(&t, 600), ["api"]);
        assert_eq!(t.json(600)["list"][0]["typical"], Value::Null);
        t.update([((9, 900), run("new", 900))].into(), 900);
        t.update(HashMap::new(), 1_200);
        assert_eq!(shown(&t, 1_200), ["new", "api"], "the newest first");
        t.update(HashMap::new(), 1_200 + LINGER);
        assert!(shown(&t, 1_200 + LINGER).is_empty());
    }

    #[test]
    fn a_run_that_broke_before_the_first_test_teaches_nothing() {
        let mut t = Tasks::default();
        t.update([((7, 0), run("temino", 0))].into(), 0);
        t.tallies.insert((7, 0), Tally::default());
        assert!(!t.update(HashMap::new(), 6_000));
        assert_eq!(t.json(6_000)["list"][0]["typical"], Value::Null);
        assert_eq!(t.json(6_000)["list"][0]["tests"]["passed"], false);
    }

    #[test]
    fn a_total_nobody_knows_yet_is_none() {
        let mut t = Tasks::default();
        let tally = Tally::heard("xcodebuild test", "Test Case '-[A b]' passed (0.1 seconds).\n");
        t.update([((7, 0), run("ps", 0))].into(), 0);
        t.tallies.insert((7, 0), tally);
        let of = |v: Value| (v["list"][0]["tests"]["done"].clone(), v["list"][0]["tests"]["total"].clone());
        assert_eq!(of(t.json(6_000)), (json!(1), json!(0)));
        assert!(t.update(HashMap::new(), 9_000));
        assert_eq!(of(t.json(9_000)), (json!(1), json!(1)));
    }

    #[test]
    fn this_very_process_can_be_looked_at() {
        let me = std::process::id() as i32;
        assert!(processes().iter().any(|p| p.pid == me && p.started > 0));
        assert_eq!(arguments(me).unwrap(), std::env::args().collect::<Vec<_>>());
        assert_eq!(
            folder(me).unwrap().canonicalize().unwrap(),
            std::env::current_dir().unwrap().canonicalize().unwrap()
        );
    }

    #[test]
    fn a_worktree_has_its_repositorys_name() {
        let dir = std::env::temp_dir().join(format!("display-tests-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("copy/src")).unwrap();
        std::fs::write(dir.join("copy/.git"), "gitdir: /u/temino/.git/worktrees/copy\n").unwrap();
        let name = project(&dir.join("copy/src"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(name, "temino");
    }
}
