//! Plan limits, read from Claude Code's own `/usage` report so this program
//! never touches the account's sign-in. Whatever limits the plan has are passed
//! on by name; none is assumed.

use super::{keep, run};
use crate::store::Locked;
use serde_json::{json, Value};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(5 * 60);
const RETRY: Duration = Duration::from_secs(60);

#[derive(Clone, Default)]
pub struct Limits(Arc<Mutex<Vec<Value>>>);

impl Limits {
    /// Refreshes in the background; a failed read keeps the last good one.
    pub fn watch(&self) {
        if let Some((Value::Array(old), _)) = keep::load("limits.json", Duration::from_secs(60 * 60)) {
            *self.0.locked() = old;
        }
        let shared = self.0.clone();
        std::thread::spawn(move || loop {
            let got = read();
            let wait = if got.is_empty() { RETRY } else { EVERY };
            if !got.is_empty() {
                keep::save("limits.json", &Value::Array(got.clone()));
                *shared.locked() = got;
            }
            std::thread::sleep(wait);
        });
    }

    pub fn once(&self) {
        *self.0.locked() = read();
    }

    pub fn json(&self) -> Value {
        Value::Array(self.0.locked().clone())
    }
}

fn read() -> Vec<Value> {
    // An empty folder and no settings: no project files, hooks, plugins or MCP
    // servers start, and no transcript is saved that would look like a session.
    let dir = std::env::temp_dir().join("temino-display");
    let _ = std::fs::create_dir_all(&dir);
    let home = std::env::var("HOME").unwrap_or_default();
    let mut cmd = Command::new(format!("{home}/.local/bin/claude"));
    cmd.args(["-p", "/usage", "--no-session-persistence", "--setting-sources", ""])
        .args(["--strict-mcp-config", "--mcp-config", r#"{"mcpServers":{}}"#])
        .current_dir(&dir)
        .env_remove("CLAUDECODE");
    run::output(&mut cmd).map_or(vec![], |o| parse(&o))
}

/// `Current week (Fable): 69% used · resets Dec 23 at 8am (America/Los_Angeles)`
fn parse(report: &str) -> Vec<Value> {
    report
        .lines()
        .filter_map(|l| {
            let (name, rest) = l.trim().strip_prefix("Current ")?.split_once(": ")?;
            let used: f64 = rest.split_once("% used")?.0.trim().parse().ok()?;
            let resets = rest.split_once("resets ").map_or("", |(_, r)| r.split(" (").next().unwrap_or("").trim());
            // "(America/Los_Angeles)": the clock that time is on.
            let zone =
                rest.rsplit_once('(').and_then(|(_, z)| z.split(')').next()).filter(|z| z.contains('/')).unwrap_or("");
            let name = match name {
                "week (all models)" => "WEEKLY".to_string(),
                n => match n.strip_prefix("week (").and_then(|n| n.strip_suffix(')')) {
                    Some(model) => format!("{} WEEKLY", model.to_uppercase()),
                    None => n.to_uppercase(),
                },
            };
            Some(json!({ "name": name, "used": used / 100.0, "resets": resets, "zone": zone }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_report() {
        let got = parse(
            "You are currently using your subscription\n\n\
             Current week (all models): 58% used · day 7 of 7 · resets Dec 23 at 8am (America/Los_Angeles)\n\
             Current week (Fable): 69% used · resets Dec 23 at 8am (America/Los_Angeles)\n\nLast 24h · 2110 requests",
        );
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], json!({"name":"WEEKLY","used":0.58,"resets":"Dec 23 at 8am","zone":"America/Los_Angeles"}));
        assert_eq!(got[1]["name"], "FABLE WEEKLY");
        assert!(parse("Error: not signed in").is_empty());
    }
}
