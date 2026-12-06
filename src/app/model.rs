//! The window's tabs as plain data: which tabs there are, in what order,
//! which one shows, the tree of panes in each, and which pane has focus. Nothing here draws,
//! reads the pointer or talks to the platform, so all of it runs under
//! `cargo test` with no window. The app (the rest of `app/`) asks it to
//! change and acts on what it says happened: laying panes out, telling
//! programs about focus, saving.
//!
//! The list itself is private: tabs are added, taken out and reordered
//! only through `Tabs`, which keeps the current tab's place right as it
//! does. A tab's own fields are open to change in place.

use std::ops::{Deref, DerefMut, Index, IndexMut};
use std::time::Instant;

use super::Mark;
use crate::scene::Rect;
use crate::PaneId;

/// The Settings tab's one "pane": no shell, the settings page instead.
/// Shell panes and viewers count up from 1.
pub(super) const SETTINGS: PaneId = PaneId(0);

/// A tab's name for as long as it's open. Its place in the list changes
/// under anything that outlives one pass of the loop (a press held, an
/// open menu, a rename, last frame's hit areas) whenever a tab opens,
/// closes or moves; those hold this and look the place up when they act.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct TabId(u64);

impl TabId {
    /// The id as a plain number, for telling a remote which tab is which.
    pub(super) fn number(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Axis {
    /// Side by side, divided by a vertical line.
    Row,
    /// Stacked, divided by a horizontal line.
    Column,
}

/// A pane's place in a tree, by its number: what the tests build trees of.
#[cfg(test)]
pub(super) fn leaf(id: u64) -> Node {
    Node::Leaf(PaneId(id))
}

pub(super) enum Node {
    Leaf(PaneId),
    Split { axis: Axis, ratio: f32, first: Box<Node>, second: Box<Node> },
}

pub(super) struct Tab {
    pub(super) id: TabId,
    pub(super) root: Node,
    pub(super) focus: PaneId,
    /// The focused pane fills the tab (Command+Enter).
    pub(super) zoomed: bool,
    /// Set from the tab's menu; otherwise the tab shows its pane's title.
    pub(super) name: Option<String>,
    /// An entry of TAB_COLORS.
    pub(super) color: Option<usize>,
    pub(super) mark: Option<Mark>,
    /// When the mark was set, this run; a restored mark doesn't know.
    pub(super) marked_at: Option<Instant>,
}

impl Tab {
    /// The first pane of its tree, in reading order.
    fn first_pane(&self) -> PaneId {
        let mut leaves = Vec::new();
        self.root.leaves(&mut leaves);
        leaves[0]
    }

    /// Takes pane `id` out of the tree, focus going to the first pane left
    /// if it was there. False, and nothing changed, when `id` is the
    /// tab's only pane: the tab goes with it, which is the caller's to do.
    fn take_pane(&mut self, id: PaneId) -> bool {
        if !self.root.remove(id) {
            return false;
        }
        self.zoomed = false;
        if self.focus == id {
            self.focus = self.first_pane();
        }
        true
    }
}

/// What closing a pane did to the tabs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Closed {
    /// No tab had the pane.
    Nothing,
    /// The pane left the tab at this place, which stays.
    Pane { tab: usize },
    /// It was its tab's only pane: the tab that was at `index` is gone.
    /// `active_was` is the current tab's place before, and the tab at
    /// `next` is current now (None: that was the last tab).
    Tab { index: usize, active_was: usize, next: Option<usize> },
}

/// Where a pane moved between tabs ended up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Moved {
    /// The place of the tab the pane is in now.
    pub(super) target: usize,
    /// The tab it left had nothing else, and closed; the pane's new tab
    /// is then the current one.
    pub(super) emptied: bool,
}

/// The tabs, in order, and which is current.
pub(super) struct Tabs {
    list: Vec<Tab>,
    /// The current tab's place: inside the list whenever it isn't empty.
    active: usize,
    next_id: u64,
    /// The next pane's id: shells and viewers count up together.
    next_pane: PaneId,
    /// Which panes are built-in viewers (a file, a page, a picture), not
    /// shells.
    viewers: Vec<PaneId>,
    /// The pane focused before this one, for Command+` with nothing waiting.
    last_focus: Option<PaneId>,
    /// The pane focused when Settings was switched to, so closing it goes
    /// back there.
    settings_from: Option<PaneId>,
}

impl Deref for Tabs {
    type Target = [Tab];
    fn deref(&self) -> &[Tab] {
        &self.list
    }
}

impl DerefMut for Tabs {
    fn deref_mut(&mut self) -> &mut [Tab] {
        &mut self.list
    }
}

