//! The command table: every command a key can run, its name in the keys
//! file, its default shortcut and its name in Settings. Menus, hints on
//! screen and the key handlers all read their keys from here, so a menu
//! can't show one key while another runs the command.

use super::*;

/// A command a key can run. `ALL` lists them in the table's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
// CopyCommand copies a shell command: its name says so, as the keys file's does.
#[allow(clippy::enum_variant_names)]
pub enum Command {
    NewWindow,
    NewTab,
    ClosePane,
    SplitRight,
    SplitDown,
    SplitUp,
    NewBrowserTab,
    BrowserPane,
    ZoomPane,
    ZenMode,
    NextTab,
    PreviousTab,
    NextPane,
    PreviousPane,
    PaneLeft,
    PaneRight,
    PaneUp,
    PaneDown,
    Tab1,
    Tab2,
    Tab3,
    Tab4,
    Tab5,
    Tab6,
    Tab7,
    Tab8,
    Tab9,
    ToggleTabList,
    ExtendTabList,
    CompactTabList,
    MarkImportant,
    MarkWaiting,
    MarkLater,
    JumpToAgent,
    JumpToNewestAgent,
    Recap,
    Copy,
    CopyCommand,
    Paste,
    SelectAll,
    Undo,
    Clear,
    Find,
    FindNext,
    FindPrevious,
    PreviousBlock,
    NextBlock,
    BiggerText,
    SmallerText,
    DefaultTextSize,
    Settings,
    CheckForUpdates,
    QuickTerminal,
    Quit,
}

use Command::*;

/// Every command, in the order the keys file's template lists them. When
/// two defaults fit a key equally well, the earlier one runs.
pub const ALL: [Command; Quit as usize + 1] = [
    NewWindow,
    NewTab,
    ClosePane,
    SplitRight,
    SplitDown,
    SplitUp,
    NewBrowserTab,
    BrowserPane,
    ZoomPane,
    ZenMode,
    NextTab,
    PreviousTab,
    NextPane,
    PreviousPane,
    PaneLeft,
    PaneRight,
    PaneUp,
    PaneDown,
    Tab1,
    Tab2,
    Tab3,
    Tab4,
    Tab5,
    Tab6,
    Tab7,
    Tab8,
    Tab9,
    ToggleTabList,
    ExtendTabList,
    CompactTabList,
    MarkImportant,
    MarkWaiting,
    MarkLater,
    JumpToAgent,
    JumpToNewestAgent,
    Recap,
    Copy,
    CopyCommand,
    Paste,
    SelectAll,
    Undo,
    Clear,
    Find,
    FindNext,
    FindPrevious,
    PreviousBlock,
    NextBlock,
    BiggerText,
    SmallerText,
    DefaultTextSize,
    Settings,
    CheckForUpdates,
    QuickTerminal,
    Quit,
];

/// ⌘1…9 picks a tab. Linux desktops usually keep Super+1…9 for their dock,
/// so there the shortcut adds Alt: Super+Alt+1 (Command+Option on a Mac
/// keyboard) or Ctrl+Shift+Alt+1. Plain ⌘1 still works there (ALIASES).
const fn tab_key(mac: &'static str, linux: &'static str) -> &'static str {
    if cfg!(target_os = "linux") {
        linux
    } else {
        mac
    }
}

