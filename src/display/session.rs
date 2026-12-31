//! Follows one transcript and keeps what the dashboard shows about it.

use super::activity::{Activity, HOUR};
use super::open::{Agent, Open};
use super::time;
use super::window::Windows;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufReader, Seek, SeekFrom};
use std::path::PathBuf;

/// How much of a long transcript is enough for a card and its last hour.
const TAIL: u64 = 12 << 20;

#[derive(Default)]
pub struct Session {
    path: Option<PathBuf>,
    /// Codex's transcript, not Claude Code's.
    codex: bool,
    /// A subagent's transcript, where every line is marked as a side chain.
    side: bool,
    /// Read from the first line, so the totals are right.
    whole: bool,
    offset: u64,
    title: String,
    pub(super) cwd: String,
    pub(super) branch: String,
    pub(super) model: String,
    pub(super) effort: String,
    /// What pays for it, and the tokens it holds, where the session itself says so.
    pub(super) plan: String,
    pub(super) window: u64,
    /// When ultracode was switched on, or 0. It ends with the process.
    ultracode: i64,
    /// The newest reply came through an API gateway: Anthropic's own service
    /// gives each one a request id.
    gateway: bool,
    /// Whether the newest request was paid by the account signed in to, as Claude
    /// Code notes with each one; None before the first (or from an old version).
    login: Option<bool>,
    started: i64,
    last_event: i64,
    /// Tools running now: id, name, detail, start.
    pub(super) running: Vec<(String, String, String, i64)>,
    pub(super) tools: u64,
    turn_over: bool,
    /// When the last turn began and ended, where the transcript tells.
    begun: i64,
    ended: i64,
    act: Activity,
    /// Per message: input, output, cache write, cache read. One message spans
    /// several lines that repeat its usage, so later lines replace earlier ones.
    pub(super) messages: HashMap<String, [u64; 4]>,
    /// How many there were, when they are not all in `messages`.
    pub(super) requests: usize,
    /// What the newest request sent, as Claude Code counts it: not the reply.
    pub(super) context: u64,
    /// The context after each reply, for the trend line.
    trend: Vec<u64>,
    asked: Option<i64>,
    waits: VecDeque<i64>,
}

impl Session {
    /// `whole` reads everything; otherwise only the end of a long transcript.
    /// Once read whole, it stays so.
    pub fn follow(&mut self, path: PathBuf, whole: bool) {
        if self.path.as_ref() != Some(&path) || (whole && !self.whole) {
            let len = std::fs::metadata(&path).map_or(0, |m| m.len());
            // The first line after a jump is cut off and fails to parse.
            let offset = if whole { 0 } else { len.saturating_sub(TAIL) };
            let codex = super::codex::id(&path).is_some();
            *self = Session { path: Some(path), codex, offset, whole: offset == 0, ..Default::default() };
        }
    }

    /// One that was put together from elsewhere, under a name of its own.
    pub fn told(self, name: PathBuf) -> Session {
        Session { path: Some(name), whole: true, ..self }
    }

    pub fn is_whole(&self) -> bool {
        self.whole
    }

    pub fn follow_subagent(&mut self, path: PathBuf) {
        if self.path.as_ref() != Some(&path) {
            *self = Session { path: Some(path), side: true, ..Default::default() };
        }
    }

    /// One session among several.
    pub fn card(&self, now: i64, open: Option<&Open>) -> Value {
        let (status, detail, since) = self.status_with(now, open);
        let (family, version) = model_name(&self.model);
        let name = open.map_or("", |o| &o.name);
        let project = open.map_or("", |o| &o.project);
        let (add, del) = self.act.lines(now - HOUR);
        json!({
            "id": self.short_id(open),
            "agent": open.map_or("claude", |o| o.agent.name()),
            "title": if self.title.is_empty() { name } else { &self.title },
            "project": if project.is_empty() { self.cwd.rsplit('/').next().unwrap_or("") } else { project },
            "model": format!("{family} {version}").trim(),
            "brand": brand(&self.model),
            "status": status,
            "detail": detail,
            "since": since,
            "context": self.context,
            "act": self.act.last_hour(now),
            "add": add,
            "del": del,
        })
    }

