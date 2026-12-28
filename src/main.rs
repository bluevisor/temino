//! Temino: an ADHD-friendly, GPU-accelerated modern block terminal, designed
//! for the AI age, for Haiku, Linux and macOS, rendered with Vulkan (Metal on
//! macOS).

// Drawing helpers take a scene, the text system, a position and a style.
#![allow(clippy::too_many_arguments)]

mod agent;
mod analytics;
mod api;
mod app;
mod ask;
mod avatar;
mod bindings;
mod cli;
mod complete;
mod crash;
mod cursor;
#[cfg(target_os = "macos")]
mod display;
mod e2e;
mod editor;
mod fetch;
mod find;
mod fonts;
#[cfg(not(target_os = "macos"))]
mod gpu;
#[cfg(target_os = "macos")]
#[path = "metal.rs"]
mod gpu;
mod graphemes;
mod hooks;
mod json;
mod keys;
mod limits;
mod llm;
mod notify;
mod opener;
mod pane;
mod picture;
mod platform;
mod relay;
mod remote;
mod resume;
mod scene;
mod session;
mod settings;
mod settings_file;
mod shells;
mod store;
mod text;
mod theme;
mod ui;
mod units;
mod update;
mod viewer;

use std::sync::mpsc;
use std::thread;
pub use store::Locked;

/// A pane's number in this window: a shell, a viewer or Settings. Its
/// own type, so it can't be passed where a tab's place, a pane's saved
/// key or a process id is meant; `.0` is the number, for the command
/// line, remotes and the environment (`TEMINO_PANE`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct PaneId(pub u64);

/// In tests a pane's number can be compared with a plain one, so what a
/// test expects reads `[3, 1, 2]`.
#[cfg(test)]
impl PartialEq<u64> for PaneId {
    fn eq(&self, other: &u64) -> bool {
        self.0 == *other
    }
}

