//! What tabs and panes are called: the name you gave one, which stays
//! until you change or clear it, else what the model says is going on
//! there now, else its folder and commands. The model is asked again when
//! what the panes are doing changes, and now and then as long work moves
//! along.

use super::*;
use crate::Locked;

/// Asked once what a tab's panes do has held still this long, and at
/// most this often.
const TITLE_SETTLE: Duration = Duration::from_secs(3);
const TITLE_EVERY: Duration = Duration::from_secs(15);
/// While the same work goes on printing, asked again this long after, then
/// twice as long each time: a build's first minute says more than its
/// tenth. The doubling stops at TITLE_ROUNDS.
const TITLE_PROGRESS: Duration = Duration::from_secs(30);
const TITLE_ROUNDS: u32 = 5;
const TITLE_SYSTEM: &str = "You label a terminal tab with what is being done in it right now. For each pane \
you get what it is doing now, then its recent history, oldest first: the coding agents and what they were \
asked, the commands run and the end of their output. Go by what each pane is doing now and the last lines of \
its output. The history only explains them: never label the tab with work that ended before the current work \
began. When nothing is running, say what was last done. The pane marked as focused matters most. Answer in \
plain text, with no quotes, as follows. Line 1: a title for the tab in 2 to 5 words, the way a person would \
label it (for example: Temino tab colors, API deploy logs, Haiku VM build). Line 2: at most 18 words: the \
project being worked on, then a colon, then what is being done in this tab and where it stands, naming no \
person (for example: Temino: fixing the login redirect bug; tests passing, PR not opened yet). The project is \
the repository or project folder's name, written the way a person would say it; leave it and the colon out \
only when the work belongs to no project, as in a home folder. Then, only when there are several panes, one \
line for each pane, in order: Pane, its number, a colon, and 2 to 6 words on what that pane is doing now (for \
example: Pane 2: running the relay tests).";
/// How much of the panes' history a tab's labels are written from, in all.
const TITLE_CHARS: usize = 8000;

/// What the model calls a tab and, in a split, each of its panes.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Labels {
    title: String,
    summary: Option<String>,
    /// By the panes' place in the tab, from 0.
    panes: Vec<(usize, String)>,
}

/// A request's reply: none yet, then the labels (or nothing usable).
type Answer = Arc<std::sync::Mutex<Option<Option<Labels>>>>;

/// A tab's title (used while it has no name) and one-line summary, written
/// by the model from what its panes are doing. The old ones stay until new
/// ones come.
#[derive(Default)]
pub(super) struct AiTitle {
    pub(super) title: Option<String>,
    pub(super) summary: Option<String>,
    /// What the last ask was written from, and its answer on the way, with
    /// the panes it numbers.
    asked_for: String,
    asked_at: Option<Instant>,
    answer: Option<(Answer, Vec<PaneId>)>,
    /// How many times it was asked again about the same work.
    rounds: u32,
    /// How many asks in a row brought nothing: the server is off, or busy.
    failed: u32,
    /// What the panes are doing now, and since when.
    seen: String,
    seen_at: Option<Instant>,
    /// Switched to: the title is checked against what the panes are doing
    /// now, without the usual waits.
    pub(super) recheck: bool,
}

impl AiTitle {
    /// When to ask again, if there's anything new: the panes do something
    /// else (`seen`), or what they do has printed more, last at `progress`.
    fn due(&self, progress: Option<Instant>, recheck: bool, now: Instant) -> Option<Instant> {
        if self.seen.is_empty() {
            return None;
        }
        let Some(asked) = self.asked_at else { return self.seen_at.map(|at| at + TITLE_SETTLE) };
        if self.failed > 0 && !recheck {
            return Some(asked + TITLE_EVERY * 2u32.pow(self.failed.min(TITLE_ROUNDS)));
        }
        if self.seen != self.asked_for || self.failed > 0 {
            let settled = self.seen_at.map_or(now, |at| at + TITLE_SETTLE);
            return Some(if recheck { now } else { settled.max(asked + TITLE_EVERY) });
        }
        progress.filter(|&at| at > asked)?;
        let wait = if recheck { TITLE_EVERY } else { TITLE_PROGRESS * 2u32.pow(self.rounds.min(TITLE_ROUNDS)) };
        Some(asked + wait)
    }
}

