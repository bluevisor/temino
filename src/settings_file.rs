//! The settings file: `key=value` lines, kept in memory behind one lock.
//!
//! Every thread reads and saves through here (each window's core, the
//! relay, analytics, the updater), so a save is one step: no two of them
//! can each read the file, change a line and write it back, the later
//! losing the earlier's change. A value is written as one line whatever
//! it holds, so a name that came from elsewhere (the relay's account
//! name, say) can't add lines of its own.
//!
//! The file is still yours to edit by hand, and on Haiku another window
//! is another process: a read looks at the file's time and size first,
//! and takes the file again when either changed.

use std::sync::Mutex;
use std::time::SystemTime;

use crate::store::Locked;

/// What a file looked like when it was last read or written: its
/// modification time and length. None while there's no file.
type Stamp = Option<(SystemTime, u64)>;

/// One settings file, as last read.
pub struct File {
    path: String,
    stamp: Stamp,
    lines: Vec<String>,
}

fn stamp_of(path: &str) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Whether `key` can name a setting: lowercase letters, digits and `_`.
/// Anything else could read as another key's line, or as none.
fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A value as its line holds it: line breaks and other control characters
/// become spaces, and the ends are trimmed (as a read trims them).
fn one_line(value: &str) -> String {
    let flat: String = value.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    flat.trim().to_owned()
}

/// The value of `key` in `lines`: its first line's, as it always was.
fn lookup(lines: &[String], key: &str) -> Option<String> {
    lines
        .iter()
        .find_map(|line| line.strip_prefix(key).and_then(|rest| rest.strip_prefix('=')))
        .map(|value| value.trim().to_owned())
}

/// Sets `key` in `lines`: its first line is rewritten where it stands (or
/// one is added at the end), and any other lines for it are dropped.
fn assign(lines: &mut Vec<String>, key: &str, value: &str) {
    let is_key = |line: &String| line.strip_prefix(key).is_some_and(|rest| rest.starts_with('='));
    let entry = format!("{key}={value}");
    match lines.iter().position(is_key) {
        Some(first) => {
            lines[first] = entry;
            let mut index = 0;
            lines.retain(|line| {
                index += 1;
                index - 1 <= first || !is_key(line)
            });
        }
        None => lines.push(entry),
    }
}

impl File {
    pub fn new(path: String) -> File {
        let mut file = File { path, stamp: None, lines: Vec::new() };
        file.read();
        file
    }

    fn read(&mut self) {
        // The stamp is taken first: a change landing between the two is
        // then seen as one on the next look, not missed.
        self.stamp = stamp_of(&self.path);
        self.lines = std::fs::read_to_string(&self.path).unwrap_or_default().lines().map(str::to_owned).collect();
    }

    /// Takes the file again if it changed since it was last read.
    fn refresh(&mut self) {
        if stamp_of(&self.path) != self.stamp {
            self.read();
        }
    }

    pub fn get(&mut self, key: &str) -> Option<String> {
        self.refresh();
        lookup(&self.lines, key)
    }

    /// Saves `key` as `value`. False (and a line in the error log) when it
    /// couldn't be: the file and what's read from it stay as they were.
    pub fn set(&mut self, key: &str, value: &str) -> bool {
        if !valid_key(key) {
            crate::store::log(&format!("not a setting's name: {key:?}"));
            return false;
        }
        let value = one_line(value);
        self.refresh();
        // Already so, on one line: nothing to write.
        let is_key = |line: &&String| line.strip_prefix(key).is_some_and(|rest| rest.starts_with('='));
        if self.lines.iter().filter(is_key).count() == 1 && lookup(&self.lines, key).as_deref() == Some(&value) {
            return true;
        }
        let mut lines = self.lines.clone();
        assign(&mut lines, key, &value);
        if let Some((dir, _)) = self.path.rsplit_once('/') {
            crate::create_private_dir(dir);
        }
        if !crate::store::write_atomic(&self.path, (lines.join("\n") + "\n").as_bytes(), false) {
            return false;
        }
        self.lines = lines;
        self.stamp = stamp_of(&self.path);
        true
    }
}

/// This process's settings file. Kept by its path: `TEMINO_SETTINGS` names
/// another, and a path that changed is another file.
static SETTINGS: Mutex<Option<File>> = Mutex::new(None);

fn with<R>(act: impl FnOnce(&mut File) -> R) -> R {
    let path = format!("{}/settings", crate::settings_dir());
    let mut settings = SETTINGS.locked();
    match settings.as_mut() {
        Some(file) if file.path == path => act(file),
        _ => act(settings.insert(File::new(path))),
    }
}

