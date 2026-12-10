//! The shell session: the pty and its threads, the shell-integration
//! markers (OSC 133 prompt/command/output/done, OSC 7 cwd), and the block
//! list. Like Warp, every command gets its own terminal grid, so output
//! never interleaves with prompts and each block can be styled, selected
//! and copied on its own.

use crate::Locked;
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::rc::Rc;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;

use crate::shells::Kind;
use crate::theme::Theme;
use crate::Msg;
use crate::PaneId;

mod block;
mod links;
mod prose;
mod scan;
pub use links::*;
pub use scan::*;

const BASH_INTEGRATION: &str = include_str!("../shell/temino.bash");
const ZSH_ENV: &str = include_str!("../shell/zshenv");
const ZSH_INTEGRATION: &str = include_str!("../shell/temino.zsh");
const FISH_INTEGRATION: &str = include_str!("../shell/temino.fish");
const HISTORY_LINES: usize = 20_000;
/// How long a PS2 continuation prompt must sit unanswered before the
/// editor comes back for the rest of the command.
const CONTINUATION_DELAY: Duration = Duration::from_millis(120);
/// Output that shows up while the prompt is idle waits this long for a
/// command start (typed-ahead input echoes) before it becomes a
/// background-output block.
const IDLE_OUTPUT_DELAY: Duration = Duration::from_millis(150);

#[derive(Clone, Copy)]
pub struct GridSize {
    pub columns: usize,
    pub lines: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

#[derive(Clone)]
pub struct Listener(Rc<RefCell<Vec<Event>>>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        self.0.borrow_mut().push(event);
    }
}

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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockKind {
    Command,
    /// Output printed while the prompt was idle (background jobs).
    Background,
    /// A request to the model in AI mode, and its answer.
    Ai,
}

pub struct Block {
    pub id: u64,
    pub kind: BlockKind,
    pub command: String,
    pub cwd: String,
    pub branch: Option<String>,
    pub started: Instant,
    pub finished: Option<Instant>,
    pub exit: Option<i32>,
    pub term: Term<Listener>,
    parser: Processor,
    /// The last character printed, for `Graphemes`.
    last: Option<char>,
    lines: Option<usize>,
    size: GridSize,
    /// `clear`: runs like any command, then wipes the block list.
    pub clears: bool,
    /// Counts changes to the output, for searches to notice them.
    pub generation: u64,
    /// Images printed into the output, on the lines they cover.
    pub pictures: Vec<Placement>,
    /// An AI answer's text as it came, broken between words to fit.
    prose: Option<String>,
    /// Who gave an AI answer: the provider and its model.
    pub source: Option<String>,
}

/// An image in a block's output: from output line `line`, column
/// `column`, `columns` x `rows` cells (the image keeps its aspect within).
pub struct Placement {
    pub picture: std::sync::Arc<crate::picture::Picture>,
    pub line: usize,
    pub column: usize,
    pub columns: usize,
    pub rows: usize,
}

/// What the scanner found in the pty stream.
enum Segment {
    Data(Vec<u8>),
    PromptStart,
    PromptEnd,
    OutputStart,
    Done(Option<i32>),
    Cwd(String),
    Continuation,
    /// A desktop notification (OSC 9, 777 or 99): the program wants you,
    /// with a title if it gave one, and what it says.
    Notify(Option<String>, String),
    /// A progress report (OSC 9;4): busy or not.
    Progress(bool),
    /// The shell's $PATH, reported at each prompt.
    Path(String),
    /// An inline image: iTerm2's OSC 1337 File= (its body), or a Kitty
    /// graphics command (the APC body after `G`).
    Iterm(String),
    Kitty(String),
}

/// Pulls Temino's own OSC sequences out of the byte stream; everything else
/// passes through untouched, in order. Sequences may span reads.
#[derive(Default)]
struct Scanner {
    pending_escape: bool,
    /// An OSC (`]`) or APC (`_`) being collected, and which.
    osc: Option<crate::limits::Bounded>,
    kind: u8,
    /// The sequence went past its limit: the rest of it is skipped.
    dropping: bool,
}