    /// Claude Code knows whether it is working; the transcript knows on what.
    fn status_with(&self, now: i64, open: Option<&Open>) -> (&'static str, String, i64) {
        let Some(o) = open else { return self.status(now) };
        if o.agent != Agent::Claude {
            // Nothing could be read of it: only that it is there.
            return match o.working() {
                _ if self.last_event > 0 => self.own_status(now),
                true => ("THINKING", String::new(), o.prompted),
                false => ("YOUR TURN", String::new(), o.since),
            };
        }
        match o.status.as_str() {
            "busy" if self.running.is_empty() => ("THINKING", String::new(), self.last_event.max(o.prompted)),
            "busy" => self.status(now),
            // Its turn is over, but a command it started is still going.
            "shell" => ("BACKGROUND", String::new(), o.since),
            _ => ("YOUR TURN", String::new(), o.since),
        }
    }

    /// For those that note where a turn begins and ends.
    pub fn own_status(&self, now: i64) -> (&'static str, String, i64) {
        if self.turn_over {
            return ("YOUR TURN", String::new(), self.ended);
        }
        match self.status(now) {
            // It was cut off in the middle.
            ("IDLE", _, since) => ("YOUR TURN", String::new(), since),
            status => status,
        }
    }

    pub fn begin(&mut self, ts: i64) {
        self.running.clear();
        (self.begun, self.turn_over) = (ts, false);
    }

    pub fn end(&mut self, ts: i64) {
        self.running.clear();
        (self.ended, self.turn_over) = (ts, true);
    }

    /// When its last turn began, and when it ended.
    pub fn turn(&self) -> (i64, i64) {
        (self.begun, self.ended)
    }

    /// A tool was used.
    pub fn did(&mut self, ts: i64, kind: char, failed: bool) {
        self.tools += 1;
        self.act.call(ts, kind);
        if failed {
            self.act.fail(ts);
        }
    }

    pub fn edited(&mut self, ts: i64, add: u64, del: u64) {
        self.act.changed(ts, add, del);
    }

    /// The first word of a reply took this long.
    pub fn waited(&mut self, ms: i64) {
        self.waits.push_back(ms);
        if self.waits.len() > 100 {
            self.waits.pop_front();
        }
    }

    /// The first letters of its id, which are enough to know it by.
    fn short_id(&self, open: Option<&Open>) -> Option<String> {
        let own = || self.path.as_ref()?.file_stem()?.to_str();
        open.map(|o| o.id.as_str()).filter(|id| !id.is_empty()).or_else(own)?.get(..8).map(String::from)
    }

    pub fn last_event(&self) -> i64 {
        self.last_event
    }

    /// The tokens it holds before Claude Code compacts it.
    pub fn window(&self, windows: &Windows) -> u64 {
        if self.window > 0 {
            return self.window;
        }
        windows.of(&self.model, self.context)
    }

    pub fn gateway(&self) -> bool {
        self.gateway
    }

    pub fn login(&self) -> Option<bool> {
        self.login
    }

    pub fn turn_over(&self) -> bool {
        self.turn_over
    }

    pub fn subagent_json(&self, now: i64) -> Value {
        let (status, detail, _) = self.status(now);
        let (family, version) = model_name(&self.model);
        json!({
            "model": format!("{family} {version}").trim(),
            "status": status,
            "detail": detail,
            "tools": self.tools,
            "out": self.messages.values().map(|u| u[1]).sum::<u64>(),
            "started": self.started,
            "last": self.last_event,
            // Its whole life so far.
            "act": self.act.bins(self.started, self.last_event, 16),
        })
    }