impl App {
    pub(super) fn start_rename(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else { return };
        let name = self.tab_title(index);
        let rename = Rename { tab: tab.id, pane: None, was: name.clone(), name, selected: true };
        self.open_modal(Modal::Rename(rename));
    }
    /// Renames pane `id` of the tab at `index`, on its row in the sidebar.
    /// A viewer goes by what it shows.
    pub(super) fn start_pane_rename(&mut self, index: usize, id: PaneId) {
        let Some(tab) = self.tabs.get(index).map(|tab| tab.id) else { return };
        let Some(name) = self.panes.iter().find(|pane| pane.id == id).map(Pane::row_title) else { return };
        let rename = Rename { tab, pane: Some(id), was: name.clone(), name, selected: true };
        self.open_modal(Modal::Rename(rename));
    }
    /// Ends renaming. A name typed is pinned: nothing changes it but you.
    /// An empty one goes back to following what's going on, and one left as
    /// it was changes nothing.
    pub(super) fn finish_rename(&mut self) {
        let Modal::Rename(_) = self.modal else { return };
        let Modal::Rename(rename) = std::mem::replace(&mut self.modal, Modal::None) else { return };
        let name = agent::one_line(&rename.name);
        if name == rename.was.trim() {
            return;
        }
        self.set_name(rename.tab, rename.pane, (!name.is_empty()).then_some(name));
    }
    /// Pins the name of `tab`, or of its pane `pane`; none goes back to
    /// following what's going on.
    pub(super) fn set_name(&mut self, tab: TabId, pane: Option<PaneId>, name: Option<String>) {
        if let Some(id) = pane {
            if let Some(pane) = self.pane(id) {
                pane.name = name;
            }
        } else if let Some(index) = self.tabs.index_of(tab) {
            self.tabs[index].name = name;
        }
        self.dirty = true;
        self.save_tabs();
    }
    /// A key while renaming a tab; false lets it through.
    pub(super) fn rename_key(&mut self, key: &KeyEvent) -> bool {
        let Some(rename) = self.renaming_mut() else { return false };
        if key.cmd() {
            if key.base_char() == Some('a') {
                rename.selected = true;
                return true;
            }
            self.finish_rename();
            return false;
        }
        match key.named {
            Some(Named::Enter) => self.finish_rename(),
            Some(Named::Escape) => self.modal = Modal::None,
            Some(Named::Backspace | Named::Delete) if rename.selected => rename.name.clear(),
            Some(Named::Backspace) => {
                crate::editor::pop_grapheme(&mut rename.name);
            }
            Some(_) => {}
            None if !key.ctrl() => {
                let typed: String = String::from_utf8_lossy(&key.bytes).chars().filter(|c| !c.is_control()).collect();
                if typed.is_empty() {
                    return true;
                }
                if rename.selected {
                    rename.name.clear();
                }
                rename.name.push_str(&typed);
            }
            None => {}
        }
        if let Some(rename) = self.renaming_mut() {
            rename.selected = false;
        }
        true
    }
    /// A tab's name, or its focused pane's title.
    pub(super) fn tab_title(&self, index: usize) -> String {
        let tab = &self.tabs[index];
        if tab.focus == SETTINGS {
            return "Settings".to_owned();
        }
        tab.name
            .clone()
            .or_else(|| self.viewers.iter().find(|v| v.id == tab.focus).map(|v| v.title.clone()))
            .or_else(|| self.titles.get(&tab.id).and_then(|title| title.title.clone()))
            .unwrap_or_else(|| self.auto_title(index))
    }
    /// A tab's title when neither you nor the model named it: its panes'
    /// folders, in layout order and each once, then the focused pane's
    /// agent's topic, or what it has been running.
    pub(super) fn auto_title(&self, index: usize) -> String {
        let tab = &self.tabs[index];
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        let mut folders: Vec<String> = Vec::new();
        for pane in leaves.iter().filter_map(|id| self.panes.iter().find(|p| p.id == *id)) {
            let folder = pane.folder();
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        let focused = self.panes.iter().find(|p| p.id == tab.focus);
        let doing = focused.map(|pane| pane.agent_topic().map_or_else(|| pane.recent_commands(), |topic| vec![topic]));
        let doing = doing.unwrap_or_default();
        let folders = folders.join(" + ");
        if doing.is_empty() {
            folders
        } else {
            format!("{folders} · {}", doing.join(", "))
        }
    }
    /// The terminal panes of tab `index`, in layout order.
    fn shells_of(&self, index: usize) -> Vec<PaneId> {
        let mut leaves = Vec::new();
        self.tabs[index].root.leaves(&mut leaves);
        leaves.retain(|id| self.panes.iter().any(|pane| pane.id == *id));
        leaves
    }
    /// What tab `index`'s panes are doing now, a line apiece: when this
    /// changes, its labels are out of date.
    fn doing(&self, shells: &[PaneId], now: Instant) -> String {
        let panes = shells.iter().filter_map(|id| self.panes.iter().find(|pane| pane.id == *id));
        let lines = panes.map(|pane| (ui::short_path(&pane.session.cwd), &pane.session.branch, pane.doing(now)));
        let lines: Vec<String> = lines
            .filter(|(_, _, doing)| !doing.is_empty())
            .map(|(cwd, branch, doing)| match branch {
                Some(branch) => format!("{cwd} ({branch}): {doing}"),
                None => format!("{cwd}: {doing}"),
            })
            .collect();
        lines.join("\n")
    }
    /// What the model writes a tab's labels from: the summary before, the
    /// tab's folder, then for each pane what it's doing now and its history
    /// (folder, agent and prompt, last commands with the end of their
    /// output).
    fn label_context(&mut self, index: usize, shells: &[PaneId], now: Instant) -> String {
        let mut parts = Vec::new();
        if let Some(before) = self.titles.get(&self.tabs[index].id).and_then(|title| title.summary.as_ref()) {
            parts.push(format!("The summary so far, to replace if the work has moved on: {before}"));
        }
        let focus = self.tabs[index].focus;
        if let Some(pane) = self.panes.iter().find(|pane| pane.id == focus) {
            parts.push(format!("The tab's folder: {}", pane.session.cwd));
        }
        let each = TITLE_CHARS / shells.len().max(1);
        for (i, id) in shells.iter().enumerate() {
            let Some(pane) = self.panes.iter_mut().find(|pane| pane.id == *id) else { continue };
            let doing = Some(pane.doing(now)).filter(|doing| !doing.is_empty());
            let doing = doing.unwrap_or_else(|| "nothing yet, a fresh shell".to_owned());
            let context = pane.recap_context(now);
            // Keep the end: it's the most recent.
            let skip = context.chars().count().saturating_sub(each);
            let history = context.chars().skip(skip).collect::<String>();
            let focused = if *id == focus && shells.len() > 1 { " (focused)" } else { "" };
            parts.push(format!("Pane {}{focused}\nDoing now: {doing}\nHistory, oldest first:\n{history}", i + 1));
        }
        parts.join("\n\n")
    }
    /// Keeps tabs' and panes' AI labels current: takes in answers, and
    /// asks again for a tab whose panes do something new or got further.
    pub(super) fn refresh_titles(&mut self, now: Instant) {
        if !crate::llm::enabled() {
            return;
        }
        // A closed tab's title goes with it.
        let Self { titles, tabs, .. } = self;
        titles.retain(|id, _| tabs.index_of(*id).is_some());
        let mut wake: Option<Instant> = None;
        let mut wake_at = |at: Instant| wake = Some(wake.map_or(at, |w| w.min(at)));
        for index in 0..self.tabs.len() {
            let tab = &self.tabs[index];
            if tab.focus == SETTINGS || self.viewers.iter().any(|v| v.id == tab.focus) {
                continue;
            }
            let id = tab.id;
            let shells = self.shells_of(index);
            let doing = self.doing(&shells, now);
            let panes = self.panes.iter().filter(|pane| shells.contains(&pane.id));
            let progress = panes.filter_map(Pane::progress_at).max();
            let title = self.titles.entry(id).or_default();
            if let Some((answer, asked)) = &title.answer {
                let Some(answer) = answer.locked().clone() else {
                    wake_at(now + Duration::from_millis(250));
                    continue;
                };
                let asked = asked.clone();
                title.answer = None;
                title.failed = if answer.is_some() { 0 } else { title.failed + 1 };
                if let Some(labels) = answer {
                    title.title = Some(labels.title);
                    title.summary = labels.summary.or(title.summary.take());
                    self.dirty = true;
                    // Alone in its tab, a pane goes by the tab's title.
                    if let [only] = asked.as_slice() {
                        if let Some(pane) = self.panes.iter_mut().find(|pane| pane.id == *only) {
                            pane.topic = None;
                        }
                    }
                    for (place, topic) in labels.panes {
                        let pane = asked.get(place).and_then(|id| self.panes.iter_mut().find(|pane| pane.id == *id));
                        if let Some(pane) = pane {
                            pane.topic = Some(topic);
                        }
                    }
                }
            }
            if doing != title.seen {
                title.seen = doing;
                title.seen_at = Some(now);
            }
            let recheck = std::mem::take(&mut title.recheck);
            let Some(due) = title.due(progress, recheck, now) else { continue };
            if now < due {
                wake_at(due);
                continue;
            }
            title.rounds = if title.seen == title.asked_for { title.rounds + 1 } else { 0 };
            title.asked_for = title.seen.clone();
            title.asked_at = Some(now);
            let answer = Answer::default();
            title.answer = Some((answer.clone(), shells.clone()));
            let prompt = self.label_context(index, &shells, now);
            let count = shells.len();
            let _ = std::thread::Builder::new().name("tab title".into()).spawn(move || {
                let reply = crate::llm::complete(TITLE_SYSTEM, &prompt, 90 + 20 * count as u32).ok();
                *answer.locked() = Some(reply.as_deref().and_then(|reply| read_labels(reply, count)));
            });
            wake_at(now + Duration::from_millis(250));
        }
        if let Some(at) = wake {
            self.view.animation_at = Some(self.view.animation_at.map_or(at, |a| a.min(at)));
        }
    }
}

/// The title bar's line: the name you gave the tab, then the model's
/// summary of what's going on in it. None with neither.
pub(super) fn title_line(name: Option<&str>, summary: Option<&str>) -> Option<String> {
    match (name, summary) {
        (Some(name), Some(summary)) => Some(format!("{name} · ✦ {summary}")),
        (None, Some(summary)) => Some(format!("✦ {summary}")),
        (name, None) => name.map(str::to_owned),
    }
}

/// `line` without list numbering (`1.`, `2)`) or a bullet (`-`, `*`) in
/// front; a number that's part of the text (`404 errors`) stays.
fn strip_list_marker(line: &str) -> &str {
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = match rest.strip_prefix(['.', ')']) {
        Some(rest) if rest.len() < line.len() - 1 => rest,
        _ => line,
    };
    rest.trim_start_matches(['-', '*', ' '])
}

/// The model's lines for a tab of `count` panes: its title, its summary,
/// then `Pane 1: …` for each pane of a split. Labels it may add anyway
/// ("Title:", "2.") come off; a title too long isn't one.
fn read_labels(reply: &str, count: usize) -> Option<Labels> {
    let clean = |line: &str| line.trim().trim_matches(['"', '*', ' ']).to_owned();
    let mut lines = Vec::new();
    let mut panes = Vec::new();
    for line in reply.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let line = strip_list_marker(line);
        let pane = line.strip_prefix("Pane ").and_then(|rest| rest.split_once(':'));
        if let Some((number, topic)) = pane.and_then(|(n, topic)| Some((n.trim().parse::<usize>().ok()?, topic))) {
            let topic = clean(topic).trim_end_matches('.').to_owned();
            if count > 1 && (1..=count).contains(&number) && !topic.is_empty() && topic.chars().count() <= 60 {
                panes.push((number - 1, topic));
            }
            continue;
        }
        let labels = ["Title:", "Summary:", "Line 1:", "Line 2:"];
        lines.push(clean(labels.iter().find_map(|label| line.strip_prefix(label)).unwrap_or(line)));
    }
    let mut lines = lines.into_iter();
    let title = lines.next()?.trim_end_matches('.').to_owned();
    if title.is_empty() || title.chars().count() > 60 {
        return None;
    }
    let summary = lines.next().filter(|line| !line.is_empty() && line.chars().count() <= 200);
    Some(Labels { title, summary, panes })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a one-pane tab is called.
    fn title_and_summary(reply: &str) -> Option<(String, Option<String>)> {
        read_labels(reply, 1).map(|labels| (labels.title, labels.summary))
    }

