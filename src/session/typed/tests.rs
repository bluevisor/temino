use super::*;

const PROMPT: &[u8] = b"\x1b]133;D;0\x07\x1b]133;A\x07\x1b]133;B\x07";

/// A session whose shell is a channel, with `sleep` running in it.
fn running() -> (Session, mpsc::Receiver<Vec<u8>>) {
    let (writer, sent) = mpsc::channel();
    let mut session = Session::new(GridSize { columns: 40, lines: 10 });
    session.shell = Some(Shell { pid: 0, master: -1, writer });
    session.feed(PROMPT, &Theme::dark());
    session.submit("sleep 1");
    session.feed(b"\x1b]133;C\x07", &Theme::dark());
    sent.try_iter().for_each(drop);
    (session, sent)
}

fn sent(queue: &mpsc::Receiver<Vec<u8>>) -> Vec<u8> {
    queue.try_iter().flatten().collect()
}

fn typed(notices: Vec<Notice>) -> Vec<String> {
    notices.into_iter().filter_map(|n| if let Notice::Typed(line) = n { Some(line) } else { None }).collect()
}

#[test]
fn keys_a_command_left_unread_come_back_to_the_editor() {
    let theme = Theme::dark();
    let (mut session, queue) = running();
    session.write(b"c");
    session.feed(PROMPT, &theme);
    assert_eq!(sent(&queue), [b"c", ASK].concat());
    // fish's echo, with its grey suggestion, then the answer.
    session.feed(b"c\x1b[90mlaude-max\x1b[m\x1b[9D", &theme);
    let notices = session.feed(b"\x1b]6973;typed;c\x07\r\x1b[K", &theme);
    assert_eq!(typed(notices), ["c"]);
    session.tick(Instant::now() + Duration::from_secs(1));
    assert!(session.blocks.iter().all(|b| b.kind == BlockKind::Command), "the echo became a block");
    session.submit("claude-max");
    assert_eq!(sent(&queue), b"claude-max\r");
}

#[test]
fn a_prompt_nothing_was_typed_before_asks_nothing() {
    let (mut session, queue) = running();
    session.feed(PROMPT, &Theme::dark());
    assert_eq!(sent(&queue), b"");
    // An answer nobody asked for (a program printed it) is ignored.
    assert!(typed(session.feed(b"\x1b]6973;typed;rm -rf x\x07", &Theme::dark())).is_empty());
}

#[test]
fn keys_between_a_command_and_its_prompt_count_too() {
    let (mut session, queue) = running();
    session.feed(b"\x1b]133;D;0\x07\x1b]133;A\x07", &Theme::dark());
    session.write(b"c");
    session.feed(b"\x1b]133;B\x07", &Theme::dark());
    assert_eq!(sent(&queue), [b"c", ASK].concat());
}

#[test]
fn after_an_enter_the_question_waits_for_the_line_to_run() {
    let theme = Theme::dark();
    let (mut session, queue) = running();
    session.write(b"make\rc");
    session.feed(PROMPT, &theme);
    assert_eq!(sent(&queue), b"make\rc");
    session.feed(b"make\r\n\x1b]133;C\x07ok\r\n", &theme);
    session.feed(PROMPT, &theme);
    assert_eq!(sent(&queue), b"");
    let due = session.deadline().expect("the wait before asking");
    session.tick(due);
    assert_eq!(sent(&queue), ASK);
    assert_eq!(typed(session.feed(b"c\x1b]6973;typed;c\x07", &theme)), ["c"]);
}

#[test]
fn a_line_sent_before_the_question_runs_alone() {
    let theme = Theme::dark();
    let (mut session, queue) = running();
    session.write(b"y\rc");
    session.feed(PROMPT, &theme);
    sent(&queue);
    session.submit("ls");
    assert_eq!(sent(&queue), [ASK, b"ls\r"].concat());
    assert!(typed(session.feed(b"\x1b]6973;typed;c\x07", &theme)).is_empty());
}

/// The real shells, with their integrations. Writes the integration files
/// to the settings folder, so run it with a scratch HOME (and an empty
/// .zshrc there): HOME=... cargo test real_shells -- --ignored
#[test]
#[ignore = "starts real shells; needs a scratch HOME"]
fn real_shells_give_back_what_was_typed_ahead() {
    let shells = std::env::var("TEMINO_TEST_SHELLS").unwrap_or("/bin/bash /bin/zsh".into());
    // Keys typed ahead; what comes back; blocks at the end.
    let cases = [("c", "c", 2), ("echo 'a b'; x", "echo 'a b'; x", 2), ("echo hey\rc", "c", 3), ("é✓", "é✓", 2)];
    thread::scope(|scope| {
        for shell in shells.split(' ') {
            for (keys, back, blocks) in cases {
                scope.spawn(move || type_ahead(shell, keys, back, blocks));
            }
        }
    });
}

/// Types `keys` while a command runs in `shell`, then sends a line.
fn type_ahead(shell: &str, keys: &str, back: &str, blocks: usize) {
    // Only bash before 4 can't say what the line held.
    let reports = shell != "/bin/bash" || !cfg!(target_os = "macos");
    let theme = Theme::dark();
    let (sender, inbox) = mpsc::channel();
    let credits = Credits::new();
    let mut session = Session::new(GridSize { columns: 80, lines: 24 });
    session.start(PaneId(1), shell, sender, credits.clone()).unwrap();
    let mut got = Vec::new();
    let mut run = |session: &mut Session, millis: u64, until: &dyn Fn(&Session) -> bool| {
        let end = Instant::now() + Duration::from_millis(millis);
        while Instant::now() < end && !until(session) {
            if let Ok(Msg::Pty(_, data)) = inbox.recv_timeout(Duration::from_millis(10)) {
                credits.release();
                got.extend(typed(session.feed(&data, &theme)));
            }
            session.tick(Instant::now());
        }
    };
    run(&mut session, 15_000, &|s| s.phase() == Phase::Ready);
    assert_eq!(session.phase(), Phase::Ready, "{shell}");
    let before = session.blocks.len();
    session.submit("sleep 0.4");
    run(&mut session, 3_000, &|s| s.phase() == Phase::Running);
    session.write(keys.as_bytes());
    run(&mut session, 1_500, &|_| false);
    session.submit("echo right");
    run(&mut session, 1_000, &|_| false);
    let shown: Vec<_> = session.blocks.iter_mut().map(|b| (b.kind, b.command.clone(), b.output_text())).collect();
    session.hangup();
    eprintln!("{shell} {keys:?}: {got:?} {shown:?}");
    assert_eq!(shown.last().unwrap().2.trim(), "right", "{shell} {keys:?}");
    assert_eq!(shown.len() - before, blocks, "{shell} {keys:?}: {shown:?}");
    assert_eq!(got, if reports { vec![back.to_owned()] } else { vec![] }, "{shell} {keys:?}");
}
