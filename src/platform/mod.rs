//! The window system, behind one interface: Haiku's Be API through
//! `src/haiku/shim.cpp`, or winit + softbuffer on Linux and macOS. Both
//! deliver the same events and take finished BGRA frames to show.

use crate::keys::Named;
use crate::units::{Point, Points};

// Shared code reaches the OS only through `api`'s list (`Platform`), so a
// function one OS lacks fails every build, not just that OS's.
mod api;
pub use api::*;

#[cfg(target_os = "haiku")]
mod haiku;
#[cfg(target_os = "haiku")]
use haiku::Os;

mod haiku_menu;

#[cfg(not(target_os = "haiku"))]
mod desktop;
#[cfg(not(target_os = "haiku"))]
use desktop::Os;

/// Modifier bits, in Haiku's encoding (`B_SHIFT_KEY` and friends). Command
/// is the shortcut modifier: Alt on Haiku, Cmd on macOS, Ctrl+Shift (or
/// Super) on Linux. Option is the Meta key the shell sees.
pub mod mods {
    pub const SHIFT: u32 = 0x01;
    pub const COMMAND: u32 = 0x02;
    pub const CONTROL: u32 = 0x04;
    pub const OPTION: u32 = 0x40;
}

/// The shortcut modifier's name, for hints on screen.
pub const COMMAND_NAME: &str = if cfg!(target_os = "haiku") {
    "Alt"
} else if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl+Shift"
};

/// A shortcut with the command modifier, as the OS writes it: "⌘T" on
/// macOS, "Alt+T" on Haiku, "Ctrl+Shift+T" on Linux. CuteFish writes keys
/// as a Mac does, and its Command key reaches apps as Ctrl, so Temino's
/// Ctrl+Shift there is ⇧⌘.
pub fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("{COMMAND_NAME}{key}")
    } else if cutefish() {
        format!("⇧⌘{key}")
    } else {
        format!("{COMMAND_NAME}+{key}")
    }
}

/// A Control-key combination a program reads (Ctrl+C interrupts): "⌃C" on
/// CuteFish, which writes keys as a Mac does, else "Ctrl+C".
pub fn control(key: &str) -> String {
    if cutefish() {
        format!("⌃{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// Whether this is the CuteFish desktop (`XDG_CURRENT_DESKTOP=Cutefish`):
/// its menu bar, its Mac-style keys and its greys. Linux only.
pub fn cutefish() -> bool {
    #[cfg(target_os = "linux")]
    {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| is_cutefish(&desktop)))
    }
    #[cfg(not(target_os = "linux"))]
    false
}

/// `XDG_CURRENT_DESKTOP` names CuteFish: a colon-separated list.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn is_cutefish(desktop: &str) -> bool {
    desktop.split(':').any(|name| name.trim().eq_ignore_ascii_case("cutefish"))
}

/// CuteFish's appearance: Dark mode, and its accent color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub dark: bool,
    pub accent: u32,
}

/// CuteFish's accent colors, by the index Settings ▸ Appearance saves:
/// blue, red, green, purple, pink, orange, grey.
const ACCENTS: [u32; 7] = [0x1a76ff, 0xff5c6d, 0x35bf56, 0x8266ff, 0xca64ac, 0xfea042, 0x4f596b];

/// The desktop's look on CuteFish, read from its settings file each time
/// (it's tiny), so a change shows when the window next comes to the front.
pub fn cutefish_look() -> Option<Look> {
    if !cutefish() {
        return None;
    }
    let dir = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|dir| !dir.is_empty())
        .unwrap_or_else(|| format!("{}/.config", std::env::var("HOME").unwrap_or_default()));
    Some(parse_look(&std::fs::read_to_string(format!("{dir}/cutefish/services.conf")).unwrap_or_default()))
}

