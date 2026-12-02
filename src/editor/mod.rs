//! The command editor at the bottom of the window (Warp-style: the shell
//! never sees a keystroke until Enter), with history and autosuggestions.

mod history;
#[cfg(test)]
mod tests;

pub use history::History;

pub struct Editor {
    pub text: String,
    /// Byte offset of the caret.
    pub cursor: usize,
    /// Byte offset of the selection's other end.
    pub anchor: Option<usize>,
    undo: Vec<(String, usize)>,
    /// Position in history while browsing with Up/Down, and the draft.
    browsing: Option<(usize, String)>,
    /// The column Up/Down aims for, and where the caret was when it last
    /// moved that way: passing a shorter line doesn't lose the column.
    goal: Option<(usize, usize)>,
    /// Cells a row holds before the text wraps onto the next one (0: no
    /// limit). The pane sets it from its width; rows are what Up/Down,
    /// clicks and drawing count.
    pub wrap: usize,
}

/// A character that belongs to the one before it on screen: a combining
/// mark, a variation selector (❤️), a skin tone (👍🏽), a joiner (👨‍👩‍👧), a
/// keycap (1️⃣) or a flag tag.
fn extends(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{20e3}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}')
        || (!c.is_control() && unicode_width::UnicodeWidthChar::width(c) == Some(0))
}

fn is_regional(c: char) -> bool {
    ('\u{1f1e6}'..='\u{1f1ff}').contains(&c)
}

/// Whether `c` stays on screen as one character with the `before` it.
fn joins(before: char, c: char) -> bool {
    extends(c) || before == '\u{200d}'
}

/// The start of the character the caret is after, a whole emoji sequence
/// or accented letter at once, so Backspace and Left never split one.
fn prev_boundary(text: &str, at: usize) -> usize {
    let mut chars = text[..at].char_indices().rev().peekable();
    let Some((mut start, mut c)) = chars.next() else { return 0 };
    if is_regional(c) {
        // Flags are pairs of letters: 🇺🇸 is U then S.
        let run = text[..start].chars().rev().take_while(|&c| is_regional(c)).count();
        if run % 2 == 1 {
            return prev_boundary_char(text, start);
        }
        return start;
    }
    while let Some(&(i, before)) = chars.peek() {
        if !joins(before, c) || before == '\n' {
            break;
        }
        (start, c) = (i, before);
        chars.next();
    }
    start
}

fn prev_boundary_char(text: &str, at: usize) -> usize {
    text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
}

/// Removes the last whole character — an emoji sequence, a flag, an
/// accented letter — from the end of `text`. The small one-line inputs
/// outside the editor (find, tab rename, Settings fields, the agent
/// typing tracker) delete with this, so their Backspace never leaves
/// half a character behind the way `String::pop` would.
pub fn pop_grapheme(text: &mut String) {
    if !text.is_empty() {
        text.truncate(prev_boundary(text, text.len()));
    }
}

