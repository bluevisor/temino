//! What a pane knows of the coding agent running in it: the clues it
//! gathers (the program's title, notifications, progress, the agent's
//! hooks, what's typed to it) and the state read from them. None of it
//! touches the shell, so tests drive it with made-up clues and clocks.

use std::time::{Duration, Instant};

use crate::agent::{self, AgentState};

use super::{AGENT_ASKED, AGENT_ECHO, AGENT_MIN_TURN, AGENT_QUIET, AGENT_SCAN};

/// The command running in the pane, as `AgentTrack::read` needs it.
#[derive(Clone, Copy)]
pub(super) struct Running {
    /// Its block's id.
    pub block: u64,
    /// The agent its command line names, if it names one.
    pub program: Option<&'static str>,
}

/// What the pane saw this frame, beyond the clues already gathered.
#[derive(Clone, Copy, Default)]
pub(super) struct Seen {
    pub running: Option<Running>,
    /// When you last typed in the pane, and last pressed Enter.
    pub input: Option<Instant>,
    pub submitted: Option<Instant>,
    /// When the program last printed.
    pub output: Option<Instant>,
    /// Claude Code's own record says it's mid-turn.
    pub busy: bool,
}

#[derive(Default)]
pub(super) struct AgentTrack {
    /// What the running program last titled itself, whether it asked for
    /// you (a notification or bell) and when, and whether it reports
    /// progress: the clues to an agent's state.
    pub title: String,
    pub notified_at: Option<Instant>,
    pub progress: bool,
    /// What the agent's own hooks last said (`temino hook`), and when
    /// Escape or Control+C last went to the running program.
    pub hooked: Option<agent::Hooked>,
    pub interrupted_at: Option<Instant>,
    /// The agent's state as last read.
    pub was: Option<AgentState>,
    /// The block an agent was last seen running in: it stays an agent
    /// whatever it titles itself next.
    pub block: Option<u64>,
    /// Which agent that is, once known: Claude Code run under an alias is
    /// only named by its resting `✳` title, which its spinner replaces
    /// while it works.
    pub program: Option<&'static str>,
    /// How Claude Code said it pays, in the banner it starts with.
    pub banner: Option<agent::billing::Billing>,
    /// The bottom of its screen as last read, and when.
    screen: Option<(Instant, Option<AgentState>)>,
    /// It finished a turn you haven't seen.
    pub unseen: bool,
    /// What's been typed to the agent since the last Enter, and the last
    /// line sent: its prompt, for agents with no records we can read.
    typed: String,
    pub typed_prompt: Option<String>,
    /// When the agent's current turn began, and how long the last one took.
    pub turn: Option<Instant>,
    pub last_turn: Option<Duration>,
}

impl AgentTrack {
    /// The running program is gone: what it said of itself goes with it.
    pub fn forget_program(&mut self) {
        self.title.clear();
        self.notified_at = None;
        self.progress = false;
    }