/// `[Appearance]` of CuteFish's services.conf (a Qt ini file): DarkMode,
/// and AccentColor as an index into ACCENTS (missing is blue).
fn parse_look(text: &str) -> Look {
    let mut look = Look { dark: false, accent: ACCENTS[0] };
    let mut group = "";
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|line| line.strip_suffix(']')) {
            group = name;
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| group == "Appearance") else { continue };
        match key.trim() {
            "DarkMode" => look.dark = value.trim().eq_ignore_ascii_case("true"),
            "AccentColor" => {
                if let Some(&rgb) = value.trim().parse::<usize>().ok().and_then(|index| ACCENTS.get(index)) {
                    look.accent = rgb;
                }
            }
            _ => {}
        }
    }
    look
}

/// The OS's name: told to the model, and the host name when there's none.
pub const OS_NAME: &str = if cfg!(target_os = "haiku") {
    "Haiku"
} else if cfg!(target_os = "macos") {
    "macOS"
} else {
    "Linux"
};

#[derive(Debug, Clone)]
pub struct KeyEvent {
    /// The special key it is (arrows, Enter, F-keys…), if any.
    pub named: Option<Named>,
    pub mods: u32,
    /// The unmodified character of the key.
    pub raw_char: u32,
    /// The UTF-8 the keymap produced (control characters included).
    pub bytes: Vec<u8>,
}

impl KeyEvent {
    pub fn shift(&self) -> bool {
        self.mods & mods::SHIFT != 0
    }
    pub fn ctrl(&self) -> bool {
        self.mods & mods::CONTROL != 0
    }
    pub fn cmd(&self) -> bool {
        self.mods & mods::COMMAND != 0
    }
    pub fn option(&self) -> bool {
        self.mods & mods::OPTION != 0
    }
    /// Editing by word (with ⌫ and ←/→), besides Ctrl: Option on a Mac.
    /// On Haiku in UTM a Mac keyboard's Option arrives as the Command (Alt)
    /// key and ⌘ as Option, so the two swap there. On Linux it's Alt, as in
    /// bash and fish (Alt+Backspace deletes a word). Both together stay pane
    /// navigation.
    pub fn word_mod(&self) -> bool {
        if cfg!(target_os = "haiku") {
            self.cmd() && !self.option()
        } else if cfg!(target_os = "macos") {
            self.option() && !self.cmd()
        } else {
            self.option() && !self.cmd() && !self.ctrl()
        }
    }
    /// Mac editing keys: ⌘+←/→ jumps to the start or end of the line.
    pub fn line_mod(&self) -> bool {
        if cfg!(target_os = "haiku") {
            self.option() && !self.cmd()
        } else if cfg!(target_os = "macos") {
            self.cmd() && !self.option()
        } else {
            false
        }
    }
    /// The unmodified character of the key, lowercased.
    pub fn base_char(&self) -> Option<char> {
        char::from_u32(self.raw_char).map(|c| c.to_ascii_lowercase())
    }
}

#[derive(Debug, Clone)]
pub enum UiEvent {
    Key(KeyEvent),
    /// Mouse events are at a point in the window's logical points.
    MouseDown {
        at: Point<Points>,
        buttons: i32,
        clicks: i32,
        mods: u32,
    },
    MouseUp {
        at: Point<Points>,
    },
    MouseMoved {
        at: Point<Points>,
        buttons: i32,
    },
    /// In wheel notches (3 lines each), positive down; `precise` for a
    /// trackpad's continuous, fractional deltas.
    Wheel {
        dx: f32,
        dy: f32,
        at: Point<Points>,
        mods: u32,
        precise: bool,
    },
    /// The window's size in logical pixels, and physical pixels per logical one.
    Resize {
        width: u32,
        height: u32,
        scale: f32,
    },
    Focus(bool),
    /// The modifier keys held now, when that changes (desktop only).
    #[allow(dead_code)]
    Modifiers(u32),
    Close,
    /// Another window is quitting the app: finish and close this one too
    /// (desktop only).
    #[allow(dead_code)]
    Quit,
    /// This window now keeps the tabs for the next launch: the one that did
    /// closed (desktop only).
    #[allow(dead_code)]
    Primary,
    /// Settings ▸ Background picked this entry of `theme::BACKGROUNDS`
    /// (Haiku's menu; elsewhere the Settings tab sets it).
    #[allow(dead_code)]
    Background(usize),
    /// An input method committed this text.
    Text(String),
    /// An input method is composing this (empty: nothing).
    Preedit(String),
    /// Settings ▸ Shell picked this entry of `shells::KINDS` (Haiku's menu).
    #[allow(dead_code)]
    Shell(usize),
    /// The window lost some of its picture and has no copy of it: draw the
    /// frame again (Haiku, when frames go straight to the screen).
    #[allow(dead_code)]
    Redraw,
}

