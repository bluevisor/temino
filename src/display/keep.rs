//! The last good answer of a slow question, kept so that a restart (each dropped
//! connection is one) doesn't blank the display until it is asked again.

use serde_json::Value;
use std::time::Duration;

fn file(name: &str) -> String {
    format!("{}/display-{name}", crate::settings_dir())
}

pub fn save(name: &str, v: &Value) {
    crate::write_private(&file(name), v.to_string());
}

/// The answer and its age. Older than `good_for` it could mislead, and nothing is
/// better.
pub fn load(name: &str, good_for: Duration) -> Option<(Value, Duration)> {
    let p = file(name);
    let age = std::fs::metadata(&p).ok()?.modified().ok()?.elapsed().ok()?;
    if age > good_for {
        return None;
    }
    Some((serde_json::from_slice(&crate::limits::read_file(p, crate::limits::SMALL_FILE).ok()?).ok()?, age))
}