/// Backpressure between the pty reader and the core thread, so a flood of
/// output (`yes`) can't queue unbounded memory.
pub struct Credits {
    outstanding: Mutex<usize>,
    ready: Condvar,
}

impl Credits {
    const LIMIT: usize = 8;

    pub fn new() -> Arc<Credits> {
        Arc::new(Credits { outstanding: Mutex::new(0), ready: Condvar::new() })
    }

    fn acquire(&self) {
        let mut outstanding = self.outstanding.locked();
        while *outstanding >= Self::LIMIT {
            outstanding = self.ready.wait(outstanding).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        *outstanding += 1;
    }

    pub fn release(&self) {
        let mut outstanding = self.outstanding.locked();
        *outstanding = outstanding.saturating_sub(1);
        self.ready.notify_one();
    }
}

struct Shell {
    pid: i32,
    master: i32,
    writer: Sender<Vec<u8>>,
}

/// Something the UI should react to.
pub enum Notice {
    Title(String),
    Clipboard(String),
    Bell,
    /// A program asked for a desktop notification: its title, and body.
    Notify(Option<String>, String),
    Progress(bool),
    /// A command finished and wants the block list cleared (`clear`).
    Clear,
    Finished,
}

pub struct Session {
    shell: Option<Shell>,
    pub blocks: Vec<Block>,
    pub phase: Phase,
    pub cwd: String,
    pub branch: Option<String>,
    pub size: GridSize,
    cell: (u16, u16),
    cell_width: f32,
    cell_height: f32,
    scanner: Scanner,
    /// Kitty graphics: images stored by id, and chunks still arriving.
    kitty: crate::picture::Kitty,
    events: Rc<RefCell<Vec<Event>>>,
    next_id: u64,
    /// Bytes seen at the idle prompt, held back until we know whether a
    /// command starts (then they were its echo) or not (background output).
    idle_output: Vec<u8>,
    idle_since: Option<Instant>,
    continuation_since: Option<Instant>,
    pub exit_code: Option<i32>,
    pub boot_output: Vec<u8>,
    /// When a running program last printed, when we last wrote to it, and
    /// when what we wrote last had an Enter in it.
    pub output_at: Option<Instant>,
    input_at: Cell<Option<Instant>>,
    submitted_at: Cell<Option<Instant>>,
    /// The shell's own $PATH, which a Dock-launched Temino's lacks.
    pub path: Option<String>,
    /// The shell's file name: "zsh".
    pub shell_name: String,
}

impl Session {
    pub fn new(size: GridSize) -> Session {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/boot/home".into());
        Session {
            shell: None,
            blocks: Vec::new(),
            phase: Phase::Boot,
            cwd: home.clone(),
            branch: git_branch(&home),
            size,
            cell: (8, 16),
            cell_width: 8.0,
            cell_height: 16.0,
            scanner: Scanner::default(),
            kitty: Default::default(),
            events: Rc::new(RefCell::new(Vec::new())),
            next_id: 1,
            idle_output: Vec::new(),
            idle_since: None,
            continuation_since: None,
            exit_code: None,
            boot_output: Vec::new(),
            output_at: None,
            input_at: Cell::new(None),
            submitted_at: Cell::new(None),
            path: None,
            shell_name: String::new(),
        }
    }

    pub fn set_cell_size(&mut self, width: f32, height: f32) {
        self.cell = (width as u16, height as u16);
        (self.cell_width, self.cell_height) = (width, height);
    }