    /// What the coding agent running here is doing, if one is. `screen`
    /// reads the bottom of its screen, only when that's due.
    pub fn read(
        &mut self,
        seen: Seen,
        now: Instant,
        screen: impl FnOnce() -> Option<AgentState>,
    ) -> Option<AgentState> {
        let running = seen.running;
        // What hooks said about an earlier program is no news of this one.
        if self.hooked.as_ref().is_some_and(|hooked| running.is_none_or(|run| run.block != hooked.block)) {
            self.hooked = None;
        }
        let is_agent = running.is_some_and(|run| {
            self.block == Some(run.block)
                || self.hooked.is_some()
                || run.program.is_some()
                || agent::is_agent_title(&self.title)
        });
        let block = running.filter(|_| is_agent).map(|run| run.block);
        if block != self.block {
            self.program = None;
            self.banner = None;
        }
        self.block = block;
        if !is_agent {
            self.was = None;
            self.unseen = false;
            self.screen = None;
            self.typed.clear();
            self.typed_prompt = None;
            self.turn = None;
            self.last_turn = None;
            return None;
        }
        if self.program.is_none() {
            self.program = running
                .and_then(|run| run.program)
                .or_else(|| agent::title_program(&self.title))
                .or(self.hooked.as_ref().and_then(|hooked| hooked.program));
        }
        if self.screen.is_none_or(|(at, _)| now.duration_since(at) >= AGENT_SCAN) {
            self.screen = Some((now, screen()));
        }
        let screen = self.screen.and_then(|(_, state)| state);
        let title = agent::title_state(&self.title);
        let Seen { input, submitted, output, busy, .. } = seen;
        let notified = self.notified_at.is_some_and(|at| input.is_none_or(|input| at > input));
        // Output that isn't just the echo of your typing. On its own it only
        // keeps a turn going or starts one you just asked for (with Enter):
        // an agent at rest repaints too (status line, a resize, your typing,
        // a scroll or click in it), and that isn't a turn to pop green for.
        let in_turn = matches!(self.was, Some(AgentState::Running | AgentState::Waiting));
        let asked = submitted.is_some_and(|at| now.duration_since(at) < AGENT_ASKED);
        let printing = (in_turn || asked)
            && output.is_some_and(|at| {
                now.duration_since(at) < AGENT_QUIET && input.is_none_or(|input| at.duration_since(input) > AGENT_ECHO)
            });
        let guess = if notified
            || title == Some(AgentState::Waiting)
            || (screen == Some(AgentState::Waiting) && title != Some(AgentState::Running))
        {
            AgentState::Waiting
        } else if title == Some(AgentState::Running)
            || self.progress
            || screen == Some(AgentState::Running)
            || printing
            || busy
        {
            AgentState::Running
        } else {
            AgentState::Idle
        };
        // The agent's own word, when its hooks report to us, over the guess.
        let clues = agent::Clues {
            title,
            screen_waiting: screen == Some(AgentState::Waiting),
            busy,
            input,
            submitted,
            interrupted: self.interrupted_at,
            notified: self.notified_at,
        };
        let hooked =
            self.hooked.as_ref().and_then(|hooked| Some((hooked.said, agent::hooked_state(hooked, clues, now)?)));
        let state = hooked.map_or(guess, |(_, state)| state);
        // Stopped by you: you saw it end.
        if hooked.is_some_and(|(said, state)| said == agent::Said::Stopped && state == AgentState::Idle) {
            self.unseen = false;
            self.was = Some(AgentState::Idle);
        }
        match state {
            AgentState::Idle
                if self.was == Some(AgentState::Running)
                    && self.turn.is_some_and(|start| now.duration_since(start) >= AGENT_MIN_TURN) =>
            {
                self.unseen = true
            }
            AgentState::Idle => {}
            _ => self.unseen = false,
        }
        if input.is_some_and(|input| now.duration_since(input) < AGENT_ECHO) {
            self.unseen = false;
        }
        // A turn runs from when it starts working until it's back at rest;
        // stopping to ask you something is part of it.
        if state == AgentState::Idle {
            if let Some(start) = self.turn.take() {
                self.last_turn = Some(now.duration_since(start));
            }
        } else if self.turn.is_none() {
            self.turn = Some(now);
        }
        self.was = Some(state);
        Some(if state == AgentState::Idle && self.unseen { AgentState::Done } else { state })
    }

