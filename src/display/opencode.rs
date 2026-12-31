//! OpenCode's sessions. Its windows share one server, and what they do is in that
//! server's database, `~/.local/share/opencode/opencode.db`, which is only ever
//! read here. A window does not say which session it shows, so it is taken to be
//! the one last looked at in its folder. No prompt, command or output is asked for.

use super::activity::HOUR;
use super::open::{Agent, Open};
use super::session::{self, Session};
use super::tasks::{self, Proc};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

type Stamp = [Option<SystemTime>; 2];

#[derive(Default)]
pub struct OpenCode {
    /// The sessions as last read. They stand when a read fails.
    known: Option<Vec<Value>>,
    stamp: Stamp,
    /// What was read of each, until it is taken.
    details: HashMap<String, (Stamp, Option<Session>)>,
}

impl OpenCode {
    pub fn list(&mut self, home: &Path, all: &[Proc], now: i64) -> Vec<Open> {
        let windows: Vec<(&Proc, PathBuf)> = all
            .iter()
            .filter(|p| p.terminal && p.name == "opencode")
            .filter_map(|p| Some((p, tasks::folder(p.pid)?)))
            .collect();
        if windows.is_empty() {
            *self = Self::default();
            return Vec::new();
        }
        let db = home.join(".local/share/opencode/opencode.db");
        let stamp = stamp(&db);
        if self.known.is_none() || stamp != self.stamp {
            if let Some(rows) = ask(&db, SESSIONS) {
                (self.known, self.stamp) = (Some(rows), stamp);
            }
        }
        let open = pair(&windows, self.known.as_deref());
        self.details.retain(|id, _| open.iter().any(|o| o.id == *id));
        for o in &open {
            if self.details.get(&o.id).is_some_and(|d| d.0 == stamp) {
                continue;
            }
            let row = self.known.iter().flatten().find(|r| r["id"] == o.id.as_str());
            if let Some((row, more)) = row.and_then(|r| Some((r, ask(&db, &details(&o.id, now)?)?))) {
                self.details.insert(o.id.clone(), (stamp, Some(session(row, &more, limit(home, row)))));
            }
        }
        open
    }

    /// Its session, if there is news of it since the last time.
    pub fn take(&mut self, id: &str) -> Option<Session> {
        self.details.get_mut(id)?.1.take()
    }
}

/// When the database or what is waiting to go into it last changed.
fn stamp(db: &Path) -> Stamp {
    let changed = |p: PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    [changed(db.into()), changed(db.with_extension("db-wal"))]
}

/// None when it can't be read, which is not the same as nothing in it.
fn ask(db: &Path, sql: &str) -> Option<Vec<Value>> {
    let mut c = Command::new("/usr/bin/sqlite3");
    let said = super::run::output(c.args(["-readonly", "-json", "-cmd", ".timeout 1000"]).arg(db).arg(sql))?;
    if said.trim().is_empty() {
        return Some(Vec::new());
    }
    serde_json::from_str(&said).ok()
}

const SESSIONS: &str = "select id, directory, title, model, time_created, time_busy, time_idle, \
    max(time_created, coalesce(time_viewed, 0), coalesce(time_busy, 0)) as looked, \
    tokens_input, tokens_output, tokens_cache_read, tokens_cache_write \
    from session_v2 where parent_id is null and time_archived is null order by looked desc limit 40";

