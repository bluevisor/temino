//! The whole window, run with no GPU: real panes with real shells, the
//! same event handlers and the same frames laid out, nothing on screen.
//! What a press, a drag or a shell exiting does to the window is checked
//! here, where before it took a hand on the mouse.
//!
//! Settings, tabs and history go to the test run's own folder (see
//! `settings_dir`), and these windows are never the one that keeps the
//! tabs, so nothing is saved, checked for updates or sent anywhere.

use super::persist::{key_name, pane_history_dir, resume_path, sessions_dir, tabs_path};
use super::*;
use std::sync::mpsc;

/// A window with no picture. Its shells are hung up when it goes.
struct Window {
    app: App,
    /// Kept so the panes' reader threads have somewhere to send.
    _events: Receiver<Msg>,
}

impl std::ops::Deref for Window {
    type Target = App;
    fn deref(&self) -> &App {
        &self.app
    }
}

impl std::ops::DerefMut for Window {
    fn deref_mut(&mut self) -> &mut App {
        &mut self.app
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        for pane in &mut self.app.panes {
            pane.hangup();
        }
    }
}

/// A window of `tabs` tabs, one shell pane each, the last one current.
fn window(tabs: usize) -> Window {
    let (sender, events) = mpsc::channel();
    let app = App::build(None, "/bin/sh".to_owned(), sender, 980, 640, Start::Fresh(None)).expect("a window");
    let mut window = Window { app, _events: events };
    for _ in 1..tabs {
        window.new_tab().expect("a tab");
    }
    window.render();
    window
}

impl Window {
    fn ui(&mut self, event: UiEvent) {
        self.app.handle(Msg::Ui(event));
    }

    /// The pane ids of each tab, in order: `[[1], [2, 4], [3]]`.
    fn shape(&self) -> Vec<Vec<u64>> {
        self.tabs
            .iter()
            .map(|tab| {
                let mut leaves = Vec::new();
                tab.root.leaves(&mut leaves);
                leaves
            })
            .collect()
    }

