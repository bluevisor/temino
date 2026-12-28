use super::*;
use crate::agent::billing::{self, Billing};
use crate::Locked;

impl Recap {
    pub(super) fn summary(&self) -> Option<Option<String>> {
        self.summary.locked().clone()
    }

    /// The recap in one line: the summary once the model wrote it, else
    /// the facts.
    pub(super) fn line(&self) -> String {
        match self.summary() {
            Some(Some(summary)) => format!("✦ {summary}"),
            None => format!("{} · ✦ Summarizing…", self.facts),
            Some(None) => self.facts.clone(),
        }
    }

    /// When it goes away on its own: the model's summary stays until you
    /// type; facts alone go a while after they appeared, or after the
    /// summary didn't come.
    pub(super) fn until(&self) -> Option<Instant> {
        match (self.summary(), llm::enabled()) {
            (Some(Some(_)), _) => None,
            (Some(None), _) => Some(self.summary_at.unwrap_or(self.shown).max(self.shown) + RECAP_SHOWN),
            (None, true) => Some(self.shown + RECAP_WAIT),
            (None, false) => Some(self.shown + RECAP_SHOWN),
        }
    }
}

impl Pane {
    /// What the coding agent running here is doing, if one is.
    pub fn agent(&mut self, now: Instant) -> Option<AgentState> {
        let running = self.session.active().filter(|block| block.kind == BlockKind::Command);
        let running =
            running.map(|block| track::Running { block: block.id, program: agent::agent_program(&block.command) });
        // Claude Code's own record of whether it's mid-turn, for when a
        // long tool call leaves the screen and title quiet.
        let busy = self.watcher.as_ref().and_then(agent::Watcher::report).is_some_and(|report| report.busy);
        let seen = track::Seen {
            running,
            input: self.session.input_at(),
            submitted: self.session.submitted_at(),
            output: self.session.output_at,
            busy,
        };
        let session = &mut self.session;
        // Claude Code's banner scrolls out of the screen's tail: it's looked
        // for at the top of its output, until it's there.
        let mut banner = self.track.banner;
        let state = self.track.read(seen, now, || {
            if banner.is_none() {
                banner = screen_head(session).as_deref().and_then(billing::claude_banner);
            }
            screen_tail(session).as_deref().and_then(agent::screen_state)
        });
        self.track.banner = banner.filter(|_| state.is_some());
        if state.is_none() {
            self.view.header_open = false;
            self.watcher = None;
        } else if let Some(group) = self.session.foreground_group() {
            self.watcher.get_or_insert_with(agent::Watcher::new).follow(group, self.track.program);
        }
        state
    }
    /// The agent's finished turn is in sight: it's no longer news.
    pub fn agent_seen(&mut self) {
        self.track.unseen = false;
    }
    /// What the agent's hooks say (`temino hook`): `said` of the program
    /// running here now. An error when nothing runs.
    pub fn hook(&mut self, hooked: agent::HookReport) -> Result<(), String> {
        let block = self.session.active().filter(|block| block.kind == BlockKind::Command);
        let block = block.ok_or("nothing runs in that pane")?.id;
        let message = hooked.message.map(|message| agent::one_line(&message)).filter(|message| !message.is_empty());
        self.track.hooked = Some(agent::Hooked {
            said: hooked.said,
            at: Instant::now(),
            block,
            message,
            asks: hooked.asks,
            program: hooked.program,
        });
        Ok(())
    }
    /// What the agent asks, in its own words, while it waits on you.
    pub fn agent_note(&self) -> Option<&str> {
        let hooked = self.track.hooked.as_ref().filter(|hooked| hooked.said == agent::Said::Waiting)?;
        hooked.message.as_deref()
    }
    /// Whether the agent here runs the hooks' `program` in `cwd`, and how
    /// long ago you last pressed Enter in it: to match a hook that can't
    /// say which pane it's from to the pane.
    pub fn runs_agent(&self, program: &str) -> Option<(&str, Option<Duration>)> {
        self.track.block?;
        let runs = self.track.program.is_some_and(|name| agent::same_agent(name, program));
        let ago = self.session.submitted_at().map(|at| at.elapsed());
        runs.then_some((self.session.cwd.as_str(), ago))
    }
    /// What the header over the agent here shows, as of the last `agent()`.
    pub fn agent_info(&self, now: Instant) -> Option<AgentInfo> {
        let state = self.agent_now?;
        let report = self.watcher.as_ref().and_then(agent::Watcher::report).unwrap_or_default();
        let started = self.session.active().map_or(now, |block| block.started);
        let signed_in = self.watcher.as_ref().and_then(agent::Watcher::signed_in);
        let billing = billing::settle(report.paid, self.track.banner).or(signed_in);
        Some(AgentInfo {
            billed: billing == Some(Billing::Api),
            program: self.track.program,
            state,
            prompt: report.prompt.or_else(|| self.track.typed_prompt.clone()),
            subagents: report.subagents,
            subagent_tasks: report.subagent_tasks,
            queued: report.queued,
            queue: report.queue,
            name: report.name,
            turn: self.track.turn.map(|start| now.duration_since(start)).or(self.track.last_turn),
            uptime: now.duration_since(started),
            recap: self.recap.as_ref().map(Recap::line),
            cwd: self.session.cwd.clone(),
            branch: self.session.branch.clone(),
            open: self.view.header_open,
        })
    }
    pub fn focus_lost(&mut self, now: Instant) {
        self.left_at = Some(now);
    }
    /// Coming back to the pane: after `idle` or longer since the user last
    /// did anything in it (output doesn't count: an agent works while
    /// they're away), or when asked (`idle` None), a recap shows. `mark`
    /// is what the tab's mark adds to it.
    pub fn focus_gained(&mut self, now: Instant, idle: Option<Duration>, mark: Option<MarkNote>) {
        let last = [self.left_at, self.session.input_at()].into_iter().flatten().max();
        let left = self.left_at.take();
        let away = last.map_or(Duration::ZERO, |last| now.duration_since(last));
        let due = match idle {
            None => true,
            Some(idle) => left.is_some() && !idle.is_zero() && away >= idle,
        };
        if due {
            self.show_recap(now, away, mark);
        }
    }
    pub(super) fn show_recap(&mut self, now: Instant, away: Duration, mark: Option<MarkNote>) {
        let mut facts = Vec::new();
        if away >= Duration::from_secs(60) {
            facts.push(format!("↩ away {}", ui::short_duration(away)));
        } else {
            facts.push("↩".to_owned());
        }
        if let Some(mark) = &mark {
            facts.push(mark.fact.clone());
        }
        let finished =
            self.session.blocks.iter().rev().find(|block| block.kind == BlockKind::Command && !block.running());
        match (self.session.active(), finished) {
            (Some(block), _) => facts.push(format!("running: {}", agent::one_line(&block.command))),
            (None, Some(block)) => {
                let status = match block.exit {
                    Some(0) | None => "✓".to_owned(),
                    Some(code) => format!("✗ exit {code}"),
                };
                let ago = block.finished.map(|at| format!(" · {} ago", ui::short_duration(now.duration_since(at))));
                let command = agent::one_line(&block.command);
                let command = if command.is_empty() { "command".to_owned() } else { command };
                facts.push(format!("last: {command} {status}{}", ago.unwrap_or_default()));
            }
            (None, None) => {}
        }
        let place = ui::short_path(&self.session.cwd);
        facts.push(match &self.session.branch {
            Some(branch) => format!("{place} ({branch})"),
            None => place,
        });
        if let Some(info) = self.agent_info(now) {
            facts.push(format!("agent {}", info.state.label().to_lowercase()));
        }
        let summary = Arc::new(Mutex::new(None));
        if llm::enabled() {
            let mut context = self.recap_context(now);
            if let Some(mark) = &mark {
                context = format!("{}\n{context}", mark.context);
            }
            let theirs = summary.clone();
            let _ = std::thread::Builder::new().name("recap".into()).spawn(move || {
                let answer = llm::complete(RECAP_SYSTEM, &context, 120).ok().filter(|answer| !answer.is_empty());
                *theirs.locked() = Some(answer.map(|answer| agent::one_line(&answer)));
            });
        } else {
            *summary.locked() = Some(None);
        }
        self.recap = Some(Recap { shown: now, facts: facts.join(" · "), summary, summary_at: None });
    }
    /// What the summary is written from: the folder, the agent's last
    /// prompt, and the last few commands with how they ended and the end
    /// of their output, newest last.
    pub fn recap_context(&mut self, now: Instant) -> String {
        let mut parts = vec![format!("Folder: {}", self.session.cwd)];
        if let Some(branch) = &self.session.branch {
            parts.push(format!("Git branch: {branch}"));
        }
        if let Some(info) = self.agent_info(now) {
            parts.push(format!("A coding agent runs here, {}.", info.state.label().to_lowercase()));
            if let Some(prompt) = info.prompt {
                parts.push(format!("Last prompt to the agent: {prompt}"));
            }
        }
        let first = self.session.blocks.len().saturating_sub(RECAP_BLOCKS);
        let mut blocks = Vec::new();
        for block in self.session.blocks[first..].iter_mut().filter(|block| block.kind == BlockKind::Command) {
            let status = match (block.running(), block.exit) {
                (true, _) => "still running".to_owned(),
                (false, Some(code)) => format!("exit {code}"),
                (false, None) => "finished".to_owned(),
            };
            let lines = block.output_lines();
            let output = if lines == 0 {
                String::new()
            } else {
                block.text_between((lines.saturating_sub(RECAP_LINES), 0), (lines - 1, usize::MAX))
            };
            let output: String =
                output.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
            blocks.push(format!("$ {} ({status})\n{output}", block.command.trim()));
        }
        parts.push(blocks.join("\n\n"));
        let context = parts.join("\n");
        // Keep the end: it's the most recent.
        let skip = context.chars().count().saturating_sub(RECAP_CHARS);
        context.chars().skip(skip).collect()
    }
    /// The pane's name on its row in a split tab's group: the one you gave
    /// it or the model's; else an agent's topic, a running program's own
    /// title, or the folder and its recent commands.
    pub fn row_title(&self) -> String {
        let title = agent::one_line(&self.track.title);
        if self.label().is_none() && self.session.active().is_some() && !title.is_empty() {
            return self.agent_topic().unwrap_or(title);
        }
        self.title()
    }
    /// What the agent here titles its work: its title without the state
    /// mark in front.
    pub fn agent_topic(&self) -> Option<String> {
        let title = agent::one_line(&self.track.title);
        agent::title_state(&title)?;
        self.session.active()?;
        let topic = title.chars().skip(1).collect::<String>().trim().to_owned();
        (!topic.is_empty()).then_some(topic)
    }
    /// What the pane is doing at this moment, for the model to label it
    /// by: an agent's state, work and prompt; the command running; or, at
    /// the prompt, the last command and how it ended. It changes when what
    /// it's doing does, not with every line printed.
    pub fn doing(&self, now: Instant) -> String {
        if let Some(info) = self.agent_info(now) {
            let name = info.program.map_or("A coding agent", |program| agent::agent_brand(program).0);
            let mut text = match info.state {
                AgentState::Running => format!("{name} is working"),
                AgentState::Waiting => format!("{name} waits for the user's answer"),
                AgentState::Done | AgentState::Idle if info.prompt.is_some() => format!("{name} finished its turn"),
                AgentState::Done | AgentState::Idle => format!("{name} was opened and not asked anything yet"),
            };
            if let Some(topic) = self.agent_topic() {
                text += &format!("; its session is about: {topic}");
            }
            if let Some(prompt) = &info.prompt {
                text += &format!("; last asked: {}", agent::one_line(prompt));
            }
            if !info.subagent_tasks.is_empty() {
                text += &format!("; its subagents: {}", info.subagent_tasks.join(", "));
            }
            return text;
        }
        if let Some(block) = self.session.active() {
            return format!("running: {}", agent::one_line(&block.command));
        }
        match self.session.last_finished() {
            Some(block) => {
                let how = if block.failed() { "failed" } else { "finished" };
                format!("nothing running; last command, {how}: {}", agent::one_line(&block.command))
            }
            None => String::new(),
        }
    }
    /// When what's running here last printed, while it's at work: an agent
    /// at rest repaints too, and that's no progress.
    pub fn progress_at(&self) -> Option<Instant> {
        self.session.active()?;
        self.session.output_at.filter(|_| self.agent_now.is_none_or(|state| state == AgentState::Running))
    }
    /// One line on what the pane is doing: the running command, or the
    /// folder at rest; and whether something runs.
    pub fn activity(&self) -> (bool, String) {
        let running = self.session.active().map(|block| agent::one_line(&block.command));
        match running {
            Some(command) if !command.is_empty() => (true, command),
            Some(_) if !self.track.title.is_empty() => (true, agent::one_line(&self.track.title)),
            running => (running.is_some(), ui::short_path(&self.session.cwd)),
        }
    }
    /// A line on an idle shell for the extended sidebar: its folder when
    /// not `base` (the tab's), the last command, how it ended and how long
    /// ago, and the git branch with its count of changed files.
    pub fn idle_line(&self, base: &str, now: Instant) -> String {
        let mut parts = Vec::new();
        let cwd = &self.session.cwd;
        if cwd != base {
            parts.push(match cwd.strip_prefix(base).filter(|rest| rest.starts_with('/')) {
                Some(rest) => format!(".{rest}"),
                None => ui::short_path(cwd),
            });
        }
        match self.session.last_finished() {
            Some(block) => {
                let mark = if block.failed() { "✗" } else { "✓" };
                let mut last = format!("{mark} {}", agent::one_line(&block.command));
                if let Some(code) = block.exit.filter(|&code| code != 0) {
                    last.push_str(&format!(" (exit {code})"));
                }
                if let Some(at) = block.finished {
                    last.push_str(&format!(" · {}", ago(now.saturating_duration_since(at))));
                }
                parts.push(last);
            }
            None if parts.is_empty() => parts.push(format!("shell · {}", self.session.shell_name)),
            None => {}
        }
        if let Some(branch) = &self.session.branch {
            match self.git_changes.as_ref().filter(|(dir, _)| dir == cwd) {
                Some((_, n)) if *n > 0 => parts.push(format!("{branch} ●{n}")),
                _ => parts.push(branch.clone()),
            }
        }
        parts.join(" · ")
    }
    /// Whether the last command failed, for the sidebar's red dot.
    pub fn last_failed(&self) -> bool {
        self.session.last_finished().is_some_and(Block::failed)
    }
    /// Asks git, off the main thread, how many files changed in this idle
    /// pane's repository: again after each command, a new folder, or a while.
    pub fn refresh_git(&mut self, sender: &Sender<Msg>, now: Instant) {
        if self.session.branch.is_none() || self.session.active().is_some() {
            return;
        }
        let cwd = self.session.cwd.clone();
        let last = self.session.last_finished().map(|block| block.id);
        let fresh = |(dir, block, at): &(String, Option<u64>, Instant)| {
            *dir == cwd && *block == last && now.saturating_duration_since(*at) < GIT_RECHECK
        };
        if self.git_asked.as_ref().is_some_and(fresh) {
            return;
        }
        self.git_asked = Some((cwd.clone(), last, now));
        let (id, sender, path) = (self.id, sender.clone(), self.session.path.clone());
        std::thread::spawn(move || {
            use std::process::Stdio;
            let mut git = std::process::Command::new("git");
            git.args(["-C", &cwd, "status", "--porcelain", "--untracked-files=normal"]);
            if let Some(path) = path {
                git.env("PATH", path);
            }
            // The git found on the shell's PATH, which a program can set:
            // its answer is read up to a limit, not to whatever end.
            let git = git.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
            let Ok((status, stdout, _)) = git
                .map_err(|e| e.to_string())
                .and_then(|child| crate::limits::output(child, crate::limits::GIT_STATUS))
            else {
                return;
            };
            if status.success() {
                let changed = stdout.split(|&b| b == b'\n').filter(|line| !line.is_empty()).count();
                let _ = sender.send(Msg::Git(id, cwd, changed));
            }
        });
    }
    pub(super) fn track_typing(&mut self, text: &str) {
        self.track.typing(text, Instant::now());
    }
    /// What a remote shows of the pane, a screenful of lines: a full-screen
    /// program's screen as it is, or else the last commands with their
    /// output, then the prompt with what's typed at it.
    /// What a remote client draws for this pane, as JSON: a full-screen
    /// program's grid with its cursor, or the last blocks plus the editor.
    /// Lines go into `lines` by key (`prefix` plus where they are) and
    /// stand in the JSON as that key, so a client gets each line once.
    pub fn remote_screen(&mut self, ctx: &mut Ctx, prefix: &str, lines_out: &mut HashMap<String, String>) -> String {
        use crate::remote::{quote, LINE};
        let mut line_ref = |key: String, json: String| {
            let marker = format!("{LINE}{key}{LINE}");
            lines_out.insert(key, json);
            marker
        };
        let suggestion = if self.session.editor_active() { self.suggestion(ctx) } else { None };
        // The command line in the Mac's syntax colors (a known command green…).
        let editor_runs = if self.session.editor_active() {
            let text = &self.editor.text;
            let mut colors = vec![ctx.theme.text; text.len()];
            if !self.ai {
                ctx.commands.use_path(self.session.path.as_deref());
                for (start, end, color) in crate::ui::highlight(text, self.editor.cursor, &mut ctx.commands, &ctx.theme)
                {
                    for slot in &mut colors[start.min(text.len())..end.min(text.len())] {
                        *slot = color;
                    }
                }
            }
            let mut runs: Vec<(String, String)> = Vec::new();
            for (offset, c) in text.char_indices() {
                let color = colors[offset].css();
                match runs.last_mut() {
                    Some(run) if run.1 == color => run.0.push(c),
                    _ => runs.push((c.to_string(), color)),
                }
            }
            let runs: Vec<String> =
                runs.iter().map(|(t, color)| format!(r#"[{},"{color}",null,0]"#, quote(t))).collect();
            format!("[{}]", runs.join(","))
        } else {
            "[]".to_owned()
        };
        let theme = &ctx.theme;
        let rows = self.session.size.lines.max(1);
        let columns = self.session.size.columns;
        if let Some(block) = self.session.active_mut().filter(|block| block.alt_screen()) {
            let top = block.term.grid().history_size();
            let lines: Vec<String> = (top..top + rows)
                .map(|i| line_ref(format!("{prefix}g{}", i - top), crate::ui::remote_row(block, i, theme)))
                .collect();
            let cursor = if block.term.mode().contains(alacritty_terminal::term::TermMode::SHOW_CURSOR) {
                let point = block.term.grid().cursor.point;
                format!("[{},{}]", point.line.0, point.column.0)
            } else {
                "null".to_owned()
            };
            return format!(r#"{{"mode":"grid","columns":{columns},"lines":[{}],"cursor":{cursor}}}"#, lines.join(","));
        }
        // Each block's last screenful at most; the client scrolls.
        let start = self.session.blocks.len().saturating_sub(12);
        let mut blocks = Vec::new();
        let live = self.session.phase() == crate::session::Phase::Running;
        let count = self.session.blocks.len();
        for (i, block) in self.session.blocks[start..].iter_mut().enumerate() {
            let n = block.output_lines();
            let id = block.id;
            let lines: Vec<String> = (n.saturating_sub(rows * 2)..n)
                .map(|line| line_ref(format!("{prefix}{id}.{line}"), crate::ui::remote_row(block, line, theme)))
                .collect();
            let running = live && start + i + 1 == count && block.running();
            // A running block's cursor, for programs that read a line.
            let cursor = if running {
                let grid = block.term.grid();
                let point = grid.cursor.point;
                let index = (grid.history_size() as i32 + point.line.0) as usize;
                let first = n.saturating_sub(rows * 2);
                if index >= first && index < n.max(index + 1) {
                    format!("[{},{}]", index - first, point.column.0)
                } else {
                    "null".to_owned()
                }
            } else {
                "null".to_owned()
            };
            blocks.push(format!(
                r#"{{"id":{},"kind":{},"command":{},"cwd":{},"branch":{},"exit":{},"running":{running},"secs":{:.1},"lines":[{}],"cursor":{cursor}}}"#,
                block.id,
                quote(match block.kind {
                    BlockKind::Command => "command",
                    BlockKind::Ai => "ai",
                    BlockKind::Background => "output",
                }),
                quote(&block.command),
                quote(&block.cwd),
                block.branch.as_deref().map_or("null".to_owned(), quote),
                block.exit.map_or("null".to_owned(), |code| code.to_string()),
                block.duration().as_secs_f32(),
                lines.join(","),
            ));
        }
        let editor = if self.session.editor_active() {
            let cursor = self.editor.text[..self.editor.cursor.min(self.editor.text.len())].chars().count();
            let menu = self.view.completion.as_ref().map_or("null".to_owned(), |c| {
                let items: Vec<String> = c
                    .candidates
                    .iter()
                    .take(50)
                    .map(|candidate| {
                        let kind = match candidate.kind {
                            crate::complete::Kind::Command => "command",
                            crate::complete::Kind::Directory => "directory",
                            crate::complete::Kind::File => "file",
                            crate::complete::Kind::History => "history",
                        };
                        format!(r#"[{},"{kind}"]"#, quote(&candidate.label))
                    })
                    .collect();
                format!(r#"{{"items":[{}],"selected":{}}}"#, items.join(","), c.selected)
            });
            format!(
                r#"{{"text":{},"runs":{editor_runs},"cursor":{cursor},"cwd":{},"branch":{},"suggestion":{},"ai":{},"menu":{menu}}}"#,
                quote(&self.editor.text),
                quote(&self.session.cwd),
                self.session.branch.as_deref().map_or("null".to_owned(), quote),
                suggestion.as_deref().map_or("null".to_owned(), quote),
                self.ai,
            )
        } else {
            "null".to_owned()
        };
        format!(r#"{{"mode":"blocks","columns":{columns},"blocks":[{}],"editor":{editor}}}"#, blocks.join(","))
    }
}

/// The first few lines the running program printed.
fn screen_head(session: &mut Session) -> Option<String> {
    let block = session.active_mut()?;
    let last = block.output_lines().min(AGENT_SCAN_LINES).checked_sub(1)?;
    Some(block.text_between((0, 0), (last, usize::MAX)))
}

/// The last few lines the running program left on screen.
fn screen_tail(session: &mut Session) -> Option<String> {
    let block = session.active_mut()?;
    let lines = block.output_lines();
    if lines == 0 {
        return None;
    }
    Some(block.text_between((lines.saturating_sub(AGENT_SCAN_LINES), 0), (lines - 1, usize::MAX)))
}
