use super::*;
use crate::Locked;

/// A tab's AI title and summary: asked once what its panes do has held
/// still this long, and at most this often.
const TITLE_SETTLE: Duration = Duration::from_secs(3);
const TITLE_EVERY: Duration = Duration::from_secs(20);
const TITLE_SYSTEM: &str = "You see what is going on in the panes of one terminal tab: their folders, \
the coding agents and what they were asked, the commands run and the end of their output. Answer with \
exactly two lines. Line 1: a title for the tab in 2 to 5 words, the way a person would label it \
(for example: Temino tab colors, API deploy logs, Haiku VM build). Line 2: at most 18 words: the \
project being worked on, then a colon, then what is being done in this tab and where it stands, naming \
no person (for example: Temino: fixing the login redirect bug; tests passing, PR not opened yet). The \
project is the repository or project folder's name, written the way a person would say it; leave it and \
the colon out only when the work belongs to no project, as in a home folder. Plain text, no labels, no \
quotes.";
/// How much of each pane's history a tab's summary is written from, in
/// all.
const TITLE_CHARS: usize = 8000;

/// What a tab is waiting on you for, set by hand so a glance at the list
/// says what to do with it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Mark {
    /// Deal with it first.
    Important,
    /// Done for now, held up by something else.
    Waiting,
    /// Set aside to come back to.
    Later,
}

impl Mark {
    pub(super) const ALL: [Mark; 3] = [Mark::Important, Mark::Waiting, Mark::Later];

    pub(super) fn label(self) -> &'static str {
        match self {
            Mark::Important => "Important",
            Mark::Waiting => "Waiting",
            Mark::Later => "Later",
        }
    }

    pub(super) fn color(self, theme: &Theme) -> Color {
        match self {
            Mark::Important => theme.error,
            Mark::Waiting => theme.warning,
            Mark::Later => theme.text_faint,
        }
    }

    /// What it means, for the model writing a recap.
    pub(super) fn meaning(self) -> &'static str {
        match self {
            Mark::Important => "important, to deal with first",
            Mark::Waiting => "waiting: done for now and held up by something else",
            Mark::Later => "set aside to come back to later",
        }
    }

    /// Set aside: ⌘` passes it by, and typing in it clears the mark.
    pub(super) fn aside(self) -> bool {
        self != Mark::Important
    }

    /// How it's written in the saved tabs file.
    pub(super) fn code(self) -> &'static str {
        match self {
            Mark::Important => "important",
            Mark::Waiting => "waiting",
            Mark::Later => "later",
        }
    }

    pub(super) fn from_code(code: &str) -> Option<Mark> {
        Mark::ALL.into_iter().find(|mark| mark.code() == code)
    }
}

/// How soon after one ⌘-digit the next still extends the number.
const DIGIT_WINDOW: Duration = Duration::from_millis(700);

/// The number (from 1) a ⌘-digit picks. A digit soon after the last one
/// extends that number when there are that many rows; otherwise it stands
/// alone, and a lone 0 picks nothing.
fn tab_number(last: Option<(usize, Instant)>, digit: usize, now: Instant, rows: usize) -> Option<usize> {
    let longer = last
        .filter(|&(_, at)| now.saturating_duration_since(at) < DIGIT_WINDOW)
        .map(|(number, _)| number * 10 + digit)
        .filter(|&number| number <= rows);
    longer.or((digit > 0).then_some(digit))
}

/// What each number in the tab list stands for, in order: a tab, or where
/// split tabs list their panes (`by_pane`), a split tab's pane apiece.
/// `leaves` holds each tab's panes.
fn numbered_rows(leaves: &[Vec<u64>], by_pane: bool) -> Vec<(usize, Option<u64>)> {
    let mut rows = Vec::new();
    for (index, panes) in leaves.iter().enumerate() {
        if by_pane && panes.len() > 1 {
            rows.extend(panes.iter().map(|&id| (index, Some(id))));
        } else {
            rows.push((index, None));
        }
    }
    rows
}