impl Index<usize> for Tabs {
    type Output = Tab;
    fn index(&self, index: usize) -> &Tab {
        &self.list[index]
    }
}

impl IndexMut<usize> for Tabs {
    fn index_mut(&mut self, index: usize) -> &mut Tab {
        &mut self.list[index]
    }
}

impl Tabs {
    pub(super) fn new() -> Tabs {
        Tabs {
            list: Vec::new(),
            active: 0,
            next_id: 1,
            next_pane: PaneId(1),
            viewers: Vec::new(),
            last_focus: None,
            settings_from: None,
        }
    }

    /// A tab of one pane, not yet in the list.
    pub(super) fn tab(&mut self, pane: PaneId) -> Tab {
        self.tab_of_tree(Node::Leaf(pane), pane)
    }

    /// A tab of the panes in `root`, `focus` among them, not yet in the list.
    pub(super) fn tab_of_tree(&mut self, root: Node, focus: PaneId) -> Tab {
        self.next_id += 1;
        Tab {
            id: TabId(self.next_id - 1),
            root,
            focus,
            zoomed: false,
            name: None,
            color: None,
            mark: None,
            marked_at: None,
        }
    }

    /// The current tab's place in the list.
    pub(super) fn active(&self) -> usize {
        self.active
    }

    /// The current tab, to change in place; None while there are no tabs.
    pub(super) fn current_mut(&mut self) -> Option<&mut Tab> {
        self.list.get_mut(self.active)
    }

    /// The current tab, to change in place. There is one whenever a
    /// window is up: it closes with its last tab.
    pub(super) fn active_mut(&mut self) -> &mut Tab {
        &mut self.list[self.active]
    }

    /// The current tab's id (no tab's, in the moment a window has none).
    pub(super) fn active_id(&self) -> TabId {
        self.list.get(self.active).map_or(TabId(0), |tab| tab.id)
    }

    /// Where tab `id` is in the list now, if it's still open.
    pub(super) fn index_of(&self, id: TabId) -> Option<usize> {
        self.list.iter().position(|tab| tab.id == id)
    }

    /// Where the tab a remote names by `TabId::number` is, if it's open.
    pub(super) fn numbered(&self, number: u64) -> Option<usize> {
        self.list.iter().position(|tab| tab.id.0 == number)
    }

    /// The place of the tab pane `id` is in.
    pub(super) fn holding(&self, pane: PaneId) -> Option<usize> {
        self.list.iter().position(|tab| tab.root.contains(pane))
    }

    // ---- panes ---------------------------------------------------------

    /// An id for a new pane, shell or viewer.
    pub(super) fn new_pane_id(&mut self) -> PaneId {
        let id = self.next_pane;
        self.next_pane = PaneId(id.0 + 1);
        id
    }

    /// The id the next new pane will get: any pane with this id or a
    /// higher one was opened after the asking.
    pub(super) fn next_pane_id(&self) -> PaneId {
        self.next_pane
    }

    /// An id for a new viewer: a pane like any other in a tab's tree,
    /// known not to be a shell.
    pub(super) fn new_viewer_id(&mut self) -> PaneId {
        let id = self.new_pane_id();
        self.viewers.push(id);
        id
    }

    pub(super) fn is_viewer(&self, pane: PaneId) -> bool {
        self.viewers.contains(&pane)
    }

    /// Whether a part of a tab has a shell pane in it, not only viewers.
    pub(super) fn has_shell(&self, node: &Node) -> bool {
        let mut leaves = Vec::new();
        node.leaves(&mut leaves);
        leaves.iter().any(|&id| !self.is_viewer(id))
    }

    /// Whether the tab at `index` is one the next launch reopens: not
    /// Settings, and not viewers alone.
    pub(super) fn is_saved(&self, index: usize) -> bool {
        self.list.get(index).is_some_and(|tab| tab.focus != SETTINGS && self.has_shell(&tab.root))
    }

    /// Every shell pane of the tabs that are saved, tab by tab in reading
    /// order: a pane's number here is its number in what's saved.
    pub(super) fn saved_panes(&self) -> Vec<PaneId> {
        let mut leaves = Vec::new();
        for index in (0..self.list.len()).filter(|&index| self.is_saved(index)) {
            self.list[index].root.leaves(&mut leaves);
        }
        leaves.retain(|&id| !self.is_viewer(id));
        leaves
    }

    // ---- focus ---------------------------------------------------------

    /// The pane with focus: the current tab's.
    pub(super) fn focused(&self) -> Option<PaneId> {
        self.list.get(self.active).map(|tab| tab.focus)
    }

