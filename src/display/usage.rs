//! Tokens used on this Mac over the last 24 hours and 7 days, across
//! every session and subagent, the plan's apart from what is billed as API use.

use super::{price, session::usage_of, time};
use crate::store::Locked;
use memchr::memmem;
use serde_json::{json, Value};
use std::collections::{hash_map::DefaultHasher, HashMap, HashSet};
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const HOUR: i64 = 3_600_000;
const WEEK: i64 = 7 * 24 * HOUR;
const EVERY: Duration = Duration::from_secs(20);

/// The newest count. A week of transcripts takes many seconds to read the first
/// time, and the rest of the display must not wait for it.
#[derive(Clone, Default)]
pub struct Counted {
    counted: Arc<Mutex<(Value, HashMap<String, Value>)>>,
    by_use: Arc<Mutex<HashMap<String, i64>>>,
}

impl Counted {
    pub fn watch(&self, root: PathBuf) {
        let shared = self.clone();
        std::thread::spawn(move || {
            let mut usage = Usage::default();
            loop {
                shared.count(&mut usage, &root);
                std::thread::sleep(EVERY);
            }
        });
    }

    pub fn once(&self, root: &Path) {
        self.count(&mut Usage::default(), root);
    }

    fn count(&self, usage: &mut Usage, root: &Path) {
        let now = time::now_ms();
        usage.by_use = self.by_use.locked().clone();
        usage.refresh(root, now);
        let ids: HashSet<&str> = usage.messages.values().filter(|m| usage.api(m)).map(|m| m.session.as_str()).collect();
        let bills = ids.into_iter().filter_map(|id| Some((id.to_string(), usage.billed(id)?))).collect();
        *self.counted.locked() = (usage.json(now), bills);
    }

    /// These sessions are billed by use since then, whatever their replies look
    /// like: with a key of Anthropic's own, those are the same as the plan's.
    /// Remembered after a session ends, for as long as this runs.
    pub fn by_use(&self, sessions: Vec<(String, i64)>) {
        let mut known = self.by_use.locked();
        for (id, since) in sessions {
            let at = known.entry(id).or_insert(since);
            *at = since.min(*at);
        }
    }

    pub fn json(&self) -> Value {
        self.counted.locked().0.clone()
    }

    pub fn billed(&self, session: &str) -> Option<Value> {
        self.counted.locked().1.get(session).cloned()
    }
}

struct Reply {
    at: i64,
    all: u64,
    out: u64,
    /// The first 8 letters of the session, as on its card.
    session: String,
    /// Through an API gateway. Anthropic's own service gives each reply a request
    /// id, which Claude Code notes down; replies through a gateway have none.
    api: bool,
    cost: Option<f64>,
}

#[derive(Default)]
struct Usage {
    offsets: HashMap<PathBuf, u64>,
    /// By message id, because resumed sessions copy old lines into a new file.
    messages: HashMap<u64, Reply>,
    /// Sessions known to be billed by use, and since when.
    by_use: HashMap<String, i64>,
    ready: bool,
}

impl Usage {
    fn api(&self, m: &Reply) -> bool {
        m.api || self.by_use.get(&m.session).is_some_and(|since| m.at >= *since)
    }

    fn refresh(&mut self, root: &Path, now: i64) {
        self.walk(root, 0);
        self.messages.retain(|_, m| now - m.at < WEEK);
        self.ready = true;
    }

