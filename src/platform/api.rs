//! Everything shared code asks of the OS through `platform::`, in one list.
//!
//! Each entry becomes a method of the `Platform` trait, which every OS's
//! `Os` implements, and a free function (`platform::beep()`) that calls
//! it. An entry with a body is optional: the body is what an OS without
//! the feature gets (None, false, nothing). An entry without one must be
//! written by every OS, so the compiler names any that lacks it.
//!
//! A new platform function goes here, not only in `desktop/`: there it
//! would compile on macOS and Linux and break only the Haiku build.

use std::io;
use std::sync::mpsc::{Receiver, Sender};

use super::{Cursor, Os, ViewerKind, ViewerStyle};
use crate::Msg;

/// Starts a new window's core thread: given its events, the sender for
/// them, and the directory its first tab opens in.
pub type CoreStart = fn(Receiver<Msg>, Sender<Msg>, Option<String>);

/// Writes the trait and its free functions from one list of signatures.
macro_rules! platform_api {
    ($(
        $(#[$attr:meta])*
        fn $name:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)? $($default:block)? $(;)?
    )*) => {
        pub trait Platform {
            $(platform_api!(@item [$(#[$attr])* fn $name($($arg: $ty),*) $(-> $ret)?] $($default)?);)*
        }
        $(
            $(#[$attr])*
            pub fn $name($($arg: $ty),*) $(-> $ret)? {
                <Os as Platform>::$name($($arg),*)
            }
        )*
    };
    (@item [$($sig:tt)*] $default:block) => { $($sig)* $default };
    (@item [$($sig:tt)*]) => { $($sig)*; };
}

platform_api! {
    // The app and its windows.

    fn app_new(signature: &str);
    /// The first window: its title, its size in logical pixels, and where
    /// its events go.
    fn window_new(title: &str, width: u32, height: u32, sender: Sender<Msg>);
    /// Runs the application loop on the calling (main) thread until quit.
    fn app_run();
    fn quit();
    /// Opens another window, its first tab in `cwd`.
    fn new_window(cwd: Option<String>);
    /// Closes the calling core's window, once it's done; the last one quits.
    fn close_window();
    /// The window the calling core thread draws (1 for the first).
    fn window_no() -> u32;
    /// How many windows are open.
    fn window_count() -> usize;
    /// How a new window's core thread starts.
    fn on_new_window(start: CoreStart);
    /// Brings window `no` to the front, from any thread (a clicked
    /// notification's, on macOS).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn raise_window(no: u32) {
        let _ = no;
    }

    // The window.

    /// Takes a BGRA frame (physical pixels) and has the window show it.
    fn present(pixels: &[u8], width: u32, height: u32);
    fn set_title(title: &str);
    fn set_cursor(cursor: Cursor);
    /// Where the text caret is, in window pixels, for input methods.
    fn set_text_caret(x: i32, y: i32, height: i32);
    /// The color behind the frame, where the window shows past it (Haiku).
    fn set_background(rgb: [u8; 3]) {
        let _ = rgb;
    }
    /// Fills Settings ▸ Background with these names, `selected` marked
    /// (Haiku's menu; elsewhere the Settings tab picks it).
    fn set_background_menu(names: &[&str], selected: usize) {
        let _ = (names, selected);
    }
    /// Fills Settings ▸ Shell with these names, `selected` marked (Haiku).
    fn set_shell_menu(names: &[String], selected: usize) {
        let _ = (names, selected);
    }
    /// The quick terminal's hotkey, from anywhere on the desktop: it brings
    /// Temino's window to the front, and hides it again. False if the key
    /// can't be registered (macOS; see `QUICK_TERMINAL`).
    fn set_quick_terminal(combo: Option<&crate::bindings::Combo>) -> bool {
        let _ = combo;
        false
    }
    fn toggle_quick_terminal() {}
    /// Zen mode (macOS): the title bar only `margin` points tall, to drag
    /// the window by, and the traffic lights hidden.
    fn set_zen(on: bool, margin: f32) {
        let _ = (on, margin);
    }
    /// Blurs what shows through a see-through background (macOS).
    fn set_blur(on: bool) {
        let _ = on;
    }
    fn beep() {}
    /// A message the user must see, outside the window.
    fn alert(text: &str) {
        eprintln!("{text}");
    }

    // Viewers: native views laid over a pane's place (macOS; see `VIEWERS`).

    fn viewer_open(id: u64, kind: ViewerKind, target: &str, style: ViewerStyle) {
        let _ = (id, kind, target, style);
    }
    /// Where each viewer goes, in points from the window's top left, and
    /// whether it shows.
    fn viewer_place(frames: Vec<(u64, [f32; 4], bool)>) {
        let _ = frames;
    }
    fn viewer_close(id: u64) {
        let _ = id;
    }
    /// Takes browser `id` to `address`, keeping its history.
    fn viewer_go(id: u64, address: &str) {
        let _ = (id, address);
    }
    /// Gives the keyboard to viewer `id`, or with None back to the window's
    /// terminal.
    fn viewer_focus(id: Option<u64>) {
        let _ = id;
    }

    // Links, the clipboard, fonts.

    /// Opens a link in the default browser (or whatever handles its scheme).
    fn open_url(url: &str);
    fn clipboard_set(text: &str);
    fn clipboard_get() -> Option<String>;
    /// Image data on the clipboard (RGBA), if any: width, height, bytes.
    fn clipboard_image() -> Option<(usize, usize, Vec<u8>)> {
        None
    }
    /// The X11/Wayland primary selection (select to copy, middle-click to
    /// paste). Other systems have none.
    fn selection_set(text: &str) {
        let _ = text;
    }
    fn selection_get() -> Option<String> {
        None
    }
    /// `text` in the system's color emoji font at `size` pixels, shrunk to
    /// fit: its width, height and premultiplied RGBA rows (macOS).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn emoji(text: &str, size: f32, max_width: f32, max_height: f32) -> Option<(usize, usize, Vec<u8>)> {
        let _ = (text, size, max_width, max_height);
        None
    }
    /// The files of every fixed-pitch face the system knows (macOS; the
    /// others are found by scanning font folders).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn mono_font_files() -> Vec<String> {
        Vec::new()
    }

    // Processes and their terminals.

    /// Starts `argv` on a new pseudo-terminal; returns (pid, master fd).
    fn spawn(argv: &[String], env: &[String], cwd: &str, columns: u16, rows: u16) -> io::Result<(i32, i32)>;
    /// The child half of `spawn` where it re-runs Temino as `temino
    /// --pty-exec ...` (Haiku): sets up the terminal and execs the program.
    /// Returns only on failure.
    #[cfg_attr(not(target_os = "haiku"), allow(dead_code))]
    fn pty_exec(args: &[String]) -> i32 {
        let _ = args;
        127
    }
    fn pty_resize(master: i32, columns: u16, rows: u16, pixel_width: u32, pixel_height: u32);
    /// Blocks until `pid` exits and returns its exit code.
    fn wait(pid: i32) -> i32;
    fn hangup(pid: i32);
    /// The process group in front on the terminal `master`: the running job.
    fn foreground_group(master: i32) -> i32;
    fn process_group(pid: i32) -> i32;
    /// The user's full name, when the system keeps one apart from $USER.
    fn user_name() -> Option<String> {
        None
    }
}
