//! Coding agents telling Temino what they're doing, through their own
//! hooks, instead of Temino guessing from titles and screens (agent.rs).
//!
//! Claude Code, Codex, Gemini CLI and Cursor's CLI each run a command on
//! events in a turn: a prompt sent, a permission asked, the turn over.
//! `temino hooks install` (install.rs) registers `temino hook AGENT` for
//! them; it reads the event the agent hands it (JSON on stdin, or as the
//! last argument), says what it means (`translate`) and tells the running
//! Temino over its API socket, without waiting for an answer: hooks hold
//! the agent up while they run.
//!
//! A hook finds its pane by TEMINO_PANE, which the agent passes down from
//! the shell it was started in. Interactive Codex runs its sessions in a
//! shared background server that has the environment of whichever terminal
//! started it, so for Codex Temino matches the session to a pane instead
//! (`route`): the pane running Codex where you just pressed Enter.

pub mod install;

use std::collections::HashMap;
use std::io::IsTerminal;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::agent::Said;
use crate::json::{self, Value};
use crate::remote::quote;
use crate::Locked;

/// What a hook event means for Temino.
#[derive(Debug, PartialEq)]
pub struct Event {
    pub said: Said,
    /// What the agent asks you, for the notification.
    pub message: Option<String>,
    pub session: Option<String>,
    pub cwd: Option<String>,
}

/// The agents with hooks, by the name `temino hook` takes.
pub const AGENTS: [&str; 4] = ["claude", "codex", "gemini", "cursor"];

/// Whether `agent`'s hooks report every question it asks you. Claude
/// Code's do; Codex asks some with no hook, Gemini CLI's ask_user tool has
/// none, and Cursor has no hook for a waiting question at all, so for them
/// what's on screen still counts.
pub fn reports_questions(agent: &str) -> bool {
    agent == "claude"
}

/// What `payload`, the JSON an agent's hook got, means: None for events
/// that change nothing here.
pub fn translate(agent: &str, payload: &Value) -> Option<Event> {
    let event = payload.str_at("hook_event_name").unwrap_or_default();
    let text = |key: &str| payload.str_at(key).map(str::to_owned);
    let (said, message) = match agent {
        "claude" => match event {
            "UserPromptSubmit" => (Said::Working, None),
            "PermissionRequest" => (Said::Waiting, Some(wants(payload))),
            // Registered for the tools that ask you something.
            "PreToolUse" => (Said::Waiting, Some(asks(payload))),
            "Notification" => match payload.str_at("notification_type") {
                Some("permission_prompt" | "elicitation_dialog") => (Said::Waiting, text("message")),
                // Its "still waiting for your input" a minute after a turn,
                // and sign-in news: nothing new.
                _ => return None,
            },
            "Stop" | "StopFailure" => (Said::Done, None),
            _ => return None,
        },
        "codex" => {
            // Codex's background memory agent runs the same hooks.
            if payload.str_at("cwd").is_some_and(|cwd| cwd.trim_end_matches('/').ends_with("/.codex/memories")) {
                return None;
            }
            match event {
                "UserPromptSubmit" => (Said::Working, None),
                "PermissionRequest" => (Said::Waiting, Some(wants(payload))),
                "Stop" => (Said::Done, None),
                "Interrupt" => (Said::Stopped, None),
                _ => return None,
            }
        }
        "gemini" => match event {
            "BeforeAgent" => (Said::Working, None),
            "Notification" => (Said::Waiting, text("message")),
            "AfterAgent" => (Said::Done, None),
            _ => return None,
        },
        "cursor" => match event {
            "beforeSubmitPrompt" => (Said::Working, None),
            "stop" => match payload.str_at("status") {
                Some("aborted") => (Said::Stopped, None),
                _ => (Said::Done, None),
            },
            _ => return None,
        },
        _ => return None,
    };
    let session = ["session_id", "conversation_id"].iter().find_map(|key| text(key));
    let cwd = text("cwd").or_else(|| {
        let roots = payload.get("workspace_roots").map(Value::array).unwrap_or_default();
        roots.first().and_then(Value::str).map(str::to_owned)
    });
    Some(Event { said, message, session, cwd })
}

