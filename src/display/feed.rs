//! `temino display-feed`: prints a JSON line about the active Claude Code
//! sessions, every second or so, for ssh to carry. The display hangs in a room,
//! so a line holds session titles, project names, tool names, short descriptions
//! and file names, and never prompts, commands, tool output or full paths.

use super::{board, ci, github, limits, load, mac, tasks, time, usage};
use crate::store::Locked;

use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub fn run(once: bool) {
    let Ok(home) = std::env::var("HOME") else { return };
    let claude = Path::new(&home).join(".claude");
    let root = claude.join("projects");

    let mut board = board::Board::default();
    let usage = usage::Counted::default();
    if once {
        usage.once(&root)
    } else {
        usage.watch(root)
    }
    let limits = limits::Limits::default();
    if once {
        limits.once()
    } else {
        limits.watch()
    }
    let github = github::Github::default();
    if once {
        github.once()
    } else {
        github.watch()
    }
    let ci = ci::Ci::default();
    if once {
        ci.once()
    } else {
        ci.watch()
    }
    let mut load = load::Load::new();
    let mut mac = mac::Mac::new();
    let mut tasks = tasks::Tasks::new();
    let mut last_mac: Option<Instant> = None;
    let wifi = Arc::new(Mutex::new(None));
    if !once {
        hear_wifi(wifi.clone());
    }
    let mut last_find: Option<Instant> = None;
    let mut last_sent: Option<(String, Instant)> = None;

    if !once {
        leave_with_temino();
    }
    loop {
        if due(last_find, 3) {
            board.find(&claude, time::now_ms());
            last_find = Some(Instant::now());
        }
        board.poll(once);

        let now = time::now_ms();
        usage.by_use(board.billed());
        let mut v = board.json(now);
        v["usage"] = usage.json();
        for card in v["sessions"].as_array_mut().into_iter().flatten() {
            let id = card["id"].as_str().unwrap_or("");
            if let Some(cost) = usage.billed(id) {
                card["cost"] = cost;
            }
        }
        v["limits"] = limits.json();
        v["github"] = github.json();
        v["ci"] = ci.json();
        load.sample(now);
        v["load"] = load.json(now);
        if due(last_mac, 2) {
            mac.sample();
            last_mac = Some(Instant::now());
        }
        v["mac"] = mac.json();
        v["tasks"] = tasks.json(now);
        v["mac"]["wifi"] = wifi.locked().clone().into();
        let body = v.to_string();
        // Send changes at once and a heartbeat every 3 s, so the display can
        // tell "nothing happened" from "the Mac is gone".
        let send = match &last_sent {
            Some((prev, at)) => *prev != body || at.elapsed() >= Duration::from_secs(3),
            None => true,
        };
        if send {
            let mut out = std::io::stdout().lock();
            // A closed pipe means ssh dropped; Temino starts both again.
            if writeln!(out, "{body}").and_then(|_| out.flush()).is_err() {
                return;
            }
            last_sent = Some((body, Instant::now()));
        }
        if once {
            return;
        }
        // A change of pane should show at once, so look for that more often.
        for _ in 0..4 {
            // A quick test is over in less than a second.
            tasks.sample(&board.numbers(), time::now_ms());
            std::thread::sleep(Duration::from_millis(170));
            if board.moved(time::now_ms()) {
                board.find(&claude, time::now_ms());
                last_find = Some(Instant::now());
                break;
            }
        }
    }
}

/// The Wi-Fi network's name from Temino, a line each time it changes; empty
/// for none to show.
fn hear_wifi(wifi: Arc<Mutex<Option<String>>>) {
    if std::io::stdin().is_terminal() {
        return;
    }
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            *wifi.locked() = Some(super::wifi::clean(&line)).filter(|name| !name.is_empty());
        }
    });
}

fn due(last: Option<Instant>, secs: u64) -> bool {
    last.is_none_or(|t| t.elapsed() >= Duration::from_secs(secs))
}

/// Temino is gone (it quit, or crashed): this goes too, even in the middle of
/// a long read.
fn leave_with_temino() {
    let temino = std::os::unix::process::parent_id();
    std::thread::spawn(move || loop {
        if std::os::unix::process::parent_id() != temino {
            std::process::exit(0);
        }
        std::thread::sleep(Duration::from_secs(1));
    });
}
