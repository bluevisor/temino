//! Finds transcripts, and which session you last typed in. That one is "the
//! current one", not the one that wrote last, or two sessions working at once
//! would take turns in the model panel.

use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub type Transcripts = HashMap<String, (SystemTime, PathBuf)>;

/// Every `projects/<project>/<session>.jsonl`, by session id. Subagent
/// transcripts sit one level deeper and are not sessions of their own.
pub fn transcripts(claude: &Path) -> Transcripts {
    let mut all = Transcripts::new();
    let Ok(projects) = std::fs::read_dir(claude.join("projects")) else { return all };
    for project in projects.flatten() {
        let Ok(files) = std::fs::read_dir(project.path()) else { continue };
        for f in files.flatten() {
            let p = f.path();
            if p.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            let Some(id) = p.file_stem().map(|s| s.to_string_lossy().into_owned()) else { continue };
            let Ok(t) = f.metadata().and_then(|m| m.modified()) else { continue };
            // A resumed session can sit under two folders; the newer one is live.
            if all.get(&id).is_none_or(|(old, _)| *old < t) {
                all.insert(id, (t, p));
            }
        }
    }
    all
}

pub fn current(claude: &Path, all: &Transcripts) -> Option<PathBuf> {
    let typed = tail(&claude.join("history.jsonl")).and_then(|s| last_session(&s));
    typed.and_then(|id| all.get(&id)).or_else(|| all.values().max_by_key(|(t, _)| *t)).map(|(_, p)| p.clone())
}

/// The end of the file. Prompts can be long, so allow for a few big ones.
fn tail(p: &Path) -> Option<String> {
    let mut f = std::fs::File::open(p).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(256 * 1024))).ok()?;
    let b = crate::limits::read(f.take(256 * 1024), crate::limits::SMALL_FILE).ok()?;
    Some(String::from_utf8_lossy(&b).into_owned())
}

/// The session of the newest prompt. Only the id is taken from the line.
fn last_session(history: &str) -> Option<String> {
    history.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()?["sessionId"].as_str().map(String::from))
}

#[cfg(test)]
mod tests {
    #[test]
    fn newest_prompt_wins_and_half_lines_are_skipped() {
        let h = "ay\":1,\"sessionId\":\"cut\"}\n{\"display\":\"x\",\"sessionId\":\"a\"}\n{\"display\":\"y\",\"sessionId\":\"b\"}\n{\"displ";
        assert_eq!(super::last_session(h).as_deref(), Some("b"));
        assert_eq!(super::last_session(""), None);
    }
}
