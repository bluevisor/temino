//! Runs a helper program that must not hold the feed up.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const GIVE_UP: Duration = Duration::from_secs(45);

/// What it printed, or None if it could not start, failed or took too long. Only
/// for output of a few KB: a pipe holds that, so waiting before reading is safe.
pub fn output(cmd: &mut Command) -> Option<String> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let t0 = Instant::now();
    // Most answer in a few ms; look less often at one that doesn't.
    let mut wait = Duration::from_millis(3);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if t0.elapsed() < GIVE_UP => {
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_millis(200));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = crate::limits::read(child.stdout.take()?, crate::limits::ERROR_TEXT).ok()?;
    Some(String::from_utf8_lossy(&out).into_owned())
}