impl App {
    pub(super) fn new_tab_id(&mut self) -> TabId {
        self.next_tab += 1;
        TabId(self.next_tab - 1)
    }
    /// Where tab `id` is in the list now, if it's still open.
    pub(super) fn tab_index(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }
    /// The current tab's id (no tab's, in the moment a window has none).
    pub(super) fn active_tab_id(&self) -> TabId {
        self.tabs.get(self.active).map_or(TabId(0), |tab| tab.id)
    }
    pub(super) fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        crate::debug_log!("tab {}: closing, of {}", index + 1, self.tabs.len());
        let mut leaves = Vec::new();
        self.tabs[index].root.leaves(&mut leaves);
        for id in leaves {
            self.close_pane(id);
        }
    }
    pub(super) fn switch_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let before = self.focused_id();
        if self.tabs[index].focus == SETTINGS && before != Some(SETTINGS) {
            self.settings_from = before;
        }
        if index != self.active {
            self.tabs[index].ai_title.recheck = true;
            self.dirty = true;
        }
        self.active = index;
        self.relayout();
        self.focus_moved(before);
    }
    /// The full sidebar lists a split tab's panes, a row and a number apiece.
    pub(super) fn lists_panes(&self) -> bool {
        self.strip == TabStrip::Left && !self.compact
    }
    /// The tab list's rows in order, as `numbered_rows` gives them: the
    /// numbers the sidebar shows and ⌘-digits pick, from 1 at the start.
    pub(super) fn tab_rows(&self) -> Vec<(usize, Option<u64>)> {
        let leaves: Vec<Vec<u64>> = self
            .tabs
            .iter()
            .map(|tab| {
                let mut leaves = Vec::new();
                tab.root.leaves(&mut leaves);
                leaves
            })
            .collect();
        numbered_rows(&leaves, self.lists_panes())
    }
    /// ⌘ and a digit: the tab list's row with that number (a tab, or a
    /// split tab's pane), or with a digit just before it the two-digit one
    /// (⌘1 ⌘2 → 12, ⌘1 ⌘0 → 10). False for a lone ⌘0, which stays the font
    /// reset.
    pub(super) fn tab_digit(&mut self, digit: usize) -> bool {
        let now = Instant::now();
        let rows = self.tab_rows();
        let Some(number) = tab_number(self.tab_digits, digit, now, rows.len()) else {
            self.tab_digits = None;
            return false;
        };
        self.tab_digits = Some((number, now));
        match rows.get(number - 1) {
            Some(&(index, Some(id))) if index == self.active => self.set_focus(id),
            Some(&(index, pane)) => {
                if let Some(id) = pane {
                    self.tabs[index].focus = id;
                }
                self.switch_tab(index);
            }
            None => {}
        }
        true
    }
    pub(super) fn toggle_tab_list(&mut self) {
        let visible = !self.tab_list_visible();
        self.tab_list = Some(visible);
        self.relayout();
        if !visible {
            self.ctx.show_toast(&format!("Tabs hidden · {} shows them", platform::shortcut("B")));
        }
    }
    /// ⌘\: the sidebar between compact (numbers only) and full, as its
    /// button at the bottom does; a hidden one comes back.
    pub(super) fn toggle_compact(&mut self) {
        if self.strip != TabStrip::Left {
            return;
        }
        if !self.tab_list_visible() {
            self.tab_list = Some(true);
        }
        self.set_compact(!self.compact);
    }
    pub(super) fn step_tab(&mut self, delta: i32) {
        let n = self.tabs.len() as i32;
        if n > 1 {
            self.switch_tab((self.active as i32 + delta).rem_euclid(n) as usize);
        }
    }
    /// Moves tab `from` to position `to` in the list; the active tab stays active.
    /// Sets tab `index`'s mark to `mark`, or clears it when it's already set.
    pub(super) fn toggle_mark(&mut self, index: usize, mark: Mark) {
        let Some(tab) = self.tabs.get_mut(index) else { return };
        tab.mark = if tab.mark == Some(mark) { None } else { Some(mark) };
        tab.marked_at = tab.mark.map(|_| Instant::now());
        let toast = match tab.mark {
            Some(mark) => format!("Marked {}", mark.label()),
            None => "Mark cleared".to_owned(),
        };
        self.ctx.show_toast(&toast);
        self.save_tabs();
        self.dirty = true;
    }
    /// The tab holding pane `id`.
    pub(super) fn tab_of(&self, id: u64) -> Option<&Tab> {
        self.tabs.iter().find(|tab| {
            let mut leaves = Vec::new();
            tab.root.leaves(&mut leaves);
            leaves.contains(&id)
        })
    }
    /// The mark on the tab holding pane `id`.
    pub(super) fn mark_of(&self, id: u64) -> Option<Mark> {
        self.tab_of(id).and_then(|tab| tab.mark)
    }
    /// What the mark on pane `id`'s tab adds to its recap.
    pub(super) fn mark_note(&self, id: u64, now: Instant) -> Option<MarkNote> {
        let tab = self.tab_of(id)?;
        let mark = tab.mark?;
        let ago = tab.marked_at.map(|at| ui::short_duration(now.duration_since(at)));
        Some(MarkNote {
            fact: match &ago {
                Some(ago) => format!("{} · marked {ago} ago", mark.label()),
                None => mark.label().to_owned(),
            },
            context: match &ago {
                Some(ago) => format!("The user marked this tab {} {ago} ago.", mark.meaning()),
                None => format!("The user marked this tab {}.", mark.meaning()),
            },
        })
    }
    pub(super) fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        // Every tab between the two ends moved; each slides over from where
        // it shows now.
        let now = Instant::now();
        for tab in &mut self.tabs[from.min(to)..=from.max(to)] {
            tab.slide = tab.shown.map(|at| (at, now));
        }
        // The current tab stays current; whatever else points at a tab
        // holds its id, which doesn't move.
        self.active = moved_place(self.active, from, to);
    }
    /// Opens `tab` just after the current one, the tabs below sliding down
    /// to make room, and switches to it.
    pub(super) fn open_tab(&mut self, tab: Tab) {
        let at = (self.active + 1).min(self.tabs.len());
        self.tabs.push(tab);
        let last = self.tabs.len() - 1;
        if at < last {
            self.move_tab(last, at);
        }
        self.switch_tab(at);
    }
    pub(super) fn start_rename(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else { return };
        let name = tab.name.clone().unwrap_or_else(|| self.tab_title(index));
        self.renaming = Some(Rename { tab: tab.id, name, selected: true });
    }
    /// Ends renaming, keeping the name typed; an empty name goes back to the
    /// pane's title.
    pub(super) fn finish_rename(&mut self) {
        let Some(rename) = self.renaming.take() else { return };
        if let Some(index) = self.tab_index(rename.tab) {
            let tab = &self.tabs[index];
            let name = rename.name.trim().to_owned();
            // Left as it was, the title keeps following the panes.
            let typed = !name.is_empty() && tab.name.as_deref() != Some(&name);
            if typed || name.is_empty() {
                let auto = self.auto_title(index);
                let tab = &mut self.tabs[index];
                tab.name = (typed && name != auto).then_some(name);
            }
        }
        self.save_tabs();
    }
    /// A key while renaming a tab; false lets it through.
    pub(super) fn rename_key(&mut self, key: &KeyEvent) -> bool {
        let Some(rename) = self.renaming.as_mut() else { return false };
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
            Some(Named::Escape) => self.renaming = None,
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
        if let Some(rename) = self.renaming.as_mut() {
            rename.selected = false;
        }
        true
    }
    pub(super) fn open_tab_menu(&mut self, tab: usize, x: f32, y: f32) {
        self.finish_rename();
        let Some(id) = self.tabs.get(tab).map(|tab| tab.id) else { return };
        self.switch_tab(tab);
        self.tab_menu = Some(TabMenu { tab: id, x, y, kind: MenuKind::Tab, opened: Instant::now() });
    }
    pub(super) fn menu_action(&mut self, tab: TabId, action: MenuAction) {
        self.tab_menu = None;
        // The tab the menu was opened on, where it is now. Gone (its
        // shell exited under the open menu), what acts on it does nothing.
        let on_tab = matches!(
            action,
            MenuAction::Rename
                | MenuAction::Color(_)
                | MenuAction::Mark(_)
                | MenuAction::Close
                | MenuAction::CloseOthers
        );
        let index = self.tab_index(tab);
        if on_tab && index.is_none() {
            return;
        }
        let index = index.unwrap_or(self.active);
        match action {
            MenuAction::Rename => self.start_rename(index),
            MenuAction::Color(color) => {
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.color = color;
                }
                self.save_tabs();
            }
            MenuAction::Mark(mark) => self.toggle_mark(index, mark),
            MenuAction::Close => self.close_tab(index),
            MenuAction::CloseOthers => {
                let others: Vec<TabId> = self.tabs.iter().map(|t| t.id).filter(|&id| id != tab).collect();
                for other in others.into_iter().rev() {
                    if let Some(index) = self.tab_index(other) {
                        self.close_tab(index);
                    }
                }
            }
            MenuAction::SplitRight => self.split(Axis::Row, false),
            MenuAction::SplitDown => self.split(Axis::Column, false),
            MenuAction::BrowserPane => self.open_browser(false),
            MenuAction::ClosePane => {
                if let Some(id) = self.focused_id() {
                    self.close_pane(id);
                }
            }
            MenuAction::Settings => self.open_settings(),
            MenuAction::Account => {
                self.open_settings();
                self.settings.to_remote = true;
                self.dirty = true;
            }
            MenuAction::SignIn => crate::relay::sign_in(),
            MenuAction::SignOut => {
                crate::relay::sign_out();
                self.dirty = true;
            }
            MenuAction::Copy | MenuAction::Paste | MenuAction::Clear => {
                let Some(id) = self.focused_id() else { return };
                let Self { panes, ctx, .. } = self;
                let Some(pane) = panes.iter_mut().find(|p| p.id == id) else { return };
                match action {
                    MenuAction::Copy => pane.copy_selection(ctx),
                    MenuAction::Paste => pane.paste_clipboard(),
                    _ => pane.clear(),
                }
            }
        }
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
            .or_else(|| tab.ai_title.title.clone())
            .unwrap_or_else(|| self.auto_title(index))
    }
    /// What the model titles tab `index` from: each terminal pane's folder
    /// and branch, its agent's task, and what it has been running.
    pub(super) fn title_context(&self, index: usize, now: Instant) -> String {
        let mut leaves = Vec::new();
        self.tabs[index].root.leaves(&mut leaves);
        let mut parts = Vec::new();
        for pane in leaves.iter().filter_map(|id| self.panes.iter().find(|p| p.id == *id)) {
            let mut part = format!("Pane in {}", ui::short_path(&pane.session.cwd));
            if let Some(branch) = &pane.session.branch {
                part += &format!(" (git branch {branch})");
            }
            if let Some(info) = pane.agent_info(now) {
                let name = info.program.map_or("A coding agent", |p| agent::agent_brand(p).0);
                match &info.prompt {
                    Some(prompt) => part += &format!(". {name} was asked: {}", agent::one_line(prompt)),
                    None => part += &format!(". {name} runs here"),
                }
            } else {
                let recent = pane.recent_commands();
                if !recent.is_empty() {
                    part += &format!(". Recent commands: {}", recent.join(", "));
                }
            }
            parts.push(part);
        }
        parts.join("\n")
    }
    /// What the model writes a tab's title and summary from: the summary
    /// before, the tab's folder, then each pane's folder, agent and prompt, and its last few
    /// commands with the end of their output.
    pub(super) fn summary_context(&mut self, index: usize, now: Instant) -> String {
        let mut leaves = Vec::new();
        self.tabs[index].root.leaves(&mut leaves);
        let mut parts = Vec::new();
        if let Some(before) = &self.tabs[index].ai_title.summary {
            parts.push(format!("Before, the summary was: {before}"));
        }
        // Said apart from the panes: a long history is cut from its start,
        // which is where a pane says its folder.
        let focus = self.tabs[index].focus;
        if let Some(pane) = self.panes.iter().find(|pane| pane.id == focus) {
            parts.push(format!("The tab's folder: {}", pane.session.cwd));
        }
        let panes: Vec<&mut Pane> = self.panes.iter_mut().filter(|p| leaves.contains(&p.id)).collect();
        let each = TITLE_CHARS / panes.len().max(1);
        for (i, pane) in panes.into_iter().enumerate() {
            let context = pane.recap_context(now);
            // Keep the end: it's the most recent.
            let skip = context.chars().count().saturating_sub(each);
            parts.push(format!("Pane {}:\n{}", i + 1, context.chars().skip(skip).collect::<String>()));
        }
        parts.join("\n\n")
    }
    /// Keeps tabs' AI titles and summaries current: takes in answers, and
    /// asks again for a tab whose panes have settled on something new.
    pub(super) fn refresh_titles(&mut self, now: Instant) {
        if !crate::llm::enabled() {
            return;
        }
        let mut wake: Option<Instant> = None;
        for index in 0..self.tabs.len() {
            let tab = &self.tabs[index];
            if tab.focus == SETTINGS || self.viewers.iter().any(|v| v.id == tab.focus) {
                continue;
            }
            let context = self.title_context(index, now);
            let title = &mut self.tabs[index].ai_title;
            if let Some(answer) = &title.answer {
                let Some(answer) = answer.locked().clone() else {
                    wake = Some(now + Duration::from_millis(250));
                    continue;
                };
                title.answer = None;
                if let Some((name, summary)) = answer {
                    title.title = Some(name);
                    title.summary = summary.or(title.summary.take());
                    self.dirty = true;
                }
            }
            // Switched to with nothing new since the title was written: it
            // still applies.
            let recheck = std::mem::take(&mut title.recheck);
            if context.is_empty() || context == title.asked_for {
                continue;
            }
            if context != title.seen {
                title.seen = context.clone();
                title.seen_at = Some(now);
            }
            let due = [title.seen_at.map(|at| at + TITLE_SETTLE), title.asked_at.map(|at| at + TITLE_EVERY)]
                .into_iter()
                .flatten()
                .max()
                .filter(|_| !recheck)
                .unwrap_or(now);
            if now < due {
                wake = Some(wake.map_or(due, |w| w.min(due)));
                continue;
            }
            title.asked_for = context;
            title.asked_at = Some(now);
            let answer = Arc::new(std::sync::Mutex::new(None));
            title.answer = Some(answer.clone());
            let prompt = self.summary_context(index, now);
            let _ = std::thread::Builder::new().name("tab title".into()).spawn(move || {
                let reply = crate::llm::complete(TITLE_SYSTEM, &prompt, 90).ok();
                *answer.locked() = Some(reply.as_deref().and_then(title_and_summary));
            });
            wake = Some(wake.map_or(now + Duration::from_millis(250), |w| w.min(now + Duration::from_millis(250))));
        }
        if let Some(at) = wake {
            self.animation_at = Some(self.animation_at.map_or(at, |a| a.min(at)));
        }
    }
    /// A tab's title when it isn't named: its panes' folders, in layout
    /// order and each once, then what the focused pane has been running.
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
        let recent = self.panes.iter().find(|p| p.id == tab.focus).map(Pane::recent_commands).unwrap_or_default();
        let folders = folders.join(" + ");
        if recent.is_empty() {
            folders
        } else {
            format!("{folders} · {}", recent.join(", "))
        }
    }
    /// The tab holding pane `id`, by index.
    pub(super) fn tab_index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| {
            let mut leaves = Vec::new();
            tab.root.leaves(&mut leaves);
            leaves.contains(&id)
        })
    }
    /// Pane `id` of this window, as a notification about it says: a click
    /// opens it.
    fn notify_source(&self, id: u64) -> crate::notify::Source {
        crate::notify::Source { window: platform::window_no(), pane: Some(id) }
    }
    /// Desktop notifications programs asked for, for the panes you can't
    /// see right now (another tab, or the window isn't in front); titled
    /// with the tab when the program gave no title.
    pub(super) fn show_notifications(&mut self) {
        for (id, title, body) in std::mem::take(&mut self.ctx.notifications) {
            let Some(tab) = self.tab_index_of(id) else { continue };
            if self.focused && tab == self.active {
                continue;
            }
            let title = title.unwrap_or_else(|| self.tab_title(tab));
            crate::notify::show(&title, &body, Some(self.notify_source(id)));
        }
    }
    /// Reads what every pane's agent is doing, once a frame; a pane whose
    /// agent came or went makes room for its header, or gives it back.
    /// Returns the most urgent state in each tab.
    pub(super) fn refresh_agents(&mut self) -> Vec<Option<AgentState>> {
        let now = Instant::now();
        let mut moved = false;
        // Away from the Mac (no Temino window in front): phones get pinged.
        let away = !self.focused;
        let mut alerts = Vec::new();
        let agents = (0..self.tabs.len())
            .map(|index| {
                let mut leaves = Vec::new();
                self.tabs[index].root.leaves(&mut leaves);
                let seen = index == self.active && self.focused;
                let panes = self.panes.iter_mut().filter(|pane| leaves.contains(&pane.id));
                panes
                    .filter_map(|pane| {
                        if seen {
                            pane.agent_unseen = false;
                        }
                        let state = pane.agent(now);
                        moved |= state.is_some() != pane.agent_now.is_some();
                        // Newly waiting or done while you're away from the
                        // Mac: the phones hear of it.
                        if let Some(need @ (AgentState::Waiting | AgentState::Done)) = state {
                            let new = pane.needs_since.map(|(was, _)| was) != Some(need);
                            if away && new {
                                crate::relay::notify(
                                    if need == AgentState::Waiting { "waiting" } else { "done" },
                                    index + 1,
                                );
                            }
                            // Out of sight on this computer: the desktop says so.
                            if !seen && new {
                                let note = pane.agent_note().filter(|_| need == AgentState::Waiting).map(str::to_owned);
                                alerts.push((index, pane.id, need, note));
                            }
                        }
                        pane.agent_now = state;
                        pane.needs_since = match state {
                            Some(need @ (AgentState::Waiting | AgentState::Done)) => match pane.needs_since {
                                Some((was, at)) if was == need => Some((was, at)),
                                _ => Some((need, now)),
                            },
                            _ => None,
                        };
                        let program = pane.header_program();
                        moved |= program.is_some() != pane.program_now.is_some();
                        pane.program_now = program;
                        state
                    })
                    .max()
            })
            .collect();
        for (index, id, need, note) in alerts {
            let body = if need == AgentState::Waiting { "Waiting for you" } else { "Finished" };
            crate::notify::show(&self.tab_title(index), note.as_deref().unwrap_or(body), Some(self.notify_source(id)));
        }
        if moved {
            self.relayout();
        }
        agents
    }
    /// A working agent's ring turns; any agent is read again soon, and its
    /// header's clock ticks.
    pub(super) fn wake_for_agents(&mut self, agents: &[Option<AgentState>]) {
        let now = Instant::now();
        let wake = match agents.iter().flatten().max() {
            // Smooth frames while something animates: a turning ring, an
            // amber pulse, a green pop and its heartbeat.
            Some(AgentState::Running | AgentState::Waiting | AgentState::Done) => Some(now + Duration::from_millis(33)),
            Some(_) => Some(now + Duration::from_millis(400)),
            None => None,
        };
        if let Some(at) = wake {
            self.animation_at = Some(self.animation_at.map_or(at, |a| a.min(at)));
        }
    }
}

