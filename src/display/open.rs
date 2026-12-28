//! The sessions that are open on this Mac, from Claude Code's own list:
//! `~/.claude/sessions/<pid>.json`, one per running process.

use serde_json::Value;
use std::path::Path;

/// A finished session stays on the screen this long after its last activity.
const RECENT: i64 = 60 * 60_000;

#[derive(Clone, Default)]
pub struct Open {
    pub id: String,
    pub name: String,
    pub project: String,
    pub status: String,
    /// When the status last changed.
    pub since: i64,
    pub prompted: i64,
    pub pid: i64,
    pub started: i64,
}

impl Open {
    fn parse(v: &Value) -> Option<Open> {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        Some(Open {
            id: v["sessionId"].as_str()?.to_string(),
            name: s("name"),
            project: s("cwd").rsplit('/').next().unwrap_or("").to_string(),
            status: s("status"),
            since: v["statusUpdatedAt"].as_i64().unwrap_or(0),
            prompted: v["promptedAt"].as_i64().unwrap_or(0),
            pid: v["pid"].as_i64().unwrap_or(0),
            started: v["startedAt"].as_i64().unwrap_or(0),
        })
    }

    pub fn working(&self) -> bool {
        self.status == "busy"
    }

    pub fn active(&self, now: i64) -> bool {
        self.working() || now - self.since.max(self.prompted) < RECENT
    }
}

pub fn list(claude: &Path) -> Vec<Open> {
    let Ok(dir) = std::fs::read_dir(claude.join("sessions")) else { return Vec::new() };
    dir.flatten()
        .map(|e| e.path())
        // The folder also holds .key files; those are never opened.
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| {
            let v: Value =
                serde_json::from_slice(&crate::limits::read_file(p, crate::limits::SMALL_FILE).ok()?).ok()?;
            // A crash leaves the file behind.
            alive(v["pid"].as_i64()?).then(|| Open::parse(&v))?
        })
        .collect()
}

/// Whether a process was started with an API key, so that its use is billed and
/// not the plan's. Only the yes or no is kept; the key is never stored or sent.
pub fn has_api_key(pid: i64) -> bool {
    let mut ps = std::process::Command::new("/bin/ps");
    ps.args(["-E", "-ww", "-o", "command=", "-p", &pid.to_string()]);
    super::run::output(&mut ps).is_some_and(|env| names_api_key(&env))
}

fn names_api_key(env: &str) -> bool {
    ["ANTHROPIC_AUTH_TOKEN=", "ANTHROPIC_API_KEY="]
        .iter()
        .any(|k| env.split_whitespace().any(|w| w.strip_prefix(k).is_some_and(|v| !v.is_empty())))
}

pub fn alive(pid: i64) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    // SAFETY: signal 0 sends nothing; it only asks whether the process exists.
    i32::try_from(pid).is_ok_and(|p| p > 0 && unsafe { kill(p, 0) } == 0)
}

/// The active ones, newest prompt first so that cards hold their places while
/// work starts and stops. Over the cap, working ones are kept. The one you are
/// in (`here`, a process) is always among them.
pub fn active(mut all: Vec<Open>, now: i64, cap: usize, here: Option<i64>) -> (Vec<Open>, usize) {
    all.retain(|o| o.active(now) || Some(o.pid) == here);
    let count = all.len();
    all.sort_by_key(|o| (Some(o.pid) != here, !o.working(), -o.prompted.max(o.since)));
    all.truncate(cap);
    all.sort_by(|a, b| (b.prompted, &b.id).cmp(&(a.prompted, &a.id)));
    (all, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(id: &str, status: &str, since: i64, prompted: i64) -> Open {
        Open { id: id.into(), status: status.into(), since, prompted, ..Default::default() }
    }

    #[test]
    fn an_empty_key_is_no_key() {
        assert!(names_api_key("claude --resume TERM=x ANTHROPIC_AUTH_TOKEN=abc A=b"));
        assert!(!names_api_key("claude ANTHROPIC_API_KEY= ANTHROPIC_BASE_URL=http://x"));
    }

    #[test]
    fn working_always_and_finished_for_an_hour() {
        let now = 100 * RECENT;
        let all = vec![
            open("long-run", "busy", now - 9 * RECENT, now - 9 * RECENT),
            open("days-old", "idle", now - 50 * RECENT, 0),
            open("just-done", "idle", now - 60_000, now - 120_000),
        ];
        let ids = |v: &[Open]| v.iter().map(|o| o.id.clone()).collect::<Vec<_>>();
        let (shown, n) = active(all.clone(), now, 6, None);
        assert_eq!((ids(&shown), n), (vec!["just-done".into(), "long-run".into()], 2));
        let (shown, n) = active(all.clone(), now, 1, None);
        assert_eq!((ids(&shown), n), (vec!["long-run".into()], 2));
        let mut old = open("looked-at", "idle", now - 50 * RECENT, 0);
        old.pid = 7;
        let (shown, n) = active([all, vec![old]].concat(), now, 1, Some(7));
        assert_eq!((ids(&shown), n), (vec!["looked-at".into()], 3));
    }
}
