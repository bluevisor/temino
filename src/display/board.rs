//! Every open session, side by side. The model panel is about the one whose
//! pane you are in; its totals need the whole transcript. The others are read near
//! the end first and whole when there is time, so that a switch shows at once.

use super::agents::Agents;
use super::focus::{self, Focus};
use super::open::{self, Agent, Open};
use super::opencode::OpenCode;
use super::pick;
use super::plan::Plan;
use super::session::Session;
use super::{codex, tasks};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

const CARDS: usize = 12;
const AGENTS: usize = 8;

#[derive(Default)]
pub struct Board {
    cards: Vec<(PathBuf, Option<Open>)>,
    focus: Option<PathBuf>,
    open: usize,
    active: usize,
    sessions: HashMap<PathBuf, Session>,
    agents: HashMap<PathBuf, Agents>,
    /// By process, for every open session.
    procs: HashMap<i64, Proc>,
    here: Focus,
    plan: Plan,
    opencode: OpenCode,
    /// Codex's and OpenCode's sessions as last seen.
    others: Vec<Open>,
    /// The process whose pane has the focus, or had it last.
    pane: Option<i64>,
    /// A transcript being read from the start, off to the side: some are hundreds
    /// of MB, and the display must not stand still for that.
    loading: Option<(PathBuf, Receiver<Session>)>,
}

/// What cannot change while a process runs.
struct Proc {
    /// Started with an API key. None until the system has told.
    api: Option<bool>,
    tty: Option<PathBuf>,
}

impl Board {
    /// Which sessions there are.
    pub fn find(&mut self, claude: &Path, now: i64) {
        let files = pick::transcripts(claude);
        let mut open = open::list(claude);
        // A session without a transcript has not been used yet.
        open.retain(|o| files.contains_key(&o.id));
        self.others(claude, now);
        open.extend(self.others.iter().cloned());
        self.open = open.len();
        self.procs.retain(|pid, _| open.iter().any(|o| o.pid == *pid));
        for o in &open {
            let p = self.procs.entry(o.pid).or_insert_with(|| Proc { api: None, tty: focus::tty(o.pid) });
            if p.api.is_none() && o.agent == Agent::Claude {
                p.api = open::by_key(o.pid);
            }
        }
        self.plan.refresh(claude);
        self.moved(now);
        let (shown, active) = open::order(open, now, CARDS, self.pane);
        self.active = active;
        let path = |o: &Open| o.path.clone().or_else(|| Some(files.get(&o.id)?.1.clone()));
        self.cards = shown.into_iter().filter_map(|o| Some((path(&o)?, Some(o)))).collect();

        // No terminal to go by (another kind of front end): the last one typed in.
        let typed = self
            .pane
            .and_then(|p| self.cards.iter().find(|c| c.1.as_ref().is_some_and(|o| o.pid == p)))
            .map(|c| c.0.clone())
            .or_else(|| pick::current(claude, &files));
        self.focus = match typed {
            Some(t) if self.cards.is_empty() || self.cards.iter().any(|c| c.0 == t) => Some(t),
            _ => self.cards.first().map(|c| c.0.clone()),
        };
        if let (true, Some(f)) = (self.cards.is_empty(), &self.focus) {
            self.cards.push((f.clone(), None));
        }

        let others = self.others.iter().filter_map(|o| o.path.as_ref());
        let keep: HashSet<&PathBuf> = self.cards.iter().map(|c| &c.0).chain(others).collect();
        self.sessions.retain(|p, _| keep.contains(p));
        self.agents.retain(|p, _| keep.contains(p));
    }