/// A permission request in a line: the tool, and the command it would run.
fn wants(payload: &Value) -> String {
    let tool = payload.str_at("tool_name").unwrap_or("a tool");
    let input = payload.get("tool_input");
    let detail = input.and_then(|input| {
        ["command", "file_path", "path", "url", "description"].iter().find_map(|key| input.str_at(key))
    });
    match detail {
        Some(detail) => format!("Wants to use {tool}: {}", short(detail)),
        None => format!("Wants to use {tool}"),
    }
}

/// A question tool's question in a line.
fn asks(payload: &Value) -> String {
    let input = payload.get("tool_input");
    let question = input
        .and_then(|input| input.get("questions"))
        .and_then(|questions| questions.array().first())
        .and_then(|first| first.str_at("question"));
    match (payload.str_at("tool_name"), question) {
        (_, Some(question)) => short(question),
        (Some("ExitPlanMode"), None) => "Has a plan for you to approve".to_owned(),
        _ => "Asks you something".to_owned(),
    }
}

fn short(text: &str) -> String {
    let line = crate::agent::one_line(text);
    if line.chars().count() > 100 {
        format!("{}…", line.chars().take(99).collect::<String>())
    } else {
        line
    }
}

/// `temino hook AGENT`: an agent's hook. It never fails the agent: it
/// prints nothing (but what the agent needs back) and exits 0.
pub fn hook(args: &[String]) -> i32 {
    let agent = args.first().map(String::as_str).unwrap_or_default();
    if let Some(event) = json::parse(&payload(&args[1..])).and_then(|payload| translate(agent, &payload)) {
        let env = |key| std::env::var(key).ok().and_then(|value| value.parse::<u64>().ok());
        // Run outside Temino: nothing to tell, unless it's Codex, whose
        // sessions may have no pane in their environment at all.
        if env("TEMINO_PANE").is_some() || agent == "codex" {
            let mut params = format!(
                r#""agent":{},"said":"{}","asks":{}"#,
                quote(agent),
                event.said.word(),
                reports_questions(agent)
            );
            for (key, value) in [("message", &event.message), ("session", &event.session), ("cwd", &event.cwd)] {
                if let Some(value) = value {
                    params.push_str(&format!(r#","{key}":{}"#, quote(value)));
                }
            }
            if let (Some(pane), Some(window)) = (env("TEMINO_PANE"), env("TEMINO_WINDOW").or(Some(1))) {
                params.push_str(&format!(r#","pane":{pane},"window":{window}"#));
            }
            let _ = crate::api::send("agent_hook", &format!("{{{params}}}"));
        }
    }
    // Nothing on stdout: agents read it as the hook's decision (Cursor
    // blocks a tool on output that isn't JSON; empty lets everything by).
    0
}

/// The hook's event: the last argument when it's JSON (Codex's `notify`
/// passes it so), else stdin, unless that's a terminal.
fn payload(args: &[String]) -> String {
    if let Some(last) = args.last().filter(|arg| arg.trim_start().starts_with('{')) {
        return last.clone();
    }
    if std::io::stdin().is_terminal() {
        return String::new();
    }
    // An event past the limit is no event: it reads as none.
    crate::limits::read(std::io::stdin(), crate::limits::HOOK_INPUT)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default()
}

// ---- In Temino: which pane a hook is about ----------------------------------

/// Sessions matched to their pane (window, pane), for hooks that can't say.
fn bindings() -> &'static Mutex<HashMap<String, (u32, u64)>> {
    static BINDINGS: OnceLock<Mutex<HashMap<String, (u32, u64)>>> = OnceLock::new();
    BINDINGS.get_or_init(Default::default)
}

/// How soon after you press Enter in a pane a hook's new turn is that one.
const ENTERED: Duration = Duration::from_secs(10);

/// The `agent_hook` API method: the hook's news, to the pane it's about.
pub fn route(params: &Value) -> Result<String, String> {
    let agent = params.str_at("agent").ok_or("which agent?")?;
    let mut fields =
        format!(r#""said":{},"agent":{}"#, quote(params.str_at("said").ok_or("said what?")?), quote(agent));
    if let Some(message) = params.str_at("message") {
        fields.push_str(&format!(r#","message":{}"#, quote(message)));
    }
    if let Some(asks) = params.get("asks") {
        fields.push_str(&format!(r#","asks":{}"#, crate::api::write(asks)));
    }
    let tell =
        |(window, pane): (u32, u64)| crate::api::ask(window, "agent_state", &format!(r#"{{"pane":{pane},{fields}}}"#));
    let hint = params.num_at("pane").map(|pane| (params.num_at("window").map_or(1, |w| w as u32), pane as u64));
    if agent != "codex" {
        return tell(hint.ok_or("which pane?")?);
    }
    let session = params.str_at("session");
    let bound = session.and_then(|session| bindings().locked().get(session).copied());
    if let Some(bound) = bound {
        match tell(bound) {
            Ok(result) => return Ok(result),
            Err(_) => drop(bindings().locked().remove(session.unwrap_or_default())),
        }
    }
    // Every pane running Codex: (window, pane, folder, ms since Enter).
    let mut panes = Vec::new();
    for window in crate::remote::windows() {
        let Ok(answer) = crate::api::ask(window, "agent_panes", &format!(r#"{{"agent":{}}}"#, quote(agent))) else {
            continue;
        };
        for pane in json::parse(&answer).as_ref().and_then(|a| a.get("panes")).map(Value::array).unwrap_or_default() {
            let Some(id) = pane.num_at("pane") else { continue };
            let cwd = pane.str_at("cwd").unwrap_or_default().to_owned();
            panes.push(Candidate { window, pane: id as u64, cwd, entered: pane.num_at("entered_ms_ago") });
        }
    }
    let said = params.str_at("said").and_then(Said::parse);
    let found = pick(&panes, params.str_at("cwd"), hint, said == Some(Said::Working)).ok_or("no pane runs it")?;
    if let Some(session) = session {
        let mut bindings = bindings().locked();
        if bindings.len() > 256 {
            bindings.clear();
        }
        bindings.insert(session.to_owned(), found);
    }
    tell(found)
}

/// A pane running the agent, as `agent_panes` lists it.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub window: u32,
    pub pane: u64,
    pub cwd: String,
    /// Milliseconds since you last pressed Enter in it.
    pub entered: Option<f64>,
}

/// The pane a session's hook is about: of those in its folder (if any
/// are), for a new turn the one you just pressed Enter in; else the only
/// one, or the one the hook's environment names.
pub fn pick(panes: &[Candidate], cwd: Option<&str>, hint: Option<(u32, u64)>, new_turn: bool) -> Option<(u32, u64)> {
    let here: Vec<&Candidate> = panes.iter().filter(|pane| cwd.is_some_and(|cwd| pane.cwd == cwd)).collect();
    let pool: Vec<&Candidate> = if here.is_empty() { panes.iter().collect() } else { here };
    let at = |pane: &Candidate| (pane.window, pane.pane);
    if new_turn {
        let recent = pool
            .iter()
            .filter(|pane| pane.entered.is_some_and(|ms| ms < ENTERED.as_millis() as f64))
            .min_by(|a, b| a.entered.unwrap_or(f64::MAX).total_cmp(&b.entered.unwrap_or(f64::MAX)));
        if let Some(pane) = recent {
            return Some(at(pane));
        }
    }
    match pool.as_slice() {
        [only] => Some(at(only)),
        _ => hint.filter(|hint| pool.iter().any(|pane| at(pane) == *hint)),
    }
}

#[cfg(test)]
mod tests;
