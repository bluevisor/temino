//! Keys typed ahead: while a command runs they go to it, and what it
//! doesn't read is left for the shell, whose own line editor picks it up
//! at the next prompt, out of sight. Left there, it would sit in front of
//! the next line the editor sends ("c" + "claude-max"). So at a prompt that
//! follows typing the shell is asked, with a key its integration binds, to
//! report that line and empty it, and the editor gets the text.

use super::*;

/// F20, bound by the shell integrations to `__temino_typed`.
const ASK: &[u8] = b"\x1b[34~";

/// What was written since the shell last had an empty line of its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Ahead {
    Nothing,
    Keys,
    /// With an Enter among them: the shell may be about to run a line.
    Line,
}

impl Ahead {
    pub(super) fn and(self, bytes: &[u8]) -> Ahead {
        if self == Ahead::Line || bytes.contains(&b'\r') || bytes.contains(&b'\n') {
            Ahead::Line
        } else if bytes.is_empty() {
            self
        } else {
            Ahead::Keys
        }
    }
}

impl Session {
    /// The editor is back: asks for what was typed ahead. After an Enter
    /// the prompt gets a moment first: a whole line typed ahead starts
    /// running, and the question would go to that command instead.
    pub(super) fn collect_typed(&mut self, now: Instant) {
        match (self.ahead.get(), &mut self.state) {
            (Ahead::Nothing, _) => {}
            (Ahead::Line, State::Ready { ask_at, .. }) => *ask_at = Some(now + phase::IDLE_OUTPUT_DELAY),
            _ => self.ask_typed(),
        }
    }

    fn ask_typed(&mut self) {
        self.reply(ASK);
        self.ahead.set(Ahead::Nothing);
        self.asked = true;
    }

    /// The moment after an Enter is over; true when it was. Output held so
    /// far may be the keys' echo, so it waits for the answer.
    pub(super) fn ask_when_due(&mut self, now: Instant) -> bool {
        let State::Ready { held, ask_at } = &mut self.state else { return false };
        if ask_at.is_none_or(|at| now < at) {
            return false;
        }
        *ask_at = None;
        if let Some((since, _)) = held {
            *since = now;
        }
        self.ask_typed();
        true
    }

    /// A line is about to be sent: only what the editor showed may run, so
    /// anything the shell still holds goes, and an answer on its way is late.
    pub(super) fn drop_typed(&mut self) {
        if self.ahead.get() != Ahead::Nothing {
            self.reply(ASK);
        }
        self.asked = false;
    }

    /// The shell's answer. Only one that was asked for counts: a program
    /// can print the same sequence.
    pub(super) fn take_typed(&mut self, line: &str, notices: &mut Vec<Notice>) {
        if !std::mem::take(&mut self.asked) || !self.editor_active() {
            return;
        }
        let line: String = line.chars().filter(|c| !c.is_control()).collect();
        if line.is_empty() {
            return;
        }
        // Its echo at the prompt isn't background output.
        if let State::Ready { held, .. } = &mut self.state {
            let echo = held.as_ref().is_some_and(|(_, bytes)| {
                let shown: Vec<String> = visible_lines(bytes).into_iter().filter(|l| !l.trim().is_empty()).collect();
                matches!(&shown[..], [only] if only.trim_start().starts_with(line.trim()))
            });
            if echo {
                *held = None;
            }
        }
        notices.push(Notice::Typed(line));
    }
}

#[cfg(test)]
mod tests;