    /// Looks for the sessions of other agents, which keep no list of open ones.
    fn others(&mut self, claude: &Path, now: i64) {
        let all = tasks::processes();
        let Some(home) = claude.parent().filter(|_| !all.is_empty()) else {
            // Could not look, which is not the same as nothing there.
            return;
        };
        let mut found = codex::list(&all);
        for o in &mut found {
            let Some(path) = o.path.clone() else { continue };
            let s = self.sessions.entry(path.clone()).or_default();
            s.follow(path, false);
            s.poll();
            (o.prompted, o.since) = s.turn();
            o.status = if s.own_status(now).0 == "YOUR TURN" { "idle" } else { "busy" }.into();
        }
        for o in self.opencode.list(home, &all, now) {
            let Some(path) = o.path.clone() else { continue };
            if let Some(s) = self.opencode.take(&o.id) {
                self.sessions.insert(path.clone(), s.told(path));
            } else {
                self.sessions.entry(path.clone()).or_insert_with(|| Session::default().told(path));
            }
            found.push(o);
        }
        self.others = found;
    }

    /// Whether the focus went to another session's pane, or a session ended, since
    /// the last look.
    pub fn moved(&mut self, now: i64) -> bool {
        let panes: Vec<(i64, i64)> =
            self.procs.iter().filter_map(|(pid, p)| Some((*pid, focus::last_read(p.tty.as_ref()?)?))).collect();
        let pane = self.here.update(&panes, now);
        // A closed pane takes its session with it.
        let moved = pane != self.pane || self.procs.keys().any(|pid| !open::alive(*pid));
        self.pane = pane;
        moved
    }

    /// What is new in them. With `wait`, everything there is.
    pub fn poll(&mut self, wait: bool) {
        self.load(wait);
        for (path, open) in &self.cards {
            if open.as_ref().is_some_and(|o| o.agent == Agent::OpenCode) {
                continue; // It has no transcript; see `others`.
            }
            let s = self.sessions.entry(path.clone()).or_default();
            s.follow(path.clone(), wait);
            s.poll();
            self.agents.entry(path.clone()).or_default().refresh(path);
        }
    }

