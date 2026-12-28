//! The session's subagents: `<session>/subagents/**/agent-<id>.jsonl`, each with
//! an `agent-<id>.meta.json` that holds its label and whether it finished.

use super::session::Session;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const SHOWN: usize = 8;
/// How many finished ones are worth reading; a session can leave gigabytes.
const NEWEST: usize = 4;
/// Without a "finished" mark, silence this long means it was stopped.
const GONE: i64 = 10 * 60_000;

#[derive(Default)]
struct Agent {
    label: String,
    kind: String,
    finished: bool,
    len: u64,
    log: Session,
}

#[derive(Default)]
pub struct Agents {
    dir: PathBuf,
    all: HashMap<PathBuf, Agent>,
    total: usize,
}

#[derive(Default)]
pub struct List {
    pub running: usize,
    pub total: usize,
    pub list: Vec<Value>,
}

impl Agents {
    /// Reads what changed for the session whose transcript is `transcript`.
    pub fn refresh(&mut self, transcript: &Path) {
        let dir = transcript.with_extension("").join("subagents");
        if dir != self.dir {
            *self = Agents { dir: dir.clone(), ..Default::default() };
        }
        let mut files = Vec::new();
        find(&dir, 0, &mut files);
        self.total = files.len();
        files.sort_by_key(|f| std::cmp::Reverse(f.2));
        let live = SystemTime::now() - Duration::from_millis(GONE as u64);
        let read = files.into_iter().enumerate().filter(|(i, f)| *i < NEWEST || f.2 > live);
        for (_, (path, len, _)) in read {
            let a = self.all.entry(path.clone()).or_default();
            if a.label.is_empty() || !a.finished {
                a.meta(&path);
            }
            if a.len != len {
                a.len = len;
                a.log.follow_subagent(path);
                a.log.poll();
            }
        }
    }

    pub fn list(&self, now: i64) -> List {
        let mut paths: Vec<&PathBuf> = self.all.keys().collect();
        // A fixed order for ties, or rows would trade places on screen.
        paths.sort();
        let mut list: Vec<(&Agent, &str)> =
            paths.into_iter().map(|p| &self.all[p]).map(|a| (a, a.state(now))).collect();
        // Running ones first, then the newest.
        list.sort_by_key(|(a, state)| (*state != "running", -a.log.last_event()));
        let running = list.iter().filter(|(_, s)| *s == "running").count();
        List {
            running,
            total: self.total,
            list: list
                .iter()
                .take(SHOWN)
                .map(|(a, state)| {
                    let mut v = a.log.subagent_json(now);
                    v["name"] = json!(if a.label.is_empty() { &a.kind } else { &a.label });
                    v["kind"] = json!(a.kind);
                    v["state"] = json!(state);
                    v
                })
                .collect(),
        }
    }
}

impl Agent {
    fn meta(&mut self, transcript: &Path) {
        let Ok(b) = crate::limits::read_file(transcript.with_extension("meta.json"), crate::limits::SMALL_FILE) else {
            return;
        };
        let Ok(v) = serde_json::from_slice::<Value>(&b) else { return };
        let s = |k: &str| v[k].as_str().unwrap_or("").chars().take(90).collect::<String>();
        self.label = s("description");
        self.kind = s("agentType");
        // Written as a bool or as the text "true", depending on the version.
        self.finished = v["finished"].as_bool().unwrap_or(v["finished"] == "true");
    }

    fn state(&self, now: i64) -> &'static str {
        if self.finished || self.log.turn_over() {
            "done"
        } else if now - self.log.last_event() > GONE {
            "stopped"
        } else {
            "running"
        }
    }
}

fn find(dir: &Path, depth: u8, out: &mut Vec<(PathBuf, u64, SystemTime)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let (p, Ok(m)) = (e.path(), e.metadata()) else { continue };
        if m.is_dir() && depth < 3 {
            find(&p, depth + 1, out);
        } else if p.extension().is_some_and(|x| x == "jsonl")
            && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("agent-"))
        {
            out.push((p, m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_first_and_labels_only() {
        let root = std::env::temp_dir().join(format!("temino-agents-{}", std::process::id()));
        let dir = root.join("s1/subagents");
        std::fs::create_dir_all(&dir).unwrap();
        let line = |stop: &str| {
            format!(
                r#"{{"type":"assistant","isSidechain":true,"timestamp":"2026-12-23T07:00:10.000Z","message":{{"id":"m","model":"claude-haiku-5-5","stop_reason":"{stop}","usage":{{"input_tokens":1,"output_tokens":7}},"content":[{{"type":"tool_use","id":"t","name":"Bash","input":{{"command":"SECRET","description":"Count files"}}}}]}}}}"#
            ) + "\n"
        };
        std::fs::write(dir.join("agent-a.jsonl"), line("end_turn")).unwrap();
        std::fs::write(dir.join("agent-a.meta.json"), r#"{"description":"Old one","finished":true}"#).unwrap();
        std::fs::write(dir.join("agent-b.jsonl"), line("tool_use")).unwrap();
        std::fs::write(dir.join("agent-b.meta.json"), r#"{"description":"Live one","agentType":"Explore"}"#).unwrap();

        let mut a = Agents::default();
        a.refresh(&root.join("s1.jsonl"));
        let t = crate::display::time::parse("2026-12-23T07:00:20.000Z").unwrap();
        let v = a.list(t);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!((v.running, v.total), (1, 2));
        assert_eq!(v.list[0]["name"], "Live one");
        assert_eq!(v.list[0]["detail"], "Count files");
        assert_eq!(v.list[0]["model"], "HAIKU 5.5");
        assert_eq!(v.list[1]["state"], "done");
        assert!(!json!(v.list).to_string().contains("SECRET"));
        assert_eq!(a.list(t + GONE + 60_000).list[1]["state"], "stopped");
    }
}