    fn walk(&mut self, dir: &Path, depth: u8) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let (p, Ok(kind)) = (e.path(), e.file_type()) else { continue };
            if kind.is_dir() && depth < 4 {
                self.walk(&p, depth + 1);
            } else if kind.is_file() && p.extension().is_some_and(|x| x == "jsonl") {
                let Ok(m) = e.metadata() else { continue };
                let fresh = m.modified().is_ok_and(|t| {
                    SystemTime::now().duration_since(t).unwrap_or_default() < Duration::from_millis(WEEK as u64)
                });
                if fresh && self.offsets.get(&p).is_none_or(|o| *o != m.len()) {
                    self.read(&p, m.len());
                }
            }
        }
    }

    fn read(&mut self, p: &Path, len: u64) {
        let mut at = self.offsets.get(p).copied().unwrap_or(0);
        if at > len {
            at = 0;
        }
        let Ok(mut f) = File::open(p) else { return };
        if f.seek(SeekFrom::Start(at)).is_err() {
            return;
        }
        let mut r = BufReader::with_capacity(1 << 20, f);
        let (kind, tokens) = (memmem::Finder::new(br#""type":"assistant""#), memmem::Finder::new(br#""usage":{"#));
        let mut line = Vec::new();
        loop {
            match crate::limits::read_whole_line(&mut r, &mut line, crate::limits::TRANSCRIPT_LINE) {
                Ok(n) if n > 0 => at += n as u64,
                _ => break,
            }
            // Cheap byte checks first: most of a transcript is tool output.
            if kind.find(&line).is_some() && tokens.find(&line).is_some() {
                self.count(&line);
            }
        }
        self.offsets.insert(p.to_path_buf(), at);
    }

    fn count(&mut self, line: &[u8]) {
        let Ok(v) = serde_json::from_slice::<Value>(line) else { return };
        let m = &v["message"];
        let (Some(u), Some(id), Some(ts)) =
            (usage_of(m), m["id"].as_str(), v["timestamp"].as_str().and_then(time::parse))
        else {
            return;
        };
        // "<synthetic>": Claude Code's own notes, never sent to a model.
        let model = m["model"].as_str().unwrap_or("");
        if model.starts_with('<') {
            return;
        }
        let mut h = DefaultHasher::new();
        id.hash(&mut h);
        self.messages.insert(
            h.finish(),
            Reply {
                at: ts,
                all: u.iter().sum(),
                out: u[1],
                session: v["sessionId"].as_str().unwrap_or("").chars().take(8).collect(),
                api: v["requestId"].is_null(),
                cost: price::cost(model, &m["usage"]),
            },
        );
    }

    fn json(&self, now: i64) -> Value {
        if !self.ready {
            return Value::Null;
        }
        let side = |api: bool| {
            let window = |span: i64| {
                let (mut all, mut out, mut cost, mut unpriced) = (0, 0, 0.0, 0);
                for m in self.messages.values().filter(|m| self.api(m) == api && now - m.at < span) {
                    all += m.all;
                    out += m.out;
                    match m.cost {
                        Some(c) => cost += c,
                        None => unpriced += 1,
                    }
                }
                let mut v = json!({ "all": all, "out": out });
                if api {
                    v["cost"] = cents(cost);
                    v["unpriced"] = json!(unpriced);
                }
                v
            };
            let mut hours = [0u64; 24];
            for m in self.messages.values().filter(|m| self.api(m) == api) {
                let ago = (now - m.at).max(0) / HOUR;
                if ago < 24 {
                    hours[23 - ago as usize] += m.out;
                }
            }
            json!({ "h24": window(24 * HOUR), "d7": window(WEEK), "hours_out": hours })
        };
        json!({ "plan": side(false), "api": side(true) })
    }

    /// What a session was billed over the last 7 days, its subagents included.
    /// None if nothing in it was, or no price is known for any of it.
    fn billed(&self, session: &str) -> Option<Value> {
        let replies = self.messages.values().filter(|m| m.session == session && self.api(m));
        replies.filter_map(|m| m.cost).reduce(|a, b| a + b).map(cents)
    }
}

/// Dollars, to the cent.
fn cents(c: f64) -> Value {
    json!((c * 100.0).round() / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_replies_are_counted_apart() {
        let line = |id: &str, request: &str| {
            format!(
                r#"{{"type":"assistant","sessionId":"abcdefgh-1","timestamp":"2026-12-28T20:00:00.000Z"{request},"message":{{"id":"{id}","model":"claude-opus-5-6","usage":{{"input_tokens":50000,"output_tokens":15000}}}}}}"#
            )
        };
        let mut u = Usage { ready: true, ..Default::default() };
        u.count(line("a", r#","requestId":"req_1""#).as_bytes());
        let now = time::parse("2026-12-28T20:30:00.000Z").unwrap();
        assert_eq!(u.billed("abcdefgh"), None);
        u.count(line("b", "").as_bytes());
        u.count(line("b", "").as_bytes());
        u.count(line("c", "").replace("claude-opus-5-6", "<synthetic>").as_bytes());
        let v = u.json(now);
        assert_eq!(v["plan"]["h24"], json!({"all": 65000, "out": 15000}));
        assert_eq!(v["api"]["h24"], json!({"all": 65000, "out": 15000, "cost": 0.5, "unpriced": 0}));
        assert_eq!(v["api"]["hours_out"][23], 15000);
        assert_eq!(u.billed("abcdefgh"), Some(json!(0.5)));
        // A key of Anthropic's own: the session says so, its replies don't.
        u.by_use.insert("abcdefgh".into(), now);
        assert_eq!(u.billed("abcdefgh"), Some(json!(0.5)), "replies from before that stay the plan's");
        u.by_use.insert("abcdefgh".into(), 0);
        assert_eq!(u.billed("abcdefgh"), Some(json!(1.0)));
        assert_eq!(u.json(now)["plan"]["h24"]["all"], 0);
        // No price known: no amount, rather than nothing owed.
        u.messages.clear();
        u.count(line("d", "").replace("claude-opus-5-6", "some-model").as_bytes());
        assert_eq!(u.billed("abcdefgh"), None);
    }
}
