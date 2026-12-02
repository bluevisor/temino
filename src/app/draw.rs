use super::*;

impl App {
    pub(super) fn render(&mut self) {
        crate::trace("render: begin");
        self.preview_theme();
        self.dirty = false;
        let (width, height) = (self.width, self.height);
        self.scene.reset(width, height, self.scale * self.zoom, self.ctx.theme.window());
        self.ctx.composing = !self.preedit.is_empty();
        let agents = self.refresh_agents();
        let focus = self.focused_id();
        let visible = self.visible_panes();
        let several = visible.len() > 1;
        let mut animation: Option<Instant> = None;
        for &(id, rect) in &visible {
            if id == SETTINGS {
                let values = self.settings_values();
                let Self { settings, scene, ctx, mouse, .. } = self;
                settings.draw(scene, &mut ctx.text, &ctx.theme, rect, &values, *mouse);
                if std::mem::take(&mut settings.redraw) {
                    self.dirty = true;
                }
            }
        }
        for (id, _) in &visible {
            let focused = Some(*id) == focus && self.focused;
            let Self { panes, ctx, scene, .. } = self;
            let Some(pane) = panes.iter_mut().find(|p| p.id == *id) else { continue };
            pane.draw(scene, ctx, focused);
            if let Some(at) = pane.animation_deadline(ctx, focused) {
                animation = Some(animation.map_or(at, |a| a.min(at)));
            }
            if several && Some(*id) != focus {
                // Inactive panes recede a little, as in Warp.
                scene.set_layer(LAYER_OVERLAY);
                scene.fill(pane.rect, ctx.theme.background.alpha(0.35));
                scene.set_layer(LAYER_CONTENT);
            }
        }
        self.animation_at = animation;
        self.draw_viewers(&visible);
        self.wake_for_agents(&agents);
        self.pane_hits.clear();
        self.draw_agent_headers();
        self.draw_remote_marks(&visible);
        for divider in &self.dividers {
            self.scene.set_layer(LAYER_OVERLAY);
            let over = divider.grab_area().contains(self.mouse.0, self.mouse.1);
            let ink = if over { self.ctx.theme.accent.alpha(0.65) } else { self.ctx.theme.divider };
            self.scene.fill(divider.line, ink);
            self.scene.set_layer(LAYER_CONTENT);
        }
        self.draw_tab_bar(&agents);
        self.draw_titlebar();
        self.draw_update();
        self.draw_consent();
        self.draw_asks();
        self.draw_tab_menu();
        self.draw_toast();
        self.draw_preedit();
        self.report_caret();
        crate::trace("render: scene built");
        let capture = std::env::var_os("TEMINO_CAPTURE");
        let on_screen = self.gpu.on_screen();
        match self.gpu.render(&self.scene, &mut self.ctx.text.atlas, &mut self.ctx.text.color_atlas, capture.is_some())
        {
            Ok(Some(pixels)) => {
                let (pw, ph) = self.scene.pixel_size();
                if let Some(path) = &capture {
                    write_ppm(path, pixels, pw, ph);
                }
                if !on_screen {
                    platform::present(pixels, pw, ph)
                }
            }
            // Already in the window (or skipped: no drawable came free).
            Ok(None) => {}
            Err(error) => {
                crate::fatal(&format!("rendering failed: {error}"));
                self.quit();
            }
        }
    }
    /// The bar over every pane: over an agent, what it's doing and for
    /// how long, what you last asked it, its subagents and its session; over
    /// a listed program, its name and how long it has run; over any other
    /// terminal, its running command, or its folder at rest. The focused
    /// pane's is lit. An agent's, opened, pushes its terminal down.
    pub(super) fn draw_agent_headers(&mut self) {
        self.header_hits.clear();
        if self.tabs.is_empty() {
            return;
        }
        let now = Instant::now();
        let t = self.ctx.blink_epoch.elapsed().as_secs_f32();
        let focus = self.focused_id();
        let sender = self.ctx.sender.clone();
        let mut moved = false;
        let slots = self.tab_slots(self.active).0;
        let alone = slots.len() == 1;
        for (id, slot) in slots {
            let Some(index) = self.panes.iter().position(|pane| pane.id == id) else { continue };
            let pane = &mut self.panes[index];
            let info = pane.agent_info(now);
            let program = pane.program_now.clone();
            let shell = (info.is_none() && program.is_none()).then(|| {
                pane.refresh_git(&sender, now);
                let (busy, running) = pane.activity();
                ShellHeader {
                    busy,
                    failed: pane.last_failed(),
                    path: ui::short_path(&pane.session.cwd),
                    running: busy.then_some(running),
                    detail: if busy { String::new() } else { pane.idle_line(&pane.session.cwd, now) },
                }
            });
            let bar = Rect::new(slot.x, slot.y, slot.w, AGENT_HEADER.min(slot.h));
            let hover = self.header_hover == Some(id);
            let focused = match (Some(id) == focus, alone) {
                (false, _) => Lit::Off,
                (true, true) => Lit::Soft,
                (true, false) => Lit::Full,
            };
            let Self { scene, ctx, pane_hits, header_hits, panes, .. } = self;
            let Ctx { text, theme, .. } = ctx;
            let reach = match (info, program, shell) {
                (Some(info), _, _) => {
                    let room = header_room(slot);
                    let reach = draw_agent_header(scene, text, theme, bar, &info, focused, hover, room, t);
                    header_hits.push((Rect::new(bar.x, bar.y, bar.w, bar.h + reach), id));
                    reach
                }
                (None, Some((name, started)), _) => {
                    draw_program_header(scene, text, theme, bar, &name, now.duration_since(started), focused);
                    0.0
                }
                (None, None, Some(shell)) => {
                    draw_shell_header(scene, text, theme, bar, &shell, focused);
                    0.0
                }
                (None, None, None) => 0.0,
            };
            pane_hits.push((bar, self.active, id));
            // The terminal makes room for what the header now takes.
            let pane = &mut panes[index];
            if (reach - pane.header_reach).abs() >= 1.0 {
                pane.header_reach = reach;
                moved = true;
            }
        }
        if moved {
            self.relayout();
            self.dirty = true;
        }
    }
    /// One continuous title bar across the window, with the active tab's
    /// summary centered and room reserved for AppKit's traffic lights.
    pub(super) fn draw_titlebar(&mut self) {
        let top = self.top();
        if top <= 0.0 {
            return;
        }
        let summary = self.tabs.get(self.active).and_then(|tab| tab.ai_title.summary.clone());
        let Self { scene, ctx, title, .. } = self;
        let Ctx { text, theme, .. } = ctx;
        scene.fill(Rect::new(0.0, 0.0, self.width, top), theme.panel(SURFACE_LIFT / 2.0));
        scene.fill(Rect::new(0.0, top - 1.0, self.width, 1.0), theme.divider);
        // Fixed in points, like the native controls, even when zoomed.
        // Symmetric insets keep the title at the window's true center.
        let lights = 84.0 / self.zoom;
        let font = 14.0 / self.zoom;
        let room = (self.width - 2.0 * lights).max(0.0);
        let line = summary.map(|summary| format!("✦ {summary}"));
        let (label, face) = match &line {
            Some(line) => (line.as_str(), UI),
            None => (title.as_str(), UI_BOLD),
        };
        let shown = text.elide(label, face, font, room);
        let w = text.measure(&shown, face, font);
        let y = (top / 2.0 + text.ui_ascent(font) * 0.36).round();
        text.draw_text(scene, &shown, (self.width - w) / 2.0, y, face, font, theme.text_dim);
    }
    pub(super) fn draw_tab_bar(&mut self, agents: &[Option<AgentState>]) {
        self.tab_hits.clear();
        self.close_hits.clear();
        self.new_tab_hit = Rect::default();
        self.collapse_hit = Rect::default();
        self.account_hit = Rect::default();
        self.sidebar_track = Rect::default();
        self.sidebar_thumb = Rect::default();
        if !self.tab_list_visible() {
            return;
        }
        let now = Instant::now();
        self.refresh_titles(now);
        let extended = self.extended && !self.compact && self.strip == TabStrip::Left;
        let tabs: Vec<TabView> = (0..self.tabs.len())
            .map(|index| {
                let mut leaves = Vec::new();
                self.tabs[index].root.leaves(&mut leaves);
                // Only the current tab grows its lines; the rest stay one row.
                let lines =
                    if extended && index == self.active { self.pane_lines(index, &leaves, now) } else { Vec::new() };
                let done_for = self
                    .panes
                    .iter()
                    .filter(|pane| leaves.contains(&pane.id))
                    .filter_map(|pane| match pane.needs_since {
                        Some((AgentState::Done, at)) => Some(now.duration_since(at).as_secs_f32()),
                        _ => None,
                    })
                    .reduce(f32::min)
                    .unwrap_or(f32::MAX);
                TabView {
                    lines,
                    agent: agents[index],
                    done_for,
                    title: self.tab_title(index),
                    path: self
                        .panes
                        .iter()
                        .find(|pane| pane.id == self.tabs[index].focus)
                        .map(|pane| ui::short_path(&pane.session.cwd))
                        .unwrap_or_default(),
                    panes: leaves.len(),
                    color: self.tabs[index].color.map(|c| Color::hex(TAB_COLORS[c])),
                    mark: self.tabs[index].mark,
                    editing: self
                        .renaming
                        .as_ref()
                        .filter(|rename| rename.tab == index)
                        .map(|rename| (rename.name.clone(), rename.selected)),
                }
            })
            .collect();
        match self.strip {
            TabStrip::Left => self.draw_tab_sidebar(&tabs),
            TabStrip::Top => self.draw_tab_strip(&tabs),
        }
    }
    /// What each of `leaves` is doing, a line apiece: an agent's state, turn
    /// and last prompt; a shell's running command, or its folder.
    pub(super) fn pane_lines(&mut self, index: usize, leaves: &[u64], now: Instant) -> Vec<PaneLine> {
        let sender = self.ctx.sender.clone();
        for pane in self.panes.iter_mut().filter(|pane| leaves.contains(&pane.id)) {
            pane.refresh_git(&sender, now);
        }
        // Idle lines say the folder only where it isn't the tab's own.
        let focus = self.tabs[index].focus;
        let base = self.panes.iter().find(|pane| pane.id == focus).map(|pane| pane.session.cwd.clone());
        let lines: Vec<PaneLine> = leaves
            .iter()
            .filter_map(|&id| {
                if id == SETTINGS {
                    return Some(PaneLine { id, agent: None, busy: false, failed: false, text: "Settings".to_owned() });
                }
                let pane = self.panes.iter().find(|pane| pane.id == id)?;
                if let Some(info) = pane.agent_info(now) {
                    let mut text = agent_summary(&info);
                    if let Some(prompt) = &info.prompt {
                        text = format!("{text} · {prompt}");
                    }
                    return Some(PaneLine { id, agent: Some(info.state), busy: true, failed: false, text });
                }
                let (busy, text) = pane.activity();
                if busy {
                    return Some(PaneLine { id, agent: None, busy, failed: false, text });
                }
                let text = pane.idle_line(base.as_deref().unwrap_or(&pane.session.cwd), now);
                Some(PaneLine { id, agent: None, busy, failed: pane.last_failed(), text })
            })
            .collect();
        // A lone idle shell: its title says it all.
        if let [line] = lines.as_slice() {
            if !line.busy && line.agent.is_none() {
                return Vec::new();
            }
        }
        // Idle lines tell how long ago; read them again as the minutes turn.
        if lines.iter().any(|line| !line.busy) {
            let at = now + Duration::from_secs(30);
            self.animation_at = Some(self.animation_at.map_or(at, |a| a.min(at)));
        }
        lines
    }
    /// One tab's row: number, title (or the rename field), an optional
    /// badge, and × while hovered (its menu is a right-click); records the
    /// hit areas.
    pub(super) fn draw_tab(&mut self, index: usize, tab: &TabView, rect: Rect, badge: Option<String>) {
        let current = index == self.active;
        let hovered = self.hover_tab == Some(index);
        let left = self.strip == TabStrip::Left;
        let (font, number) = if left { (SIDEBAR_FONT, 22.0) } else { (12.0, 18.0) };
        let t = self.ctx.blink_epoch.elapsed().as_secs_f32();
        let Self { scene, ctx, tab_hits, close_hits, .. } = self;
        let Ctx { text, theme, .. } = ctx;
        let ascent = text.ui_ascent(font);
        let baseline = (rect.y + (rect.h + ascent * 0.72) / 2.0).round();
        let mut x = rect.x + if left { 10.0 } else { 8.0 };
        let center = (x + number / 2.0, rect.y + rect.h / 2.0);
        draw_tab_number(scene, text, theme, index, center, number, tab.agent, tab.done_for, t);
        x += number + 8.0;
        let (close_size, close_inset) = if left { (24.0, 28.0) } else { (16.0, 22.0) };
        let close = Rect::new(rect.right() - close_inset, rect.y + (rect.h - close_size) / 2.0, close_size, close_size);
        // Under 48px a top-strip tab can't hold both its number and the
        // ×: the two overlap, the × spilling onto the tab before it at
        // the smallest widths, and since close hits are checked first a
        // click meant to switch tabs closes one instead. No × there —
        // middle-click and the tab menu still close it.
        let closable = hovered && tab.editing.is_none() && rect.w >= 48.0;
        // Reserve the close affordance so hovering doesn't reflow the title.
        let mut right = if (left || closable) && tab.editing.is_none() { close.x - 4.0 } else { rect.right() - 8.0 };
        if let Some(label) = badge {
            // A small badge with the pane count.
            let w = text.measure(&label, UI, 10.0) + 10.0;
            let badge = Rect::new(right - w, rect.y + (rect.h - 16.0) / 2.0, w, 16.0);
            scene.quad(Quad::new(badge, theme.divider).radius(8.0));
            text.draw_text(scene, &label, badge.x + 5.0, badge.y + 12.0, UI, 10.0, theme.text_dim);
            right = badge.x - 6.0;
        }
        // In the sidebar the mark goes under the title (draw_tab_meta).
        if let Some(mark) = tab.mark.filter(|_| !left) {
            let ink = mark.color(theme);
            let w = text.measure(mark.label(), UI_BOLD, 10.0) + 12.0;
            let chip = Rect::new(right - w, rect.y + (rect.h - 16.0) / 2.0, w, 16.0);
            scene.quad(Quad::new(chip, ink.alpha(0.16)).radius(8.0).border(1.0, ink.alpha(0.45)));
            text.draw_text(scene, mark.label(), chip.x + 6.0, chip.y + 12.0, UI_BOLD, 10.0, ink);
            right = chip.x - 6.0;
        }
        if let Some((name, selected)) = &tab.editing {
            // Just taller than the text, centered on it.
            let h = (font + 6.0).round();
            let top = (baseline - ascent * 0.36 - h / 2.0).round();
            // To `right`, not to the close button: no × is drawn while
            // editing (closable is false), and `right` already stops
            // short of any badge or mark chip on the row.
            let field = Rect::new(x - 3.0, top, (right - x + 3.0).max(0.0), h);
            scene.quad(Quad::new(field, theme.background).radius(3.0).border(1.0, theme.accent));
            scene.push_clip(field.inset(1.0, 0.0));
            let w = text.measure(name, UI, font);
            if *selected && !name.is_empty() {
                scene.quad(
                    Quad::new(Rect::new(x - 1.0, field.y + 2.0, w + 2.0, field.h - 4.0), theme.selection).radius(2.0),
                );
            }
            text.draw_text(scene, name, x, baseline, UI, font, theme.text);
            scene.fill(Rect::new(x + w + 1.0, field.y + 3.0, 1.0, field.h - 6.0), theme.cursor);
            scene.pop_clip();
        } else {
            scene.push_clip(Rect::new(x, rect.y, (right - x).max(0.0), rect.h));
            let color = if tab.mark.is_some_and(Mark::aside) {
                theme.text_faint
            } else if current {
                theme.text
            } else {
                theme.text_dim
            };
            let shown = text.elide(&tab.title, UI, font, (right - x).max(0.0));
            text.draw_text(scene, &shown, x, baseline, UI, font, color);
            scene.pop_clip();
        }
        tab_hits.push((rect, index));
        if closable {
            let over = close.contains(self.mouse.0, self.mouse.1);
            if over {
                scene.quad(Quad::new(close, theme.panel(HOVER_LIFT * 1.5)).radius(5.0));
            }
            let w = text.measure("×", UI, font + 1.0);
            text.draw_text(
                scene,
                "×",
                close.x + (close.w - w) / 2.0,
                baseline,
                UI,
                font + 1.0,
                if over { theme.text } else { theme.text_faint },
            );
            close_hits.push((close, index));
        }
    }
    /// Where tab `index` draws, given the `rect` it belongs at: on its way
    /// there while it slides after a reorder.
    pub(super) fn slid(&mut self, index: usize, rect: Rect) -> Rect {
        let now = Instant::now();
        let Some(tab) = self.tabs.get_mut(index) else { return rect };
        let mut drawn = rect;
        if let Some(((x, y), at)) = tab.slide {
            let t = now.duration_since(at).as_secs_f32() / TAB_SLIDE.as_secs_f32();
            if t >= 1.0 {
                tab.slide = None;
            } else {
                // Ease out: quick to start, settling gently.
                let left = (1.0 - t).powi(3);
                drawn.x += (x - rect.x) * left;
                drawn.y += (y - rect.y) * left;
                let next = now + Duration::from_millis(16);
                self.animation_at = Some(self.animation_at.map_or(next, |a| a.min(next)));
            }
        }
        tab.shown = Some((drawn.x, drawn.y));
        drawn
    }
    /// The tabs as a strip across the top.
    pub(super) fn draw_tab_strip(&mut self, tabs: &[TabView]) {
        let width = self.width;
        let theme = &self.ctx.theme;
        let top = self.top();
        self.scene.fill(Rect::new(0.0, top, width, TAB_BAR_HEIGHT), theme.panel(SURFACE_LIFT / 2.0));
        self.scene.fill(Rect::new(0.0, top + TAB_BAR_HEIGHT - 1.0, width, 1.0), theme.divider);
        let plus = 34.0;
        let tab_width = ((width - 12.0 - plus) / tabs.len() as f32).min(TAB_MAX_WIDTH);
        for (index, tab) in tabs.iter().enumerate() {
            let place = Rect::new(6.0 + index as f32 * tab_width, top + 5.0, tab_width - 4.0, TAB_BAR_HEIGHT - 9.0);
            let rect = self.slid(index, place);
            let hovered = self.hover_tab == Some(index);
            draw_tab_background(
                &mut self.scene,
                &self.ctx.theme,
                rect,
                tab.color,
                index == self.active,
                false,
                hovered,
            );
            let badge = (tab.panes > 1).then(|| format!("{}", tab.panes));
            self.draw_tab(index, tab, rect, badge);
            // Hits go by where it belongs, so a drag doesn't chase it.
            if let Some(hit) = self.tab_hits.last_mut() {
                hit.0 = place;
            }
        }
        let Self { scene, ctx, new_tab_hit, .. } = self;
        let Ctx { text, theme, .. } = ctx;
        let px = 6.0 + tabs.len() as f32 * tab_width;
        let plus_rect = Rect::new(px, top + 5.0, 26.0, TAB_BAR_HEIGHT - 9.0);
        let over = plus_rect.contains(self.mouse.0, self.mouse.1);
        if over {
            scene.quad(Quad::new(plus_rect, theme.panel(HOVER_LIFT)).radius(6.0));
        }
        let ascent = text.ui_ascent(12.0);
        let baseline = (plus_rect.y + (plus_rect.h + ascent) / 2.0).round();
        let w = text.measure("+", UI, 15.0);
        let ink = if over { theme.text } else { theme.text_dim };
        text.draw_text(scene, "+", px + (plus_rect.w - w) / 2.0, baseline, UI, 15.0, ink);
        *new_tab_hit = plus_rect;
    }
}
