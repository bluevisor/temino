//! The core thread: owns the renderer and the window's tabs, each a tree
//! of split panes; routes window events and pty output to panes, and draws
//! frames on demand.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::agent::{self, AgentState};
use crate::bindings::{self, Bind, Bindings};
use crate::complete::Commands;
use crate::editor::History;
use crate::fetch::{self, FETCHES};
use crate::gpu::Gpu;
use crate::keys::Named;
use crate::pane::{AgentInfo, Ctx, MarkNote, Pane};
use crate::picture::Picture;
use crate::platform::{self, buttons, Cursor, KeyEvent, UiEvent};
use crate::remote;
use crate::scene::{Quad, Rect, Scene, LAYER_CONTENT, LAYER_OVERLAY};
use crate::settings::{self, Action, Field, List};
use crate::shells::{self, KINDS};
use crate::text::{Style, TextSystem, UI, UI_BOLD};
use crate::theme::{self, backgrounds, Color, Mode, Palette, Theme, OPACITIES, SURFACE_LIFT};
use crate::ui;
use crate::update::{self, Release};
use crate::viewer::{self, Viewer};
use crate::Msg;

mod api;
mod chrome;
mod control;
mod draw;
mod input;
mod keys_edit;
mod layout;
mod model;
mod overlays;
mod pane_drag;
mod persist;
mod prefs;
mod preview;
mod start;
mod tabs;
#[cfg(test)]
mod tests;
mod theme_edit;
mod zen;
use chrome::*;
use layout::*;
use model::*;
pub use overlays::*;
use pane_drag::HeaderDrag;
use prefs::*;
pub use start::*;
use tabs::*;

/// The terminal font size at zoom 1, which every UI size is designed at.
const BASE_FONT_SIZE: f32 = 14.0;
/// The terminal font size at 100%: the design size, so a fresh window
/// draws at zoom 1 with no fractional-pixel seams.
const DEFAULT_FONT_SIZE: f32 = 14.0;
const TAB_BAR_HEIGHT: f32 = 34.0;
const TAB_MAX_WIDTH: f32 = 220.0;
const SIDEBAR_WIDTH: f32 = 200.0;
const SIDEBAR_MIN: f32 = 140.0;
const SIDEBAR_MAX: f32 = 420.0;
/// Dragged narrower than this, the sidebar snaps to compact.
const SIDEBAR_SNAP: f32 = 100.0;
/// The compact sidebar: tab numbers only.
const SIDEBAR_COMPACT: f32 = 54.0;
const SIDEBAR_ROW: f32 = 40.0;
/// How far a row or button under the pointer is lifted from its ground.
const HOVER_LIFT: f32 = 0.055;
/// Sidebar rows read a little larger than the strip's tabs.
const SIDEBAR_FONT: f32 = 13.5;
/// An agent waiting on you, and one that finished a turn you haven't seen.
const AGENT_WAITING: u32 = 0xf0a35e;
const AGENT_DONE: u32 = 0x8ccf7e;
/// The bar over a pane with a coding agent in it.
const AGENT_HEADER: f32 = 26.0;
/// The extended sidebar's line per pane, under each tab's title.
const SIDEBAR_LINE: f32 = 18.0;
/// A split tab in the sidebar is a group: its name on a header line, then
/// a card with a row per pane.
const GROUP_HEAD: f32 = 22.0;
const GROUP_ROW: f32 = 34.0;
/// A sidebar row's line under its title: the pane count and the mark.
const SIDEBAR_META: f32 = 18.0;
/// How long the pointer rests on a tab before its folder shows beside it.
const TAB_HINT_DELAY: Duration = Duration::from_millis(600);

/// Where the tabs are listed: down the left side (the default) or across
/// the top (`TEMINO_TABS=top`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum TabStrip {
    Left,
    Top,
}
/// Panes sit this far apart; the divider line is drawn in the gap.
const GAP: f32 = 1.0;
/// How far from a divider a press still grabs it.
const GRAB: f32 = 4.0;
const MIN_PANE: f32 = 120.0;
/// A divider dragged this close to the middle of its split snaps to it.
const MIDDLE_SNAP: f32 = 32.0;
/// How far a press on a tab moves before it becomes a drag.
const DRAG_SLOP: f32 = 4.0;
/// How long a reordered tab takes to slide into its new place.
const TAB_SLIDE: Duration = Duration::from_millis(160);
/// How long a menu or a toast takes to fade in, and how far it travels
/// into place as it does.
const APPEAR: Duration = Duration::from_millis(140);
const APPEAR_TRAVEL: f32 = 5.0;
/// How long a toast takes to fade away.
const TOAST_FADE: Duration = Duration::from_millis(220);
const MENU_WIDTH: f32 = 200.0;
const MENU_ROW: f32 = 26.0;

