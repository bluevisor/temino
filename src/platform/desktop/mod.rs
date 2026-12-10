//! Linux and macOS: a winit window, the clipboard through arboard, and a
//! Unix pseudo-terminal. On Linux each finished frame is shown through
//! softbuffer; on macOS frames render straight into the window's Metal
//! layer (src/macos/shim.m, which also has the menu bar).
//!
//! winit wants the main thread, so the core thread talks to it through an
//! event-loop proxy: `present` parks the newest frame and wakes the loop,
//! which copies it into the window. Events go the other way as `UiEvent`s.
//!
//! Each window has a core thread of its own (an `App`), numbered from 1:
//! what a core thread asks for goes to its window, by `window_no`.

use crate::Locked;
use std::cell::{Cell, RefCell};
use std::io;
use std::num::NonZeroU32;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition};
use winit::event::{ElementState, Ime, KeyEvent as WinitKey, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Window, WindowId};

use super::QUICK_TERMINAL;
use super::{buttons, mods, CoreStart, Cursor, KeyEvent, Platform, UiEvent, ViewerKind, ViewerStyle};
use crate::keys::Named;
use crate::Msg;

#[cfg(target_os = "linux")]
mod cutefish;
mod window;
use window::*;

#[cfg(target_os = "macos")]
extern "C" {
    /// Gives window `window`'s view the Metal layer that src/metal.rs
    /// renders into; detach lets it go with the window.
    fn temino_metal_attach(view: *mut std::ffi::c_void, window: u32);
    fn temino_metal_detach(window: u32);
    /// Makes the title bar `height` points tall, traffic lights centered.
    fn temino_titlebar(view: *mut std::ffi::c_void, height: f64);
    /// Zen mode: a title bar `height` points tall, without traffic lights.
    fn temino_zen(view: *mut std::ffi::c_void, on: bool, height: f64);
    /// Blurs what shows through the background, within the rounded corners.
    fn temino_blur(view: *mut std::ffi::c_void, on: bool);
    fn temino_hotkey(keycode: u32, modifiers: u32);
    fn temino_toggle_window();
    fn temino_mono_font_files(out: *mut u8, capacity: usize) -> usize;
    fn temino_emoji(
        text: *const std::ffi::c_char,
        size: f32,
        max_width: f32,
        max_height: f32,
        out: *mut u8,
        capacity: usize,
        width: *mut u32,
        height: *mut u32,
    ) -> bool;
    /// Puts a host for window `window`'s viewers over the view; their events
    /// go to `callback`. Viewer ids carry their window in the top 32 bits.
    fn temino_viewer_init(
        view: *mut std::ffi::c_void,
        window: u32,
        callback: extern "C" fn(u64, i32, *const std::ffi::c_char),
    );
    fn temino_viewer_detach(window: u32);
    fn temino_viewer_open(id: u64, kind: i32, target: *const std::ffi::c_char, style: *const ViewerStyle);
    fn temino_viewer_place(id: u64, x: f64, y: f64, width: f64, height: f64, visible: bool);
    fn temino_viewer_close(id: u64);
    fn temino_viewer_go(id: u64, address: *const std::ffi::c_char);
    /// Gives the keyboard to viewer `id`, or with 0 back to the terminal.
    fn temino_viewer_focus(id: u64);
}

/// `text` in Apple Color Emoji at `size` pixels, shrunk to fit: its width,
/// height and premultiplied RGBA rows, or `None` if it isn't an emoji.
#[cfg(target_os = "macos")]
pub fn emoji(text: &str, size: f32, max_width: f32, max_height: f32) -> Option<(usize, usize, Vec<u8>)> {
    let text = std::ffi::CString::new(text).ok()?;
    let mut out = vec![0u8; 512 * 512 * 4];
    let (mut width, mut height) = (0u32, 0u32);
    let ok = unsafe {
        temino_emoji(text.as_ptr(), size, max_width, max_height, out.as_mut_ptr(), out.len(), &mut width, &mut height)
    };
    if !ok {
        return None;
    }
    out.truncate(width as usize * height as usize * 4);
    Some((width as usize, height as usize, out))
}