impl Command {
    /// The command's name in the keys file, its default keys ("" for
    /// none; "cmd" is the shortcut modifier on every platform), and its
    /// name in Settings.
    const fn spec(self) -> (&'static str, &'static str, &'static str) {
        match self {
            NewWindow => ("new_window", "cmd+n", "New window"),
            NewTab => ("new_tab", "cmd+t", "New tab"),
            ClosePane => ("close_pane", "cmd+w", "Close pane"),
            SplitRight => ("split_right", "cmd+d", "Split right"),
            SplitDown => ("split_down", "cmd+e", "Split down"),
            SplitUp => ("split_up", "cmd+shift+e", "Split up"),
            NewBrowserTab => ("new_browser_tab", "cmd+alt+t", "New browser tab"),
            BrowserPane => ("browser_pane", "cmd+alt+b", "Open browser pane"),
            ZoomPane => ("zoom_pane", "cmd+enter", "Zoom pane"),
            ZenMode => ("zen_mode", "cmd+shift+enter", "Zen mode: just this tab"),
            NextTab => ("next_tab", "cmd+shift+]", "Next tab"),
            PreviousTab => ("previous_tab", "cmd+shift+[", "Previous tab"),
            NextPane => ("next_pane", "cmd+]", "Next pane"),
            PreviousPane => ("previous_pane", "cmd+[", "Previous pane"),
            PaneLeft => ("pane_left", "cmd+alt+left", "Pane to the left"),
            PaneRight => ("pane_right", "cmd+alt+right", "Pane to the right"),
            PaneUp => ("pane_up", "cmd+alt+up", "Pane above"),
            PaneDown => ("pane_down", "cmd+alt+down", "Pane below"),
            Tab1 => ("tab_1", tab_key("cmd+1", "cmd+alt+1"), "Go to tab 1"),
            Tab2 => ("tab_2", tab_key("cmd+2", "cmd+alt+2"), "Go to tab 2"),
            Tab3 => ("tab_3", tab_key("cmd+3", "cmd+alt+3"), "Go to tab 3"),
            Tab4 => ("tab_4", tab_key("cmd+4", "cmd+alt+4"), "Go to tab 4"),
            Tab5 => ("tab_5", tab_key("cmd+5", "cmd+alt+5"), "Go to tab 5"),
            Tab6 => ("tab_6", tab_key("cmd+6", "cmd+alt+6"), "Go to tab 6"),
            Tab7 => ("tab_7", tab_key("cmd+7", "cmd+alt+7"), "Go to tab 7"),
            Tab8 => ("tab_8", tab_key("cmd+8", "cmd+alt+8"), "Go to tab 8"),
            Tab9 => ("tab_9", tab_key("cmd+9", "cmd+alt+9"), "Go to tab 9"),
            ToggleTabList => ("toggle_tab_list", "cmd+b", "Show or hide tabs"),
            ExtendTabList => ("extend_tab_list", "cmd+shift+b", "Extended tab list"),
            CompactTabList => ("compact_tab_list", "cmd+\\", "Compact or full tab list"),
            MarkImportant => ("mark_important", "cmd+shift+i", "Mark tab important"),
            MarkWaiting => ("mark_waiting", "cmd+l", "Mark tab waiting"),
            MarkLater => ("mark_later", "cmd+shift+l", "Mark tab for later"),
            JumpToAgent => ("jump_to_agent", "cmd+`", "Jump to what needs you"),
            JumpToNewestAgent => ("jump_to_newest_agent", "cmd+shift+`", "Jump to newest need"),
            Recap => ("recap", "cmd+i", "Recap this pane"),
            Copy => ("copy", "cmd+c", "Copy"),
            CopyCommand => ("copy_command", "cmd+shift+c", "Copy command"),
            Paste => ("paste", "cmd+v", "Paste"),
            SelectAll => ("select_all", "cmd+a", "Select all"),
            Undo => ("undo", "cmd+z", "Undo"),
            Clear => ("clear", "cmd+k", "Clear"),
            Find => ("find", "cmd+f", "Find"),
            FindNext => ("find_next", "cmd+g", "Find next"),
            FindPrevious => ("find_previous", "cmd+shift+g", "Find previous"),
            PreviousBlock => ("previous_block", "cmd+up", "Previous command"),
            NextBlock => ("next_block", "cmd+down", "Next command"),
            BiggerText => ("bigger_text", "cmd+=", "Bigger text"),
            SmallerText => ("smaller_text", "cmd+-", "Smaller text"),
            DefaultTextSize => ("default_text_size", "cmd+0", "Default text size"),
            Settings => ("settings", "cmd+,", "Settings"),
            CheckForUpdates => ("check_for_updates", "cmd+u", "Check for updates"),
            QuickTerminal => ("quick_terminal", "", "Quick terminal"),
            Quit => ("quit", "cmd+q", "Quit Temino"),
        }
    }