    /// Reads whatever was appended. An unfinished last line is left for later.
    pub fn poll(&mut self) {
        let Some(path) = self.path.clone() else { return };
        let Ok(file) = File::open(&path) else { return };
        let len = file.metadata().map_or(0, |m| m.len());
        if len < self.offset {
            let (codex, side) = (self.codex, self.side);
            *self = Session { path: Some(path), codex, side, whole: true, ..Default::default() };
        }
        let mut r = BufReader::with_capacity(1 << 20, file);
        if r.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut line = Vec::new();
        loop {
            match crate::limits::read_whole_line(&mut r, &mut line, crate::limits::TRANSCRIPT_LINE) {
                Ok(n) if n > 0 => {
                    self.offset += n as u64;
                    match serde_json::from_slice::<Value>(&line) {
                        Ok(v) if self.codex => super::codex::event(self, &v),
                        Ok(v) => self.event(&v),
                        Err(_) => {}
                    }
                }
                _ => break,
            }
        }
    }

    pub fn event(&mut self, v: &Value) {
        let s = |k: &str| v[k].as_str().unwrap_or("");
        if !self.side && v["isSidechain"].as_bool() == Some(true) {
            return;
        }
        let ts = time::parse(s("timestamp")).unwrap_or(0);
        match s("type") {
            "ai-title" => self.title = s("aiTitle").to_string(),
            "api-request-route" => self.login = v["credential"].as_str().map(|c| c == "login"),
            "api-request" if s("querySource") == "repl_main_thread" => self.asked = Some(ts),
            // Switched some other way than by typing the command (its picker, say),
            // which only the next prompt tells.
            "attachment" => match v["attachment"]["type"].as_str() {
                Some("ultra_effort_enter") => self.ultracode = ts,
                Some("ultra_effort_exit") => self.ultracode = 0,
                _ => {}
            },
            "assistant" => {
                self.seen(ts);
                self.place(v);
                let m = &v["message"];
                if let Some(e) = v["effort"].as_str() {
                    self.effort = e.to_string();
                }
                if let Some(name) = m["model"].as_str().filter(|n| !n.is_empty() && !n.starts_with('<')) {
                    self.model = name.to_string();
                    self.gateway = v["requestId"].is_null();
                    self.count(m);
                }
                if let Some(t0) = self.asked.take() {
                    if ts > t0 {
                        self.waited(ts - t0);
                    }
                }
                self.turn_over = m["stop_reason"].as_str() == Some("end_turn");
                for b in m["content"].as_array().into_iter().flatten() {
                    if b["type"] == "tool_use" {
                        let name = b["name"].as_str().unwrap_or("tool");
                        let what = describe(name, &b["input"]);
                        let id = b["id"].as_str().unwrap_or("").to_string();
                        self.tools += 1;
                        self.act.call(ts, kind(name));
                        self.running.push((id, name.to_string(), what, ts));
                    }
                }
            }
            "user" => {
                self.seen(ts);
                self.place(v);
                self.turn_over = false;
                if let Some(said) = v["message"]["content"].as_str() {
                    self.switched(said, time::parse(s("timestamp")).unwrap_or(0));
                }
                let mut results = false;
                for b in v["message"]["content"].as_array().into_iter().flatten() {
                    if b["type"] == "tool_result" {
                        results = true;
                        let id = b["tool_use_id"].as_str().unwrap_or("");
                        let failed = b["is_error"] == true;
                        // A workflow's subagent ends by handing in its answer, not with
                        // a last message.
                        if self.side && !failed && self.running.iter().any(|t| t.0 == id && t.1 == "StructuredOutput") {
                            self.turn_over = true;
                        }
                        self.running.retain(|t| t.0 != id);
                        if failed {
                            self.act.fail(ts);
                        }
                    }
                }
                self.act.edit(ts, &v["toolUseResult"]);
                if !results {
                    // A new prompt: nothing from before it can still be running.
                    self.running.clear();
                    // A workflow's subagent opens with the request that began the
                    // workflow, at that time; its own prompt comes after.
                    if self.side && self.messages.is_empty() && ts > 0 {
                        self.started = ts;
                    }
                }
            }
            _ => {}
        }
    }

