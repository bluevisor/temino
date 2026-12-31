//! What a transcript did over time, for the small charts: how many tool calls,
//! of which kind, which of them failed, and how many lines were edited. Counts
//! only, so nothing in it can give away what the work was.

use serde_json::{json, Value};
use std::collections::VecDeque;

pub const HOUR: i64 = 60 * 60_000;
/// Enough for the busiest hour; a guard, not a setting.
const KEEP: usize = 5000;

#[derive(Default)]
pub struct Activity {
    calls: VecDeque<(i64, char)>,
    fails: VecDeque<i64>,
    /// When, lines added, lines removed.
    edits: VecDeque<(i64, u64, u64)>,
}

fn push<T>(q: &mut VecDeque<T>, x: T) {
    q.push_back(x);
    if q.len() > KEEP {
        q.pop_front();
    }
}

impl Activity {
    pub fn call(&mut self, ts: i64, kind: char) {
        push(&mut self.calls, (ts, kind));
    }

    pub fn fail(&mut self, ts: i64) {
        push(&mut self.fails, ts);
    }

    /// The result of an Edit or a Write, as Claude Code records it.
    pub fn edit(&mut self, ts: i64, result: &Value) {
        let Some(hunks) = result["structuredPatch"].as_array() else { return };
        let (mut add, mut del) = (0, 0);
        for l in hunks.iter().flat_map(|h| h["lines"].as_array().into_iter().flatten()) {
            match l.as_str().and_then(|l| l.chars().next()) {
                Some('+') => add += 1,
                Some('-') => del += 1,
                _ => {}
            }
        }
        // A new file has no patch, only its content.
        if hunks.is_empty() && result["type"] == "create" {
            add = result["content"].as_str().map_or(0, |c| c.lines().count() as u64);
        }
        self.changed(ts, add, del);
    }

    pub fn changed(&mut self, ts: i64, add: u64, del: u64) {
        if add + del > 0 {
            push(&mut self.edits, (ts, add, del));
        }
    }

    /// Lines added and removed since `from`.
    pub fn lines(&self, from: i64) -> (u64, u64) {
        self.edits.iter().filter(|e| e.0 >= from).fold((0, 0), |s, e| (s.0 + e.1, s.1 + e.2))
    }

    /// `bins` equal slices of time: calls in each ("n"), the most common kind of
    /// each as a letter ("k", "-" for none) and failed calls ("f").
    pub fn bins(&self, from: i64, to: i64, bins: usize) -> Value {
        let width = ((to - from) / bins as i64).max(1);
        let slot = |t: i64| (t >= from).then(|| (((t - from) / width) as usize).min(bins - 1)).filter(|_| t <= to);
        let mut kinds: Vec<Vec<(char, u32)>> = vec![Vec::new(); bins];
        for (t, k) in &self.calls {
            let Some(i) = slot(*t) else { continue };
            match kinds[i].iter_mut().find(|x| x.0 == *k) {
                Some(x) => x.1 += 1,
                None => kinds[i].push((*k, 1)),
            }
        }
        let mut fails = vec![0u32; bins];
        self.fails.iter().filter_map(|t| slot(*t)).for_each(|i| fails[i] += 1);
        json!({
            "n": kinds.iter().map(|b| b.iter().map(|x| x.1).sum::<u32>()).collect::<Vec<_>>(),
            "k": kinds.iter().map(|b| b.iter().max_by_key(|x| x.1).map_or('-', |x| x.0)).collect::<String>(),
            "f": fails,
        })
    }

    /// The last hour in two-minute slices that line up with the clock, so the
    /// bars step along instead of shimmering.
    pub fn last_hour(&self, now: i64) -> Value {
        const SLICE: i64 = 2 * 60_000;
        let end = (now / SLICE + 1) * SLICE;
        self.bins(end - HOUR, end, 30)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bins_count_calls_kinds_and_failures() {
        let mut a = Activity::default();
        for (t, k) in [(5, 'x'), (10, 'r'), (11, 'x'), (12, 'x'), (39, 'e'), (99, 'x')] {
            a.call(t, k);
        }
        a.fail(12);
        let v = a.bins(10, 40, 3);
        assert_eq!(v, json!({"n": [3, 0, 1], "k": "x-e", "f": [1, 0, 0]}));
    }

    #[test]
    fn the_hour_ends_now() {
        let now = 1_798_488_251_086;
        let mut a = Activity::default();
        a.call(now, 'x');
        a.call(now - HOUR - 1, 'x');
        let v = a.last_hour(now);
        assert_eq!(v["n"].as_array().unwrap().len(), 30);
        assert_eq!((&v["n"][29], v["n"][0].as_u64()), (&json!(1), Some(0)));
    }

    #[test]
    fn lines_come_from_the_patch_or_the_new_file() {
        let mut a = Activity::default();
        a.edit(10, &json!({"structuredPatch": [{"lines": [" a", "+b", "+c", "-d"]}]}));
        a.edit(20, &json!({"type": "create", "structuredPatch": [], "content": "1\n2\n3\n"}));
        a.edit(20, &json!({"stdout": "SECRET"}));
        assert_eq!(a.lines(0), (5, 1));
        assert_eq!(a.lines(15), (3, 0));
    }
}
