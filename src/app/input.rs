use super::*;

impl App {
    pub(super) fn ui_event(&mut self, event: UiEvent) {
        self.dirty = true;
        match event {
            UiEvent::Key(key) => {
                self.ctx.blink_epoch = Instant::now();
                self.key(key);
            }
            UiEvent::Resize { width, height, scale } => {
                if (width as f32, height as f32) != self.size.window || scale != self.size.scale {
                    crate::debug_log!("window: {width}x{height} at {scale}x");
                }
                self.size.window = (width as f32, height as f32);
                self.size.scale = scale;
                self.set_zoom(self.size.zoom, false);
            }
            UiEvent::Modifiers(mods) => self.modifiers_changed(mods),
            // Every event draws a frame; this one asks for nothing else.
            UiEvent::Redraw => {}
            UiEvent::Focus(focused) => {
                // CuteFish's Dark mode or accent may have changed meanwhile.
                if focused && platform::cutefish() {
                    self.apply_theme();
                }
                let now = Instant::now();
                self.focused = focused;
                self.ctx.blink_epoch = now;
                if let Some(id) = self.focused_id() {
                    let note = self.mark_note(id, now);
                    if let Some(pane) = self.panes.iter_mut().find(|p| p.id == id) {
                        pane.focus_changed(focused);
                        // Back from another app counts as coming back to the pane.
                        if focused {
                            pane.focus_gained(now, Some(recap_idle()), note);
                        } else {
                            pane.focus_lost(now);
                        }
                    }
                }
                self.dirty = true;
            }
            UiEvent::Close => {
                if !self.unsaved_blocks_quit() {
                    self.close_window()
                }
            }
            UiEvent::Quit => {
                // Another window quits the app; one with unsaved work stays.
                if !self.unsaved_blocks_quit() {
                    self.shut_down();
                    self.leave = Some(platform::close_window);
                }
            }
            UiEvent::Primary => {
                if !self.quitting {
                    self.primary = true;
                    self.save_tabs();
                }
            }
            UiEvent::Text(text) => {
                self.view.preedit.clear();
                self.ctx.blink_epoch = Instant::now();
                if let Some((field, selected)) = self.field_mut() {
                    if std::mem::take(selected) {
                        field.clear();
                    }
                    field.extend(text.chars().filter(|c| !c.is_control()));
                    self.dirty = true;
                    return;
                }
                if let Some(id) = self.focused_id() {
                    if let Some(pane) = self.panes.iter_mut().find(|p| p.id == id) {
                        pane.text_input(&text);
                    }
                }
            }
            UiEvent::Preedit(text) => self.view.preedit = text,
            UiEvent::Background(index) => self.set_background(index),
            UiEvent::Shell(index) => self.set_shell(index),
            UiEvent::Wheel { dy, at, precise, .. } => {
                let Point { x, y, .. } = self.size.unzoom().to(at);
                if self.prefs.strip == TabStrip::Left && self.tab_area().contains(x, y) {
                    self.scroll_sidebar(dy * if precise { 48.0 } else { SIDEBAR_ROW });
                } else if let Some((SETTINGS, _)) = self.pane_at(x, y) {
                    self.settings.page.wheel(dy, x, y);
                } else if let Some((id, rect)) = self.pane_at(x, y) {
                    let Self { panes, ctx, .. } = self;
                    if let Some(pane) = panes.iter_mut().find(|p| p.id == id) {
                        pane.wheel(ctx, dy, precise, x - rect.x, y - rect.y);
                    }
                }
            }
            UiEvent::MouseDown { at, buttons, clicks, mods } => {
                let Point { x, y, .. } = self.size.unzoom().to(at);
                self.mouse_down(x, y, buttons, clicks, mods)
            }
            UiEvent::MouseMoved { at, buttons } => {
                let Point { x, y, .. } = self.size.unzoom().to(at);
                self.mouse_moved(x, y, buttons)
            }
            UiEvent::MouseUp { at } => {
                let Point { x, y, .. } = self.size.unzoom().to(at);
                self.mouse_up(x, y)
            }
        }
    }
    /// A key: the keys file's binding for it, else the default.
    pub(super) fn key(&mut self, key: KeyEvent) {
        // Settings ▸ Keys waiting for keys takes them, shortcuts and all.
        if self.record_key(&key) {
            return;
        }
        if !self.is_renaming() && !self.is_editing_field() {
            if self.prefs.bindings.refresh() && !self.prefs.bindings.errors.is_empty() {
                let errors = &self.prefs.bindings.errors;
                self.ctx.show_toast(&format!("Keys file: {} not understood ({})", errors.len(), errors[0]));
            }
            if let Some(bind) = self.prefs.bindings.find(&key).cloned() {
                self.dirty = true;
                match bind {
                    Bind::Ignore => {}
                    Bind::Action(action) => self.run_action(action),
                    Bind::Text(text) => self.type_text(&text),
                }
                return;
            }
        }
        self.default_key(key);
    }
    /// A bound action: its default shortcut, sent past the bindings.
    pub(super) fn run_action(&mut self, action: &str) {
        match action {
            "quick_terminal" => platform::toggle_quick_terminal(),
            _ => {
                if let Some(event) = bindings::default_event(action) {
                    self.default_key(event);
                }
            }
        }
    }
    /// A `text:` binding: typed into the focused pane; a line end at the
    /// prompt runs the line.
    /// A `text:` binding: typed into the command editor, or sent to the
    /// running program byte for byte.
    pub(super) fn type_text(&mut self, bytes: &[u8]) {
        let Some(id) = self.focused_id() else { return };
        let Self { panes, ctx, .. } = self;
        let Some(pane) = panes.iter_mut().find(|p| p.id == id) else { return };
        let text = String::from_utf8_lossy(bytes);
        if pane.session.active().is_some() {
            pane.type_bytes(bytes);
        } else if pane.session.editor_active() {
            for (i, line) in text.split(['\r', '\n']).enumerate() {
                if i > 0 {
                    let enter = KeyEvent { named: Some(Named::Enter), mods: 0, raw_char: 13, bytes: vec![b'\r'] };
                    pane.key(ctx, enter);
                }
                pane.text_input(line);
            }
        } else {
            pane.text_input(&text);
        }
    }
    /// Window shortcuts (tabs, splits, font size); the rest go to the pane.
    pub(super) fn default_key(&mut self, key: KeyEvent) {
        if self.take_menu().is_some() && key.named == Some(Named::Escape) {
            return;
        }
        if key.named == Some(Named::Escape) {
            if self.settings.page.open.take().is_some() {
                self.dirty = true;
                return;
            }
            if let Some(offer) = self.update.as_mut().filter(|offer| offer.open) {
                offer.open = false;
                return;
            }
        }
        if self.rename_key(&key) || self.field_key(&key) {
            return;
        }
        let key = self.cutefish_command(key);
        let named = key.named;
        let several_tabs = self.tabs.len() > 1;
        if key.ctrl() && !key.cmd() {
            let handled = match named {
                Some(Named::Tab) => {
                    self.step_tab(if key.shift() { -1 } else { 1 });
                    true
                }
                Some(Named::PageUp) if several_tabs && !key.shift() => {
                    self.step_tab(-1);
                    true
                }
                Some(Named::PageDown) if several_tabs && !key.shift() => {
                    self.step_tab(1);
                    true
                }
                _ => false,
            };
            if handled {
                return;
            }
        }
        if key.cmd() && !key.ctrl() {
            let handled = match (named, key.base_char()) {
                (Some(Named::Left), _) if key.option() => {
                    self.focus_toward(-1.0, 0.0);
                    true
                }
                (Some(Named::Right), _) if key.option() => {
                    self.focus_toward(1.0, 0.0);
                    true
                }
                (Some(Named::Up), _) if key.option() => {
                    self.focus_toward(0.0, -1.0);
                    true
                }
                (Some(Named::Down), _) if key.option() => {
                    self.focus_toward(0.0, 1.0);
                    true
                }
                (Some(Named::Enter), _) if key.shift() => {
                    self.toggle_zen();
                    true
                }
                (Some(Named::Enter), _) => {
                    self.toggle_zoom();
                    true
                }
                (Some(Named::PageUp), _) => {
                    self.step_tab(-1);
                    true
                }
                (Some(Named::PageDown), _) => {
                    self.step_tab(1);
                    true
                }
                (_, Some('t')) if key.option() => {
                    self.open_browser(true);
                    true
                }
                (_, Some('b')) if key.option() => {
                    self.open_browser(false);
                    true
                }
                (_, Some('t')) => {
                    if let Err(error) = self.new_tab() {
                        self.ctx.show_toast(&error);
                    }
                    true
                }
                (_, Some('n')) => {
                    // Another window, its first tab where you are.
                    let cwd = self.focused_id().and_then(|id| self.panes.iter().find(|p| p.id == id));
                    platform::new_window(cwd.map(|pane| pane.session.cwd.clone()));
                    true
                }
                (_, Some('i')) if key.shift() => {
                    self.toggle_mark(self.tabs.active(), Mark::Important);
                    true
                }
                (_, Some('l')) if key.shift() => {
                    self.toggle_mark(self.tabs.active(), Mark::Later);
                    true
                }
                (_, Some('l')) => {
                    self.toggle_mark(self.tabs.active(), Mark::Waiting);
                    true
                }
                (_, Some('i')) => {
                    // "Where was I?" on demand.
                    if let Some(id) = self.focused_id() {
                        let now = Instant::now();
                        let note = self.mark_note(id, now);
                        if let Some(pane) = self.pane(id) {
                            pane.focus_gained(now, None, note);
                        }
                    }
                    true
                }
                (_, Some('b')) if key.shift() => {
                    self.set_extended(!self.prefs.extended);
                    true
                }
                (_, Some('b')) => {
                    self.toggle_tab_list();
                    true
                }
                (_, Some('\\')) => {
                    self.toggle_compact();
                    true
                }
                (_, Some('d')) => {
                    self.split(Axis::Row, false);
                    true
                }
                (_, Some('e')) => {
                    self.split(Axis::Column, key.shift());
                    true
                }
                (_, Some('w')) => {
                    if let Some(id) = self.focused_id() {
                        self.close_pane(id);
                    }
                    true
                }
                (_, Some('q')) => {
                    if !self.unsaved_blocks_quit() {
                        self.quit();
                    }
                    true
                }
                (_, Some(',')) => {
                    self.open_settings();
                    true
                }
                (_, Some('u')) => {
                    self.check_for_updates();
                    true
                }
                // Command+Shift+[ ] (macOS-style) moves between tabs.
                (_, Some('[' | '{')) if key.shift() => {
                    self.step_tab(-1);
                    true
                }
                (_, Some(']' | '}')) if key.shift() => {
                    self.step_tab(1);
                    true
                }
                (_, Some('[')) => {
                    self.cycle_focus(-1);
                    true
                }
                (_, Some(']')) => {
                    self.cycle_focus(1);
                    true
                }
                (_, Some('`' | '~')) => {
                    self.jump_to_needs(key.shift());
                    true
                }
                (_, Some(c @ '0'..='9')) if self.tab_digit(c as usize - '0' as usize) => true,
                (_, Some('=' | '+')) => {
                    self.step_font_size(1.0);
                    true
                }
                (_, Some('-')) => {
                    self.step_font_size(-1.0);
                    true
                }
                (_, Some('0')) => {
                    self.change_font_size(DEFAULT_FONT_SIZE);
                    true
                }
                _ => false,
            };
            if handled {
                return;
            }
        }
        let Some(id) = self.focused_id() else { return };
        // Typing in a tab set aside means it's being dealt with.
        if let Some(tab) = self.tabs.current_mut().filter(|tab| tab.mark.is_some_and(Mark::aside)) {
            tab.mark = None;
            self.save_tabs();
        }
        let Self { panes, ctx, .. } = self;
        if let Some(pane) = panes.iter_mut().find(|p| p.id == id) {
            pane.key(ctx, key);
        }
    }
    /// CuteFish's Command key reaches apps as Ctrl, so ⌘T arrives as Ctrl+T.
    /// Where no program would read it, it's the Temino shortcut: ⌘1–9 picks
    /// a tab anywhere, and at Temino's own command line the ⌘ keys its line
    /// editor leaves alone (T, N, V, F, B, comma, = - 0, [ ], \ and `) are
    /// shortcuts; ⌘C copies when text is selected and ⌘K clears an empty
    /// line. Everything else stays Ctrl, so Ctrl+C still interrupts and
    /// ⌃A/⌃E/⌃W… still edit; ⇧⌘ (Ctrl+Shift) shortcuts work everywhere.
    fn cutefish_command(&self, key: KeyEvent) -> KeyEvent {
        if !platform::cutefish() || !key.ctrl() || key.cmd() || key.shift() || key.option() || key.named.is_some() {
            return key;
        }
        let Some(c) = key.base_char() else { return key };
        let pane = self.focused_id().and_then(|id| self.panes.iter().find(|p| p.id == id));
        let at_prompt = pane.is_none_or(Pane::at_prompt);
        let selected = pane.is_some_and(Pane::has_selection);
        let empty = pane.is_none_or(Pane::line_is_empty);
        let command = command_on_cutefish(c, at_prompt, selected, empty);
        if !command {
            return key;
        }
        KeyEvent {
            mods: (key.mods & !platform::mods::CONTROL) | platform::mods::COMMAND,
            bytes: c.to_string().into_bytes(),
            ..key
        }
    }
    pub(super) fn mouse_down(&mut self, x: f32, y: f32, pressed: i32, clicks: i32, mods: u32) {
        // A click off the field being typed in ends it.
        let on_field = matches!(self.pane_at(x, y), Some((SETTINGS, _)))
            && matches!(self.settings.page.action_at(x, y), Some(Action::Edit(_)));
        if !on_field {
            self.finish_field();
        }
        // So does a click off the box a tab's name is typed in, keeping
        // the name, whatever else the click then does.
        let on_rename = self.is_renaming() && self.view.hits.rename_field.contains(x, y);
        if !on_rename {
            self.finish_rename();
        }
        let in_settings = matches!(self.pane_at(x, y), Some((SETTINGS, _)));
        let action = if in_settings { self.settings.page.action_at(x, y) } else { None };
        // A click anywhere but a shortcut stops waiting for keys.
        if self.recording_action().is_some() && !matches!(action, Some(Action::RecordKey(_))) {
            self.modal = Modal::None;
            self.dirty = true;
        }
        // A click off the open list closes it, and does nothing else.
        if self.settings.page.open.is_some() {
            let on_list = matches!(
                action,
                Some(
                    Action::PickTheme(_)
                        | Action::PickFont(_)
                        | Action::PickModel(_)
                        | Action::List(_)
                        | Action::Customize
                )
            );
            if !on_list {
                self.settings.page.open = None;
                self.dirty = true;
                return;
            }
        }
        if let Some(menu) = self.take_menu() {
            // A click anywhere else only closes the menu.
            if let Some(&(_, action)) = self.view.hits.menu_hits.iter().find(|(r, _)| r.contains(x, y)) {
                self.menu_action(menu.tab, action);
            } else if self.view.hits.menu_rect.contains(x, y) {
                self.modal = Modal::Menu(menu);
            }
            return;
        }
        if let Some((_, device, allow)) = self.view.hits.ask_hits.iter().find(|(r, _, _)| r.contains(x, y)).cloned() {
            crate::relay::decide(&device, allow);
            self.asks.retain(|(d, _, _)| *d != device);
            self.dirty = true;
            return;
        }
        if let Some(&(_, action)) = self.view.hits.update_hits.iter().find(|(r, _)| r.contains(x, y)) {
            self.update_action(action);
            return;
        }
        if self.view.hits.update_card.contains(x, y) {
            return;
        }
        // A click elsewhere puts the card away, and goes on to what it hit.
        if let Some(offer) = self.update.as_mut().filter(|offer| offer.open && !offer.installing) {
            offer.open = false;
        }
        // The sidebar's collapse button and the account button: in the
        // title bar on macOS, else at the sidebar's foot.
        if self.view.hits.collapse_hit.contains(x, y) {
            self.set_compact(!self.prefs.compact);
            return;
        }
        if self.view.hits.account_hit.contains(x, y) {
            let (x, y) = self.account_menu_at();
            let menu = TabMenu { tab: self.tabs.active_id(), x, y, kind: MenuKind::Account, opened: Instant::now() };
            self.open_modal(Modal::Menu(menu));
            self.dirty = true;
            return;
        }
        if self.sidebar_edge().contains(x, y) {
            self.pointer = Pointer::Sidebar;
            return;
        }
        if let Some((_, id, url)) = self.view.hits.server_hits.iter().find(|(r, _, _)| r.contains(x, y)).cloned() {
            // The link to a local server a pane runs: open it beside it.
            self.open_link(id, url);
            self.dirty = true;
            return;
        }
        // A pane's header goes to that pane; dragged, it moves the pane
        // (see pane_drag). An agent's header, or its extension, clicked,
        // opens or closes.
        let agent = self.view.hits.header_hits.iter().find(|(r, _)| r.contains(x, y)).map(|&(_, id)| id);
        if let Some(id) = agent.or_else(|| self.header_bar_at(x, y)) {
            if self.focused_id() != Some(id) {
                self.set_focus(id);
            }
            let drag = HeaderDrag { id, from: (x, y), dragging: false, toggles: agent.is_some(), target: None };
            self.pointer = Pointer::Header(drag);
            self.dirty = true;
            return;
        }
        // Control+click is the secondary click on macOS.
        let secondary =
            pressed & buttons::SECONDARY != 0 || (cfg!(target_os = "macos") && mods & platform::mods::CONTROL != 0);
        // Hit areas are last frame's: a tab closed since has none of its own
        // any more, and a press on where it was does nothing.
        let pane_hit = self.view.hits.pane_hits.iter().find(|(r, _, _)| r.contains(x, y)).copied();
        if let Some((_, tab_id, id)) = pane_hit {
            let Some(tab) = self.tabs.index_of(tab_id).filter(|&tab| self.tabs[tab].root.contains(id)) else { return };
            // A pane's line in the extended sidebar, or its agent header:
            // go to that pane. A right click on the line is the tab's, as
            // on the rest of its row: its menu.
            if tab != self.tabs.active() {
                self.switch_tab(tab);
            }
            if self.focused_id() != Some(id) {
                self.set_focus(id);
            }
            if secondary && self.tab_area().contains(x, y) {
                self.open_tab_menu(tab, x, y + 2.0);
                return;
            }
            if self.tab_area().contains(x, y) {
                self.pointer = Pointer::Tab { tab: tab_id, x, y, dragging: false };
            }
            return;
        }
        if self.tab_area().contains(x, y) {
            if let Some(&(_, tab)) = self.view.hits.close_hits.iter().find(|(r, _)| r.contains(x, y)) {
                if let Some(index) = self.tabs.index_of(tab) {
                    self.close_tab(index);
                }
            } else if let Some(&(_, tab)) = self.view.hits.tab_hits.iter().find(|(r, _)| r.contains(x, y)) {
                let Some(index) = self.tabs.index_of(tab) else { return };
                if secondary {
                    // The tab's menu opens at the pointer.
                    self.open_tab_menu(index, x, y + 2.0);
                } else if pressed & buttons::TERTIARY != 0 {
                    self.close_tab(index);
                } else if clicks == 2 && !on_rename {
                    self.start_rename(index);
                } else if !on_rename {
                    self.switch_tab(index);
                    self.pointer = Pointer::Tab { tab, x, y, dragging: false };
                }
            } else if self.view.hits.new_tab_hit.contains(x, y) {
                if let Err(error) = self.new_tab() {
                    self.ctx.show_toast(&error);
                }
            }
            return;
        }
        if let Some(divider) = self.view.hits.dividers.iter().find(|d| d.grab_area().contains(x, y)) {
            // A double click gives the panes it sits between the same room:
            // two panes meet in the middle, three in a row get a third each.
            if clicks >= 2 {
                let path = divider.path.clone();
                self.tabs.active_mut().root.even_out(&path);
                self.relayout();
                return;
            }
            self.pointer = Pointer::Divider(divider.clone());
            return;
        }
        let Some((id, rect)) = self.pane_at(x, y) else { return };
        if id == SETTINGS {
            if let Some(action) = self.settings.page.action_at(x, y) {
                self.settings_action(action);
            }
            return;
        }
        if self.focused_id() != Some(id) {
            self.set_focus(id);
        }
        // A right click (Control+click on macOS) opens the pane's menu,
        // unless the program takes the mouse itself.
        let secondary =
            pressed & buttons::SECONDARY != 0 || (cfg!(target_os = "macos") && mods & platform::mods::CONTROL != 0);
        let reports = self.panes.iter().find(|p| p.id == id).is_some_and(|p| p.reports_mouse());
        if secondary && !(reports && mods & platform::mods::SHIFT == 0) {
            self.finish_rename();
            let menu = TabMenu { tab: self.tabs.active_id(), x, y, kind: MenuKind::Pane, opened: Instant::now() };
            self.open_modal(Modal::Menu(menu));
            return;
        }
        self.pointer = Pointer::Pane(id);
        let Self { panes, ctx, .. } = self;
        if let Some(pane) = panes.iter_mut().find(|p| p.id == id) {
            pane.mouse_down(ctx, x - rect.x, y - rect.y, pressed, clicks, mods);
        }
    }
    /// Option pressed while dragging a divider turns its split, side by side
    /// to stacked and back, the way Option turns a guide being dragged in
    /// Photoshop; the divider then follows the pointer the new way.
    pub(super) fn modifiers_changed(&mut self, mods: u32) {
        let pressed = mods & platform::mods::OPTION != 0 && self.held & platform::mods::OPTION == 0;
        if self.open_menu().is_some() && (mods ^ self.held) & platform::mods::OPTION != 0 {
            // The menu's colors swap to their alternates while Option is held.
            self.dirty = true;
        }
        self.held = mods;
        if !pressed {
            return;
        }
        let Pointer::Divider(divider) = &mut self.pointer else { return };
        let axis = if divider.axis == Axis::Row { Axis::Column } else { Axis::Row };
        divider.axis = axis;
        let path = divider.path.clone();
        if let Some(Node::Split { axis: a, .. }) = self.tabs.active_mut().root.at_path(&path) {
            *a = axis;
        }
        self.set_cursor(if axis == Axis::Row { Cursor::ResizeColumn } else { Cursor::ResizeRow });
        let (x, y) = self.mouse;
        self.mouse_moved(x, y, buttons::PRIMARY);
        self.relayout();
        self.save_tabs();
    }
    pub(super) fn mouse_moved(&mut self, x: f32, y: f32, pressed: i32) {
        let edge_hover = |px, py| {
            self.sidebar_edge().contains(px, py)
                || self.view.hits.dividers.iter().any(|d| d.grab_area().contains(px, py))
                || self.view.hits.collapse_hit.contains(px, py)
                || self.view.hits.account_hit.contains(px, py)
        };
        if edge_hover(self.mouse.0, self.mouse.1) || edge_hover(x, y) {
            self.dirty = true;
        }
        self.mouse = (x, y);
        // A choice under the pointer previews, and one left stops (see `preview`).
        let previewable = matches!(self.pane_at(x, y), Some((SETTINGS, _)))
            && self
                .settings
                .page
                .action_at(x, y)
                .and_then(|a| settings::Preview::of(a, self.settings.page.open))
                .is_some();
        if previewable || self.settings.previewing.is_some() || self.settings.page.open.is_some() {
            self.dirty = true;
        }
        if !self.view.hits.update_hits.is_empty() {
            // The pill and the card's buttons light up under the pointer.
            self.dirty = true;
            if self.view.hits.update_card.contains(x, y)
                || self.view.hits.update_hits.iter().any(|(r, _)| r.contains(x, y))
            {
                self.set_cursor(Cursor::Arrow);
                return;
            }
        }
        if let Pointer::Tab { tab, x: x0, y: y0, dragging } = self.pointer {
            // The tab pressed on may have closed under the press (its shell
            // exited, a phone closed it): then there's nothing to drag.
            let index = self.tabs.index_of(tab);
            if pressed == 0 || index.is_none() {
                self.pointer = Pointer::Idle;
            } else if let Some(index) = index {
                let dragging = dragging || (x - x0).abs().max((y - y0).abs()) > DRAG_SLOP;
                if dragging {
                    if let Some(to) = self.tab_slot_at(x, y).filter(|&to| to != index) {
                        self.move_tab(index, to);
                    }
                    self.set_cursor(Cursor::Arrow);
                }
                self.pointer = Pointer::Tab { tab, x: x0, y: y0, dragging };
                return;
            }
        }
        if matches!(self.pointer, Pointer::Header(_)) {
            if pressed != 0 {
                self.header_dragged(x, y);
                return;
            }
            self.pointer = Pointer::Idle;
        }
        let hover = self.view.hits.tab_hits.iter().find(|(r, _)| r.contains(x, y)).map(|&(_, tab)| tab);
        if hover != self.view.hover_tab {
            self.dirty = true;
            self.view.hover_at = Instant::now();
        }
        self.view.hover_tab = hover;
        match &self.pointer {
            Pointer::Divider(divider) if pressed != 0 => {
                let divider = divider.clone();
                let parent = divider.parent;
                let ratio = match divider.axis {
                    Axis::Row => (x - parent.x) / parent.w,
                    Axis::Column => (y - parent.y) / parent.h,
                };
                let extent = if divider.axis == Axis::Row { parent.w } else { parent.h };
                let low = (MIN_PANE / extent).min(0.5);
                let ratio = ratio.clamp(low, 1.0 - low);
                let ratio = if ((ratio - 0.5) * extent).abs() < MIDDLE_SNAP { 0.5 } else { ratio };
                let tab = self.tabs.active_mut();
                if let Some(Node::Split { ratio: r, .. }) = tab.root.at_path(&divider.path) {
                    *r = ratio;
                }
                self.relayout();
                return;
            }
            Pointer::Sidebar if pressed != 0 => {
                self.prefs.compact = x < SIDEBAR_SNAP;
                if !self.prefs.compact {
                    self.prefs.sidebar_width = sidebar_drag_width(x, self.size.width);
                }
                self.set_cursor(Cursor::ResizeColumn);
                self.relayout();
                return;
            }
            Pointer::Pane(id) if pressed != 0 => {
                let id = *id;
                let Self { panes, ctx, .. } = self;
                if let Some(pane) = panes.iter_mut().find(|p| p.id == id) {
                    let (ox, oy) = (pane.rect.x, pane.rect.y);
                    pane.mouse_moved(ctx, x - ox, y - oy, pressed);
                }
                return;
            }
            _ => {}
        }
        // Only the pane under the pointer underlines a link.
        let over_chrome = self.sidebar_edge().contains(x, y)
            || self.tab_area().contains(x, y)
            || self.view.hits.dividers.iter().any(|d| d.grab_area().contains(x, y));
        let hovered = self.pane_at(x, y).map(|(id, _)| id).filter(|_| !over_chrome);
        for pane in self.panes.iter_mut().filter(|pane| Some(pane.id) != hovered) {
            pane.pointer_left();
        }
        if self.sidebar_edge().contains(x, y) {
            self.set_cursor(Cursor::ResizeColumn);
            return;
        }
        if self.tab_area().contains(x, y) {
            self.set_cursor(Cursor::Arrow);
            // The collapse button and compact rows' titles follow the pointer.
            self.dirty = true;
            return;
        }
        if let Some(divider) = self.view.hits.dividers.iter().find(|d| d.grab_area().contains(x, y)) {
            let cursor = if divider.axis == Axis::Row { Cursor::ResizeColumn } else { Cursor::ResizeRow };
            self.set_cursor(cursor);
            return;
        }
        let server = self.view.hits.server_hits.iter().find(|(r, _, _)| r.contains(x, y)).map(|&(_, id, _)| id);
        if server != self.view.server_hover {
            self.view.server_hover = server;
            self.dirty = true;
        }
        if server.is_some() {
            self.set_cursor(Cursor::Link);
            return;
        }
        let header = self.view.hits.header_hits.iter().find(|(r, _)| r.contains(x, y)).map(|&(_, id)| id);
        if header != self.view.header_hover {
            // The header's toggle lights up under the pointer.
            self.view.header_hover = header;
            self.dirty = true;
        }
        if header.is_some() {
            self.set_cursor(Cursor::Arrow);
            return;
        }
        let Some((id, rect)) = self.pane_at(x, y) else { return };
        if id == SETTINGS {
            // Hover highlights follow the pointer.
            self.set_cursor(Cursor::Arrow);
            self.dirty = true;
            return;
        }
        let Self { panes, ctx, .. } = self;
        let cursor = panes.iter_mut().find(|p| p.id == id).map(|pane| pane.mouse_moved(ctx, x - rect.x, y - rect.y, 0));
        if let Some(cursor) = cursor {
            self.set_cursor(cursor);
        }
    }
    /// Scrolls the sidebar's list `dy` points down (up when negative).
    fn scroll_sidebar(&mut self, dy: f32) {
        let scroll = (self.view.sidebar_scroll + dy).clamp(0.0, self.view.sidebar_scroll_max);
        if scroll != self.view.sidebar_scroll {
            self.view.sidebar_scroll = scroll;
            // The row under the pointer is a different one now.
            self.view.hover_tab = None;
            self.dirty = true;
        }
    }
    pub(super) fn mouse_up(&mut self, x: f32, y: f32) {
        let pointer = std::mem::replace(&mut self.pointer, Pointer::Idle);
        if matches!(pointer, Pointer::Tab { dragging: true, .. } | Pointer::Divider(_)) {
            self.save_tabs();
        }
        if matches!(pointer, Pointer::Sidebar) {
            self.save_sidebar();
        }
        let pointer = match pointer {
            Pointer::Header(drag) => return self.header_released(drag),
            pointer => pointer,
        };
        if let Pointer::Pane(id) = pointer {
            let Self { panes, ctx, .. } = self;
            let mut link = None;
            if let Some(pane) = panes.iter_mut().find(|p| p.id == id) {
                let (ox, oy) = (pane.rect.x, pane.rect.y);
                pane.mouse_up(ctx, x - ox, y - oy);
                link = pane.clicked_link.take();
            }
            if let Some(url) = link {
                self.open_link(id, url);
            }
        }
    }
    /// The input method's composition, over the text at the cursor, underlined.
    pub(super) fn draw_preedit(&mut self) {
        let Some(caret) = self.scene.caret else { return };
        if self.view.preedit.is_empty() {
            return;
        }
        let Self { scene, ctx, view: View { preedit, .. }, .. } = self;
        let cell = ctx.text.cell;
        let width = Cells::of(preedit).in_points(cell.width);
        scene.set_origin(0.0, 0.0);
        scene.set_layer(LAYER_OVERLAY);
        scene.fill(Rect::new(caret.x, caret.y, width, cell.height), ctx.theme.background);
        let mut x = caret.x;
        for (piece, span) in pieces(preedit) {
            ctx.text.draw_piece(scene, piece, x, caret.y, crate::text::Style::default(), ctx.theme.text, span);
            x += span.in_points(cell.width);
        }
        scene.fill(Rect::new(caret.x, caret.y + cell.height - 2.0, width, 1.0), ctx.theme.text);
        scene.set_layer(LAYER_CONTENT);
    }
    /// Tells the platform where the cursor is, so an input method's
    /// candidate window opens beside it.
    pub(super) fn report_caret(&mut self) {
        let Some(caret) = self.scene.caret else { return };
        // Back from layout to the window's points, which the platform takes.
        let zoom = self.size.unzoom().inverse();
        let top = zoom.to(Point::new(caret.x, caret.y));
        let at = [top.x as i32, top.y as i32, zoom.length(caret.h) as i32];
        if self.view.caret_sent != Some(at) {
            self.view.caret_sent = Some(at);
            platform::set_text_caret(at[0], at[1], at[2]);
        }
    }
}

