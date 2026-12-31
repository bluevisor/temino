//! Codex's sessions. It keeps no list of the open ones, but each running Codex
//! holds its session's transcript open, or the server it goes through does: `~/.codex/sessions/…/rollout-….jsonl`.
//! Its lines are put into the same terms as Claude Code's (see `session.rs`), and
//! the same goes for what is never taken from them: prompts, commands and output.

use super::open::{Agent, Open};
use super::session::Session;
use super::tasks::{self, Proc};
use super::{tally, time};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The ones used so far: a new Codex has no transcript before its first prompt.
pub fn list(all: &[Proc]) -> Vec<Open> {
    let windows: Vec<&Proc> = all.iter().filter(|p| p.terminal && p.name == "codex").collect();
    if windows.is_empty() {
        return Vec::new();
    }
    // A window works by itself, or through a server that all of them share and
    // that then holds the transcripts.
    let servers = all.iter().filter(|p| !p.terminal && p.name == "codex");
    let shared: Vec<Log> = servers.flat_map(|p| logs(p.pid)).collect();
    let windows = windows.into_iter().map(|p| (p, tasks::folder(p.pid).unwrap_or_default(), logs(p.pid)));
    pair(windows.collect(), &shared)
}

/// A transcript some Codex holds open.
#[derive(Clone)]
struct Log {
    path: PathBuf,
    folder: PathBuf,
    written: i64,
}

fn logs(pid: i32) -> Vec<Log> {
    tally::files(pid).into_iter().filter(|f| id(f).is_some()).filter_map(log).collect()
}

/// None for a subagent's, and for one of another front end, such as an editor.
fn log(path: PathBuf) -> Option<Log> {
    let mut line = Vec::new();
    let file = std::fs::File::open(&path).ok()?;
    let written = file.metadata().and_then(|m| m.modified()).ok()?;
    let written = written.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
    crate::limits::read_whole_line(&mut std::io::BufReader::new(file), &mut line, crate::limits::TRANSCRIPT_LINE)
        .ok()?;
    let first = &serde_json::from_slice::<Value>(&line).ok()?["payload"];
    let own =
        !first["source"].is_object() && first["thread_source"] != "subagent" && first["originator"] == "codex-tui";
    own.then(|| Some(Log { folder: first["cwd"].as_str()?.into(), path, written }))?
}

/// Each window with its transcript: the one it holds itself, else the server's
/// for its folder that was written to since the window opened. None twice, and
/// the window opened last gets the newest.
fn pair(mut windows: Vec<(&Proc, PathBuf, Vec<Log>)>, shared: &[Log]) -> Vec<Open> {
    windows.sort_by_key(|w| std::cmp::Reverse(w.0.started));
    let mut taken: Vec<PathBuf> = Vec::new();
    let mut open = Vec::new();
    for (p, folder, own) in windows {
        let theirs = shared.iter().filter(|l| l.folder == folder && l.written >= p.started);
        let newest = own.iter().max_by_key(|l| l.written);
        let newest = newest.or_else(|| theirs.filter(|l| !taken.contains(&l.path)).max_by_key(|l| l.written));
        let Some((path, id)) = newest.and_then(|l| Some((l.path.clone(), id(&l.path)?))) else { continue };
        taken.push(path.clone());
        open.push(Open {
            agent: Agent::Codex,
            name: title(&path, &id).unwrap_or_default(),
            id,
            project: folder.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            pid: p.pid.into(),
            started: p.started,
            path: Some(path),
            ..Default::default()
        });
    }
    open
}

/// The session a transcript is of: `rollout-<date>T<time>-<id>.jsonl`.
pub fn id(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.strip_prefix("rollout-")?.strip_suffix(".jsonl")?;
    name.get(20..).filter(|id| id.len() == 36).map(String::from)
}

/// The name Codex gave it, from its index, where the newest line counts.
fn title(path: &Path, id: &str) -> Option<String> {
    let home = path.ancestors().find(|p| p.file_name().is_some_and(|n| n == "sessions"))?.parent()?;
    let index = crate::limits::read_file(home.join("session_index.jsonl"), crate::limits::SMALL_FILE).ok()?;
    let index = String::from_utf8_lossy(&index);
    let mine = index.lines().rev().filter(|l| l.contains(id)).filter_map(|l| serde_json::from_str::<Value>(l).ok());
    mine.filter(|v| v["id"] == id).find_map(|v| v["thread_name"].as_str().map(String::from))
}

