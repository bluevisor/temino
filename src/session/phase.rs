//! The shell's phase as a state machine. `Phase::after` says, for every
//! phase and every cue, where the shell goes; nothing else changes the
//! phase. What only matters in one phase (output held at the idle prompt,
//! the wait on a PS2 prompt, the exit status) is carried in that phase's
//! `State`, so leaving the phase drops it: a timer from a phase the shell
//! has moved on from can't wake the loop or fire.

use super::*;

/// Output that shows up while the prompt is idle waits this long for a
/// command start (typed-ahead input echoes) before it becomes a
/// background-output block.
pub(super) const IDLE_OUTPUT_DELAY: Duration = Duration::from_millis(150);
/// How long a PS2 continuation prompt must sit unanswered before the
/// editor comes back for the rest of the command.
pub(super) const CONTINUATION_DELAY: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// The shell is starting; no prompt yet.
    Boot,
    /// Between the end of a command and the prompt.
    Prompt,
    /// At the prompt: the editor owns the keyboard.
    Ready,
    /// A command was sent and its output hasn't started.
    Submitted,
    /// The shell asked for more input (PS2); the editor is back.
    Continuation,
    /// A command is running: keys go to the program.
    Running,
    /// The shell exited.
    Exited,
}

/// What moves the shell from one phase to another.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Cue {
    /// The shell process started.
    Started,
    /// OSC 133;A: a prompt starts.
    PromptStart,
    /// OSC 133;B: the prompt ends; the line is the editor's.
    PromptEnd,
    /// The editor sent a line.
    Submit,
    /// The shell's PS2 mark: it wants more of the line.
    Continuation,
    /// OSC 133;C: the command's output starts.
    OutputStart,
    /// OSC 133;D: the command finished.
    Done,
    /// The phase's own timer came due (`State::due`).
    Due,
    /// The shell process is gone.
    Exited,
}

/// Where a cue takes the shell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Step {
    /// Nothing changes: the phase, and what it carries, stay as they are.
    Stay,
    /// Into this phase, fresh: even into the same one again, what the old
    /// one carried is let go (`Session::apply`) and its timer starts over.
    To(Phase),
}

impl Phase {
    /// Where `cue` takes the shell from this phase. Every pair is
    /// spelled out (no `_`), so a new phase or cue doesn't compile until
    /// each case has been decided.
    pub(super) fn after(self, cue: Cue) -> Step {
        use Cue as E;
        use Phase as P;
        use Step::{Stay, To};
        match (self, cue) {
            // A new shell starts at the beginning, whatever came before.
            (P::Boot | P::Prompt | P::Ready | P::Submitted | P::Continuation | P::Running | P::Exited, E::Started) => {
                To(P::Boot)
            }
            // A shell that's gone stays gone: its last bytes can arrive
            // after it exited, and their marks mustn't bring a prompt
            // back for a shell nobody is listening to.
            (
                P::Exited,
                E::PromptStart
                | E::PromptEnd
                | E::Submit
                | E::Continuation
                | E::OutputStart
                | E::Done
                | E::Due
                | E::Exited,
            ) => Stay,
            (P::Boot | P::Prompt | P::Ready | P::Submitted | P::Continuation | P::Running, E::Exited) => To(P::Exited),

            // fish 4 marks a repaint's start again after the prompt's end
            // when only the command line is redrawn: at the prompt, a
            // start mark changes nothing.
            (P::Ready, E::PromptStart) => Stay,
            (P::Boot | P::Prompt | P::Submitted | P::Continuation | P::Running, E::PromptStart) => To(P::Prompt),

            // bash and zsh carry the end mark in PS1, so readline or ZLE
            // redrawing the prompt (on a resize) sends it again. A real
            // next prompt comes with a start mark first, so one now, while
            // a line is on its way, is the old prompt redrawn.
            (P::Submitted | P::Continuation, E::PromptEnd) => Stay,
            // Already at the prompt: what it holds stays held.
            (P::Ready, E::PromptEnd) => Stay,
            (P::Boot | P::Prompt | P::Running, E::PromptEnd) => To(P::Ready),

            (P::Boot | P::Prompt | P::Ready | P::Submitted | P::Continuation | P::Running, E::Submit) => {
                To(P::Submitted)
            }

            // A PS2 prompt after a line was sent starts (or restarts) the
            // wait before the editor comes back; anywhere else it's noise.
            (P::Submitted, E::Continuation) => To(P::Submitted),
            (P::Boot | P::Prompt | P::Ready | P::Continuation | P::Running, E::Continuation) => Stay,

            // fish 4 marks commands itself as well as through the
            // integration: the second mark changes nothing.
            (P::Running, E::OutputStart) => Stay,
            (P::Boot | P::Prompt | P::Ready | P::Submitted | P::Continuation, E::OutputStart) => To(P::Running),

            (P::Boot | P::Prompt | P::Ready | P::Submitted | P::Continuation | P::Running, E::Done) => To(P::Prompt),

            // Output held at the prompt long enough becomes a block of its
            // own; the prompt stays.
            (P::Ready, E::Due) => To(P::Ready),
            // A PS2 prompt left unanswered: the editor comes back.
            (P::Submitted, E::Due) => To(P::Continuation),
            // No timer runs in these, so none comes due.
            (P::Boot | P::Prompt | P::Continuation | P::Running, E::Due) => Stay,
        }
    }
}