/// The files of every fixed-pitch face CoreText knows, including fonts
/// macOS downloads on demand and fonts apps such as Adobe's activate.
#[cfg(target_os = "macos")]
pub fn mono_font_files() -> Vec<String> {
    let mut out = vec![0u8; 64 * 1024];
    let mut needed = unsafe { temino_mono_font_files(out.as_mut_ptr(), out.len()) };
    if needed > out.len() {
        out.resize(needed, 0);
        needed = unsafe { temino_mono_font_files(out.as_mut_ptr(), out.len()) }.min(out.len());
    }
    out.truncate(needed);
    String::from_utf8_lossy(&out).lines().filter(|line| !line.is_empty()).map(str::to_owned).collect()
}

/// What the core thread asks of the window thread.
#[derive(Debug)]
enum Request {
    Present,
    /// The quick terminal's hotkey, as a macOS key code and Carbon modifiers.
    #[allow(dead_code)]
    Hotkey(Option<(u32, u32)>),
    #[allow(dead_code)]
    ToggleWindow,
    Title(String),
    Cursor(Cursor),
    Blur(bool),
    /// Zen mode, and the margin around the tab, in points.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Zen(bool, f32),
    /// Where the text caret is, in logical pixels: x, y, height.
    Caret(i32, i32, i32),
    // The viewers are native views, on macOS only for now.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    ViewerOpen(u64, ViewerKind, String, ViewerStyle),
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    ViewerPlace(Vec<(u64, [f32; 4], bool)>),
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    ViewerClose(u64),
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    ViewerFocus(Option<u64>),
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    ViewerGo(u64, String),
    /// A new window, its first tab in this directory.
    NewWindow(Option<String>),
    /// This window's core is done: close it (and quit with the last one).
    CloseWindow,
    /// Close every window: this one's core is done, the others are asked.
    Quit,
    /// Bring the window to the front, out of the Dock if it's there.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Raise,
}

struct Frame {
    pixels: Vec<u32>,
    width: u32,
    height: u32,
}

static PROXY: OnceLock<Mutex<EventLoopProxy<(u32, Request)>>> = OnceLock::new();
/// Each window's newest frame, and whether a Present for it is queued (so
/// frames don't pile up).
static FRAMES: Mutex<Vec<(u32, Frame, bool)>> = Mutex::new(Vec::new());
static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
/// Whether the window blurs what's behind it, kept for when it opens.
static BLUR: AtomicBool = AtomicBool::new(false);
/// Where menu picks go, the core of the window in front; the menu calls
/// back on the main thread.
static MENU_SENDER: Mutex<Option<Sender<Msg>>> = Mutex::new(None);
/// Each window's core, by window number, for its viewers' events.
static SENDERS: Mutex<Vec<(u32, Sender<Msg>)>> = Mutex::new(Vec::new());
/// How many windows are open.
static WINDOWS: AtomicUsize = AtomicUsize::new(0);
/// `on_new_window` sets it.
static NEW_CORE: OnceLock<CoreStart> = OnceLock::new();

/// The window `window_new` asked for: title, size, where events go.
type Setup = (String, u32, u32, Sender<Msg>);

thread_local! {
    static EVENT_LOOP: RefCell<Option<EventLoop<(u32, Request)>>> = const { RefCell::new(None) };
    static SETUP: RefCell<Option<Setup>> = const { RefCell::new(None) };
    /// Which window this thread is the core of: the first, unless it was
    /// started for another.
    static WINDOW: Cell<u32> = const { Cell::new(1) };
}

fn request(request: Request) {
    if let Some(proxy) = PROXY.get() {
        let _ = proxy.locked().send_event((window_no(), request));
    }
}

/// The window the calling core thread draws (1 for the first).
pub fn window_no() -> u32 {
    WINDOW.with(Cell::get)
}

/// How many windows are open.
pub fn window_count() -> usize {
    WINDOWS.load(Ordering::Acquire)
}

/// How a new window's core thread starts.
pub fn on_new_window(start: CoreStart) {
    let _ = NEW_CORE.set(start);
}

