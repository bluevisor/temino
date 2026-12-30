//! The machines that build and test: are their runners up, and what are they on.
//! Repository, job and
//! step names go out, logs do not.
//!
//! - `display_ci`: the GitHub account (one `gh` is signed in to) whose runners to show.
//! - `display_ci_boxes`: `NAME=prefix,…`, top to bottom; a runner belongs to the box
//!   with the longest prefix its name starts with.
//! - `display_ci_vm`, optional: `NAME=key file,user@host,port`, a machine without
//!   runners that is on when that port is open on that host.
//! - `display_ci_load`, optional: `NAME=key file,user@host,command;…`, where to ask how
//!   busy a box is. The command, if any, goes in front of the question, to reach a VM
//!   through its host.
//!   A machine named here that has no runner is shown by whether it answers,
//!   and as `login` when it does but will not let us in without a person.

use super::{github::gh, keep, run};
use crate::store::Locked;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(60);
/// While one is at work, whose steps are over sooner.
const BUSY: Duration = Duration::from_secs(20);
/// Which repositories have runners changes rarely, and asking is a call for each.
const FIND: Duration = Duration::from_secs(60 * 60);
const LOAD_EVERY: Duration = Duration::from_secs(20);
/// Older than this it says nothing about now.
const LOAD_GOOD: Duration = Duration::from_secs(90);

/// Linux answers in percent and KB; a Mac with its idle share and page counts. Then
/// a line per disk of 10 GB or more: KB used, and that plus what is free. Then the
/// programs of long jobs that run, of a short list. No single quotes: it travels inside them.
const PROBE: &str = r#"if [ -r /proc/stat ]; then t() { read -r _ a b c d e f g h _ < /proc/stat; echo $((a+b+c+d+e+f+g+h)) $((d+e)); }; set -- $(t); sleep 2; set -- $* $(t); echo cpu $(( 100 - 100 * ($4 - $2) / ($3 - $1) )); while read -r k v _; do case $k in MemTotal:) m=$v;; MemAvailable:) echo ram $((m - v)) $m;; esac; done < /proc/meminfo; else top -l 2 -n 0 -s 2 | sed -n "s/^CPU usage.* \([0-9]*\)[.0-9]*% idle.*/idle \1/p" | tail -1; sysctl hw.memsize hw.pagesize; vm_stat; fi; if [ -d /System/Volumes/Data ]; then df -Pk /System/Volumes/Data; else df -Pk; fi | while read -r f s u a p at; do case $s$u$a in ""|*[!0-9]*) continue;; esac; case $f in /dev/loop*) ;; /dev/*) [ $s -gt 10000000 ] && echo disk $u $((u + a));; esac; done; ps -axo comm= | while read -r c; do case ${c##*/} in ninja|make|cargo|xcodebuild|swift-build|rsync|scp|ffmpeg|blender|Blender) echo doing ${c##*/};; esac; done; true"#;

/// Name on the display and runner name prefix.
type Boxes = Vec<(String, String)>;

#[derive(Clone, Default)]
pub struct Ci {
    boxes: Arc<Mutex<Value>>,
    loads: Arc<Mutex<HashMap<String, (Answer, Instant)>>>,
    /// The machines asked how busy they are, in the order they are listed.
    asked: Arc<Mutex<Vec<String>>>,
}

/// Percent, and GB.
#[derive(Clone, Debug, PartialEq)]
struct Usage {
    cpu: u64,
    used: f64,
    total: f64,
    /// Percent of the fullest disk, the one that stops a build.
    disk: Option<u64>,
    /// What it is at besides CI: build, render or copy.
    doing: Option<&'static str>,
}

/// What a machine said when asked. No answer at all is None.
#[derive(Clone, Debug, PartialEq)]
enum Answer {
    Busy(Usage),
    /// It is there, but the login waits for a person or was refused.
    Login,
}

#[derive(Debug, PartialEq)]
struct Runner {
    repo: String,
    name: String,
    online: bool,
    busy: bool,
}