/// A phase with what only it carries.
#[derive(Debug)]
pub(super) enum State {
    Boot,
    Prompt,
    /// Bytes seen at the idle prompt, and since when, held back until we
    /// know whether a command starts (then they were its echo) or not
    /// (background output, after `IDLE_OUTPUT_DELAY`).
    Ready {
        held: Option<(Instant, Vec<u8>)>,
        /// When to ask the shell for keys it was typed ahead, if that has
        /// to wait (see `typed`).
        ask_at: Option<Instant>,
    },
    /// When a PS2 prompt came, if one did: unanswered for
    /// `CONTINUATION_DELAY`, the editor comes back.
    Submitted {
        ps2_at: Option<Instant>,
    },
    Continuation,
    Running,
    /// How the shell ended.
    Exited {
        code: i32,
    },
}

impl State {
    /// `phase`, entered fresh by `cue`.
    pub(super) fn enter(phase: Phase, cue: Cue, now: Instant, code: i32) -> State {
        match phase {
            Phase::Boot => State::Boot,
            Phase::Prompt => State::Prompt,
            Phase::Ready => State::Ready { held: None, ask_at: None },
            Phase::Submitted => State::Submitted { ps2_at: (cue == Cue::Continuation).then_some(now) },
            Phase::Continuation => State::Continuation,
            Phase::Running => State::Running,
            Phase::Exited => State::Exited { code },
        }
    }

    pub(super) fn phase(&self) -> Phase {
        match self {
            State::Boot => Phase::Boot,
            State::Prompt => Phase::Prompt,
            State::Ready { .. } => Phase::Ready,
            State::Submitted { .. } => Phase::Submitted,
            State::Continuation => Phase::Continuation,
            State::Running => Phase::Running,
            State::Exited { .. } => Phase::Exited,
        }
    }

    /// When this phase's own timer comes due (`Cue::Due`), if one runs.
    pub(super) fn due(&self) -> Option<Instant> {
        match self {
            State::Ready { held, ask_at } => ask_at.or(held.as_ref().map(|(since, _)| *since + IDLE_OUTPUT_DELAY)),
            State::Submitted { ps2_at } => ps2_at.map(|at| at + CONTINUATION_DELAY),
            State::Boot | State::Prompt | State::Continuation | State::Running | State::Exited { .. } => None,
        }
    }
}

impl Session {
    pub fn phase(&self) -> Phase {
        self.state.phase()
    }

