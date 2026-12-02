//! `temino hooks [install|uninstall] [AGENT…]`: registers `temino hook`
//! with each coding agent, in the form that agent takes:
//!
//! - Claude Code and Codex: a plugin, from a marketplace folder Temino
//!   writes in its settings directory, installed with the agent's own
//!   `plugin` commands. Codex then asks you to trust its hooks (`/hooks`).
//! - Gemini CLI: an extension, linked from that folder. Hooks in its
//!   settings file are skipped in folders you haven't trusted; an
//!   extension's aren't.
//! - Cursor: entries in ~/.cursor/hooks.json. Its CLI runs a plugin's hooks
//!   for tools but not for turns, and turns are what Temino needs.
//!
//! Every hook runs this very `temino` by its full path, so it works from
//! an agent started anywhere: the hook itself finds out whether it runs in
//! Temino.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::AGENTS;
use crate::json::{self, Value};
use crate::remote::quote;

/// The marketplace, plugin and extension name everywhere.
const NAME: &str = "temino";
const DESCRIPTION: &str = "Tells Temino what the agent is doing: working, waiting for you, or done.";

pub fn run(args: &[String]) -> i32 {
    let (verb, rest) = match args.first().map(String::as_str) {
        Some(verb @ ("install" | "uninstall" | "status")) => (verb, &args[1..]),
        None => ("status", args),
        Some(other) if AGENTS.contains(&other) => ("status", args),
        Some(other) => {
            eprintln!("temino hooks: {other}? (temino hooks [install|uninstall] [claude codex gemini cursor])");
            return 1;
        }
    };
    if let Some(unknown) = rest.iter().find(|name| !AGENTS.contains(&name.as_str())) {
        eprintln!("temino hooks: {unknown} isn't one of {}", AGENTS.join(", "));
        return 1;
    }
    let named = !rest.is_empty();
    let agents: Vec<&str> = if named { rest.iter().map(String::as_str).collect() } else { AGENTS.to_vec() };
    let exe = match std::env::current_exe().and_then(|exe| exe.canonicalize()) {
        Ok(exe) => exe.to_string_lossy().into_owned(),
        Err(error) => {
            eprintln!("temino hooks: where am I? {error}");
            return 1;
        }
    };
    let mut failed = false;
    for agent in agents {
        let cli = agent_cli(agent);
        let line = match (verb, &cli) {
            // Not asked for by name: only the agents you have.
            (_, None) if !named => format!("not installed ({})", cli_names(agent).join(" or ")),
            (_, None) => {
                failed = true;
                format!("can't find {} on your PATH", cli_names(agent).join(" or "))
            }
            ("install", Some(cli)) => match install(agent, cli, &exe) {
                Ok(note) => format!("on{note}"),
                Err(error) => {
                    failed = true;
                    format!("failed: {error}")
                }
            },
            ("uninstall", Some(cli)) => match uninstall(agent, cli) {
                Ok(()) => "off".to_owned(),
                Err(error) => {
                    failed = true;
                    format!("failed: {error}")
                }
            },
            (_, Some(_)) => status(agent, &exe).to_owned(),
        };
        println!("{:<12} {line}", label(agent));
    }
    if verb == "status" && !named {
        println!("\n`temino hooks install` turns them on for every agent you have; restart running agents after.");
    }
    i32::from(failed)
}

fn label(agent: &str) -> &'static str {
    match agent {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "gemini" => "Gemini CLI",
        _ => "Cursor",
    }
}

fn cli_names(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude" => &["claude"],
        "codex" => &["codex"],
        "gemini" => &["gemini"],
        _ => &["cursor-agent", "agent"],
    }
}