impl Ci {
    /// Refreshes in the background. A failed read keeps the last good one, whose
    /// `at` tells the display how old it is.
    pub fn watch(&self) {
        let Some(account) = account() else { return };
        if let Some((old, _)) = keep::load("ci.json", Duration::from_secs(10 * 60)) {
            *self.boxes.locked() = old;
        }
        *self.asked.locked() = asked().into_iter().map(|a| a.0).collect();
        for (name, at) in asked() {
            let loads = self.loads.clone();
            std::thread::spawn(move || loop {
                if let Some(l) = load(&at) {
                    loads.locked().insert(name.clone(), (l, Instant::now()));
                }
                std::thread::sleep(LOAD_EVERY);
            });
        }
        let shared = self.boxes.clone();
        std::thread::spawn(move || {
            let mut repos: Vec<String> = vec![];
            let mut found: Option<Instant> = None;
            loop {
                if found.is_none_or(|t| t.elapsed() >= FIND) {
                    if let Some(r) = find(&account) {
                        repos = r;
                        found = Some(Instant::now());
                    }
                }
                let mut work = false;
                if let Some(v) = read(&account, &repos) {
                    let busy = |b: &Value| b["jobs"].as_array().is_some_and(|jobs| !jobs.is_empty());
                    work = v["boxes"].as_array().is_some_and(|all| all.iter().any(busy));
                    keep::save("ci.json", &v);
                    *shared.locked() = v;
                }
                std::thread::sleep(if work { BUSY } else { EVERY });
            }
        });
    }

    pub fn once(&self) {
        *self.asked.locked() = asked().into_iter().map(|a| a.0).collect();
        for (name, at) in asked() {
            if let Some(l) = load(&at) {
                self.loads.locked().insert(name, (l, Instant::now()));
            }
        }
        let v = account().and_then(|a| read(&a, &find(&a)?));
        *self.boxes.locked() = v.unwrap_or(Value::Null);
    }

    pub fn json(&self) -> Value {
        let mut v = self.boxes.locked().clone();
        let loads = self.loads.locked();
        if let Some(boxes) = v["boxes"].as_array_mut() {
            let answers = |n: &str| loads.get(n).map(|(a, at)| (at.elapsed() < LOAD_GOOD).then_some(a));
            add_others(boxes, &self.asked.locked(), answers);
        }
        for b in v["boxes"].as_array_mut().into_iter().flatten() {
            let load = b["name"].as_str().and_then(|n| loads.get(n));
            if let Some((Answer::Busy(l), _)) = load.filter(|(_, at)| at.elapsed() < LOAD_GOOD) {
                b["cpu"] = json!(l.cpu);
                b["ram_used"] = json!(l.used);
                b["ram_total"] = json!(l.total);
                b["disk"] = json!(l.disk);
                b["doing"] = json!(l.doing);
            }
        }
        v
    }
}

/// Adds the machines without a runner, each after the one listed before it: on
/// while it answers, login when it answers but lets nobody in, down when it stopped,
/// unknown when it never did.
fn add_others<'a>(boxes: &mut Vec<Value>, asked: &[String], answers: impl Fn(&str) -> Option<Option<&'a Answer>>) {
    for (i, name) in asked.iter().enumerate() {
        if boxes.iter().any(|b| b["name"] == **name) {
            continue;
        }
        let state = match answers(name) {
            Some(Some(Answer::Busy(_))) => "on",
            Some(Some(Answer::Login)) => "login",
            Some(None) => "down",
            None => "unknown",
        };
        let before = asked[..i].iter().rev().find_map(|n| boxes.iter().position(|b| b["name"] == **n));
        boxes.insert(before.map_or(0, |at| at + 1), json!({ "name": name, "state": state }));
    }
}

/// Box name, and key file, host and command.
fn asked() -> Vec<(String, String)> {
    let all = setting("display_ci_load").unwrap_or_default();
    let pair = |p: &str| p.split_once('=').map(|(n, at)| (n.trim().to_string(), at.trim().to_string()));
    all.split(';').filter_map(pair).collect()
}

fn load(at: &str) -> Option<Answer> {
    let mut parts = at.splitn(3, ',');
    let (key, host) = (parts.next()?, parts.next()?);
    let first = parts.next().unwrap_or("");
    match run::outcome(ssh(key, host).arg(format!("{first} sh -c '{PROBE}'"))) {
        Ok(out) => usage(&out).map(Answer::Busy),
        Err(said) => wants_login(&said).then_some(Answer::Login),
    }
}

/// Whether ssh failed at the login: these words come from the machine itself, so it is
/// up. Tailscale waits for its check in a browser until we give up; a key is refused.
fn wants_login(said: &str) -> bool {
    said.contains("Tailscale SSH requires an additional check") || said.contains("Permission denied (")
}