    /// The name the keys file knows it by: `split_down`.
    pub const fn name(self) -> &'static str {
        self.spec().0
    }

    /// Its default keys as the keys file writes them ("" for none).
    pub const fn default_keys(self) -> &'static str {
        self.spec().1
    }

    /// Its name as Settings shows it.
    pub const fn label(self) -> &'static str {
        self.spec().2
    }

    /// Whether the pane runs it (Pane::command), not the window.
    pub const fn is_pane(self) -> bool {
        matches!(
            self,
            Copy | CopyCommand
                | Paste
                | SelectAll
                | Undo
                | Clear
                | Find
                | FindNext
                | FindPrevious
                | PreviousBlock
                | NextBlock
        )
    }

    /// The command the keys file calls `name`.
    pub fn from_name(name: &str) -> Option<Command> {
        ALL.into_iter().find(|command| command.name() == name)
    }

    /// Its default shortcut.
    pub fn default_combo(self) -> Option<Combo> {
        parse_combo(self.default_keys())
    }

    /// Its default shortcut as a key event: what menus send.
    pub fn default_event(self) -> Option<KeyEvent> {
        self.default_combo().map(|combo| combo.event())
    }

    /// Its default shortcut as the OS writes it ("⇧⌘D", "Ctrl+Shift+D"):
    /// the hint beside it in Temino's own menus. Empty when it has none.
    pub fn shown(self) -> String {
        self.default_combo().map(|combo| display(&combo)).unwrap_or_default()
    }
}

/// More keys that run a command by default, besides the one in its row:
/// never shown, never offered in Settings, and given up to a keys file
/// line for them like any default.
const ALIASES: &[(Command, &str)] = &[
    (PreviousTab, "cmd+pageup"),
    (NextTab, "cmd+pagedown"),
    (NextTab, "ctrl+tab"),
    (PreviousTab, "ctrl+shift+tab"),
    // Linux: ⌘1…9 (or Alt+1…9, which the window sends as ⌘) besides ⌘⌥1…9.
    (Tab1, tab_key("", "cmd+1")),
    (Tab2, tab_key("", "cmd+2")),
    (Tab3, tab_key("", "cmd+3")),
    (Tab4, tab_key("", "cmd+4")),
    (Tab5, tab_key("", "cmd+5")),
    (Tab6, tab_key("", "cmd+6")),
    (Tab7, tab_key("", "cmd+7")),
    (Tab8, tab_key("", "cmd+8")),
    (Tab9, tab_key("", "cmd+9")),
];

/// Every default key: each command's own, then the aliases.
fn defaults() -> &'static [(Command, Combo)] {
    static DEFAULTS: std::sync::OnceLock<Vec<(Command, Combo)>> = std::sync::OnceLock::new();
    DEFAULTS.get_or_init(|| {
        let own = ALL.iter().map(|&command| (command, command.default_keys()));
        own.chain(ALIASES.iter().copied()).filter_map(|(command, keys)| Some((command, parse_combo(keys)?))).collect()
    })
}

/// The key a shifted symbol is on (US layout), as a default names it:
/// ⇧[ can arrive as '{'. '+' is '=''s key, with or without Shift.
fn unshifted(c: char, shift: bool) -> char {
    match (c, shift) {
        ('+', _) => '=',
        ('~', _) => '`',
        ('{', true) => '[',
        ('}', true) => ']',
        (c, _) => c,
    }
}

/// The command a key runs by default (the keys file aside), if any.
///
/// Command and Control must be held as the default has them. Shift and
/// Option may be held besides, so ⇧⌘T is still a new tab; then the
/// default naming more of what's held wins (⇧⌘E splits up, ⌘E down), and
/// between equals the earlier in the table.
pub fn default_command(event: &KeyEvent) -> Option<Command> {
    closest(event, |_| true)
}

/// The pane's own command a key runs by default: as `default_command`,
/// among the pane's commands alone. A key that reaches the pane itself
/// (the remote-control API's `send_keys`) gets the pane's nearest one, as
/// ⌘⌥↑ there selects the previous command, though in the window it's a
/// move to the pane above.
pub fn pane_command(event: &KeyEvent) -> Option<Command> {
    closest(event, Command::is_pane)
}