    fn asked(rounds: u32, at: Instant) -> AiTitle {
        AiTitle {
            seen: "running: make".into(),
            asked_for: "running: make".into(),
            seen_at: Some(at),
            asked_at: Some(at),
            rounds,
            ..AiTitle::default()
        }
    }

    #[test]
    fn a_change_is_asked_about_once_settled() {
        let t0 = Instant::now();
        let fresh = AiTitle { seen: "running: make".into(), seen_at: Some(t0), ..AiTitle::default() };
        assert_eq!(fresh.due(None, false, t0), Some(t0 + TITLE_SETTLE));
        assert_eq!(AiTitle::default().due(Some(t0), true, t0), None, "nothing to say of a fresh shell");
        let changed_at = t0 + Duration::from_secs(60);
        let changed = AiTitle { seen: "done".into(), seen_at: Some(changed_at), ..asked(0, t0) };
        assert_eq!(changed.due(None, false, changed_at), Some(changed_at + TITLE_SETTLE));
        // Switched to: at once.
        assert_eq!(changed.due(None, true, changed_at), Some(changed_at));
    }

    #[test]
    fn long_work_is_asked_about_again_while_it_prints_less_and_less_often() {
        let t0 = Instant::now();
        assert_eq!(asked(0, t0).due(None, false, t0), None);
        assert_eq!(asked(0, t0).due(Some(t0), false, t0), None, "nothing printed since");
        let printed = Some(t0 + Duration::from_secs(1));
        assert_eq!(asked(0, t0).due(printed, false, t0), Some(t0 + TITLE_PROGRESS));
        assert_eq!(asked(2, t0).due(printed, false, t0), Some(t0 + TITLE_PROGRESS * 4));
        assert_eq!(asked(99, t0).due(printed, false, t0), Some(t0 + TITLE_PROGRESS * 32));
        assert_eq!(asked(99, t0).due(printed, true, t0), Some(t0 + TITLE_EVERY));
    }