/// How often a window's state is rebuilt for remotes watching it.
const REMOTE_EVERY: Duration = Duration::from_millis(150);
/// How often a running app asks again whether its daily update check and
/// usage ping are due (each still goes out at most once a day): before,
/// both ran only at launch, so a window left open for days went quiet.
const DAILY_CHECK_EVERY: Duration = Duration::from_secs(60 * 60);
/// The colors a tab can be marked with, from its menu: a row of
/// SWATCHES, then a row of alternates shown while Option is held. Each
/// alternate is its color's lighter sibling (hue turned 14°, a little
/// lighter), so the two rows read as one palette.
const TAB_COLORS: [u32; 12] = [
    0xf2737a, 0xf0a35e, 0xe5c76b, 0x8ccf7e, 0x67b0e8, 0xc47fd5, // red … purple
    0xf5a18f, 0xf3cf7a, 0xeae885, 0x94d798, 0x82a5ec,
    0xdd96da, // salmon, apricot, lemon, mint, periwinkle, orchid
];
const SWATCHES: usize = 6;

/// Separates the panes of a tab in the saved tabs file.
const LAYOUT_SEPARATOR: char = '\u{1f}';

#[derive(Clone)]
struct Divider {
    line: Rect,
    axis: Axis,
    /// The area the split divides, to turn the pointer into a ratio.
    parent: Rect,
    path: Vec<bool>,
}

/// A tab title request's reply: none yet, then the title and summary (or
/// nothing usable).
type TitleAnswer = Arc<std::sync::Mutex<Option<Option<(String, Option<String>)>>>>;

/// A tab's title (used while it has no name) and one-line summary,
/// written by the model from what its panes are doing. Asked again once
/// what they're doing has changed and settled, and not more often than
/// TITLE_EVERY; the old ones stay meanwhile.
#[derive(Default)]
struct AiTitle {
    title: Option<String>,
    summary: Option<String>,
    /// What the last ask was written from, and its answer on the way.
    asked_for: String,
    asked_at: Option<Instant>,
    answer: Option<TitleAnswer>,
    /// What the panes are doing now, and since when.
    seen: String,
    seen_at: Option<Instant>,
    /// Switched to: the title is checked against what the panes are doing
    /// now, without the usual waits.
    recheck: bool,
}

/// Where a tab's row was last drawn, and where it slides from after the
/// tabs are reordered: the tab list's own, not the tab's.
#[derive(Default)]
struct Slide {
    shown: Option<(f32, f32)>,
    from: Option<((f32, f32), Instant)>,
}

/// What a row of the tab menu does.
#[derive(Clone, Copy)]
enum MenuAction {
    Rename,
    Color(Option<usize>),
    Mark(Mark),
    Close,
    CloseOthers,
    // A pane's menu: these act on the focused pane.
    Copy,
    Paste,
    Clear,
    SplitRight,
    SplitDown,
    BrowserPane,
    ClosePane,
    // The account menu, from the sidebar's foot.
    Account,
    Settings,
    SignIn,
    SignOut,
}

/// Which menu is open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuKind {
    Tab,
    /// The focused pane's (a right click in it).
    Pane,
    /// The account button's, at the sidebar's foot: who's signed in,
    /// Settings, signing in or out. It opens upward from the point.
    Account,
}

/// A tab's menu, the focused pane's or the account's, open at a point.
struct TabMenu {
    tab: TabId,
    x: f32,
    y: f32,
    kind: MenuKind,
    /// When it opened: it fades in from there.
    opened: Instant,
}

/// The release the update check found, and its card.
struct UpdateOffer {
    release: Release,
    /// The card is showing; "Later" hides it and leaves the pill.
    open: bool,
    installing: bool,
}

/// What a click on the update pill or card does.
#[derive(Clone, Copy)]
enum UpdateAction {
    Toggle,
    Skip,
    Later,
    Install,
    Notes,
}

/// A tab being renamed in place.
struct Rename {
    tab: TabId,
    name: String,
    /// The whole name is selected: typing replaces it.
    selected: bool,
}