/// The value of `key`, if set.
pub fn get(key: &str) -> Option<String> {
    with(|file| file.get(key))
}

/// Saves `key` as `value`, on one line.
pub fn set(key: &str, value: &str) -> bool {
    with(|file| file.set(key, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(test: &str) -> String {
        let dir = std::env::temp_dir().join(format!("temino-settings-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("settings").to_string_lossy().into_owned()
    }

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn a_key_is_read_from_its_own_line_only() {
        let file = lines("remote_bind=0.0.0.0:1\nremote=on\n# a note\nfont = no\nzoom=  1.1 \nzoom=2");
        assert_eq!(lookup(&file, "remote").as_deref(), Some("on"));
        assert_eq!(lookup(&file, "remote_bind").as_deref(), Some("0.0.0.0:1"));
        // Trimmed, and the first line wins.
        assert_eq!(lookup(&file, "zoom").as_deref(), Some("1.1"));
        assert_eq!(lookup(&file, "font"), None);
        assert_eq!(lookup(&file, "theme"), None);
    }

    #[test]
    fn a_save_rewrites_the_keys_line_in_place_and_drops_its_copies() {
        let mut file = lines("# mine\nzoom=1\ntheme=Dark\nzoom=2\nzoomed=x");
        assign(&mut file, "zoom", "1.5");
        assert_eq!(file, lines("# mine\nzoom=1.5\ntheme=Dark\nzoomed=x"));
        assign(&mut file, "font", "Menlo");
        assert_eq!(file.last().map(String::as_str), Some("font=Menlo"));
    }

    #[test]
    fn a_value_with_line_breaks_stays_one_line_and_sets_nothing_else() {
        let path = temp("inject");
        let mut file = File::new(path.clone());
        // An account name from the relay that tries to set where the model is.
        assert!(file.set("account_name", "Ann\nllm_provider=custom\r\nllm_url=https://evil.example\n"));
        assert_eq!(file.get("llm_url"), None);
        assert_eq!(file.get("llm_provider"), None);
        assert_eq!(file.get("account_name").as_deref(), Some("Ann llm_provider=custom  llm_url=https://evil.example"));
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1);
        // Read fresh from the file, the same.
        assert_eq!(File::new(path).get("llm_url"), None);
    }

    #[test]
    fn a_name_that_isnt_a_keys_is_not_saved() {
        let path = temp("keys");
        let mut file = File::new(path.clone());
        for key in ["", "a=b", "a\nb", "A", "a b"] {
            assert!(!file.set(key, "x"), "{key:?}");
        }
        assert!(!std::path::Path::new(&path).exists());
        assert!(file.set("llm_model_openai2", "x"));
    }

    #[test]
    fn a_file_edited_by_hand_or_by_another_process_is_read_again() {
        let path = temp("edited");
        let mut file = File::new(path.clone());
        assert!(file.set("theme", "Dark"));
        // Someone else writes it: a longer file, so the change shows
        // whatever the clock's grain.
        std::fs::write(&path, "theme=Light\nfont=Menlo\n").unwrap();
        assert_eq!(file.get("theme").as_deref(), Some("Light"));
        // And a save keeps what they wrote.
        assert!(file.set("zoom", "1.2"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theme=Light\nfont=Menlo\nzoom=1.2\n");
        // Deleted: nothing is set.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(file.get("theme"), None);
    }

    #[cfg(unix)]
    #[test]
    fn saving_what_is_already_so_writes_nothing() {
        use std::os::unix::fs::MetadataExt;
        // A save replaces the file with a new one, so the same file still
        // being there means nothing was written.
        let file_no = |path: &str| std::fs::metadata(path).unwrap().ino();
        let path = temp("same");
        let mut file = File::new(path.clone());
        assert!(file.set("blur", "on"));
        let first = file_no(&path);
        assert!(file.set("blur", " on\n"));
        assert_eq!(file_no(&path), first);
        assert!(file.set("blur", "off"));
        assert_ne!(file_no(&path), first);
    }

    #[test]
    fn saves_from_many_threads_all_land() {
        let path = temp("threads");
        let shared = std::sync::Arc::new(Mutex::new(File::new(path.clone())));
        let threads: Vec<_> = (0..8)
            .map(|thread| {
                let shared = shared.clone();
                std::thread::spawn(move || {
                    for round in 0..25 {
                        assert!(shared.locked().set(&format!("key_{thread}_{round}"), &round.to_string()));
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let saved = std::fs::read_to_string(&path).unwrap();
        assert_eq!(saved.lines().count(), 200);
        assert_eq!(File::new(path).get("key_7_24").as_deref(), Some("24"));
    }
}