    /// The middle of tab `id`'s row in the tab list, as last drawn.
    fn row(&self, id: TabId) -> (f32, f32) {
        let (rect, _) = self.hits.tab_hits.iter().find(|(_, tab)| *tab == id).expect("the tab's row");
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    fn press(&mut self, (x, y): (f32, f32), buttons: i32) {
        self.ui(UiEvent::MouseDown { x, y, buttons, clicks: 1, mods: 0 });
    }

    fn drag_to(&mut self, (x, y): (f32, f32)) {
        self.ui(UiEvent::MouseMoved { x, y, buttons: buttons::PRIMARY });
    }
}

#[test]
fn a_window_opens_draws_and_takes_new_tabs_with_no_gpu() {
    let mut window = window(1);
    assert_eq!(window.shape(), [[1]]);
    assert_eq!(window.focused_id(), Some(1));
    window.new_tab().unwrap();
    window.render();
    assert_eq!(window.shape(), [[1], [2]]);
    assert_eq!(window.tabs.active(), 1);
    // Both tabs have a row to click.
    assert_eq!(window.hits.tab_hits.len(), 2);
}

/// #189: a press held on the last tab while another tab's shell exits,
/// then a drag. The held place pointed past the end of the list and the
/// window went down.
#[test]
fn a_tab_dragged_after_another_closed_under_the_press_moves_and_nothing_crashes() {
    let mut window = window(3);
    let (first, held) = (window.tabs[0].id, window.tabs[2].id);
    let (top, bottom) = (window.row(first), window.row(held));
    window.press(bottom, buttons::PRIMARY);
    assert!(matches!(window.pointer, Pointer::Tab { tab, .. } if tab == held));
    // The first tab's shell exits while the button is down.
    window.handle(Msg::ShellExited(1, 0));
    assert_eq!(window.shape(), [[2], [3]]);
    // Dragged before the next frame, over rows that are last frame's: the
    // top one is the closed tab's, and nothing moves.
    window.drag_to(top);
    assert_eq!(window.shape(), [[2], [3]]);
    // And after it: the held tab goes where it's dragged.
    window.render();
    let top = window.row(window.tabs[0].id);
    window.drag_to(top);
    assert_eq!(window.shape(), [[3], [2]]);
    assert_eq!(window.tabs.index_of(held), Some(0));
    assert_eq!(window.tabs.active(), 0);
    window.ui(UiEvent::MouseUp { x: top.0, y: top.1 });
    assert!(matches!(window.pointer, Pointer::Idle));
}

#[test]
fn a_tab_that_closed_under_the_press_is_let_go_of() {
    let mut window = window(3);
    let (first, held) = (window.tabs[0].id, window.tabs[2].id);
    let (top, bottom) = (window.row(first), window.row(held));
    window.press(bottom, buttons::PRIMARY);
    window.handle(Msg::ShellExited(3, 0));
    assert_eq!(window.shape(), [[1], [2]]);
    window.drag_to(top);
    assert!(matches!(window.pointer, Pointer::Idle));
    assert_eq!(window.shape(), [[1], [2]]);
}

/// A click that lands between a tab closing and the next frame is tested
/// against rows drawn before: the closed tab's row closes nothing.
#[test]
fn a_middle_click_on_a_row_whose_tab_just_closed_closes_nothing() {
    let mut window = window(3);
    let last = window.row(window.tabs[2].id);
    window.handle(Msg::ShellExited(3, 0));
    window.press(last, buttons::TERTIARY);
    assert_eq!(window.shape(), [[1], [2]]);
    // On a row whose tab is still there, it closes that tab.
    let first = window.row(window.tabs[0].id);
    window.press(first, buttons::TERTIARY);
    assert_eq!(window.shape(), [[2]]);
}

#[test]
fn a_right_click_opens_the_tabs_menu_and_its_close_closes_that_tab() {
    let mut window = window(3);
    let middle = window.tabs[1].id;
    let at = window.row(middle);
    window.press(at, buttons::SECONDARY);
    assert!(window.tab_menu.as_ref().is_some_and(|menu| menu.tab == middle && menu.kind == MenuKind::Tab));
    // Another tab opens under the open menu: the menu is still its tab's.
    window.new_tab().unwrap();
    assert_eq!(window.tabs.index_of(middle), Some(1));
    window.menu_action(middle, MenuAction::Close);
    assert_eq!(window.shape(), [[1], [4], [3]]);
    assert!(window.tab_menu.is_none());
    // A menu's action for a tab that has gone does nothing.
    window.menu_action(middle, MenuAction::Close);
    assert_eq!(window.shape(), [[1], [4], [3]]);
}

#[test]
fn a_split_pane_takes_focus_and_gives_it_back_when_it_closes() {
    let mut window = window(1);
    window.split(Axis::Row, false);
    assert_eq!(window.shape(), [[1, 2]]);
    assert_eq!(window.focused_id(), Some(2));
    window.split(Axis::Column, true);
    assert_eq!(window.shape(), [[1, 3, 2]]);
    assert_eq!(window.focused_id(), Some(3));
    window.cycle_focus(1);
    assert_eq!(window.focused_id(), Some(2));
    window.close_pane(2);
    assert_eq!(window.shape(), [[1, 3]]);
    assert_eq!(window.focused_id(), Some(1));
    // Its shell gone, a pane closes like one closed by hand.
    window.handle(Msg::ShellExited(3, 0));
    assert_eq!(window.shape(), [[1]]);
}

#[test]
fn settings_opens_as_a_tab_and_closing_it_goes_back_where_it_was_opened() {
    let mut window = window(3);
    window.switch_tab(0);
    window.open_settings();
    assert_eq!(window.shape(), [vec![1], vec![2], vec![3], vec![SETTINGS]]);
    assert_eq!(window.focused_id(), Some(SETTINGS));
    // Asked for again from another tab: the same Settings tab, and that
    // other tab is now where closing it goes.
    window.switch_tab(1);
    window.open_settings();
    assert_eq!(window.tabs.len(), 4);
    window.close_pane(SETTINGS);
    assert_eq!(window.shape(), [[1], [2], [3]]);
    assert_eq!(window.tabs.active(), 1);
    assert_eq!(window.focused_id(), Some(2));
}

#[test]
fn every_frame_lays_out_after_tabs_and_panes_come_and_go() {
    let mut window = window(2);
    window.split(Axis::Row, false);
    window.render();
    window.open_settings();
    window.render();
    window.close_pane(SETTINGS);
    window.toggle_zoom();
    window.render();
    window.ui(UiEvent::Resize { width: 300, height: 200, scale: 2.0 });
    window.render();
    window.close_tab(0);
    window.render();
    assert_eq!(window.shape(), [[2, 3]]);
    assert_eq!(window.hits.tab_hits.len(), usize::from(window.tab_list_visible()));
}

/// The one window in these tests that keeps its tabs for the next launch,
/// as the first window of a real run does. One test, so nothing else
/// writes the test run's tabs file under it.
fn first_window() -> Window {
    let (sender, events) = mpsc::channel();
    let app = App::build(None, "/bin/sh".to_owned(), sender, 980, 640, Start::Restore).expect("a window");
    Window { app, _events: events }
}

impl Window {
    /// What Up recalls in each pane, tab by tab.
    fn histories(&mut self) -> Vec<Vec<String>> {
        let panes = self.saved_panes();
        panes.into_iter().map(|id| self.pane(id).expect("the pane").ran().entries.clone()).collect()
    }
}

/// Saved output and history are a pane's own: closing a tab and then
/// crashing used to hand each later pane the files of the one before it.
#[test]
fn a_panes_saved_history_comes_back_to_that_pane_after_a_tab_closed_and_a_crash() {
    for file in [tabs_path(), resume_path()] {
        let _ = std::fs::remove_file(file);
    }
    for dir in [sessions_dir(), pane_history_dir()] {
        let _ = std::fs::remove_dir_all(dir);
    }
    // Three tabs, each with a command of its own, and a clean quit.
    let mut first = first_window();
    first.new_tab().unwrap();
    first.new_tab().unwrap();
    for (pane, command) in [(1, "one"), (2, "two"), (3, "three")] {
        first.pane(pane).unwrap().ran().push(command);
    }
    let keys: Vec<u64> = first.panes.iter().map(|pane| pane.key).collect();
    first.shut_down();
    drop(first);

    // The next launch: every pane has its history and its key.
    let mut second = first_window();
    assert_eq!(second.histories(), [["one"], ["two"], ["three"]]);
    assert_eq!(second.panes.iter().map(|pane| pane.key).collect::<Vec<_>>(), keys);
    // The first tab closes, the last two trade places, a new one opens,
    // and then the app goes down without a quit.
    second.close_tab(0);
    second.move_tab(0, 1);
    second.new_tab().unwrap();
    second.save_tabs();
    drop(second);

    // What comes back is each pane's own, and nothing for the new pane.
    let mut third = first_window();
    assert_eq!(third.histories(), [vec!["three"], vec![], vec!["two"]]);
    third.shut_down();
    drop(third);

    // And after that clean quit, the closed pane's files are gone.
    let kept = std::fs::read_dir(pane_history_dir()).unwrap().count();
    assert!(kept >= 2, "{kept} history files");
    assert!(!std::path::Path::new(&format!("{}/{}", pane_history_dir(), key_name(keys[0]))).exists());
}