/// What has the keyboard, and the next click, before the panes do. One
/// at a time: opening one ends the one before it, a name or a field kept
/// as typed (see `App::open_modal`).
enum Modal {
    None,
    /// A tab's name, typed in its row.
    Rename(Rename),
    /// A Settings text field: which, its text, and whether that's all
    /// selected.
    Field(Field, String, bool),
    /// Settings ▸ Keys waiting for the keys to bind this action to.
    Recording(&'static str),
    /// A tab's menu, the focused pane's or the account's.
    Menu(TabMenu),
}

/// How a tab is drawn in the tab list.
struct TabView {
    id: TabId,
    /// The number its row shows, from 0; a group's pane rows count on from it.
    number: usize,
    title: String,
    panes: usize,
    color: Option<Color>,
    /// The name being typed, and whether it is all selected, while renaming.
    editing: Option<(String, bool)>,
    /// The most urgent state of the agents in the tab's panes.
    agent: Option<AgentState>,
    /// How long ago its newest unseen finish came in, for the green to pop.
    done_for: f32,
    /// In the extended sidebar: a line on what each of its panes is doing.
    lines: Vec<PaneLine>,
    /// Its focused pane's folder, in full.
    path: String,
    mark: Option<Mark>,
    /// A split tab's panes, a row apiece, in the sidebar; empty for a
    /// one-pane tab and elsewhere.
    rows: Vec<PaneRow>,
}

/// One pane's row in a split tab's group in the sidebar.
struct PaneRow {
    id: u64,
    title: String,
    agent: Option<AgentState>,
    /// How long ago its unseen finish came in, for the green to pop.
    done_for: f32,
    /// In the extended sidebar, the current tab's: what it's doing.
    line: Option<PaneLine>,
}

/// One pane's line in the extended sidebar.
struct PaneLine {
    id: u64,
    agent: Option<AgentState>,
    /// Something runs in it.
    busy: bool,
    /// Idle, and its last command failed.
    failed: bool,
    text: String,
}

enum Pointer {
    Idle,
    /// A press went to this pane; drags and the release follow it.
    Pane(u64),
    /// Resizing the split at this path.
    Divider(Divider),
    /// Dragging the sidebar's edge.
    Sidebar,
    /// Pressed on a pane's header: a click, or a drag that moves the pane.
    Header(HeaderDrag),
    /// Pressed on a tab: a click, or a drag that moves it in the list.
    Tab {
        tab: TabId,
        x: f32,
        y: f32,
        dragging: bool,
    },
}

/// What a frame lays out for the pointer to land on: where each thing
/// that takes a click or a hover was drawn, and what it stands for.
/// Drawing writes these and input reads them, a frame later at most, so
/// each names its tab or pane by id and is looked up again when used.
#[derive(Default)]
struct Hits {
    /// The tab list's rows, and the × on each.
    tab_hits: Vec<(Rect, TabId)>,
    close_hits: Vec<(Rect, TabId)>,
    /// The box a tab's new name is typed in, while renaming.
    rename_field: Rect,
    new_tab_hit: Rect,
    collapse_hit: Rect,
    /// The account button in the title bar.
    account_hit: Rect,
    /// The extended sidebar's pane lines and the agent headers, by pane.
    pane_hits: Vec<(Rect, TabId, u64)>,
    /// Each agent header, with its extension while open: a click there
    /// opens or closes it.
    header_hits: Vec<(Rect, u64)>,
    /// Each link in a pane's header to the local server it runs: where,
    /// which pane, the address.
    server_hits: Vec<(Rect, u64, String)>,
    /// The open menu's rows, and the menu itself.
    menu_hits: Vec<(Rect, MenuAction)>,
    menu_rect: Rect,
    /// The current tab's dividers.
    dividers: Vec<Divider>,
    /// The update pill and card's buttons, and the card.
    update_hits: Vec<(Rect, UpdateAction)>,
    update_card: Rect,
    /// The Allow and Deny buttons of each phone asking to connect.
    ask_hits: Vec<(Rect, String, bool)>,
}

pub struct App {
    /// What draws the frames. None runs the window with no picture: every
    /// event is handled and every frame laid out, but nothing is shown
    /// (the tests in app/tests.rs).
    gpu: Option<Gpu>,
    scene: Scene,
    ctx: Ctx,
    panes: Vec<Pane>,
    /// The built-in viewers, which sit in tabs' trees beside the panes.
    viewers: Vec<Viewer>,
    /// Where the viewers were last put.
    viewers_placed: Vec<(u64, [f32; 4], bool)>,
    /// The tabs and which is current (model.rs), then what the app keeps
    /// by tab beside them: its AI title, and where its row is drawn.
    tabs: Tabs,
    titles: HashMap<TabId, AiTitle>,
    slides: HashMap<TabId, Slide>,
    strip: TabStrip,
    /// The sidebar's width when not compact, and whether it is compact;
    /// or extended, its rows grown to say what each pane is doing.
    sidebar_width: f32,
    compact: bool,
    extended: bool,
    /// Zen mode: the current tab alone, framed, and nothing else.
    zen: bool,
    /// How far the sidebar's list is scrolled down, and the most it can
    /// be (from the last frame).
    sidebar_scroll: f32,
    sidebar_scroll_max: f32,
    /// The current tab and the tab count the list last scrolled to show.
    sidebar_shown: (usize, usize),
    /// Command+B's choice to show or hide the tab list; until then it shows
    /// once there is a second tab. Hidden, tabs still switch by key.
    tab_list: Option<bool>,
    /// The window's size in logical pixels, and physical pixels per logical one.
    window: (f32, f32),
    scale: f32,
    /// Command+plus/minus: everything is drawn this much larger.
    zoom: f32,
    /// The window's size in zoomed pixels, which everything is laid out in.
    width: f32,
    height: f32,
    focused: bool,
    dirty: bool,
    title: String,
    cursor: Cursor,
    quitting: bool,
    /// Closes this window or quits, once the loop has ended and the GPU is
    /// let go: the main thread exits right after, and the Vulkan driver
    /// tearing itself down then mustn't race this core destroying its device.
    leave: Option<fn()>,
    /// When the frame on screen goes stale on its own (spinner, blink).
    animation_at: Option<Instant>,
    pointer: Pointer,
    /// What the last frame laid out for the pointer to land on.
    hits: Hits,
    /// The agent header under the pointer, and the pane whose server
    /// link is.
    header_hover: Option<u64>,
    server_hover: Option<u64>,
    /// What has the keyboard and the next click before the panes do.
    modal: Modal,
    /// The tab number a ⌘-digit just picked and when: a quick next digit
    /// extends it (⌘1 ⌘2 → tab 12).
    tab_digits: Option<(usize, Instant)>,
    hover_tab: Option<TabId>,
    /// When the pointer came onto the hovered tab, for its path's label.
    hover_at: Instant,
    mouse: (f32, f32),
    /// The modifier keys held, as last reported.
    held: u32,
    /// What an input method is composing, drawn at the cursor.
    preedit: String,
    /// The caret last reported to the platform, in window pixels.
    caret_sent: Option<[i32; 3]>,
    /// The pane installing a shell or a fetch from Settings ▸ Shell, and which.
    installing: Option<(u64, Install)>,
    /// The Settings tab's page, and what it shows that the theme doesn't.
    settings: settings::Page,
    /// The theme library, the scheme in use, and the background picked
    /// over it (None: the scheme's own).
    themes: Vec<Palette>,
    /// The keys file, as last read.
    bindings: Bindings,
    palette: usize,
    /// The choice the pointer is over in Settings, shown for now in place
    /// of the one in use (see `preview`), and whether it failed to load.
    previewing: Option<settings::Preview>,
    preview_failed: bool,
    /// The theme editor, open on a theme of your own: the color it's
    /// changing, and whether Delete was clicked once already.
    theme_edit: Option<(theme::Slot, bool)>,
    background: Option<usize>,
    /// Light or Dark, as picked in Settings; None: each theme's own.
    mode: Option<Mode>,
    /// The fonts Settings' font list offers (None: the bundled one), as of
    /// it opening.
    font_choices: Vec<Option<String>>,
    opacity: usize,
    blur: bool,
    /// Which of KINDS are installed, as of the Settings tab opening.
    installed: [bool; KINDS.len()],
    /// Which of fetch::FETCHES are installed, as of opening Settings.
    fetches_installed: [bool; FETCHES.len()],
    /// Temino is the system's terminal, as of the Settings tab opening.
    default_terminal: Option<bool>,
    update: Option<UpdateOffer>,
    /// When the current foreground minute began (analytics' gauge).
    active_at: Instant,
    /// When to see again whether the daily update check and usage ping
    /// are due.
    daily_at: Instant,
    /// Phones asking to control this machine (device, name, code), and
    /// where their Allow and Deny buttons are.
    asks: Vec<(String, String, String)>,
    /// The toast on screen and when it came up: it fades in from there.
    toast_shown: Option<(String, Instant)>,
    /// Quitting to start the installed update.
    relaunch: bool,
    /// Whether this window keeps the tabs (and their output) for the next
    /// launch, and checks for updates: the first one does, and when it
    /// closes the oldest left takes over.
    primary: bool,
    /// `TEMINO_RECAP_TEST=<seconds>`: show the focused pane's recap this
    /// long after launch, as Command+I would, for screenshots.
    recap_test: Option<Instant>,
    /// `TEMINO_OPEN_TEST=<link>`: open it from the focused pane two
    /// seconds after launch, as a click on it would, for screenshots.
    open_test: Option<(Instant, String)>,
    /// `TEMINO_ASK_TEST=<request>`: ask it in AI mode from the focused pane
    /// two seconds after launch, as typing it and Enter would, for screenshots.
    ask_test: Option<(Instant, String)>,
    /// `TEMINO_TYPE_TEST=<command>|<command>…`: type each into the focused
    /// pane and press Enter, the first two seconds after launch and the rest
    /// a second apart, for screenshots. A last one left without `|` after it
    /// stays in the input, unsent.
    type_test: Option<(Instant, Vec<String>)>,
    /// When the state for remotes is next built, while any watch.
    remote_at: Instant,
}

/// How a window starts: with the tabs the last launch left (the first
/// window), or with one new tab in this directory (another window).
pub enum Start {
    Restore,
    Fresh(Option<String>),
}

/// The quick terminal's hotkey until the settings file names another.
const QUICK_TERMINAL_KEY: &str = "ctrl+`";

impl App {
    fn new(sender: Sender<Msg>, width: u32, height: u32, start: Start) -> Result<App, String> {
        let app = App::build(Some(Gpu::new()?), shells::default_shell(), sender, width, height, start)?;
        if app.primary {
            crate::update::check(app.ctx.sender.clone(), false);
            crate::analytics::bump(crate::analytics::Counter::Launches);
            crate::analytics::ping();
        }
        Ok(app)
    }