fn usage(out: &str) -> Option<Usage> {
    // The number after a label, whatever is between: `Pages free:   123.`
    let after = |label: &str| -> Option<Vec<u64>> {
        let rest = out.lines().find_map(|l| l.trim().strip_prefix(label))?;
        rest.split_whitespace().map(|w| w.trim_end_matches('.').parse().ok()).collect()
    };
    let one = |label: &str| after(label)?.first().copied();
    let (cpu, used, total) = match after("ram ") {
        Some(kb) => (one("cpu ")?, kb.first()? * 1024, kb.get(1)? * 1024),
        None => {
            // As in load.rs: without the file cache.
            let pages = (one("Anonymous pages:")?).saturating_sub(one("Pages purgeable:")?)
                + one("Pages wired down:")?
                + one("Pages occupied by compressor:")?;
            (100u64.saturating_sub(one("idle ")?), pages * one("hw.pagesize:")?, one("hw.memsize:")?)
        }
    };
    let gb = |b: u64| (b as f64 / (1u64 << 30) as f64 * 10.0).round() / 10.0;
    let disks = out.lines().filter_map(|l| {
        let (used, all) = l.strip_prefix("disk ")?.split_once(' ')?;
        let (used, all): (u64, u64) = (used.parse().ok()?, all.trim().parse().ok()?);
        // Rounded up, as df does.
        (all > 0).then(|| (used * 100).div_ceil(all))
    });
    let disk = disks.max();
    let runs = |any: &[&str]| out.lines().filter_map(|l| l.strip_prefix("doing ")).any(|p| any.contains(&p.trim()));
    let doing = if runs(&["ninja", "make", "cargo", "xcodebuild", "swift-build"]) {
        Some("build")
    } else if runs(&["ffmpeg", "blender", "Blender"]) {
        Some("render")
    } else if runs(&["rsync", "scp"]) {
        Some("copy")
    } else {
        None
    };
    (total > 0).then(|| Usage { cpu: cpu.min(100), used: gb(used), total: gb(total), disk, doing })
}

/// ssh with only that key, and nothing that could ask a person.
fn ssh(key: &str, host: &str) -> Command {
    let mut c = Command::new("/usr/bin/ssh");
    c.args(["-F", "/dev/null", "-i", key, "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none"]).args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=6",
        "--",
        host,
    ]);
    c
}

fn setting(name: &str) -> Option<String> {
    crate::setting(name).filter(|a| !a.is_empty())
}

fn account() -> Option<String> {
    setting("display_ci")
}

fn listed(s: &str) -> Boxes {
    let pair = |p: &str| p.split_once('=').map(|(n, p)| (n.trim().to_string(), p.trim().to_string()));
    s.split(',').filter_map(pair).filter(|(_, p)| !p.is_empty()).collect()
}

fn known() -> Boxes {
    setting("display_ci_boxes").map_or(vec![], |s| listed(&s))
}

fn ask(token: &str, path: &str, shape: &str) -> Option<String> {
    run::output(gh().args(["api", "--paginate", path, "--jq", shape]).env("GH_TOKEN", token))
}

fn token(account: &str) -> Option<String> {
    let t = run::output(gh().args(["auth", "token", "-u", account]))?;
    Some(t.trim().to_string())
}

/// One answer per repository, a few at a time; None if any could not be read, so
/// that a failure is never shown as a box that is down.
fn each<T: Send>(repos: &[String], f: impl Fn(&str) -> Option<T> + Sync) -> Option<Vec<T>> {
    let mut all = vec![];
    for some in repos.chunks(8) {
        let got: Vec<Option<T>> = std::thread::scope(|s| {
            let jobs: Vec<_> = some.iter().map(|r| s.spawn(|| f(r))).collect();
            jobs.into_iter().map(|j| j.join().ok().flatten()).collect()
        });
        for g in got {
            all.push(g?);
        }
    }
    Some(all)
}

/// The account's repositories that have a runner on one of the boxes.
fn find(account: &str) -> Option<Vec<String>> {
    let token = token(account)?;
    let shape = ".[] | select(.archived | not) | .name";
    let names = ask(&token, "user/repos?affiliation=owner&per_page=100", shape)?;
    let names: Vec<String> = names.lines().map(str::to_string).collect();
    let got = each(&names, |r| Some((r.to_string(), runners(&token, account, r)?)))?;
    let known = known();
    let on_box = |r: &Runner| place(&known, &r.name).is_some();
    Some(got.into_iter().filter(|(_, l)| l.iter().any(on_box)).map(|(r, _)| r).collect())
}

