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
mod feed;
mod focus;
mod github;
mod keep;
mod limits;
mod load;
mod open;
mod pick;
mod price;
mod run;
mod session;
mod time;
mod usage;

use std::fs::File;
use std::process::{Child, Command, Stdio};
use std::sync::Once;
use std::time::Duration;

/// After a dropped connection, and between looks at the settings when off.
const AGAIN: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_secs(2);

/// The program the other side runs. Always named: with none, a login shell would
/// read the lines as commands, and a session's title could hold one.
const RECEIVER: &str = "temino-display";

/// Where to send, as set.
#[derive(Clone, PartialEq, Debug)]
struct Target {
    host: String,
    /// A key for this alone, so the other side can limit what it may do.
    key: Option<String>,
}

fn target() -> Option<Target> {
    let host = crate::setting("display").filter(|host| !host.is_empty() && host != "off")?;
    let key = crate::setting("display_key").filter(|key| !key.is_empty()).map(|key| match key.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", std::env::var("HOME").unwrap_or_default()),
        None => key,
    });
    Some(Target { host, key })
}

/// Starts watching the setting; once per app, however many windows.
pub fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("display".into()).spawn(|| watch());
    });
}

fn watch() -> ! {
    let mut said = String::new();
    // Held for as long as this Temino runs: a second one doesn't send too.
    let mut lock = None;
    loop {
        if let Some(target) = target() {
            if lock.is_none() {
                lock = only_one();
            }
            if lock.is_some() {
                let error = send(&target).unwrap_or_else(|error| error.to_string());
                // A display that is off all night is one line, not thousands.
                if !error.is_empty() && error != said {
                    crate::store::log(&format!("display: {error}"));
                    said = error;
                }
            }
        }
        std::thread::sleep(AGAIN);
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
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let Some(lines) = feed.stdout.take() else { return end(feed).map(|()| String::new()) };
    let ssh = ssh(target).stdin(lines).stdout(Stdio::null()).stderr(Stdio::piped()).spawn();
    let mut ssh = match ssh {
        Ok(ssh) => ssh,
        Err(error) => {
            end(feed)?;
            return Err(error);
        }
    };
    while ssh.try_wait()?.is_none() && self::target().as_ref() == Some(target) {
        std::thread::sleep(LOOK);
    }
    // The feed first: with nobody left to write, ssh's error output ends too.
    end(feed)?;
    let _ = ssh.kill();
    let said = ssh.stderr.take().and_then(|err| crate::limits::read(err, crate::limits::ERROR_TEXT).ok());
    ssh.wait()?;
    Ok(said.map_or(String::new(), |said| String::from_utf8_lossy(&said).trim().to_owned()))
}

fn end(mut child: Child) -> std::io::Result<()> {
    let _ = child.kill();
    child.wait().map(drop)
}

/// `temino display [user@host | off]` and `temino display-feed [--once]`.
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
        (_, Some(host)) => {
            crate::save_setting("display", if host == "off" { "" } else { host });
            println!("{}", if host == "off" { "Off." } else { "Set; a running Temino starts within 10 seconds." });
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_is_never_an_option_and_its_key_is_used_alone() {
        let words = |target: &Target| -> Vec<String> {
            ssh(target).get_args().map(|arg| arg.to_string_lossy().into_owned()).collect()
        };
        let plain = words(&Target { host: "-oProxyCommand=x".into(), key: None });
        assert_eq!(plain[plain.len() - 3..], ["--", "-oProxyCommand=x", RECEIVER]);
        assert!(!plain.contains(&"-i".to_owned()));
        let keyed = words(&Target { host: "me@wall".into(), key: Some("/k".into()) });
        assert!(keyed.windows(2).any(|w| w == ["-i", "/k"]) && keyed.contains(&"IdentityAgent=none".to_owned()));
    }

    #[test]
    fn only_one_temino_sends() {
        let first = only_one();
        assert!(first.is_some() && only_one().is_none());
        drop(first);
        assert!(only_one().is_some());
    }
}
