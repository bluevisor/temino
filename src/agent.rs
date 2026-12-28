//! Spotting a coding agent (Claude Code, Codex, Gemini, ...) in a pane and
//! reading what it's up to from its command, its window title and what it
//! leaves on screen, and, for Claude Code, from the session records and
//! transcripts it keeps under ~/.claude.

use crate::Locked;
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::json::{self, Value};

pub mod billing;
use billing::{Billing, Paid};

/// What an agent in a pane is doing, least to most urgent.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum AgentState {
    /// At its prompt, nothing new.
    Idle,
    /// Finished a turn you haven't looked at yet.
    Done,
    /// Working.
    Running,
    /// Asking you something: a permission, a question, a notification.
    Waiting,
}

impl AgentState {
    pub fn label(self) -> &'static str {
        match self {
            AgentState::Idle => "Idle",
            AgentState::Done => "Done",
            AgentState::Running => "Running",
            AgentState::Waiting => "Waiting for you",
        }
    }
}

/// What an agent's own hooks said (`temino hook`, hooks.rs): where the
/// title, screen and records are clues, this is the agent telling us.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Said {
    /// You sent a prompt: a turn started.
    Working,
    /// It asks you something: a permission, a question.
    Waiting,
    /// The turn ended: it has an answer for you.
    Done,
    /// The turn ended because you stopped it: nothing to look at.
    Stopped,
}

impl Said {
    pub fn parse(word: &str) -> Option<Said> {
        Some(match word {
            "working" => Said::Working,
            "waiting" => Said::Waiting,
            "done" => Said::Done,
            "stopped" => Said::Stopped,
            _ => return None,
        })
    }

    pub fn word(self) -> &'static str {
        match self {
            Said::Working => "working",
            Said::Waiting => "waiting",
            Said::Done => "done",
            Said::Stopped => "stopped",
        }
    }
}

/// The last thing an agent's hooks said, and when.
#[derive(Clone, Debug)]
pub struct Hooked {
    pub said: Said,
    pub at: Instant,
    /// The block the agent runs in: past it, what it said means nothing.
    pub block: u64,
    /// What it asks, for the notification.
    pub message: Option<String>,
    /// Whether its hooks report every question it asks. If they don't
    /// (Codex asks some with no hook), the screen's clues still count.
    pub asks: bool,
    /// Which agent, for one run under a name we don't know.
    pub program: Option<&'static str>,
}

/// A hook's report, as it comes from `temino hook`.
#[derive(Clone, Debug)]
pub struct HookReport {
    pub said: Said,
    pub message: Option<String>,
    pub asks: bool,
    pub program: Option<&'static str>,
}

/// Whether two names from AGENTS are the same agent (Cursor goes by two).
pub fn same_agent(a: &str, b: &str) -> bool {
    fn canonical(name: &str) -> &str {
        if name == "agent" {
            "cursor-agent"
        } else {
            name
        }
    }
    canonical(a) == canonical(b) || (a.starts_with("claude") && b.starts_with("claude"))
}

/// The entry in AGENTS for a name a hook gives.
pub fn known_agent(name: &str) -> Option<&'static str> {
    let name = if name == "cursor" { "cursor-agent" } else { name };
    AGENTS.iter().copied().find(|&agent| agent == name)
}

/// How long after a hook the title and the agent's records may still show
/// what was before it.
pub const HOOK_LAG: Duration = Duration::from_secs(2);

/// The clues besides the hooks, and when you last did things.
#[derive(Clone, Copy, Default, Debug)]
pub struct Clues {
    pub title: Option<AgentState>,
    pub screen_waiting: bool,
    /// The agent's records say it's mid-turn (Claude Code's session file).
    pub busy: bool,
    pub input: Option<Instant>,
    pub submitted: Option<Instant>,
    pub interrupted: Option<Instant>,
    /// It asked for you itself: a bell or a notification.
    pub notified: Option<Instant>,
}