    /// The window's state, drawn by `gpu` (or not at all), its new panes
    /// running `shell`.
    fn build(
        gpu: Option<Gpu>,
        shell: String,
        sender: Sender<Msg>,
        width: u32,
        height: u32,
        start: Start,
    ) -> Result<App, String> {
        let mut text = TextSystem::new(BASE_FONT_SIZE);
        text.ligatures = crate::setting("ligatures").as_deref() != Some("off");
        text.set_leading(load_line_spacing());
        crate::cursor::load();
        if let Some(family) = crate::setting("font").filter(|f| !f.is_empty()) {
            if let Err(error) = text.set_mono(Some(&family)) {
                crate::store::log(&format!("font {family}: {error}; JetBrains Mono instead"));
            }
        }
        crate::trace("app: fonts ready");
        let background = load_background();
        let opacity = load_opacity();
        let themes = theme::library(&themes_dir());
        let palette = crate::setting("theme").and_then(|name| themes.iter().position(|t| t.name == name)).unwrap_or(0);
        let mode = crate::setting("appearance").and_then(|value| Mode::parse(&value));
        let shown_mode = mode.unwrap_or_else(|| themes[palette].mode());
        let theme = build_theme(&themes[palette], background, OPACITIES[opacity] as f32 / 100.0, shown_mode);
        platform::set_background(theme.background.to_rgb8());
        let names = backgrounds(shown_mode).map(|(name, _)| name);
        platform::set_background_menu(&names, background.unwrap_or(usize::MAX));
        let (shell_names, selected) = shells::menu(&shell);
        platform::set_shell_menu(&shell_names, selected);
        let ctx = Ctx {
            text,
            theme,
            history: History::load(),
            asked: History::load_asked(),
            commands: Commands::new(),
            sender,
            user_host: user_host(),
            device_name: gpu.as_ref().map_or_else(|| "no GPU".to_owned(), |gpu| gpu.device_name.clone()),
            blink_epoch: Instant::now(),
            toast: None,
            notifications: Vec::new(),
            shell,
            composing: false,
        };
        let mut app = App {
            gpu,
            scene: Scene::new(),
            ctx,
            panes: Vec::new(),
            viewers: Vec::new(),
            viewers_placed: Vec::new(),
            tabs: Tabs::new(),
            titles: HashMap::new(),
            slides: HashMap::new(),
            strip: match std::env::var("TEMINO_TABS").ok().or_else(|| crate::setting("tabs")).as_deref() {
                Some("top") => TabStrip::Top,
                _ => TabStrip::Left,
            },
            sidebar_width: crate::setting("sidebar_width")
                .and_then(|w| w.parse().ok())
                .unwrap_or(SIDEBAR_WIDTH)
                .clamp(SIDEBAR_MIN, SIDEBAR_MAX),
            compact: crate::setting("sidebar").as_deref() == Some("compact"),
            extended: crate::setting("sidebar").as_deref() == Some("extended"),
            zen: crate::setting("zen").as_deref() == Some("on"),
            sidebar_scroll: 0.0,
            sidebar_scroll_max: 0.0,
            sidebar_shown: (usize::MAX, 0),
            tab_list: None,
            window: (width as f32, height as f32),
            scale: 1.0,
            zoom: 1.0,
            width: width as f32,
            height: height as f32,
            focused: true,
            dirty: true,
            title: String::new(),
            cursor: Cursor::IBeam,
            quitting: false,
            leave: None,
            animation_at: None,
            pointer: Pointer::Idle,
            hits: Hits::default(),
            header_hover: None,
            server_hover: None,
            modal: Modal::None,
            tab_digits: None,
            hover_tab: None,
            hover_at: Instant::now(),
            mouse: (0.0, 0.0),
            held: 0,
            preedit: String::new(),
            caret_sent: None,
            installing: None,
            settings: settings::Page::default(),
            themes,
            bindings: Bindings::default(),
            palette,
            previewing: None,
            preview_failed: false,
            theme_edit: None,
            background,
            mode,
            font_choices: Vec::new(),
            opacity,
            blur: crate::setting("blur").as_deref() == Some("on"),
            installed: [false; KINDS.len()],
            fetches_installed: [false; FETCHES.len()],
            default_terminal: None,
            update: None,
            active_at: Instant::now(),
            daily_at: Instant::now() + DAILY_CHECK_EVERY,
            asks: Vec::new(),
            toast_shown: None,
            remote_at: Instant::now(),
            open_test: std::env::var("TEMINO_OPEN_TEST")
                .ok()
                .map(|link| (Instant::now() + Duration::from_secs(2), link)),
            ask_test: std::env::var("TEMINO_ASK_TEST")
                .ok()
                .map(|request| (Instant::now() + Duration::from_secs(2), request)),
            type_test: std::env::var("TEMINO_TYPE_TEST").ok().map(|commands| {
                (Instant::now() + Duration::from_secs(2), commands.split('|').rev().map(str::to_owned).collect())
            }),
            recap_test: std::env::var("TEMINO_RECAP_TEST")
                .ok()
                .and_then(|seconds| seconds.parse::<f32>().ok())
                .map(|seconds| Instant::now() + Duration::from_secs_f32(seconds)),
            relaunch: false,
            primary: matches!(start, Start::Restore),
        };
        app.apply_blur();
        app.bindings.refresh();
        app.apply_quick_terminal();
        app.set_zoom(
            crate::setting("zoom").and_then(|z| z.parse().ok()).unwrap_or(DEFAULT_FONT_SIZE / BASE_FONT_SIZE),
            false,
        );
        match start {
            Start::Restore => app.restore_tabs()?,
            Start::Fresh(cwd) => app.new_tab_in(cwd)?,
        }
        crate::trace("app: shell started");
        Ok(app)
    }