/// One line of a transcript.
pub fn event(s: &mut Session, v: &Value) {
    let ts = v["timestamp"].as_str().and_then(time::parse).unwrap_or(0);
    let p = &v["payload"];
    let text = |v: &Value| v.as_str().filter(|t| !t.is_empty()).map(String::from);
    match (v["type"].as_str().unwrap_or(""), p["type"].as_str().unwrap_or("")) {
        ("session_meta", _) => {
            s.seen(ts);
            s.cwd = text(&p["cwd"]).unwrap_or_default();
            s.branch = text(&p["git"]["branch"]).unwrap_or_default();
        }
        ("turn_context", _) => set(s, text(&p["cwd"]), text(&p["model"]), text(&p["effort"])),
        ("event_msg", "thread_settings_applied") => {
            let t = &p["thread_settings"];
            set(s, text(&t["cwd"]), text(&t["model"]), text(&t["reasoning_effort"]));
        }
        ("event_msg", "task_started") => {
            s.seen(ts);
            s.begin(ts);
        }
        ("event_msg", "task_complete" | "turn_aborted") => {
            s.seen(ts);
            s.end(ts);
            if let Some(ms) = p["time_to_first_token_ms"].as_i64() {
                s.waited(ms);
            }
        }
        ("event_msg", "token_count") => count(s, p),
        ("event_msg", "item_completed") => item(s, &p["item"], ts),
        ("response_item", "function_call" | "custom_tool_call" | "local_shell_call") => {
            s.seen(ts);
            let name = known(p["name"].as_str().unwrap_or("shell"));
            s.running.push((text(&p["call_id"]).unwrap_or_default(), name.into(), String::new(), ts));
        }
        ("response_item", "function_call_output" | "custom_tool_call_output") => {
            s.seen(ts);
            s.running.retain(|t| p["call_id"] != t.0.as_str());
        }
        _ => {}
    }
}

fn set(s: &mut Session, cwd: Option<String>, model: Option<String>, effort: Option<String>) {
    for (to, new) in [(&mut s.cwd, cwd), (&mut s.model, model), (&mut s.effort, effort)] {
        if let Some(new) = new {
            *to = new;
        }
    }
}

/// Its cached tokens are among the input; here they are apart.
fn count(s: &mut Session, p: &Value) {
    // Which plan pays, when one does.
    if let Some(plan) = p["rate_limits"]["plan_type"].as_str() {
        s.plan = plan.to_uppercase();
    }
    let info = &p["info"];
    let n = |k: &str| info["last_token_usage"][k].as_u64().unwrap_or(0);
    let Some(total) = info["total_token_usage"]["total_tokens"].as_u64() else { return };
    s.window = info["model_context_window"].as_u64().unwrap_or(0);
    let (read, write) = (n("cached_input_tokens"), n("cache_write_input_tokens"));
    // The same count can be told twice; the total so far tells them apart.
    let input = n("input_tokens").saturating_sub(read + write);
    s.add(total.to_string(), [input, n("output_tokens"), write, read]);
}

/// Something it did, told when it is over. Commands run inside one tool, so
/// this is where they are counted.
fn item(s: &mut Session, item: &Value, ts: i64) {
    let kind = match item["type"].as_str().unwrap_or("") {
        "CommandExecution" => match item["parsed_cmd"][0]["type"].as_str() {
            Some("read" | "search" | "list_files") => 'r',
            _ => 'x',
        },
        "FileChange" => 'e',
        "ImageView" => 'r',
        "WebSearch" => 's',
        "McpToolCall" | "Extension" => 'w',
        _ => return,
    };
    s.did(ts, kind, item["status"] == "failed");
    if kind == 'e' {
        let changes = item["changes"].as_object();
        let (mut add, mut del) = (0, 0);
        for l in changes.into_iter().flatten().filter_map(|c| c.1["unified_diff"].as_str()).flat_map(str::lines) {
            add += u64::from(l.starts_with('+'));
            del += u64::from(l.starts_with('-'));
        }
        s.edited(ts, add, del);
    }
}