/// The end of the character the caret is before (see `prev_boundary`).
fn next_boundary(text: &str, at: usize) -> usize {
    let mut chars = text[at..].chars();
    let Some(mut c) = chars.next() else { return at };
    let mut end = at + c.len_utf8();
    if is_regional(c) {
        // Flags pair from the start of the run of letters.
        let run = text[..at].chars().rev().take_while(|&c| is_regional(c)).count();
        match chars.next() {
            Some(next) if run % 2 == 0 && is_regional(next) => return end + next.len_utf8(),
            _ => return end,
        }
    }
    for next in chars {
        if c == '\n' || !joins(c, next) {
            break;
        }
        end += next.len_utf8();
        c = next;
    }
    end
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Editor {
    pub fn new() -> Editor {
        Editor { text: String::new(), cursor: 0, anchor: None, undo: Vec::new(), browsing: None, goal: None, wrap: 0 }
    }

    fn snapshot(&mut self) {
        if self.undo.last().map(|(t, _)| t != &self.text).unwrap_or(true) {
            self.undo.push((self.text.clone(), self.cursor));
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
        self.browsing = None;
    }

    pub fn undo(&mut self) {
        if let Some((text, cursor)) = self.undo.pop() {
            self.text = text;
            self.cursor = cursor.min(self.text.len());
            self.anchor = None;
        }
    }

    pub fn set(&mut self, text: &str) {
        self.text = text.to_owned();
        self.cursor = self.text.len();
        self.anchor = None;
    }

    pub fn clear(&mut self) {
        self.snapshot();
        self.set("");
    }

    pub fn take(&mut self) -> String {
        self.browsing = None;
        self.undo.clear();
        self.anchor = None;
        self.cursor = 0;
        std::mem::take(&mut self.text)
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        (anchor != self.cursor).then(|| (anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selection().map(|(a, b)| &self.text[a..b])
    }

    fn delete_selection(&mut self) -> bool {
        if let Some((a, b)) = self.selection() {
            self.text.replace_range(a..b, "");
            self.cursor = a;
            self.anchor = None;
            true
        } else {
            self.anchor = None;
            false
        }
    }

    pub fn insert(&mut self, s: &str) {
        self.snapshot();
        self.delete_selection();
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    pub fn backspace(&mut self) {
        self.snapshot();
        if !self.delete_selection() && self.cursor > 0 {
            let start = prev_boundary(&self.text, self.cursor);
            self.text.replace_range(start..self.cursor, "");
            self.cursor = start;
        }
    }

    pub fn delete(&mut self) {
        self.snapshot();
        if !self.delete_selection() && self.cursor < self.text.len() {
            let end = next_boundary(&self.text, self.cursor);
            self.text.replace_range(self.cursor..end, "");
        }
    }

    fn word_left(&self, from: usize) -> usize {
        let mut at = from;
        while at > 0 && !is_word(self.text[..at].chars().next_back().unwrap()) {
            at = prev_boundary(&self.text, at);
        }
        while at > 0 && is_word(self.text[..at].chars().next_back().unwrap()) {
            at = prev_boundary(&self.text, at);
        }
        at
    }

    fn word_right(&self, from: usize) -> usize {
        let mut at = from;
        while at < self.text.len() && !is_word(self.text[at..].chars().next().unwrap()) {
            at = next_boundary(&self.text, at);
        }
        while at < self.text.len() && is_word(self.text[at..].chars().next().unwrap()) {
            at = next_boundary(&self.text, at);
        }
        at
    }

    pub fn delete_word_back(&mut self) {
        self.snapshot();
        if self.delete_selection() {
            return;
        }
        let start = self.word_left(self.cursor);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    pub fn kill_to_start(&mut self) {
        self.snapshot();
        let start = self.line_start(self.cursor);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        self.anchor = None;
    }

    pub fn kill_to_end(&mut self) {
        self.snapshot();
        let end = self.line_end(self.cursor);
        self.text.replace_range(self.cursor..end, "");
        self.anchor = None;
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self, at: usize) -> usize {
        self.text[at..].find('\n').map_or(self.text.len(), |i| at + i)
    }

    fn place(&mut self, to: usize, select: bool) {
        if select {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = to;
    }

    pub fn left(&mut self, word: bool, select: bool) {
        let to = match (self.selection(), select, word) {
            (Some((a, _)), false, false) => a,
            _ if word => self.word_left(self.cursor),
            _ => prev_boundary(&self.text, self.cursor),
        };
        self.place(to, select);
    }

    pub fn right(&mut self, word: bool, select: bool) {
        let to = match (self.selection(), select, word) {
            (Some((_, b)), false, false) => b,
            _ if word => self.word_right(self.cursor),
            _ => next_boundary(&self.text, self.cursor),
        };
        self.place(to, select);
    }

    pub fn home(&mut self, select: bool) {
        let to = self.line_start(self.cursor);
        self.place(to, select);
    }

    pub fn end(&mut self, select: bool) {
        let to = self.line_end(self.cursor);
        self.place(to, select);
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
    }

    /// Selects the word under the caret (a double click), or the run of
    /// spaces or of punctuation there.
    pub fn select_word(&mut self) {
        let kind = |c: char| {
            if is_word(c) {
                0
            } else if c.is_whitespace() {
                1
            } else {
                2
            }
        };
        // At a line's end the click was on its last character.
        let Some(c) = self.text[self.cursor..]
            .chars()
            .next()
            .filter(|&c| c != '\n')
            .or_else(|| self.text[..self.cursor].chars().next_back())
        else {
            return;
        };
        let k = kind(c);
        let start = self.text[..self.cursor]
            .char_indices()
            .rev()
            .take_while(|&(_, c)| kind(c) == k && c != '\n')
            .last()
            .map_or(self.cursor, |(i, _)| i);
        let end = self.text[self.cursor..]
            .char_indices()
            .find(|&(_, c)| kind(c) != k || c == '\n')
            .map_or(self.text.len(), |(i, _)| self.cursor + i);
        self.anchor = Some(start);
        self.cursor = end;
    }

    /// Selects the caret's line, without its newline (a triple click).
    pub fn select_line(&mut self) {
        self.anchor = Some(self.line_start(self.cursor));
        self.cursor = self.line_end(self.cursor);
    }

    /// The rows the text takes on screen: each line, wrapped at `wrap`
    /// cells, a wide character or emoji moving whole to the next row.
    /// Each is (start, end) in bytes; `end` excludes the newline.
    pub fn rows(&self) -> Vec<(usize, usize)> {
        let mut rows = Vec::new();
        let mut start = 0;
        loop {
            let end = self.line_end(start);
            let (mut row, mut at, mut cells) = (start, start, 0);
            while at < end {
                let next = next_boundary(&self.text, at).min(end);
                let span = columns(&self.text[at..next]);
                if self.wrap > 0 && cells + span > self.wrap && at > row {
                    rows.push((row, at));
                    (row, cells) = (at, 0);
                }
                cells += span;
                at = next;
            }
            rows.push((row, end));
            if end == self.text.len() {
                return rows;
            }
            start = end + 1;
        }
    }

    pub fn line_count(&self) -> usize {
        self.rows().len()
    }

    /// The first row shown when at most `max` fit: the caret stays in view.
    pub fn first_row(&self, max: usize) -> usize {
        self.position(self.cursor).0.saturating_sub(max.max(1) - 1)
    }

    /// Cells row `line` takes.
    pub fn row_columns(&self, line: usize) -> usize {
        self.rows().get(line).map_or(0, |&(a, b)| columns(&self.text[a..b]))
    }

    /// (row, column in cells) of a byte offset: CJK takes two cells. Where
    /// a line wraps, the offset is at the start of the next row.
    pub fn position(&self, at: usize) -> (usize, usize) {
        let rows = self.rows();
        let line = rows.iter().rposition(|&(start, _)| start <= at).unwrap_or(0);
        let start = rows[line].0;
        (line, columns(&self.text[start..at.min(rows[line].1).max(start)]))
    }

    /// Byte offset of (row, column in cells), clamped; a column inside a
    /// wide character lands before it.
    pub fn offset(&self, line: usize, column: usize) -> usize {
        let rows = self.rows();
        let Some(&(start, end)) = rows.get(line) else { return self.text.len() };
        // Past the end of a wrapped row: before its last character, since
        // its end is the next row's start.
        let soft = rows.get(line + 1).is_some_and(|&(next, _)| next == end);
        let (mut at, mut cells) = (start, 0);
        while at < end {
            // A whole emoji sequence at a time, so the caret never lands inside one.
            let next = next_boundary(&self.text, at).min(end);
            cells += columns(&self.text[at..next]);
            if cells > column || (soft && next == end) {
                return at;
            }
            at = next;
        }
        end
    }

    /// Moves between lines; returns false on the first/last line so the
    /// caller can browse history instead.
    pub fn vertical(&mut self, down: bool, select: bool) -> bool {
        let (line, here) = self.position(self.cursor);
        let lines = self.line_count();
        if (down && line + 1 >= lines) || (!down && line == 0) {
            return false;
        }
        // Still where the last Up/Down left it: aim for the same column.
        let column = match self.goal {
            Some((at, column)) if at == self.cursor => column,
            _ => here,
        };
        let target = if down { line + 1 } else { line - 1 };
        let to = self.offset(target, column);
        self.place(to, select);
        self.goal = Some((to, column));
        true
    }

    /// Up/Down through `entries` (a pane's own history); the current text
    /// is kept as a draft.
    pub fn browse(&mut self, entries: &[String], older: bool) -> bool {
        let next = match (&self.browsing, older) {
            (None, true) => entries.len().checked_sub(1),
            (None, false) => None,
            (Some((i, _)), true) => i.checked_sub(1),
            (Some((i, _)), false) => Some(i + 1),
        };
        match next {
            Some(i) if i < entries.len() => {
                let draft = self.browsing.take().map(|(_, d)| d).unwrap_or_else(|| self.text.clone());
                self.set(&entries[i].clone());
                self.browsing = Some((i, draft));
                true
            }
            Some(_) => {
                if let Some((_, draft)) = self.browsing.take() {
                    self.set(&draft);
                }
                true
            }
            None => older && self.browsing.is_some(),
        }
    }

    /// Forgets the place in history: the next Up starts from the newest
    /// entry (of another history, after a switch between the shell and AI).
    pub fn stop_browsing(&mut self) {
        self.browsing = None;
    }

    /// The rest of the newest history entry starting with the text that
    /// `fits` (its paths exist here), shown as ghost text after the caret
    /// (fish/Warp-style).
    pub fn suggestion<'a>(&self, history: &'a History, fits: impl Fn(&str) -> bool) -> Option<&'a str> {
        if self.text.trim().is_empty() || self.cursor != self.text.len() || self.text.contains('\n') {
            return None;
        }
        history
            .entries
            .iter()
            .rev()
            .find(|entry| {
                entry.len() > self.text.len() && entry.starts_with(&self.text) && !entry.contains('\n') && fits(entry)
            })
            .map(|entry| &entry[self.text.len()..])
    }
}

/// Cells a character takes on screen: 2 for CJK and other wide forms.
pub fn width(c: char) -> usize {
    unicode_width::UnicodeWidthChar::width(c).unwrap_or(0).max(if c == '\t' { 1 } else { 0 })
}

/// Cells a line of text takes.
pub fn columns(text: &str) -> usize {
    text.chars().map(width).sum()
}
