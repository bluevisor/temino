//! The year of squares from a GitHub profile. Asked through `gh`, for the account
//! named by `display_github` in the settings file (one `gh` is signed in to), whichever one is active. Only a
//! count per day is asked for: no repository, title or message.

use super::{keep, run};
use crate::store::Locked;
use serde_json::Value;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(60 * 60);
const RETRY: Duration = Duration::from_secs(60);

const QUERY: &str = "query{viewer{contributionsCollection{contributionCalendar{\
    totalContributions weeks{contributionDays{date contributionCount contributionLevel}}}}}}";
/// `levels` has a digit per day, 0 to 4, starting on `from`.
const SHAPE: &str = r#".data.viewer.contributionsCollection.contributionCalendar
    | [.weeks[].contributionDays[]] as $d
    | {total: .totalContributions, from: $d[0].date, today: $d[-1].contributionCount,
       levels: ($d | map({NONE: "0", FIRST_QUARTILE: "1", SECOND_QUARTILE: "2",
           THIRD_QUARTILE: "3", FOURTH_QUARTILE: "4"}[.contributionLevel] // "0") | join(""))}"#;

#[derive(Clone, Default)]
pub struct Github(Arc<Mutex<Value>>);

impl Github {
    /// Refreshes in the background; a failed read keeps the last good one.
    pub fn watch(&self) {
        // A restart is no reason to ask again before the hour is over.
        let mut wait = Duration::ZERO;
        if let Some((old, age)) = account().and_then(|_| keep::load("github.json", EVERY * 24)) {
            *self.0.locked() = old;
            wait = EVERY.saturating_sub(age);
        }
        let shared = self.0.clone();
        std::thread::spawn(move || loop {
            let Some(account) = account() else { return };
            std::thread::sleep(wait);
            let got = read(&account);
            wait = if got.is_some() { EVERY } else { RETRY };
            if let Some(v) = got {
                keep::save("github.json", &v);
                *shared.locked() = v;
            }
        });
    }

    pub fn once(&self) {
        if let Some(v) = account().and_then(|a| read(&a)) {
            *self.0.locked() = v;
        }
    }

    pub fn json(&self) -> Value {
        self.0.locked().clone()
    }
}

fn account() -> Option<String> {
    crate::setting("display_github").filter(|a| !a.is_empty())
}

pub fn gh() -> Command {
    // launchd's PATH does not include Homebrew.
    let found = ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"];
    Command::new(found.iter().find(|p| std::path::Path::new(p).exists()).unwrap_or(&"gh"))
}

fn read(account: &str) -> Option<Value> {
    let token = run::output(gh().args(["auth", "token", "-u", account]))?;
    let query = format!("query={QUERY}");
    let out = run::output(gh().args(["api", "graphql", "-f", &query, "--jq", SHAPE]).env("GH_TOKEN", token.trim()))?;
    parse(&out)
}

fn parse(out: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(out).ok()?;
    let levels = v["levels"].as_str()?;
    (levels.len() > 300
        && levels.bytes().all(|b| (b'0'..=b'4').contains(&b))
        && v["from"].as_str()?.len() == 10
        && v["total"].is_u64())
    .then_some(v)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn only_a_whole_year_counts_as_an_answer() {
        let year = |l: &str| format!(r#"{{"total":9,"from":"2025-12-28","today":1,"levels":"{l}"}}"#);
        assert_eq!(parse(&year(&"01234".repeat(73))).unwrap()["total"], 9);
        assert!(parse(&year("")).is_none());
        assert!(parse(&year(&"x".repeat(365))).is_none());
        assert!(parse(r#"{"message":"Bad credentials"}"#).is_none());
        assert!(parse("").is_none());
    }
}
