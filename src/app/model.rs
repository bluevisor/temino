//! The window's tabs as plain data: which tabs there are, in what order,
//! which one shows, and the tree of panes in each. Nothing here draws,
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

/// A tab's name for as long as it's open. Its place in the list changes
/// under anything that outlives one pass of the loop (a press held, an
/// open menu, a rename, last frame's hit areas) whenever a tab opens,
/// closes or moves; those hold this and look the place up when they act.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct TabId(u64);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Axis {
    /// Side by side, divided by a vertical line.
    Row,
    /// Stacked, divided by a horizontal line.
    Column,
}

pub(super) enum Node {
    Leaf(u64),
    Split { axis: Axis, ratio: f32, first: Box<Node>, second: Box<Node> },
}

pub(super) struct Tab {
    pub(super) id: TabId,
    pub(super) root: Node,
    pub(super) focus: u64,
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
    fn first_pane(&self) -> u64 {
        let mut leaves = Vec::new();
        self.root.leaves(&mut leaves);
        leaves[0]
    }

    /// Takes pane `id` out of the tree, focus going to the first pane left
    /// if it was there. False, and nothing changed, when `id` is the
    /// tab's only pane: the tab goes with it, which is the caller's to do.
    fn take_pane(&mut self, id: u64) -> bool {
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
        Tabs { list: Vec::new(), active: 0, next_id: 1 }
    }

    /// A tab of one pane, not yet in the list.
    pub(super) fn tab(&mut self, pane: u64) -> Tab {
        self.tab_of_tree(Node::Leaf(pane), pane)
    }

