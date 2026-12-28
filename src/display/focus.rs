//! Which session's pane you are in, in any terminal app. Claude Code asks its
//! terminal to report focus, and Temino, Warp and Terminal answer by "typing" a
//! short code into the pane that gains it and the one that loses it. So the last
//! time something was read from a pane's tty tells where the focus or the
//! keyboard went last. Only that time is looked at, never what was typed.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Leaving one pane and entering the next happen together, in either order.
const TOGETHER: i64 = 250;
/// Newer than this, the other half of a switch may still be on its way.
const SETTLE: i64 = 60;

#[derive(Default)]
pub struct Focus {
    current: Option<i64>,
    /// The newest time that was already acted on.
    seen: i64,
}

impl Focus {
    /// `panes` is a process and when its tty was last read, in ms.
    pub fn update(&mut self, panes: &[(i64, i64)], now: i64) -> Option<i64> {
        if self.current.is_some_and(|c| panes.iter().all(|p| p.0 != c)) {
            (self.current, self.seen) = (None, 0);
        }
        let newest = panes.iter().max_by_key(|p| p.1)?;
        if newest.1 > self.seen && (now - newest.1 >= SETTLE || self.current.is_none()) {
            // Both halves of a switch: it went to the one that did not have it.
            let to = panes
                .iter()
                .filter(|p| newest.1 - p.1 <= TOGETHER && Some(p.0) != self.current && p.1 > self.seen)
                .max_by_key(|p| p.1)
                .unwrap_or(newest);
            (self.current, self.seen) = (Some(to.0), newest.1);
        }
        self.current
    }
}

/// The terminal device a process runs in.
pub fn tty(pid: i64) -> Option<PathBuf> {
    let mut ps = std::process::Command::new("/bin/ps");
    let name = super::run::output(ps.args(["-o", "tty=", "-p", &pid.to_string()]))?;
    let name = name.trim();
    name.starts_with("tty").then(|| Path::new("/dev").join(name))
}

pub fn last_read(tty: &Path) -> Option<i64> {
    let m = std::fs::metadata(tty).ok()?;
    Some(m.atime() * 1000 + m.atime_nsec() / 1_000_000)
}

#[cfg(test)]
mod tests {
    use super::Focus;

    #[test]
    fn follows_a_switch_whichever_half_comes_last() {
        let mut f = Focus::default();
        assert_eq!(f.update(&[(1, 1000), (2, 500)], 2000), Some(1));
        // 1 hears that it lost the focus just after 2 hears that it got it.
        assert_eq!(f.update(&[(1, 3001), (2, 3000)], 4000), Some(2));
        assert_eq!(f.update(&[(1, 3001), (2, 3000)], 5000), Some(2));
        // The other way round, and back.
        assert_eq!(f.update(&[(1, 6001), (2, 6000)], 7000), Some(1));
        // Typing on, then going to another app and back, changes nothing.
        assert_eq!(f.update(&[(1, 9000), (2, 6000)], 9500), Some(1));
        // Half a switch: wait for the rest.
        assert_eq!(f.update(&[(1, 9000), (2, 9990)], 10_000), Some(1));
        assert_eq!(f.update(&[(1, 9992), (2, 9990)], 10_100), Some(2));
        // Its pane was closed.
        assert_eq!(f.update(&[(1, 9992)], 11_000), Some(1));
        assert_eq!(f.update(&[], 12_000), None);
    }
}