/// Its newest reply, its tools of the last hour and how many there were before.
/// Of what a tool was given, only a file's path, of which the name is kept.
fn details(id: &str, now: i64) -> Option<String> {
    // It goes into the question as text.
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    // Lines that begin with a sign, but for the one that names the file.
    let patch = "json_extract(data, '$.state.metadata.files[0].patch')";
    let lines =
        |sign: char| format!("max(0, (length({patch}) - length(replace({patch}, char(10) || '{sign}', ''))) / 2 - 1)");
    let (adds, dels, from) = (lines('+'), lines('-'), now - HOUR);
    Some(format!(
        "select * from (select 'reply' as kind, time_created as at, null as tool, null as state, null as path, null as adds, null as dels, \
            json_extract(data, '$.tokens.input') + json_extract(data, '$.tokens.cache.read') + json_extract(data, '$.tokens.cache.write') as n, \
            json_extract(data, '$.time.firstToken') - json_extract(data, '$.time.created') as wait \
            from session_message where session_id = '{id}' and type = 'assistant' order by seq desc limit 40) \
         union all select 'count', 0, null, null, null, null, null, count(*), null from session_part where session_id = '{id}' and type = 'tool' \
         union all select 'replies', 0, null, null, null, null, null, count(*), null from session_message where session_id = '{id}' and type = 'assistant' \
         union all select * from (select 'tool', time_created, json_extract(data, '$.name'), json_extract(data, '$.state.status'), \
            json_extract(data, '$.state.input.path'), {adds}, {dels}, null, null \
            from session_part where session_id = '{id}' and type = 'tool' and time_created > {from} \
            order by time_created desc limit 2000)"
    ))
}

/// Each window with a session: in its folder, looked at since the window opened,
/// and no session twice. The window opened last gets the newest.
fn pair(windows: &[(&Proc, PathBuf)], known: Option<&[Value]>) -> Vec<Open> {
    let mut windows: Vec<_> = windows.iter().collect();
    windows.sort_by_key(|w| std::cmp::Reverse(w.0.started));
    let mut taken: Vec<&str> = Vec::new();
    let mut open = Vec::new();
    for (p, folder) in windows {
        let mut o = Open {
            agent: Agent::OpenCode,
            project: folder.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            pid: p.pid.into(),
            started: p.started,
            ..Default::default()
        };
        if let Some(known) = known {
            let n = |r: &Value, k: &str| r[k].as_i64().unwrap_or(0);
            let mine = |r: &&Value| {
                r["directory"].as_str().is_some_and(|d| Path::new(d) == folder)
                    && n(r, "looked") >= p.started
                    && r["id"].as_str().is_some_and(|id| !taken.contains(&id))
            };
            // Not used yet.
            let Some(r) = known.iter().find(mine) else { continue };
            o.id = r["id"].as_str().unwrap_or("").into();
            taken.push(r["id"].as_str().unwrap_or(""));
            o.name = r["title"].as_str().unwrap_or("").into();
            (o.prompted, o.since) = (n(r, "time_busy"), n(r, "time_idle").max(n(r, "time_created")));
            o.status = if o.prompted > n(r, "time_idle") { "busy" } else { "idle" }.into();
        } else {
            // The database could not be read, but the window is there.
            (o.id, o.name) = (format!("opencode{}", p.pid), "OpenCode".into());
            o.since = p.started;
        }
        o.path = Some(Path::new("/opencode").join(&o.id));
        open.push(o);
    }
    open
}

/// What the model holds, from the settings; one that isn't there stays unknown.
fn limit(home: &Path, row: &Value) -> u64 {
    let Some(model) = model(row) else { return 0 };
    let (maker, id) = (model["providerID"].as_str().unwrap_or(""), model["id"].as_str().unwrap_or(""));
    let read = |file: PathBuf| {
        let text = crate::limits::read_file(file, crate::limits::CLAUDE_CONFIG).ok()?;
        serde_json::from_slice::<Value>(&text).ok()
    };
    let set = read(home.join(".config/opencode/opencode.json"));
    let set = set.and_then(|v| v["provider"][maker]["models"][id]["limit"]["context"].as_u64());
    // The makers' own numbers, which OpenCode keeps a copy of.
    let table = || read(home.join(".cache/opencode/models.json"))?[maker]["models"][id]["limit"]["context"].as_u64();
    set.or_else(table).unwrap_or(0)
}

fn model(row: &Value) -> Option<Value> {
    serde_json::from_str(row["model"].as_str()?).ok()
}