    /// A tab of the panes in `root`, `focus` among them, not yet in the list.
    pub(super) fn tab_of_tree(&mut self, root: Node, focus: u64) -> Tab {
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

    /// The place of the tab pane `id` is in.
    pub(super) fn holding(&self, pane: u64) -> Option<usize> {
        self.list.iter().position(|tab| tab.root.contains(pane))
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
    pub(super) fn reveal(&mut self, pane: u64) -> bool {
        let Some(index) = self.holding(pane) else { return false };
        self.active = index;
        self.list[index].focus = pane;
        true
    }

    /// Takes pane `id` out of its tab, and the tab out of the list when
    /// that was its only pane. Then the tab after it comes up, or the one
    /// before when it was last; a tab closed above the current one leaves
    /// the current one current.
    pub(super) fn close_pane(&mut self, pane: u64) -> Closed {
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
        Closed::Tab { index, active_was, next: Some(self.active) }
    }

    /// Moves pane `id` out of the current tab: into the tab at `to`, on
    /// the right of what it shows, or (None) into a tab of its own just
    /// after this one. A tab it leaves empty closes, and the pane's new
    /// tab is then current. None, and nothing changed, when the pane isn't
    /// in the current tab, `to` is the current tab or no tab, or the pane
    /// is alone and would only get the tab it has.
    pub(super) fn move_pane(&mut self, pane: u64, to: Option<usize>) -> Option<Moved> {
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
            let tab = tabs.tab(pane);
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
                let panes = leaves.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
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
        assert!(tabs[index].root.split(focus, new, Axis::Row, false));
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
        tabs.close_pane(2);
        let tab = tabs.tab(9);
        let new = tab.id;
        tabs.add(tab);
        assert_eq!(tabs.index_of(ids[1]), None);
        assert!(!ids.contains(&new));
    }

    #[test]
    fn a_new_tab_opens_after_the_current_one_which_stays_current() {
        let mut tabs = tabs(3);
        let tab = tabs.tab(9);
        assert_eq!(tabs.add_after_active(tab), 1);
        assert_eq!(shape(&tabs), "[1] 9 2 3");
        assert!(tabs.select(3));
        let tab = tabs.tab(10);
        assert_eq!(tabs.add_after_active(tab), 4);
        assert_eq!(shape(&tabs), "1 9 2 [3] 10");
        // The first tab of a window.
        let mut none = Tabs::new();
        let tab = none.tab(1);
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
        assert_eq!(tabs.close_pane(1), Closed::Tab { index: 0, active_was: 2, next: Some(1) });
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
        assert_eq!(middle.close_pane(2), Closed::Tab { index: 1, active_was: 1, next: Some(1) });
        assert_eq!(shape(&middle), "1 [3]");
        // The current tab, last: the one before.
        let mut last = tabs(3);
        last.select(2);
        assert_eq!(last.close_pane(3), Closed::Tab { index: 2, active_was: 2, next: Some(1) });
        assert_eq!(shape(&last), "1 [2]");
        // A tab above the current one: the current one stays current.
        let mut above = tabs(3);
        above.select(2);
        assert_eq!(above.close_pane(1), Closed::Tab { index: 0, active_was: 2, next: Some(1) });
        assert_eq!(shape(&above), "2 [3]");
        // A tab below it: nothing about the current one changes.
        let mut below = tabs(3);
        assert_eq!(below.close_pane(3), Closed::Tab { index: 2, active_was: 0, next: Some(0) });
        assert_eq!(shape(&below), "[1] 2");
    }

    #[test]
    fn closing_the_last_tab_leaves_none() {
        let mut tabs = tabs(1);
        assert_eq!(tabs.close_pane(1), Closed::Tab { index: 0, active_was: 0, next: None });
        assert!(tabs.is_empty());
        assert_eq!(tabs.index_of(tabs.active_id()), None);
        assert_eq!(tabs.close_pane(1), Closed::Nothing);
    }

    #[test]
    fn closing_one_pane_of_a_split_tab_keeps_the_tab_and_moves_focus_off_it() {
        let mut tabs = tabs(2);
        split(&mut tabs, 1, 5);
        tabs[1].focus = 5;
        tabs[1].zoomed = true;
        assert_eq!(tabs.close_pane(5), Closed::Pane { tab: 1 });
        assert_eq!(shape(&tabs), "[1] 2");
        assert_eq!(tabs[1].focus, 2);
        assert!(!tabs[1].zoomed);
        // A pane that wasn't focused leaves the focus where it was.
        split(&mut tabs, 0, 6);
        assert_eq!(tabs.close_pane(6), Closed::Pane { tab: 0 });
        assert_eq!(tabs[0].focus, 1);
        assert_eq!(tabs.close_pane(77), Closed::Nothing);
    }

    #[test]
    fn revealing_a_pane_brings_its_tab_up_with_it_focused() {
        let mut tabs = tabs(3);
        split(&mut tabs, 2, 7);
        assert_eq!(tabs.holding(7), Some(2));
        assert!(tabs.reveal(7));
        assert_eq!(shape(&tabs), "1 2 [3,7]");
        assert_eq!(tabs[2].focus, 7);
        assert!(!tabs.reveal(99));
        assert_eq!(tabs.active(), 2);
    }

    #[test]
    fn a_pane_moved_to_another_tab_joins_it_on_the_right_focused() {
        let mut tabs = tabs(3);
        split(&mut tabs, 0, 4);
        assert_eq!(tabs.move_pane(4, Some(2)), Some(Moved { target: 2, emptied: false }));
        assert_eq!(shape(&tabs), "[1] 2 3,4");
        assert_eq!(tabs[2].focus, 4);
        // Its own tab, just after the one it left.
        split(&mut tabs, 0, 5);
        tabs[0].focus = 5;
        assert_eq!(tabs.move_pane(5, None), Some(Moved { target: 1, emptied: false }));
        assert_eq!(shape(&tabs), "[1] 5 2 3,4");
        assert_eq!(tabs[0].focus, 1);
    }

    #[test]
    fn a_tab_emptied_by_its_pane_moving_closes_and_the_panes_new_tab_is_current() {
        // To a tab below: the target's place is one less once the source is gone.
        let mut down = tabs(3);
        assert_eq!(down.move_pane(1, Some(2)), Some(Moved { target: 1, emptied: true }));
        assert_eq!(shape(&down), "2 [3,1]");
        // To a tab above.
        let mut up = tabs(3);
        up.select(2);
        assert_eq!(up.move_pane(3, Some(0)), Some(Moved { target: 0, emptied: true }));
        assert_eq!(shape(&up), "[1,3] 2");
    }

    #[test]
    fn a_pane_that_cant_move_stays_where_it_is() {
        let mut tabs = tabs(2);
        // Alone, to a tab of its own: it has one.
        assert_eq!(tabs.move_pane(1, None), None);
        // To its own tab, to no tab, or a pane of another tab.
        assert_eq!(tabs.move_pane(1, Some(0)), None);
        assert_eq!(tabs.move_pane(1, Some(2)), None);
        assert_eq!(tabs.move_pane(2, Some(0)), None);
        assert_eq!(shape(&tabs), "[1] 2");
    }
}