    /// `/model` and `/effort` say what they did, long before the next reply does.
    fn switched(&mut self, said: &str, at: i64) {
        let Some(said) = said.trim_start().strip_prefix("<local-command-stdout>") else { return };
        let word =
            |s: &str| s.split(|c: char| !c.is_ascii_alphanumeric()).find(|w| !w.is_empty()).map(str::to_lowercase);
        if let Some(rest) = said.strip_prefix("Set model to ") {
            // "`Opus 5.6` and saved as …": the name is in the quotes.
            let name = rest.trim_start_matches('`').split(['`', '<', '(']).next().unwrap_or("");
            let id = name.trim().to_lowercase().replace([' ', '.'], "-");
            if ["fable", "opus", "sonnet", "haiku"].iter().any(|m| id.starts_with(m)) {
                self.model = format!("claude-{id}");
            }
        } else if let Some(rest) =
            said.strip_prefix("Set effort level to ").or(said.strip_prefix("Effort level set to "))
        {
            if let Some(level) = word(rest) {
                self.effort = level;
                // Ultracode is apart from the level, and stays as it was.
            }
        } else if said.starts_with("Ultracode on") {
            self.ultracode = at;
        } else if said.starts_with("Ultracode off") {
            self.ultracode = 0;
        }
    }

    /// Whether ultracode is on in a process that began at `started`.
    pub fn ultracode(&self, started: i64) -> bool {
        self.ultracode > started
    }

    pub fn seen(&mut self, ts: i64) {
        if ts > 0 {
            if self.started == 0 {
                self.started = ts;
            }
            self.last_event = self.last_event.max(ts);
        }
    }

    fn place(&mut self, v: &Value) {
        if let Some(c) = v["cwd"].as_str() {
            self.cwd = c.to_string();
        }
        if let Some(b) = v["gitBranch"].as_str() {
            self.branch = b.to_string();
        }
    }

    fn count(&mut self, m: &Value) {
        let Some(u) = usage_of(m) else { return };
        self.add(m["id"].as_str().unwrap_or("").to_string(), u);
    }

    /// A reply's tokens: input, output, cache write, cache read.
    pub fn add(&mut self, id: String, u: [u64; 4]) {
        let [input, _, write, read] = u;
        let context = input + write + read;
        if context != self.context {
            self.trend.push(context);
        }
        self.context = context;
        self.messages.insert(id, u);
    }

    fn status(&self, now: i64) -> (&'static str, String, i64) {
        if let Some((_, name, what, since)) = self.running.last() {
            return (verb(name), what.clone(), *since);
        }
        let quiet = now - self.last_event;
        if self.turn_over || quiet > 15 * 60_000 {
            let label = if quiet > 15 * 60_000 { "IDLE" } else { "YOUR TURN" };
            return (label, String::new(), self.last_event);
        }
        ("THINKING", String::new(), self.last_event)
    }

    pub fn json(&self, now: i64) -> Value {
        if self.path.is_none() {
            return json!({ "v": 1, "session": null });
        }
        let (status, detail, since) = self.status(now);
        let sum = |i: usize| self.messages.values().map(|u| u[i]).sum::<u64>();
        let (input, output, write, read) = (sum(0), sum(1), sum(2), sum(3));
        let prompt = input + write + read;
        let mut w: Vec<i64> = self.waits.iter().copied().collect();
        w.sort_unstable();
        let pct = |p: usize| if w.is_empty() { None } else { Some(w[(w.len() - 1) * p / 100]) };
        let (family, version) = model_name(&self.model);
        json!({
            "v": 1,
            "session": {
                "id": self.path.as_ref().and_then(|p| p.file_stem()?.to_str()?.get(..8).map(String::from)),
                "title": self.title,
                "project": self.cwd.rsplit('/').next().unwrap_or(""),
                "branch": if self.branch == "HEAD" { "" } else { &self.branch },
                "model": family,
                "brand": brand(&self.model),
                "version": version,
                "effort": self.effort,
                "status": status,
                "detail": detail,
                "since": since,
                "started": self.started,
                "requests": self.requests.max(self.messages.len()),
                "tools": self.tools,
                "in": prompt,
                "out": output,
                "cache_read": read,
                "cache_hit": if prompt > 0 { read as f64 / prompt as f64 } else { 0.0 },
                "context": self.context,
                "trend": thin(&self.trend, 60),
                "wait_last": self.waits.back(),
                "wait_p50": pct(50),
                "wait_p95": pct(95),
            },
        })
    }
}

