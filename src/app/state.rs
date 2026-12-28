//! What a window keeps beside its model (the tabs, panes and viewers):
//! its size, what its chrome shows, the choices you made for it, and the
//! Settings tab's own state. Each is plain data the controllers (the
//! input handlers) change and the drawing reads.

use std::time::Instant;

use super::*;

/// The window's size and zoom.
pub struct Size {
    /// The window's size in its points, and physical pixels per point.
    pub window: (f32, f32),
    pub scale: f32,
    /// Command+plus/minus: everything is drawn this much larger.
    pub zoom: f32,
    /// The window's size in layout points (zoomed), which everything is
    /// laid out in.
    pub width: f32,
    pub height: f32,
}

impl Size {
    /// The window's points to layout points: divided by the zoom. Mouse
    /// events come in window points; the way back (`inverse`) is for what
    /// the platform places, the input method's caret and native views.
    pub fn unzoom(&self) -> Scale<Points, Layout> {
        Scale::unzoom(self.zoom)
    }

    /// Layout points to the frame's physical pixels.
    pub fn pixel_scale(&self) -> Scale<Layout, Pixels> {
        Scale::new(self.scale * self.zoom)
    }
}

/// The chrome's view state: none of it is saved, and all of it is
/// worked out again from the model and the pointer.
pub struct View {
    /// Where each tab's row was last drawn, and where it slides from.
    pub slides: HashMap<TabId, Slide>,
    /// How far the sidebar's list is scrolled down, and the most it can
    /// be (from the last frame).
    pub sidebar_scroll: f32,
    pub sidebar_scroll_max: f32,
    /// The current tab and the tab count the list last scrolled to show.
    pub sidebar_shown: (usize, usize),
    pub cursor: Cursor,
    /// When the frame on screen goes stale on its own (spinner, blink).
    pub animation_at: Option<Instant>,
    /// The frames the GPU couldn't draw, and when it's tried again.
    pub lost: Lost,
    /// What the last frame laid out for the pointer to land on.
    pub hits: Hits,
    /// The agent header under the pointer, and the pane whose server
    /// link is.
    pub header_hover: Option<PaneId>,
    pub server_hover: Option<PaneId>,
    pub hover_tab: Option<TabId>,
    /// When the pointer came onto the hovered tab, for its path's label.
    pub hover_at: Instant,
    /// What an input method is composing, drawn at the cursor.
    pub preedit: String,
    /// The caret last reported to the platform, in window pixels.
    pub caret_sent: Option<[i32; 3]>,
    /// The toast on screen and when it came up: it fades in from there.
    pub toast_shown: Option<(String, Instant)>,
}

/// How the window looks, as picked in Settings or by its shortcuts.
pub struct Prefs {
    pub strip: TabStrip,
    /// The sidebar's width when not compact, and whether it is compact;
    /// or extended, its rows grown to say what each pane is doing.
    pub sidebar_width: f32,
    pub compact: bool,
    pub extended: bool,
    /// Zen mode: the current tab alone, framed, and nothing else.
    pub zen: bool,
    /// Command+B's choice to show or hide the tab list; until then it shows
    /// once there is a second tab. Hidden, tabs still switch by key.
    pub tab_list: Option<bool>,
    /// The theme library, the scheme in use, and the background picked
    /// over it (None: the scheme's own).
    pub themes: Themes,
    /// The keys file, as last read.
    pub bindings: Bindings,
    pub background: Option<usize>,
    /// Light or Dark, as picked in Settings; None: each theme's own.
    pub mode: Option<Mode>,
    pub opacity: usize,
    pub blur: bool,
}

/// The Settings tab's own state, apart from the settings themselves.
pub struct SettingsState {
    /// The Settings tab's page, and what it shows that the theme doesn't.
    pub page: settings::Page,
    /// The choice the pointer is over in Settings, shown for now in place
    /// of the one in use (see `preview`), and whether it failed to load.
    pub previewing: Option<settings::Preview>,
    pub preview_failed: bool,
    /// The theme editor, open on a theme of your own: the color it's
    /// changing, and whether Delete was clicked once already.
    pub theme_edit: Option<(theme::Slot, bool)>,
    /// The fonts Settings' font list offers (None: the bundled one), as of
    /// it opening.
    pub font_choices: Vec<Option<String>>,
    /// The models Settings' model list offers (None: the provider's
    /// default), as the server last listed them; None while it's asked.
    pub model_choices: Option<Vec<Option<String>>>,
    /// The wall displays on the network, looked for while their tab shows.
    #[cfg(target_os = "macos")]
    pub displays: crate::display::Finding,
    /// The ones drawn, which is what a click means.
    #[cfg(target_os = "macos")]
    pub displays_shown: Vec<crate::display::Place>,
    #[cfg(target_os = "macos")]
    pub finder: Option<crate::display::Finder>,
    /// Which of KINDS are installed, as of the Settings tab opening.
    pub installed: [bool; KINDS.len()],
    /// Which of fetch::FETCHES are installed, as of opening Settings.
    pub fetches_installed: [bool; FETCHES.len()],
    /// Temino is the system's terminal, as of the Settings tab opening.
    pub default_terminal: Option<bool>,
}

/// `TEMINO_*_TEST` variables: what to do on its own after launch.
pub struct Demos {
    /// `TEMINO_RECAP_TEST=<seconds>`: show the focused pane's recap this
    /// long after launch, as Command+I would, for screenshots.
    pub recap: Option<Instant>,
    /// `TEMINO_OPEN_TEST=<link>`: open it from the focused pane two
    /// seconds after launch, as a click on it would, for screenshots.
    pub open: Option<(Instant, String)>,
    /// `TEMINO_ASK_TEST=<request>`: ask it in AI mode from the focused pane
    /// two seconds after launch, as typing it and Enter would, for screenshots.
    pub ask: Option<(Instant, String)>,
    /// `TEMINO_TYPE_TEST=<command>|<command>…`: type each into the focused
    /// pane and press Enter, the first two seconds after launch and the rest
    /// a second apart, for screenshots. A last one left without `|` after it
    /// stays in the input, unsent.
    pub typing: Option<(Instant, Vec<String>)>,
    /// `TEMINO_LOSE_FRAME_TEST=<n>`: the nth frame counts as one the GPU
    /// couldn't draw (lost_frame.rs), to check the window draws on. The
    /// frames still to go, the lost one among them; 0 with none to lose.
    pub lose_frame: u32,
}
