//! The whole window, run with no GPU: real panes with real shells, the
//! same event handlers and the same frames laid out, nothing on screen.
//! What a press, a drag or a shell exiting does to the window is checked
//! here, where before it took a hand on the mouse.
//!
//! Settings, tabs and history go to the test run's own folder (see
//! `settings_dir`), and these windows are never the one that keeps the
//! tabs, so nothing is saved, checked for updates or sent anywhere.

use super::persist::{key_name, pane_history_dir, resume_path, sessions_dir, tabs_path};
use super::timers::Timer;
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
    window_of("/bin/sh", tabs)
}

/// The same, its panes running `shell`.
fn window_of(shell: &str, tabs: usize) -> Window {
    let (sender, events) = mpsc::channel();
    let app = App::build(None, shell.to_owned(), sender, 980, 640, Start::Fresh(None)).expect("a window");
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
                leaves.into_iter().map(|id| id.0).collect()
            })
            .collect()
    }

    /// The middle of tab `id`'s row in the tab list, as last drawn.
    fn row(&self, id: TabId) -> (f32, f32) {
        let (rect, _) = self.view.hits.tab_hits.iter().find(|(_, tab)| *tab == id).expect("the tab's row");
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    /// A spot laid out in the frame, where the mouse reports it: in the
    /// window's points, at the zoom.
    fn at(&self, (x, y): (f32, f32)) -> Point<Points> {
        self.size.unzoom().inverse().to(Point::new(x, y))
    }

    fn press(&mut self, spot: (f32, f32), buttons: i32) {
        let at = self.at(spot);
        self.ui(UiEvent::MouseDown { at, buttons, clicks: 1, mods: 0 });
    }

    fn double_click(&mut self, spot: (f32, f32)) {
        self.press(spot, buttons::PRIMARY);
        let at = self.at(spot);
        self.ui(UiEvent::MouseDown { at, buttons: buttons::PRIMARY, clicks: 2, mods: 0 });
    }

    fn drag_to(&mut self, spot: (f32, f32)) {
        let at = self.at(spot);
        self.ui(UiEvent::MouseMoved { at, buttons: buttons::PRIMARY });
    }
}

#[test]
fn a_window_opens_draws_and_takes_new_tabs_with_no_gpu() {
    let mut window = window(1);
    assert_eq!(window.shape(), [[1]]);
    assert_eq!(window.focused_id(), Some(PaneId(1)));
    window.new_tab().unwrap();
    window.render();
    assert_eq!(window.shape(), [[1], [2]]);
    assert_eq!(window.tabs.active(), 1);
    // Both tabs have a row to click.
    assert_eq!(window.view.hits.tab_hits.len(), 2);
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
    window.handle(Msg::ShellExited(PaneId(1), 0));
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
    let at = window.at(top);
    window.ui(UiEvent::MouseUp { at });
    assert!(matches!(window.pointer, Pointer::Idle));
}

#[test]
fn a_tab_that_closed_under_the_press_is_let_go_of() {
    let mut window = window(3);
    let (first, held) = (window.tabs[0].id, window.tabs[2].id);
    let (top, bottom) = (window.row(first), window.row(held));
    window.press(bottom, buttons::PRIMARY);
    window.handle(Msg::ShellExited(PaneId(3), 0));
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
    window.handle(Msg::ShellExited(PaneId(3), 0));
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
    assert!(window.open_menu().is_some_and(|menu| menu.tab == middle && menu.kind == MenuKind::Tab));
    // Another tab opens under the open menu: the menu is still its tab's.
    window.new_tab().unwrap();
    assert_eq!(window.tabs.index_of(middle), Some(1));
    window.menu_action(middle, MenuAction::Close);
    assert_eq!(window.shape(), [[1], [4], [3]]);
    assert!(window.open_menu().is_none());
    // A menu's action for a tab that has gone does nothing.
    window.menu_action(middle, MenuAction::Close);
    assert_eq!(window.shape(), [[1], [4], [3]]);
}