/// Mouse button bits, as Haiku numbers them.
pub mod buttons {
    #[allow(dead_code)] // only the desktop backend sets it by name
    pub const PRIMARY: i32 = 1;
    pub const SECONDARY: i32 = 2;
    pub const TERTIARY: i32 = 4;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cursor {
    IBeam = 0,
    Arrow = 1,
    ResizeColumn = 2,
    ResizeRow = 3,
    Link = 4,
}

/// Whether a hotkey from anywhere can bring the window (macOS).
pub const QUICK_TERMINAL: bool = cfg!(target_os = "macos");

/// The title bar Temino draws over the top of the window, in points: as
/// tall as Chrome's tab strip (macOS). Elsewhere the system draws one.
pub const TITLEBAR: f32 = if cfg!(target_os = "macos") { 40.0 } else { 0.0 };

/// Whether links open in built-in viewers (native views laid over the
/// pane's place); elsewhere they go to the system's app.
pub const VIEWERS: bool = cfg!(target_os = "macos");

/// What a viewer shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewerKind {
    /// A text file to edit; RTF stays rich.
    Text = 0,
    /// A web page, or a local page, PDF or SVG.
    Web = 1,
    Image = 2,
}

/// The theme a viewer is drawn in: sRGB colors, the text size in points.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ViewerStyle {
    pub background: [f32; 3],
    pub text: [f32; 3],
    pub accent: [f32; 3],
    pub selection: [f32; 3],
    /// Its header bar, the line under it, and its secondary text.
    pub header: [f32; 3],
    pub divider: [f32; 3],
    pub dim: [f32; 3],
    pub faint: [f32; 3],
    pub font_size: f32,
    pub dark: bool,
}

/// What a viewer tells the app.
#[derive(Clone, Debug)]
pub enum ViewerEvent {
    /// Clicked into: it has the keyboard now.
    Focused,
    Title(String),
    /// A page went to this address.
    Url(String),
    /// Whether it has unsaved changes.
    Dirty(bool),
    Failed(String),
    /// Its close button was clicked.
    Close,
    /// Enter in a browser's address bar: what was typed there.
    Address(String),
}

#[cfg(test)]
mod look_tests {
    use super::*;

    #[test]
    fn cutefish_is_found_in_the_desktop_list() {
        assert!(is_cutefish("Cutefish"));
        assert!(is_cutefish("ubuntu:CuteFish"));
        assert!(!is_cutefish("GNOME"));
        assert!(!is_cutefish(""));
    }

    #[test]
    fn cutefish_look_reads_its_appearance_group() {
        let look = parse_look("[Appearance]\nDarkMode=true\nAccentColor=2\n[Other]\nDarkMode=false\n");
        assert_eq!(look, Look { dark: true, accent: 0x35bf56 });
        // Missing keys: light, blue; an index past the list keeps blue.
        assert_eq!(parse_look(""), Look { dark: false, accent: 0x1a76ff });
        assert_eq!(parse_look("[Appearance]\nAccentColor=99\n").accent, 0x1a76ff);
        assert!(!parse_look("[General]\nDarkMode=true\n").dark);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn alt_edits_by_word_on_linux() {
        let key = |mods| KeyEvent { named: None, mods, raw_char: 0, bytes: Vec::new() };
        assert!(key(mods::OPTION).word_mod());
        assert!(!key(mods::OPTION | mods::COMMAND).word_mod());
        assert!(!key(mods::OPTION | mods::CONTROL).word_mod());
        assert!(!key(0).word_mod());
    }
}
