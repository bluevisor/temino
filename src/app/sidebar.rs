use super::*;

fn row_height(tab: &TabView, compact: bool) -> f32 {
    if compact {
        return SIDEBAR_ROW;
    }
    let meta = if (tab.panes > 1 && tab.lines.is_empty()) || tab.mark.is_some() { SIDEBAR_META } else { 0.0 };
    let extra = if tab.lines.is_empty() { 0.0 } else { tab.lines.len() as f32 * SIDEBAR_LINE + 6.0 };
    SIDEBAR_ROW - meta / 2.0 + (meta - 2.0).max(0.0) + extra
}

fn clipped(rect: Rect, clip: Rect) -> Rect {
    let (x, y) = (rect.x.max(clip.x), rect.y.max(clip.y));
    Rect::new(x, y, (rect.right().min(clip.right()) - x).max(0.0), (rect.bottom().min(clip.bottom()) - y).max(0.0))
}

fn reveal_scroll(scroll: f32, top: f32, height: f32, view: f32, content: f32) -> f32 {
    let scroll = if top < scroll || height > view {
        top
    } else if top + height > scroll + view {
        top + height - view
    } else {
        scroll
    };
    scroll.clamp(0.0, (content - view).max(0.0))
}

impl App {
    pub(super) fn sidebar_list_area(&self) -> Rect {
        let area = self.tab_area();
        let reserved = if self.compact { 130.0 } else { 94.0 };
        Rect::new(6.0, area.y + 8.0, (area.w - 13.0).max(0.0), (area.h - reserved - 8.0).max(0.0))
    }

    pub(super) fn scroll_sidebar(&mut self, dy: f32) {
        let most = (self.sidebar_content - self.sidebar_list_area().h).max(0.0);
        self.sidebar_scroll = (self.sidebar_scroll + dy).clamp(0.0, most);
        self.sidebar_reveal = false;
        self.hover_tab = None;
        self.dirty = true;
    }

    pub(super) fn drag_sidebar_scroll(&mut self, y: f32, grab: f32) {
        let travel = self.sidebar_track.h - self.sidebar_thumb.h;
        if travel > 0.0 {
            let fraction = ((y - grab - self.sidebar_track.y) / travel).clamp(0.0, 1.0);
            self.sidebar_scroll = fraction * (self.sidebar_content - self.sidebar_list_area().h).max(0.0);
            self.sidebar_reveal = false;
            self.dirty = true;
        }
    }