fn closest(event: &KeyEvent, among: impl Fn(Command) -> bool) -> Option<Command> {
    let held = event.mods & (mods::SHIFT | mods::COMMAND | mods::CONTROL | mods::OPTION);
    let exact = mods::COMMAND | mods::CONTROL;
    let c = event.base_char().map(|c| unshifted(c, held & mods::SHIFT != 0));
    let mut best: Option<(u32, Command)> = None;
    for &(command, combo) in defaults().iter().filter(|(command, _)| among(*command)) {
        if combo.mods & exact != held & exact || combo.mods & !held != 0 {
            continue;
        }
        let same_key = match combo.named {
            Some(named) => event.named == Some(named),
            None => event.named.is_none() && c == Some(combo.c),
        };
        let fit = combo.mods.count_ones();
        if same_key && best.is_none_or(|(best, _)| fit > best) {
            best = Some((fit, command));
        }
    }
    best.map(|(_, command)| command)
}

/// The character a menu shows for a key: the symbol Shift types on it
/// ("{" for ⇧⌘[), '+' for '=' (⌘+ is how menus write bigger text), and a
/// letter in capitals with Shift.
#[cfg_attr(not(any(target_os = "macos", target_os = "haiku")), allow(dead_code))]
pub fn menu_char(combo: &Combo) -> char {
    let shift = combo.mods & mods::SHIFT != 0;
    match (combo.c, shift) {
        ('[', true) => '{',
        (']', true) => '}',
        ('`', true) => '~',
        ('=', _) => '+',
        (c, true) => c.to_ascii_uppercase(),
        (c, false) => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_lists_every_command_once() {
        for (index, command) in ALL.into_iter().enumerate() {
            assert_eq!(command as usize, index, "{command:?} out of place in ALL");
            assert_eq!(Command::from_name(command.name()), Some(command));
            assert!(!command.label().is_empty(), "{command:?}");
        }
    }

    #[test]
    fn every_default_key_runs_its_own_command() {
        for (command, combo) in defaults() {
            assert_eq!(default_command(&combo.event()), Some(*command), "{}", file_keys(combo));
        }
        // Only the quick terminal's hotkey has no default.
        let none: Vec<Command> = ALL.into_iter().filter(|c| c.default_combo().is_none()).collect();
        assert_eq!(none, [QuickTerminal]);
    }

    #[test]
    fn no_two_defaults_share_a_key() {
        let all = defaults();
        for (i, (a, combo)) in all.iter().enumerate() {
            for (b, other) in &all[i + 1..] {
                assert_ne!(combo, other, "{a:?} and {b:?} both on {}", file_keys(combo));
            }
        }
    }

    fn press(named: Option<Named>, held: u32, raw: char) -> KeyEvent {
        KeyEvent { named, mods: held, raw_char: raw as u32, bytes: Vec::new() }
    }

    #[test]
    fn extra_shift_or_option_still_runs_the_closest_default() {
        let (cmd, shift, option) = (mods::COMMAND, mods::SHIFT, mods::OPTION);
        let run = |held, c| default_command(&press(None, held, c));
        assert_eq!(run(cmd | shift, 't'), Some(NewTab));
        assert_eq!(run(cmd | option, 'd'), Some(SplitRight));
        assert_eq!(run(cmd | shift, 'e'), Some(SplitUp));
        assert_eq!(run(cmd | option | shift, 'b'), Some(BrowserPane));
        assert_eq!(run(cmd | option, 'i'), Some(Recap));
        assert_eq!(run(cmd | option | shift, 'c'), Some(CopyCommand));
        // Shifted symbols, as some systems send them.
        assert_eq!(run(cmd | shift, '{'), Some(PreviousTab));
        assert_eq!(run(cmd | shift, '}'), Some(NextTab));
        assert_eq!(run(cmd, '{'), None);
        assert_eq!(run(cmd | shift, '~'), Some(JumpToNewestAgent));
        assert_eq!(run(cmd, '~'), Some(JumpToAgent));
        assert_eq!(run(cmd, '+'), Some(BiggerText));
        assert_eq!(run(cmd | shift, '='), Some(BiggerText));
        let named = |named, held| default_command(&press(Some(named), held, '\0'));
        assert_eq!(named(Named::Up, cmd | option | shift), Some(PaneUp));
        assert_eq!(named(Named::Up, cmd | shift), Some(PreviousBlock));
        assert_eq!(named(Named::Enter, cmd | shift | option), Some(ZenMode));
        assert_eq!(named(Named::PageUp, cmd | shift), Some(PreviousTab));
        assert_eq!(named(Named::Tab, mods::CONTROL | option), Some(NextTab));
        assert_eq!(named(Named::Tab, mods::CONTROL | shift), Some(PreviousTab));
        assert_eq!(named(Named::Left, cmd), None);
        // ⌘1 picks a tab everywhere, ⌘⌥1 too.
        assert_eq!(run(cmd, '1'), Some(Tab1));
        assert_eq!(run(cmd | option, '9'), Some(Tab9));
    }

    /// What a ⌘ key sent straight to a pane (remote control's send_keys)
    /// ran before the command table: the pane's own match, which took any
    /// Shift or Option with it.
    fn pane_before(event: &KeyEvent) -> Option<Command> {
        match (event.named, event.base_char()?) {
            (Some(Named::Up), _) => Some(PreviousBlock),
            (Some(Named::Down), _) => Some(NextBlock),
            (Some(_), _) => None,
            (None, 'c') if event.mods & mods::SHIFT != 0 => Some(CopyCommand),
            (None, 'c') => Some(Copy),
            (None, 'v') => Some(Paste),
            (None, 'k') => Some(Clear),
            (None, 'f') => Some(Find),
            (None, 'g') if event.mods & mods::SHIFT != 0 => Some(FindPrevious),
            (None, 'g') => Some(FindNext),
            (None, 'a') => Some(SelectAll),
            (None, 'z') => Some(Undo),
            _ => None,
        }
    }

    #[test]
    fn keys_sent_to_a_pane_run_what_they_ran_before() {
        // ⌘⌥↑ is the pane above in the window, but the previous command
        // when it's sent to the pane itself.
        let up = press(Some(Named::Up), mods::COMMAND | mods::OPTION, '\0');
        assert_eq!(default_command(&up), Some(PaneUp));
        assert_eq!(pane_command(&up), Some(PreviousBlock));
        let mut keys: Vec<KeyEvent> = [Named::Up, Named::Down, Named::Left, Named::Right, Named::Enter, Named::PageUp]
            .into_iter()
            .map(|named| press(Some(named), 0, '\0'))
            .collect();
        keys.extend("abcdefghijklmnopqrstuvwxyz0123456789[]`=-,\\".chars().map(|c| press(None, 0, c)));
        for key in keys {
            for extra in [0, mods::SHIFT, mods::OPTION, mods::SHIFT | mods::OPTION] {
                let event = KeyEvent { mods: mods::COMMAND | extra, ..key.clone() };
                assert_eq!(pane_command(&event), pane_before(&event), "{:?} {extra:#x}", (event.named, event.raw_char));
            }
        }
        // Every pane command is the pane's, and only those.
        for command in ALL {
            let pane = command.default_event().is_some_and(|event| pane_command(&event) == Some(command));
            assert_eq!(pane, command.is_pane(), "{command:?}");
        }
    }

    #[test]
    fn plain_and_control_keys_are_no_shortcuts() {
        for held in [0, mods::SHIFT, mods::OPTION, mods::CONTROL, mods::CONTROL | mods::SHIFT] {
            for c in "abcdefghijklmnopqrstuvwxyz0123456789[]`=-,\\".chars() {
                assert_eq!(default_command(&press(None, held, c)), None, "{held:#x} {c}");
            }
        }
        // Command with Control is never a default.
        assert_eq!(default_command(&press(None, mods::COMMAND | mods::CONTROL, 't')), None);
    }

    #[test]
    fn menus_write_shifted_symbols_and_capitals() {
        let shown = |keys| menu_char(&parse_combo(keys).unwrap());
        assert_eq!(shown("cmd+shift+["), '{');
        assert_eq!(shown("cmd+shift+`"), '~');
        assert_eq!(shown("cmd+="), '+');
        assert_eq!(shown("cmd+shift+i"), 'I');
        assert_eq!(shown("cmd+t"), 't');
    }
}