pub(super) fn recap_idle() -> Duration {
    let minutes = std::env::var("TEMINO_RECAP_MINUTES")
        .ok()
        .or_else(|| crate::setting("recap_minutes"))
        .and_then(|minutes| minutes.parse::<f32>().ok())
        .unwrap_or(10.0);
    Duration::from_secs_f32(minutes.max(0.0) * 60.0)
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

/// The model's two lines: a tab's title and its summary. Labels it may
/// add anyway ("Title:", "2.") come off; a title too long isn't one.
pub(super) fn title_and_summary(reply: &str) -> Option<(String, Option<String>)> {
    let mut lines = reply.lines().map(str::trim).filter(|line| !line.is_empty()).map(|line| {
        let line = strip_list_marker(line);
        let line = ["Title:", "Summary:", "Line 1:", "Line 2:"]
            .iter()
            .find_map(|label| line.strip_prefix(label))
            .unwrap_or(line);
        line.trim().trim_matches(['"', '*', ' '])
    });
    let title = lines.next()?.trim_end_matches('.').to_owned();
    if title.is_empty() || title.chars().count() > 60 {
        return None;
    }
    let summary = lines.next().filter(|s| !s.is_empty() && s.chars().count() <= 200).map(str::to_owned);
    Some((title, summary))
}

/// Where the tab at `index` ends up when the one at `from` moves to `to`.
fn moved_place(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tabs_keep_their_place_around_one_moved() {
        use super::moved_place;
        // A new tab opened last (5) and put after tab 1: 2–4 shift down.
        let after: Vec<usize> = (0..6).map(|i| moved_place(i, 5, 2)).collect();
        assert_eq!(after, [0, 1, 3, 4, 5, 2]);
        // Dragged down from 1 to 3.
        let after: Vec<usize> = (0..5).map(|i| moved_place(i, 1, 3)).collect();
        assert_eq!(after, [0, 3, 1, 2, 4]);
        assert_eq!(moved_place(2, 2, 2), 2);
    }
    #[test]
    fn two_quick_digits_pick_a_two_digit_tab() {
        use super::{tab_number, DIGIT_WINDOW};
        use std::time::{Duration, Instant};
        let t = Instant::now();
        let soon = t + Duration::from_millis(200);
        let late = t + DIGIT_WINDOW;
        assert_eq!(tab_number(None, 1, t, 20), Some(1));
        assert_eq!(tab_number(None, 0, t, 20), None, "a lone ⌘0 stays the font reset");
        assert_eq!(tab_number(Some((1, t)), 2, soon, 20), Some(12));
        assert_eq!(tab_number(Some((1, t)), 0, soon, 20), Some(10));
        assert_eq!(tab_number(Some((1, t)), 2, late, 20), Some(2), "too slow: just tab 2");
        assert_eq!(tab_number(Some((1, t)), 2, soon, 11), Some(2), "no tab 12: just tab 2");
        assert_eq!(tab_number(Some((1, t)), 0, soon, 9), None, "no tab 10: ⌘0 resets the font");
        assert_eq!(tab_number(Some((12, t)), 3, soon, 20), Some(3));
        assert_eq!(tab_number(Some((1, t)), 2, soon, 200), Some(12));
        assert_eq!(tab_number(Some((12, t)), 3, soon, 200), Some(123));
    }
    #[test]
    fn numbers_run_on_through_split_tabs() {
        use super::numbered_rows;
        // A split tab, a one-pane tab, another split tab: in the full
        // sidebar the second group's panes are 4 and 5, not 1 and 2 again.
        let leaves = [vec![10, 11], vec![20], vec![30, 31]];
        let rows = numbered_rows(&leaves, true);
        assert_eq!(rows, [(0, Some(10)), (0, Some(11)), (1, None), (2, Some(30)), (2, Some(31))]);
        // Compact or across the top, a number per tab.
        assert_eq!(numbered_rows(&leaves, false), [(0, None), (1, None), (2, None)]);
    }
    use super::*;

    #[test]
    fn marks_come_back_from_the_tabs_file_as_they_were_saved() {
        for mark in Mark::ALL {
            assert_eq!(Mark::from_code(mark.code()), Some(mark));
        }
        // The saved words are the file format: renaming one loses saved marks.
        assert_eq!(Mark::ALL.map(Mark::code), ["important", "waiting", "later"]);
        for code in ["", "Important", "LATER", " waiting", "done"] {
            assert_eq!(Mark::from_code(code), None, "{code:?}");
        }
    }

    #[test]
    fn only_important_tabs_are_not_set_aside() {
        assert!(!Mark::Important.aside());
        assert!(Mark::Waiting.aside());
        assert!(Mark::Later.aside());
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
    fn the_recap_waits_as_long_as_the_environment_says() {
        // Only this test sets TEMINO_RECAP_MINUTES, and while it's set the
        // settings file is never read.
        let idle = |value: &str| {
            std::env::set_var("TEMINO_RECAP_MINUTES", value);
            recap_idle()
        };
        assert_eq!(idle("5"), Duration::from_secs(300));
        assert_eq!(idle("0.5"), Duration::from_secs(30));
        assert_eq!(idle("0"), Duration::ZERO);
        // Less than nothing is nothing; nonsense is the default ten minutes.
        assert_eq!(idle("-3"), Duration::ZERO);
        assert_eq!(idle("soon"), Duration::from_secs(600));
        assert_eq!(idle(""), Duration::from_secs(600));
        std::env::remove_var("TEMINO_RECAP_MINUTES");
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
}