/// The agent's state from what its hooks last said and what's happened
/// since; None when that no longer tells, and the clues decide.
pub fn hooked_state(hooked: &Hooked, clues: Clues, now: Instant) -> Option<AgentState> {
    let since = |at: Option<Instant>| at.is_some_and(|at| at > hooked.at);
    let settled = now.saturating_duration_since(hooked.at) >= HOOK_LAG;
    let asked = since(clues.notified) || clues.title == Some(AgentState::Waiting);
    let working = || {
        if since(clues.interrupted) || (settled && clues.title == Some(AgentState::Idle)) {
            // Stopped, or a question turned down, with no hook to say so.
            None
        } else if asked || (!hooked.asks && clues.screen_waiting) {
            Some(AgentState::Waiting)
        } else {
            Some(AgentState::Running)
        }
    };
    match hooked.said {
        Said::Waiting if !since(clues.input) => Some(AgentState::Waiting),
        // Answered: the turn goes on until the agent says it ended.
        Said::Waiting | Said::Working => working(),
        // A prompt the hooks haven't announced (yet): the clues decide.
        Said::Done | Said::Stopped if since(clues.submitted) => None,
        Said::Done | Said::Stopped if asked => Some(AgentState::Waiting),
        // A turn it started itself, a background task reporting back.
        Said::Done | Said::Stopped if settled && (clues.title == Some(AgentState::Running) || clues.busy) => {
            Some(AgentState::Running)
        }
        Said::Done | Said::Stopped => Some(AgentState::Idle),
    }
}

/// Agent programs, by the name they're run as.
const AGENTS: [&str; 17] = [
    "claude",
    "claude-code",
    "codex",
    "gemini",
    "aider",
    "opencode",
    "cursor-agent",
    // Cursor's CLI, by its newer name.
    "agent",
    "amp",
    "goose",
    "crush",
    "qwen",
    "copilot",
    "droid",
    "kiro-cli",
    "haikucode",
    // Pi, Mario Zechner's coding agent.
    "pi",
];

/// Words that run the next word as the program.
pub(crate) const LAUNCHERS: [&str; 10] =
    ["env", "npx", "bunx", "pnpx", "exec", "command", "nohup", "time", "sudo", "uvx"];

/// Other programs that get a header over their pane (their name and how
/// long they've run), by the name they're run as: `htop`, `lazygit`.
const HEADER_PROGRAMS: [&str; 0] = [];

/// The program `command` runs, by name: past launchers and variables,
/// without its path, package scope or version (`FOO=1 npx
/// @anthropic-ai/claude-code@latest` → `claude-code`).
pub fn program_name(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace().filter(|word| !word.starts_with('-'));
    let program = loop {
        match words.next() {
            Some(word) if word.contains('=') || LAUNCHERS.contains(&word) || word == "dlx" => continue,
            Some("pnpm" | "yarn" | "bun" | "npm") => continue,
            Some(word) => break word,
            None => return None,
        }
    };
    let name = program.rsplit('/').next().unwrap_or(program);
    Some(name.split('@').find(|part| !part.is_empty()).unwrap_or(name))
}

/// The agent `command` runs, as its entry in AGENTS (`kiro-cli` for both of
/// Kiro's names).
pub fn agent_program(command: &str) -> Option<&'static str> {
    let name = program_name(command)?;
    let name = name.strip_suffix("-cli").unwrap_or(name);
    if name == "kiro" {
        return Some("kiro-cli");
    }
    AGENTS.iter().copied().find(|&agent| agent == name)
}

/// The agent a window title names, for agents run under an alias.
pub fn title_program(title: &str) -> Option<&'static str> {
    if title.trim_start().starts_with('✳') || title.contains("Claude Code") {
        Some("claude")
    } else if title.starts_with("Cursor Agent - ") {
        Some("cursor-agent")
    } else if title.contains("Gemini CLI") {
        Some("gemini")
    } else {
        None
    }
}