#[test]
fn a_split_pane_takes_focus_and_gives_it_back_when_it_closes() {
    let mut window = window(1);
    window.split(Axis::Row, false);
    assert_eq!(window.shape(), [[1, 2]]);
    assert_eq!(window.focused_id(), Some(PaneId(2)));
    window.split(Axis::Column, true);
    assert_eq!(window.shape(), [[1, 3, 2]]);
    assert_eq!(window.focused_id(), Some(PaneId(3)));
    window.cycle_focus(1);
    assert_eq!(window.focused_id(), Some(PaneId(2)));
    window.close_pane(PaneId(2));
    assert_eq!(window.shape(), [[1, 3]]);
    assert_eq!(window.focused_id(), Some(PaneId(1)));
    // Its shell gone, a pane closes like one closed by hand.
    window.handle(Msg::ShellExited(PaneId(3), 0));
    assert_eq!(window.shape(), [[1]]);
}

#[test]
fn settings_opens_as_a_tab_and_closing_it_goes_back_where_it_was_opened() {
    let mut window = window(3);
    window.switch_tab(0);
    window.open_settings();
    assert_eq!(window.shape(), [vec![1], vec![2], vec![3], vec![SETTINGS.0]]);
    assert_eq!(window.focused_id(), Some(SETTINGS));
    // Asked for again from another tab: the same Settings tab, and that
    // other tab is now where closing it goes.
    window.switch_tab(1);
    window.open_settings();
    assert_eq!(window.tabs.len(), 4);
    window.close_pane(SETTINGS);
    assert_eq!(window.shape(), [[1], [2], [3]]);
    assert_eq!(window.tabs.active(), 1);
    assert_eq!(window.focused_id(), Some(PaneId(2)));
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
    assert_eq!(window.view.hits.tab_hits.len(), usize::from(window.tab_list_visible()));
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
        first.pane(PaneId(pane)).unwrap().ran().push(command);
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
    let two = second.saved_panes()[2];
    second.pane(two).unwrap().name = Some("pinned".to_owned());
    second.save_tabs();
    drop(second);

    // What comes back is each pane's own, and nothing for the new pane.
    let mut third = first_window();
    assert_eq!(third.histories(), [vec!["three"], vec![], vec!["two"]]);
    // So does the name you gave one.
    let names: Vec<_> = third.saved_panes().into_iter().map(|id| third.pane(id).unwrap().name.clone()).collect();
    assert_eq!(names, [None, None, Some("pinned".to_owned())]);
    third.shut_down();
    drop(third);

    // And after that clean quit, the closed pane's files are gone.
    let kept = std::fs::read_dir(pane_history_dir()).unwrap().count();
    assert!(kept >= 2, "{kept} history files");
    assert!(!std::path::Path::new(&format!("{}/{}", pane_history_dir(), key_name(keys[0]))).exists());
}

fn named(key: Named) -> KeyEvent {
    KeyEvent { named: Some(key), mods: 0, raw_char: 0, bytes: Vec::new() }
}

impl Window {
    fn key(&mut self, key: Named) {
        self.ui(UiEvent::Key(named(key)));
    }

    /// Typed on the keyboard, a key a character.
    fn keys(&mut self, text: &str) {
        for c in text.chars() {
            let event = KeyEvent { named: None, mods: 0, raw_char: c as u32, bytes: c.to_string().into_bytes() };
            self.ui(UiEvent::Key(event));
        }
    }