/// Opens another window, its first tab in `cwd`.
pub fn new_window(cwd: Option<String>) {
    request(Request::NewWindow(cwd));
}

/// Closes the calling core's window, once it's done; the last one quits.
pub fn close_window() {
    request(Request::CloseWindow);
}

/// Brings window `no` to the front, from any thread (a clicked
/// notification's, on macOS).
pub fn raise_window(no: u32) {
    if let Some(proxy) = PROXY.get() {
        let _ = proxy.locked().send_event((no, Request::Raise));
    }
}

pub fn app_new(_signature: &str) {
    let mut builder = EventLoop::<(u32, Request)>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        // Temino installs its own menu bar.
        use winit::platform::macos::EventLoopBuilderExtMacOS;
        builder.with_default_menu(false);
    }
    let event_loop = builder.build().expect("creating the event loop");
    let _ = PROXY.set(Mutex::new(event_loop.create_proxy()));
    EVENT_LOOP.with(|slot| *slot.borrow_mut() = Some(event_loop));
}

/// The window's last position and size (logical x, y, width, height).
fn saved_frame() -> Option<(f64, f64, f64, f64)> {
    let frame = crate::setting("window")?;
    let parts: Vec<f64> = frame.split(',').filter_map(|part| part.parse().ok()).collect();
    match parts[..] {
        [x, y, width, height] if width >= 200.0 && height >= 120.0 => Some((x, y, width, height)),
        _ => None,
    }
}

pub fn window_new(title: &str, width: u32, height: u32, sender: Sender<Msg>) {
    SETUP.with(|slot| *slot.borrow_mut() = Some((title.to_owned(), width, height, sender)));
}

/// Runs the event loop on the calling (main) thread until quit.
pub fn app_run() {
    let event_loop = EVENT_LOOP.with(|slot| slot.borrow_mut().take()).expect("app_new first");
    let (title, width, height, sender) = SETUP.with(|slot| slot.borrow_mut().take()).expect("window_new first");
    *MENU_SENDER.locked() = Some(sender.clone());
    let mut handler = Handler {
        title,
        size: (width, height),
        first: Some(sender),
        windows: Vec::new(),
        next: 1,
        primary: 1,
        #[cfg(target_os = "linux")]
        menus: None,
    };
    let _ = event_loop.run_app(&mut handler);
}

pub fn quit() {
    request(Request::Quit);
}

/// The quick terminal's hotkey, from anywhere on the desktop: it brings
/// Temino's window to the front, and hides it again. False if the key
/// can't be registered.
pub fn set_quick_terminal(combo: Option<&crate::bindings::Combo>) -> bool {
    let Some(combo) = combo else {
        request(Request::Hotkey(None));
        return true;
    };
    let Some(code) = mac_key_code(combo) else { return false };
    // Carbon's modifier bits: cmd, shift, option, control.
    let mut modifiers = 0;
    for (bit, carbon) in [(mods::COMMAND, 0x100), (mods::SHIFT, 0x200), (mods::OPTION, 0x800), (mods::CONTROL, 0x1000)]
    {
        if combo.mods & bit != 0 {
            modifiers |= carbon;
        }
    }
    request(Request::Hotkey(Some((code, modifiers))));
    QUICK_TERMINAL
}

pub fn toggle_quick_terminal() {
    request(Request::ToggleWindow);
}

/// The macOS virtual key code (ANSI layout) of a key.
fn mac_key_code(combo: &crate::bindings::Combo) -> Option<u32> {
    if let Some(named) = combo.named {
        return Some(match named {
            Named::Enter => 0x24,
            Named::Tab => 0x30,
            Named::Escape => 0x35,
            Named::Backspace => 0x33,
            Named::Delete => 0x75,
            Named::Home => 0x73,
            Named::End => 0x77,
            Named::PageUp => 0x74,
            Named::PageDown => 0x79,
            Named::Left => 0x7b,
            Named::Right => 0x7c,
            Named::Down => 0x7d,
            Named::Up => 0x7e,
            Named::F(n) => {
                [0x7a, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6d, 0x67, 0x6f].get(n as usize - 1).copied()?
            }
            Named::Insert => return None,
        });
    }
    const KEYS: &str = "asdfhgzxcv\0bqweryt123465=97-80]ou[ip\0lj'k;\\,/nm.\0\0`";
    if combo.c == ' ' {
        return Some(0x31);
    }
    KEYS.chars().position(|c| c == combo.c && c != '\0').map(|i| i as u32)
}