/// Input, output, cache write, cache read.
pub fn usage_of(m: &Value) -> Option<[u64; 4]> {
    let u = m.get("usage")?;
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    Some([n("input_tokens"), n("output_tokens"), n("cache_creation_input_tokens"), n("cache_read_input_tokens")])
}

fn verb(tool: &str) -> &'static str {
    match tool {
        "Bash" | "Monitor" => "EXECUTING",
        "Read" | "Grep" | "Glob" | "LSP" => "READING",
        "Edit" | "Write" | "NotebookEdit" => "EDITING",
        "Agent" | "Task" | "Workflow" => "DELEGATING",
        "WebSearch" | "WebFetch" | "ToolSearch" => "SEARCHING",
        "AskUserQuestion" | "ExitPlanMode" => "YOUR TURN",
        _ => "WORKING",
    }
}

/// The same groups as a letter, for the charts.
pub fn kind(tool: &str) -> char {
    match verb(tool) {
        "EXECUTING" => 'x',
        "READING" => 'r',
        "EDITING" => 'e',
        "DELEGATING" => 'd',
        "SEARCHING" => 's',
        _ => 'w',
    }
}

/// What a tool is doing, in words that are fine to show in a room: the written
/// description of a command (never the command) or a bare file name.
pub fn describe(tool: &str, input: &Value) -> String {
    let s = |k: &str| input[k].as_str().unwrap_or("");
    let text = match tool {
        "Bash" | "Monitor" if s("description").is_empty() => programs(s("command")),
        "Bash" | "Agent" | "Task" | "Monitor" => s("description").to_string(),
        "Read" | "Edit" | "Write" | "NotebookEdit" => {
            let p = if s("file_path").is_empty() { s("notebook_path") } else { s("file_path") };
            p.rsplit('/').next().unwrap_or("").to_string()
        }
        "Skill" => s("skill").to_string(),
        _ => match tool.strip_prefix("mcp__") {
            Some(rest) => rest.split("__").next().unwrap_or("").replace('_', " "),
            None => String::new(),
        },
    };
    text.chars().filter(|c| !c.is_control()).take(90).collect()
}

/// For a command without a description: the well-known programs it starts, and
/// nothing else from it. A fixed list, so no argument or secret can slip through.
fn programs(command: &str) -> String {
    const KNOWN: &[&str] = &[
        "adb",
        "awk",
        "brew",
        "bun",
        "cargo",
        "cat",
        "claude",
        "cp",
        "curl",
        "docker",
        "ffmpeg",
        "find",
        "flutter",
        "gh",
        "git",
        "go",
        "grep",
        "jq",
        "launchctl",
        "ls",
        "magick",
        "make",
        "mv",
        "node",
        "npm",
        "npx",
        "open",
        "perl",
        "pnpm",
        "psql",
        "python3",
        "rg",
        "rm",
        "rsync",
        "rustc",
        "scp",
        "sed",
        "sips",
        "sqlite3",
        "ssh",
        "supabase",
        "swift",
        "tail",
        "tar",
        "tsc",
        "uv",
        "vercel",
        "xcodebuild",
        "xcrun",
    ];
    let mut found: Vec<&str> = Vec::new();
    for part in command.split([';', '|', '&', '\n', '(']) {
        let Some(word) = part.split_whitespace().find(|w| !w.contains('=')) else { continue };
        if let Some(k) = KNOWN.iter().find(|k| **k == word) {
            if !found.contains(k) {
                found.push(k);
            }
        }
    }
    found.truncate(5);
    found.join(", ")
}

