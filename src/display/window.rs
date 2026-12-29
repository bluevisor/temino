//! How full Claude Code lets a conversation get before it compacts it, which is
//! what its own percentage is of (since 2.1.336), not of all the model could
//! hold. It keeps the size per model that Anthropic tuned in `~/.claude.json`,
//! and the ones the user set in `~/.claude/settings.json`.

use serde_json::Value;
use std::collections::HashMap;

/// All a current model holds.
const FULL: u64 = 1_000_000;
/// All an older one does.
const OLDER: u64 = 200_000;
/// What a current model gets when the table can't be found.
const TUNED: u64 = 400_000;
/// Claude Code takes no smaller one.
const LEAST: u64 = 100_000;

#[derive(Default)]
pub struct Windows {
    tuned: HashMap<String, u64>,
    by_model: HashMap<String, u64>,
    for_all: Option<u64>,
    /// Compacting by itself is switched off, so the model's own limit counts.
    off: bool,
}

impl Windows {
    /// From `~/.claude.json`: a flag Claude Code fetches, under either name. Its
    /// own name means nothing and may change, and then the default stands.
    pub fn read_table(&mut self, config: &Value) {
        let table = ["cachedFeatureFlags", "cachedGrowthBookFeatures"]
            .iter()
            .find_map(|k| config[k]["tengu_glimmering_blanket"]["windows"].as_object());
        self.tuned = sizes(table.into_iter().flatten());
    }

    /// From `~/.claude/settings.json`.
    pub fn read_settings(&mut self, settings: &Value) {
        let models = settings["modelSettings"].as_object();
        self.by_model = sizes(models.into_iter().flatten().map(|(model, v)| (model, &v["autoCompactWindow"])));
        self.for_all = size(&settings["autoCompactWindow"]);
        self.off = settings["autoCompactEnabled"] == false;
    }

    /// For a conversation on `model` that holds `context` tokens now.
    pub fn of(&self, model: &str, context: u64) -> u64 {
        let tuned = pick(&self.tuned, model).or(self.tuned.is_empty().then_some(TUNED));
        let holds = if tuned.is_some() { FULL } else { OLDER };
        let set = pick(&self.by_model, model).or(self.for_all);
        let window = if self.off { holds } else { set.or(tuned).unwrap_or(holds).min(holds) };
        // One that was resumed when already past it gets all there is until it
        // is compacted. Otherwise it never gets this far.
        if context > window {
            FULL
        } else {
            window
        }
    }
}

fn size(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| *n >= LEAST)
}

fn sizes<'a>(all: impl Iterator<Item = (&'a String, &'a Value)>) -> HashMap<String, u64> {
    all.filter_map(|(model, v)| Some((model.clone(), size(v)?))).collect()
}

/// By the name itself or, for one with a date after it, the longest that fits.
fn pick(sizes: &HashMap<String, u64>, model: &str) -> Option<u64> {
    let fits = |name: &str| model.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'));
    sizes.iter().filter(|(name, _)| fits(name)).max_by_key(|(name, _)| name.len()).map(|(_, n)| *n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn windows(settings: Value) -> Windows {
        let mut w = Windows::default();
        let table = json!({"claude-opus-5": 300_000, "claude-opus-5-6": 400_000, "claude-haiku-5-5": 400_000});
        w.read_table(&json!({"cachedFeatureFlags": {"tengu_glimmering_blanket": {"windows": table}}}));
        w.read_settings(&settings);
        w
    }

    #[test]
    fn a_window_is_where_claude_code_compacts() {
        let w = windows(Value::Null);
        assert_eq!(w.of("claude-opus-5-6", 368_000), 400_000);
        assert_eq!(w.of("claude-haiku-5-5-20261001", 0), 400_000);
        assert_eq!(w.of("claude-opus-5-20260101", 0), 300_000);
        assert_eq!(w.of("claude-opus-4-6", 0), 200_000, "one that isn't in the table");
        assert_eq!(w.of("claude-opus-5-6", 450_000), 1_000_000, "resumed when already past it");
    }

    #[test]
    fn the_users_own_size_comes_first() {
        let own = json!({"autoCompactWindow": 500_000, "modelSettings": {
            "claude-opus-5-6": {"autoCompactWindow": 1_000_000}, "claude-opus-5": {"effortLevel": "high"}}});
        let w = windows(own);
        assert_eq!(w.of("claude-opus-5-6", 0), 1_000_000);
        assert_eq!(w.of("claude-opus-5", 0), 500_000);
        assert_eq!(w.of("claude-opus-4-6", 0), 200_000, "never more than the model holds");
        assert_eq!(windows(json!({"autoCompactEnabled": false})).of("claude-opus-5-6", 0), 1_000_000);
    }

    #[test]
    fn without_the_table_the_usual_size_stands() {
        let mut w = Windows::default();
        assert_eq!(w.of("claude-opus-5-6", 0), 400_000);
        w.read_table(&json!({"cachedFeatureFlags": {}}));
        assert_eq!(w.of("claude-opus-5-6", 0), 400_000);
    }
}
