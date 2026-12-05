//! The command history: Up/Down recall and autosuggestions, saved per
//! machine (`load`), for AI requests (`load_asked`) and per pane (`local`).

/// Reverses `History::save`'s escaping (`\\` and `\n`).
pub(super) fn unescape(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

pub struct History {
    pub entries: Vec<String>,
    path: String,
}

impl History {
    const LIMIT: usize = 5000;

    /// Temino's own history, seeded from ~/.bash_history the first time.
    pub fn load() -> History {
        Self::read("history", true)
    }

    /// What was asked in AI mode, kept apart: a request in plain words is
    /// no command to suggest at the shell prompt.
    pub fn load_asked() -> History {
        Self::read("ai_history", false)
    }

    /// One pane's own history, what its Up and Down recall: in memory, and
    /// written down with the pane's session at quit (`save_to`).
    pub fn local() -> History {
        History { entries: Vec::new(), path: String::new() }
    }

    /// A pane's history as `save_to` wrote it; None when there's no file.
    pub fn load_from(path: &str) -> Option<History> {
        let text = std::fs::read_to_string(path).ok()?;
        Some(History { entries: Self::clean(text.lines().map(unescape).collect()), path: String::new() })
    }

    fn read(name: &str, seed: bool) -> History {
        let path = format!("{}/{name}", crate::settings_dir());
        let entries: Vec<String> = match std::fs::read_to_string(&path) {
            Ok(text) => text.lines().map(unescape).collect(),
            Err(_) if seed => {
                let home = std::env::var("HOME").unwrap_or_else(|_| "/boot/home".into());
                std::fs::read_to_string(format!("{home}/.bash_history"))
                    .map(|text| text.lines().filter(|l| !l.starts_with('#')).map(str::to_owned).collect())
                    .unwrap_or_default()
            }
            Err(_) => Vec::new(),
        };
        History { entries: Self::clean(entries), path }
    }

    /// Blank lines and repeats dropped (the newest copy stays), cut to the limit.
    fn clean(mut entries: Vec<String>) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        entries.reverse();
        entries.retain(|entry| !entry.trim().is_empty() && seen.insert(entry.clone()));
        entries.truncate(Self::LIMIT);
        entries.reverse();
        entries
    }

    pub fn push(&mut self, entry: &str) {
        let entry = entry.trim_end();
        if entry.trim().is_empty() || entry.starts_with(' ') {
            return;
        }
        self.entries.retain(|e| e != entry);
        self.entries.push(entry.to_owned());
        if self.entries.len() > Self::LIMIT {
            self.entries.remove(0);
        }
        if !self.path.is_empty() {
            crate::create_private_dir(&crate::settings_dir());
            self.save_to(&self.path);
        }
    }

    pub fn save_to(&self, path: &str) {
        let text: String = self.entries.iter().map(|e| e.replace('\\', "\\\\").replace('\n', "\\n") + "\n").collect();
        crate::write_private(path, text);
    }
}