/// How an agent from AGENTS goes by: its name and its brand color.
pub fn agent_brand(program: &str) -> (&'static str, u32) {
    match program {
        "claude" | "claude-code" => ("Claude Code", 0xD97757),
        "codex" => ("Codex", 0x10A37F),
        "gemini" => ("Gemini CLI", 0x4796E3),
        "aider" => ("Aider", 0x14B014),
        "opencode" => ("opencode", 0x9A9A9A),
        "cursor-agent" | "agent" => ("Cursor Agent", 0x9A9A9A),
        "amp" => ("Amp", 0xF34E3F),
        "goose" => ("Goose", 0x9A9A9A),
        "crush" => ("Crush", 0xFF60FF),
        "qwen" => ("Qwen Code", 0x615CED),
        "copilot" => ("Copilot", 0x8957E5),
        "droid" => ("Droid", 0xEE6018),
        "kiro-cli" => ("Kiro", 0x9046FF),
        "haikucode" => ("Haiku Code", 0x9A9A9A),
        "pi" => ("Pi", 0x9A9A9A),
        _ => ("Agent", 0x9A9A9A),
    }
}

/// The name to put in the header over `command`'s pane, when it runs one
/// of `HEADER_PROGRAMS`.
pub fn header_program(command: &str) -> Option<&str> {
    program_name(command).filter(|name| HEADER_PROGRAMS.contains(name))
}

/// What an agent's window title says, if it says anything we know.
/// Claude Code titles itself `✳ <topic>` at rest and swaps the ✳ for a
/// turning braille spinner while it works; Gemini CLI says `◇ Ready`,
/// `✦ Working…` and `✋ Action Required`; Cursor's CLI ends its title with
/// `- ✅ Ready`, `- ⏳ Working`, `- ❓ Waiting for you` and the like.
pub fn title_state(title: &str) -> Option<AgentState> {
    // Cursor's CLI, with its status indicators on: `<chat> - ✅ Ready`.
    if let Some((_, status)) = title.rsplit_once(" - ") {
        let status = status.trim_start();
        if ["❓", "🔐"].iter().any(|mark| status.starts_with(mark)) {
            return Some(AgentState::Waiting);
        }
        if ["⏳", "⌨", "🧭", "📋", "📝"].iter().any(|mark| status.starts_with(mark)) {
            return Some(AgentState::Running);
        }
        if status.starts_with('✅') {
            return Some(AgentState::Idle);
        }
    }
    let first = title.trim_start().chars().next()?;
    match first {
        '\u{2800}'..='\u{28ff}' | '✦' | '⏳' => Some(AgentState::Running),
        '✋' => Some(AgentState::Waiting),
        '✳' | '◇' => Some(AgentState::Idle),
        _ => None,
    }
}

/// Whether a title looks like an agent's own, for agents run under an
/// alias we can't recognize by name.
pub fn is_agent_title(title: &str) -> bool {
    title_program(title).is_some()
}

/// What the bottom of an agent's screen says: a working line with an
/// interrupt hint, or a question waiting on you.
pub fn screen_state(tail: &str) -> Option<AgentState> {
    let lower = tail.to_lowercase();
    const ASKING: [&str; 13] = [
        "do you want",
        "would you like",
        "allow execution",
        "allow command",
        "apply this change",
        "waiting for your",
        "needs your permission",
        "(y/n)",
        "[y/n]",
        "❯ 1. yes",
        "› 1. yes",
        "▌ yes",
        // Haiku Code: "approve <what>  (Y)es  (N)o".
        "(y)es",
    ];
    const WORKING: [&str; 3] = ["esc to interrupt", "esc to cancel", "ctrl+c to interrupt"];
    if WORKING.iter().any(|hint| lower.contains(hint)) {
        Some(AgentState::Running)
    } else if ASKING.iter().any(|ask| lower.contains(ask)) {
        Some(AgentState::Waiting)
    } else {
        None
    }
}

/// What an agent's own records say it's doing.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Report {
    /// The last thing you asked it.
    pub prompt: Option<String>,
    /// Subagents it started that haven't reported back.
    pub subagents: usize,
    /// What each of those was sent to do, in the order they went out.
    pub subagent_tasks: Vec<String>,
    /// Prompts you sent that wait for the current turn to end.
    pub queued: usize,
    /// Those prompts, oldest first.
    pub queue: Vec<String>,
    /// The session's name.
    pub name: Option<String>,
    /// Whether the session says it's working: true from the moment a turn
    /// starts until it ends, however quiet the screen and title are.
    pub busy: bool,
    /// How it paid for its requests.
    pub paid: Paid,
}