/// Zen mode (macOS): the title bar only `margin` points tall, to drag the
/// window by, and the traffic lights hidden.
pub fn set_zen(on: bool, margin: f32) {
    request(Request::Zen(on, margin));
}

/// Blurs what shows through a see-through background (macOS).
pub fn set_blur(on: bool) {
    BLUR.store(on, Ordering::Release);
    request(Request::Blur(on));
}

#[cfg(target_os = "macos")]
mod menu {
    use std::ffi::{c_char, CString};

    use super::{UiEvent, MENU_SENDER};
    use crate::bindings::{menu_char, Command};
    use crate::keys::Named;
    use crate::platform::mods;
    use crate::Locked;
    use crate::Msg;

    #[repr(C)]
    struct Item {
        menu: *const c_char,
        label: *const c_char,
        key: *const c_char,
        modifiers: u32,
        tag: i32,
    }

    extern "C" {
        fn temino_menu_install(items: *const Item, count: usize, callback: extern "C" fn(i32));
    }

    const SHIFT: u32 = 1 << 17;
    const OPTION: u32 = 1 << 19;
    const COMMAND: u32 = 1 << 20;

    /// Menu, then label and command; None is a separator. Each item's key
    /// is its command's default (bindings::Command), and a pick sends that
    /// key, as if typed: menus and shortcuts share one path.
    type MenuItem = (&'static str, Option<(&'static str, Command)>);
    const ITEMS: &[MenuItem] = &[
        ("Temino", Some(("Check for Updates…", Command::CheckForUpdates))),
        ("Temino", Some(("Settings…", Command::Settings))),
        ("Temino", None),
        ("Temino", Some(("Quit Temino", Command::Quit))),
        ("Shell", Some(("New Window", Command::NewWindow))),
        ("Shell", Some(("New Tab", Command::NewTab))),
        ("Shell", Some(("Split Right", Command::SplitRight))),
        ("Shell", Some(("Split Down", Command::SplitDown))),
        ("Shell", Some(("Split Up", Command::SplitUp))),
        ("Shell", None),
        ("Shell", Some(("New Browser Tab", Command::NewBrowserTab))),
        ("Shell", Some(("Open Browser Pane", Command::BrowserPane))),
        ("Shell", None),
        ("Shell", Some(("Close Pane", Command::ClosePane))),
        ("Shell", None),
        ("Shell", Some(("Mark Tab Important", Command::MarkImportant))),
        ("Shell", Some(("Mark Tab Waiting", Command::MarkWaiting))),
        ("Shell", Some(("Mark Tab for Later", Command::MarkLater))),
        ("Edit", Some(("Copy", Command::Copy))),
        ("Edit", Some(("Copy Command", Command::CopyCommand))),
        ("Edit", Some(("Paste", Command::Paste))),
        ("Edit", Some(("Select All", Command::SelectAll))),
        ("Edit", None),
        ("Edit", Some(("Find…", Command::Find))),
        ("Edit", Some(("Find Next", Command::FindNext))),
        ("Edit", Some(("Find Previous", Command::FindPrevious))),
        ("Edit", None),
        ("Edit", Some(("Clear", Command::Clear))),
        ("View", Some(("Show/Hide Tabs", Command::ToggleTabList))),
        ("View", Some(("Compact/Full Tabs", Command::CompactTabList))),
        ("View", Some(("Previous Tab", Command::PreviousTab))),
        ("View", Some(("Next Tab", Command::NextTab))),
        ("View", Some(("Previous Pane", Command::PreviousPane))),
        ("View", Some(("Next Pane", Command::NextPane))),
        ("View", Some(("Jump to What Needs You", Command::JumpToAgent))),
        ("View", Some(("Jump to Newest Need", Command::JumpToNewestAgent))),
        ("View", Some(("Zoom Pane", Command::ZoomPane))),
        ("View", Some(("Zen Mode", Command::ZenMode))),
        ("View", None),
        ("View", Some(("Bigger Text", Command::BiggerText))),
        ("View", Some(("Smaller Text", Command::SmallerText))),
        ("View", Some(("Default Text Size", Command::DefaultTextSize))),
    ];

    /// A command's key equivalent as AppKit takes it: the key's character
    /// (Return for Enter) and the modifiers besides Command.
    fn key_equivalent(command: Command) -> (String, u32) {
        let Some(combo) = command.default_combo() else { return (String::new(), 0) };
        let key = match combo.named {
            Some(Named::Enter) => "\r".to_owned(),
            Some(_) => String::new(),
            None => menu_char(&combo).to_string(),
        };
        let mut extra = 0;
        if combo.mods & mods::SHIFT != 0 {
            extra |= SHIFT;
        }
        if combo.mods & mods::OPTION != 0 {
            extra |= OPTION;
        }
        (key, extra)
    }

    extern "C" fn pick(tag: i32) {
        let Some(&(_, Some((_, command)))) = ITEMS.get(tag as usize) else { return };
        let Some(event) = command.default_event() else { return };
        if let Some(sender) = MENU_SENDER.locked().as_ref() {
            let _ = sender.send(Msg::Ui(UiEvent::Key(event)));
        }
    }

    pub fn install() {
        let strings: Vec<[CString; 3]> = ITEMS
            .iter()
            .map(|&(menu, item)| {
                let (label, key) =
                    item.map_or(("", String::new()), |(label, command)| (label, key_equivalent(command).0));
                [menu.to_owned(), label.to_owned(), key].map(|s| CString::new(s).unwrap())
            })
            .collect();
        let items: Vec<Item> = strings
            .iter()
            .enumerate()
            .map(|(i, [menu, label, key])| {
                let command = ITEMS[i].1.map(|(_, command)| command);
                Item {
                    menu: menu.as_ptr(),
                    label: if command.is_none() { std::ptr::null() } else { label.as_ptr() },
                    key: key.as_ptr(),
                    modifiers: COMMAND | command.map_or(0, |command| key_equivalent(command).1),
                    tag: i as i32,
                }
            })
            .collect();
        unsafe { temino_menu_install(items.as_ptr(), items.len(), pick) };
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::bindings::default_command;
        use crate::platform::KeyEvent;

        /// The key AppKit matches for an item: what its key equivalent and
        /// modifiers say, read back the way a key press arrives.
        fn pressed(key: &str, extra: u32) -> KeyEvent {
            let mut held = mods::COMMAND;
            if extra & SHIFT != 0 {
                held |= mods::SHIFT;
            }
            if extra & OPTION != 0 {
                held |= mods::OPTION;
            }
            match key {
                "\r" => KeyEvent { named: Some(Named::Enter), mods: held, raw_char: 0, bytes: Vec::new() },
                key => {
                    let c = key.chars().next().unwrap();
                    KeyEvent { named: None, mods: held, raw_char: c as u32, bytes: key.as_bytes().to_vec() }
                }
            }
        }

        #[test]
        fn every_item_shows_the_key_that_runs_its_command() {
            for &(menu, item) in ITEMS {
                let Some((label, command)) = item else { continue };
                let (key, extra) = key_equivalent(command);
                assert!(!key.is_empty(), "{menu} ▸ {label} has no key");
                assert_eq!(default_command(&pressed(&key, extra)), Some(command), "{menu} ▸ {label}: {key:?}");
                // And a pick sends that same key.
                let sent = command.default_event().unwrap();
                assert_eq!(default_command(&sent), Some(command), "{menu} ▸ {label}");
            }
        }

        #[test]
        fn key_equivalents_read_as_before() {
            // Shift's symbol for shifted keys, ⌘+ for bigger text.
            assert_eq!(key_equivalent(Command::PreviousTab), ("{".to_owned(), SHIFT));
            assert_eq!(key_equivalent(Command::JumpToNewestAgent), ("~".to_owned(), SHIFT));
            assert_eq!(key_equivalent(Command::BiggerText), ("+".to_owned(), 0));
            assert_eq!(key_equivalent(Command::ZenMode), ("\r".to_owned(), SHIFT));
            assert_eq!(key_equivalent(Command::BrowserPane), ("b".to_owned(), OPTION));
            assert_eq!(key_equivalent(Command::NewTab), ("t".to_owned(), 0));
        }
    }
}