    #[test]
    fn a_failed_ask_is_tried_again_less_and_less_often() {
        let t0 = Instant::now();
        let failed = |failed| AiTitle { failed, ..asked(0, t0) };
        assert_eq!(failed(1).due(None, false, t0), Some(t0 + TITLE_EVERY * 2));
        assert_eq!(failed(3).due(None, false, t0), Some(t0 + TITLE_EVERY * 8));
        assert_eq!(failed(99).due(None, false, t0), Some(t0 + TITLE_EVERY * 32));
        // Switched to: worth a try now.
        assert_eq!(failed(3).due(None, true, t0), Some(t0));
    }

    #[test]
    fn labels_are_read_with_a_line_per_pane() {
        let reply = "Title: Relay tests.\n2. Temino: fixing the relay\n- Pane 1: editing the relay\n**Pane 2:** running tests\nPane 3: x";
        let labels = read_labels(reply, 2).unwrap();
        assert_eq!(labels.title, "Relay tests");
        assert_eq!(labels.summary.as_deref(), Some("Temino: fixing the relay"));
        assert_eq!(labels.panes, [(0, "editing the relay".to_owned()), (1, "running tests".to_owned())]);
        // One pane goes by the tab's title.
        assert_eq!(read_labels("A\nB\nPane 1: c", 1).unwrap().panes, []);
        assert_eq!(read_labels(&"long ".repeat(20), 1), None);
        assert_eq!(read_labels("", 1), None);
    }