/// Reads Claude Code's records for the agent in a pane, and how other
/// agents are signed in, once a second, off the UI thread: transcripts run
/// to tens of megabytes. The thread ends once the watcher is dropped.
pub struct Watcher {
    shared: Arc<Mutex<Watch>>,
}

#[derive(Default)]
struct Watch {
    /// The pane's foreground process group: the agent and its launcher.
    group: i32,
    /// Which agent it is, once known.
    program: Option<&'static str>,
    report: Option<Report>,
    signed_in: Option<Billing>,
}

impl Watcher {
    pub fn new() -> Watcher {
        let shared = Arc::new(Mutex::new(Watch::default()));
        let theirs = shared.clone();
        let _ = std::thread::Builder::new().name("agent-watch".into()).spawn(move || watch(theirs));
        Watcher { shared }
    }

    pub fn follow(&self, group: i32, program: Option<&'static str>) {
        let mut shared = self.shared.locked();
        shared.group = group;
        shared.program = program;
    }

    pub fn report(&self) -> Option<Report> {
        self.shared.locked().report.clone()
    }

    /// How the agent is signed in, if it keeps that in a file we read.
    pub fn signed_in(&self) -> Option<Billing> {
        self.shared.locked().signed_in
    }
}

fn watch(shared: Arc<Mutex<Watch>>) {
    let mut transcript = Transcript::default();
    // Only the watcher's own handle left: the pane let go.
    while Arc::strong_count(&shared) > 1 {
        let (group, program) = {
            let shared = shared.locked();
            (shared.group, shared.program)
        };
        let report = (group > 0).then(|| claude_session(group)).flatten().map(|session| {
            let path = format!("{}/projects/{}/{}.jsonl", claude_dir(), project_dir(&session.cwd), session.id);
            if transcript.path != path {
                transcript = Transcript { path, ..Transcript::default() };
            }
            transcript.read_new();
            Report {
                prompt: transcript.prompt.clone(),
                subagents: transcript.subagents.len(),
                subagent_tasks: transcript.subagents.iter().map(|(_, _, task)| task.clone()).collect(),
                queued: transcript.queued(),
                queue: transcript.queue.iter().filter_map(|text| prompt_text(text)).collect(),
                name: session.name,
                busy: session.busy,
                paid: transcript.paid,
            }
        });
        let signed_in = program.and_then(billing::signed_in);
        {
            let mut shared = shared.locked();
            shared.report = report;
            shared.signed_in = signed_in;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn claude_dir() -> String {
    std::env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .filter(|dir| !dir.is_empty())
        .unwrap_or_else(|| format!("{}/.claude", std::env::var("HOME").unwrap_or_default()))
}

/// Where Claude Code keeps a folder's transcripts: the path with every
/// character but letters and digits made a dash.
fn project_dir(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

struct ClaudeSession {
    id: String,
    cwd: String,
    name: Option<String>,
    busy: bool,
}

/// The Claude Code session run by process group `group`. Claude Code
/// writes one record per process, named for its pid: the group leader
/// when run straight from the shell, a member when run through npx.
fn claude_session(group: i32) -> Option<ClaudeSession> {
    let dir = format!("{}/sessions", claude_dir());
    let read = |pid: i32| -> Option<ClaudeSession> {
        let record =
            json::parse(&crate::limits::read_file_text(format!("{dir}/{pid}.json"), crate::limits::SMALL_FILE).ok()?)?;
        Some(ClaudeSession {
            id: record.str_at("sessionId")?.to_owned(),
            cwd: record.str_at("cwd")?.to_owned(),
            name: record.str_at("name").filter(|name| !name.is_empty()).map(str::to_owned),
            busy: record.str_at("status") == Some("busy"),
        })
    };
    read(group).or_else(|| {
        std::fs::read_dir(&dir)
            .ok()?
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.strip_suffix(".json")?.parse::<i32>().ok())
            .find(|&pid| pid != group && crate::platform::process_group(pid) == group)
            .and_then(read)
    })
}

/// The id of the Claude Code session process group `group` runs, if it
/// runs one.
pub fn claude_session_id(group: i32) -> Option<String> {
    claude_session(group).map(|session| session.id)
}

/// A transcript read so far.
#[derive(Default)]
struct Transcript {
    path: String,
    /// How far it's been read, up to the end of its last whole line.
    offset: u64,
    prompt: Option<String>,
    /// Subagent tool calls not yet answered, whether each runs in the
    /// background (answered at once, reporting back later), and its task.
    subagents: VecDeque<(String, bool, String)>,
    /// Messages waiting for the agent: your prompts and its own notices.
    queue: VecDeque<String>,
    /// How its last request was paid for.
    paid: Paid,
    /// What was there when we came to it has been read.
    caught_up: bool,
}

impl Transcript {
    /// Your prompts waiting in the queue.
    fn queued(&self) -> usize {
        self.queue.iter().filter(|text| prompt_text(text).is_some()).count()
    }

    /// Reads what was added since last time, TRANSCRIPT_READ at a time,
    /// so a transcript of any size is read through in bounded memory. Only
    /// a regular file: the path comes from the agent, and a device such as
    /// /dev/zero would never end.
    fn read_new(&mut self) {
        const CHUNK: usize = crate::limits::TRANSCRIPT_READ;
        if !std::fs::metadata(&self.path).is_ok_and(|m| m.is_file()) {
            return;
        }
        let Ok(mut file) = std::fs::File::open(&self.path) else { return };
        loop {
            let mut bytes = Vec::new();
            if file.seek(SeekFrom::Start(self.offset)).is_err()
                || (&mut file).take(CHUNK as u64).read_to_end(&mut bytes).is_err()
            {
                return;
            }
            let full = bytes.len() == CHUNK;
            match bytes.iter().rposition(|&b| b == b'\n') {
                Some(end) => {
                    self.offset += end as u64 + 1;
                    for line in String::from_utf8_lossy(&bytes[..end]).lines() {
                        self.line(line);
                    }
                }
                // One line longer than a whole chunk: no real entry is,
                // so it's skipped (its tail reads as a broken line).
                None if full => {
                    crate::store::log(&format!("transcript {}: a line over {CHUNK} bytes skipped", self.path));
                    self.offset += CHUNK as u64;
                }
                None => {}
            }
            if !full {
                self.caught_up = true;
                return;
            }
        }
    }

    fn line(&mut self, line: &str) {
        // What you send while the agent works waits in a queue until the
        // turn ends, or is folded into the turn it was sent during.
        if line.starts_with("{\"type\":\"queue-operation\"") {
            let Some(entry) = json::parse(line) else { return };
            let content = entry.str_at("content").unwrap_or_default();
            match entry.str_at("operation") {
                Some("enqueue") => self.queue.push_back(content.to_owned()),
                Some("dequeue") => drop(self.queue.pop_front()),
                Some("remove") => {
                    if let Some(index) = self.queue.iter().position(|queued| queued == content) {
                        self.queue.remove(index);
                    }
                }
                Some("popAll") => self.queue.clear(),
                _ => {}
            }
            return;
        }
        if line.starts_with("{\"type\":\"api-request-route\"") {
            if let Some(record) = json::parse(line) {
                self.paid = Paid { billing: billing::claude_route(&record), current: self.caught_up };
            }
            return;
        }
        // Most of a transcript is tool output; look closer only at turns.
        if !line.contains("\"type\":\"user\"") && !line.contains("\"type\":\"assistant\"") {
            return;
        }
        let Some(entry) = json::parse(line) else { return };
        if entry.get("isSidechain").is_some_and(Value::is_true) {
            return;
        }
        let Some(message) = entry.get("message") else { return };
        let content = message.get("content");
        match entry.str_at("type") {
            Some("assistant") => {
                for item in content.map(Value::array).unwrap_or_default() {
                    if item.str_at("type") == Some("tool_use") && matches!(item.str_at("name"), Some("Agent" | "Task"))
                    {
                        let input = item.get("input");
                        let background = input.and_then(|input| input.get("run_in_background"));
                        let task = input
                            .and_then(|input| input.str_at("description").or_else(|| input.str_at("subagent_type")))
                            .map(one_line)
                            .unwrap_or_default();
                        let id = item.str_at("id").unwrap_or_default().to_owned();
                        self.subagents.push_back((id, background.is_some_and(Value::is_true), task));
                    }
                }
            }
            Some("user") => {
                let text = match content {
                    Some(Value::String(text)) => text.clone(),
                    Some(Value::Array(items)) => {
                        let mut text = String::new();
                        for item in items {
                            match item.str_at("type") {
                                Some("tool_result") => {
                                    let id = item.str_at("tool_use_id").unwrap_or_default();
                                    self.subagents.retain(|(call, background, _)| call != id || *background);
                                    return;
                                }
                                Some("text") => text.push_str(item.str_at("text").unwrap_or_default()),
                                _ => {}
                            }
                        }
                        text
                    }
                    _ => return,
                };
                if text.starts_with("<task-notification>") {
                    // A background subagent reporting back: the one it names,
                    // else the oldest.
                    let named =
                        self.subagents.iter().position(|(id, bg, _)| *bg && !id.is_empty() && text.contains(id));
                    if let Some(index) = named.or_else(|| self.subagents.iter().position(|(_, bg, _)| *bg)) {
                        self.subagents.remove(index);
                    }
                    return;
                }
                // Notes Claude Code writes in your name, and the summary it
                // starts a compacted conversation with.
                if ["isMeta", "isCompactSummary"].iter().any(|key| entry.get(key).is_some_and(Value::is_true)) {
                    return;
                }
                if let Some(prompt) = prompt_text(&text) {
                    self.prompt = Some(prompt);
                }
            }
            _ => {}
        }
    }
}

/// What you typed, from a user turn: the slash command run, or the text
/// on one line; None for what Claude Code writes in your name.
fn prompt_text(text: &str) -> Option<String> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("<command-name>") {
        let command = rest.split("</command-name>").next()?.trim();
        let args = text.split("<command-args>").nth(1).and_then(|rest| rest.split("</command-args>").next());
        return Some(match args.map(str::trim).filter(|args| !args.is_empty()) {
            Some(args) => format!("{command} {args}"),
            None => command.to_owned(),
        });
    }
    if let Some(rest) = text.strip_prefix("<bash-input>") {
        return Some(format!("! {}", rest.split("</bash-input>").next()?.trim()));
    }
    if text.is_empty()
        || text.starts_with('<')
        || text.starts_with("Caveat:")
        || text.starts_with("[Request interrupted")
    {
        return None;
    }
    Some(one_line(text))
}

/// `text` with every run of whitespace, newlines too, made one space.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_transcript_is_read_to_its_last_whole_line_and_never_from_a_device() {
        // Before, a path to /dev/zero read without end, on the core thread.
        let mut transcript = Transcript { path: "/dev/zero".into(), ..Transcript::default() };
        transcript.read_new();
        assert_eq!(transcript.offset, 0);

        let path = std::env::temp_dir().join(format!("temino-transcript-{}.jsonl", std::process::id()));
        let line = r#"{"type":"queue-operation","operation":"enqueue","content":"hi"}"#;
        std::fs::write(&path, format!("{line}\n{{\"type\":\"user\"")).unwrap();
        let mut transcript = Transcript { path: path.to_string_lossy().into_owned(), ..Transcript::default() };
        transcript.read_new();
        assert_eq!((transcript.queue.len(), transcript.offset), (1, line.len() as u64 + 1));

        // Requests already there may be an earlier run's; the next isn't.
        let route = r#"{"type":"api-request-route","provider":"anthropic","credential":"key"}"#;
        std::fs::write(&path, format!("{route}\n")).unwrap();
        let mut transcript = Transcript { path: path.to_string_lossy().into_owned(), ..Transcript::default() };
        transcript.read_new();
        assert_eq!(transcript.paid, Paid { billing: Some(Billing::Api), current: false });
        std::fs::write(&path, format!("{route}\n{}\n", route.replace("key", "login"))).unwrap();
        transcript.read_new();
        assert_eq!(transcript.paid, Paid { billing: Some(Billing::Plan), current: true });
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn program_names_skip_launchers_paths_and_versions() {
        assert_eq!(program_name("FOO=1 sudo /usr/bin/htop -d 5"), Some("htop"));
        assert_eq!(program_name("npx @anthropic-ai/claude-code@latest"), Some("claude-code"));
        assert_eq!(program_name("env"), None);
    }

    #[test]
    fn agent_commands_are_recognized_through_launchers() {
        assert!(agent_program("claude").is_some());
        assert!(agent_program("haikucode").is_some());
        assert!(agent_program("agent -p \"fix the build\"").is_some());
        assert!(agent_program("claude --resume").is_some());
        assert!(agent_program("/opt/homebrew/bin/codex").is_some());
        assert!(agent_program("npx @anthropic-ai/claude-code@latest").is_some());
        assert!(agent_program("ANTHROPIC_MODEL=x claude -p hi").is_some());
        assert!(agent_program("pnpm dlx @google/gemini-cli").is_some());
        assert!(agent_program("bunx opencode").is_some());
        assert!(agent_program("ls -la").is_none());
        assert!(agent_program("vim claude.md").is_none());
        assert!(agent_program("").is_none());
        assert_eq!(agent_program("npx @anthropic-ai/claude-code@latest"), Some("claude-code"));
        assert_eq!(agent_program("kiro-cli chat"), Some("kiro-cli"));
        assert_eq!(title_program("✳ Fixing the build"), Some("claude"));
    }

    #[test]
    fn titles_and_screens_read_as_states() {
        assert_eq!(title_state("⠐ Fixing the build"), Some(AgentState::Running));
        assert_eq!(title_state("✳ Fixing the build"), Some(AgentState::Idle));
        assert_eq!(title_state("✋  Action Required (temino)"), Some(AgentState::Waiting));
        assert_eq!(title_state("zsh"), None);
        assert_eq!(screen_state("✻ Thinking… (esc to interrupt)"), Some(AgentState::Running));
        assert_eq!(screen_state("Do you want to proceed?\n❯ 1. Yes\n  2. No"), Some(AgentState::Waiting));
        assert_eq!(screen_state("> "), None);
        assert_eq!(screen_state("approve bash: rm -rf target  (Y)es  (N)o"), Some(AgentState::Waiting));
        assert_eq!(screen_state("(Esc to interrupt · Enter queues)"), Some(AgentState::Running));
        assert_eq!(title_state("Cursor Agent - ✅ Ready"), Some(AgentState::Idle));
        assert_eq!(title_state("Fix the build - ⌨️ Running shell command"), Some(AgentState::Running));
        assert_eq!(title_state("Fix the build - 🔐 Waiting for confirmation"), Some(AgentState::Waiting));
        assert_eq!(title_state("vim - notes.md"), None);
        assert_eq!(title_program("Cursor Agent - ⏳ Working"), Some("cursor-agent"));
    }

    fn hooked(said: Said, at: Instant) -> Hooked {
        Hooked { said, at, block: 1, message: None, asks: true, program: None }
    }

    #[test]
    fn hooks_say_what_the_agent_does_until_you_do_something() {
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let quiet = Clues::default();
        // Working holds through a quiet tool call, and a screen that only
        // looks like a question.
        let working = hooked(Said::Working, at(0));
        assert_eq!(hooked_state(&working, quiet, at(60)), Some(AgentState::Running));
        let looks_asking = Clues { screen_waiting: true, ..quiet };
        assert_eq!(hooked_state(&working, looks_asking, at(5)), Some(AgentState::Running));
        // …unless the agent's hooks don't report its questions.
        let codex = Hooked { asks: false, ..working.clone() };
        assert_eq!(hooked_state(&codex, looks_asking, at(5)), Some(AgentState::Waiting));
        // Stopped with Escape, or its title back at rest: the clues decide.
        assert_eq!(hooked_state(&working, Clues { interrupted: Some(at(3)), ..quiet }, at(4)), None);
        let at_rest = Clues { title: Some(AgentState::Idle), ..quiet };
        assert_eq!(hooked_state(&working, at_rest, at(1)), Some(AgentState::Running));
        assert_eq!(hooked_state(&working, at_rest, at(5)), None);
        // Waiting until you answer, then working again.
        let waiting = hooked(Said::Waiting, at(10));
        assert_eq!(hooked_state(&waiting, quiet, at(100)), Some(AgentState::Waiting));
        let answered = Clues { input: Some(at(12)), ..quiet };
        assert_eq!(hooked_state(&waiting, answered, at(13)), Some(AgentState::Running));
        // Done: at rest, whatever the screen says, until a new prompt…
        let done = hooked(Said::Done, at(20));
        let busy_looking = Clues { screen_waiting: true, title: Some(AgentState::Running), busy: true, ..quiet };
        assert_eq!(hooked_state(&done, busy_looking, at(21)), Some(AgentState::Idle));
        assert_eq!(hooked_state(&done, Clues { submitted: Some(at(25)), ..quiet }, at(25)), None);
        // …or a turn it starts itself, once the title has caught up.
        assert_eq!(hooked_state(&done, busy_looking, at(30)), Some(AgentState::Running));
        // A bell or notification after it's done is a question.
        assert_eq!(hooked_state(&done, Clues { notified: Some(at(40)), ..quiet }, at(41)), Some(AgentState::Waiting));
    }

    #[test]
    fn transcripts_give_the_last_prompt_and_open_subagents() {
        let mut transcript = Transcript::default();
        for line in [
            r#"{"type":"user","message":{"role":"user","content":"fix the\nbuild"}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"Caveat: ignore"}}"#,
            r#"{"type":"user","isCompactSummary":true,"message":{"content":"This session is being continued"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"Agent","input":{"description":"Find the\nflaky test"}},{"type":"tool_use","id":"b","name":"Agent","input":{"subagent_type":"Explore","run_in_background":true}},{"type":"tool_use","id":"c","name":"Bash","input":{}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b","content":"launched"}]}}"#,
        ] {
            transcript.line(line);
        }
        assert_eq!(transcript.prompt.as_deref(), Some("fix the build"));
        assert_eq!(transcript.subagents.len(), 2);
        let tasks: Vec<_> = transcript.subagents.iter().map(|(_, _, task)| task.as_str()).collect();
        assert_eq!(tasks, ["Find the flaky test", "Explore"]);
        transcript
            .line(r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"ok"}]}}"#);
        transcript.line(r#"{"type":"user","message":{"content":"<task-notification>b done</task-notification>"}}"#);
        assert!(transcript.subagents.is_empty());
        transcript.line(r#"{"type":"user","message":{"content":"<command-name>/review</command-name><command-args>12</command-args>"}}"#);
        assert_eq!(transcript.prompt.as_deref(), Some("/review 12"));
        for line in [
            r#"{"type":"queue-operation","operation":"enqueue","content":"and the tests"}"#,
            r#"{"type":"queue-operation","operation":"enqueue","content":"<task-notification>x</task-notification>"}"#,
            r#"{"type":"queue-operation","operation":"enqueue","content":"then push"}"#,
        ] {
            transcript.line(line);
        }
        assert_eq!(transcript.prompt.as_deref(), Some("/review 12"));
        assert_eq!(transcript.queued(), 2);
        let queue: Vec<_> = transcript.queue.iter().filter_map(|text| prompt_text(text)).collect();
        assert_eq!(queue, ["and the tests", "then push"]);
        transcript.line(r#"{"type":"queue-operation","operation":"dequeue"}"#);
        transcript.line(r#"{"type":"queue-operation","operation":"remove","content":"then push"}"#);
        assert_eq!(transcript.queued(), 0);
        assert_eq!(project_dir("/Users/a/my.app"), "-Users-a-my-app");
    }
}
