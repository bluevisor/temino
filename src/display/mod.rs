//! A wall display for your Claude Code sessions: `display=user@host` in the
//! settings file (or `temino display user@host`) sends a line of JSON about
//! them to another machine over ssh, while Temino runs. Off unless set.
//!
//! The reading is done by a process of its own (`temino display-feed`,
//! feed.rs), so transcripts of hundreds of MB never hold up a terminal. What
//! is sent, and what never is: docs/wall-display.md.

mod activity;
mod agents;
mod board;
mod ci;
mod codex;
mod discover;
mod feed;
mod focus;
mod github;
mod keep;
mod limits;
mod load;
mod mac;
mod open;
mod opencode;
mod pick;
mod plan;
mod price;
mod run;
mod session;
mod tally;
mod tasks;
mod time;
mod usage;
pub mod wifi;
mod window;

pub use discover::{Finder, Finding, Place};

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use crate::store::Locked;

/// After a dropped connection.
const AGAIN: Duration = Duration::from_secs(10);
/// How soon a changed setting is noticed.
const LOOK: Duration = Duration::from_millis(500);
/// How often the Wi-Fi network's name is looked at.
const WIFI: Duration = Duration::from_secs(5);
/// As much of a line of ssh's as is read at a time.
const SSH_LINE: u64 = 4096;

/// The program the other side runs. Always named: with none, a login shell would
/// read the lines as commands, and a session's title could hold one.
const RECEIVER: &str = "temino-display";

/// Where to send, as set.
#[derive(Clone, PartialEq, Debug)]
struct Target {
    host: String,
    /// A key for this alone, so the other side can limit what it may do.
    key: Option<String>,
    /// Picked from the ones found, which ssh may not know yet.
    picked: bool,
}

fn target() -> Option<Target> {
    let host = crate::setting("display").filter(|host| !host.is_empty() && host != "off")?;
    let key = crate::setting("display_key").filter(|key| !key.is_empty()).map(|key| match key.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", std::env::var("HOME").unwrap_or_default()),
        None => key,
    });
    let picked = crate::setting("display_picked").as_ref() == Some(&host);
    Some(Target { host, key, picked })
}

/// The address to send to, or the one it was before it was turned off.
pub fn address() -> String {
    let set = |key: &str| crate::setting(key).filter(|host| !host.is_empty() && host != "off");
    set("display").or_else(|| set("display_last")).unwrap_or_default()
}

pub fn on() -> bool {
    target().is_some()
}

/// Sends to this address from now on; empty turns it off, and keeps the
/// address for turning it on again.
pub fn choose(address: &str) {
    let address = address.trim();
    let before = self::address();
    crate::save_setting("display_last", if address.is_empty() { &before } else { address });
    crate::save_setting("display", address);
}

/// Sends to a display picked in Settings from the ones found.
pub fn pick(address: &str) {
    crate::save_setting("display_picked", address);
    choose(address);
}

/// How sending goes, for the host it goes to.
#[derive(Clone, PartialEq, Debug)]
enum State {
    Connecting,
    Sending,
    /// Another Temino has the lock.
    Elsewhere,
    Trouble(String),
}

static STATE: Mutex<Option<(String, State)>> = Mutex::new(None);

fn say(target: &Target, state: State) {
    *STATE.locked() = Some((target.host.clone(), state));
}

/// How it goes, in words for Settings.
pub fn status() -> String {
    let Some(target) = target() else { return "Off".to_owned() };
    // What was said of another host says nothing of this one.
    let state = STATE.locked().clone().filter(|(host, _)| *host == target.host).map(|(_, state)| state);
    match state.unwrap_or(State::Connecting) {
        State::Connecting => "Connecting…".to_owned(),
        State::Sending => "Connected · sending while Temino runs".to_owned(),
        State::Elsewhere => "Another Temino is sending already".to_owned(),
        State::Trouble(why) => format!("{why} · trying again"),
    }
}

/// What ssh said, as the thing to know about it.
fn plain(said: &str) -> String {
    let known = [
        ("IDENTIFICATION HAS CHANGED", "Not the same machine as before (its ssh host key changed)"),
        ("Host key verification failed", "ssh doesn't know it yet: connect to it once with ssh"),
        ("Permission denied", "It doesn't accept this Mac's ssh key"),
        ("Could not resolve", "Can't find it on the network"),
        ("timed out", "It doesn't answer"),
        ("No route to host", "It doesn't answer"),
        ("Connection refused", "It doesn't take ssh connections"),
        ("not found", "It has no temino-display program"),
    ];
    match known.iter().find(|(words, _)| said.contains(words)) {
        Some((_, plain)) => (*plain).to_owned(),
        None => said.lines().last().filter(|line| !line.is_empty()).unwrap_or("The connection dropped").to_owned(),
    }
}