/// Whether Ctrl+`c` on CuteFish is ⌘`c`, the Temino shortcut (see
/// cutefish_command): ⌘1–9 anywhere; at the command line, the keys the line
/// editor doesn't use, ⌘C with text selected and ⌘K on an empty line.
fn command_on_cutefish(c: char, at_prompt: bool, selected: bool, empty_line: bool) -> bool {
    match c {
        '1'..='9' => true,
        't' | 'n' | 'v' | 'f' | 'b' | ',' | '=' | '+' | '-' | '0' | '[' | ']' | '\\' | '`' => at_prompt,
        'c' => at_prompt && selected,
        'k' => at_prompt && empty_line,
        _ => false,
    }
}

#[cfg(test)]
mod cutefish_tests {
    use super::command_on_cutefish;

    #[test]
    fn cutefish_command_keys_leave_programs_and_line_editing_alone() {
        // At the prompt: shortcuts the line editor doesn't use.
        for c in ['t', 'n', 'v', 'f', ',', '=', '-', '0', '[', ']'] {
            assert!(command_on_cutefish(c, true, false, false), "{c}");
            // A running program gets them as Ctrl.
            assert!(!command_on_cutefish(c, false, false, true), "{c}");
        }
        // Line editing and the shell's own keys stay Ctrl.
        for c in ['a', 'e', 'u', 'w', 'd', 'r', 'l', 'z', 'g'] {
            assert!(!command_on_cutefish(c, true, true, true), "{c}");
        }
        // Ctrl+C copies only a selection at the prompt; it always interrupts a program.
        assert!(command_on_cutefish('c', true, true, false));
        assert!(!command_on_cutefish('c', true, false, false));
        assert!(!command_on_cutefish('c', false, true, false));
        // ⌘K clears, but Ctrl+K still kills to the line's end when there's text.
        assert!(command_on_cutefish('k', true, false, true));
        assert!(!command_on_cutefish('k', true, false, false));
        // Tabs by number from anywhere.
        assert!(command_on_cutefish('3', false, false, false));
    }
}