/// Takes a BGRA frame (physical pixels) and has the window show it.
pub fn present(pixels: &[u8], width: u32, height: u32) {
    debug_assert!(pixels.len() >= (width * height * 4) as usize);
    let no = window_no();
    let queued = {
        let mut frames = FRAMES.locked();
        let index = frames.iter().position(|(n, ..)| *n == no).unwrap_or_else(|| {
            frames.push((no, Frame { pixels: Vec::new(), width: 0, height: 0 }, false));
            frames.len() - 1
        });
        let (_, frame, pending) = &mut frames[index];
        frame.pixels.clear();
        // Little-endian BGRA is 0xAARRGGBB; softbuffer wants the top byte clear.
        frame.pixels.extend(
            pixels[..(width * height * 4) as usize]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0])),
        );
        frame.width = width;
        frame.height = height;
        std::mem::replace(pending, true)
    };
    if !queued {
        request(Request::Present);
    }
}

pub fn set_title(title: &str) {
    request(Request::Title(title.replace('\0', "")));
}

pub fn set_cursor(cursor: Cursor) {
    request(Request::Cursor(cursor));
}

/// Where an input method's candidate window opens: beside the caret.
pub fn set_text_caret(x: i32, y: i32, height: i32) {
    request(Request::Caret(x, y, height));
}

