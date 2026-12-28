use super::*;

const PHASES: [Phase; 7] =
    [Phase::Boot, Phase::Prompt, Phase::Ready, Phase::Submitted, Phase::Continuation, Phase::Running, Phase::Exited];

const CUES: [Cue; 9] = [
    Cue::Started,
    Cue::PromptStart,
    Cue::PromptEnd,
    Cue::Submit,
    Cue::Continuation,
    Cue::OutputStart,
    Cue::Done,
    Cue::Due,
    Cue::Exited,
];

/// Where each phase and cue sits in the lists above. The matches don't
/// compile until a new phase or cue is given a place, so the lists (and
/// the table below) can't quietly leave one out.
fn phase_index(phase: Phase) -> usize {
    match phase {
        Phase::Boot => 0,
        Phase::Prompt => 1,
        Phase::Ready => 2,
        Phase::Submitted => 3,
        Phase::Continuation => 4,
        Phase::Running => 5,
        Phase::Exited => 6,
    }
}

fn cue_index(cue: Cue) -> usize {
    match cue {
        Cue::Started => 0,
        Cue::PromptStart => 1,
        Cue::PromptEnd => 2,
        Cue::Submit => 3,
        Cue::Continuation => 4,
        Cue::OutputStart => 5,
        Cue::Done => 6,
        Cue::Due => 7,
        Cue::Exited => 8,
    }
}

#[test]
fn the_lists_hold_every_phase_and_cue_once() {
    for (index, phase) in PHASES.into_iter().enumerate() {
        assert_eq!(phase_index(phase), index, "{phase:?}");
    }
    for (index, cue) in CUES.into_iter().enumerate() {
        assert_eq!(cue_index(cue), index, "{cue:?}");
    }
}

/// Every phase and every cue, and where the shell goes.
#[test]
fn every_phase_and_cue_go_where_the_table_says() {
    use Phase::{Boot, Exited, Prompt, Ready, Running, Submitted};
    const S: Step = Step::Stay;
    let to = Step::To;
    let ps2 = Phase::Continuation;
    #[rustfmt::skip]
    let table: [(Phase, [Step; 9]); 7] = [
        //            Started   PromptStart PromptEnd  Submit         Continuation   OutputStart  Done        Due        Exited
        (Boot,      [to(Boot), to(Prompt), to(Ready), to(Submitted), S,             to(Running), to(Prompt), S,         to(Exited)]),
        (Prompt,    [to(Boot), to(Prompt), to(Ready), to(Submitted), S,             to(Running), to(Prompt), S,         to(Exited)]),
        (Ready,     [to(Boot), S,          S,         to(Submitted), S,             to(Running), to(Prompt), to(Ready), to(Exited)]),
        (Submitted, [to(Boot), to(Prompt), S,         to(Submitted), to(Submitted), to(Running), to(Prompt), to(ps2),   to(Exited)]),
        (ps2,       [to(Boot), to(Prompt), S,         to(Submitted), S,             to(Running), to(Prompt), S,         to(Exited)]),
        (Running,   [to(Boot), to(Prompt), to(Ready), to(Submitted), S,             S,           to(Prompt), S,         to(Exited)]),
        (Exited,    [to(Boot), S,          S,         S,             S,             S,           S,          S,         S]),
    ];
    for (index, (phase, row)) in table.into_iter().enumerate() {
        assert_eq!(phase_index(phase), index, "the table's rows are in PHASES order");
        for (cue, want) in CUES.into_iter().zip(row) {
            assert_eq!(phase.after(cue), want, "{phase:?} + {cue:?}");
        }
    }
}

/// A session in `phase`, its timer (in the phases that have one) long
/// overdue.
fn in_phase(phase: Phase) -> Session {
    let mut session = Session::new(GridSize { columns: 40, lines: 10 });
    let past = Instant::now().checked_sub(Duration::from_secs(10)).unwrap_or_else(Instant::now);
    session.state = match phase {
        Phase::Ready => State::Ready { held: Some((past, b"job done\r\n".to_vec())), ask_at: None },
        Phase::Submitted => State::Submitted { ps2_at: Some(past) },
        other => State::enter(other, Cue::Started, past, 3),
    };
    session
}