    /// The tabs as a list down the left side.
    pub(super) fn draw_tab_sidebar(&mut self, tabs: &[TabView]) {
        let area = self.tab_area();
        let theme = &self.ctx.theme;
        self.scene.fill(area, theme.panel(SURFACE_LIFT / 2.0));
        let edge = if self.sidebar_edge().contains(self.mouse.0, self.mouse.1) {
            theme.accent.alpha(0.65)
        } else {
            theme.divider
        };
        self.scene.fill(Rect::new(area.right() - 1.0, area.y, 1.0, area.h), edge);
        let list = self.sidebar_list_area();
        self.sidebar_content = (tabs.iter().map(|tab| row_height(tab, self.compact) + 4.0).sum::<f32>() - 4.0).max(0.0);
        self.sidebar_scroll = self.sidebar_scroll.clamp(0.0, (self.sidebar_content - list.h).max(0.0));
        if std::mem::take(&mut self.sidebar_reveal) {
            let top = tabs.iter().take(self.active).map(|tab| row_height(tab, self.compact) + 4.0).sum();
            if let Some(tab) = tabs.get(self.active) {
                self.sidebar_scroll = reveal_scroll(
                    self.sidebar_scroll,
                    top,
                    row_height(tab, self.compact),
                    list.h,
                    self.sidebar_content,
                );
            }
        }
        self.scene.push_clip(list);
        let (tab_start, close_start, pane_start) = (self.tab_hits.len(), self.close_hits.len(), self.pane_hits.len());
        let dragged = match self.pointer {
            Pointer::Tab { index, dragging: true, .. } => Some(index),
            _ => None,
        };
        let mut y = list.y - self.sidebar_scroll;
        for (index, tab) in tabs.iter().enumerate() {
            let place = Rect::new(6.0, y, area.w - 13.0, SIDEBAR_ROW);
            let height = row_height(tab, self.compact);
            y += height + 4.0;
            if place.y + height <= list.y || place.y >= list.bottom() {
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.shown = None;
                    tab.slide = None;
                }
                continue;
            }
            let rect = self.slid(index, place);
            if self.compact {
                self.draw_compact_tab(index, tab, rect, dragged == Some(index));
                if let Some(hit) = self.tab_hits.last_mut() {
                    hit.0 = place;
                }
                continue;
            }
            // The pane count (where the pane lines don't show the panes)
            // and the mark go on a line under the title; the title moves
            // up to make room.
            let count = (tab.panes > 1 && tab.lines.is_empty()).then(|| format!("{} panes", tab.panes));
            let meta = if count.is_some() || tab.mark.is_some() { SIDEBAR_META } else { 0.0 };
            let rect = Rect::new(rect.x, rect.y, rect.w, rect.h - meta / 2.0);
            let extra = if tab.lines.is_empty() { 0.0 } else { tab.lines.len() as f32 * SIDEBAR_LINE + 6.0 };
            let under = if meta > 0.0 { meta - 2.0 } else { 0.0 };
            let row = Rect::new(rect.x, rect.y, rect.w, rect.h + under + extra);
            draw_tab_background(
                &mut self.scene,
                &self.ctx.theme,
                row,
                tab.color,
                index == self.active,
                dragged == Some(index),
                self.hover_tab == Some(index) && dragged.is_none(),
            );
            self.draw_tab(index, tab, rect, None);
            if let Some(hit) = self.tab_hits.last_mut() {
                hit.0 = Rect::new(place.x, place.y, row.w, row.h);
            }
            let below = rect.bottom() - 6.0;
            if meta > 0.0 {
                self.draw_tab_meta(tab, count.as_deref(), Rect::new(rect.x, below, rect.w, meta));
            }
            self.draw_pane_lines(index, tab, Rect::new(rect.x, below + meta + 2.0, rect.w, extra));
        }
        // Hidden rows must stop accepting clicks where the footer is drawn.
        for (hit, _) in &mut self.tab_hits[tab_start..] {
            *hit = clipped(*hit, list);
        }
        for (hit, _) in &mut self.close_hits[close_start..] {
            *hit = clipped(*hit, list);
        }
        for (hit, _, _) in &mut self.pane_hits[pane_start..] {
            *hit = clipped(*hit, list);
        }
        self.scene.pop_clip();
        self.scene.push_clip(Rect::new(0.0, area.y, area.w - 1.0, area.h));
        if self.sidebar_content > list.h && list.h > 0.0 {
            let h = (list.h * list.h / self.sidebar_content).max(28.0).min(list.h);
            let top = list.y + self.sidebar_scroll / (self.sidebar_content - list.h) * (list.h - h);
            self.sidebar_track = Rect::new(area.w - 11.0, list.y, 6.0, list.h);
            self.sidebar_thumb = Rect::new(area.w - 9.0, top, 3.0, h);
            let over = self.sidebar_track.contains(self.mouse.0, self.mouse.1)
                || matches!(self.pointer, Pointer::SidebarScroll(_));
            self.scene.quad(
                Quad::new(self.sidebar_thumb, self.ctx.theme.text_faint.alpha(if over { 0.8 } else { 0.35 }))
                    .radius(1.5),
            );
        }
        let who = account_info();
        let menu_open = self.tab_menu.as_ref().is_some_and(|menu| menu.kind == MenuKind::Account);
        let Self { scene, ctx, new_tab_hit, .. } = self;
        let Ctx { text, theme, .. } = ctx;
        let plus_y = (list.y + self.sidebar_content + 4.0).min(list.bottom() + 4.0);
        let plus = Rect::new(6.0, plus_y, area.w - 13.0, SIDEBAR_ROW);
        let ascent = text.ui_ascent(SIDEBAR_FONT);
        let baseline = (plus.y + (plus.h + ascent * 0.72) / 2.0).round();
        // Lit under the pointer, like the rows above it. The plus sits where
        // their numbers do, the label where their titles do, and the
        // shortcut at the far end.
        let over = plus.contains(self.mouse.0, self.mouse.1) && matches!(self.pointer, Pointer::Idle);
        if over {
            scene.quad(Quad::new(plus, theme.panel(HOVER_LIFT)).radius(6.0));
        }
        let ink = if over { theme.text_dim } else { theme.text_faint };
        let w = text.measure("+", UI, 15.0);
        if self.compact {
            text.draw_text(scene, "+", plus.x + (plus.w - w) / 2.0, baseline, UI, 15.0, ink);
        } else {
            text.draw_text(scene, "+", plus.x + 10.0 + (22.0 - w) / 2.0, baseline, UI, 15.0, ink);
            let label_x = plus.x + 10.0 + 22.0 + 8.0;
            let label_w = text.draw_text(scene, "New tab", label_x, baseline, UI, SIDEBAR_FONT, ink);
            let keys = platform::shortcut("T");
            let keys_w = text.measure(&keys, UI, 11.5);
            let keys_x = plus.right() - 10.0 - keys_w;
            if keys_x > label_x + label_w + 12.0 {
                text.draw_text(scene, &keys, keys_x, baseline, UI, 11.5, theme.text_faint);
            }
        }
        *new_tab_hit = plus;
        // The foot: the account button in the corner, and the button
        // that collapses to compact at the other end (above it when
        // compact, as it expands back).
        let foot = area.bottom() - 40.0;
        let divider_y = foot - if self.compact { 44.0 } else { 8.0 };
        scene.fill(Rect::new(10.0, divider_y, (area.w - 21.0).max(0.0), 1.0), theme.divider);
        let (account, collapse) = if self.compact {
            let x = (area.w - 1.0 - 32.0) / 2.0;
            (Rect::new(x, foot, 32.0, 32.0), Rect::new(x, foot - 36.0, 32.0, 32.0))
        } else {
            (
                Rect::new(6.0, foot, (area.w - 51.0).max(32.0), 32.0),
                Rect::new(area.w - 1.0 - 6.0 - 32.0, foot, 32.0, 32.0),
            )
        };
        if account.contains(self.mouse.0, self.mouse.1) || menu_open {
            scene.quad(Quad::new(account, theme.panel(HOVER_LIFT)).radius(6.0));
        }
        let face = Rect::new(account.x + 5.0, account.y + 5.0, 22.0, 22.0);
        draw_account_face(scene, text, theme, face, who.as_ref());
        if !self.compact {
            let name = who.as_ref().map_or("Sign in", |who| who.0.trim());
            let name = if name.is_empty() { "Account" } else { name };
            let label = text.elide(name, UI, 12.5, (account.w - 40.0).max(0.0));
            let baseline = (account.y + account.h / 2.0 + text.ui_ascent(12.5) * 0.36).round();
            text.draw_text(scene, &label, face.right() + 8.0, baseline, UI, 12.5, theme.text_dim);
        }
        self.account_hit = account;
        let over = collapse.contains(self.mouse.0, self.mouse.1);
        if over {
            scene.quad(Quad::new(collapse, theme.panel(HOVER_LIFT)).radius(6.0));
        }
        draw_sidebar_icon(scene, collapse, if over { theme.text_dim } else { theme.text_faint });
        self.collapse_hit = collapse;
        scene.pop_clip();
        self.draw_tab_hint(tabs);
    }
    /// A sidebar row's line under its title, lined up with it: how many
    /// panes, and the mark's chip.
    pub(super) fn draw_tab_meta(&mut self, tab: &TabView, count: Option<&str>, area: Rect) {
        let Self { scene, ctx, .. } = self;
        let Ctx { text, theme, .. } = ctx;
        let mut x = area.x + 10.0 + 22.0 + 8.0;
        let cy = area.y + area.h / 2.0;
        if let Some(count) = count {
            let baseline = (cy + text.ui_ascent(11.0) * 0.36).round();
            text.draw_text(scene, count, x, baseline, UI, 11.0, theme.text_faint);
            x += text.measure(count, UI, 11.0) + 8.0;
        }
        if let Some(mark) = tab.mark {
            let ink = mark.color(theme);
            let w = text.measure(mark.label(), UI_BOLD, 10.0) + 12.0;
            let chip = Rect::new(x, cy - 7.5, w, 15.0);
            scene.quad(Quad::new(chip, ink.alpha(0.16)).radius(7.5).border(1.0, ink.alpha(0.45)));
            let baseline = (cy + text.ui_ascent(10.0) * 0.36).round();
            text.draw_text(scene, mark.label(), chip.x + 6.0, baseline, UI_BOLD, 10.0, ink);
        }
    }
    /// The extended sidebar's lines under a tab's title, one per pane:
    /// a dot for what it's doing, then what that is.
    pub(super) fn draw_pane_lines(&mut self, index: usize, tab: &TabView, area: Rect) {
        let t = self.ctx.blink_epoch.elapsed().as_secs_f32();
        let focus = self.tabs.get(index).map(|tab| tab.focus);
        let Self { scene, ctx, pane_hits, .. } = self;
        let Ctx { text, theme, .. } = ctx;
        let font = 11.5;
        let ascent = text.ui_ascent(font);
        for (i, line) in tab.lines.iter().enumerate() {
            let rect = Rect::new(area.x, area.y + i as f32 * SIDEBAR_LINE, area.w, SIDEBAR_LINE);
            let cy = rect.y + rect.h / 2.0;
            let dot = Rect::new(rect.x + 16.0, cy - 3.0, 6.0, 6.0);
            let color = match line.agent {
                Some(state) => agent_color(theme, state, t),
                None if line.busy => theme.accent.alpha(0.7),
                None if line.failed => theme.error.alpha(0.85),
                None => theme.text_faint.alpha(0.5),
            };
            scene.quad(Quad::new(dot, color).radius(3.0));
            let x = rect.x + 30.0;
            let baseline = (cy + ascent * 0.36).round();
            let ink = if Some(line.id) == focus && tab.panes > 1 { theme.text } else { theme.text_dim };
            let room = (rect.right() - 8.0 - x).max(0.0);
            let shown = text.elide(&line.text, UI, font, room);
            text.draw_text(scene, &shown, x, baseline, UI, font, ink);
            pane_hits.push((rect, index, line.id));
        }
    }
    /// A compact sidebar row: the tab's number on its background.
    pub(super) fn draw_compact_tab(&mut self, index: usize, tab: &TabView, rect: Rect, dragged: bool) {
        let Self { scene, ctx, tab_hits, .. } = self;
        let Ctx { text, theme, blink_epoch, .. } = ctx;
        let current = index == self.active;
        draw_tab_background(scene, theme, rect, tab.color, current, dragged, self.hover_tab == Some(index));
        let center = (rect.x + rect.w / 2.0 + 1.0, rect.y + rect.h / 2.0);
        let t = blink_epoch.elapsed().as_secs_f32();
        draw_tab_number(scene, text, theme, index, center, 24.0, tab.agent, tab.done_for, t);
        if let Some(mark) = tab.mark {
            let dot = Rect::new(rect.right() - 9.0, rect.y + 3.0, 6.0, 6.0);
            scene.quad(Quad::new(dot, mark.color(theme)).radius(3.0));
        }
        tab_hits.push((rect, index));
    }
    /// Quiet, delayed labels reveal icon actions, shortcuts and tab titles.
    pub(super) fn draw_tab_hint(&mut self, tabs: &[TabView]) {
        // An open menu would sit under the hint.
        if !matches!(self.pointer, Pointer::Idle) || self.tab_menu.is_some() {
            return;
        }
        let (mx, my) = self.mouse;
        let (row, title) = if let Some(&(row, _)) = self.close_hits.iter().find(|(r, _)| r.contains(mx, my)) {
            (row, format!("Close tab · {}", platform::shortcut("W")))
        } else if self.collapse_hit.contains(mx, my) {
            (self.collapse_hit, if self.compact { "Expand sidebar" } else { "Collapse sidebar" }.to_owned())
        } else if self.account_hit.contains(mx, my) {
            (self.account_hit, "Account and settings".to_owned())
        } else if self.new_tab_hit.contains(mx, my) {
            (self.new_tab_hit, format!("New tab · {}", platform::shortcut("T")))
        } else {
            let Some(&(row, index)) = self.tab_hits.iter().find(|(r, _)| r.contains(mx, my)) else { return };
            let Some(tab) = tabs.get(index) else { return };
            if tab.editing.is_some() {
                return;
            }
            let title = if self.compact {
                match tab.agent {
                    Some(agent) => format!("{} · {}", agent.label(), tab.title),
                    None => tab.title.clone(),
                }
            } else if self.ctx.text.measure(&tab.title, UI, SIDEBAR_FONT) > row.w - 76.0 {
                tab.title.clone()
            } else if !tab.path.is_empty() && tab.path != tab.title {
                tab.path.clone()
            } else {
                return;
            };
            (row, title)
        };
        let at = self.hover_at + TAB_HINT_DELAY;
        if Instant::now() < at {
            self.animation_at = Some(self.animation_at.map_or(at, |a| a.min(at)));
            return;
        }
        let Self { scene, ctx, .. } = self;
        let Ctx { text, theme, .. } = ctx;
        scene.set_layer(LAYER_OVERLAY);
        let w = (text.measure(&title, UI, 12.0) + 20.0).min(440.0).min((self.width - 8.0).max(24.0));
        let title = text.elide(&title, UI, 12.0, (w - 20.0).max(0.0));
        // Beside the row, but kept in the window the way the menus are:
        // a tab at the right edge (the top strip's last ones) would
        // otherwise push the hint off-screen.
        let edge = if self.strip == TabStrip::Left { self.sidebar_width.min(self.width / 2.0) } else { row.right() };
        let edge = if self.compact && self.strip == TabStrip::Left { SIDEBAR_COMPACT } else { edge };
        let x = (edge + 8.0).min((self.width - w - 4.0).max(4.0));
        let y = (row.y + (row.h - 28.0) / 2.0).clamp(4.0, (self.height - 32.0).max(4.0));
        let label = Rect::new(x, y, w, 28.0);
        scene.shadow(label, theme.shadow(0.5), 8.0, 6.0);
        scene.quad(Quad::new(label, theme.raised).radius(6.0).border(1.0, theme.divider));
        scene.push_clip(label.inset(8.0, 0.0));
        let baseline = (label.y + (label.h + text.ui_ascent(12.0) * 0.72) / 2.0).round();
        text.draw_text(scene, &title, label.x + 10.0, baseline, UI, 12.0, theme.text);
        scene.pop_clip();
        scene.set_layer(LAYER_CONTENT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_tabs_reveals_the_whole_row_without_unnecessary_scrolling() {
        assert_eq!(reveal_scroll(80.0, 120.0, 60.0, 200.0, 800.0), 80.0);
        assert_eq!(reveal_scroll(80.0, 40.0, 60.0, 200.0, 800.0), 40.0);
        assert_eq!(reveal_scroll(80.0, 260.0, 60.0, 200.0, 800.0), 120.0);
        assert_eq!(reveal_scroll(0.0, 700.0, 100.0, 200.0, 800.0), 600.0);
        // An extended row taller than the viewport starts at its title.
        assert_eq!(reveal_scroll(0.0, 250.0, 300.0, 200.0, 800.0), 250.0);
        assert_eq!(reveal_scroll(80.0, 0.0, 40.0, 200.0, 40.0), 0.0);
    }

    #[test]
    fn clipped_rows_do_not_steal_footer_or_titlebar_clicks() {
        let list = Rect::new(6.0, 48.0, 180.0, 200.0);
        let lower = clipped(Rect::new(6.0, 230.0, 180.0, 56.0), list);
        assert!(lower.contains(20.0, 240.0));
        assert!(!lower.contains(20.0, 260.0));
        let upper = clipped(Rect::new(6.0, 20.0, 180.0, 56.0), list);
        assert!(!upper.contains(20.0, 40.0));
        assert!(upper.contains(20.0, 60.0));
        let hidden = clipped(Rect::new(6.0, 260.0, 180.0, 56.0), list);
        assert_eq!(hidden.h, 0.0);
        assert!(!hidden.contains(20.0, 260.0));
    }
}