/// A viewer's id as the shim knows it: its pane id, which is only unique
/// within a window, with the window's number above it.
fn viewer_id(id: u64) -> u64 {
    (window_no() as u64) << 32 | (id & 0xffff_ffff)
}

/// Opens a link in the default browser (or whatever handles its scheme).
pub fn viewer_open(id: u64, kind: ViewerKind, target: &str, style: ViewerStyle) {
    request(Request::ViewerOpen(viewer_id(id), kind, target.to_owned(), style));
}

/// Where each viewer goes, in points from the window's top left, and
/// whether it shows.
pub fn viewer_place(frames: Vec<(u64, [f32; 4], bool)>) {
    request(Request::ViewerPlace(frames.into_iter().map(|(id, frame, shown)| (viewer_id(id), frame, shown)).collect()));
}

pub fn viewer_close(id: u64) {
    request(Request::ViewerClose(viewer_id(id)));
}

/// Takes browser `id` to `address`, keeping its history.
pub fn viewer_go(id: u64, address: &str) {
    request(Request::ViewerGo(viewer_id(id), address.to_owned()));
}

/// Gives the keyboard to viewer `id`, or with None back to the window's terminal.
pub fn viewer_focus(id: Option<u64>) {
    request(Request::ViewerFocus(Some(viewer_id(id.unwrap_or(0)))));
}

/// A viewer's news, on the main thread, to the core thread.
#[cfg(target_os = "macos")]
extern "C" fn viewer_event(id: u64, kind: i32, text: *const std::ffi::c_char) {
    use super::ViewerEvent;
    let text = if text.is_null() {
        String::new()
    } else {
        unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy().into_owned()
    };
    // Not a viewer's news: the keyboard had strayed from the terminal and
    // was given back (settle_keyboard in viewer.m). Logged to find the cause.
    if kind == 8 {
        crate::store::log(&format!("keyboard was with {text}, not the focused terminal: given back"));
        return;
    }
    let event = match kind {
        0 => ViewerEvent::Focused,
        1 => ViewerEvent::Title(text),
        2 => ViewerEvent::Url(text),
        3 => ViewerEvent::Dirty(true),
        4 => ViewerEvent::Dirty(false),
        6 => ViewerEvent::Close,
        7 => ViewerEvent::Address(text),
        _ => ViewerEvent::Failed(text),
    };
    // To the core of the viewer's window, by the pane id it knows.
    let window = (id >> 32) as u32;
    if let Some((_, sender)) = SENDERS.locked().iter().find(|(no, _)| *no == window) {
        let _ = sender.send(Msg::Viewer(id & 0xffff_ffff, event));
    }
}