    // ---- what has the keyboard before the panes do --------------------

    /// Opens `modal`, ending whatever was open: a name or a field being
    /// typed is kept, a menu closes, a wait for a shortcut stops.
    fn open_modal(&mut self, modal: Modal) {
        self.end_modal();
        self.modal = modal;
    }

    /// Ends whatever is open, keeping a name or a field as typed.
    fn end_modal(&mut self) {
        match self.modal {
            Modal::Rename(_) => self.finish_rename(),
            Modal::Field(..) => self.finish_field(),
            Modal::Recording(_) | Modal::Menu(_) => self.modal = Modal::None,
            Modal::None => {}
        }
    }

    fn open_menu(&self) -> Option<&TabMenu> {
        match &self.modal {
            Modal::Menu(menu) => Some(menu),
            _ => None,
        }
    }

    /// Closes the open menu, if one is; it, to act on or put back.
    fn take_menu(&mut self) -> Option<TabMenu> {
        match std::mem::replace(&mut self.modal, Modal::None) {
            Modal::Menu(menu) => Some(menu),
            other => {
                self.modal = other;
                None
            }
        }
    }

    fn renaming(&self) -> Option<&Rename> {
        match &self.modal {
            Modal::Rename(rename) => Some(rename),
            _ => None,
        }
    }