/// Claude Code's name for a tool that does the same.
fn known(tool: &str) -> &'static str {
    match tool {
        "exec" | "exec_command" | "shell" | "shell_command" | "write_stdin" | "wait" => "Bash",
        "apply_patch" => "Edit",
        "view_image" => "Read",
        "web_search" => "WebSearch",
        "spawn_agent" | "wait_agent" => "Agent",
        "request_user_input" => "AskUserQuestion",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(sec: u32, kind: &str, payload: Value) -> Value {
        json!({"timestamp": format!("2026-12-30T03:00:{sec:02}.000Z"), "type": kind, "payload": payload})
    }

    #[test]
    fn a_turn_from_prompt_to_answer() {
        let at = |sec: u32| time::parse(&format!("2026-12-30T03:00:{sec:02}.000Z")).unwrap();
        let mut s = Session::default().told("/x".into());
        let mut hear = |l: Value| {
            event(&mut s, &l);
            (s.own_status(at(30)), s.card(at(30), None))
        };
        hear(line(1, "session_meta", json!({"cwd": "/Users/me/private/app", "source": "cli"})));
        hear(line(2, "turn_context", json!({"model": "gpt-6.3-astra", "effort": "high"})));
        assert_eq!(hear(line(3, "event_msg", json!({"type": "task_started"}))).0 .0, "THINKING");
        let call = json!({"type": "custom_tool_call", "name": "exec", "call_id": "a", "input": "SECRET"});
        assert_eq!(hear(line(4, "response_item", call)).0, ("EXECUTING", String::new(), at(4)));
        let ran = |status: &str| json!({"type": "item_completed", "item": {"type": "CommandExecution", "status": status, "command": ["SECRET"], "parsed_cmd": [{"type": "unknown"}]}});
        hear(line(5, "event_msg", ran("completed")));
        hear(line(6, "event_msg", ran("failed")));
        let patch = json!({"type": "item_completed", "item": {"type": "FileChange", "status": "completed",
            "changes": {"/Users/me/private/x": {"type": "update", "unified_diff": "@@ -1 +1,2 @@\n-SECRET\n+a\n+b"}}}});
        hear(line(7, "event_msg", patch));
        let out = json!({"type": "custom_tool_call_output", "call_id": "a", "output": "SECRET"});
        assert_eq!(hear(line(8, "response_item", out)).0 .0, "THINKING");
        let tokens = json!({"type": "token_count", "rate_limits": {"plan_type": "team"}, "info": {
            "total_token_usage": {"total_tokens": 900}, "model_context_window": 258400,
            "last_token_usage": {"input_tokens": 100, "cached_input_tokens": 90, "output_tokens": 7}}});
        hear(line(9, "event_msg", tokens.clone()));
        hear(line(9, "event_msg", tokens));
        let done = json!({"type": "task_complete", "time_to_first_token_ms": 1500, "last_agent_message": "SECRET"});
        let (status, card) = hear(line(10, "event_msg", done));
        assert_eq!(status, ("YOUR TURN", String::new(), at(10)));
        // One that ran on in the background ends later: still the same turn's end.
        assert_eq!(hear(line(20, "event_msg", ran("completed"))).0 .2, at(10));
        assert_eq!((&card["brand"], &card["model"]), (&json!("openai"), &json!("GPT ASTRA 6.3")));
        assert_eq!((&card["context"], &card["add"], &card["del"]), (&json!(100), &json!(2), &json!(1)));
        assert_eq!((s.window(&Default::default()), s.plan.as_str()), (258_400, "TEAM"));
        let v = s.json(at(30));
        assert_eq!((&v["session"]["in"], &v["session"]["out"]), (&json!(100), &json!(7)), "told twice, counted once");
        assert_eq!((&v["session"]["tools"], &v["session"]["wait_p50"]), (&json!(4), &json!(1500)));
        let sent = format!("{card}{v}");
        assert!(!sent.contains("SECRET") && !sent.contains("private"), "{sent}");
    }

    #[test]
    fn a_window_finds_its_transcript_with_the_server_when_it_holds_none() {
        let window = |pid, started| Proc { pid, parent: 1, started, name: "codex".into(), terminal: true };
        let log = |n: u32, folder: &str, written| Log {
            path: format!("/c/sessions/rollout-2026-12-30T18-31-56-01a2c9f0-950a-75e3-9a24-3e1971e7e8{n:02}.jsonl")
                .into(),
            folder: folder.into(),
            written,
        };
        let (alone, a, b, new) = (window(1, 100), window(2, 200), window(3, 300), window(4, 900));
        let app = || PathBuf::from("/x/app");
        let windows = vec![
            (&alone, app(), vec![log(1, "/x/app", 150)]),
            (&a, app(), vec![]),
            (&b, app(), vec![]),
            (&new, app(), vec![]),
        ];
        let shared = [log(2, "/x/app", 400), log(3, "/x/app", 800), log(4, "/x/web", 850), log(5, "/x/app", 120)];
        let got: Vec<_> = pair(windows, &shared).iter().map(|o| (o.pid, o.id[34..].to_string())).collect();
        // The fourth was opened after the last word in any of them: not used yet.
        assert_eq!(got, [(3, "03".into()), (2, "02".into()), (1, "01".into())]);
    }

    #[test]
    fn the_transcript_names_the_session_and_the_index_its_title() {
        let dir = std::env::temp_dir().join(format!("temino-codex-{}", std::process::id()));
        let day = dir.join("sessions/2026/12/30");
        std::fs::create_dir_all(&day).unwrap();
        let uuid = "01a2c4b4-de16-7871-bb38-1c8de78d2fac";
        let path = day.join(format!("rollout-2026-12-29T18-08-37-{uuid}.jsonl"));
        assert_eq!(id(&path).as_deref(), Some(uuid));
        assert_eq!(id(Path::new("/x/rollout-short.jsonl")), None);
        let index = format!("{{\"id\":\"{uuid}\",\"thread_name\":\"Old\"}}\n{{\"id\":\"{uuid}\",\"thread_name\":\"New\"}}\n{{\"id\":\"other\",\"thread_name\":\"{uuid}\"}}\n");
        std::fs::write(dir.join("session_index.jsonl"), index).unwrap();
        assert_eq!(title(&path, uuid).as_deref(), Some("New"));
        for (source, from, is) in [
            (json!("cli"), "codex-tui", true),
            (json!({"subagent": {}}), "codex-tui", false),
            (json!("vscode"), "Codex Desktop", false),
        ] {
            let first = line(0, "session_meta", json!({"source": source, "originator": from, "cwd": "/x/app"}));
            std::fs::write(&path, format!("{first}\n")).unwrap();
            assert_eq!(log(path.clone()).is_some_and(|l| l.folder == Path::new("/x/app")), is, "{source} {from}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