/// Leaving a phase lets go of its timer: what's left is the new phase's
/// own, started fresh, or none. Staying keeps it as it was.
#[test]
fn leaving_a_phase_drops_its_timer() {
    for phase in PHASES {
        for cue in CUES {
            let mut session = in_phase(phase);
            let before = session.deadline();
            let at = Instant::now();
            let step = phase.after(cue);
            assert_eq!(session.apply_with(cue, Some(0), &mut Vec::new()), step != Step::Stay);
            match step {
                Step::Stay => {
                    assert_eq!(session.phase(), phase, "{phase:?} + {cue:?}");
                    assert_eq!(session.deadline(), before, "{phase:?} + {cue:?}");
                }
                Step::To(to) => {
                    assert_eq!(session.phase(), to, "{phase:?} + {cue:?}");
                    assert!(session.deadline().is_none_or(|due| due >= at), "{phase:?} + {cue:?} kept an old timer");
                }
            }
        }
    }
}

/// Whatever phase the loop wakes in, a timer that came due is dealt with:
/// none is left in the past for the loop to spin on.
#[test]
fn no_phase_leaves_a_timer_in_the_past() {
    for phase in PHASES {
        let mut session = in_phase(phase);
        let now = Instant::now();
        session.tick(now);
        assert!(session.deadline().is_none_or(|due| due > now), "{phase:?}");
    }
}

/// Output held at the prompt is never lost on the way out of it: the
/// command that starts takes it as its echo, anything else shows it as a
/// block of its own.
#[test]
fn output_held_at_the_prompt_outlives_the_prompt() {
    for cue in CUES {
        let mut session = in_phase(Phase::Ready);
        if !session.apply_with(cue, Some(0), &mut Vec::new()) {
            continue;
        }
        let shown = session.blocks.iter().any(|block| match cue {
            Cue::OutputStart => block.kind == BlockKind::Command && block.command == "job done",
            _ => block.kind == BlockKind::Background,
        });
        assert!(shown, "{cue:?} lost the held output");
    }
}

#[test]
fn a_ps2_prompt_left_unanswered_gives_the_editor_back() {
    let theme = Theme::dark();
    let mut session = Session::new(GridSize { columns: 40, lines: 10 });
    session.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07", &theme);
    session.submit("for x in 1 2");
    session.feed(b"> \x1b]6973;cont\x07", &theme);
    assert_eq!(session.phase(), Phase::Submitted);
    let due = session.deadline().expect("the wait on the PS2 prompt");
    assert!(!session.tick(due - Duration::from_millis(1)));
    assert!(session.tick(due));
    assert_eq!(session.phase(), Phase::Continuation);
    assert_eq!(session.deadline(), None);
    // The rest of the line joins the same block, which then runs.
    session.submit("do echo $x; done");
    session.feed(b"\x1b]133;C\x071\r\n2\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07", &theme);
    let block = session.blocks.last().unwrap();
    assert_eq!((block.command.as_str(), block.exit), ("for x in 1 2\ndo echo $x; done", Some(0)));
    assert_eq!(session.phase(), Phase::Ready);
}

#[test]
fn a_line_typed_ahead_is_named_after_its_echo() {
    let theme = Theme::dark();
    let mut session = Session::new(GridSize { columns: 40, lines: 10 });
    session.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07", &theme);
    session.feed(b"make test\r\n\x1b]133;C\x07ok\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07", &theme);
    let block = session.blocks.last().unwrap();
    assert_eq!((block.kind, block.command.as_str(), block.exit), (BlockKind::Command, "make test", Some(0)));
    assert_eq!(session.deadline(), None);
}

/// The pty's last bytes can come after the shell's exit: their marks
/// don't bring back a prompt, or start a command, for a shell that's gone.
#[test]
fn marks_after_the_shell_exited_change_nothing() {
    let theme = Theme::dark();
    let mut session = Session::new(GridSize { columns: 40, lines: 10 });
    session.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07", &theme);
    session.shell_exited(7);
    session.feed(b"\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07\x1b]133;C\x07", &theme);
    assert_eq!((session.phase(), session.exit_code()), (Phase::Exited, Some(7)));
    assert!(session.blocks.iter().all(|block| !block.running()));
    assert!(!session.editor_active());
    // Nor does a line sent to it make a block that never ends.
    session.submit("ls");
    assert!(session.blocks.is_empty());
}

/// Background output printed at the prompt just before the shell exits
/// is shown, not dropped with the prompt.
#[test]
fn output_at_the_prompt_survives_the_shell_exiting() {
    let theme = Theme::dark();
    let mut session = Session::new(GridSize { columns: 40, lines: 10 });
    session.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07", &theme);
    session.feed(b"[1]+ Done  sleep 1\r\n", &theme);
    session.shell_exited(0);
    let block = session.blocks.last().expect("the output, in a block");
    assert_eq!(block.kind, BlockKind::Background);
    assert_eq!(session.deadline(), None);
}