/// Starts watching the setting; once per app, however many windows.
pub fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("display".into()).spawn(|| {
            wifi::ask();
            watch()
        });
    });
}

fn watch() -> ! {
    let mut said = String::new();
    // Held for as long as this Temino runs: a second one doesn't send too.
    let mut lock = None;
    loop {
        let target = target();
        if let Some(target) = &target {
            if lock.is_none() {
                lock = only_one();
            }
            if lock.is_none() {
                say(target, State::Elsewhere);
            } else {
                let error = send(target).unwrap_or_else(|error| error.to_string());
                if self::target().as_ref() == Some(target) {
                    say(target, State::Trouble(plain(&error)));
                }
                // A display that is off all night is one line, not thousands.
                if !error.is_empty() && error != said {
                    crate::store::log(&format!("display: {error}"));
                    said = error;
                }
            }
        }
        // A new address is tried at once.
        let since = Instant::now();
        while since.elapsed() < AGAIN && self::target() == target {
            std::thread::sleep(LOOK);
        }
    }
}

fn only_one() -> Option<File> {
    crate::create_private_dir(&crate::settings_dir());
    let file = File::create(format!("{}/display.lock", crate::settings_dir())).ok()?;
    file.try_lock().ok().map(|()| file)
}

fn ssh(target: &Target) -> Command {
    let mut ssh = Command::new("/usr/bin/ssh");
    ssh.args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=6"]);
    ssh.args(["-o", "ServerAliveInterval=4", "-o", "ServerAliveCountMax=3"]);
    // VERBOSE says when it's in.
    ssh.args(["-o", "LogLevel=VERBOSE"]);
    // Whatever your ssh setup lends other machines, a display gets none of it.
    ssh.args(["-a", "-x", "-o", "ClearAllForwardings=yes", "-o", "PermitLocalCommand=no"]);
    if target.picked {
        // Picking it was the yes that ssh would ask for here: its host key is
        // kept the first time, and must be the same ever after.
        ssh.args(["-o", "StrictHostKeyChecking=accept-new"]);
    }
    if let Some(key) = &target.key {
        // This key and nothing else: no agent asking to be unlocked.
        ssh.args(["-F", "/dev/null", "-i", key, "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none"]);
    }
    // `--`: a host is never taken for an option.
    ssh.args(["--", &target.host, RECEIVER]);
    ssh
}