    #[test]
    fn a_name_leads_the_title_bar() {
        assert_eq!(title_line(Some("PS.Next"), Some("fixing export")).as_deref(), Some("PS.Next · ✦ fixing export"));
        assert_eq!(title_line(None, Some("fixing export")).as_deref(), Some("✦ fixing export"));
        assert_eq!(title_line(Some("PS.Next"), None).as_deref(), Some("PS.Next"));
        assert_eq!(title_line(None, None), None);
    }

    #[test]
    fn the_models_title_loses_its_trimmings() {
        let title = |reply: &str| title_and_summary(reply).map(|(title, _)| title);
        assert_eq!(title("**Deploy logs.**").as_deref(), Some("Deploy logs"));
        assert_eq!(title("- \"Release notes\"").as_deref(), Some("Release notes"));
        assert_eq!(title("Line 1: Fixing CI\nLine 2: Retrying the flaky test").as_deref(), Some("Fixing CI"));
        assert_eq!(title("1) Haiku build").as_deref(), Some("Haiku build"));
        // A title of 60 characters is fine; 61 isn't a title.
        assert_eq!(title(&"x".repeat(60)).map(|t| t.len()), Some(60));
        assert_eq!(title(&"x".repeat(61)), None);
        // Characters, not bytes: 60 CJK characters still count as 60.
        assert_eq!(title(&"终".repeat(60)).map(|t| t.chars().count()), Some(60));
        // A title that's only trimmings isn't one.
        assert_eq!(title("Title:"), None);
        assert_eq!(title("\"\"\n"), None);
    }