/// At most `n` evenly spaced values, always ending with the newest.
fn thin(v: &[u64], n: usize) -> Vec<u64> {
    if v.len() <= n {
        return v.to_vec();
    }
    (0..n).map(|i| v[i * (v.len() - 1) / (n - 1)]).collect()
}

/// `claude-opus-5-6` to ("OPUS", "5.6"); a date or a suffix is dropped.
/// "claude-opus-5-6" is OPUS and 5.6; "openai/gpt-5.6-codex" is GPT CODEX and 5.6.
fn model_name(id: &str) -> (String, String) {
    let id = id.rsplit('/').next().unwrap_or("").split('[').next().unwrap_or("");
    // Bedrock and the like: "us.anthropic.claude-…".
    let id = id.find("claude-").map_or(id, |i| &id[i + 7..]);
    let (mut words, mut nums) = (Vec::new(), Vec::new());
    for p in id.split('-').filter(|p| !p.is_empty()) {
        if !p.chars().all(|c| c.is_ascii_digit() || c == '.') {
            words.push(p.to_uppercase());
        } else if p.len() <= 2 || p.contains('.') {
            nums.push(p); // Longer numbers are release dates.
        }
    }
    (words.join(" "), nums.join("."))
}

/// Who makes the model; the screen has a logo for each of these.
fn brand(id: &str) -> &'static str {
    const MAKERS: &[(&str, &[&str])] = &[
        ("claude", &["claude"]),
        ("openai", &["gpt", "codex", "chatgpt", "o1", "o3", "o4"]),
        ("google", &["gemini", "gemma"]),
        ("grok", &["grok"]),
        ("meta", &["llama"]),
        ("mistral", &["mistral", "mixtral", "codestral", "devstral", "magistral"]),
        ("deepseek", &["deepseek"]),
        ("qwen", &["qwen", "qwq"]),
        ("moonshot", &["kimi"]),
        ("zhipu", &["glm"]),
        ("minimax", &["minimax"]),
        ("nvidia", &["nemotron"]),
        ("microsoft", &["phi"]),
        ("cohere", &["command"]),
    ];
    let id = id.to_lowercase();
    // Whole words, a version may follow directly ("qwen4"): "phi" is not in "dolphin".
    let words: Vec<&str> = id
        .split(|c: char| !c.is_ascii_alphanumeric())
        .flat_map(|w| [w, w.trim_end_matches(|c: char| c.is_ascii_digit())])
        .collect();
    MAKERS.iter().find(|(_, names)| names.iter().any(|n| words.contains(n))).map_or("", |m| m.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(lines: &[Value]) -> Session {
        let mut s = Session { path: Some("/x/abcdef0123.jsonl".into()), ..Default::default() };
        lines.iter().for_each(|l| s.event(l));
        s
    }
    fn tool(id: &str, msg: &str, name: &str, input: Value) -> Value {
        json!({"type":"assistant","timestamp":"2026-12-23T07:00:10.000Z","cwd":"/Users/me/dev/app",
          "gitBranch":"main","effort":"low","message":{"id":msg,"model":"claude-opus-5-6","stop_reason":"tool_use",
          "usage":{"input_tokens":2,"output_tokens":10,"cache_creation_input_tokens":8,"cache_read_input_tokens":90},
          "content":[{"type":"tool_use","id":id,"name":name,"input":input}]}})
    }

    #[test]
    fn the_open_list_decides_who_is_working() {
        let open = |st: &str| Open { status: st.into(), since: 5, prompted: 7, ..Default::default() };
        let done = Session { turn_over: true, last_event: 6, ..Default::default() };
        assert_eq!(done.status_with(9, Some(&open("busy"))), ("THINKING", String::new(), 7));
        assert_eq!(done.status_with(9, Some(&open("idle"))), ("YOUR TURN", String::new(), 5));
        assert_eq!(done.status_with(9, Some(&open("shell"))), ("BACKGROUND", String::new(), 5));
        let mut busy = done;
        busy.running.push(("t".into(), "Bash".into(), "Run the tests".into(), 8));
        assert_eq!(busy.status_with(9, Some(&open("busy"))), ("EXECUTING", "Run the tests".into(), 8));
    }

    #[test]
    fn commands_and_paths_never_leave() {
        let s = feed(&[
            tool("a", "m1", "Bash", json!({"command":"curl -H 'token: SECRET'","description":"Call the API"})),
            tool("b", "m2", "Edit", json!({"file_path":"/Users/me/private/x.rs","old_string":"SECRET"})),
            tool("c", "m3", "WebSearch", json!({"query":"SECRET"})),
            json!({"type":"user","timestamp":"2026-12-23T07:00:11.000Z","message":{"content":"SECRET prompt"}}),
        ]);
        let now = time::parse("2026-12-23T07:00:20.000Z").unwrap();
        assert_eq!(s.card(now, None)["act"]["n"].as_array().unwrap().iter().filter_map(Value::as_u64).sum::<u64>(), 3);
        let out = [s.card(now, None), s.subagent_json(now)].map(|v| v.to_string()).concat();
        assert!(!out.contains("SECRET") && !out.contains("private") && !out.contains("/Users"));
        // The prompt cleared what was running; until then its description shows.
        let s = feed(&[tool("a", "m1", "Bash", json!({"command":"SECRET","description":"Call the API"}))]);
        let out = s.card(now, None).to_string();
        assert!(out.contains("Call the API") && !out.contains("SECRET"));
        assert_eq!(describe("Edit", &json!({"file_path":"/Users/me/private/x.rs"})), "x.rs");
    }

    #[test]
    fn status_follows_the_tools() {
        let now = time::parse("2026-12-23T07:00:20.000Z").unwrap();
        let mut s = feed(&[tool("a", "m1", "Bash", json!({"description":"Run tests"}))]);
        assert_eq!(s.status(now).0, "EXECUTING");
        s.event(&json!({"type":"user","timestamp":"2026-12-23T07:00:15.000Z",
            "message":{"content":[{"type":"tool_result","tool_use_id":"a"}]}}));
        assert_eq!(s.status(now).0, "THINKING");
        s.event(&json!({"type":"assistant","timestamp":"2026-12-23T07:00:18.000Z",
            "message":{"id":"m2","model":"claude-opus-5-6","stop_reason":"end_turn","content":[]}}));
        assert_eq!(s.status(now).0, "YOUR TURN");
        assert_eq!(s.status(now + 3_600_000).0, "IDLE");
    }

    #[test]
    fn model_and_effort_change_before_the_next_reply() {
        let mut s = feed(&[tool("a", "m1", "Read", json!({}))]);
        let say = |t: &str| {
            json!({"type":"user","timestamp":"2026-12-23T07:00:15.000Z",
            "message":{"content": format!("<local-command-stdout>{t}</local-command-stdout>")}})
        };
        s.event(&say("Set model to `Fable 5.2` and saved as your default for new sessions"));
        s.event(&say("Set effort level to xhigh (saved as your default): SECRET"));
        let v = s.json(0);
        assert_eq!((&v["session"]["model"], &v["session"]["version"]), (&json!("FABLE"), &json!("5.2")));
        assert_eq!(v["session"]["effort"], "xhigh");
        assert!(!s.ultracode(0));
        s.event(&say("Ultracode on (this session only): SECRET. Effort stays max."));
        assert!(s.ultracode(0) && s.json(0)["session"]["effort"] == "xhigh");
        // Resumed later, in a new process.
        assert!(!s.ultracode(i64::MAX));
        s.event(&say("Set effort level to max (this session only)"));
        assert!(s.ultracode(0), "a level doesn't end it");
        s.event(&say("Ultracode off. Effort stays max."));
        assert!(!s.ultracode(0));
        // Without the command: a mark on the next prompt.
        let mark = |kind: &str| json!({"type": "attachment", "timestamp": "2026-12-28T20:00:00Z", "attachment": {"type": kind}});
        s.event(&mark("ultra_effort_enter"));
        s.event(&mark("hook_success"));
        assert!(s.ultracode(0) && !s.ultracode(i64::MAX));
        s.event(&mark("ultra_effort_exit"));
        assert!(!s.ultracode(0));
        s.event(&say("Set model to something else entirely"));
        assert_eq!(s.json(0)["session"]["model"], "FABLE");
    }

    #[test]
    fn a_workflows_subagent_starts_with_its_own_prompt_and_ends_with_its_answer() {
        let line = |at: &str, kind: &str, message: Value| json!({"type": kind, "isSidechain": true, "timestamp": format!("2026-12-28T22:{at}Z"), "message": message});
        let call = |at, id: &str, name: &str| {
            line(
                at,
                "assistant",
                json!({"id": id, "model": "claude-opus-5-6", "stop_reason": "tool_use", "usage": {"output_tokens": 1},
                "content": [{"type": "tool_use", "id": id, "name": name, "input": {}}]}),
            )
        };
        let result = |at, id: &str, failed: bool| {
            line(at, "user", json!({"content": [{"type": "tool_result", "tool_use_id": id, "is_error": failed}]}))
        };
        let mut s = Session { side: true, ..Default::default() };
        s.event(&line("31:16", "user", json!({"content": "what the user asked"})));
        s.event(&line("39:13", "user", json!({"content": "its own task"})));
        assert_eq!(s.started, time::parse("2026-12-28T22:39:13Z").unwrap());
        for (at, id, name, failed, over) in [
            ("39:20", "a", "Bash", false, false),
            ("39:30", "b", "StructuredOutput", true, false),
            ("39:40", "c", "StructuredOutput", false, true),
        ] {
            s.event(&call(at, id, name));
            s.event(&result(at, id, failed));
            assert_eq!(s.turn_over(), over, "{name}");
        }
        assert_eq!(s.started, time::parse("2026-12-28T22:39:13Z").unwrap());
    }

    #[test]
    fn repeated_lines_of_one_message_count_once() {
        let l = tool("a", "m1", "Read", json!({}));
        let v = feed(&[l.clone(), l]).json(0);
        assert_eq!(v["session"]["in"], 100);
        assert_eq!(v["session"]["out"], 10);
        assert_eq!(v["session"]["context"], 100);
    }

    #[test]
    fn a_bare_command_shows_only_known_programs() {
        assert_eq!(programs("cd /secret && TOKEN=abc git push | tail -3; hunter2"), "git, tail");
        assert_eq!(programs("./private-tool --key x"), "");
    }

    #[test]
    fn thinning_keeps_both_ends() {
        let v: Vec<u64> = (0..500).collect();
        let t = thin(&v, 60);
        assert_eq!((t.len(), t[0], t[59]), (60, 0, 499));
    }

    #[test]
    fn model_names() {
        assert_eq!(model_name("claude-opus-5-6"), ("OPUS".into(), "5.6".into()));
        assert_eq!(model_name("claude-sonnet-4-20250514"), ("SONNET".into(), "4".into()));
        assert_eq!(model_name("us.anthropic.claude-opus-5-6[1m]"), ("OPUS".into(), "5.6".into()));
        assert_eq!(model_name("openai/gpt-5.6-codex"), ("GPT CODEX".into(), "5.6".into()));
    }

    #[test]
    fn makers() {
        for (id, who) in [
            ("claude-opus-5-6", "claude"),
            ("us.anthropic.claude-fable-5-2", "claude"),
            ("openai/gpt-5.6-codex", "openai"),
            ("o3-mini", "openai"),
            ("gemini-3.5-pro", "google"),
            ("x-ai/grok-4", "grok"),
            ("qwen4-35b-a3b", "qwen"),
            // A Llama tuned by someone else is still a Llama.
            ("deepseek-r1-distill-llama", "meta"),
            ("dolphin-3", ""),
        ] {
            assert_eq!(brand(id), who, "{id}");
        }
    }
}