/// A session as it is now, from its row and what was asked besides.
fn session(row: &Value, more: &[Value], window: u64) -> Session {
    let n = |v: &Value, k: &str| v[k].as_i64().unwrap_or(0);
    let mut s = Session::default();
    s.window = window;
    if let Some(m) = model(row) {
        s.model = m["id"].as_str().unwrap_or("").into();
        s.effort = m["variant"].as_str().unwrap_or("").into();
    }
    s.cwd = row["directory"].as_str().unwrap_or("").into();
    s.seen(n(row, "time_created"));
    let of = |kind: &'static str| more.iter().filter(move |v| v["kind"] == kind);
    // The newest that has been counted: one still going has no tokens yet.
    let counted = of("reply").filter(|v| n(v, "n") > 0).max_by_key(|v| n(v, "at"));
    s.context = counted.map_or(0, |v| n(v, "n") as u64);
    let mut replies: Vec<_> = of("reply").collect();
    replies.sort_by_key(|v| n(v, "at"));
    for r in replies {
        s.seen(n(r, "at"));
        if n(r, "wait") > 0 {
            s.waited(n(r, "wait"));
        }
    }
    let mut tools: Vec<_> = of("tool").collect();
    tools.sort_by_key(|v| n(v, "at"));
    let busy = n(row, "time_busy") > n(row, "time_idle");
    if busy {
        s.begin(n(row, "time_busy"));
    } else {
        s.end(n(row, "time_idle").max(n(row, "time_created")));
    }
    for t in tools {
        let name = known(t["tool"].as_str().unwrap_or(""));
        let at = n(t, "at");
        s.seen(at);
        s.did(at, session::kind(name), t["state"] == "error");
        s.edited(at, n(t, "adds") as u64, n(t, "dels") as u64);
        if busy && at >= n(row, "time_busy") && !matches!(t["state"].as_str(), Some("completed" | "error")) {
            let what = session::describe(name, &json!({ "file_path": t["path"] }));
            s.running.push((String::new(), name.into(), what, at));
        }
    }
    let count = |kind| of(kind).map(|v| n(v, "n") as u64).sum::<u64>();
    s.tools = count("count");
    s.requests = count("replies") as usize;
    let used = |k: &str| row[k].as_u64().unwrap_or(0);
    let all = ["tokens_input", "tokens_output", "tokens_cache_write", "tokens_cache_read"].map(used);
    s.messages.insert(String::new(), all);
    s
}