    /// Gives pane `id` of the current tab the focus. False, and nothing
    /// changed, when the current tab has no such pane.
    pub(super) fn focus(&mut self, pane: PaneId) -> bool {
        match self.list.get_mut(self.active) {
            Some(tab) if tab.root.contains(pane) => {
                tab.focus = pane;
                true
            }
            _ => false,
        }
    }

    /// The pane `delta` after the focused one in the current tab's reading
    /// order, going round at the ends.
    pub(super) fn focus_step(&self, delta: i32) -> Option<PaneId> {
        let tab = self.list.get(self.active)?;
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        let at = leaves.iter().position(|&id| id == tab.focus).unwrap_or(0) as i32;
        Some(leaves[(at + delta).rem_euclid(leaves.len() as i32) as usize])
    }

    /// Notes that focus left pane `before`, for `focus_back`.
    pub(super) fn focus_left(&mut self, before: PaneId) {
        self.last_focus = Some(before);
    }

    /// The shell pane focused before this one, if it's still open.
    pub(super) fn focus_back(&self) -> Option<PaneId> {
        let last = self.last_focus.filter(|&id| Some(id) != self.focused())?;
        (last != SETTINGS && !self.is_viewer(last) && self.holding(last).is_some()).then_some(last)
    }

    /// Splits the current tab at pane `at`: `new` goes after it along
    /// `axis` (right or below), or before it. False when `at` isn't there.
    pub(super) fn split(&mut self, at: PaneId, new: PaneId, axis: Axis, before: bool) -> bool {
        let Some(tab) = self.list.get_mut(self.active) else { return false };
        if !tab.root.split(at, new, axis, before) {
            return false;
        }
        tab.zoomed = false;
        true
    }

    /// Lets the focused pane fill the current tab, or puts the others
    /// back. A tab of one pane has nothing to zoom.
    pub(super) fn toggle_zoom(&mut self) {
        if let Some(tab) = self.list.get_mut(self.active) {
            let mut leaves = Vec::new();
            tab.root.leaves(&mut leaves);
            tab.zoomed = !tab.zoomed && leaves.len() > 1;
        }
    }

    // ---- tabs ----------------------------------------------------------

    /// Makes the tab at `index` current, as `select` does. `before` is
    /// the pane that had focus: going to Settings from anywhere else, it's
    /// remembered as where closing Settings goes back to.
    pub(super) fn select_from(&mut self, index: usize, before: Option<PaneId>) -> bool {
        if self.list.get(index).is_some_and(|tab| tab.focus == SETTINGS) && before != Some(SETTINGS) {
            self.settings_from = before;
        }
        self.select(index)
    }

    /// Makes the tab at `index` current. False when there's none there.
    pub(super) fn select(&mut self, index: usize) -> bool {
        if index >= self.list.len() {
            return false;
        }
        self.active = index;
        true
    }

    /// Adds `tab` at the end; the current tab stays current. Its place.
    pub(super) fn add(&mut self, tab: Tab) -> usize {
        self.list.push(tab);
        self.list.len() - 1
    }

    /// Adds `tab` just after the current one, which stays current. Its place.
    pub(super) fn add_after_active(&mut self, tab: Tab) -> usize {
        let at = (self.active + 1).min(self.list.len());
        self.list.insert(at, tab);
        at
    }

    /// Moves the tab at `from` to place `to`; the current tab stays
    /// current. False, and nothing moved, when either is outside the list.
    pub(super) fn move_to(&mut self, from: usize, to: usize) -> bool {
        if from >= self.list.len() || to >= self.list.len() {
            return false;
        }
        let tab = self.list.remove(from);
        self.list.insert(to, tab);
        self.active = moved_place(self.active, from, to);
        true
    }

    /// Makes the tab pane `id` is in current, with that pane focused.
    pub(super) fn reveal(&mut self, pane: PaneId) -> bool {
        let Some(index) = self.holding(pane) else { return false };
        self.active = index;
        self.list[index].focus = pane;
        true
    }

    /// Takes pane `id` out of its tab, and the tab out of the list when
    /// that was its only pane. Then the tab after it comes up, or the one
    /// before when it was last; a tab closed above the current one leaves
    /// the current one current. Settings closed while showing goes back
    /// to where it was opened from instead.
    pub(super) fn close_pane(&mut self, pane: PaneId) -> Closed {
        self.viewers.retain(|&id| id != pane);
        let Some(index) = self.holding(pane) else { return Closed::Nothing };
        if self.list[index].take_pane(pane) {
            return Closed::Pane { tab: index };
        }
        self.list.remove(index);
        let active_was = self.active;
        if self.list.is_empty() {
            self.active = 0;
            return Closed::Tab { index, active_was, next: None };
        }
        if index < self.active || self.active >= self.list.len() {
            self.active = self.active.saturating_sub(1).min(self.list.len() - 1);
        }
        // Closing Settings while it's showing goes back to the tab it was
        // opened from, if that pane is still somewhere.
        if pane == SETTINGS {
            let from = self.settings_from.take().filter(|_| index == active_was);
            if let Some(back) = from.and_then(|pane| self.holding(pane)) {
                self.active = back;
            }
        }
        Closed::Tab { index, active_was, next: Some(self.active) }
    }