pub fn open_url(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener).arg(url).spawn();
}

fn with_clipboard<T>(f: impl FnOnce(&mut arboard::Clipboard) -> Option<T>) -> Option<T> {
    let mut slot = CLIPBOARD.locked();
    if slot.is_none() {
        // Kept for the life of the process: on X11 the owner serves pastes.
        *slot = arboard::Clipboard::new().ok();
    }
    f(slot.as_mut()?)
}

pub fn clipboard_set(text: &str) {
    with_clipboard(|clipboard| clipboard.set_text(text).ok());
}

pub fn clipboard_get() -> Option<String> {
    with_clipboard(|clipboard| clipboard.get_text().ok())
}

/// Image data on the clipboard (RGBA), if any: width, height, bytes.
pub fn clipboard_image() -> Option<(usize, usize, Vec<u8>)> {
    with_clipboard(|clipboard| {
        clipboard.get_image().ok().map(|image| (image.width, image.height, image.bytes.into_owned()))
    })
}

/// The X11/Wayland primary selection (select to copy, middle-click to
/// paste). Other systems have none.
pub fn selection_set(text: &str) {
    #[cfg(target_os = "linux")]
    with_clipboard(|clipboard| {
        use arboard::{LinuxClipboardKind, SetExtLinux};
        clipboard.set().clipboard(LinuxClipboardKind::Primary).text(text.to_owned()).ok()
    });
    #[cfg(not(target_os = "linux"))]
    let _ = text;
}

pub fn selection_get() -> Option<String> {
    #[cfg(target_os = "linux")]
    return with_clipboard(|clipboard| {
        use arboard::{GetExtLinux, LinuxClipboardKind};
        clipboard.get().clipboard(LinuxClipboardKind::Primary).text().ok()
    });
    #[cfg(not(target_os = "linux"))]
    None
}

/// Starts `argv` on a new pseudo-terminal; returns (pid, master fd).
pub fn spawn(argv: &[String], env: &[String], cwd: &str, columns: u16, rows: u16) -> io::Result<(i32, i32)> {
    let (program, args) = argv.split_first().ok_or(io::ErrorKind::InvalidInput)?;
    let size = libc::winsize { ws_row: rows, ws_col: columns, ws_xpixel: 0, ws_ypixel: 0 };
    let (mut master, mut slave) = (-1, -1);
    let result = unsafe {
        libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &size as *const _ as *mut _)
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    // Neither end may leak into the shells of other panes.
    unsafe {
        libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    let mut command = Command::new(program);
    command.args(args).env_clear().current_dir(cwd);
    for pair in env {
        if let Some((key, value)) = pair.split_once('=') {
            command.env(key, value);
        }
    }
    command.stdin(Stdio::from(slave.try_clone()?)).stdout(Stdio::from(slave.try_clone()?)).stderr(Stdio::from(slave));
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn().inspect_err(|_| unsafe {
        libc::close(master);
    })?;
    // `wait` reaps it by pid; dropping the Child neither waits nor kills.
    Ok((child.id() as i32, master))
}

pub fn pty_resize(master: i32, columns: u16, rows: u16, pixel_width: u32, pixel_height: u32) {
    let size = libc::winsize {
        ws_row: rows,
        ws_col: columns,
        ws_xpixel: pixel_width.min(u16::MAX as u32) as u16,
        ws_ypixel: pixel_height.min(u16::MAX as u32) as u16,
    };
    unsafe { libc::ioctl(master, libc::TIOCSWINSZ as _, &size) };
}

/// Blocks until `pid` exits and returns its exit code.
pub fn wait(pid: i32) -> i32 {
    let mut status = 0;
    loop {
        let result = unsafe { libc::waitpid(pid, &mut status, 0) };
        if result == pid {
            break;
        }
        if result < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return -1;
        }
    }
    if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else if libc::WIFSIGNALED(status) {
        128 + libc::WTERMSIG(status)
    } else {
        -1
    }
}