    /// Starts `shell`; its output arrives as `Msg::Pty(id, ...)`.
    pub fn start(
        &mut self,
        id: PaneId,
        shell: &str,
        sender: Sender<Msg>,
        credits: Arc<Credits>,
    ) -> std::io::Result<()> {
        self.shell_name = shell.rsplit('/').next().unwrap_or(shell).to_owned();
        let mut env: Vec<String> = std::env::vars()
            .filter(|(key, _)| {
                !matches!(
                    key.as_str(),
                    "TERM"
                        | "COLORTERM"
                        | "TERM_PROGRAM"
                        | "COLUMNS"
                        | "LINES"
                        | "ZDOTDIR"
                        // A Temino started from a Temino pane: its own, not that one's.
                        | "TEMINO_SOCKET"
                        | "TEMINO_WINDOW"
                        | "TEMINO_PANE"
                )
            })
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        let argv = integrate(shell, &mut env)?;
        env.push("TERM=xterm-256color".into());
        env.push("COLORTERM=truecolor".into());
        env.push("TERM_PROGRAM=Temino".into());
        if cfg!(target_os = "macos") {
            // The system bash's "default shell is now zsh" notice.
            env.push("BASH_SILENCE_DEPRECATION_WARNING=1".into());
        }
        env.push(format!("TERM_PROGRAM_VERSION={}", env!("CARGO_PKG_VERSION")));
        // Where this pane is, for `temino` commands and agents run in it.
        if let Some(socket) = crate::api::start() {
            env.push(format!("TEMINO_SOCKET={socket}"));
            env.push(format!("TEMINO_WINDOW={}", crate::platform::window_no()));
            env.push(format!("TEMINO_PANE={id}"));
        }
        if let Some(lang) = utf8_lang(&env) {
            env.push(format!("LANG={lang}"));
        }

        let (pid, master) =
            crate::platform::spawn(&argv, &env, &self.cwd, self.size.columns as u16, self.size.lines as u16)?;
        let reader = unsafe { File::from_raw_fd(master) };
        let mut writer_file = reader.try_clone()?;

        let data_sender = sender.clone();
        thread::Builder::new().name("temino pty reader".into()).spawn(move || {
            let mut reader = reader;
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        credits.acquire();
                        if data_sender.send(Msg::Pty(id, buffer[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            // Keep the master open (the File drops here) until the reader
            // is done; Haiku sends no SIGHUP, the exit status comes below.
        })?;

        let (writer, queue) = mpsc::channel::<Vec<u8>>();
        thread::Builder::new().name("temino pty writer".into()).spawn(move || {
            for bytes in queue {
                if writer_file.write_all(&bytes).is_err() {
                    break;
                }
            }
        })?;

        thread::Builder::new().name("temino shell waiter".into()).spawn(move || {
            let code = crate::platform::wait(pid);
            let _ = sender.send(Msg::ShellExited(id, code));
        })?;

        self.shell = Some(Shell { pid, master, writer });
        self.phase = Phase::Boot;
        self.exit_code = None;
        Ok(())
    }

    pub fn hangup(&mut self) {
        if let Some(shell) = &self.shell {
            crate::platform::hangup(shell.pid);
        }
    }

    pub fn shell_exited(&mut self, code: i32) {
        self.exit_code = Some(code);
        self.phase = Phase::Exited;
        self.shell = None;
        let now = Instant::now();
        for block in &mut self.blocks {
            if block.finished.is_none() {
                block.finished = Some(now);
            }
        }
    }

    /// Sends what you typed (or did) to the program.
    pub fn write(&self, bytes: &[u8]) {
        self.input_at.set(Some(Instant::now()));
        if bytes.contains(&b'\r') {
            self.submitted_at.set(self.input_at.get());
        }
        self.reply(bytes);
    }

    /// Sends the terminal's own answers and reports, which aren't you acting.
    pub fn reply(&self, bytes: &[u8]) {
        if let Some(shell) = &self.shell {
            let _ = shell.writer.send(bytes.to_vec());
        }
    }

    /// The process group running in front: the command's, while one runs.
    pub fn foreground_group(&self) -> Option<i32> {
        let group = crate::platform::foreground_group(self.shell.as_ref()?.master);
        (group > 0).then_some(group)
    }

    pub fn input_at(&self) -> Option<Instant> {
        self.input_at.get()
    }

    /// When you last pressed Enter in the program (or pasted a line).
    pub fn submitted_at(&self) -> Option<Instant> {
        self.submitted_at.get()
    }

    fn new_block(&mut self, kind: BlockKind, command: String) -> &mut Block {
        let block = Block::new(
            self.next_id,
            kind,
            command,
            self.cwd.clone(),
            self.branch.clone(),
            self.size,
            Listener(self.events.clone()),
        );
        self.next_id += 1;
        self.blocks.push(block);
        self.blocks.last_mut().unwrap()
    }

    /// Writes the finished blocks down, to bring them back after a relaunch:
    /// a header line per block, then its output.
    pub fn save_blocks(&mut self, path: &str) {
        const BLOCKS: usize = 50;
        const LINES: usize = 2000;
        let mut out = Vec::new();
        let start = self.blocks.len().saturating_sub(BLOCKS);
        for block in &mut self.blocks[start..] {
            if block.running() || block.kind == BlockKind::Ai || block.alt_screen() {
                continue;
            }
            let output = block.output_ansi(LINES);
            let kind = if block.kind == BlockKind::Background { "B" } else { "C" };
            let exit = block.exit.map(|c| c.to_string()).unwrap_or_default();
            let fields = [
                kind.to_owned(),
                exit,
                block.duration().as_millis().to_string(),
                output.len().to_string(),
                block.cwd.clone(),
                block.branch.clone().unwrap_or_default(),
                block.command.replace('\\', "\\\\").replace('\n', "\\n"),
            ];
            out.extend_from_slice(fields.join("\t").as_bytes());
            out.push(b'\n');
            out.extend_from_slice(&output);
            out.push(b'\n');
        }
        crate::write_private(path, out);
    }

    /// The blocks `save_blocks` wrote, finished as they were.
    pub fn restore_blocks(&mut self, path: &str) {
        let Ok(saved) = std::fs::read(path) else { return };
        let mut rest = &saved[..];
        while let Some(end) = rest.iter().position(|&b| b == b'\n') {
            let header = String::from_utf8_lossy(&rest[..end]).into_owned();
            rest = &rest[end + 1..];
            let fields: Vec<&str> = header.splitn(7, '\t').collect();
            let [kind, exit, millis, length, cwd, branch, command] = fields[..] else { return };
            let Ok(length) = length.parse::<usize>() else { return };
            if rest.len() < length + 1 {
                return;
            }
            let output = &rest[..length];
            rest = &rest[length + 1..];
            let kind = if kind == "B" { BlockKind::Background } else { BlockKind::Command };
            let mut unescaped = String::new();
            let mut chars = command.chars();
            while let Some(c) = chars.next() {
                match (c, c == '\\') {
                    (_, true) => unescaped.push(if chars.next() == Some('n') { '\n' } else { '\\' }),
                    (c, false) => unescaped.push(c),
                }
            }
            let command = unescaped;
            let block = self.new_block(kind, command);
            block.cwd = cwd.to_owned();
            block.branch = Some(branch.to_owned()).filter(|b| !b.is_empty());
            block.exit = exit.parse().ok();
            block.feed(output);
            let now = Instant::now();
            block.started = now.checked_sub(Duration::from_millis(millis.parse().unwrap_or(0))).unwrap_or(now);
            block.finished = Some(now);
            block.clears = false;
        }
    }

    /// The block whose program owns the keyboard, if any.
    pub fn active(&self) -> Option<&Block> {
        if self.phase != Phase::Running {
            return None;
        }
        self.blocks.iter().rev().find(|b| b.kind == BlockKind::Command && b.running())
    }

    /// The last command that ran to its end.
    pub fn last_finished(&self) -> Option<&Block> {
        self.blocks.iter().rev().find(|b| b.kind == BlockKind::Command && !b.running())
    }

    pub fn active_mut(&mut self) -> Option<&mut Block> {
        if self.phase != Phase::Running {
            return None;
        }
        self.blocks.iter_mut().rev().find(|b| b.kind == BlockKind::Command && b.running())
    }

    pub fn editor_active(&self) -> bool {
        matches!(self.phase, Phase::Ready | Phase::Continuation)
    }

    /// Sends a command line from the editor.
    pub fn submit(&mut self, command: &str) {
        self.submit_as(command, command);
    }

    /// Sends `line` to the shell in a block that shows `command`.
    pub fn submit_as(&mut self, command: &str, line: &str) {
        let continuing = self.phase == Phase::Continuation;
        if continuing {
            if let Some(block) = self.blocks.iter_mut().rev().find(|b| b.kind == BlockKind::Command && b.running()) {
                block.command.push('\n');
                block.command.push_str(command);
            }
        } else {
            self.flush_idle_output();
            self.new_block(BlockKind::Command, command.to_owned());
            crate::analytics::bump(crate::analytics::Counter::BlocksCreated);
        }
        self.phase = Phase::Submitted;
        self.continuation_since = None;
        let mut bytes = line.replace("\r\n", "\n").into_bytes();
        bytes.push(b'\r');
        // readline takes \r as accept-line; embedded newlines continue the
        // command (PS2), which is fine: their echo is dropped too.
        for byte in bytes.iter_mut() {
            if *byte == b'\n' {
                *byte = b'\r';
            }
        }
        self.write(&bytes);
    }

    /// A block for a request in AI mode, waiting on its answer.
    pub fn ask(&mut self, request: &str) -> u64 {
        self.flush_idle_output();
        self.new_block(BlockKind::Ai, request.to_owned()).id
    }

    /// Fills in the answer to request `id`; `ok` false marks it failed.
    pub fn answer(&mut self, id: u64, text: &str, ok: bool) {
        let Some(block) = self.blocks.iter_mut().find(|b| b.id == id) else { return };
        // The model's text, not a program's: no escape sequences.
        let text: String = text.chars().filter(|&c| c == '\n' || c == '\t' || !c.is_control()).collect();
        block.set_prose(text);
        block.finished = Some(Instant::now());
        block.exit = Some(if ok { 0 } else { 1 });
    }

    /// Ctrl+C at a continuation prompt abandons the command.
    pub fn interrupt(&mut self) {
        self.write(b"\x03");
    }

    pub fn feed(&mut self, bytes: &[u8], theme: &Theme) -> Vec<Notice> {
        let mut notices = Vec::new();
        for segment in self.scanner.scan(bytes) {
            match segment {
                Segment::Data(data) => self.route(&data, theme),
                // fish 4 marks a repaint's start again after the prompt's
                // end when only the command line is redrawn: at the prompt,
                // a start mark changes nothing.
                Segment::PromptStart if self.phase == Phase::Ready => {}
                Segment::PromptStart => {
                    self.finish_running(None, &mut notices);
                    self.phase = Phase::Prompt;
                }
                // bash and zsh carry the end mark in PS1, so readline or
                // ZLE redrawing the prompt (on a resize) sends it again. A
                // real next prompt comes with a start mark first (and the
                // last line's status), so one now, while a line is on its
                // way, is the old prompt redrawn: the line hasn't run yet.
                Segment::PromptEnd if matches!(self.phase, Phase::Submitted | Phase::Continuation) => {}
                Segment::PromptEnd => self.phase = Phase::Ready,
                // fish 4 marks commands itself as well as through the
                // integration: the second mark changes nothing.
                Segment::OutputStart if self.phase == Phase::Running => {}
                Segment::OutputStart => {
                    let echo = std::mem::take(&mut self.idle_output);
                    self.idle_since = None;
                    if !matches!(self.phase, Phase::Submitted | Phase::Continuation) {
                        // Typed-ahead input started a command on its own;
                        // its echo is the best name we have.
                        let command = last_visible_line(&echo);
                        self.new_block(BlockKind::Command, command);
                        crate::analytics::bump(crate::analytics::Counter::BlocksCreated);
                    }
                    if let Some(block) =
                        self.blocks.iter_mut().rev().find(|b| b.kind == BlockKind::Command && b.running())
                    {
                        block.started = Instant::now();
                    }
                    self.phase = Phase::Running;
                    self.continuation_since = None;
                }
                Segment::Done(code) => {
                    self.finish_running(code.or(Some(0)), &mut notices);
                    self.phase = Phase::Prompt;
                }
                Segment::Cwd(path) => {
                    if path != self.cwd {
                        self.branch = git_branch(&path);
                        self.cwd = path;
                    }
                }
                Segment::Continuation => {
                    if self.phase == Phase::Submitted {
                        self.continuation_since = Some(Instant::now());
                    }
                }
                Segment::Notify(title, body) => notices.push(Notice::Notify(title, body)),
                Segment::Path(path) => self.path = Some(path),
                Segment::Progress(busy) => notices.push(Notice::Progress(busy)),
                Segment::Iterm(body) => self.show_picture(crate::picture::iterm(&body)),
                Segment::Kitty(body) => {
                    let outcome = self.kitty.command(&body);
                    self.show_picture(outcome);
                }
            }
        }
        self.drain_events(theme, &mut notices);
        notices
    }

    /// An image a program printed: placed at its block's cursor; and the
    /// protocol's reply sent back.
    fn show_picture(&mut self, outcome: crate::picture::Outcome) {
        if let Some(reply) = outcome.reply {
            self.reply(&reply);
        }
        let Some(request) = outcome.show else { return };
        let cell = (self.cell_width.max(1.0), self.cell_height.max(1.0));
        if self.phase == Phase::Running {
            if let Some(block) = self.active_mut() {
                block.place_picture(request, cell);
            }
        }
    }

    /// Paste an image from the clipboard into the block currently on screen,
    /// inline at its cursor, as if a program had printed it. The cursor moves
    /// below the image, so later output appears under it.
    pub fn paste_picture(&mut self, picture: Arc<crate::picture::Picture>) {
        let cell = (self.cell_width.max(1.0), self.cell_height.max(1.0));
        let request = crate::picture::Request { picture, size: Default::default() };
        if let Some(block) = self.active_mut() {
            block.place_picture(request, cell);
            return;
        }
        if let Some(block) = self.blocks.iter_mut().rev().find(|b| b.kind == BlockKind::Command) {
            block.place_picture(request, cell);
        }
    }

    fn route(&mut self, data: &[u8], theme: &Theme) {
        if self.phase != Phase::Running {
            self.answer_queries(data, theme);
        }
        match self.phase {
            Phase::Boot => {
                self.boot_output.extend_from_slice(data);
                if self.boot_output.len() > 64 * 1024 {
                    self.boot_output.drain(..32 * 1024);
                }
            }
            Phase::Ready => {
                self.idle_output.extend_from_slice(data);
                self.idle_since.get_or_insert_with(Instant::now);
            }
            Phase::Running => {
                self.output_at = Some(Instant::now());
                if let Some(block) = self.active_mut() {
                    block.feed(data);
                }
            }
            Phase::Prompt | Phase::Submitted | Phase::Continuation | Phase::Exited => {}
        }
    }

    /// Between commands no block's terminal sees the shell's output, so
    /// queries there are answered here. fish asks for device attributes,
    /// the cursor and the background before each prompt, and waits.
    fn answer_queries(&mut self, data: &[u8], theme: &Theme) {
        let mut reply = Vec::new();
        let mut i = 0;
        while let Some(at) = data[i..].iter().position(|&b| b == 0x1b) {
            let start = i + at + 1;
            i = start;
            match data.get(start) {
                Some(b'[') => {
                    let Some(end) = data[start + 1..].iter().position(|b| (0x40..=0x7e).contains(b)) else { break };
                    let end = start + 1 + end;
                    match (&data[start + 1..end], data[end]) {
                        // Primary device attributes, as alacritty answers.
                        (b"" | b"0", b'c') => reply.extend_from_slice(b"\x1b[?6c"),
                        (b"5", b'n') => reply.extend_from_slice(b"\x1b[0n"),
                        (b"6", b'n') => reply.extend_from_slice(b"\x1b[1;1R"),
                        _ => {}
                    }
                    i = end + 1;
                }
                Some(b']') => {
                    let body = &data[start + 1..];
                    let end = body.iter().position(|&b| b == 0x07 || b == 0x1b).unwrap_or(body.len());
                    let color = match &body[..end] {
                        b"10;?" => Some((10, theme.text)),
                        b"11;?" => Some((11, theme.background)),
                        _ => None,
                    };
                    if let Some((number, color)) = color {
                        let [r, g, b] = color.to_rgb8();
                        reply.extend(
                            format!("\x1b]{number};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}\x1b\\").bytes(),
                        );
                    }
                    i = start + 1 + end;
                }
                _ => {}
            }
        }
        if !reply.is_empty() {
            self.reply(&reply);
        }
    }

    fn finish_running(&mut self, code: Option<i32>, notices: &mut Vec<Notice>) {
        let now = Instant::now();
        let Some(index) = self.blocks.iter().rposition(|b| b.kind == BlockKind::Command && b.running()) else {
            return;
        };
        crate::analytics::bump(crate::analytics::Counter::CommandsCompleted);
        let block = &mut self.blocks[index];
        block.finished = Some(now);
        block.exit = code;
        block.lines = None;
        notices.push(if block.clears { Notice::Clear } else { Notice::Finished });
    }

    fn flush_idle_output(&mut self) {
        let output = std::mem::take(&mut self.idle_output);
        self.idle_since = None;
        if last_visible_line(&output).is_empty() {
            return;
        }
        let block = self.new_block(BlockKind::Background, String::new());
        block.feed(&output);
        block.finished = Some(Instant::now());
    }

    /// Time-based transitions; returns true when something changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if let Some(since) = self.continuation_since {
            if self.phase == Phase::Submitted && now.duration_since(since) >= CONTINUATION_DELAY {
                self.phase = Phase::Continuation;
                self.continuation_since = None;
                changed = true;
            }
        }
        if let Some(since) = self.idle_since {
            if self.phase == Phase::Ready && now.duration_since(since) >= IDLE_OUTPUT_DELAY {
                self.flush_idle_output();
                changed = true;
            }
        }
        changed
    }

    /// The next instant `tick` needs to run, if any.
    /// Each timer only counts in its own phase, so one left over from a
    /// phase the shell moved on from never wakes the loop.
    pub fn deadline(&self) -> Option<Instant> {
        let continuation =
            self.continuation_since.filter(|_| self.phase == Phase::Submitted).map(|t| t + CONTINUATION_DELAY);
        let idle = self.idle_since.filter(|_| self.phase == Phase::Ready).map(|t| t + IDLE_OUTPUT_DELAY);
        match (continuation, idle) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn drain_events(&mut self, theme: &Theme, notices: &mut Vec<Notice>) {
        let events: Vec<Event> = self.events.borrow_mut().drain(..).collect();
        for event in events {
            match event {
                Event::PtyWrite(text) => self.reply(text.as_bytes()),
                Event::Title(title) => notices.push(Notice::Title(title)),
                Event::ResetTitle => notices.push(Notice::Title(String::new())),
                Event::ClipboardStore(_, text) => notices.push(Notice::Clipboard(text)),
                Event::Bell => notices.push(Notice::Bell),
                Event::ColorRequest(index, format) => {
                    let colors = self.active().map(|b| *b.term.colors());
                    if let Some(colors) = colors {
                        let reply = format(theme.query_color(index, &colors));
                        self.reply(reply.as_bytes());
                    }
                }
                Event::TextAreaSizeRequest(format) => {
                    let reply = format(self.window_size());
                    self.reply(reply.as_bytes());
                }
                _ => {}
            }
        }
    }

    fn window_size(&self) -> WindowSize {
        WindowSize {
            num_lines: self.size.lines as u16,
            num_cols: self.size.columns as u16,
            cell_width: self.cell.0,
            cell_height: self.cell.1,
        }
    }

    /// Resizes the pty and the running program's grid right away.
    pub fn resize(&mut self, size: GridSize) {
        if size.columns == self.size.columns && size.lines == self.size.lines {
            return;
        }
        self.size = size;
        if let Some(shell) = &self.shell {
            crate::platform::pty_resize(
                shell.master,
                size.columns as u16,
                size.lines as u16,
                size.columns as u32 * self.cell.0 as u32,
                size.lines as u32 * self.cell.1 as u32,
            );
        }
        if let Some(block) = self.active_mut() {
            block.resize(size);
        }
    }

    /// Re-wraps finished blocks to the current width (deferred while the
    /// window is being dragged, since it reflows every block).
    pub fn reflow(&mut self) {
        let size = self.size;
        for block in &mut self.blocks {
            block.resize(size);
        }
    }

    /// Removes every finished block (Alt+K, `clear`).
    pub fn clear(&mut self) {
        self.blocks.retain(|b| b.running());
    }
}

#[cfg(test)]
mod tests;