    /// Moves pane `id` out of the current tab: into the tab at `to`, on
    /// the right of what it shows, or (None) into a tab of its own just
    /// after this one. A tab it leaves empty closes, and the pane's new
    /// tab is then current. None, and nothing changed, when the pane isn't
    /// in the current tab, `to` is the current tab or no tab, or the pane
    /// is alone and would only get the tab it has.
    pub(super) fn move_pane(&mut self, pane: PaneId, to: Option<usize>) -> Option<Moved> {
        let from = self.active;
        let count = self.list.len();
        let source = self.list.get_mut(from)?;
        if !source.root.contains(pane) || to.is_some_and(|to| to == from || to >= count) {
            return None;
        }
        let emptied = !source.take_pane(pane);
        if emptied && to.is_none() {
            return None;
        }
        let mut target = match to {
            Some(to) => {
                let tab = &mut self.list[to];
                let rest = std::mem::replace(&mut tab.root, Node::Leaf(pane));
                tab.root = Node::Split {
                    axis: Axis::Row,
                    ratio: 0.5,
                    first: Box::new(rest),
                    second: Box::new(Node::Leaf(pane)),
                };
                tab.zoomed = false;
                tab.focus = pane;
                to
            }
            None => {
                let tab = self.tab(pane);
                self.list.insert(from + 1, tab);
                from + 1
            }
        };
        if emptied {
            self.list.remove(from);
            if target > from {
                target -= 1;
            }
            // The tab that was showing is gone: the moved pane's is now.
            self.active = target;
        }
        Some(Moved { target, emptied })
    }
}

