//! What a pane does on its own between events: the shell's phase timers,
//! the AI answer arriving, a queued command going out, the recap going
//! away, the deferred reflow, the bell's flash, the scroll easing. Each
//! says in one place both when the loop must wake for it and what it does
//! on a tick, so one can't be done in `tick` without waking the loop for
//! it (or woken for and never done).

use super::*;

/// The pane's own work, in the order `tick` does it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Wake {
    /// The shell's phase timer (held prompt output, a PS2 wait).
    Shell,
    /// The AI request's answer, polled for while one is out.
    Answer,
    /// A queued command, once the prompt has settled.
    Queued,
    /// The recap: its summary arriving, and it going away.
    Recap,
    /// Finished blocks re-wrapped after a resize.
    Reflow,
    /// The bell's flash ending.
    Bell,
    /// The scroll easing toward where it's going.
    Scroll,
}

impl Wake {
    /// The kind after this one. Every kind is in the chain from the first,
    /// and a new one doesn't compile until it's given a place.
    fn next(self) -> Option<Wake> {
        match self {
            Wake::Shell => Some(Wake::Answer),
            Wake::Answer => Some(Wake::Queued),
            Wake::Queued => Some(Wake::Recap),
            Wake::Recap => Some(Wake::Reflow),
            Wake::Reflow => Some(Wake::Bell),
            Wake::Bell => Some(Wake::Scroll),
            Wake::Scroll => None,
        }
    }

    /// Every kind, in the order `tick` does them.
    pub(super) fn all() -> impl Iterator<Item = Wake> {
        std::iter::successors(Some(Wake::Shell), |wake| wake.next())
    }
}

impl Pane {
    /// Does whatever has come due; true when the pane needs a new frame.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut dirty = false;
        for wake in Wake::all() {
            dirty |= self.advance(wake, now);
        }
        dirty
    }

    /// The soonest the loop must wake for this pane, if ever.
    pub fn next_wakeup(&self) -> Option<Instant> {
        let now = Instant::now();
        Wake::all().filter_map(|wake| self.wake_at(wake, now)).min()
    }

    /// When the loop must wake for `wake`, if it's running. Those that
    /// poll (the answer, the recap's summary, the scroll) ask for a wakeup
    /// a little after `now`, and look again on every tick.
    pub(super) fn wake_at(&self, wake: Wake, now: Instant) -> Option<Instant> {
        match wake {
            Wake::Shell => self.session.deadline(),
            Wake::Answer => self.asking.is_some().then(|| now + Duration::from_millis(100)),
            Wake::Queued => self.queued.settles_at(),
            Wake::Recap => {
                let recap = self.recap.as_ref()?;
                // Going away, or waiting on its summary.
                let until = recap.until();
                match recap.summary_at {
                    None => until.map(|until| (now + Duration::from_millis(250)).min(until)),
                    Some(_) => until,
                }
            }
            Wake::Reflow => self.reflow_at,
            Wake::Bell => self.bell.map(|at| at + Duration::from_millis(200)),
            Wake::Scroll => {
                ((self.view.scroll - self.view.scroll_target).abs() > 0.0).then(|| now + Duration::from_millis(16))
            }
        }
    }

    /// What `wake` does on a tick; true when the frame changed.
    fn advance(&mut self, wake: Wake, now: Instant) -> bool {
        match wake {
            Wake::Shell => self.session.tick(now),
            Wake::Answer => self.take_answer(),
            Wake::Queued => self.release_queued(now),
            Wake::Recap => {
                let Some(recap) = &mut self.recap else { return false };
                let mut dirty = false;
                if recap.summary_at.is_none() && recap.summary().is_some() {
                    recap.summary_at = Some(now);
                    dirty = true;
                }
                if recap.until().is_some_and(|until| now >= until) {
                    self.recap = None;
                    dirty = true;
                }
                dirty
            }
            Wake::Reflow => {
                if !self.reflow_at.is_some_and(|at| now >= at) {
                    return false;
                }
                self.reflow_at = None;
                self.session.reflow();
                true
            }
            Wake::Bell => {
                if !self.bell.is_some_and(|at| now.duration_since(at) > Duration::from_millis(180)) {
                    return false;
                }
                self.bell = None;
                true
            }
            Wake::Scroll => {
                if (self.view.scroll - self.view.scroll_target).abs() > 0.5 {
                    self.view.scroll += (self.view.scroll_target - self.view.scroll) * 0.35;
                    true
                } else if self.view.scroll != self.view.scroll_target {
                    self.view.scroll = self.view.scroll_target;
                    true
                } else {
                    false
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_is_in_the_chain_once() {
        let all: Vec<Wake> = Wake::all().collect();
        assert_eq!(all.len(), 7);
        for (index, wake) in all.iter().enumerate() {
            assert!(!all[..index].contains(wake), "{wake:?} twice");
        }
    }
}
