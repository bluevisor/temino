//! Runs a helper program that must not hold the feed up.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const GIVE_UP: Duration = Duration::from_secs(45);

/// What it printed, or None if it could not start, failed or took too long.
pub fn output(cmd: &mut Command) -> Option<String> {
    outcome(cmd).ok()
}

/// As [`output`], but a failure or giving up brings what it had said on stderr.
pub fn outcome(cmd: &mut Command) -> Result<String, String> {
    within(cmd, GIVE_UP)
}

fn within(cmd: &mut Command, limit: Duration) -> Result<String, String> {
    fn text(pipe: Option<impl Read>) -> String {
        let bytes = pipe.and_then(|p| crate::limits::read(p, crate::limits::ERROR_TEXT).ok()).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }
    let started = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = started.map_err(|e| e.to_string())?;
    // Read as it comes: a pipe holds only some KB, and then the program waits.
    let out = child.stdout.take();
    let out = std::thread::spawn(move || {
        let bytes = out.and_then(|p| crate::limits::read(p, crate::limits::HELPER_OUTPUT).ok());
        String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned()
    });
    let t0 = Instant::now();
    // Most answer in a few ms; look less often at one that doesn't.
    let mut wait = Duration::from_millis(3);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(out.join().unwrap_or_default()),
            Ok(None) if t0.elapsed() < limit => {
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_millis(200));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(text(child.stderr.take()));
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_failure_and_giving_up_both_bring_what_was_said() {
        let run = |script: &str| within(Command::new("/bin/sh").args(["-c", script]), Duration::from_millis(1500));
        assert_eq!(run("echo fine; echo noise >&2"), Ok("fine\n".into()));
        let long = run("head -c 300000 /dev/zero | tr '\\0' x").unwrap();
        assert_eq!(long.len(), 300_000, "more than a pipe holds");
        assert_eq!(run("echo no >&2; exit 1"), Err("no\n".into()));
        assert_eq!(run("echo wait >&2; exec sleep 30"), Err("wait\n".into()));
    }
}