    /// The status the shell exited with, once it has.
    pub fn exit_code(&self) -> Option<i32> {
        match self.state {
            State::Exited { code } => Some(code),
            _ => None,
        }
    }

    /// Moves the shell along for `cue` (see `Phase::after`); true when
    /// it went somewhere. Output held at the prompt doesn't outlive the
    /// prompt: the command that starts takes it as its echo, and anything
    /// else that leaves turns it into a block of its own.
    pub(super) fn apply(&mut self, cue: Cue, notices: &mut Vec<Notice>) -> bool {
        self.apply_with(cue, None, notices)
    }

    /// `apply`, for a cue that carries a status (`Done`, `Exited`).
    pub(super) fn apply_with(&mut self, cue: Cue, code: Option<i32>, notices: &mut Vec<Notice>) -> bool {
        let from = self.phase();
        let Step::To(to) = from.after(cue) else { return false };
        let now = Instant::now();
        let old = std::mem::replace(&mut self.state, State::enter(to, cue, now, code.unwrap_or(0)));
        let held = match old {
            State::Ready { held, .. } => held.map(|(_, bytes)| bytes).unwrap_or_default(),
            _ => Vec::new(),
        };
        match cue {
            Cue::OutputStart => self.start_output(from, &held),
            _ => self.flush_held(held),
        }
        match cue {
            Cue::PromptStart => self.finish_running(None, notices),
            Cue::Done => self.finish_running(code.or(Some(0)), notices),
            Cue::Started
            | Cue::PromptEnd
            | Cue::Submit
            | Cue::Continuation
            | Cue::OutputStart
            | Cue::Due
            | Cue::Exited => {}
        }
        if from != to && matches!(to, Phase::Ready | Phase::Continuation) {
            self.collect_typed(now);
        }
        true
    }

    /// Output started, coming `from` a phase: the line sent's, or one
    /// typed ahead, which gets a block now, named after its echo.
    fn start_output(&mut self, from: Phase, echo: &[u8]) {
        if !matches!(from, Phase::Submitted | Phase::Continuation) {
            let command = last_visible_line(echo);
            self.new_block(BlockKind::Command, command);
            crate::analytics::bump(crate::analytics::Counter::BlocksCreated);
        }
        if let Some(block) = self.blocks.iter_mut().rev().find(|b| b.kind == BlockKind::Command && b.running()) {
            block.started = Instant::now();
        }
    }

    /// Output held at the prompt that no command claimed: a block of its
    /// own, if there's anything to see.
    fn flush_held(&mut self, output: Vec<u8>) {
        if last_visible_line(&output).is_empty() {
            return;
        }
        let block = self.new_block(BlockKind::Background, String::new());
        block.feed(&output);
        block.finished = Some(Instant::now());
    }

    /// Output held at the prompt becomes a block now, ahead of one about
    /// to be added after it; the prompt stays.
    pub(super) fn release_held(&mut self) {
        if let State::Ready { held, .. } = &mut self.state {
            if let Some((_, output)) = held.take() {
                self.flush_held(output);
            }
        }
    }

    /// Output at the idle prompt: held, and the wait for a command start
    /// begins with the first of it.
    pub(super) fn hold(&mut self, data: &[u8]) {
        if let State::Ready { held, .. } = &mut self.state {
            held.get_or_insert_with(|| (Instant::now(), Vec::new())).1.extend_from_slice(data);
        }
    }

    /// Time-based transitions; returns true when something changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.ask_when_due(now) {
            return false;
        }
        if self.state.due().is_some_and(|at| now >= at) {
            return self.apply(Cue::Due, &mut Vec::new());
        }
        false
    }

    /// The next instant `tick` needs to run, if any: the timer of the
    /// phase the shell is in, the only one there is.
    pub fn deadline(&self) -> Option<Instant> {
        self.state.due()
    }
}

#[cfg(test)]
mod tests;
