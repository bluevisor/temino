//! The sessions that are open on this Mac, from Claude Code's own list:
//! `~/.claude/sessions/<pid>.json`, one per running process.

use serde_json::Value;
use std::path::Path;

/// Finished longer ago than this, a session is idle and no longer waiting for you.
const RECENT: i64 = 60 * 60_000;

/// The program a session is of.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Agent {
    #[default]
    Claude,
    Codex,
    OpenCode,
}

impl Agent {
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::OpenCode => "opencode",
        }
    }
}

#[derive(Clone, Default)]
pub struct Open {
    pub agent: Agent,
    /// Its transcript, or a name in place of one; Claude Code's are looked up by id.
    pub path: Option<std::path::PathBuf>,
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
            ..Default::default()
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

/// Whether a process was started with an API key or for a cloud provider, so
/// that its use is billed and not the plan's. None if it could not be asked.
/// Only the yes or no is kept; the key is never stored or sent.
pub fn by_key(pid: i64) -> Option<bool> {
    let ask = |env: &[&str]| {
        let mut ps = std::process::Command::new("/bin/ps");
        ps.args(env).args(["-ww", "-o", "command=", "-p", &pid.to_string()]);
        super::run::output(&mut ps)
    };
    // The environment comes after the command line, where a prompt can say anything.
    let (line, all) = (ask(&[])?, ask(&["-E"])?);
    let env = all.trim_end().strip_prefix(line.trim_end())?;
    // None at all: the system hides it, as it does for its own programs.
    (!env.is_empty()).then(|| names_a_key(env))
}

fn names_a_key(env: &str) -> bool {
    let set = |name: &str| {
        let value = env.split_whitespace().find_map(|w| w.strip_prefix(name)?.strip_prefix('='));
        value.filter(|v| !v.is_empty())
    };
    let on = |name: &str| set(name).is_some_and(|v| !matches!(v, "0" | "false" | "no" | "off"));
    ["ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY"].iter().any(|k| set(k).is_some())
        || ["CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY"].iter().any(|k| on(k))
}

pub fn alive(pid: i64) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    // SAFETY: signal 0 sends nothing; it only asks whether the process exists.
    i32::try_from(pid).is_ok_and(|p| p > 0 && unsafe { kill(p, 0) } == 0)
}

/// All of them, newest prompt first so that cards hold their places while
/// work starts and stops, and how many are active. Over the cap, working ones
/// are kept, then the newest. The one you are in (`here`, a process) is always
/// among them.
pub fn order(mut all: Vec<Open>, now: i64, cap: usize, here: Option<i64>) -> (Vec<Open>, usize) {
    let count = all.iter().filter(|o| o.active(now)).count();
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
        assert!(names_a_key(" TERM=x ANTHROPIC_AUTH_TOKEN=abc A=b"));
        assert!(!names_a_key(" ANTHROPIC_API_KEY= ANTHROPIC_BASE_URL=http://x"));
        assert!(names_a_key(" CLAUDE_CODE_USE_BEDROCK=1"));
        assert!(!names_a_key(" CLAUDE_CODE_USE_VERTEX=0 CLAUDE_CODE_USE_POWERSHELL_TOOL=1"));
    }

    /// Not a test by itself: the one below runs it as another process.
    #[test]
    fn a_process_to_ask_about() {
        if std::env::var_os("TEMINO_TEST_WAIT").is_some() {
            std::thread::sleep(std::time::Duration::from_secs(20));
        }
    }

    #[test]
    fn a_key_in_the_environment_counts_and_one_in_the_command_line_does_not() {
        let asked = |arg: &str, key: Option<&str>| {
            let mut c = std::process::Command::new(std::env::current_exe().unwrap());
            c.args([
                "--exact",
                "display::open::tests::a_process_to_ask_about",
                "open::tests::a_process_to_ask_about",
                arg,
            ])
            .env("TEMINO_TEST_WAIT", "1")
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("ANTHROPIC_AUTH_TOKEN")
            .stdout(std::process::Stdio::null());
            if let Some(key) = key {
                c.env("ANTHROPIC_API_KEY", key);
            }
            let mut child = c.spawn().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(150));
            let said = by_key(child.id().into());
            child.kill().unwrap();
            child.wait().unwrap();
            said
        };
        assert_eq!(asked("say ANTHROPIC_API_KEY=x please", None), Some(false));
        assert_eq!(asked("hello", Some("x")), Some(true));
        assert_eq!(by_key(i64::MAX), None);
        // launchd is the system's own, and does not say.
        assert_eq!(by_key(1), None);
    }

    #[test]
    fn every_open_one_is_shown_and_working_ones_first_when_there_are_too_many() {
        let now = 100 * RECENT;
        let all = vec![
            open("long-run", "busy", now - 9 * RECENT, now - 9 * RECENT),
            open("days-old", "idle", now - 50 * RECENT, 0),
            open("just-done", "idle", now - 60_000, now - 120_000),
        ];
        let ids = |v: &[Open]| v.iter().map(|o| o.id.clone()).collect::<Vec<_>>();
        let (shown, n) = order(all.clone(), now, 6, None);
        assert_eq!((ids(&shown), n), (vec!["just-done".into(), "long-run".into(), "days-old".into()], 2));
        let (shown, n) = order(all.clone(), now, 1, None);
        assert_eq!((ids(&shown), n), (vec!["long-run".into()], 2));
        let mut old = open("looked-at", "idle", now - 50 * RECENT, 0);
        old.pid = 7;
        let (shown, n) = order([all, vec![old]].concat(), now, 1, Some(7));
        assert_eq!((ids(&shown), n), (vec!["looked-at".into()], 2));
    }
}