/// Sends until the connection drops or the setting changes; what ssh said.
fn send(target: &Target) -> std::io::Result<String> {
    let mut feed = Command::new(std::env::current_exe()?)
        .arg("display-feed")
        .env_remove("CLAUDECODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut names = feed.stdin.take();
    let Some(lines) = feed.stdout.take() else { return end(feed).map(|()| String::new()) };
    let ssh = ssh(target).stdin(lines).stdout(Stdio::null()).stderr(Stdio::piped()).spawn();
    let mut ssh = match ssh {
        Ok(ssh) => ssh,
        Err(error) => {
            end(feed)?;
            return Err(error);
        }
    };
    let host = target.clone();
    let said = ssh.stderr.take().map(|err| std::thread::spawn(move || listen(err, &host)));
    let (mut wifi, mut looked) = (None, None::<Instant>);
    while ssh.try_wait()?.is_none() && self::target().as_ref() == Some(target) {
        if looked.is_none_or(|at| at.elapsed() >= WIFI) {
            looked = Some(Instant::now());
            let now = match wifi::look() {
                wifi::Wifi::Named(name) => name,
                _ => String::new(),
            };
            if wifi.as_ref() != Some(&now) {
                // A feed that ended takes ssh with it, and both start again.
                let _ = names.as_mut().map(|names| writeln!(names, "{now}"));
                wifi = Some(now);
            }
        }
        std::thread::sleep(LOOK);
    }
    // The feed first: with nobody left to write, ssh's error output ends too.
    end(feed)?;
    let _ = ssh.kill();
    ssh.wait()?;
    Ok(said.and_then(|said| said.join().ok()).unwrap_or_default())
}

/// Reads what ssh says until it ends: that it's in, and what went wrong.
fn listen(err: impl Read, target: &Target) -> String {
    let mut err = BufReader::new(err);
    let mut wrong: Vec<String> = Vec::new();
    loop {
        let mut line = Vec::new();
        // A piece at a time: the other side can write here too, without end.
        match std::io::BufRead::read_until(&mut err.by_ref().take(SSH_LINE), b'\n', &mut line) {
            Ok(0) | Err(_) => return wrong.join("\n"),
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&line).chars().filter(|c| !c.is_control()).collect::<String>();
        if line.starts_with("Authenticated to ") {
            say(target, State::Sending);
        } else if !chatter(&line) {
            wrong.push(line.trim().to_owned());
            // The last few say why it ended.
            if wrong.len() > 8 {
                wrong.remove(0);
            }
        }
    }
}

/// What VERBOSE adds that isn't trouble.
fn chatter(line: &str) -> bool {
    let starts = ["Transferred: ", "Bytes per second: ", "Warning: Permanently added", "Authenticated using "];
    line.trim().is_empty() || starts.iter().any(|start| line.starts_with(start))
}

fn end(mut child: Child) -> std::io::Result<()> {
    let _ = child.kill();
    child.wait().map(drop)
}

/// `temino display [user@host | find | off]` and `temino display-feed [--once]`.
pub fn command(name: &str, args: &[String]) -> i32 {
    let arg = args.first().map(String::as_str);
    match (name, arg) {
        // The sending on its own, without a window: to check a change.
        ("display-feed", Some("--send")) => watch(),
        ("display-feed", _) => feed::run(arg == Some("--once")),
        (_, None) => match target() {
            Some(target) => println!("Sending to {} while Temino runs.", target.host),
            None => println!("Off. `temino display user@host` turns it on."),
        },
        (_, Some("find")) => find(),
        (_, Some(host)) => {
            choose(if host == "off" { "" } else { host });
            println!("{}", if host == "off" { "Off." } else { "Set; a running Temino starts at once." });
        }
    }
    0
}

/// The displays that announce themselves, in the few seconds it takes them.
fn find() {
    let (send, found) = std::sync::mpsc::channel();
    let finder = Finder::start(move |finding| drop(send.send(finding)));
    std::thread::sleep(Duration::from_secs(4));
    drop(finder);
    let finding = found.try_iter().last().unwrap_or_default();
    if let Some(trouble) = &finding.trouble {
        println!("{trouble}");
    } else if finding.places.is_empty() {
        println!("No wall display on this network announces itself.");
    }
    for place in finding.places {
        println!("{}  {}", place.address, place.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_keeps_the_address_for_turning_it_on_again() {
        choose("me@wall");
        assert_eq!((on(), address()), (true, "me@wall".to_owned()));
        choose("");
        assert_eq!((on(), address(), status()), (false, "me@wall".to_owned(), "Off".to_owned()));
        crate::save_setting("display_last", "");
        assert_eq!(address(), "");
    }

    #[test]
    fn what_ssh_says_becomes_one_plain_line() {
        assert!(plain("me@wall: Permission denied (publickey).").contains("ssh key"));
        assert!(plain("a\nb").ends_with('b') && !plain("").is_empty());
        let target = Target { host: "x".into(), key: None, picked: false };
        let said = listen(&b"Authenticated to x ([::1]:22) using \"publickey\".\nTransferred: sent 1\nsh: temino-display: not found\n"[..], &target);
        assert_eq!(said, "sh: temino-display: not found");
        assert_eq!(*STATE.locked(), Some(("x".to_owned(), State::Sending)));
    }

    #[test]
    fn a_host_is_never_an_option_and_its_key_is_used_alone() {
        let words = |target: &Target| -> Vec<String> {
            ssh(target).get_args().map(|arg| arg.to_string_lossy().into_owned()).collect()
        };
        let plain = words(&Target { host: "-oProxyCommand=x".into(), key: None, picked: false });
        assert_eq!(plain[plain.len() - 3..], ["--", "-oProxyCommand=x", RECEIVER]);
        assert!(!plain.contains(&"-i".to_owned()));
        // Nothing lent, and a new host key taken only for one you picked.
        assert!(plain.contains(&"-a".to_owned()) && plain.contains(&"ClearAllForwardings=yes".to_owned()));
        assert!(!plain.iter().any(|word| word.contains("accept-new")));
        let keyed = words(&Target { host: "me@wall".into(), key: Some("/k".into()), picked: true });
        assert!(keyed.iter().any(|word| word.contains("accept-new")));
        assert!(keyed.windows(2).any(|w| w == ["-i", "/k"]) && keyed.contains(&"IdentityAgent=none".to_owned()));
    }

    #[test]
    fn only_one_temino_sends() {
        let first = only_one();
        assert!(first.is_some() && only_one().is_none());
        drop(first);
        // A program that another test is just starting has the lock too, for a moment.
        let free = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            only_one().is_some()
        });
        assert!(free);
    }
}
