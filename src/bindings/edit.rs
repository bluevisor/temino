//! Settings ▸ Keys: what each command's shortcut is now, and the keys file
//! rewritten when one is changed there. Only the lines for what changed
//! are touched; comments and every other binding stay as they were.

use super::*;

/// Settings ▸ Keys, section by section: a title and its commands.
pub const GROUPS: [(&str, &[Command]); 4] = [
    (
        "Tabs and Windows",
        &[
            Command::NewTab,
            Command::NewWindow,
            Command::NewBrowserTab,
            Command::ClosePane,
            Command::NextTab,
            Command::PreviousTab,
            Command::ToggleTabList,
            Command::ExtendTabList,
            Command::CompactTabList,
            Command::ZenMode,
            Command::MarkImportant,
            Command::MarkWaiting,
            Command::MarkLater,
            Command::Tab1,
            Command::Tab2,
            Command::Tab3,
            Command::Tab4,
            Command::Tab5,
            Command::Tab6,
            Command::Tab7,
            Command::Tab8,
            Command::Tab9,
        ],
    ),
    (
        "Panes",
        &[
            Command::SplitRight,
            Command::SplitDown,
            Command::SplitUp,
            Command::BrowserPane,
            Command::ZoomPane,
            Command::NextPane,
            Command::PreviousPane,
            Command::PaneLeft,
            Command::PaneRight,
            Command::PaneUp,
            Command::PaneDown,
            Command::JumpToAgent,
            Command::JumpToNewestAgent,
            Command::Recap,
        ],
    ),
    (
        "Editing",
        &[
            Command::Copy,
            Command::CopyCommand,
            Command::Paste,
            Command::SelectAll,
            Command::Undo,
            Command::Clear,
            Command::Find,
            Command::FindNext,
            Command::FindPrevious,
            Command::PreviousBlock,
            Command::NextBlock,
        ],
    ),
    (
        "Text Size and App",
        &[
            Command::BiggerText,
            Command::SmallerText,
            Command::DefaultTextSize,
            Command::Settings,
            Command::CheckForUpdates,
            Command::Quit,
        ],
    ),
];

/// What the keys file makes `combo` do, the last line for it winning.
fn bound<'a>(list: &'a [(Combo, Bind)], combo: &Combo) -> Option<&'a Bind> {
    list.iter().rev().find(|(c, _)| c == combo).map(|(_, bind)| bind)
}

/// The keys that run `command` now: the keys file's own for it, and its
/// default unless the file gives that key to something else.
pub fn keys_for(list: &[(Combo, Bind)], command: Command) -> Vec<Combo> {
    let mine = Bind::Action(command);
    let mut keys = Vec::new();
    if let Some(default) = command.default_combo() {
        if bound(list, &default).is_none_or(|bind| *bind == mine) {
            keys.push(default);
        }
    }
    for (combo, bind) in list {
        if *bind == mine && bound(list, combo) == Some(bind) && !keys.contains(combo) {
            keys.push(*combo);
        }
    }
    keys
}

/// The command `combo` runs now, if it runs one.
pub fn owner(list: &[(Combo, Bind)], combo: &Combo) -> Option<Command> {
    match bound(list, combo) {
        Some(Bind::Action(command)) => Some(*command),
        Some(_) => None,
        None => ALL.into_iter().find(|command| command.default_combo().as_ref() == Some(combo)),
    }
}

/// Whether `command`'s keys aren't its default any more.
pub fn changed(list: &[(Combo, Bind)], command: Command) -> bool {
    keys_for(list, command) != command.default_combo().into_iter().collect::<Vec<_>>()
}

/// The keys that type text, each once, as the file has them.
pub fn typed(list: &[(Combo, Bind)]) -> Vec<(Combo, Vec<u8>)> {
    let mut out: Vec<(Combo, Vec<u8>)> = Vec::new();
    for (combo, _) in list {
        if let (Some(Bind::Text(text)), false) = (bound(list, combo), out.iter().any(|(c, _)| c == combo)) {
            out.push((*combo, text.clone()));
        }
    }
    out
}