/// The pane nearest to `from` in direction (`dx`, `dy`), of the `panes`
/// laid out at their rects: the one closest along the direction, a pane
/// off to the side counting as twice as far. `focus` itself is not one.
pub(super) fn nearest(panes: &[(PaneId, Rect)], focus: PaneId, from: Rect, dx: f32, dy: f32) -> Option<PaneId> {
    let (cx, cy) = (from.x + from.w / 2.0, from.y + from.h / 2.0);
    panes
        .iter()
        .filter(|(id, _)| *id != focus)
        .filter_map(|&(id, r)| {
            let (px, py) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            let along = (px - cx) * dx + (py - cy) * dy;
            let across = ((px - cx) * dy).abs() + ((py - cy) * dx).abs();
            (along > 0.0).then_some((id, along + 2.0 * across))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

/// Where the tab at `index` is after the one at `from` moved to `to`.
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
    use super::*;

    /// Tabs of one pane each, panes numbered from 1, the first current.
    fn tabs(count: u64) -> Tabs {
        let mut tabs = Tabs::new();
        for pane in 1..=count {
            let tab = tabs.tab(PaneId(pane));
            tabs.add(tab);
        }
        tabs
    }

    /// The tabs' panes, tab by tab: `[1] 2 3,4` (the current tab in brackets).
    fn shape(tabs: &Tabs) -> String {
        let each: Vec<String> = tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let mut leaves = Vec::new();
                tab.root.leaves(&mut leaves);
                let panes = leaves.iter().map(PaneId::to_string).collect::<Vec<_>>().join(",");
                if index == tabs.active() {
                    format!("[{panes}]")
                } else {
                    panes
                }
            })
            .collect();
        each.join(" ")
    }

    fn split(tabs: &mut Tabs, index: usize, new: u64) {
        let focus = tabs[index].focus;
        assert!(tabs[index].root.split(focus, PaneId(new), Axis::Row, false));
    }

    #[test]
    fn tabs_keep_their_place_around_one_moved() {
        // 0 1 2 3 4, tab 1 dragged to place 3: 0 2 3 1 4.
        assert_eq!([0, 1, 2, 3, 4].map(|i| moved_place(i, 1, 3)), [0, 3, 1, 2, 4]);
        // And back: tab 3 dragged to place 1.
        assert_eq!([0, 1, 2, 3, 4].map(|i| moved_place(i, 3, 1)), [0, 2, 3, 1, 4]);
        assert_eq!([0, 1, 2].map(|i| moved_place(i, 1, 1)), [0, 1, 2]);
    }

    #[test]
    fn every_tab_has_an_id_of_its_own_that_follows_it() {
        let mut tabs = tabs(4);
        let ids: Vec<TabId> = tabs.iter().map(|tab| tab.id).collect();
        for (index, id) in ids.iter().enumerate() {
            assert_eq!(tabs.index_of(*id), Some(index));
            assert_eq!(ids.iter().filter(|other| *other == id).count(), 1);
        }
        assert!(tabs.move_to(0, 3));
        assert_eq!(tabs.index_of(ids[0]), Some(3));
        assert_eq!(tabs.index_of(ids[3]), Some(2));
        // A tab opened after one closed doesn't take the closed one's id.
        tabs.close_pane(PaneId(2));
        let tab = tabs.tab(PaneId(9));
        let new = tab.id;
        tabs.add(tab);
        assert_eq!(tabs.index_of(ids[1]), None);
        assert!(!ids.contains(&new));
    }

    #[test]
    fn a_new_tab_opens_after_the_current_one_which_stays_current() {
        let mut tabs = tabs(3);
        let tab = tabs.tab(PaneId(9));
        assert_eq!(tabs.add_after_active(tab), 1);
        assert_eq!(shape(&tabs), "[1] 9 2 3");
        assert!(tabs.select(3));
        let tab = tabs.tab(PaneId(10));
        assert_eq!(tabs.add_after_active(tab), 4);
        assert_eq!(shape(&tabs), "1 9 2 [3] 10");
        // The first tab of a window.
        let mut none = Tabs::new();
        let tab = none.tab(PaneId(1));
        assert_eq!(none.add_after_active(tab), 0);
        assert_eq!(shape(&none), "[1]");
    }

    #[test]
    fn a_moved_tab_leaves_the_current_tab_current() {
        let mut tabs = tabs(4);
        assert!(tabs.select(1));
        assert!(tabs.move_to(3, 0));
        assert_eq!(shape(&tabs), "4 1 [2] 3");
        // The current tab itself, dragged.
        assert!(tabs.move_to(2, 0));
        assert_eq!(shape(&tabs), "[2] 4 1 3");
    }

    #[test]
    fn selecting_or_moving_a_tab_that_isnt_there_changes_nothing() {
        let mut tabs = tabs(3);
        assert!(!tabs.select(3));
        assert!(!tabs.move_to(3, 0));
        assert!(!tabs.move_to(0, 3));
        assert_eq!(shape(&tabs), "[1] 2 3");
    }

    /// The crash this model was split out to make testable: a press held
    /// on the last tab while another tab's shell exits, then a drag.
    #[test]
    fn a_tab_held_while_another_closes_is_still_found_and_a_closed_one_is_not() {
        let mut tabs = tabs(3);
        assert!(tabs.select(2));
        let held = tabs.active_id();
        let closing = tabs[0].id;
        // The first tab's shell exits under the press.
        assert_eq!(tabs.close_pane(PaneId(1)), Closed::Tab { index: 0, active_was: 2, next: Some(1) });
        assert_eq!(shape(&tabs), "2 [3]");
        // The held tab is at a new place: the drag moves it, not a tab
        // past the end of the list.
        let index = tabs.index_of(held).unwrap();
        assert_eq!(index, 1);
        assert!(tabs.move_to(index, 0));
        assert_eq!(shape(&tabs), "[3] 2");
        // The place the press began at is no tab's now, and the closed
        // tab is nowhere.
        assert!(!tabs.move_to(2, 0));
        assert_eq!(tabs.index_of(closing), None);
    }

    #[test]
    fn closing_a_tab_brings_up_the_one_after_or_the_one_before_the_last() {
        // The current tab, in the middle: the one after takes its place.
        let mut middle = tabs(3);
        middle.select(1);
        assert_eq!(middle.close_pane(PaneId(2)), Closed::Tab { index: 1, active_was: 1, next: Some(1) });
        assert_eq!(shape(&middle), "1 [3]");
        // The current tab, last: the one before.
        let mut last = tabs(3);
        last.select(2);
        assert_eq!(last.close_pane(PaneId(3)), Closed::Tab { index: 2, active_was: 2, next: Some(1) });
        assert_eq!(shape(&last), "1 [2]");
        // A tab above the current one: the current one stays current.
        let mut above = tabs(3);
        above.select(2);
        assert_eq!(above.close_pane(PaneId(1)), Closed::Tab { index: 0, active_was: 2, next: Some(1) });
        assert_eq!(shape(&above), "2 [3]");
        // A tab below it: nothing about the current one changes.
        let mut below = tabs(3);
        assert_eq!(below.close_pane(PaneId(3)), Closed::Tab { index: 2, active_was: 0, next: Some(0) });
        assert_eq!(shape(&below), "[1] 2");
    }

    #[test]
    fn closing_the_last_tab_leaves_none() {
        let mut tabs = tabs(1);
        assert_eq!(tabs.close_pane(PaneId(1)), Closed::Tab { index: 0, active_was: 0, next: None });
        assert!(tabs.is_empty());
        assert_eq!(tabs.index_of(tabs.active_id()), None);
        assert_eq!(tabs.close_pane(PaneId(1)), Closed::Nothing);
    }

    #[test]
    fn closing_one_pane_of_a_split_tab_keeps_the_tab_and_moves_focus_off_it() {
        let mut tabs = tabs(2);
        split(&mut tabs, 1, 5);
        tabs[1].focus = PaneId(5);
        tabs[1].zoomed = true;
        assert_eq!(tabs.close_pane(PaneId(5)), Closed::Pane { tab: 1 });
        assert_eq!(shape(&tabs), "[1] 2");
        assert_eq!(tabs[1].focus, PaneId(2));
        assert!(!tabs[1].zoomed);
        // A pane that wasn't focused leaves the focus where it was.
        split(&mut tabs, 0, 6);
        assert_eq!(tabs.close_pane(PaneId(6)), Closed::Pane { tab: 0 });
        assert_eq!(tabs[0].focus, PaneId(1));
        assert_eq!(tabs.close_pane(PaneId(77)), Closed::Nothing);
    }

    #[test]
    fn revealing_a_pane_brings_its_tab_up_with_it_focused() {
        let mut tabs = tabs(3);
        split(&mut tabs, 2, 7);
        assert_eq!(tabs.holding(PaneId(7)), Some(2));
        assert!(tabs.reveal(PaneId(7)));
        assert_eq!(shape(&tabs), "1 2 [3,7]");
        assert_eq!(tabs[2].focus, PaneId(7));
        assert!(!tabs.reveal(PaneId(99)));
        assert_eq!(tabs.active(), 2);
    }

    #[test]
    fn a_pane_moved_to_another_tab_joins_it_on_the_right_focused() {
        let mut tabs = tabs(3);
        split(&mut tabs, 0, 4);
        assert_eq!(tabs.move_pane(PaneId(4), Some(2)), Some(Moved { target: 2, emptied: false }));
        assert_eq!(shape(&tabs), "[1] 2 3,4");
        assert_eq!(tabs[2].focus, PaneId(4));
        // Its own tab, just after the one it left.
        split(&mut tabs, 0, 5);
        tabs[0].focus = PaneId(5);
        assert_eq!(tabs.move_pane(PaneId(5), None), Some(Moved { target: 1, emptied: false }));
        assert_eq!(shape(&tabs), "[1] 5 2 3,4");
        assert_eq!(tabs[0].focus, PaneId(1));
    }

    #[test]
    fn a_tab_emptied_by_its_pane_moving_closes_and_the_panes_new_tab_is_current() {
        // To a tab below: the target's place is one less once the source is gone.
        let mut down = tabs(3);
        assert_eq!(down.move_pane(PaneId(1), Some(2)), Some(Moved { target: 1, emptied: true }));
        assert_eq!(shape(&down), "2 [3,1]");
        // To a tab above.
        let mut up = tabs(3);
        up.select(2);
        assert_eq!(up.move_pane(PaneId(3), Some(0)), Some(Moved { target: 0, emptied: true }));
        assert_eq!(shape(&up), "[1,3] 2");
    }

    #[test]
    fn panes_and_viewers_are_numbered_together_and_never_twice() {
        let mut tabs = Tabs::new();
        assert_eq!(tabs.next_pane_id(), 1);
        let ids = [tabs.new_pane_id(), tabs.new_viewer_id(), tabs.new_pane_id()];
        assert_eq!(ids, [1, 2, 3]);
        assert_eq!(tabs.next_pane_id(), 4);
        assert!(tabs.is_viewer(PaneId(2)));
        assert!(!tabs.is_viewer(PaneId(1)) && !tabs.is_viewer(PaneId(3)) && !tabs.is_viewer(SETTINGS));
    }

    #[test]
    fn a_closed_viewer_is_no_longer_one() {
        let mut tabs = Tabs::new();
        let (shell, viewer) = (tabs.new_pane_id(), tabs.new_viewer_id());
        let tab = tabs.tab(shell);
        tabs.add(tab);
        assert!(tabs.split(shell, viewer, Axis::Row, false));
        assert_eq!(tabs.close_pane(viewer), Closed::Pane { tab: 0 });
        assert!(!tabs.is_viewer(viewer));
    }

    #[test]
    fn only_shells_of_tabs_that_come_back_are_saved_in_reading_order() {
        // [shell 1 | viewer 2] [viewer 3] [Settings] [shell 4 | shell 5]
        let mut tabs = Tabs::new();
        let ids =
            [tabs.new_pane_id(), tabs.new_viewer_id(), tabs.new_viewer_id(), tabs.new_pane_id(), tabs.new_pane_id()];
        assert_eq!(ids, [1, 2, 3, 4, 5]);
        for pane in [PaneId(1), PaneId(3), SETTINGS, PaneId(4)] {
            let tab = tabs.tab(pane);
            tabs.add(tab);
        }
        split(&mut tabs, 0, 2);
        split(&mut tabs, 3, 5);
        assert_eq!([0, 1, 2, 3, 4].map(|index| tabs.is_saved(index)), [true, false, false, true, false]);
        assert_eq!(tabs.saved_panes(), [1, 4, 5]);
        assert!(tabs.has_shell(&tabs[0].root));
        assert!(!tabs.has_shell(&tabs[1].root));
        // The shell closed, its tab is a viewer alone and isn't saved.
        assert_eq!(tabs.close_pane(PaneId(1)), Closed::Pane { tab: 0 });
        assert_eq!(tabs.saved_panes(), [4, 5]);
    }

    #[test]
    fn focus_goes_only_to_a_pane_of_the_current_tab() {
        let mut tabs = tabs(2);
        split(&mut tabs, 0, 3);
        assert_eq!(tabs.focused(), Some(PaneId(1)));
        assert!(tabs.focus(PaneId(3)));
        assert_eq!(tabs.focused(), Some(PaneId(3)));
        // Another tab's pane, or no pane at all.
        assert!(!tabs.focus(PaneId(2)));
        assert!(!tabs.focus(PaneId(99)));
        assert_eq!(tabs.focused(), Some(PaneId(3)));
        assert_eq!(Tabs::new().focused(), None);
        assert!(!Tabs::new().focus(PaneId(1)));
    }

    #[test]
    fn stepping_focus_goes_round_the_current_tabs_panes() {
        let mut tabs = tabs(1);
        assert_eq!(tabs.focus_step(1), Some(PaneId(1)));
        split(&mut tabs, 0, 2);
        tabs.focus(PaneId(2));
        split(&mut tabs, 0, 3);
        // Reading order 1, 2, 3; focus on 2.
        assert_eq!(tabs.focus_step(1), Some(PaneId(3)));
        assert_eq!(tabs.focus_step(-1), Some(PaneId(1)));
        tabs.focus(PaneId(3));
        assert_eq!(tabs.focus_step(1), Some(PaneId(1)));
        tabs.focus(PaneId(1));
        assert_eq!(tabs.focus_step(-1), Some(PaneId(3)));
        assert_eq!(Tabs::new().focus_step(1), None);
    }

    #[test]
    fn going_back_finds_the_shell_focus_left_if_its_still_open() {
        let mut tabs = Tabs::new();
        let (first, second, viewer) = (tabs.new_pane_id(), tabs.new_pane_id(), tabs.new_viewer_id());
        for pane in [first, second, viewer] {
            let tab = tabs.tab(pane);
            tabs.add(tab);
        }
        assert_eq!(tabs.focus_back(), None);
        tabs.select(1);
        tabs.focus_left(first);
        assert_eq!(tabs.focus_back(), Some(first));
        // Not the pane focus is on, a viewer, or Settings.
        tabs.focus_left(second);
        assert_eq!(tabs.focus_back(), None);
        tabs.focus_left(viewer);
        assert_eq!(tabs.focus_back(), None);
        tabs.focus_left(SETTINGS);
        assert_eq!(tabs.focus_back(), None);
        // Nor one closed since.
        tabs.focus_left(first);
        tabs.close_pane(first);
        assert_eq!(tabs.focus_back(), None);
    }

    #[test]
    fn a_split_puts_the_new_pane_beside_the_one_named_and_ends_a_zoom() {
        let mut tabs = tabs(1);
        tabs[0].zoomed = true;
        assert!(tabs.split(PaneId(1), PaneId(2), Axis::Column, true));
        assert_eq!(shape(&tabs), "[2,1]");
        assert!(!tabs[0].zoomed);
        // Focus stays where it was: giving it to the new pane is the caller's.
        assert_eq!(tabs.focused(), Some(PaneId(1)));
        assert!(!tabs.split(PaneId(9), PaneId(3), Axis::Row, false));
        assert_eq!(shape(&tabs), "[2,1]");
    }

    #[test]
    fn only_a_tab_of_several_panes_zooms() {
        let mut tabs = tabs(1);
        tabs.toggle_zoom();
        assert!(!tabs[0].zoomed);
        split(&mut tabs, 0, 2);
        tabs.toggle_zoom();
        assert!(tabs[0].zoomed);
        tabs.toggle_zoom();
        assert!(!tabs[0].zoomed);
    }

    /// Three tabs and Settings after them, opened from the tab at `from`.
    fn with_settings(from: usize) -> Tabs {
        let mut tabs = tabs(3);
        tabs.select(from);
        let before = tabs.focused();
        let tab = tabs.tab(SETTINGS);
        let index = tabs.add(tab);
        assert!(tabs.select_from(index, before));
        tabs
    }

    #[test]
    fn closing_settings_goes_back_to_the_tab_it_was_opened_from() {
        let mut tabs = with_settings(0);
        assert_eq!(shape(&tabs), "1 2 3 [0]");
        assert_eq!(tabs.close_pane(SETTINGS), Closed::Tab { index: 3, active_was: 3, next: Some(0) });
        assert_eq!(shape(&tabs), "[1] 2 3");
    }

    #[test]
    fn closing_settings_from_elsewhere_or_after_its_origin_closed_goes_nowhere_special() {
        // Closed (from its row's ×) while another tab shows: that tab stays.
        let mut away = with_settings(0);
        away.select_from(1, Some(SETTINGS));
        assert_eq!(away.close_pane(SETTINGS), Closed::Tab { index: 3, active_was: 1, next: Some(1) });
        assert_eq!(shape(&away), "1 [2] 3");
        // The tab it was opened from closed meanwhile: the one before Settings.
        let mut gone = with_settings(0);
        assert_eq!(gone.close_pane(PaneId(1)), Closed::Tab { index: 0, active_was: 3, next: Some(2) });
        assert_eq!(gone.close_pane(SETTINGS), Closed::Tab { index: 2, active_was: 2, next: Some(1) });
        assert_eq!(shape(&gone), "2 [3]");
        // Opened again from Settings itself, where it came from is kept.
        let mut again = with_settings(1);
        again.select_from(3, Some(SETTINGS));
        assert_eq!(again.close_pane(SETTINGS), Closed::Tab { index: 3, active_was: 3, next: Some(1) });
    }

    #[test]
    fn the_nearest_pane_is_the_one_straight_ahead() {
        let rect = |x: f32, y: f32| Rect::new(x, y, 100.0, 100.0);
        // 1 2
        // 3 4   and 5 far to the right of 2.
        let panes = [
            (1, rect(0.0, 0.0)),
            (2, rect(100.0, 0.0)),
            (3, rect(0.0, 100.0)),
            (4, rect(100.0, 100.0)),
            (5, rect(400.0, 0.0)),
        ];
        let panes = panes.map(|(id, rect)| (PaneId(id), rect));
        let from = |id: u64| panes.iter().find(|(pane, _)| *pane == id).unwrap().1;
        assert_eq!(nearest(&panes, PaneId(1), from(1), 1.0, 0.0), Some(PaneId(2)));
        assert_eq!(nearest(&panes, PaneId(1), from(1), 0.0, 1.0), Some(PaneId(3)));
        assert_eq!(nearest(&panes, PaneId(4), from(4), -1.0, 0.0), Some(PaneId(3)));
        assert_eq!(nearest(&panes, PaneId(4), from(4), 0.0, -1.0), Some(PaneId(2)));
        assert_eq!(nearest(&panes, PaneId(2), from(2), 1.0, 0.0), Some(PaneId(5)));
        // Nothing lies that way.
        assert_eq!(nearest(&panes, PaneId(1), from(1), -1.0, 0.0), None);
        assert_eq!(nearest(&panes, PaneId(1), from(1), 0.0, -1.0), None);
        assert_eq!(nearest(&[], PaneId(1), from(1), 1.0, 0.0), None);
    }

    #[test]
    fn a_pane_that_cant_move_stays_where_it_is() {
        let mut tabs = tabs(2);
        // Alone, to a tab of its own: it has one.
        assert_eq!(tabs.move_pane(PaneId(1), None), None);
        // To its own tab, to no tab, or a pane of another tab.
        assert_eq!(tabs.move_pane(PaneId(1), Some(0)), None);
        assert_eq!(tabs.move_pane(PaneId(1), Some(2)), None);
        assert_eq!(tabs.move_pane(PaneId(2), Some(0)), None);
        assert_eq!(shape(&tabs), "[1] 2");
    }
}