/// The agent's own command, from PATH.
fn agent_cli(agent: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    cli_names(agent).iter().find_map(|name| {
        std::env::split_paths(&path).map(|dir| dir.join(name)).find(|candidate| {
            use std::os::unix::fs::PermissionsExt;
            candidate.metadata().is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
    })
}

/// The command a hook runs: this `temino`, by its full path, quoted for
/// the shell the agent runs it in.
pub fn hook_command(exe: &str, agent: &str) -> String {
    format!("'{}' hook {agent}", exe.replace('\'', r"'\''"))
}

/// Where Temino keeps the plugins and extension it registers.
fn plugins_dir(agent: &str) -> PathBuf {
    Path::new(&crate::settings_dir()).join("agent-hooks").join(agent)
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

/// The agents' own settings folders, as they look them up.
fn claude_dir() -> PathBuf {
    std::env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .map_or_else(|| home().join(".claude"), PathBuf::from)
}

fn codex_dir() -> PathBuf {
    std::env::var("CODEX_HOME").ok().filter(|d| !d.is_empty()).map_or_else(|| home().join(".codex"), PathBuf::from)
}

fn gemini_dir() -> PathBuf {
    let base = std::env::var("GEMINI_CLI_HOME").ok().filter(|d| !d.is_empty()).map_or_else(home, PathBuf::from);
    base.join(".gemini")
}

fn cursor_hooks() -> PathBuf {
    home().join(".cursor").join("hooks.json")
}

// ---- What each agent is given -----------------------------------------------

/// One hook handler list, in the shape Claude Code, Codex and Gemini CLI
/// share: `{"matcher"?, "hooks": [{"type": "command", …}]}`.
fn handler(command: &str, matcher: Option<&str>, extra: &str) -> String {
    let matcher = matcher.map(|m| format!(r#""matcher":{},"#, quote(m))).unwrap_or_default();
    format!(r#"[{{{matcher}"hooks":[{{"type":"command","command":{}{extra}}}]}}]"#, quote(command))
}

/// The events each agent tells Temino of (hooks.rs `translate` reads them),
/// with a matcher where only some of an event's kind matter, and as a
/// hooks file. Hooks hold their agent up while they run; `temino hook`
/// takes milliseconds, and the timeouts are only a backstop.
pub fn hooks_file(agent: &str, command: &str) -> String {
    let events: Vec<(&str, Option<&str>, &str)> = match agent {
        "claude" => vec![
            ("UserPromptSubmit", None, r#","timeout":5"#),
            ("PermissionRequest", None, r#","timeout":5"#),
            // The tools that stop to ask you something.
            ("PreToolUse", Some("AskUserQuestion|ExitPlanMode"), r#","timeout":5"#),
            ("Notification", Some("permission_prompt|elicitation_dialog"), r#","timeout":5"#),
            ("Stop", None, r#","timeout":5"#),
            ("StopFailure", None, r#","timeout":5"#),
        ],
        // Codex runs hooks in a login shell; those that needn't hold it up
        // don't.
        "codex" => vec![
            ("UserPromptSubmit", None, r#","async":true,"timeout":5"#),
            ("PermissionRequest", None, r#","timeout":5"#),
            ("Stop", None, r#","async":true,"timeout":5"#),
            ("Interrupt", None, r#","timeout":1"#),
        ],
        // Gemini CLI's timeouts are milliseconds.
        "gemini" => vec![
            ("BeforeAgent", None, r#","name":"temino","timeout":3000"#),
            ("Notification", None, r#","name":"temino","timeout":3000"#),
            ("AfterAgent", None, r#","name":"temino","timeout":3000"#),
        ],
        _ => return cursor_hooks_file(None, command),
    };
    let fields: Vec<String> = events
        .iter()
        .map(|(event, matcher, extra)| format!("{}:{}", quote(event), handler(command, *matcher, extra)))
        .collect();
    pretty(&format!(r#"{{"hooks":{{{}}}}}"#, fields.join(",")))
}

/// The events Cursor's CLI fires for turns. It has no hook for waiting on
/// you; its window title says so instead (agent.rs `title_state`).
const CURSOR_EVENTS: [&str; 2] = ["beforeSubmitPrompt", "stop"];

/// ~/.cursor/hooks.json as `existing` (its text, if there is one) with
/// Temino's hooks in it, or without them when `command` is empty.
fn cursor_hooks_file(existing: Option<&str>, command: &str) -> String {
    let parsed = existing.and_then(json::parse);
    let mut root = match parsed {
        Some(Value::Object(fields)) => fields,
        _ => vec![("version".to_owned(), Value::Number(1.0))],
    };
    let mut hooks = match root.iter().position(|(key, _)| key == "hooks") {
        Some(index) => match root.remove(index).1 {
            Value::Object(hooks) => hooks,
            _ => Vec::new(),
        },
        None => Vec::new(),
    };
    for (_, entries) in &mut hooks {
        if let Value::Array(list) = entries {
            list.retain(|entry| !is_ours(entry.str_at("command").unwrap_or_default()));
        }
    }
    hooks.retain(|(_, entries)| !entries.array().is_empty());
    if !command.is_empty() {
        for event in CURSOR_EVENTS {
            let ours = Value::Object(vec![
                ("command".to_owned(), Value::String(command.to_owned())),
                ("timeout".to_owned(), Value::Number(5.0)),
            ]);
            match hooks.iter_mut().find(|(key, _)| key == event) {
                Some((_, Value::Array(list))) => list.push(ours),
                _ => hooks.push((event.to_owned(), Value::Array(vec![ours]))),
            }
        }
    }
    root.push(("hooks".to_owned(), Value::Object(hooks)));
    pretty(&crate::api::write(&Value::Object(root)))
}

/// Whether a hook command is one `temino hooks install` wrote.
fn is_ours(command: &str) -> bool {
    command.contains("temino") && command.trim_end().ends_with(" hook cursor")
}

/// JSON text again, indented two spaces, for files people read.
fn pretty(text: &str) -> String {
    fn put(value: &Value, depth: usize, out: &mut String) {
        let pad = "  ".repeat(depth + 1);
        let end = "  ".repeat(depth);
        match value {
            Value::Array(items) if !items.is_empty() => {
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    out.push_str(&pad);
                    put(item, depth + 1, out);
                    out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
                }
                out.push_str(&end);
                out.push(']');
            }
            Value::Object(fields) if !fields.is_empty() => {
                out.push_str("{\n");
                for (i, (key, item)) in fields.iter().enumerate() {
                    out.push_str(&format!("{pad}{}: ", quote(key)));
                    put(item, depth + 1, out);
                    out.push_str(if i + 1 < fields.len() { ",\n" } else { "\n" });
                }
                out.push_str(&end);
                out.push('}');
            }
            other => out.push_str(&crate::api::write(other)),
        }
    }
    let mut out = String::new();
    match json::parse(text) {
        Some(value) => put(&value, 0, &mut out),
        None => out.push_str(text),
    }
    out.push('\n');
    out
}

/// A version that changes with what the hooks run, so the agents that
/// copy a plugin into a cache take a new one.
fn version(hooks: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hooks.hash(&mut hasher);
    format!("{}+{:08x}", env!("CARGO_PKG_VERSION"), hasher.finish() as u32)
}

/// Writes `files` (path under `dir`, contents) afresh.
fn write_tree(dir: &Path, files: &[(&str, String)]) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(dir);
    for (path, contents) in files {
        let path = dir.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&path, contents).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

// ---- Install, uninstall, status ---------------------------------------------

/// Runs the agent's CLI; its error when it fails.
fn agent_command(cli: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(cli)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{}: {e}", cli.display()))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    if output.status.success() {
        return Ok(text(&output.stdout));
    }
    let said = [text(&output.stderr), text(&output.stdout)].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
    let said = said.lines().last().unwrap_or_default().to_owned();
    Err(format!("{} {}: {said}", cli.file_name().unwrap_or_default().to_string_lossy(), args.join(" ")))
}

/// Registers the hooks; a note on what's left to do, if anything.
fn install(agent: &str, cli: &Path, exe: &str) -> Result<String, String> {
    let command = hook_command(exe, agent);
    let hooks = hooks_file(agent, &command);
    let version = version(&hooks);
    let dir = plugins_dir(agent);
    let id = format!("{NAME}@{NAME}");
    let dir_text = dir.to_string_lossy().into_owned();
    match agent {
        "claude" => {
            let plugin = format!(
                r#"{{"name":"{NAME}","version":{},"description":{},"author":{{"name":"Temino"}}}}"#,
                quote(&version),
                quote(DESCRIPTION)
            );
            let market = format!(
                r#"{{"name":"{NAME}","owner":{{"name":"Temino"}},"plugins":[{{"name":"{NAME}","source":"./plugin","description":{},"version":{}}}]}}"#,
                quote(DESCRIPTION),
                quote(&version)
            );
            write_tree(
                &dir,
                &[
                    (".claude-plugin/marketplace.json", pretty(&market)),
                    ("plugin/.claude-plugin/plugin.json", pretty(&plugin)),
                    ("plugin/hooks/hooks.json", hooks),
                ],
            )?;
            // Afresh, so a moved Temino or a new version takes.
            let _ = agent_command(cli, &["plugin", "uninstall", &id]);
            let _ = agent_command(cli, &["plugin", "marketplace", "remove", NAME]);
            agent_command(cli, &["plugin", "marketplace", "add", &dir_text])?;
            agent_command(cli, &["plugin", "install", &id])?;
            Ok(String::new())
        }
        "codex" => {
            let plugin = format!(
                r#"{{"name":"{NAME}","version":{},"description":{},"author":{{"name":"Temino"}}}}"#,
                quote(&version),
                quote(DESCRIPTION)
            );
            let market = format!(
                r#"{{"name":"{NAME}","owner":{{"name":"Temino"}},"plugins":[{{"name":"{NAME}","description":{},"source":"./plugins/{NAME}","policy":{{"installation":"AVAILABLE","authentication":"ON_INSTALL"}},"version":{},"category":"productivity"}}]}}"#,
                quote(DESCRIPTION),
                quote(&version)
            );
            write_tree(
                &dir,
                &[
                    (".agents/plugins/marketplace.json", pretty(&market)),
                    ("plugins/temino/.codex-plugin/plugin.json", pretty(&plugin)),
                    ("plugins/temino/hooks/hooks.json", hooks),
                ],
            )?;
            let _ = agent_command(cli, &["plugin", "remove", &id]);
            let _ = agent_command(cli, &["plugin", "marketplace", "remove", NAME]);
            agent_command(cli, &["plugin", "marketplace", "add", &dir_text])?;
            agent_command(cli, &["plugin", "add", &id])?;
            Ok(" — in Codex, run /hooks and trust Temino's (Codex runs no hook until you do)".to_owned())
        }
        "gemini" => {
            let manifest =
                format!(r#"{{"name":"{NAME}","version":{},"description":{}}}"#, quote(&version), quote(DESCRIPTION));
            write_tree(&dir, &[("gemini-extension.json", pretty(&manifest)), ("hooks/hooks.json", hooks)])?;
            let _ = agent_command(cli, &["extensions", "uninstall", NAME]);
            agent_command(cli, &["extensions", "link", &dir_text, "--consent"])?;
            Ok(String::new())
        }
        _ => {
            let path = cursor_hooks();
            let existing = std::fs::read_to_string(&path).ok();
            if existing.as_deref().is_some_and(|text| json::parse(text).is_none()) {
                return Err(format!("{} isn't plain JSON (comments?); add Temino's hooks by hand", path.display()));
            }
            let text = cursor_hooks_file(existing.as_deref(), &command);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            if !crate::store::write_atomic(&path.to_string_lossy(), text.as_bytes(), false) {
                return Err(format!("couldn't save {}", path.display()));
            }
            // Cursor has no hook for a question; its title says so, but
            // only with its status indicators on (they're off by default).
            let config = std::fs::read_to_string(home().join(".cursor/cli-config.json")).ok();
            let indicators = config.as_deref().and_then(json::parse).and_then(|config| {
                config.get("display").and_then(|display| display.get("showStatusIndicators")).map(Value::is_true)
            });
            Ok(match indicators {
                Some(true) => String::new(),
                _ => " — run /status-indicators in Cursor once, so Temino sees when it waits for you".to_owned(),
            })
        }
    }
}

fn uninstall(agent: &str, cli: &Path) -> Result<(), String> {
    let id = format!("{NAME}@{NAME}");
    let result = match agent {
        "claude" => agent_command(cli, &["plugin", "uninstall", &id])
            .and(agent_command(cli, &["plugin", "marketplace", "remove", NAME]))
            .map(drop),
        "codex" => agent_command(cli, &["plugin", "remove", &id])
            .and(agent_command(cli, &["plugin", "marketplace", "remove", NAME]))
            .map(drop),
        "gemini" => agent_command(cli, &["extensions", "uninstall", NAME]).map(drop),
        _ => {
            let path = cursor_hooks();
            let Ok(existing) = std::fs::read_to_string(&path) else { return Ok(()) };
            let text = cursor_hooks_file(Some(&existing), "");
            if crate::store::write_atomic(&path.to_string_lossy(), text.as_bytes(), false) {
                Ok(())
            } else {
                Err(format!("couldn't save {}", path.display()))
            }
        }
    };
    // Gone either way: not installed is what was asked for.
    if status_of(agent).is_none() {
        let _ = std::fs::remove_dir_all(plugins_dir(agent));
        return Ok(());
    }
    result
}

/// The hook command registered with the agent, if any is.
fn status_of(agent: &str) -> Option<String> {
    let read = |path: PathBuf| std::fs::read_to_string(path).ok();
    let ours = |hooks: Option<String>| -> Option<String> {
        let hooks = json::parse(&hooks?)?;
        let mut found = None;
        find_command(&hooks, &mut found);
        found
    };
    match agent {
        "claude" => {
            let installed = read(claude_dir().join("plugins/installed_plugins.json"))?;
            installed.contains(&format!("\"{NAME}@{NAME}\"")).then_some(())?;
            ours(read(plugins_dir(agent).join("plugin/hooks/hooks.json")))
        }
        "codex" => {
            let config = read(codex_dir().join("config.toml"))?;
            config.contains(&format!("[plugins.\"{NAME}@{NAME}\"]")).then_some(())?;
            ours(read(plugins_dir(agent).join("plugins/temino/hooks/hooks.json")))
        }
        "gemini" => {
            gemini_dir().join("extensions").join(NAME).exists().then_some(())?;
            ours(read(plugins_dir(agent).join("hooks/hooks.json")))
        }
        _ => {
            let hooks = json::parse(&read(cursor_hooks())?)?;
            let stop = hooks.get("hooks")?.get("stop")?.array();
            stop.iter().filter_map(|entry| entry.str_at("command")).find(|c| is_ours(c)).map(str::to_owned)
        }
    }
}

/// The first `command` in a hooks file.
fn find_command(value: &Value, found: &mut Option<String>) {
    if found.is_some() {
        return;
    }
    match value {
        Value::Object(fields) => {
            if let Some(command) = value.str_at("command") {
                *found = Some(command.to_owned());
                return;
            }
            fields.iter().for_each(|(_, item)| find_command(item, found));
        }
        Value::Array(items) => items.iter().for_each(|item| find_command(item, found)),
        _ => {}
    }
}

fn status(agent: &str, exe: &str) -> &'static str {
    match status_of(agent) {
        Some(command) if command == hook_command(exe, agent) => "on",
        Some(_) => "on, for another Temino (temino hooks install points them at this one)",
        None => "off",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_commands_quote_the_path() {
        assert_eq!(
            hook_command("/Applications/Temino.app/Contents/MacOS/temino", "codex"),
            "'/Applications/Temino.app/Contents/MacOS/temino' hook codex"
        );
        assert_eq!(hook_command("/tmp/it's/temino", "claude"), r"'/tmp/it'\''s/temino' hook claude");
    }

    #[test]
    fn hooks_files_are_json_with_each_event() {
        for agent in AGENTS {
            let text = hooks_file(agent, "'/t' hook x");
            let value = json::parse(&text).unwrap_or_else(|| panic!("{agent}: {text}"));
            assert!(value.get("hooks").is_some(), "{agent}");
        }
        let claude = json::parse(&hooks_file("claude", "c")).unwrap();
        let pre = &claude.get("hooks").unwrap().get("PreToolUse").unwrap().array()[0];
        assert_eq!(pre.str_at("matcher"), Some("AskUserQuestion|ExitPlanMode"));
        assert_eq!(pre.get("hooks").unwrap().array()[0].str_at("command"), Some("c"));
    }

    #[test]
    fn cursor_hooks_keep_everyone_elses() {
        let mine = "'/Applications/Temino.app/Contents/MacOS/temino' hook cursor";
        let theirs = r#"{"version":1,"hooks":{"stop":[{"command":"./audit.sh"}],"afterFileEdit":[{"command":"fmt"}]}}"#;
        let added = cursor_hooks_file(Some(theirs), mine);
        let value = json::parse(&added).unwrap();
        let hooks = value.get("hooks").unwrap();
        let stop: Vec<_> = hooks.get("stop").unwrap().array().iter().filter_map(|e| e.str_at("command")).collect();
        assert_eq!(stop, ["./audit.sh", mine]);
        assert_eq!(hooks.get("beforeSubmitPrompt").unwrap().array().len(), 1);
        assert_eq!(hooks.get("afterFileEdit").unwrap().array().len(), 1);
        // Again: still one of ours, not two.
        let again = json::parse(&cursor_hooks_file(Some(&added), mine)).unwrap();
        assert_eq!(again.get("hooks").unwrap().get("stop").unwrap().array().len(), 2);
        // Off: theirs as they were, and no empty lists left behind.
        let removed = json::parse(&cursor_hooks_file(Some(&added), "")).unwrap();
        let hooks = removed.get("hooks").unwrap();
        assert_eq!(hooks.get("stop").unwrap().array().len(), 1);
        assert!(hooks.get("beforeSubmitPrompt").is_none());
        assert_eq!(removed.num_at("version"), Some(1.0));
    }
}
