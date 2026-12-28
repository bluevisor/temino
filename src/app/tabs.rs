use super::*;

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
fn numbered_rows(leaves: &[Vec<PaneId>], by_pane: bool) -> Vec<(usize, Option<PaneId>)> {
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
        let before = self.focused_id();
        self.show_tab(index, before, self.tabs.active());
    }
    /// Makes the tab at `index` the one showing. `before` is the pane that
    /// had focus and `was` the place of the tab that showed, both as they
    /// were before whatever led here (a tab closing, say) changed them.
    pub(super) fn show_tab(&mut self, index: usize, before: Option<PaneId>, was: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if index != was {
            self.titles.entry(self.tabs[index].id).or_default().recheck = true;
            self.dirty = true;
        }
        self.tabs.select_from(index, before);
        self.relayout();
        self.focus_moved(before);
    }
    /// The full sidebar lists a split tab's panes, a row and a number apiece.
    pub(super) fn lists_panes(&self) -> bool {
        self.prefs.strip == TabStrip::Left && !self.prefs.compact
    }
    /// The tab list's rows in order, as `numbered_rows` gives them: the
    /// numbers the sidebar shows and ⌘-digits pick, from 1 at the start.
    pub(super) fn tab_rows(&self) -> Vec<(usize, Option<PaneId>)> {
        let leaves: Vec<Vec<PaneId>> = self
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
            Some(&(index, Some(id))) if index == self.tabs.active() => self.set_focus(id),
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
        self.prefs.tab_list = Some(visible);
        self.relayout();
        if !visible {
            self.ctx.show_toast(&format!("Tabs hidden · {} shows them", Command::ToggleTabList.shown()));
        }
    }
    /// ⌘\: the sidebar between compact (numbers only) and full, as its
    /// button at the bottom does; a hidden one comes back.
    pub(super) fn toggle_compact(&mut self) {
        if self.prefs.strip != TabStrip::Left {
            return;
        }
        if !self.tab_list_visible() {
            self.prefs.tab_list = Some(true);
        }
        self.set_compact(!self.prefs.compact);
    }
    pub(super) fn step_tab(&mut self, delta: i32) {
        let n = self.tabs.len() as i32;
        if n > 1 {
            self.switch_tab((self.tabs.active() as i32 + delta).rem_euclid(n) as usize);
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
    pub(super) fn tab_of(&self, id: PaneId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| {
            let mut leaves = Vec::new();
            tab.root.leaves(&mut leaves);
            leaves.contains(&id)
        })
    }
    /// The mark on the tab holding pane `id`.
    pub(super) fn mark_of(&self, id: PaneId) -> Option<Mark> {
        self.tab_of(id).and_then(|tab| tab.mark)
    }
    /// What the mark on pane `id`'s tab adds to its recap.
    pub(super) fn mark_note(&self, id: PaneId, now: Instant) -> Option<MarkNote> {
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
        if !self.tabs.move_to(from, to) {
            return;
        }
        // Every tab between the two ends moved; each slides over from where
        // it shows now.
        let now = Instant::now();
        for tab in self.tabs.iter().take(from.max(to) + 1).skip(from.min(to)) {
            let slide = self.view.slides.entry(tab.id).or_default();
            slide.from = slide.shown.map(|at| (at, now));
        }
    }
    /// Opens `tab` just after the current one, the tabs below sliding down
    /// to make room, and switches to it.
    pub(super) fn open_tab(&mut self, tab: Tab) {
        let at = self.tabs.add_after_active(tab);
        // The tabs it pushed down slide from where they show now (the new
        // one has been nowhere yet).
        let now = Instant::now();
        for tab in self.tabs.iter().skip(at) {
            let slide = self.view.slides.entry(tab.id).or_default();
            slide.from = slide.shown.map(|at| (at, now));
        }
        self.switch_tab(at);
    }
    pub(super) fn open_tab_menu(&mut self, tab: usize, x: f32, y: f32) {
        self.finish_rename();
        let Some(id) = self.tabs.get(tab).map(|tab| tab.id) else { return };
        self.switch_tab(tab);
        self.open_modal(Modal::Menu(TabMenu { tab: id, x, y, kind: MenuKind::Tab, opened: Instant::now() }));
    }
    pub(super) fn menu_action(&mut self, tab: TabId, action: MenuAction) {
        self.take_menu();
        // The tab the menu was opened on, where it is now. Gone (its
        // shell exited under the open menu), what acts on it does nothing.
        let on_tab = matches!(
            action,
            MenuAction::Rename
                | MenuAction::RenamePane
                | MenuAction::AutoName
                | MenuAction::AutoPaneName
                | MenuAction::Color(_)
                | MenuAction::Mark(_)
                | MenuAction::Close
                | MenuAction::CloseOthers
        );
        let index = self.tabs.index_of(tab);
        if on_tab && index.is_none() {
            return;
        }
        let index = index.unwrap_or(self.tabs.active());
        match action {
            MenuAction::Rename => self.start_rename(index),
            MenuAction::RenamePane => self.start_pane_rename(index, self.tabs[index].focus),
            MenuAction::AutoName => self.set_name(tab, None, None),
            MenuAction::AutoPaneName => self.set_name(tab, Some(self.tabs[index].focus), None),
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
                    if let Some(index) = self.tabs.index_of(other) {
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
                self.settings.page.to_remote = true;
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
    /// The tab holding pane `id`, by index.
    pub(super) fn tab_index_of(&self, id: PaneId) -> Option<usize> {
        self.tabs.holding(id)
    }
    /// Pane `id` of this window, as a notification about it says: a click
    /// opens it.
    fn notify_source(&self, id: PaneId) -> crate::notify::Source {
        crate::notify::Source { window: platform::window_no(), pane: Some(id.0) }
    }
    /// Desktop notifications programs asked for, for the panes you can't
    /// see right now (another tab, or the window isn't in front); titled
    /// with the tab when the program gave no title.
    pub(super) fn show_notifications(&mut self) {
        for (id, title, body) in std::mem::take(&mut self.ctx.notifications) {
            let Some(tab) = self.tab_index_of(id) else { continue };
            if self.focused && tab == self.tabs.active() {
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
                let seen = index == self.tabs.active() && self.focused;
                let panes = self.panes.iter_mut().filter(|pane| leaves.contains(&pane.id));
                panes
                    .filter_map(|pane| {
                        if seen {
                            pane.agent_seen();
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
            self.view.animation_at = Some(self.view.animation_at.map_or(at, |a| a.min(at)));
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

#[cfg(test)]
mod tests {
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
        let leaves = [vec![10, 11], vec![20], vec![30, 31]].map(|tab| tab.into_iter().map(PaneId).collect::<Vec<_>>());
        let rows = |by_pane| -> Vec<(usize, Option<u64>)> {
            numbered_rows(&leaves, by_pane).into_iter().map(|(tab, pane)| (tab, pane.map(|id| id.0))).collect()
        };
        assert_eq!(rows(true), [(0, Some(10)), (0, Some(11)), (1, None), (2, Some(30)), (2, Some(31))]);
        // Compact or across the top, a number per tab.
        assert_eq!(rows(false), [(0, None), (1, None), (2, None)]);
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
}