/// Claude Code's name for a tool that does the same.
fn known(tool: &str) -> &'static str {
    match tool {
        "shell" | "bash" | "execute" => "Bash",
        "read" | "list" => "Read",
        "grep" | "glob" => "Grep",
        "edit" | "patch" => "Edit",
        "write" => "Write",
        "subagent" | "task" => "Agent",
        "websearch" => "WebSearch",
        "webfetch" => "WebFetch",
        "question" => "AskUserQuestion",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(pid: i32, started: i64) -> Proc {
        Proc { pid, parent: 1, started, name: "opencode".into(), terminal: true }
    }
    fn row(id: &str, folder: &str, looked: i64, busy: i64, idle: i64) -> Value {
        json!({"id": id, "directory": folder, "title": id, "looked": looked, "time_created": 1, "time_busy": busy, "time_idle": idle})
    }

    #[test]
    fn a_window_shows_the_session_last_looked_at_in_its_folder() {
        let (a, b, c) = (window(1, 100), window(2, 200), window(3, 900));
        let windows = [(&a, "/x/app".into()), (&b, "/x/app".into()), (&c, "/x/app".into())];
        let known = [
            row("other", "/x/web", 800, 0, 800),
            row("new", "/x/app", 700, 700, 650),
            row("old", "/x/app", 150, 120, 150),
            row("past", "/x/app", 90, 80, 90),
        ];
        let got = pair(&windows, Some(&known));
        let got: Vec<_> = got.iter().map(|o| (o.pid, o.id.as_str(), o.status.as_str())).collect();
        // The third was opened after the last look at any of them: not used yet.
        assert_eq!(got, [(2, "new", "busy"), (1, "old", "idle")]);
        // Not read is not empty: the windows are still open.
        assert_eq!(pair(&windows, None).len(), 3);
        assert_eq!(pair(&windows, Some(&[])).len(), 0);
    }

    #[test]
    fn a_session_is_handed_over_once_and_never_as_an_empty_one() {
        let mut o = OpenCode::default();
        o.details.insert("a".into(), ([None; 2], Some(Session::default())));
        assert!(o.take("a").is_some());
        assert!(o.take("a").is_none() && o.take("b").is_none());
    }

    #[test]
    fn the_questions_fit_the_database_and_its_answers_make_a_session() {
        let dir = std::env::temp_dir().join(format!("temino-opencode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("opencode.db");
        let make = "create table session_v2 (id, directory, title, model, parent_id, time_archived, time_created, time_busy, time_idle, time_viewed, \
              tokens_input, tokens_output, tokens_cache_read, tokens_cache_write);
            create table session_message (session_id, type, seq, time_created, data);
            create table session_part (session_id, type, time_created, data);
            insert into session_v2 values ('ses_a', '/x/app', 'A title', '{\"id\":\"Qwen4-35B\",\"providerID\":\"p\",\"variant\":\"high\"}', null, null, 1000, 5000, 4000, 4000, 10, 20, 30, 0);
            insert into session_v2 values ('ses_b', '/x/app', 'Its subagent', null, 'ses_a', null, 1000, 5000, 4000, 9000, 0, 0, 0, 0);
            insert into session_message values ('ses_a', 'assistant', 1, 2000, '{\"time\":{\"created\":2000,\"firstToken\":2700},\"tokens\":{\"input\":5,\"cache\":{\"read\":90,\"write\":5}}}');
            insert into session_message values ('ses_a', 'assistant', 2, 5000, '{\"time\":{\"created\":5000}}');
            insert into session_part values ('ses_a', 'tool', 2100, '{\"name\":\"shell\",\"state\":{\"status\":\"error\",\"input\":{\"command\":\"SECRET\"},\"metadata\":{\"files\":[{\"patch\":\"I\\n--- a\\n+++ a\\n@@\\n-SECRET\\n+b\\n+c\"}]}}}');
            insert into session_part values ('ses_a', 'text', 2200, '{\"text\":\"SECRET\"}');
            insert into session_part values ('ses_a', 'tool', 5100, '{\"name\":\"edit\",\"state\":{\"status\":\"running\",\"input\":{\"path\":\"/x/private/y.rs\",\"newString\":\"SECRET\"}}}');";
        assert!(Command::new("/usr/bin/sqlite3").arg(&db).arg(make).status().unwrap().success());
        let rows = ask(&db, SESSIONS).unwrap();
        assert_eq!(rows.len(), 1, "a subagent is no session of its own");
        let more = ask(&db, &details("ses_a", 5200).unwrap()).unwrap();
        let s = session(&rows[0], &more, 160_000).told("/x".into());
        assert_eq!(s.own_status(5200), ("EDITING", "y.rs".into(), 5100));
        let card = s.card(5200, None);
        assert_eq!((&card["brand"], &card["context"]), (&json!("qwen"), &json!(100)));
        assert_eq!(card["act"]["f"].as_array().unwrap().iter().filter_map(Value::as_u64).sum::<u64>(), 1);
        assert_eq!((&card["add"], &card["del"]), (&json!(2), &json!(1)));
        let v = s.json(5200);
        let v = &v["session"];
        assert_eq!((&v["in"], &v["out"], &v["tools"], &v["requests"]), (&json!(40), &json!(20), &json!(2), &json!(2)));
        assert_eq!((&v["wait_p50"], &v["effort"]), (&json!(700), &json!("high")));
        let sent = format!("{rows:?}{more:?}{card}{v}");
        assert!(!sent.contains("SECRET"), "{sent}");
        assert!(!format!("{card}{v}").contains("private"));
        assert_eq!(ask(&dir.join("none.db"), SESSIONS), None);
        assert_eq!(details("a'; drop table x", 0), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
