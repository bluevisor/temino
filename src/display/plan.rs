//! Which plan the account Claude Code is signed in to has, by the name Claude
//! Code itself shows. From its own settings file, which holds much else: only
//! the fields named here are looked at, and only the plan's name goes on.

use super::window::Windows;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// The file changes with every prompt; the plan hardly ever does.
const EVERY: Duration = Duration::from_secs(10);

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Account {
    /// `ULTRA`; empty when it isn't known.
    pub plan: String,
    /// Signed in to pay by use, with no plan at all. None when it can't be told.
    pub api: Option<bool>,
}

#[derive(Default)]
pub struct Plan {
    looked: Option<Instant>,
    read: Option<(PathBuf, SystemTime, u64)>,
    account: Account,
    windows: Windows,
}

impl Plan {
    pub fn refresh(&mut self, claude: &Path) {
        if self.looked.is_some_and(|at| at.elapsed() < EVERY) {
            return;
        }
        self.looked = Some(Instant::now());
        self.settings(&claude.join("settings.json"));
        // `~/.claude` and `~/.claude.json`.
        let path = claude.with_extension("json");
        let Ok(meta) = std::fs::metadata(&path) else { return };
        let Ok(changed) = meta.modified() else { return };
        let stamp = (path, changed, meta.len());
        if self.read.as_ref() == Some(&stamp) {
            return;
        }
        // Caught half written, the last answer stands and it's read again.
        let text = crate::limits::read_file(&stamp.0, crate::limits::CLAUDE_CONFIG);
        if let Some(all) = text.ok().and_then(|text| serde_json::from_slice::<Value>(&text).ok()) {
            self.account = account(&all["oauthAccount"]);
            self.windows.read_table(&all);
            self.read = Some(stamp);
        }
    }

    /// No such file is no settings; one that can't be read changes nothing.
    fn settings(&mut self, path: &Path) {
        match crate::limits::read_file(path, crate::limits::SMALL_FILE) {
            Ok(text) => {
                if let Ok(v) = serde_json::from_slice(&text) {
                    self.windows.read_settings(&v);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.windows.read_settings(&Value::Null),
            Err(_) => {}
        }
    }

    pub fn account(&self) -> &Account {
        &self.account
    }

    pub fn windows(&self) -> &Windows {
        &self.windows
    }
}

fn account(v: &Value) -> Account {
    let s = |key: &str| v[key].as_str().unwrap_or("").trim();
    let kind = s("organizationType");
    let plan = match (s("planDisplayName"), kind.strip_prefix("claude_")) {
        ("", Some(kind)) => kind.replace('_', " "),
        (name, _) => name.to_owned(),
    };
    let plan: String = plan.chars().filter(|c| !c.is_control()).take(20).collect::<String>().to_uppercase();
    let api = match (plan.is_empty(), kind) {
        (false, _) => Some(false),
        _ if s("billingType").contains("subscription") => Some(false),
        (_, "") => None,
        _ => Some(true),
    };
    Account { plan, api }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_plan_goes_by_the_name_it_is_sold_under() {
        let of = |v: Value| account(&v);
        let ultra = json!({"planDisplayName": "Ultra", "organizationType": "claude_max",
            "billingType": "stripe_subscription", "emailAddress": "me@example.com"});
        assert_eq!(of(ultra), Account { plan: "ULTRA".into(), api: Some(false) });
        // Older files have no name for it.
        assert_eq!(of(json!({"organizationType": "claude_pro"})).plan, "PRO");
        // Paid by use, and nothing known at all.
        assert_eq!(
            of(json!({"organizationType": "api", "billingType": "prepaid"})),
            Account { api: Some(true), ..Default::default() }
        );
        assert_eq!(of(json!({"billingType": "stripe_subscription"})).api, Some(false));
        assert_eq!(of(Value::Null).api, None);
    }

    #[test]
    fn a_half_written_file_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("temino-plan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (claude, file) = (dir.join(".claude"), dir.join(".claude.json"));
        let mut plan = Plan::default();
        std::fs::write(&file, r#"{"oauthAccount":{"planDisplayName":"Pro"}}"#).unwrap();
        plan.refresh(&claude);
        assert_eq!(plan.account().plan, "PRO");
        std::fs::write(&file, r#"{"oauthAccount":{"planDisp"#).unwrap();
        plan.looked = None;
        plan.refresh(&claude);
        assert_eq!(plan.account().plan, "PRO");
        std::fs::write(&file, r#"{"oauthAccount":{"planDisplayName":"Ultra"}}"#).unwrap();
        plan.looked = None;
        plan.refresh(&claude);
        assert_eq!(plan.account().plan, "ULTRA");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