fn runners(token: &str, account: &str, repo: &str) -> Option<Vec<Runner>> {
    let shape = ".runners[] | [.name, .status, .busy] | @tsv";
    let out = ask(token, &format!("repos/{account}/{repo}/actions/runners?per_page=100"), shape)?;
    Some(parse(repo, &out))
}

fn parse(repo: &str, out: &str) -> Vec<Runner> {
    out.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (name, status, busy) = (f.next()?, f.next()?, f.next()?);
            Some(Runner {
                repo: repo.to_string(),
                name: name.to_string(),
                online: status == "online",
                busy: busy == "true",
            })
        })
        .collect()
}

fn place<'a>(known: &'a Boxes, runner: &str) -> Option<&'a str> {
    let here = known.iter().filter(|(_, p)| runner.starts_with(p.as_str()));
    here.max_by_key(|(_, p)| p.len()).map(|(n, _)| n.as_str())
}

fn read(account: &str, repos: &[String]) -> Option<Value> {
    if repos.is_empty() {
        return None;
    }
    let token = token(account)?;
    let all: Vec<Runner> = each(repos, |r| runners(&token, account, r))?.into_iter().flatten().collect();
    let mut boxes = boxes(&known(), &all, &work(&token, account, &all));
    boxes.extend(setting("display_ci_vm").and_then(|s| vm(&s)));
    Some(json!({ "at": super::time::now_ms(), "boxes": boxes }))
}

/// What busy runners are at, by runner. One that can't be read is left out: that it
/// is busy is known all the same.
fn work(token: &str, account: &str, all: &[Runner]) -> HashMap<String, Value> {
    let mut repos: Vec<String> = all.iter().filter(|r| r.busy).map(|r| r.repo.clone()).collect();
    repos.sort();
    repos.dedup();
    let of = |repo: &str| {
        let runs = format!("repos/{account}/{repo}/actions/runs?status=in_progress&per_page=10");
        let ids = run::output(gh().args(["api", &runs, "--jq", ".workflow_runs[].id"]).env("GH_TOKEN", token));
        let shape = ".jobs[] | select(.status == \"in_progress\") | [.runner_name, .name, .started_at, ([.steps[] | select(.status == \"completed\")] | length), (.steps | length), ([.steps[] | select(.status == \"in_progress\") | .name][0] // \"\")] | @tsv";
        let jobs = |id: &str| ask(token, &format!("repos/{account}/{repo}/actions/runs/{id}/jobs?per_page=100"), shape);
        Some(ids.unwrap_or_default().lines().filter_map(jobs).flat_map(|out| at_work(&out)).collect::<Vec<_>>())
    };
    each(&repos, of).unwrap_or_default().into_iter().flatten().collect()
}

fn at_work(out: &str) -> Vec<(String, Value)> {
    let one = |line: &str| {
        let [runner, job, started, done, steps, step] = line.split('\t').collect::<Vec<_>>()[..] else { return None };
        let number = |n: &str| n.parse::<u64>().ok();
        let v = json!({
            "job": job, "step": step, "done": number(done)?, "steps": number(steps)?,
            "started": super::time::parse(started),
        });
        Some((runner.to_string(), v))
    };
    out.lines().filter_map(one).collect()
}

/// `state`: up, part (some runners are down), down.
fn boxes(known: &Boxes, all: &[Runner], work: &HashMap<String, Value>) -> Vec<Value> {
    known
        .iter()
        .filter_map(|(b, _)| {
            let here: Vec<&Runner> = all.iter().filter(|r| place(known, &r.name) == Some(b)).collect();
            if here.is_empty() {
                return None;
            }
            let up = here.iter().filter(|r| r.online).count();
            let state = match up {
                0 => "down",
                n if n < here.len() => "part",
                _ => "up",
            };
            let busy = || here.iter().filter(|r| r.online && r.busy);
            let jobs: Vec<&str> = busy().map(|r| r.repo.as_str()).collect();
            let at = |r: &&&Runner| {
                let mut v = work.get(&r.name).cloned().unwrap_or_else(|| json!({}));
                v["repo"] = r.repo.as_str().into();
                v
            };
            let work: Vec<Value> = busy().map(|r| at(&r)).collect();
            Some(json!({ "name": b, "state": state, "up": up, "total": here.len(), "jobs": jobs, "work": work }))
        })
        .collect()
}