    #[test]
    fn a_summary_too_long_is_dropped_but_the_title_kept() {
        let long = "y".repeat(201);
        assert_eq!(title_and_summary(&format!("Logs\n{long}")), Some(("Logs".to_owned(), None)));
        let fits = "y".repeat(200);
        assert_eq!(title_and_summary(&format!("Logs\n{fits}")), Some(("Logs".to_owned(), Some(fits))));
        // Blank lines between them don't matter; a third line is ignored.
        let reply = "\n\nLogs\n\n\nTailing prod\nextra words";
        assert_eq!(title_and_summary(reply), Some(("Logs".to_owned(), Some("Tailing prod".to_owned()))));
    }

    #[test]
    fn titles_that_start_with_a_number_keep_it() {
        let (title, summary) = title_and_summary("404 errors in the API\n3 tests still failing").unwrap();
        assert_eq!(title, "404 errors in the API");
        assert_eq!(summary.as_deref(), Some("3 tests still failing"));
    }

    #[test]
    fn reads_the_title_and_summary_lines() {
        let (title, summary) = title_and_summary("Temino tab colors\nTuning the tab palette; PR open.\n").unwrap();
        assert_eq!(title, "Temino tab colors");
        assert_eq!(summary.as_deref(), Some("Tuning the tab palette; PR open."));
        // Labels and numbering the model adds anyway come off.
        let (title, summary) = title_and_summary("1. Title: \"API logs\"\n\n2. Summary: Tailing the deploy").unwrap();
        assert_eq!(title, "API logs");
        assert_eq!(summary.as_deref(), Some("Tailing the deploy"));
        // One line is a title alone; nothing, or a paragraph, isn't one.
        assert_eq!(title_and_summary("Haiku VM build"), Some(("Haiku VM build".to_owned(), None)));
        assert_eq!(title_and_summary("  \n"), None);
        assert_eq!(title_and_summary(&"word ".repeat(20)), None);
    }

    /// Against a real model: `TEMINO_LLM_URL=… LIVE_MODEL=… cargo test live_labels -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_labels_say_what_is_going_on_now() {
        // Named, or a server that swaps models loads its first one.
        crate::save_setting("llm_model", &std::env::var("LIVE_MODEL").expect("LIVE_MODEL"));
        let moved_on = "The summary so far, to replace if the work has moved on: Temino: fixing the login bug; tests failing\n\n\
            The tab's folder: /Users/me/temino\n\nPane 1\nDoing now: Claude Code is working; its session is about: Fix login bug; last asked: now write the release notes for 0.5\nHistory, oldest first:\nFolder: /Users/me/temino\nGit branch: main\n$ cargo test (exit 0)\n212 passed\n\n$ claude (still running)\nLogin bug fixed and merged.\n> now write the release notes for 0.5\nReading git log v0.4..HEAD\nWriting docs/releases/0.5.md";
        let split = "The tab's folder: /Users/me/shop\n\nPane 1 (focused)\nDoing now: running: npm run dev\nHistory, oldest first:\nFolder: /Users/me/shop\n$ npm install (exit 0)\n\n$ npm run dev (still running)\nready on http://localhost:3000\n\n\
            Pane 2\nDoing now: nothing running; last command, failed: npm test\nHistory, oldest first:\nFolder: /Users/me/shop\n$ git pull (exit 0)\n\n$ npm test (exit 1)\nFAIL cart.test.ts: total ignores discount";
        for (prompt, count) in [(moved_on, 1), (split, 2)] {
            let started = Instant::now();
            let reply = crate::llm::complete(TITLE_SYSTEM, prompt, 90 + 20 * count as u32).unwrap();
            println!("{:?}\n{reply}\n=> {:?}\n", started.elapsed(), read_labels(&reply, count));
            assert_eq!(read_labels(&reply, count).unwrap().panes.len(), if count > 1 { count } else { 0 });
        }
    }
}
