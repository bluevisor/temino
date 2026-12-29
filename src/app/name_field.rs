//! The box a tab's or a pane's name is typed in, on its row in the tab
//! list: a one-line text field over the command editor's own caret,
//! selection and undo, so the same keys and clicks edit a name as edit a
//! command.

use super::*;
use crate::editor::Editor;
use crate::units::next_boundary;

pub(super) struct NameField {
    editor: Editor,
    /// How far a name longer than its box is scrolled left.
    scroll: f32,
    /// Where the name starts, scrolled, and its size, as last drawn: what
    /// a click is measured against.
    x: f32,
    font: f32,
}

impl NameField {
    /// `name`, all selected: typing replaces it.
    pub(super) fn new(name: &str) -> NameField {
        let mut editor = Editor::new();
        editor.set(name);
        editor.select_all();
        NameField { editor, scroll: 0.0, x: 0.0, font: SIDEBAR_FONT }
    }

    /// Where the name starts, as last drawn.
    #[cfg(test)]
    pub(super) fn start(&self) -> f32 {
        self.x
    }

    pub(super) fn text(&self) -> &str {
        &self.editor.text
    }

    /// Types `text` over what's selected. A name is one line: line ends
    /// and other control characters stay out.
    pub(super) fn insert(&mut self, text: &str) {
        let typed: String = text.chars().filter(|c| !c.is_control()).collect();
        if !typed.is_empty() {
            self.editor.insert(&typed);
        }
    }

    /// The first line of `text` that says something, as pasted.
    fn paste(&mut self, text: Option<String>) {
        let text = text.unwrap_or_default();
        self.insert(&agent::one_line(text.lines().find(|line| !line.trim().is_empty()).unwrap_or("")));
    }

    fn copy(&self) {
        if let Some(text) = self.editor.selected_text() {
            platform::clipboard_set(text);
        }
    }

    fn cut(&mut self) {
        if self.editor.selection().is_some() {
            self.copy();
            self.editor.backspace();
        }
    }

    /// A key typed in the box, Enter and Escape aside; false for a
    /// shortcut that isn't the box's.
    pub(super) fn key(&mut self, key: &KeyEvent) -> bool {
        match bindings::default_command(key) {
            Some(Command::Copy) => self.copy(),
            Some(Command::Paste) => self.paste(platform::clipboard_get()),
            Some(Command::SelectAll) => self.editor.select_all(),
            Some(Command::Undo) => self.editor.undo(),
            _ => return self.edit_key(key),
        }
        true
    }

    fn edit_key(&mut self, key: &KeyEvent) -> bool {
        let shift = key.shift();
        let word = key.word_mod() || (key.ctrl() && !key.cmd());
        let line = key.line_mod();
        // ⌘ with an arrow is the box's only as an editing key (⌘← on a
        // Mac, ⌘← a word on Haiku); ⌘⌥← is the pane to the left.
        let other = key.cmd() && !word && !line;
        let editor = &mut self.editor;
        match key.named {
            Some(_) if other => return false,
            Some(Named::Backspace) if line => editor.kill_to_start(),
            Some(Named::Backspace) if word => editor.delete_word_back(),
            Some(Named::Backspace) => editor.backspace(),
            Some(Named::Delete) => editor.delete(),
            Some(Named::Left) if line => editor.home(shift),
            Some(Named::Left) => editor.left(word, shift),
            Some(Named::Right) if line => editor.end(shift),
            Some(Named::Right) => editor.right(word, shift),
            // One line: up is its start and down its end.
            Some(Named::Home | Named::Up) => editor.home(shift),
            Some(Named::End | Named::Down) => editor.end(shift),
            Some(_) => return !key.cmd(),
            None if key.cmd() => match key.base_char() {
                Some('x') => self.cut(),
                _ => return false,
            },
            None if key.ctrl() => match key.base_char() {
                // No program reads these here, so on Linux they're what
                // they are in any other text box.
                Some('c') if cfg!(target_os = "linux") => self.copy(),
                Some('x') if cfg!(target_os = "linux") => self.cut(),
                Some('v') if cfg!(target_os = "linux") => self.paste(platform::clipboard_get()),
                // As at the prompt.
                Some('a') => editor.home(shift),
                Some('e') => editor.end(shift),
                Some('u') => editor.kill_to_start(),
                Some('k') => editor.kill_to_end(),
                Some('w') => editor.delete_word_back(),
                Some('d') => editor.delete(),
                Some('z') => editor.undo(),
                _ => {}
            },
            None => self.insert(&String::from_utf8_lossy(&key.bytes)),
        }
        true
    }

