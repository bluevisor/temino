//! CuteFish's global menu bar: Temino's menus through the compositor's
//! `cutefish_main_menu_manager_v1` (linux/protocols), spoken on winit's own
//! Wayland connection. Only when the compositor offers it, i.e. on CuteFish.
//!
//! Each item runs a command of the command table (bindings::Command) by
//! sending its key, as the macOS menu does, so menu picks and keys share
//! one path; the shortcut shown beside it is the one that reaches Temino
//! there (Command arrives as Ctrl, so Temino's Ctrl+Shift shortcuts read
//! ⇧⌘). The compositor only shows it: the key is Temino's.

use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use winit::window::Window;

use crate::bindings::{parse_combo, Combo, Command};
use crate::keys::Named;
use crate::platform::{mods, KeyEvent};

#[allow(dead_code, non_camel_case_types, non_upper_case_globals, unused_imports, clippy::all)]
mod protocol {
    use wayland_client;
    use wayland_client::protocol::*;
    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("linux/protocols/cutefish-main-menu-v1.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("linux/protocols/cutefish-main-menu-v1.xml");
}

use protocol::cutefish_main_menu_manager_v1::CutefishMainMenuManagerV1 as Manager;
use protocol::cutefish_menu_item_v1::{self as item, CutefishMenuItemV1 as Item, Modifier};
use protocol::cutefish_menu_v1::{self as menu, CutefishMenuV1 as Menu};

/// What a menu item does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    /// Sends this key: modifiers, named key, character.
    Key(u32, Option<Named>, char),
    /// A note with Temino's version.
    About,
    FullScreen,
    Minimize,
}

impl Pick {
    /// The key event a Key pick sends.
    pub fn event(self) -> Option<KeyEvent> {
        let Pick::Key(held, named, c) = self else { return None };
        let bytes = if named.is_some() { Vec::new() } else { c.to_string().into_bytes() };
        Some(KeyEvent { named, mods: held, raw_char: c as u32, bytes })
    }
}

