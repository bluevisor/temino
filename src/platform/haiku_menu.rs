//! Haiku's menu bar, as src/haiku/shim.cpp builds it: each item runs a
//! command of the command table (bindings::Command) by sending its
//! default key, which the item also shows. Compiled everywhere, so its
//! tests run where CI does; only Haiku installs it.

#![cfg_attr(not(target_os = "haiku"), allow(dead_code))]

use super::mods;
use crate::bindings::{menu_char, Command};
use crate::keys::Named;

/// Menu, then label and command; None is a separator.
pub const ITEMS: &[(&str, Option<(&str, Command)>)] = &[
    ("Temino", Some(("New tab", Command::NewTab))),
    ("Temino", Some(("Split right", Command::SplitRight))),
    ("Temino", Some(("Split down", Command::SplitDown))),
    ("Temino", None),
    ("Temino", Some(("Close pane", Command::ClosePane))),
    ("Temino", None),
    ("Temino", Some(("Check for updates", Command::CheckForUpdates))),
    ("Temino", Some(("Quit", Command::Quit))),
    ("Edit", Some(("Copy", Command::Copy))),
    ("Edit", Some(("Copy command", Command::CopyCommand))),
    ("Edit", Some(("Paste", Command::Paste))),
    ("Edit", Some(("Select all", Command::SelectAll))),
    ("Edit", None),
    ("Edit", Some(("Clear", Command::Clear))),
    ("View", Some(("Show/hide tabs", Command::ToggleTabList))),
    ("View", Some(("Previous tab", Command::PreviousTab))),
    ("View", Some(("Next tab", Command::NextTab))),
    ("View", Some(("Previous pane", Command::PreviousPane))),
    ("View", Some(("Next pane", Command::NextPane))),
    ("View", Some(("Zoom pane", Command::ZoomPane))),
    ("View", None),
    ("View", Some(("Bigger text", Command::BiggerText))),
    ("View", Some(("Smaller text", Command::SmallerText))),
    ("View", Some(("Default text size", Command::DefaultTextSize))),
];

/// Haiku's key code for Enter, and the byte it sends (B_ENTER).
const ENTER_CODE: i32 = 0x47;
const ENTER_BYTE: i32 = 0x0a;

/// One item as the shim takes it.
#[derive(Debug, PartialEq)]
pub struct Item {
    pub label: String,
    /// The shortcut character drawn beside it (a capital letter or a
    /// symbol); 0 for a key that has none, whose label then names it.
    pub shortcut: u8,
    /// Shift and Option, held besides Command (Haiku's bits).
    pub modifiers: u32,
    /// The key it sends: Haiku's key code (only for Enter), and the
    /// character.
    pub key: i32,
    pub raw_char: i32,
}

/// `command`'s item: its default key shown and sent.
pub fn item(label: &str, command: Command) -> Option<Item> {
    let combo = command.default_combo()?;
    let modifiers = combo.mods & (mods::SHIFT | mods::OPTION);
    Some(match combo.named {
        // Enter has no shortcut character, so the label carries it.
        Some(Named::Enter) => Item {
            label: format!("{label} ({})", command.shown()),
            shortcut: 0,
            modifiers,
            key: ENTER_CODE,
            raw_char: ENTER_BYTE,
        },
        Some(_) => return None,
        None => {
            let shortcut = menu_char(&combo).to_ascii_uppercase();
            Item {
                label: label.to_owned(),
                shortcut: u8::try_from(shortcut).ok().filter(u8::is_ascii)?,
                modifiers,
                key: 0,
                raw_char: combo.c as i32,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::default_command;
    use crate::platform::KeyEvent;

    #[test]
    fn every_item_shows_and_sends_its_commands_key() {
        for &(menu, entry) in ITEMS {
            let Some((label, command)) = entry else { continue };
            let item = item(label, command).unwrap_or_else(|| panic!("{menu} ▸ {label} has no key"));
            // What the shim sends when it's picked (see kMsgMenuKey).
            let named = (item.key == ENTER_CODE).then_some(Named::Enter);
            let sent = KeyEvent {
                named,
                mods: mods::COMMAND | item.modifiers,
                raw_char: item.raw_char as u32,
                bytes: vec![item.raw_char as u8],
            };
            assert_eq!(default_command(&sent), Some(command), "{menu} ▸ {label} sends another command");
            // And the shortcut it shows, typed.
            if item.shortcut != 0 {
                let shown = KeyEvent { raw_char: item.shortcut as u32, ..sent };
                assert_eq!(default_command(&shown), Some(command), "{menu} ▸ {label} shows another key");
            }
        }
    }

    #[test]
    fn shortcuts_read_as_before() {
        let shortcut = |command| item("", command).map(|item| (item.shortcut as char, item.modifiers));
        assert_eq!(shortcut(Command::NewTab), Some(('T', 0)));
        assert_eq!(shortcut(Command::CopyCommand), Some(('C', mods::SHIFT)));
        assert_eq!(shortcut(Command::PreviousTab), Some(('{', mods::SHIFT)));
        assert_eq!(shortcut(Command::BiggerText), Some(('+', 0)));
        assert_eq!(shortcut(Command::ZoomPane), Some(('\0', 0)));
        assert!(item("Zoom pane", Command::ZoomPane).unwrap().label.starts_with("Zoom pane ("));
    }
}