impl std::fmt::Display for PaneId {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

pub enum Msg {
    Ui(platform::UiEvent),
    /// Output from the shell of the pane with this id.
    Pty(PaneId, Vec<u8>),
    ShellExited(PaneId, i32),
    /// A message for the user from another thread (the updater).
    Notice(String),
    Update(update::Event),
    /// The models the AI provider lists, for Settings' model list.
    Models(Result<Vec<String>, String>),
    /// The wall displays found on the network, or how sending goes changed.
    #[cfg(target_os = "macos")]
    Displays(display::Finding),
    /// How many files changed in a pane's repository: pane, folder, count.
    Git(PaneId, String, usize),
    /// News from the viewer with this id.
    Viewer(u64, platform::ViewerEvent),
    /// What a remote (the phone) asks this window to do.
    Remote(remote::Command),
    /// A request over the API socket, for this window.
    Api(api::Call),
}

/// History, the shell integration script and logs: ~/config/settings/Temino
/// on Haiku, ~/Library/Application Support/Temino on macOS, and
/// $XDG_CONFIG_HOME/temino (~/.config/temino) on Linux.
pub fn settings_dir() -> String {
    // Under `cargo test`, a folder of the test run's own: no test reads or
    // writes your settings, tabs or history.
    #[cfg(test)]
    {
        let dir = std::env::temp_dir().join(format!("temino-test-settings-{}", std::process::id()));
        dir.to_string_lossy().into_owned()
    }
    #[cfg(not(test))]
    settings_dir_real()
}

#[cfg(not(test))]
fn settings_dir_real() -> String {
    // A second Temino with its own settings and tabs, e.g. a test build.
    if let Some(dir) = std::env::var("TEMINO_SETTINGS").ok().filter(|d| !d.is_empty()) {
        return dir;
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/boot/home".into());
    if cfg!(target_os = "haiku") {
        format!("{home}/config/settings/Temino")
    } else if cfg!(target_os = "macos") {
        format!("{home}/Library/Application Support/Temino")
    } else {
        let config = std::env::var("XDG_CONFIG_HOME").ok().filter(|d| !d.is_empty());
        format!("{}/temino", config.unwrap_or_else(|| format!("{home}/.config")))
    }
}

/// `key=value` lines in the settings file: the value of `key`, if set
/// (see settings_file.rs, which every read and save goes through).
pub fn setting(key: &str) -> Option<String> {
    settings_file::get(key)
}

pub fn save_setting(key: &str, value: &str) {
    settings_file::set(key, value);
}

/// Makes `dir` (and its parents) and leaves it readable only by you, as
/// it holds saved terminal output and command history.
pub fn create_private_dir(dir: &str) {
    let _ = std::fs::create_dir_all(dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
}

/// Replaces `path`, readable only by you, all at once (see
/// `store::write_atomic`).
pub fn write_private(path: &str, contents: impl AsRef<[u8]>) {
    store::write_atomic(path, contents.as_ref(), true);
}

/// Reports a fatal error the way native apps do, with an alert.
pub fn fatal(message: &str) {
    eprintln!("temino: {message}");
    create_private_dir(&settings_dir());
    // A crash, counted (a count only, and only with analytics consent).
    analytics::bump(analytics::Counter::Crashes);
    store::log(message);
    // crash.log keeps the latest crash on its own, for a bug report.
    let line = format!("{} {} {message}\n", store::timestamp_now(), env!("CARGO_PKG_VERSION"));
    let _ = std::fs::write(format!("{}/crash.log", settings_dir()), line);
    platform::alert(&format!("Temino: {message}"));
}

/// With TEMINO_TRACE set, appends a timestamped line to trace.log in the
/// settings directory (flushed, so it survives a hang).
pub fn trace(message: &str) {
    use std::io::Write;
    use std::sync::OnceLock;
    static START: OnceLock<Option<std::time::Instant>> = OnceLock::new();
    let Some(start) = START.get_or_init(|| std::env::var_os("TEMINO_TRACE").map(|_| std::time::Instant::now())) else {
        return;
    };
    create_private_dir(&settings_dir());
    let path = format!("{}/trace.log", settings_dir());
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{:9.3} {message}", start.elapsed().as_secs_f64());
    }
}

const WIDTH: u32 = 980;
const HEIGHT: u32 = 640;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(target_os = "haiku")]
    if args.get(1).map(String::as_str) == Some("--pty-exec") {
        std::process::exit(platform::pty_exec(&args[2..]));
    }
    // `temino list`, `temino run …`, `temino mcp`: a client of the running
    // Temino (cli.rs), not another window.
    if args.get(1).is_some_and(|a| cli::COMMANDS.contains(&a.as_str())) {
        std::process::exit(cli::run(&args[1..]));
    }
    if args.get(1).map(String::as_str) == Some("--selftest") {
        let path = args.get(2).map_or("/tmp/temino-selftest.ppm", String::as_str);
        // Optional WIDTHxHEIGHT and frame count, for soak tests.
        let (width, height) = args
            .get(3)
            .and_then(|s| s.split_once('x'))
            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
            .unwrap_or((480, 160));
        let frames = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(3);
        std::process::exit(app::selftest(path, width, height, frames));
    }
    // Opened as the system's terminal (`temino -e htop`): a new tab in the
    // Temino already running, or in this one once it's up.
    let launch = opener::from_args(&args[1..]);
    if launch.as_ref().is_some_and(opener::hand_to_running) {
        std::process::exit(0);
    }
    store::install_panic_hook();
    crash::install();

    let (sender, receiver) = mpsc::channel();
    platform::app_new("application/x-vnd.bluevisor-Temino");
    opener::install();
    notify::install();
    platform::window_new("Temino", WIDTH, HEIGHT, sender.clone());
    // Command+N: another window with a core thread of its own, fresh.
    platform::on_new_window(|receiver, sender, cwd| app::run(receiver, sender, WIDTH, HEIGHT, app::Start::Fresh(cwd)));
    // On Haiku another window is another team, started `--new-window [dir]`.
    let start = match args.get(1).map(String::as_str) {
        Some("--new-window") => app::Start::Fresh(args.get(2).cloned()),
        _ => app::Start::Restore,
    };
    thread::Builder::new()
        .name("temino core".into())
        .spawn(move || app::run(receiver, sender, WIDTH, HEIGHT, start))
        .expect("core thread");
    if let Some(open) = launch {
        opener::open(open);
    }
    platform::app_run();
    std::process::exit(0);
}