/// Which key a command's item sends, and the shortcut shown beside it.
#[derive(Clone, Copy)]
enum Via {
    /// The command's default key (bindings::Command), shown when it's ⌘
    /// alone: Ctrl+Shift there, which CuteFish writes ⇧⌘. A shortcut
    /// that needs more than that can't be shown.
    Default,
    /// The default key, with no shortcut shown.
    Unshown,
    /// Another key of the command's (bindings' ALIASES), sent and shown.
    Alias(&'static str),
    /// The default key, shown as this one: the desktop's own shortcut,
    /// which does the same.
    ShownAs(&'static str),
}

/// The menu bar's menus in order: title, and whether it's the one opened
/// from the bold application name (else the window list's, or plain).
const MENUS: [(&str, u32); 5] = [("Temino", 1), ("Shell", 0), ("Edit", 0), ("View", 0), ("Window", 2)];

/// A line of a menu: a command's item, another item (label, what it
/// does), or a separator.
#[derive(Clone, Copy)]
enum Line {
    Command(&'static str, Command, Via),
    Item(&'static str, Pick),
    Separator,
}

const SEP: Line = Line::Separator;

const fn cmd(label: &'static str, command: Command) -> Line {
    Line::Command(label, command, Via::Default)
}

/// Each menu's lines. Labels follow the macOS menu
/// (src/platform/desktop/mod.rs), regrouped as CuteFish's apps do:
/// App · File · Edit · View · Window.
const ENTRIES: &[(&str, Line)] = &[
    ("Temino", Line::Item("About Temino", Pick::About)),
    ("Temino", SEP),
    ("Temino", cmd("Settings…", Command::Settings)),
    ("Temino", Line::Command("Check for Updates…", Command::CheckForUpdates, Via::Unshown)),
    ("Temino", SEP),
    // ⌘Q is the compositor's: it quits Temino the same way.
    ("Temino", Line::Command("Quit Temino", Command::Quit, Via::ShownAs("ctrl+q"))),
    ("Shell", cmd("New Tab", Command::NewTab)),
    ("Shell", cmd("New Window", Command::NewWindow)),
    ("Shell", SEP),
    ("Shell", cmd("Split Right", Command::SplitRight)),
    ("Shell", cmd("Split Down", Command::SplitDown)),
    ("Shell", cmd("Split Up", Command::SplitUp)),
    ("Shell", SEP),
    ("Shell", cmd("Close Pane", Command::ClosePane)),
    ("Shell", SEP),
    ("Shell", cmd("Mark Tab Important", Command::MarkImportant)),
    ("Shell", cmd("Mark Tab Waiting", Command::MarkWaiting)),
    ("Shell", cmd("Mark Tab for Later", Command::MarkLater)),
    ("Edit", cmd("Copy", Command::Copy)),
    ("Edit", cmd("Copy Command", Command::CopyCommand)),
    ("Edit", cmd("Paste", Command::Paste)),
    ("Edit", cmd("Select All", Command::SelectAll)),
    ("Edit", SEP),
    ("Edit", cmd("Find…", Command::Find)),
    ("Edit", cmd("Find Next", Command::FindNext)),
    ("Edit", cmd("Find Previous", Command::FindPrevious)),
    ("Edit", SEP),
    ("Edit", cmd("Clear", Command::Clear)),
    ("View", cmd("Show/Hide Tabs", Command::ToggleTabList)),
    ("View", cmd("Compact/Full Tabs", Command::CompactTabList)),
    ("View", cmd("Extended Tab List", Command::ExtendTabList)),
    ("View", SEP),
    ("View", cmd("Zoom Pane", Command::ZoomPane)),
    ("View", cmd("Zen Mode", Command::ZenMode)),
    ("View", SEP),
    ("View", cmd("Bigger Text", Command::BiggerText)),
    ("View", cmd("Smaller Text", Command::SmallerText)),
    ("View", cmd("Default Text Size", Command::DefaultTextSize)),
    ("View", SEP),
    ("View", Line::Item("Full Screen", Pick::FullScreen)),
    ("Window", Line::Item("Minimize", Pick::Minimize)),
    ("Window", SEP),
    // ⌘Tab is the compositor's app switcher, so the shell shows these as ⌃⇥.
    ("Window", Line::Command("Next Tab", Command::NextTab, Via::Alias("ctrl+tab"))),
    ("Window", Line::Command("Previous Tab", Command::PreviousTab, Via::Alias("ctrl+shift+tab"))),
    ("Window", cmd("Next Pane", Command::NextPane)),
    ("Window", cmd("Previous Pane", Command::PreviousPane)),
    ("Window", cmd("Pane Left", Command::PaneLeft)),
    ("Window", cmd("Pane Right", Command::PaneRight)),
    ("Window", cmd("Pane Above", Command::PaneUp)),
    ("Window", cmd("Pane Below", Command::PaneDown)),
    ("Window", SEP),
    ("Window", cmd("Jump to What Needs You", Command::JumpToAgent)),
    ("Window", cmd("Jump to Newest Need", Command::JumpToNewestAgent)),
];

/// The key a command's item sends.
fn sent(command: Command, via: Via) -> Option<Combo> {
    match via {
        Via::Alias(keys) => parse_combo(keys),
        _ => command.default_combo(),
    }
}

/// The shortcut shown beside a command's item: the key (its character, or
/// a name such as Return as XKB spells it; the shell shows a name as it
/// is) and whether Shift is shown with Ctrl. None shows no shortcut.
fn shown(command: Command, via: Via) -> Option<(String, bool)> {
    let combo = match via {
        Via::Default => command.default_combo()?,
        Via::Unshown => return None,
        Via::Alias(keys) | Via::ShownAs(keys) => parse_combo(keys)?,
    };
    // Temino's command modifier is Ctrl+Shift here.
    let shift = match combo.mods {
        mods::COMMAND => true,
        mods::CONTROL => false,
        held if held == mods::CONTROL | mods::SHIFT => true,
        _ => return None,
    };
    let key = match combo.named {
        Some(Named::Enter) => "Return".to_owned(),
        Some(Named::Tab) => "Tab".to_owned(),
        Some(_) => return None,
        None => combo.c.to_string(),
    };
    Some((key, shift))
}

/// The menu bar, once the compositor offered it: Temino's main menu, set
/// on each window, and the picks heard since they were last taken.
pub struct Menus {
    connection: Connection,
    queue: EventQueue<Picks>,
    manager: Manager,
    main: Menu,
    picks: Picks,
}

#[derive(Default)]
struct Picks(Vec<Pick>);

impl Menus {
    /// The menu bar on `window`'s Wayland connection, if the compositor has
    /// one (CuteFish's): None on X11 and other compositors.
    pub fn new(window: &Window) -> Option<Menus> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else { return None };
        // SAFETY: winit's wl_display, alive as long as its event loop.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<Picks>(&connection).ok()?;
        let qh = queue.handle();
        let manager: Manager = globals.bind(&qh, 1..=1, ()).ok()?;
        // Proxies aren't destroyed when dropped: the menus stay for the
        // life of the app, as the windows share them.
        let main = manager.create_menu(&qh, ());
        for (index, (title, role)) in MENUS.into_iter().enumerate() {
            let submenu = manager.create_menu(&qh, ());
            match role {
                1 => submenu.set_role(menu::Role::Application),
                2 => submenu.set_role(menu::Role::Windows),
                _ => {}
            }
            let lines = ENTRIES.iter().filter(|entry| entry.0 == title);
            for (index, &(_, line)) in lines.enumerate() {
                let entry = match line {
                    Line::Separator => manager.create_item(item::Kind::Separator, &qh, None),
                    Line::Item(label, pick) => {
                        let entry = manager.create_item(item::Kind::Normal, &qh, Some(pick));
                        entry.set_title(label.to_owned());
                        entry
                    }
                    Line::Command(label, command, via) => {
                        let pick = sent(command, via).map(|combo| Pick::Key(combo.mods, combo.named, combo.c));
                        let entry = manager.create_item(item::Kind::Normal, &qh, pick);
                        entry.set_title(label.to_owned());
                        match shown(command, via) {
                            Some((key, true)) => entry.set_key_equivalent(key, Modifier::Control | Modifier::Shift),
                            Some((key, false)) => entry.set_key_equivalent(key, Modifier::Control),
                            None => {}
                        }
                        entry
                    }
                };
                submenu.insert_item(&entry, index as u32);
            }
            let heading = manager.create_item(item::Kind::Normal, &qh, None);
            heading.set_title(title.to_owned());
            heading.set_submenu(Some(&submenu));
            main.insert_item(&heading, index as u32);
        }
        let _ = connection.flush();
        Some(Menus { connection, queue, manager, main, picks: Picks::default() })
    }

    /// Shows the menu bar while `window` is in front.
    pub fn attach(&self, window: &Window) {
        let Ok(RawWindowHandle::Wayland(handle)) = window.window_handle().map(|h| h.as_raw()) else { return };
        // SAFETY: winit's wl_surface for the window, alive while it is.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), handle.surface.as_ptr().cast()) };
        let Ok(surface) = id.and_then(|id| WlSurface::from_id(&self.connection, id)) else { return };
        self.manager.set_main_menu(&surface, Some(&self.main));
        let _ = self.connection.flush();
    }

    /// The items chosen since the last call. winit reads the connection;
    /// this only hands out what came for the menus.
    pub fn take(&mut self) -> Vec<Pick> {
        if let Err(error) = self.queue.dispatch_pending(&mut self.picks) {
            crate::store::log(&format!("menu bar: {error}"));
        }
        let _ = self.connection.flush();
        std::mem::take(&mut self.picks.0)
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Picks {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<Manager, ()> for Picks {
    fn event(_: &mut Self, _: &Manager, _: <Manager as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<Menu, ()> for Picks {
    fn event(_: &mut Self, menu: &Menu, event: menu::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        // The items never change: they're ready as they are.
        if let menu::Event::WillOpen { serial } = event {
            menu.ready(serial);
        }
    }
}

impl Dispatch<Item, Option<Pick>> for Picks {
    fn event(
        picks: &mut Self,
        _: &Item,
        event: item::Event,
        pick: &Option<Pick>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (item::Event::Activated { .. }, Some(pick)) = (event, pick) {
            picks.0.push(*pick);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::{default_command, file_keys};

    #[test]
    fn every_menu_has_entries_and_every_entry_a_menu() {
        for (title, _) in MENUS {
            assert!(ENTRIES.iter().any(|entry| entry.0 == title && !matches!(entry.1, Line::Separator)), "{title}");
        }
        for (title, _) in ENTRIES {
            assert!(MENUS.iter().any(|menu| menu.0 == *title), "{title}");
        }
    }

    #[test]
    fn items_send_and_show_keys_that_run_their_command() {
        for &(_, line) in ENTRIES {
            let Line::Command(label, command, via) = line else { continue };
            let combo = sent(command, via).unwrap_or_else(|| panic!("{label:?} sends no key"));
            assert_eq!(default_command(&combo.event()), Some(command), "{label:?} sends {}", file_keys(&combo));
            // The shortcut shown, as it reaches Temino: Ctrl+Shift is ⌘
            // (but Ctrl+Shift+Tab stays as it is). The desktop's own
            // shortcut (ShownAs) is the desktop's to turn into the key.
            let Some((key, shift)) = shown(command, via).filter(|_| !matches!(via, Via::ShownAs(_))) else { continue };
            let key = if key == "Return" { "enter" } else { key.as_str() };
            let keys = match (shift, key) {
                (true, "Tab") => "ctrl+shift+tab".to_owned(),
                (true, key) => format!("cmd+{key}"),
                (false, key) => format!("ctrl+{key}"),
            };
            let pressed = parse_combo(&keys).unwrap().event();
            assert_eq!(default_command(&pressed), Some(command), "{label:?} shows {keys}");
        }
    }

    #[test]
    fn shortcuts_show_as_before() {
        assert_eq!(shown(Command::NewTab, Via::Default), Some(("t".to_owned(), true)));
        assert_eq!(shown(Command::ZoomPane, Via::Default), Some(("Return".to_owned(), true)));
        assert_eq!(shown(Command::SplitUp, Via::Default), None);
        assert_eq!(shown(Command::PaneLeft, Via::Default), None);
        assert_eq!(shown(Command::Quit, Via::ShownAs("ctrl+q")), Some(("q".to_owned(), false)));
        assert_eq!(shown(Command::NextTab, Via::Alias("ctrl+tab")), Some(("Tab".to_owned(), false)));
        assert_eq!(shown(Command::PreviousTab, Via::Alias("ctrl+shift+tab")), Some(("Tab".to_owned(), true)));
        assert_eq!(shown(Command::CheckForUpdates, Via::Unshown), None);
    }
}