    /// Follows what's typed to an agent, to know its prompt when it keeps
    /// no records we read. Answers to its questions aren't prompts.
    pub fn typing(&mut self, text: &str, now: Instant) {
        // Escape alone (not the start of an arrow key's sequence) or
        // Control+C: you stopped the agent, maybe with no hook to say so.
        if text == "\u{1b}" || text.contains('\u{3}') {
            self.interrupted_at = Some(now);
        }
        if self.block.is_none() || self.was == Some(AgentState::Waiting) {
            self.typed.clear();
            return;
        }
        for c in text.chars() {
            match c {
                '\r' => {
                    let line = agent::one_line(&self.typed);
                    if !line.is_empty() {
                        self.typed_prompt = Some(line);
                    }
                    self.typed.clear();
                }
                '\u{7f}' | '\u{8}' => {
                    crate::editor::pop_grapheme(&mut self.typed);
                }
                // Control+C or Control+U: the line is gone.
                '\u{3}' | '\u{15}' => self.typed.clear(),
                // Arrows and the like: we can't follow the line any more.
                '\u{1b}' => return,
                c if c.is_control() => {}
                c => self.typed.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: Running = Running { block: 1, program: Some("claude") };

    fn seen(running: Option<Running>) -> Seen {
        Seen { running, ..Seen::default() }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_plain_command_is_no_agent() {
        let mut track = AgentTrack::default();
        let run = Running { block: 1, program: None };
        assert_eq!(track.read(seen(Some(run)), Instant::now(), || None), None);
        assert_eq!(track.block, None);
    }

    #[test]
    fn its_title_makes_a_command_an_agent_and_keeps_it_one() {
        let mut track = AgentTrack::default();
        let run = Running { block: 1, program: None };
        let t0 = Instant::now();
        track.title = "✳ Claude Code".into();
        assert_eq!(track.read(seen(Some(run)), t0, || None), Some(AgentState::Idle));
        assert_eq!(track.program, Some("claude"));
        // Its spinner replaces the title: still the same agent.
        track.title = "⠂ Fixing the build".into();
        assert!(track.read(seen(Some(run)), t0 + ms(10), || None).is_some());
        assert_eq!(track.program, Some("claude"));
    }

    #[test]
    fn a_long_turn_ends_done_until_you_type() {
        let mut track = AgentTrack::default();
        let t0 = Instant::now();
        track.progress = true;
        assert_eq!(track.read(seen(Some(CLAUDE)), t0, || None), Some(AgentState::Running));
        track.progress = false;
        let end = t0 + AGENT_MIN_TURN + ms(1);
        assert_eq!(track.read(seen(Some(CLAUDE)), end, || None), Some(AgentState::Done));
        assert_eq!(track.last_turn, Some(end - t0));
        assert_eq!(track.read(seen(Some(CLAUDE)), end + ms(10), || None), Some(AgentState::Done));
        let typed = Seen { input: Some(end + ms(20)), ..seen(Some(CLAUDE)) };
        assert_eq!(track.read(typed, end + ms(30), || None), Some(AgentState::Idle));
    }

    #[test]
    fn a_short_turn_is_not_news() {
        let mut track = AgentTrack::default();
        let t0 = Instant::now();
        track.progress = true;
        track.read(seen(Some(CLAUDE)), t0, || None);
        track.progress = false;
        assert_eq!(track.read(seen(Some(CLAUDE)), t0 + ms(500), || None), Some(AgentState::Idle));
    }

    #[test]
    fn a_notification_since_you_typed_is_waiting() {
        let mut track = AgentTrack::default();
        let t0 = Instant::now();
        track.notified_at = Some(t0 + ms(5));
        let before = Seen { input: Some(t0), ..seen(Some(CLAUDE)) };
        assert_eq!(track.read(before, t0 + ms(10), || None), Some(AgentState::Waiting));
        // Answered: typing after it puts the notification behind you.
        let after = Seen { input: Some(t0 + ms(20)), ..seen(Some(CLAUDE)) };
        assert_eq!(track.read(after, t0 + ms(30), || None), Some(AgentState::Idle));
    }

    #[test]
    fn the_screen_is_read_only_when_due() {
        let mut track = AgentTrack::default();
        let t0 = Instant::now();
        let mut reads = 0;
        for at in [t0, t0 + ms(10), t0 + AGENT_SCAN] {
            track.read(seen(Some(CLAUDE)), at, || {
                reads += 1;
                Some(AgentState::Waiting)
            });
        }
        assert_eq!(reads, 2);
        assert_eq!(track.was, Some(AgentState::Waiting));
    }

    #[test]
    fn echoed_typing_starts_no_turn() {
        let mut track = AgentTrack::default();
        let t0 = Instant::now();
        let echo = Seen { input: Some(t0), output: Some(t0 + ms(50)), ..seen(Some(CLAUDE)) };
        assert_eq!(track.read(echo, t0 + ms(60), || None), Some(AgentState::Idle));
        // Asked with Enter, then printing well after the keystroke: a turn.
        let asked = Seen {
            input: Some(t0),
            submitted: Some(t0),
            output: Some(t0 + AGENT_ECHO + ms(100)),
            ..seen(Some(CLAUDE))
        };
        assert_eq!(track.read(asked, t0 + AGENT_ECHO + ms(150), || None), Some(AgentState::Running));
    }

    #[test]
    fn a_hook_about_an_earlier_program_is_dropped() {
        let mut track = AgentTrack::default();
        let now = Instant::now();
        track.hooked = Some(agent::Hooked {
            said: agent::Said::Waiting,
            at: now,
            block: 7,
            message: None,
            asks: false,
            program: None,
        });
        track.read(seen(Some(CLAUDE)), now, || None);
        assert!(track.hooked.is_none());
    }

    #[test]
    fn the_program_ending_forgets_the_agent() {
        let mut track = AgentTrack::default();
        let t0 = Instant::now();
        track.typing("fix it\r", t0);
        assert_eq!(track.typed_prompt, None, "nothing to type to yet");
        track.read(seen(Some(CLAUDE)), t0, || None);
        track.typing("fix the build\r", t0);
        assert_eq!(track.typed_prompt.as_deref(), Some("fix the build"));
        assert_eq!(track.read(seen(None), t0 + ms(10), || None), None);
        assert_eq!((track.block, track.typed_prompt.as_deref(), track.was), (None, None, None));
    }

    #[test]
    fn typing_follows_the_line_until_it_cannot() {
        let mut track = AgentTrack::default();
        let t0 = Instant::now();
        track.read(seen(Some(CLAUDE)), t0, || None);
        track.typing("fix thx\u{7f}e build\r", t0);
        assert_eq!(track.typed_prompt.as_deref(), Some("fix the build"));
        track.typing("gone\u{15}kept\r", t0);
        assert_eq!(track.typed_prompt.as_deref(), Some("kept"));
        track.typing("\u{3}", t0);
        assert_eq!(track.interrupted_at, Some(t0));
    }
}