/// A VM that is started when needed, so off is normal: on, off, or unknown when its
/// host does not answer.
fn vm(setting: &str) -> Option<Value> {
    let (name, rest) = setting.split_once('=')?;
    let [key, host, port] = rest.split(',').collect::<Vec<_>>()[..] else { return None };
    let port: u16 = port.trim().parse().ok()?;
    let out =
        run::output(ssh(key, host).arg(format!("nc -z -w 2 127.0.0.1 {port} >/dev/null 2>&1 && echo on || echo off")));
    let state = match out.as_deref().map(str::trim) {
        Some("on") => "on",
        Some("off") => "off",
        _ => "unknown",
    };
    Some(json!({ "name": name, "state": state }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runners_are_grouped_by_the_box_they_are_on() {
        let mut all = parse("one", "big-linux-one\tonline\ttrue\narm-one\tonline\tfalse\nm5-one\toffline\tfalse\n");
        all.extend(parse("two", "big-linux-two\toffline\tfalse\nbig-two\toffline\ttrue\n"));
        let step = json!({"job": "Linux", "step": "Test", "done": 3, "steps": 9, "started": 1000});
        let work =
            at_work("big-linux-one\tLinux\t1970-01-01T00:00:01Z\t3\t9\tTest\nbroken line\n").into_iter().collect();
        let mut at = step;
        at["repo"] = "one".into();
        assert_eq!(
            boxes(&listed("ARM=arm-,BIG=big-, VM = big-linux- ,bad,"), &all, &work),
            [
                json!({"name": "ARM", "state": "up", "up": 1, "total": 1, "jobs": [], "work": []}),
                json!({"name": "BIG", "state": "down", "up": 0, "total": 1, "jobs": [], "work": []}),
                json!({"name": "VM", "state": "part", "up": 1, "total": 2, "jobs": ["one"], "work": [at]}),
            ]
        );
    }

    #[test]
    fn a_machine_without_runners_is_shown_by_whether_it_answers() {
        let mut boxes = vec![json!({"name": "ARM", "state": "up"}), json!({"name": "VM", "state": "off"})];
        let asked = ["ARM", "MAC", "LOCKED", "OLD", "NEW"].map(String::from);
        let busy = Answer::Busy(usage("cpu 1\nram 1 2\n").unwrap());
        add_others(&mut boxes, &asked, |n| match n {
            "NEW" => None,
            "OLD" => Some(None),
            "LOCKED" => Some(Some(&Answer::Login)),
            _ => Some(Some(&busy)),
        });
        let got: Vec<_> = boxes.iter().map(|b| (b["name"].as_str().unwrap(), b["state"].as_str().unwrap())).collect();
        let want =
            [("ARM", "up"), ("MAC", "on"), ("LOCKED", "login"), ("OLD", "down"), ("NEW", "unknown"), ("VM", "off")];
        assert_eq!(got, want);
    }

    #[test]
    fn a_login_that_waits_for_a_person_is_not_a_machine_that_is_down() {
        assert!(wants_login("# Tailscale SSH requires an additional check.\n# To authenticate, visit: https://x\n"));
        assert!(wants_login("me@box: Permission denied (publickey,password).\n"));
        assert!(!wants_login("ssh: connect to host box port 22: Operation timed out\n"));
        assert!(!wants_login("sh: /x: Permission denied\n"));
        assert!(!wants_login(""));
    }

    #[test]
    fn one_repository_that_cannot_be_read_fails_the_whole_look() {
        let repos: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        assert_eq!(each(&repos, |r| Some(r.len())), Some(vec![1, 1, 1]));
        assert_eq!(each(&repos, |r| (r != "b").then_some(1)), None);
    }

    #[test]
    fn usage_from_linux_and_from_a_mac() {
        let got = usage("cpu 37\nram 4194304 16777216\ndisk 60 100\ndisk 98 100\ndisk 0 0\ndoing rsync\ndoing ninja\n")
            .unwrap();
        assert_eq!(got, Usage { cpu: 37, used: 4.0, total: 16.0, disk: Some(98), doing: Some("build") });
        let mac = "idle 90\nhw.memsize: 8589934592\nhw.pagesize: 4096\nPages wired down:   262144.\n\
            Pages purgeable:  10.\nAnonymous pages: 524298.\nPages occupied by compressor:  262144.\n";
        assert_eq!(usage(mac).unwrap(), Usage { cpu: 10, used: 4.0, total: 8.0, disk: None, doing: None });
        assert_eq!(usage(""), None);
        assert_eq!(usage("cpu 5\nram 1 0\n"), None);
        assert!(!PROBE.contains('\''));
    }
}