    /// The transcripts so far read only near the end, whole, one at a time and the
    /// focused one first.
    fn load(&mut self, wait: bool) {
        if let Some((path, done)) = &self.loading {
            match done.try_recv() {
                Ok(s) => {
                    if let Some(old) = self.sessions.get_mut(path) {
                        *old = s;
                    }
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {}
            }
            self.loading = None;
        }
        let part = |p: &&PathBuf| self.sessions.get(*p).is_some_and(|s| !s.is_whole());
        let next = self.focus.iter().chain(self.cards.iter().map(|c| &c.0)).find(part).cloned();
        let Some(path) = next.filter(|_| !wait) else { return };
        let (send, done) = channel();
        let from = path.clone();
        std::thread::spawn(move || {
            let mut s = Session::default();
            s.follow(from, true);
            s.poll();
            let _ = send.send(s);
        });
        self.loading = Some((path, done));
    }

    /// Whether a session is billed by use: with something else than the account
    /// signed in to, or that account has no plan. What its last request went by
    /// says so; before there is one, a key it was started with does. None when that can't be told, which must
    /// not read as "the plan covers it".
    fn by_use(&self, s: &Session, open: Option<&Open>) -> Option<bool> {
        match open?.agent {
            Agent::Claude => {}
            Agent::Codex => return (!s.plan.is_empty()).then_some(false),
            Agent::OpenCode => return None,
        }
        let p = self.procs.get(&open?.pid)?;
        let own = match s.login() {
            Some(login) => !login,
            None => s.gateway() || p.api?,
        };
        if own {
            Some(true)
        } else {
            self.plan.account().api
        }
    }

    /// The sessions billed by use, and since when.
    pub fn billed(&self) -> Vec<(String, i64)> {
        let by_use = |(path, open): &(PathBuf, Option<Open>)| {
            let open = open.as_ref()?;
            let s = self.sessions.get(path)?;
            (self.by_use(s, Some(open)) == Some(true)).then(|| (open.id.chars().take(8).collect(), open.started))
        };
        self.cards.iter().filter_map(by_use).collect()
    }

    /// The process and number of each session shown.
    pub fn numbers(&self) -> Vec<(i64, usize)> {
        let pid = |(i, card): (usize, &(PathBuf, Option<Open>))| Some((card.1.as_ref()?.pid, i + 1));
        self.cards.iter().enumerate().filter_map(pid).collect()
    }

    pub fn json(&self, now: i64) -> Value {
        let Some(focus) = self.focus.as_ref().and_then(|f| self.sessions.get(f)) else {
            return json!({ "v": 1, "session": null });
        };
        let mut v = focus.json(now);
        let windows = self.plan.windows();
        v["session"]["context_max"] = focus.window(windows).into();
        let open = self.cards.iter().find(|c| Some(&c.0) == self.focus.as_ref()).and_then(|c| c.1.as_ref());
        v["session"]["ultracode"] = focus.ultracode(open.map_or(0, |o| o.started)).into();
        // Who pays for it; a session that has ended doesn't say.
        if let Some(api) = self.by_use(focus, open) {
            v["session"]["api"] = api.into();
            let plan = if focus.plan.is_empty() { &self.plan.account().plan } else { &focus.plan };
            v["session"]["plan"] = if api { "" } else { plan }.into();
        }
        let (mut cards, mut agents) = (Vec::new(), Vec::new());
        let (mut running, mut total) = (0, 0);
        for (i, (path, open)) in self.cards.iter().enumerate() {
            let Some(s) = self.sessions.get(path) else { continue };
            let n = i + 1;
            let mut card = s.card(now, open.as_ref());
            let a = self.agents.get(path).map(|a| a.list(now)).unwrap_or_default();
            // Its own turn is on hold while subagents work.
            if a.running > 0 && card["status"] == "THINKING" {
                card["status"] = "DELEGATING".into();
            }
            // Finished a while ago, it isn't waiting for you any more.
            if card["status"] == "YOUR TURN" && open.as_ref().is_some_and(|o| !o.active(now)) {
                card["status"] = "IDLE".into();
            }
            card["api"] = (self.by_use(s, open.as_ref()) == Some(true)).into();
            card["context_max"] = s.window(windows).into();
            card["n"] = n.into();
            card["agents"] = a.running.into();
            card["focus"] = (self.focus.as_ref() == Some(path)).into();
            if self.focus.as_ref() == Some(path) {
                for k in ["id", "title", "project", "status", "detail", "since"] {
                    v["session"][k] = card[k].clone();
                }
            }
            cards.push(card);
            running += a.running;
            total += a.total;
            agents.extend(a.list.into_iter().map(|mut x| {
                x["n"] = n.into();
                x
            }));
        }
        agents.sort_by_key(|a| (a["state"] != "running", -a["last"].as_i64().unwrap_or(0)));
        agents.truncate(AGENTS);
        v["agents"] = json!({ "running": running, "total": total, "list": agents });
        v["sessions"] = cards.into();
        v["active"] = self.active.into();
        v["open"] = self.open.into();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_request_says_who_pays_and_a_key_only_before_it() {
        let dir = std::env::temp_dir().join(format!("temino-board-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut b = Board::default();
        let open = Open { pid: 7, ..Default::default() };
        let session = |credential: Option<&str>| {
            let mut s = Session::default();
            if let Some(c) = credential {
                s.event(&json!({"type": "api-request-route", "provider": "anthropic", "credential": c}));
            }
            s
        };
        let mut pays = |key, credential| {
            b.procs.insert(7, Proc { api: key, tty: None });
            b.by_use(&session(credential), Some(&open))
        };
        // Nothing is known of the account here.
        assert_eq!(pays(Some(true), None), Some(true));
        assert_eq!(pays(Some(false), None), None);
        assert_eq!(pays(None, None), None);
        assert_eq!(pays(Some(false), Some("token")), Some(true), "a key from a settings file");
        assert_eq!(pays(Some(true), Some("login")), None, "a key that was declined");
        std::fs::write(dir.join(".claude.json"), r#"{"oauthAccount":{"planDisplayName":"Pro"}}"#).unwrap();
        b.plan.refresh(&dir.join(".claude"));
        let s = session(Some("login"));
        assert_eq!(b.by_use(&s, Some(&open)), Some(false));
        assert_eq!(b.by_use(&s, None), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
