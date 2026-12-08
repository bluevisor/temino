//! CuteFish's global menu bar: Temino's menus through the compositor's
//! `cutefish_main_menu_manager_v1` (linux/protocols), spoken on winit's own
//! Wayland connection. Only when the compositor offers it, i.e. on CuteFish.
//!
//! Each item sends the key its shortcut is, as the macOS menu does, so menu
//! picks and keys share one path; the shortcut shown beside it is the one
//! that reaches Temino there (Command arrives as Ctrl, so Temino's Ctrl+Shift
//! shortcuts read ⇧⌘). The compositor only shows it: the key is Temino's.

use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use winit::window::Window;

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

const CMD: u32 = mods::COMMAND;
const CMD_SHIFT: u32 = mods::COMMAND | mods::SHIFT;
const CMD_OPTION: u32 = mods::COMMAND | mods::OPTION;

/// The shortcut shown beside an item: the key (its character, or a name
/// such as Return as XKB spells it; the shell shows a name as it is), held
/// with Ctrl+Shift (which CuteFish writes Command+Shift), Ctrl alone, or none.
#[derive(Clone, Copy)]
enum Shown {
    None,
    CtrlShift(&'static str),
    Ctrl(&'static str),
}

/// The menu bar's menus in order: title, and whether it's the one opened
/// from the bold application name (else the window list's, or plain).
const MENUS: [(&str, u32); 5] = [("Temino", 1), ("Shell", 0), ("Edit", 0), ("View", 0), ("Window", 2)];

/// A line of a menu: an item (label, shortcut shown, what it does) or a
/// separator.
#[derive(Clone, Copy)]
enum Line {
    Item(&'static str, Shown, Pick),
    Separator,
}

const SEP: Line = Line::Separator;

const fn it(label: &'static str, shown: Shown, pick: Pick) -> Line {
    Line::Item(label, shown, pick)
}

/// Each menu's lines. Labels follow the macOS menu
/// (src/platform/desktop/mod.rs), regrouped as CuteFish's apps do:
/// App · File · Edit · View · Window.
const ENTRIES: &[(&str, Line)] = &[
    ("Temino", it("About Temino", Shown::None, Pick::About)),
    ("Temino", SEP),
    ("Temino", it("Settings…", Shown::CtrlShift(","), Pick::Key(CMD, None, ','))),
    ("Temino", it("Check for Updates…", Shown::None, Pick::Key(CMD, None, 'u'))),
    ("Temino", SEP),
    // ⌘Q is the compositor's: it quits Temino the same way.
    ("Temino", it("Quit Temino", Shown::Ctrl("q"), Pick::Key(CMD, None, 'q'))),
    ("Shell", it("New Tab", Shown::CtrlShift("t"), Pick::Key(CMD, None, 't'))),
    ("Shell", it("New Window", Shown::CtrlShift("n"), Pick::Key(CMD, None, 'n'))),
    ("Shell", SEP),
    ("Shell", it("Split Right", Shown::CtrlShift("d"), Pick::Key(CMD, None, 'd'))),
    ("Shell", it("Split Down", Shown::CtrlShift("e"), Pick::Key(CMD, None, 'e'))),
    ("Shell", it("Split Up", Shown::None, Pick::Key(CMD_SHIFT, None, 'e'))),
    ("Shell", SEP),
    ("Shell", it("Close Pane", Shown::CtrlShift("w"), Pick::Key(CMD, None, 'w'))),
    ("Shell", SEP),
    ("Shell", it("Mark Tab Important", Shown::None, Pick::Key(CMD_SHIFT, None, 'i'))),
    ("Shell", it("Mark Tab Waiting", Shown::CtrlShift("l"), Pick::Key(CMD, None, 'l'))),
    ("Shell", it("Mark Tab for Later", Shown::None, Pick::Key(CMD_SHIFT, None, 'l'))),
    ("Edit", it("Copy", Shown::CtrlShift("c"), Pick::Key(CMD, None, 'c'))),
    ("Edit", it("Copy Command", Shown::None, Pick::Key(CMD_SHIFT, None, 'c'))),
    ("Edit", it("Paste", Shown::CtrlShift("v"), Pick::Key(CMD, None, 'v'))),
    ("Edit", it("Select All", Shown::CtrlShift("a"), Pick::Key(CMD, None, 'a'))),
    ("Edit", SEP),
    ("Edit", it("Find…", Shown::CtrlShift("f"), Pick::Key(CMD, None, 'f'))),
    ("Edit", it("Find Next", Shown::CtrlShift("g"), Pick::Key(CMD, None, 'g'))),
    ("Edit", it("Find Previous", Shown::None, Pick::Key(CMD_SHIFT, None, 'g'))),
    ("Edit", SEP),
    ("Edit", it("Clear", Shown::CtrlShift("k"), Pick::Key(CMD, None, 'k'))),
    ("View", it("Show/Hide Tabs", Shown::CtrlShift("b"), Pick::Key(CMD, None, 'b'))),
    ("View", it("Compact/Full Tabs", Shown::CtrlShift("\\"), Pick::Key(CMD, None, '\\'))),
    ("View", it("Extended Tab List", Shown::None, Pick::Key(CMD_SHIFT, None, 'b'))),
    ("View", SEP),
    ("View", it("Zoom Pane", Shown::CtrlShift("Return"), Pick::Key(CMD, Some(Named::Enter), '\r'))),
    ("View", it("Zen Mode", Shown::None, Pick::Key(CMD_SHIFT, Some(Named::Enter), '\r'))),
    ("View", SEP),
    ("View", it("Bigger Text", Shown::CtrlShift("="), Pick::Key(CMD, None, '='))),
    ("View", it("Smaller Text", Shown::CtrlShift("-"), Pick::Key(CMD, None, '-'))),
    ("View", it("Default Text Size", Shown::CtrlShift("0"), Pick::Key(CMD, None, '0'))),
    ("View", SEP),
    ("View", it("Full Screen", Shown::None, Pick::FullScreen)),
    ("Window", it("Minimize", Shown::None, Pick::Minimize)),
    ("Window", SEP),
    // ⌘Tab is the compositor's app switcher, so the shell shows these as ⌃⇥.
    ("Window", it("Next Tab", Shown::Ctrl("Tab"), Pick::Key(mods::CONTROL, Some(Named::Tab), '\t'))),
    (
        "Window",
        it("Previous Tab", Shown::CtrlShift("Tab"), Pick::Key(mods::CONTROL | mods::SHIFT, Some(Named::Tab), '\t')),
    ),
    ("Window", it("Next Pane", Shown::CtrlShift("]"), Pick::Key(CMD, None, ']'))),
    ("Window", it("Previous Pane", Shown::CtrlShift("["), Pick::Key(CMD, None, '['))),
    ("Window", it("Pane Left", Shown::None, Pick::Key(CMD_OPTION, Some(Named::Left), '\0'))),
    ("Window", it("Pane Right", Shown::None, Pick::Key(CMD_OPTION, Some(Named::Right), '\0'))),
    ("Window", it("Pane Above", Shown::None, Pick::Key(CMD_OPTION, Some(Named::Up), '\0'))),
    ("Window", it("Pane Below", Shown::None, Pick::Key(CMD_OPTION, Some(Named::Down), '\0'))),
    ("Window", SEP),
    ("Window", it("Jump to What Needs You", Shown::CtrlShift("`"), Pick::Key(CMD, None, '`'))),
    ("Window", it("Jump to Newest Need", Shown::None, Pick::Key(CMD_SHIFT, None, '`'))),
];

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
                    Line::Item(label, shown, pick) => {
                        let entry = manager.create_item(item::Kind::Normal, &qh, Some(pick));
                        entry.set_title(label.to_owned());
                        match shown {
                            Shown::CtrlShift(key) => {
                                entry.set_key_equivalent(key.to_owned(), Modifier::Control | Modifier::Shift)
                            }
                            Shown::Ctrl(key) => entry.set_key_equivalent(key.to_owned(), Modifier::Control),
                            Shown::None => {}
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
    use crate::bindings::parse_combo;

    #[test]
    fn every_menu_has_entries_and_every_entry_a_menu() {
        for (title, _) in MENUS {
            assert!(ENTRIES.iter().any(|entry| entry.0 == title && matches!(entry.1, Line::Item(..))), "{title}");
        }
        for (title, _) in ENTRIES {
            assert!(MENUS.iter().any(|menu| menu.0 == *title), "{title}");
        }
    }

    #[test]
    fn shortcuts_shown_are_the_keys_the_items_send() {
        // Ctrl+Shift+key is Temino's command shortcut on Linux.
        for &(_, line) in ENTRIES {
            let Line::Item(label, Shown::CtrlShift(key), pick @ Pick::Key(held, named, c)) = line else { continue };
            if named == Some(Named::Tab) {
                continue;
            }
            assert_eq!(held, CMD, "{label:?}");
            let key = if key == "Return" { "enter" } else { key };
            let combo = parse_combo(&format!("cmd+{key}")).unwrap();
            assert!(combo.matches(&pick.event().unwrap()), "{label:?}: {c:?}");
        }
    }
}