    /// A point in the middle of the focused pane.
    fn in_pane(&self) -> (f32, f32) {
        let id = self.focused_id().unwrap();
        let rect = self.panes.iter().find(|pane| pane.id == id).unwrap().rect;
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    fn names(&self) -> Vec<Option<String>> {
        self.tabs.iter().map(|tab| tab.name.clone()).collect()
    }
}

#[test]
fn a_tabs_name_is_typed_over_the_old_one_and_enter_keeps_it() {
    let mut window = window(2);
    window.start_rename(0);
    assert!(window.is_renaming());
    // The whole name starts selected: typing replaces it.
    window.keys("build");
    window.key(Named::Backspace);
    window.keys("d");
    window.key(Named::Enter);
    assert!(!window.is_renaming());
    assert_eq!(window.names(), [Some("build".to_owned()), None]);
    // Escape leaves the name as it was.
    window.start_rename(0);
    window.keys("other");
    window.key(Named::Escape);
    assert!(!window.is_renaming());
    assert_eq!(window.names(), [Some("build".to_owned()), None]);
    // Cleared, the tab goes back to following its pane.
    window.start_rename(0);
    window.key(Named::Backspace);
    window.key(Named::Enter);
    assert_eq!(window.names(), [None, None]);
}

/// #144: a click anywhere off the box keeps the name typed, then does
/// what it hit.
#[test]
fn a_click_off_the_rename_box_keeps_the_name_and_then_does_what_it_hit() {
    let mut window = window(2);
    window.start_rename(1);
    window.keys("logs");
    let pane = window.in_pane();
    window.press(pane, buttons::PRIMARY);
    assert!(!window.is_renaming());
    assert_eq!(window.names(), [None, Some("logs".to_owned())]);
    // A right click on another tab: the name is kept and that tab's menu opens.
    window.render();
    window.start_rename(1);
    window.keys("tail");
    let first = window.tabs[0].id;
    let at = window.row(first);
    window.press(at, buttons::SECONDARY);
    assert_eq!(window.names(), [None, Some("tail".to_owned())]);
    assert!(!window.is_renaming());
    assert!(window.open_menu().is_some_and(|menu| menu.tab == first));
}

#[test]
fn a_renamed_tab_that_closes_takes_its_rename_with_it() {
    let mut window = window(3);
    window.start_rename(1);
    window.keys("gone");
    window.handle(Msg::ShellExited(PaneId(2), 0));
    assert!(!window.is_renaming());
    assert_eq!(window.names(), [None, None]);
    // Keys go to the terminal again, not to a name.
    window.keys("x");
    assert_eq!(window.names(), [None, None]);
}

#[test]
fn any_key_closes_an_open_menu_and_only_escape_stops_there() {
    let mut window = window(2);
    let at = window.row(window.tabs[0].id);
    window.press(at, buttons::SECONDARY);
    assert!(window.open_menu().is_some());
    window.key(Named::Escape);
    assert!(window.open_menu().is_none());
    assert_eq!(window.tabs.len(), 2);
    // A click off the menu closes it and does nothing else.
    window.press(at, buttons::SECONDARY);
    let pane = window.in_pane();
    window.press(pane, buttons::PRIMARY);
    assert!(window.open_menu().is_none());
    assert!(matches!(window.pointer, Pointer::Idle));
}

#[test]
fn a_settings_field_takes_typing_until_enter_saves_it() {
    let mut window = window(1);
    window.open_settings();
    window.settings_action(Action::Edit(Field::TypesafeKey));
    assert!(window.is_editing_field());
    window.ui(UiEvent::Text("abc".to_owned()));
    window.keys("d");
    window.key(Named::Enter);
    assert!(!window.is_editing_field());
    assert_eq!(crate::setting("typesafe_key").as_deref(), Some("abcd"));
    // Escape drops what was typed.
    window.settings_action(Action::Edit(Field::TypesafeKey));
    window.keys("zzz");
    window.key(Named::Escape);
    assert!(!window.is_editing_field());
    assert_eq!(crate::setting("typesafe_key").as_deref(), Some("abcd"));
    // Starting to rename a tab keeps what was typed in the field.
    window.settings_action(Action::Edit(Field::TypesafeKey));
    window.keys("k2");
    window.finish_field();
    window.start_rename(0);
    assert!(window.is_renaming() && !window.is_editing_field());
    assert_eq!(crate::setting("typesafe_key").as_deref(), Some("k2"));
    window.key(Named::Escape);
    crate::save_setting("typesafe_key", "");
}

#[test]
fn settings_waiting_for_a_shortcut_takes_the_next_key_and_escape_stops_it() {
    let mut window = window(2);
    window.open_settings();
    window.settings_action(Action::RecordKey(Command::NewTab));
    assert_eq!(window.recording_action(), Some(Command::NewTab));
    // The same shortcut clicked again stops waiting.
    window.settings_action(Action::RecordKey(Command::NewTab));
    assert_eq!(window.recording_action(), None);
    window.settings_action(Action::RecordKey(Command::NewTab));
    window.key(Named::Escape);
    assert_eq!(window.recording_action(), None);
    // Escape went to the wait, not on to close anything.
    assert_eq!(window.tabs.len(), 3);
    // A click anywhere but a shortcut stops waiting too.
    window.settings_action(Action::RecordKey(Command::NewTab));
    window.render();
    let at = window.row(window.tabs[0].id);
    window.press(at, buttons::PRIMARY);
    assert_eq!(window.recording_action(), None);
}

/// The loop sleeps until `next_wakeup`: whatever is running has to be in
/// it, or it's acted on only when something else happens to wake the loop.
#[test]
fn the_window_wakes_for_every_timer_thats_running_and_no_later() {
    let mut window = window(1);
    window.ctx.show_toast("saved");
    window.view.animation_at = Some(Instant::now() + Duration::from_secs(5));
    window.demos.recap = Some(Instant::now() + Duration::from_secs(7));
    let wake = window.next_wakeup().expect("a wakeup");
    for timer in [Timer::Toast, Timer::Animation, Timer::RecapTest] {
        let at = window.timer_at(timer).unwrap_or_else(|| panic!("{timer:?} isn't running"));
        assert!(wake <= at, "{timer:?}");
    }
    // A window that doesn't keep the tabs leaves the daily checks alone.
    assert_eq!(window.timer_at(Timer::Daily), None);
    // Come due, the toast goes away and stops asking for a wakeup.
    window.ctx.toast.as_mut().unwrap().1 = Instant::now();
    window.dirty = false;
    window.tick();
    assert!(window.ctx.toast.is_none() && window.dirty);
    assert_eq!(window.timer_at(Timer::Toast), None);
}

/// The daily update check and usage ping were once checked in `tick` but
/// left out of the wakeups, so an idle window never made them (#153). A
/// window with nothing else to do wakes for them, at their time.
#[test]
fn an_idle_window_wakes_for_the_daily_checks() {
    let mut window = window(1);
    // Let the pane finish what it had left from opening (its reflow).
    for _ in 0..20 {
        let Some(at) = window.panes.iter().filter_map(Pane::next_wakeup).min() else { break };
        std::thread::sleep(at.saturating_duration_since(Instant::now()));
        window.tick();
    }
    assert!(window.panes.iter().all(|pane| pane.next_wakeup().is_none()), "the pane is idle");
    window.primary = true;
    window.view.animation_at = None;
    window.ctx.toast = None;
    let at = Instant::now() + Duration::from_secs(60 * 60);
    window.daily_at = at;
    assert_eq!(window.next_wakeup(), Some(at));
}

/// A frame the GPU couldn't draw once closed the window, and every session
/// in it (a GPU restart on 2026-12-27, twice). It stays open and wakes for
/// another try; while no GPU can be started, each try comes later than
/// the one before, and a frame drawn ends it.
#[test]
fn a_lost_frame_keeps_the_window_and_is_tried_again() {
    let mut window = window(2);
    let tabs = window.tabs.len();
    window.frame_lost("the GPU was restarted");
    assert!(!window.quitting && window.tabs.len() == tabs, "the window and its tabs stay");
    let first = window.timer_at(Timer::Redraw).expect("a new try");
    assert!(window.next_wakeup().expect("a wakeup") <= first, "the loop wakes for it");
    assert!(first <= Instant::now() + Duration::from_millis(100), "the first comes at once");
    // No GPU could be started: one more loss, and a later try.
    let before = Instant::now();
    window.restart_gpu(Err("no device".to_owned()));
    window.restart_gpu(Err("no device".to_owned()));
    let third = window.timer_at(Timer::Redraw).expect("a new try");
    assert!(third >= before + Duration::from_millis(400), "it waits longer each time");
    assert!(!window.quitting && window.view.lost.in_a_row == 3);
    // A frame got through.
    window.frame_shown();
    assert_eq!(window.view.lost.in_a_row, 0);
}

/// The theme in use was kept as its place in the list, and the list is
/// read again from the folder: a file added before it (by another
/// window) left the editor on the theme now at that place, and Delete
/// removed that one's file.
#[test]
fn the_editor_deletes_the_theme_in_use_after_another_was_added_before_it() {
    let dir = themes_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| format!("{dir}/{name}.conf");
    let colors = "background = #101010\nforeground = #f0f0f0\n";
    std::fs::write(file("Test Zed"), colors).unwrap();
    let mut window = window(1);
    window.pick_theme("Test Zed");
    window.open_theme_editor(true);
    assert_eq!(window.theme_edit_values().map(|edit| edit.palette.name).as_deref(), Some("Test Zed"));
    // Another window saves a theme that sorts before it, and this one
    // opens its list of themes.
    std::fs::write(file("Test Aaa"), colors).unwrap();
    window.open_settings();
    window.settings_action(Action::List(List::Themes));
    assert_eq!(window.theme_edit_values().map(|edit| edit.palette.name).as_deref(), Some("Test Zed"));
    // Delete asks once, then removes it.
    window.delete_theme();
    window.delete_theme();
    assert!(!std::path::Path::new(&file("Test Zed")).exists());
    assert!(std::path::Path::new(&file("Test Aaa")).exists());
    assert_eq!(window.prefs.themes.current().name, "Test Aaa");
    let _ = std::fs::remove_file(file("Test Aaa"));
    crate::save_setting("theme", "");
}

/// What a phone shows is a little behind the window: a tab it asks to
/// close by its place may not be the tab there when the message arrives.
#[test]
fn a_remote_closes_the_tab_it_named_and_none_once_thats_gone() {
    use crate::remote::{Command, TabRef};
    let mut window = window(3);
    let ids: Vec<u64> = window.tabs.iter().map(|tab| tab.id.number()).collect();
    // The phone saw three tabs; the first closes before its message lands.
    window.close_tab(0);
    window.handle(Msg::Remote(Command::CloseTab(TabRef::Id(ids[1]))));
    assert_eq!(window.tabs.iter().map(|tab| tab.id.number()).collect::<Vec<_>>(), [ids[2]]);
    // Asked again, and for a tab closed before: nothing more closes.
    window.new_tab().unwrap();
    window.handle(Msg::Remote(Command::CloseTab(TabRef::Id(ids[1]))));
    window.handle(Msg::Remote(Command::Tab(TabRef::Id(ids[0]))));
    assert_eq!(window.tabs.len(), 2);
    // Switching goes to the tab named, wherever it is now.
    window.handle(Msg::Remote(Command::Tab(TabRef::Id(ids[2]))));
    assert_eq!(window.tabs.active(), 0);
    // A client that sends only a place still gets the tab there.
    window.handle(Msg::Remote(Command::Tab(TabRef::Index(1))));
    assert_eq!(window.tabs.active(), 1);
    window.handle(Msg::Remote(Command::CloseTab(TabRef::Index(9))));
    assert_eq!(window.tabs.len(), 2);
    // And the state it's sent says which tab is which.
    let (state, _) = window.remote_state();
    assert!(state.contains(&format!(r#""index":0,"id":{},"#, ids[2])), "{state}");
}

impl Window {
    /// Hands the window what its shells say until `done` holds, or panics
    /// after `seconds`.
    fn until(&mut self, seconds: u64, mut done: impl FnMut(&mut App) -> bool) {
        let end = Instant::now() + Duration::from_secs(seconds);
        while !done(&mut self.app) {
            assert!(Instant::now() < end, "timed out");
            if let Ok(msg) = self._events.recv_timeout(Duration::from_millis(20)) {
                self.app.handle(msg);
            }
            self.app.tick();
        }
    }
}

/// A command queued on a new pane waits for the shell's prompt, runs as
/// if typed, and its exit status is there once it's done.
#[test]
fn a_command_queued_on_a_new_pane_runs_at_the_prompt_and_reports_how_it_ended() {
    // A shell Temino knows the prompt of: sh has no hooks to say so.
    let mut window = window_of("/bin/bash", 1);
    window.pane(PaneId(1)).unwrap().run_when_ready("echo queued; (exit 3)".to_owned());
    let mut code = None;
    window.until(20, |app| {
        code = app.pane(PaneId(1)).unwrap().take_queued_exit();
        code.is_some()
    });
    assert_eq!(code, Some(3));
    // Taken once: there's no second status to take.
    assert_eq!(window.pane(PaneId(1)).unwrap().take_queued_exit(), None);
    let pane = window.pane(PaneId(1)).unwrap();
    assert!(pane.session.blocks.iter().any(|block| block.command == "echo queued; (exit 3)"));
}

#[test]
fn a_title_left_as_it_was_is_not_pinned_and_a_typed_one_is() {
    let mut window = window(1);
    let id = window.tabs[0].id;
    window.titles.entry(id).or_default().title = Some("Relay tests".to_owned());
    // Double-clicked, looked at, left: it goes on following the panes.
    window.start_rename(0);
    window.key(Named::Enter);
    assert_eq!(window.names(), [None]);
    window.titles.entry(id).or_default().title = Some("Relay deploy".to_owned());
    assert_eq!(window.tab_title(0), "Relay deploy");
    // Typed: no title the model writes changes it.
    window.start_rename(0);
    window.keys("mine");
    window.key(Named::Enter);
    window.titles.entry(id).or_default().title = Some("Something else".to_owned());
    assert_eq!(window.tab_title(0), "mine");
}

#[test]
fn a_split_tabs_pane_is_renamed_on_its_row_and_keeps_its_name() {
    let mut window = window(2);
    window.split(Axis::Row, false);
    window.pane(PaneId(2)).unwrap().topic = Some("running tests".to_owned());
    window.render();
    let title = |window: &mut Window| window.pane(PaneId(2)).unwrap().row_title();
    assert_eq!(title(&mut window), "running tests");
    let (row, ..) = *window
        .view
        .hits
        .pane_hits
        .iter()
        .find(|(row, _, id)| *id == PaneId(2) && window.tab_area().contains(row.x + 1.0, row.y + 1.0))
        .expect("the pane's row");
    let at = (row.x + row.w / 2.0, row.y + row.h / 2.0);
    window.double_click(at);
    assert!(window.is_renaming());
    window.render();
    assert!(window.view.hits.rename_field.w > 0.0);
    window.keys("server");
    window.key(Named::Enter);
    // The pane's, not the tab's; and the model's next label doesn't show.
    assert_eq!(window.names(), [None, None]);
    window.pane(PaneId(2)).unwrap().topic = Some("idle".to_owned());
    assert_eq!(title(&mut window), "server");
    // Cleared, it follows the work again.
    window.start_pane_rename(1, PaneId(2));
    window.key(Named::Backspace);
    window.key(Named::Enter);
    assert_eq!(title(&mut window), "idle");
}

#[test]
fn a_name_you_gave_goes_back_to_automatic_from_the_tabs_menu() {
    let mut window = window(2);
    window.split(Axis::Row, false);
    let index = window.tabs.active();
    let (id, focus) = (window.tabs[index].id, window.tabs[index].focus);
    window.titles.entry(id).or_default().title = Some("Relay tests".to_owned());
    window.pane(focus).unwrap().topic = Some("running tests".to_owned());
    // Opens the tab's menu and clicks `action`; false when it isn't there.
    let click = |window: &mut Window, action: fn(&MenuAction) -> bool| {
        window.open_tab_menu(index, 20.0, 60.0);
        window.render();
        let hit = window.view.hits.menu_hits.iter().find(|(_, a)| action(a)).map(|(row, _)| *row);
        let Some(row) = hit else { return false };
        window.press((row.x + row.w / 2.0, row.y + row.h / 2.0), buttons::PRIMARY);
        true
    };
    let auto: fn(&MenuAction) -> bool = |a| matches!(a, MenuAction::AutoName);
    let auto_pane: fn(&MenuAction) -> bool = |a| matches!(a, MenuAction::AutoPaneName);
    // Nothing named: nothing to go back from.
    assert!(!click(&mut window, auto));
    assert!(!click(&mut window, auto_pane));
    window.set_name(id, None, Some("mine".to_owned()));
    window.set_name(id, Some(focus), Some("server".to_owned()));
    assert_eq!(window.tab_title(index), "mine");
    // The tab's alone, then the pane's.
    assert!(click(&mut window, auto));
    assert_eq!(window.tab_title(index), "Relay tests");
    assert_eq!(window.pane(focus).unwrap().row_title(), "server");
    assert!(click(&mut window, auto_pane));
    assert_eq!(window.pane(focus).unwrap().row_title(), "running tests");
}

impl Window {
    fn key_with(&mut self, key: Named, mods: u32) {
        self.ui(UiEvent::Key(KeyEvent { mods, ..named(key) }));
    }

    /// A shortcut's key: ⌘ and `c`, as the platform sends it.
    fn command(&mut self, c: char) {
        let event = KeyEvent {
            named: None,
            mods: platform::mods::COMMAND,
            raw_char: c as u32,
            bytes: c.to_string().into_bytes(),
        };
        self.ui(UiEvent::Key(event));
    }

    /// Renames the first tab, called `name` until now, its box drawn.
    fn renaming_from(&mut self, name: &str) {
        let id = self.tabs[0].id;
        self.set_name(id, None, Some(name.to_owned()));
        self.start_rename(0);
        self.render();
    }

    fn typed(&mut self) -> String {
        self.modal.name_field().expect("a name being typed").text().to_owned()
    }

    /// A spot in the name's box, just right of where `before` ends.
    fn in_name(&mut self, before: &str) -> (f32, f32) {
        let field = self.view.hits.rename_field;
        let start = self.modal.name_field().expect("a name being typed").start();
        let width = self.ctx.text.measure(before, UI, SIDEBAR_FONT);
        (start + width + 1.0, field.y + field.h / 2.0)
    }

    fn click(&mut self, spot: (f32, f32), clicks: i32, mods: u32) {
        let at = self.at(spot);
        self.ui(UiEvent::MouseDown { at, buttons: buttons::PRIMARY, clicks, mods });
    }
}

#[test]
fn the_arrows_move_the_caret_in_a_tabs_name() {
    let mut window = window(2);
    window.renaming_from("relay logs");
    // From all selected, left goes to the start and right to the end.
    window.key(Named::Left);
    window.keys("my ");
    assert_eq!(window.typed(), "my relay logs");
    window.key(Named::End);
    window.key(Named::Left);
    window.key(Named::Backspace);
    assert_eq!(window.typed(), "my relay los");
    window.key(Named::Home);
    window.key(Named::Delete);
    assert_eq!(window.typed(), "y relay los");
    // Shift selects, Ctrl steps by word, and typing replaces the selection.
    window.key(Named::End);
    window.key_with(Named::Left, platform::mods::CONTROL | platform::mods::SHIFT);
    window.keys("test");
    assert_eq!(window.typed(), "y relay test");
    window.key(Named::Enter);
    assert_eq!(window.names(), [Some("y relay test".to_owned()), None]);
}

#[test]
fn a_click_in_a_tabs_name_puts_the_caret_there_and_a_drag_selects() {
    let mut window = window(2);
    window.renaming_from("relay logs");
    let at = window.in_name("relay");
    window.press(at, buttons::PRIMARY);
    assert!(window.is_renaming());
    window.ui(UiEvent::MouseUp { at: window.at(at) });
    window.keys("s");
    assert_eq!(window.typed(), "relays logs");
    // Pressed after "relays " and dragged off the box's end: "logs".
    window.render();
    let from = window.in_name("relays ");
    window.press(from, buttons::PRIMARY);
    window.drag_to((from.0 + 400.0, from.1 + 90.0));
    window.ui(UiEvent::MouseUp { at: window.at(from) });
    window.keys("up");
    assert_eq!(window.typed(), "relays up");
    // No tab was dragged or switched meanwhile.
    assert!(matches!(window.pointer, Pointer::Idle));
    assert_eq!((window.shape(), window.tabs.active()), (vec![vec![1], vec![2]], 1));
    // Twice is the word, three times all of it, Shift reaches from the caret.
    window.render();
    let word = window.in_name("rel");
    window.click(word, 1, 0);
    window.click(word, 2, 0);
    window.keys("tail");
    assert_eq!(window.typed(), "tail up");
    window.render();
    window.key(Named::Home);
    let end = window.in_name("tail");
    window.click(end, 1, platform::mods::SHIFT);
    window.keys("head");
    assert_eq!(window.typed(), "head up");
    window.render();
    let word = window.in_name("he");
    window.click(word, 3, 0);
    window.keys("x");
    assert_eq!(window.typed(), "x");
    window.key(Named::Escape);
    assert_eq!(window.names(), [Some("relay logs".to_owned()), None]);
}

/// The caret used to run off the end of the box, out of sight.
#[test]
fn a_name_longer_than_its_box_scrolls_with_the_caret() {
    let mut window = window(1);
    window.new_tab().unwrap();
    let long = "a very long name for a tab that no sidebar has the room to show whole, end";
    window.renaming_from(long);
    let field = window.view.hits.rename_field;
    // Just opened, it shows its start.
    let opened = window.in_name("").0;
    assert!(field.contains(opened, field.y + 1.0));
    window.key(Named::End);
    window.render();
    let end = window.in_name(long).0;
    assert!(end > field.x && end <= field.right(), "{end} in {field:?}");
    // A click lands on what is shown there, not on what was before.
    let at = window.in_name(&long[..long.len() - 3]);
    window.press(at, buttons::PRIMARY);
    window.keys("the ");
    assert!(window.typed().ends_with("whole, the end"), "{}", window.typed());
    window.key(Named::Home);
    window.render();
    assert_eq!(window.in_name("").0, opened);
}

#[test]
fn text_and_shortcuts_go_to_the_name_not_the_pane() {
    let mut window = window(2);
    window.renaming_from("logs");
    // An input method's text.
    window.key(Named::Left);
    window.ui(UiEvent::Text("日志 ".to_owned()));
    assert_eq!(window.typed(), "日志 logs");
    window.key(Named::Home);
    window.key(Named::Right);
    window.key(Named::Backspace);
    assert_eq!(window.typed(), "志 logs");
    window.command('z');
    assert_eq!(window.typed(), "日志 logs");
    window.command('a');
    window.keys("new");
    assert_eq!(window.typed(), "new");
    // What isn't the box's keeps the name and runs.
    window.command('t');
    assert!(!window.is_renaming());
    assert_eq!(window.tabs.len(), 3);
    assert_eq!(window.names()[0].as_deref(), Some("new"));
}

/// The phone and agents type in panes, never in a name being typed here.
#[test]
fn text_sent_to_a_pane_from_afar_never_lands_in_a_name() {
    let mut window = window(2);
    window.renaming_from("logs");
    window.keys("mine");
    window.remote_command(remote::Command::Text(2, "rm -r build".to_owned()));
    assert!(!window.is_renaming());
    assert_eq!(window.names(), [Some("mine".to_owned()), None]);
}