    /// Where in the name the pointer at `x` is: the nearest gap between
    /// characters, or with `gap` false the character under it.
    fn offset_at(&self, text: &mut TextSystem, x: f32, gap: bool) -> usize {
        let name = &self.editor.text;
        let (mut at, mut left) = (0, self.x);
        while at < name.len() {
            let next = next_boundary(name, at);
            let right = left + text.measure(&name[at..next], UI, self.font);
            if x < if gap { (left + right) / 2.0 } else { right } {
                break;
            }
            (at, left) = (next, right);
        }
        at
    }

    /// A press in the box: puts the caret there, twice selects the word,
    /// three times it all. With `extend` (Shift) the selection reaches to it.
    fn press(&mut self, text: &mut TextSystem, x: f32, clicks: i32, extend: bool) {
        let at = self.offset_at(text, x, clicks < 2 || extend);
        let editor = &mut self.editor;
        if extend {
            editor.anchor.get_or_insert(editor.cursor);
            editor.cursor = at;
            return;
        }
        editor.cursor = at;
        // A drag from here selects.
        editor.anchor = Some(at);
        match clicks {
            ..2 => {}
            2 => editor.select_word(),
            _ => editor.select_all(),
        }
    }

    /// Draws the box over the text at `x` on `baseline`, reaching to
    /// `right`: just taller than the text, centered on it. Returns where
    /// it is.
    pub(super) fn draw(
        &mut self,
        scene: &mut Scene,
        text: &mut TextSystem,
        theme: &Theme,
        x: f32,
        right: f32,
        baseline: f32,
        font: f32,
    ) -> Rect {
        let h = (font + 6.0).round();
        let top = (baseline - text.ui_ascent(font) * 0.36 - h / 2.0).round();
        let field = Rect::new(x - 3.0, top, (right - x + 3.0).max(0.0), h);
        scene.quad(Quad::new(field, theme.background).radius(3.0).border(1.0, theme.accent));
        scene.push_clip(field.inset(1.0, 0.0));
        let name = &self.editor.text;
        let caret = text.measure(&name[..self.editor.cursor], UI, font);
        let width = text.measure(name, UI, font);
        let selection = self.editor.selection();
        // The caret stays in view, but selecting it all (which leaves the
        // caret at the end) moves nothing: a name just opened shows its start.
        let room = (right - x - 3.0).max(0.0);
        if selection != Some((0, name.len())) || self.editor.cursor == 0 {
            self.scroll = self.scroll.clamp(caret - room, caret);
        }
        self.scroll = self.scroll.clamp(0.0, (width - room).max(0.0));
        (self.x, self.font) = (x - self.scroll, font);
        if let Some((a, b)) = selection {
            let from = self.x + text.measure(&name[..a], UI, font);
            let over = Rect::new(from, field.y + 2.0, text.measure(&name[a..b], UI, font), field.h - 4.0);
            scene.quad(Quad::new(over, theme.selection).radius(2.0));
        }
        text.draw_text(scene, name, self.x, baseline, UI, font, theme.text);
        let at = self.x + caret;
        scene.fill(Rect::new(at, field.y + 3.0, 1.0, field.h - 6.0), theme.cursor);
        scene.pop_clip();
        // An input method composes here, not in the pane.
        let cell = text.cell;
        scene.mark_caret(Rect::new(at, field.y + (field.h - cell.height) / 2.0, cell.width, cell.height));
        field
    }
}

impl Modal {
    /// The box of the name being typed, if one is.
    pub(super) fn name_field(&mut self) -> Option<&mut NameField> {
        match self {
            Modal::Rename(rename) => Some(&mut rename.field),
            _ => None,
        }
    }
}

impl App {
    /// A press in the box a name is typed in. A middle click pastes the
    /// primary selection where it lands, where there is one.
    pub(super) fn press_name(&mut self, x: f32, pressed: i32, clicks: i32, mods: u32) {
        let Self { modal, ctx, .. } = self;
        let Some(field) = modal.name_field() else { return };
        self.dirty = true;
        if pressed & buttons::TERTIARY != 0 {
            field.press(&mut ctx.text, x, 1, false);
            field.paste(platform::selection_get());
            return;
        }
        field.press(&mut ctx.text, x, clicks, mods & platform::mods::SHIFT != 0);
        // A word or the whole name, once selected, stays so while the
        // button is still down.
        if clicks < 2 {
            self.pointer = Pointer::Name;
        }
    }

    /// The pointer dragged from a press in the box: selects up to it.
    pub(super) fn drag_name(&mut self, x: f32) {
        let Self { modal, ctx, .. } = self;
        let Some(field) = modal.name_field() else { return };
        field.editor.cursor = field.offset_at(&mut ctx.text, x, true);
        self.dirty = true;
    }
}