pub fn hangup(pid: i32) {
    unsafe { libc::kill(pid, libc::SIGHUP) };
}

/// The process group in front on the terminal `master`: the running job.
pub fn foreground_group(master: i32) -> i32 {
    unsafe { libc::tcgetpgrp(master) }
}

pub fn process_group(pid: i32) -> i32 {
    unsafe { libc::getpgid(pid) }
}

/// Linux and macOS. What they leave to the defaults: no Haiku menus or
/// window background (the frame always covers the window, and the
/// Settings tab picks these), no beep, alerts on stderr, no full user
/// name; Linux also has no viewers, color emoji or CoreText font list.
pub struct Os;

impl Platform for Os {
    fn app_new(signature: &str) {
        app_new(signature)
    }
    fn window_new(title: &str, width: u32, height: u32, sender: Sender<Msg>) {
        window_new(title, width, height, sender)
    }
    fn app_run() {
        app_run()
    }
    fn quit() {
        quit()
    }
    fn new_window(cwd: Option<String>) {
        new_window(cwd)
    }
    fn close_window() {
        close_window()
    }
    fn window_no() -> u32 {
        window_no()
    }
    fn window_count() -> usize {
        window_count()
    }
    fn on_new_window(start: CoreStart) {
        on_new_window(start)
    }
    fn raise_window(no: u32) {
        raise_window(no)
    }
    fn present(pixels: &[u8], width: u32, height: u32) {
        present(pixels, width, height)
    }
    fn set_title(title: &str) {
        set_title(title)
    }
    fn set_cursor(cursor: Cursor) {
        set_cursor(cursor)
    }
    fn set_text_caret(x: i32, y: i32, height: i32) {
        set_text_caret(x, y, height)
    }
    fn set_quick_terminal(combo: Option<&crate::bindings::Combo>) -> bool {
        set_quick_terminal(combo)
    }
    fn toggle_quick_terminal() {
        toggle_quick_terminal()
    }
    fn set_zen(on: bool, margin: f32) {
        set_zen(on, margin)
    }
    fn set_blur(on: bool) {
        set_blur(on)
    }
    fn viewer_open(id: u64, kind: ViewerKind, target: &str, style: ViewerStyle) {
        viewer_open(id, kind, target, style)
    }
    fn viewer_place(frames: Vec<(u64, [f32; 4], bool)>) {
        viewer_place(frames)
    }
    fn viewer_close(id: u64) {
        viewer_close(id)
    }
    fn viewer_go(id: u64, address: &str) {
        viewer_go(id, address)
    }
    fn viewer_focus(id: Option<u64>) {
        viewer_focus(id)
    }
    fn open_url(url: &str) {
        open_url(url)
    }
    fn clipboard_set(text: &str) {
        clipboard_set(text)
    }
    fn clipboard_get() -> Option<String> {
        clipboard_get()
    }
    fn clipboard_image() -> Option<(usize, usize, Vec<u8>)> {
        clipboard_image()
    }
    fn selection_set(text: &str) {
        selection_set(text)
    }
    fn selection_get() -> Option<String> {
        selection_get()
    }
    #[cfg(target_os = "macos")]
    fn emoji(text: &str, size: f32, max_width: f32, max_height: f32) -> Option<(usize, usize, Vec<u8>)> {
        emoji(text, size, max_width, max_height)
    }
    #[cfg(target_os = "macos")]
    fn mono_font_files() -> Vec<String> {
        mono_font_files()
    }
    fn spawn(argv: &[String], env: &[String], cwd: &str, columns: u16, rows: u16) -> io::Result<(i32, i32)> {
        spawn(argv, env, cwd, columns, rows)
    }
    fn pty_resize(master: i32, columns: u16, rows: u16, pixel_width: u32, pixel_height: u32) {
        pty_resize(master, columns, rows, pixel_width, pixel_height)
    }
    fn wait(pid: i32) -> i32 {
        wait(pid)
    }
    fn hangup(pid: i32) {
        hangup(pid)
    }
    fn foreground_group(master: i32) -> i32 {
        foreground_group(master)
    }
    fn process_group(pid: i32) -> i32 {
        process_group(pid)
    }
}