    fn renaming_mut(&mut self) -> Option<&mut Rename> {
        match &mut self.modal {
            Modal::Rename(rename) => Some(rename),
            _ => None,
        }
    }

    fn is_renaming(&self) -> bool {
        self.renaming().is_some()
    }

    /// Stops renaming without keeping the name; the open menu, if it's
    /// that instead, closes. For when the tab they were for may be gone.
    fn drop_tab_modal(&mut self) {
        if matches!(self.modal, Modal::Rename(_) | Modal::Menu(_)) {
            self.modal = Modal::None;
        }
    }

    /// The Settings field being typed in: its text, and whether that's all
    /// selected.
    fn field_mut(&mut self) -> Option<(&mut String, &mut bool)> {
        match &mut self.modal {
            Modal::Field(_, text, selected) => Some((text, selected)),
            _ => None,
        }
    }

    fn is_editing_field(&self) -> bool {
        matches!(self.modal, Modal::Field(..))
    }

    fn recording_action(&self) -> Option<&'static str> {
        match self.modal {
            Modal::Recording(action) => Some(action),
            _ => None,
        }
    }

    // ---- panes and tabs -----------------------------------------------

    fn pane(&mut self, id: u64) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|p| p.id == id)
    }

    fn focused_id(&self) -> Option<u64> {
        self.tabs.focused()
    }

    /// A new pane, in the focused pane's directory.
    /// A new pane, in `cwd` or else the focused pane's directory.
    fn make_pane_in(&mut self, cwd: Option<String>) -> Result<u64, String> {
        let id = self.tabs.new_pane_id();
        let cwd = cwd.or_else(|| {
            self.focused_id().and_then(|f| self.panes.iter().find(|p| p.id == f)).map(|p| p.session.cwd.clone())
        });
        let rect = self.content_rect();
        // Only the window's first pane greets with the banner.
        let pane = Pane::new(id, &mut self.ctx, rect, cwd, id == 1)?;
        self.panes.push(pane);
        Ok(id)
    }

    fn make_pane(&mut self) -> Result<u64, String> {
        // The split / new-pane path (tabs and restores go through
        // make_pane_in directly and aren't counted here).
        let id = self.make_pane_in(None)?;
        crate::analytics::bump(crate::analytics::Counter::PanesOpened);
        Ok(id)
    }

    fn new_tab(&mut self) -> Result<(), String> {
        self.new_tab_in(None)
    }

    /// A new tab in `cwd`, or else the focused pane's directory.
    fn new_tab_in(&mut self, cwd: Option<String>) -> Result<(), String> {
        let id = self.make_pane_in(cwd)?;
        crate::debug_log!("tab {}: opened, pane {id}", self.tabs.len() + 1);
        // Settings ▸ Shell's fetch greets each new tab.
        if let Some(command) = fetch::command() {
            if let Some(pane) = self.pane(id) {
                pane.run_when_ready(command);
            }
        }
        let tab = self.tabs.tab(id);
        self.open_tab(tab);
        crate::analytics::bump(crate::analytics::Counter::TabsOpened);
        self.save_tabs();
        Ok(())
    }

    // ---- the loop -----------------------------------------------------

    fn handle(&mut self, message: Msg) {
        match message {
            Msg::Pty(id, bytes) => {
                let Self { panes, ctx, .. } = self;
                let mut moved = false;
                if let Some(pane) = panes.iter_mut().find(|p| p.id == id) {
                    let before = pane.session.cwd.clone();
                    pane.feed(ctx, &bytes);
                    moved = pane.session.cwd != before;
                }
                // Each `cd` is written down at once, so a crash, force quit
                // or logout still reopens the panes where they were.
                if moved {
                    self.save_tabs();
                }
                self.show_notifications();
                self.check_install(id);
                self.dirty = true;
            }
            Msg::ShellExited(id, code) => {
                crate::debug_log!("pane {id}: shell exited, code {code}, {} panes", self.panes.len());
                // With other panes around, `exit` closes this one; the last
                // one offers a new shell instead.
                if self.panes.len() > 1 {
                    self.close_pane(id);
                } else if let Some(pane) = self.pane(id) {
                    pane.session.shell_exited(code);
                }
                self.dirty = true;
            }
            Msg::Ui(event) => self.ui_event(event),
            Msg::Git(id, cwd, changed) => {
                if let Some(pane) = self.pane(id) {
                    pane.git_changes = Some((cwd, changed));
                }
                self.dirty = true;
            }
            Msg::Viewer(id, event) => self.viewer_event(id, event),
            Msg::Remote(command) => self.remote_command(command),
            Msg::Api(call) => {
                let params = crate::json::parse(&call.params).unwrap_or(crate::json::Value::Null);
                let _ = call.reply.send(self.api(&call.method, &params));
                self.dirty = true;
            }
            Msg::Notice(message) => {
                self.ctx.toast = Some((message, Instant::now() + Duration::from_secs(6)));
                self.dirty = true;
            }
            Msg::Update(event) => {
                match event {
                    update::Event::Available(release) => {
                        self.update = Some(UpdateOffer { release, open: true, installing: false })
                    }
                    update::Event::Installed => {
                        self.relaunch = true;
                        self.quit();
                    }
                    update::Event::Failed(error) => {
                        if let Some(offer) = &mut self.update {
                            offer.installing = false;
                        }
                        self.ctx.toast =
                            Some((format!("Update failed: {error}"), Instant::now() + Duration::from_secs(6)));
                    }
                }
                self.dirty = true;
            }
        }
        self.update_title();
    }

    fn tick(&mut self) {
        let now = Instant::now();
        // A whole minute of the window in use (analytics' gauge; the
        // primary window only, and bump itself checks consent).
        if self.primary && now.duration_since(self.active_at) >= Duration::from_secs(60) {
            self.active_at = now;
            crate::analytics::bump(crate::analytics::Counter::ActiveMinutes);
        }
        if self.primary && now >= self.daily_at {
            self.daily_at = now + DAILY_CHECK_EVERY;
            crate::update::check(self.ctx.sender.clone(), false);
            crate::analytics::ping();
        }
        for pane in &mut self.panes {
            if pane.tick(now) {
                self.dirty = true;
            }
        }
        if self.ctx.toast.as_ref().is_some_and(|(_, at)| now >= *at) {
            self.ctx.toast = None;
            self.dirty = true;
        }
        if self.animation_at.is_some_and(|at| now >= at) {
            self.dirty = true;
        }
        if remote::watched() && now >= self.remote_at {
            self.remote_at = now + REMOTE_EVERY;
            let (state, lines) = self.remote_state();
            remote::publish(platform::window_no(), state, lines);
        }
        if self.open_test.as_ref().is_some_and(|(at, _)| now >= *at) {
            let (_, link) = self.open_test.take().unwrap();
            if let Some(id) = self.focused_id() {
                self.open_link(id, link);
            }
            self.dirty = true;
        }
        if self.type_test.as_ref().is_some_and(|(at, _)| now >= *at) {
            let (_, mut commands) = self.type_test.take().unwrap();
            if let Some(command) = commands.pop() {
                self.type_text(command.as_bytes());
                if !commands.is_empty() {
                    self.type_text(b"\r");
                    self.type_test = Some((now + Duration::from_secs(1), commands));
                }
            }
            self.dirty = true;
        }
        if self.ask_test.as_ref().is_some_and(|(at, _)| now >= *at) {
            let (_, request) = self.ask_test.take().unwrap();
            let id = self.focused_id();
            if let Some(pane) = self.panes.iter_mut().find(|p| Some(p.id) == id) {
                pane.ask_test(&mut self.ctx, &request);
            }
            self.dirty = true;
        }
        if self.recap_test.is_some_and(|at| now >= at) {
            self.recap_test = None;
            // With TEMINO_MENU_TEST=account, the account menu instead; with
            // tab or pane, that menu; with settings, the Settings tab.
            let menu = std::env::var("TEMINO_MENU_TEST").unwrap_or_default();
            let kind = match menu.as_str() {
                "account" if self.hits.account_hit.w > 0.0 => {
                    let (x, y) = self.account_menu_at();
                    Some((MenuKind::Account, x, y))
                }
                "tab" => self.hits.tab_hits.first().map(|(row, _)| (MenuKind::Tab, row.x + 40.0, row.bottom() - 6.0)),
                "pane" => Some((MenuKind::Pane, self.width * 0.5, self.height * 0.3)),
                _ => None,
            };
            if let Some((kind, x, y)) = kind {
                self.open_modal(Modal::Menu(TabMenu { tab: self.tabs.active_id(), x, y, kind, opened: now }));
                self.dirty = true;
                return;
            }
            if menu == "settings" {
                self.open_settings();
                self.dirty = true;
                return;
            }
            if let Some(id) = self.focused_id() {
                // With TEMINO_FIND_TEST=<query>, the search bar instead.
                let find = std::env::var("TEMINO_FIND_TEST").ok();
                let note = self.mark_note(id, now);
                if let Some(pane) = self.pane(id) {
                    match find {
                        Some(query) => pane.find_test(&query),
                        None => pane.focus_gained(now, None, note),
                    }
                }
            }
            self.dirty = true;
        }
    }

    fn next_wakeup(&self) -> Option<Instant> {
        let mut times: Vec<Option<Instant>> = self.panes.iter().map(Pane::next_wakeup).collect();
        times.push(self.animation_at);
        times.push(self.recap_test);
        times.push(self.open_test.as_ref().map(|(at, _)| *at));
        times.push(self.ask_test.as_ref().map(|(at, _)| *at));
        times.push(self.type_test.as_ref().map(|(at, _)| *at));
        times.push(self.ctx.toast.as_ref().map(|(_, at)| *at));
        times.push(remote::watched().then_some(self.remote_at));
        // Idle, the loop sleeps till the next of these: the daily check
        // has to be one, or a quiet window would never get to it.
        times.push(self.primary.then_some(self.daily_at));
        times.into_iter().flatten().min()
    }

    fn update_title(&mut self) {
        let Some(id) = self.focused_id() else { return };
        let title = match self.panes.iter().find(|p| p.id == id) {
            Some(pane) => format!("{} — Temino", pane.title()),
            None if id == SETTINGS => "Settings — Temino".to_owned(),
            None => match self.viewers.iter().find(|v| v.id == id) {
                Some(viewer) => format!("{} — Temino", viewer.title),
                None => return,
            },
        };
        if title != self.title {
            platform::set_title(&title);
            self.title = title;
        }
    }

    fn set_cursor(&mut self, cursor: Cursor) {
        if cursor != self.cursor {
            platform::set_cursor(cursor);
            self.cursor = cursor;
        }
    }

    /// Quits Temino: this window and every other one.
    fn quit(&mut self) {
        self.shut_down();
        update::finish(self.relaunch);
        self.leave = Some(platform::quit);
    }

    /// Closes this window; the last one quits.
    fn close_window(&mut self) {
        if platform::window_count() <= 1 {
            self.quit();
            return;
        }
        self.shut_down();
        self.leave = Some(platform::close_window);
    }

    /// Done with this window: its tabs saved (if it keeps them) and its
    /// shells hung up; the loop then ends.
    fn shut_down(&mut self) {
        crate::debug_log!("window: shutting down, {} tabs, {} panes", self.tabs.len(), self.panes.len());
        self.save_tabs();
        self.save_sessions();
        for pane in &mut self.panes {
            pane.hangup();
        }
        self.quitting = true;
    }
}