/// The keys file with `command` on `combo` alone (None: on no key at all).
/// A key taken from another command leaves that one without it.
pub fn set(text: &str, command: Command, combo: Option<Combo>) -> String {
    let default = command.default_combo();
    let mut lines: Vec<String> = text
        .lines()
        .filter(|line| match parse_line(line) {
            Some((c, bind)) => {
                let mine = bind == Bind::Action(command);
                let off = Some(c) == default && bind == Bind::Ignore;
                !(mine || off || Some(c) == combo)
            }
            None => true,
        })
        .map(str::to_owned)
        .collect();
    if let Some(default) = default.filter(|&d| Some(d) != combo) {
        // The default key off, unless the file has it doing something else.
        if !lines.iter().any(|line| parse_line(line).is_some_and(|(c, _)| c == default)) {
            lines.push(format!("{} = ignore", file_keys(&default)));
        }
    }
    if let Some(combo) = combo.filter(|&c| Some(c) != default) {
        lines.push(format!("{} = {}", file_keys(&combo), command.name()));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// The keys file without any line for `combo`.
pub fn remove(text: &str, combo: &Combo) -> String {
    let lines: Vec<&str> = text.lines().filter(|line| parse_line(line).is_none_or(|(c, _)| c != *combo)).collect();
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// A key as the keys file writes it: `cmd+shift+d`.
pub fn file_keys(combo: &Combo) -> String {
    let mut out = String::new();
    for (bit, name) in [(mods::COMMAND, "cmd"), (mods::CONTROL, "ctrl"), (mods::OPTION, "alt"), (mods::SHIFT, "shift")]
    {
        if combo.mods & bit != 0 {
            out.push_str(name);
            out.push('+');
        }
    }
    let key = match (combo.named, combo.c) {
        (Some(named), _) => named_key(named).0.to_owned(),
        (None, ' ') => "space".to_owned(),
        (None, '+') => "plus".to_owned(),
        (None, '-') => "minus".to_owned(),
        (None, ',') => "comma".to_owned(),
        (None, '`') => "backtick".to_owned(),
        (None, c) => c.to_string(),
    };
    out + &key
}

/// A special key's name in the keys file, and on screen (macOS's symbol,
/// then everywhere else's word).
fn named_key(named: Named) -> (&'static str, &'static str, &'static str) {
    match named {
        Named::Up => ("up", "↑", "Up"),
        Named::Down => ("down", "↓", "Down"),
        Named::Left => ("left", "←", "Left"),
        Named::Right => ("right", "→", "Right"),
        Named::Home => ("home", "↖", "Home"),
        Named::End => ("end", "↘", "End"),
        Named::PageUp => ("pageup", "⇞", "PgUp"),
        Named::PageDown => ("pagedown", "⇟", "PgDn"),
        Named::Insert => ("insert", "Ins", "Ins"),
        Named::Delete => ("delete", "⌦", "Del"),
        Named::Backspace => ("backspace", "⌫", "Backspace"),
        Named::Tab => ("tab", "⇥", "Tab"),
        Named::Enter => ("enter", "↩", "Enter"),
        Named::Escape => ("escape", "⎋", "Esc"),
        Named::F(n) => (
            F_KEYS[(n as usize).clamp(1, 12) - 1],
            F_KEYS[(n as usize).clamp(1, 12) - 1],
            F_NAMES[(n as usize).clamp(1, 12) - 1],
        ),
    }
}

const F_KEYS: [&str; 12] = ["f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12"];
const F_NAMES: [&str; 12] = ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"];

/// A key as the OS writes it: "⇧⌘D" on macOS, "Ctrl+Shift+D" on Linux
/// (whose command modifier is Ctrl+Shift already), "Alt+Shift+D" on Haiku.
/// CuteFish writes keys as a Mac does; there Temino's command modifier,
/// Ctrl+Shift, is ⇧⌘, since its Command key reaches apps as Ctrl.
pub fn display(combo: &Combo) -> String {
    if cfg!(target_os = "macos") {
        return glyphs(combo, false);
    }
    if crate::platform::cutefish() {
        return glyphs(combo, true);
    }
    let key = match (combo.named, combo.c) {
        (Some(named), _) => named_key(named).2.to_owned(),
        (None, ' ') => "Space".to_owned(),
        (None, c) => c.to_uppercase().collect(),
    };
    let option = if cfg!(target_os = "haiku") { "Option" } else { "Alt" };
    let mut held: Vec<&str> = Vec::new();
    if combo.mods & mods::COMMAND != 0 {
        held.extend(crate::platform::COMMAND_NAME.split('+'));
    }
    for (bit, name) in [(mods::CONTROL, "Ctrl"), (mods::OPTION, option), (mods::SHIFT, "Shift")] {
        if combo.mods & bit != 0 {
            held.push(name);
        }
    }
    let order = ["Ctrl", "Alt", "Option", "Shift"];
    held.sort_by_key(|name| order.iter().position(|o| o == name).unwrap_or(order.len()));
    held.dedup();
    held.push(&key);
    held.join("+")
}

/// A key in Mac glyphs, "⌃⌥⇧⌘D"; `shifted_command` when the command
/// modifier is held with Shift (CuteFish: Ctrl+Shift, as ⇧⌘).
fn glyphs(combo: &Combo, shifted_command: bool) -> String {
    let key = match (combo.named, combo.c) {
        (Some(named), _) => named_key(named).1.to_owned(),
        (None, ' ') => "Space".to_owned(),
        (None, c) => c.to_uppercase().collect(),
    };
    let mut held = combo.mods;
    if shifted_command && held & mods::COMMAND != 0 {
        held |= mods::SHIFT;
    }
    let mut out = String::new();
    for (bit, symbol) in [(mods::CONTROL, "⌃"), (mods::OPTION, "⌥"), (mods::SHIFT, "⇧"), (mods::COMMAND, "⌘")] {
        if held & bit != 0 {
            out.push_str(symbol);
        }
    }
    out + &key
}

/// A key pressed to bind: Err says why it can't be one. A plain letter
/// would stop it being typed, so a character needs ⌘, Ctrl or Option.
pub fn from_event(event: &KeyEvent) -> Result<Combo, &'static str> {
    let held = event.mods & (mods::SHIFT | mods::COMMAND | mods::CONTROL | mods::OPTION);
    let combo = match event.named {
        Some(named) => Combo { mods: held, named: Some(named), c: '\0' },
        None => match event.base_char().filter(|c| !c.is_control()) {
            Some(c) => Combo { mods: held, named: None, c },
            None => return Err("That key can't be a shortcut"),
        },
    };
    let function_key = matches!(combo.named, Some(Named::F(_)));
    if held & (mods::COMMAND | mods::CONTROL | mods::OPTION) == 0 && !function_key {
        return Err("Hold a modifier with it, so it isn't typed instead");
    }
    Ok(combo)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combo(text: &str) -> Combo {
        parse_combo(text).unwrap()
    }

    #[test]
    fn every_action_but_the_hotkey_is_in_a_group() {
        let grouped: Vec<Command> = GROUPS.iter().flat_map(|(_, commands)| commands.iter().copied()).collect();
        for command in ALL.into_iter().filter(|&command| command != Command::QuickTerminal) {
            assert_eq!(grouped.iter().filter(|&&c| c == command).count(), 1, "{command:?}");
        }
        assert_eq!(grouped.len(), ALL.len() - 1);
        assert_eq!(Command::SplitRight.label(), "Split right");
        assert_eq!(Command::Tab3.label(), "Go to tab 3");
    }

    #[test]
    fn keys_now_follow_the_file() {
        let (list, _) = parse("ctrl+t = new_tab\ncmd+d = split_down\ncmd+k = ignore\ncmd+j = text:ls\\r\n");
        // A key added keeps the default too.
        assert_eq!(keys_for(&list, Command::NewTab), [combo("cmd+t"), combo("ctrl+t")]);
        // A default taken by another action leaves its own without it.
        assert_eq!(keys_for(&list, Command::SplitRight), []);
        assert_eq!(keys_for(&list, Command::SplitDown), [combo("cmd+e"), combo("cmd+d")]);
        assert_eq!(keys_for(&list, Command::Clear), []);
        assert!(changed(&list, Command::Clear) && !changed(&list, Command::Paste));
        assert_eq!(owner(&list, &combo("cmd+d")), Some(Command::SplitDown));
        assert_eq!(owner(&list, &combo("cmd+v")), Some(Command::Paste));
        assert_eq!(owner(&list, &combo("cmd+k")), None);
        assert_eq!(typed(&list), [(combo("cmd+j"), b"ls\r".to_vec())]);
    }

    #[test]
    fn setting_a_key_rewrites_only_its_lines() {
        let file = "# my keys\nctrl+t = new_tab\ncmd+j = text:hi\n";
        let out = set(file, Command::NewTab, Some(combo("cmd+shift+n")));
        assert_eq!(out, "# my keys\ncmd+j = text:hi\ncmd+t = ignore\ncmd+shift+n = new_tab\n");
        let (list, errors) = parse(&out);
        assert!(errors.is_empty());
        assert_eq!(keys_for(&list, Command::NewTab), [combo("cmd+shift+n")]);
        // Back to the default: nothing of it is left in the file.
        assert_eq!(set(&out, Command::NewTab, Command::NewTab.default_combo()), "# my keys\ncmd+j = text:hi\n");
        // On no key: its default turned off.
        let (list, _) = parse(&set("", Command::Clear, None));
        assert_eq!(keys_for(&list, Command::Clear), []);
        // Taking a key that types text replaces it.
        let (list, _) = parse(&set(file, Command::Find, Some(combo("cmd+j"))));
        assert_eq!(keys_for(&list, Command::Find), [combo("cmd+j")]);
        assert!(typed(&list).is_empty());
        assert_eq!(remove(file, &combo("ctrl+t")), "# my keys\ncmd+j = text:hi\n");
    }

    #[test]
    fn a_default_given_away_stays_given_away() {
        // Split right's ⌘D was given to Split down; moving Split right
        // elsewhere doesn't turn ⌘D off.
        let file = "cmd+d = split_down\n";
        let (list, _) = parse(&set(file, Command::SplitRight, Some(combo("cmd+alt+d"))));
        assert_eq!(keys_for(&list, Command::SplitDown), [combo("cmd+e"), combo("cmd+d")]);
        assert_eq!(keys_for(&list, Command::SplitRight), [combo("cmd+alt+d")]);
    }

    #[test]
    fn written_keys_read_back() {
        for text in
            ["cmd+shift+]", "ctrl+alt+up", "cmd+=", "cmd+-", "cmd++", "cmd+,", "cmd+`", "ctrl+space", "f5", "cmd+enter"]
        {
            let combo = combo(text);
            let line = format!("{} = find", file_keys(&combo));
            assert_eq!(parse_line(&line), Some((combo, Bind::Action(Command::Find))), "{line}");
        }
    }

    #[test]
    fn keys_show_as_the_os_writes_them() {
        let shown = display(&combo("cmd+shift+d"));
        if cfg!(target_os = "macos") {
            assert_eq!(shown, "⇧⌘D");
            assert_eq!(display(&combo("ctrl+alt+left")), "⌃⌥←");
        } else if cfg!(target_os = "haiku") {
            assert_eq!(shown, "Alt+Shift+D");
        } else {
            assert_eq!(shown, "Ctrl+Shift+D");
            assert_eq!(display(&combo("ctrl+alt+left")), "Ctrl+Alt+Left");
        }
    }

    #[test]
    fn cutefish_writes_keys_in_mac_glyphs() {
        assert_eq!(glyphs(&combo("cmd+t"), true), "⇧⌘T");
        assert_eq!(glyphs(&combo("cmd+shift+b"), true), "⇧⌘B");
        assert_eq!(glyphs(&combo("ctrl+tab"), true), "⌃⇥");
        assert_eq!(glyphs(&combo("cmd+alt+left"), true), "⌥⇧⌘←");
        assert_eq!(glyphs(&combo("cmd+t"), false), "⌘T");
    }

    #[test]
    fn a_pressed_key_needs_a_modifier() {
        let press = |named, held, c: char| KeyEvent { named, mods: held, raw_char: c as u32, bytes: Vec::new() };
        assert_eq!(from_event(&press(None, mods::COMMAND | mods::SHIFT, 'D')), Ok(combo("cmd+shift+d")));
        assert!(from_event(&press(None, 0, 'd')).is_err());
        assert!(from_event(&press(None, mods::SHIFT, 'd')).is_err());
        assert_eq!(from_event(&press(Some(Named::F(5)), 0, '\0')), Ok(combo("f5")));
        assert_eq!(from_event(&press(Some(Named::Up), mods::OPTION, '\0')), Ok(combo("alt+up")));
    }
}
