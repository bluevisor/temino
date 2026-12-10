//! Widths in terminal cells. A character count is not a width: 中 is one
//! character in two cells, ❤️ two characters in two cells, 👨‍👩‍👧 five
//! characters in two. Text laid out on the grid (the command editor, block
//! commands, the completion menu, an input method's composition) is
//! measured with `Cells::of`, the one width function, so a stray
//! `chars().count()` where a width belongs doesn't compile.

use std::iter::Sum;
use std::ops::{Add, AddAssign, Sub};

const VS16: char = '\u{fe0f}';
const ZWJ: char = '\u{200d}';

/// How many terminal columns something takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cells(usize);

impl Cells {
    pub const ZERO: Cells = Cells(0);
    pub const ONE: Cells = Cells(1);

    /// The cells `text` takes on the grid: the sum of its `pieces`.
    pub fn of(text: &str) -> Cells {
        pieces(text).map(|(_, cells)| cells).sum()
    }

    /// The cells one character takes on its own, out of any sequence.
    pub fn of_char(c: char) -> Cells {
        Cells(char_width(c))
    }

    /// A count of grid columns: the grid's width, a column the terminal or
    /// a click reports. Never a count of characters (see `Cells::of`).
    pub const fn columns(n: usize) -> Cells {
        Cells(n)
    }

    pub const fn get(self) -> usize {
        self.0
    }

    /// The width in layout points, `cell_width` points a cell.
    pub fn in_points(self, cell_width: f32) -> f32 {
        self.0 as f32 * cell_width
    }

    pub fn saturating_sub(self, other: Cells) -> Cells {
        Cells(self.0.saturating_sub(other.0))
    }
}

impl Add for Cells {
    type Output = Cells;
    fn add(self, other: Cells) -> Cells {
        Cells(self.0 + other.0)
    }
}

impl AddAssign for Cells {
    fn add_assign(&mut self, other: Cells) {
        self.0 += other.0;
    }
}

impl Sub for Cells {
    type Output = Cells;
    fn sub(self, other: Cells) -> Cells {
        Cells(self.0 - other.0)
    }
}

impl Sum for Cells {
    fn sum<I: Iterator<Item = Cells>>(iter: I) -> Cells {
        Cells(iter.map(|c| c.0).sum())
    }
}

/// `text` as the grid lays it out, folding emoji sequences the way
/// `crate::graphemes` does: each piece one character (in cells: its
/// Unicode width, 2 for CJK and emoji, 1 for a tab, which the editor draws
/// as one cell) with the zero-width marks on it and whatever joins it.
/// U+FE0F widens a one-cell character to two (❤️), and a skin tone (👍🏽)
/// or a character after a joiner (👨‍👩‍👧) joins the two-cell emoji before
/// it. A flag's two letters stay two pieces, one cell each, as on the grid.
pub fn pieces(text: &str) -> Pieces<'_> {
    Pieces { text, at: 0, last: None, wide: false }
}

pub struct Pieces<'a> {
    text: &'a str,
    at: usize,
    /// The character before, and whether the cell it went into is wide.
    last: Option<char>,
    wide: bool,
}

impl Pieces<'_> {
    /// Takes `c` into the piece so far: the cells it adds, or None if it
    /// starts a new piece (`first`: it must, being a piece's first).
    fn take(&mut self, c: char, first: bool) -> Option<usize> {
        if c.is_control() {
            // A tab or a line break ends any sequence: on the grid it is
            // a cursor move, not a character.
            if !first {
                return None;
            }
            (self.last, self.wide) = (None, false);
            return Some(char_width(c));
        }
        let w = char_width(c);
        let joins = match c {
            VS16 => self.last.is_some_and(|p| char_width(p) == 1) && !self.wide,
            '\u{1f3fb}'..='\u{1f3ff}' => self.last.is_some() && self.wide,
            _ => self.last == Some(ZWJ) && self.wide,
        };
        let added = if joins {
            if c == VS16 {
                self.wide = true;
                1
            } else {
                0
            }
        } else if w == 0 {
            0
        } else if first {
            self.wide = w == 2;
            w
        } else {
            return None;
        };
        self.last = Some(c);
        Some(added)
    }
}

impl<'a> Iterator for Pieces<'a> {
    /// The piece's text (its character first, then the marks on it) and
    /// the cells it takes.
    type Item = (&'a str, Cells);

    fn next(&mut self) -> Option<(&'a str, Cells)> {
        let start = self.at;
        let mut chars = self.text[start..].chars();
        let c = chars.next()?;
        let mut cells = self.take(c, true).unwrap_or(0);
        self.at += c.len_utf8();
        if !c.is_control() {
            for next in chars {
                let Some(added) = self.take(next, false) else { break };
                cells += added;
                self.at += next.len_utf8();
            }
        }
        Some((&self.text[start..self.at], Cells(cells)))
    }
}

/// A character's own width, the base `pieces` folds sequences from.
fn char_width(c: char) -> usize {
    unicode_width::UnicodeWidthChar::width(c).unwrap_or(0).max(if c == '\t' { 1 } else { 0 })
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
    extends(c) || before == ZWJ
}

/// The start of the character the caret is after, a whole emoji sequence
/// or accented letter at once, so Backspace and Left never split one.
pub fn prev_boundary(text: &str, at: usize) -> usize {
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

/// The end of the character the caret is before (see `prev_boundary`).
pub fn next_boundary(text: &str, at: usize) -> usize {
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
