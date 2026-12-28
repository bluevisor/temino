//! The machines that build and test: are their runners up, and what are they on.
//! Repository names go out, job names and logs do not.
//!
//! - `display_ci`: the GitHub account (one `gh` is signed in to) whose runners to show.
//! - `display_ci_boxes`: `NAME=prefix,…`, top to bottom; a runner belongs to the box
//!   with the longest prefix its name starts with.
//! - `display_ci_vm`, optional: `NAME=key file,user@host,port`, a machine without
//!   runners that is on when that port is open on that host.

use super::{github::gh, keep, run};
use crate::store::Locked;
use serde_json::{json, Value};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(60);
/// Which repositories have runners changes rarely, and asking is a call for each.
const FIND: Duration = Duration::from_secs(60 * 60);

/// Name on the display and runner name prefix.
type Boxes = Vec<(String, String)>;

#[derive(Clone, Default)]
pub struct Ci(Arc<Mutex<Value>>);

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
            *self.0.locked() = old;
        }
        let shared = self.0.clone();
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
                if let Some(v) = read(&account, &repos) {
                    keep::save("ci.json", &v);
                    *shared.locked() = v;
                }
                std::thread::sleep(EVERY);
            }
        });
    }

    pub fn once(&self) {
        let v = account().and_then(|a| read(&a, &find(&a)?));
        *self.0.locked() = v.unwrap_or(Value::Null);
    }

    pub fn json(&self) -> Value {
        self.0.locked().clone()
    }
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
    let mut boxes = boxes(&known(), &all);
    boxes.extend(setting("display_ci_vm").and_then(|s| vm(&s)));
    Some(json!({ "at": super::time::now_ms(), "boxes": boxes }))
}

/// `state`: up, part (some runners are down), down.
fn boxes(known: &Boxes, all: &[Runner]) -> Vec<Value> {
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
            let jobs: Vec<&str> = here.iter().filter(|r| r.online && r.busy).map(|r| r.repo.as_str()).collect();
            Some(json!({ "name": b, "state": state, "up": up, "total": here.len(), "jobs": jobs }))
        })
        .collect()
}

/// A VM that is started when needed, so off is normal: on, off, or unknown when its
/// host does not answer.
fn vm(setting: &str) -> Option<Value> {
    let (name, rest) = setting.split_once('=')?;
    let [key, host, port] = rest.split(',').collect::<Vec<_>>()[..] else { return None };
    let port: u16 = port.trim().parse().ok()?;
    let out = run::output(
        Command::new("/usr/bin/ssh")
            .args(["-F", "/dev/null", "-i", key, "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none"])
            .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=6", "--", host])
            .arg(format!("nc -z -w 2 127.0.0.1 {port} >/dev/null 2>&1 && echo on || echo off")),
    );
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
        assert_eq!(
            boxes(&listed("ARM=arm-,BIG=big-, VM = big-linux- ,bad,"), &all),
            [
                json!({"name": "ARM", "state": "up", "up": 1, "total": 1, "jobs": []}),
                json!({"name": "BIG", "state": "down", "up": 0, "total": 1, "jobs": []}),
                json!({"name": "VM", "state": "part", "up": 1, "total": 2, "jobs": ["one"]}),
            ]
        );
    }

    #[test]
    fn one_repository_that_cannot_be_read_fails_the_whole_look() {
        let repos: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        assert_eq!(each(&repos, |r| Some(r.len())), Some(vec![1, 1, 1]));
        assert_eq!(each(&repos, |r| (r != "b").then_some(1)), None);
    }
}
