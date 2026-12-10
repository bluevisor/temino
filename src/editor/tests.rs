use super::history::unescape;
use super::*;

#[test]
fn long_text_wraps_into_rows() {
    let mut e = Editor::new();
    e.wrap = Cells::columns(4);
    e.insert("abcdefghij\nxy");
    assert_eq!(e.rows(), vec![(0, 4), (4, 8), (8, 10), (11, 13)]);
    assert_eq!(e.line_count(), 4);
    // At a wrap, the caret starts the next row.
    assert_eq!(e.position(4), (1, Cells::columns(0)));
    assert_eq!(e.position(10), (2, Cells::columns(2)));
    // Past a wrapped row's end: before its last character.
    assert_eq!(e.offset(0, Cells::columns(9)), 3);
    assert_eq!(e.offset(2, Cells::columns(9)), 10);
    // Up from the last line walks the wrapped rows.
    e.cursor = 12;
    assert!(e.vertical(false, false));
    assert_eq!(e.cursor, 9);
    assert!(e.vertical(false, false));
    assert_eq!(e.cursor, 5);
}

#[test]
fn wide_characters_wrap_whole() {
    let mut e = Editor::new();
    e.wrap = Cells::columns(3);
    e.insert("a你好");
    // 你 fits after a; 好 would straddle the edge, so it moves down.
    assert_eq!(e.rows(), vec![(0, 4), (4, 7)]);
}

#[test]
fn emoji_sequences_wrap_and_place_the_caret_by_cells() {
    // 👍🏽 is two characters in two cells, as the grid shows it: a and it
    // fill a 3-cell row, and b starts the next.
    let mut e = Editor::new();
    e.wrap = Cells::columns(3);
    e.insert("a👍🏽b");
    let thumb = 1 + "👍🏽".len();
    assert_eq!(e.rows(), vec![(0, thumb), (thumb, thumb + 1)]);
    let mut e = typed("❤\u{fe0f}👨\u{200d}👩\u{200d}👧x");
    assert_eq!(e.position(e.text.len()), (0, Cells::columns(5)));
    // Column 3 is inside the family: the caret lands before it, never inside.
    assert_eq!(e.offset(0, Cells::columns(3)), "❤\u{fe0f}".len());
    e.cursor = e.text.len();
    e.wrap = Cells::ZERO;
    assert_eq!(e.row_columns(0), Cells::columns(5));
}

#[test]
fn pop_grapheme_takes_whole_characters() {
    let mut text = String::from("a👨\u{200d}👩\u{200d}👧");
    pop_grapheme(&mut text);
    assert_eq!(text, "a", "a ZWJ sequence goes at once");
    let mut text = String::from("x🇺🇸");
    pop_grapheme(&mut text);
    assert_eq!(text, "x", "a flag is a pair, taken together");
    let mut text = String::from("e\u{301}");
    pop_grapheme(&mut text);
    assert_eq!(text, "", "a combining mark goes with its letter");
    let mut text = String::from("ab");
    pop_grapheme(&mut text);
    assert_eq!(text, "a");
    let mut text = String::new();
    pop_grapheme(&mut text);
    assert_eq!(text, "");
}

#[test]
fn double_click_selects_the_word_or_run_under_the_caret() {
    let mut editor = Editor::new();
    editor.insert("echo can't  select_this\nnext");
    let select_at = |editor: &mut Editor, at: usize| {
        editor.cursor = at;
        editor.select_word();
        editor.selected_text().unwrap_or("").to_owned()
    };
    assert_eq!(select_at(&mut editor, 0), "echo");
    assert_eq!(select_at(&mut editor, 2), "echo");
    assert_eq!(select_at(&mut editor, 5), "can");
    assert_eq!(select_at(&mut editor, 8), "'");
    assert_eq!(select_at(&mut editor, 10), "  ");
    assert_eq!(select_at(&mut editor, 14), "select_this");
    // at the end of a line: the word before the caret, not the newline
    assert_eq!(select_at(&mut editor, 23), "select_this");
    let end = editor.text.len();
    assert_eq!(select_at(&mut editor, end), "next");
}

#[test]
fn triple_click_selects_the_line_without_its_newline() {
    let mut editor = Editor::new();
    editor.insert("first line\nsecond");
    editor.cursor = 3;
    editor.select_line();
    assert_eq!(editor.selected_text(), Some("first line"));
    editor.cursor = editor.text.len() - 1;
    editor.select_line();
    assert_eq!(editor.selected_text(), Some("second"));
}

#[test]
fn wide_characters_take_two_columns() {
    let mut editor = Editor::new();
    editor.insert("ls 中文a");
    assert_eq!(editor.position(editor.text.len()), (0, Cells::columns(8)));
    // 中 covers columns 3 and 4: either lands before it.
    assert_eq!(editor.offset(0, Cells::columns(3)), 3);
    assert_eq!(editor.offset(0, Cells::columns(4)), 3);
    assert_eq!(editor.offset(0, Cells::columns(5)), "ls 中".len());
    assert_eq!(editor.offset(0, Cells::columns(7)), "ls 中文".len());
}
fn typed(text: &str) -> Editor {
    let mut editor = Editor::new();
    editor.insert(text);
    editor
}

fn past(entries: &[&str]) -> History {
    let mut history = History::local();
    history.entries = entries.iter().map(|e| e.to_string()).collect();
    history
}

#[test]
fn word_motions_skip_punctuation_then_a_word() {
    let mut editor = typed("git commit -m 'fix bug'");
    editor.cursor = 0;
    let mut stops = Vec::new();
    while editor.cursor < editor.text.len() {
        editor.right(true, false);
        stops.push(editor.cursor);
    }
    assert_eq!(stops, [3, 10, 13, 18, 22, 23]);
    let mut stops = Vec::new();
    while editor.cursor > 0 {
        editor.left(true, false);
        stops.push(editor.cursor);
    }
    assert_eq!(stops, [19, 15, 12, 4, 0]);
    // Underscores and digits are part of a word.
    let mut editor = typed("my_var2 = 1");
    editor.cursor = 0;
    editor.right(true, false);
    assert_eq!(editor.cursor, 7);
}

#[test]
fn word_motions_treat_non_ascii_letters_as_word_characters() {
    let mut editor = typed("ls 中文 über");
    editor.cursor = 0;
    editor.right(true, false);
    assert_eq!(editor.cursor, 2);
    editor.right(true, false);
    assert_eq!(editor.cursor, "ls 中文".len());
    editor.right(true, false);
    assert_eq!(editor.cursor, editor.text.len());
    editor.left(true, false);
    assert_eq!(editor.cursor, "ls 中文 ".len());
}

#[test]
fn arrows_and_deletes_step_over_whole_characters() {
    let mut editor = typed("a😀中b");
    editor.left(false, false);
    assert_eq!(editor.cursor, "a😀中".len());
    editor.left(false, false);
    assert_eq!(editor.cursor, "a😀".len());
    editor.left(false, false);
    assert_eq!(editor.cursor, 1);
    editor.right(false, false);
    assert_eq!(editor.cursor, "a😀".len());
    editor.backspace();
    assert_eq!((editor.text.as_str(), editor.cursor), ("a中b", 1));
    editor.delete();
    assert_eq!((editor.text.as_str(), editor.cursor), ("ab", 1));
    // At either end, nothing happens and nothing panics.
    editor.cursor = 0;
    editor.backspace();
    editor.left(false, false);
    editor.left(true, false);
    assert_eq!((editor.text.as_str(), editor.cursor), ("ab", 0));
    editor.cursor = 2;
    editor.delete();
    editor.right(false, false);
    editor.right(true, false);
    assert_eq!((editor.text.as_str(), editor.cursor), ("ab", 2));
}

#[test]
fn backspace_removes_a_whole_emoji() {
    let mut editor = typed("ok 👍🏽");
    editor.backspace();
    assert_eq!(editor.text, "ok ");
    let mut editor = typed("👨‍👩‍👧");
    editor.backspace();
    assert_eq!(editor.text, "");
}

#[test]
fn the_caret_steps_over_whole_characters() {
    // Delete, Left and Right treat each of these as one character.
    for each in ["👍🏽", "👨‍👩‍👧", "🇺🇸", "e\u{301}", "❤️", "1️⃣"] {
        let mut editor = typed(&format!("a{each}b"));
        editor.left(false, false);
        editor.left(false, false);
        assert_eq!(editor.cursor, 1, "{each}");
        editor.right(false, false);
        assert_eq!(editor.cursor, 1 + each.len(), "{each}");
        editor.cursor = 1;
        editor.delete();
        assert_eq!(editor.text, "ab", "{each}");
    }
    // Two flags side by side are two characters.
    let mut editor = typed("🇺🇸🇫🇷");
    editor.backspace();
    assert_eq!(editor.text, "🇺🇸");
    // A joiner never reaches across a line break.
    let mut editor = typed("a\n\u{301}");
    editor.backspace();
    assert_eq!(editor.text, "a\n");
}

#[test]
fn up_and_down_remember_the_column_past_a_short_line() {
    let mut editor = typed("abcdef\nab\nabcdef");
    editor.cursor = 5;
    assert!(editor.vertical(true, false));
    assert_eq!(editor.cursor, "abcdef\nab".len());
    assert!(editor.vertical(true, false));
    assert_eq!(editor.cursor, "abcdef\nab\nabcde".len());
    assert!(editor.vertical(false, false));
    assert!(editor.vertical(false, false));
    assert_eq!(editor.cursor, 5);
    // Moving any other way sets a new column.
    editor.cursor = 1;
    assert!(editor.vertical(true, false));
    assert_eq!(editor.cursor, "abcdef\na".len());
}

#[test]
fn deleting_a_word_back() {
    let mut editor = typed("cd ~/projects/temino");
    editor.delete_word_back();
    assert_eq!(editor.text, "cd ~/projects/");
    editor.delete_word_back();
    assert_eq!(editor.text, "cd ~/");
    editor.delete_word_back();
    assert_eq!(editor.text, "");
    let mut editor = typed("echo hi  ");
    editor.delete_word_back();
    assert_eq!(editor.text, "echo ");
    // Mid-line: only what is before the caret goes.
    let mut editor = typed("one two three");
    editor.cursor = 7;
    editor.delete_word_back();
    assert_eq!((editor.text.as_str(), editor.cursor), ("one  three", 4));
}

#[test]
fn shift_arrows_select_and_typing_replaces_the_selection() {
    let mut editor = typed("hello");
    editor.left(false, true);
    editor.left(false, true);
    assert_eq!(editor.selected_text(), Some("lo"));
    assert_eq!(editor.selection(), Some((3, 5)));
    editor.insert("p");
    assert_eq!((editor.text.as_str(), editor.cursor, editor.selection()), ("help", 4, None));
    // Word selection, then Backspace deletes just the selection.
    let mut editor = typed("rm -rf build");
    editor.left(true, true);
    assert_eq!(editor.selected_text(), Some("build"));
    editor.backspace();
    assert_eq!(editor.text, "rm -rf ");
    // Forward selection, then Delete.
    let mut editor = typed("abc");
    editor.cursor = 0;
    editor.right(false, true);
    editor.delete();
    assert_eq!(editor.text, "bc");
    // Selecting back to where it started selects nothing.
    let mut editor = typed("abc");
    editor.left(false, true);
    editor.right(false, true);
    assert_eq!(editor.selection(), None);
}

#[test]
fn plain_arrows_collapse_a_selection_to_its_edge() {
    let mut editor = typed("one two three");
    editor.cursor = 4;
    editor.right(true, true);
    assert_eq!(editor.selected_text(), Some("two"));
    editor.left(false, false);
    assert_eq!((editor.cursor, editor.selection()), (4, None));
    editor.right(true, true);
    editor.right(false, false);
    assert_eq!((editor.cursor, editor.selection()), (7, None));
    // Home and End drop the selection unless Shift is held.
    editor.home(true);
    assert_eq!(editor.selected_text(), Some("one two"));
    editor.end(false);
    assert_eq!((editor.cursor, editor.selection()), (13, None));
}

#[test]
fn select_all_then_typing_replaces_everything() {
    let mut editor = typed("old\ncommand");
    editor.select_all();
    assert_eq!(editor.selected_text(), Some("old\ncommand"));
    editor.insert("new");
    assert_eq!((editor.text.as_str(), editor.cursor), ("new", 3));
    let mut empty = Editor::new();
    empty.select_all();
    assert_eq!(empty.selected_text(), None);
}

#[test]
fn undo_steps_back_through_edits_with_the_caret() {
    let mut editor = Editor::new();
    editor.insert("ls");
    editor.insert(" -la");
    editor.cursor = 2;
    editor.delete_word_back();
    assert_eq!(editor.text, " -la");
    editor.undo();
    assert_eq!((editor.text.as_str(), editor.cursor), ("ls -la", 2));
    editor.undo();
    assert_eq!((editor.text.as_str(), editor.cursor), ("ls", 2));
    editor.undo();
    assert_eq!((editor.text.as_str(), editor.cursor), ("", 0));
    // Nothing left: undo does nothing.
    editor.undo();
    assert_eq!(editor.text, "");
    // Undo drops a selection and brings back replaced text.
    let mut editor = typed("abc");
    editor.select_all();
    editor.insert("x");
    editor.undo();
    assert_eq!((editor.text.as_str(), editor.selection()), ("abc", None));
    // Clearing is undoable too.
    editor.clear();
    assert_eq!(editor.text, "");
    editor.undo();
    assert_eq!(editor.text, "abc");
}

#[test]
fn take_empties_the_editor_and_forgets_its_undo() {
    let mut editor = typed("make test");
    assert_eq!(editor.take(), "make test");
    assert_eq!((editor.text.as_str(), editor.cursor, editor.anchor), ("", 0, None));
    editor.undo();
    assert_eq!(editor.text, "");
}

#[test]
fn kills_and_home_end_stay_on_the_caret_line() {
    let mut editor = typed("first\nsecond line\nthird");
    editor.cursor = "first\nsecond".len();
    editor.home(false);
    assert_eq!(editor.cursor, "first\n".len());
    editor.end(false);
    assert_eq!(editor.cursor, "first\nsecond line".len());
    editor.cursor = "first\nsecond".len();
    editor.kill_to_end();
    assert_eq!(editor.text, "first\nsecond\nthird");
    editor.kill_to_start();
    assert_eq!((editor.text.as_str(), editor.cursor), ("first\n\nthird", "first\n".len()));
    // At a line's start, killing back does not join the lines.
    editor.kill_to_start();
    assert_eq!(editor.text, "first\n\nthird");
}

#[test]
fn up_and_down_move_between_lines_keeping_the_column() {
    let mut editor = typed("abcdef\nab\n中文xyz");
    editor.cursor = 5;
    assert!(editor.vertical(true, false));
    assert_eq!(editor.cursor, "abcdef\nab".len());
    assert!(editor.vertical(true, false));
    // Still aiming for column 5, which falls after 中文x (2+2+1 cells).
    assert_eq!(editor.cursor, "abcdef\nab\n中文x".len());
    assert!(!editor.vertical(true, false));
    assert!(editor.vertical(false, true));
    assert!(editor.vertical(false, true));
    assert_eq!(editor.selected_text(), Some("f\nab\n中文x"));
    // Column 3 is inside 文, so the caret lands before it.
    editor.cursor = 3;
    assert!(editor.vertical(true, false));
    assert!(editor.vertical(true, false));
    assert_eq!(editor.cursor, "abcdef\nab\n中".len());
    editor.cursor = 2;
    assert!(!editor.vertical(false, false));
    assert_eq!(editor.line_count(), 3);
    assert_eq!(editor.position(editor.text.len()), (2, Cells::columns(7)));
    assert_eq!(editor.offset(9, Cells::columns(0)), editor.text.len());
    assert_eq!(editor.offset(1, Cells::columns(99)), "abcdef\nab".len());
}

#[test]
fn history_browsing_keeps_the_draft() {
    let history = past(&["ls", "pwd"]);
    let mut editor = typed("dra");
    assert!(editor.browse(&history.entries, true));
    assert_eq!(editor.text, "pwd");
    assert!(editor.browse(&history.entries, true));
    assert_eq!(editor.text, "ls");
    // Past the oldest: stays there, but the key is still used.
    assert!(editor.browse(&history.entries, true));
    assert_eq!(editor.text, "ls");
    assert!(editor.browse(&history.entries, false));
    assert_eq!(editor.text, "pwd");
    assert!(editor.browse(&history.entries, false));
    assert_eq!((editor.text.as_str(), editor.cursor), ("dra", 3));
    // Not browsing: Down is not ours.
    assert!(!editor.browse(&history.entries, false));
    assert!(!Editor::new().browse(&[], true));
}

#[test]
fn a_switch_of_history_starts_from_its_newest_entry() {
    let (ran, asked) = (past(&["ls", "pwd"]), past(&["what is here", "undo that"]));
    let mut editor = Editor::new();
    editor.browse(&ran.entries, true);
    editor.browse(&ran.entries, true);
    assert_eq!(editor.text, "ls");
    editor.take();
    editor.stop_browsing();
    assert!(editor.browse(&asked.entries, true));
    assert_eq!(editor.text, "undo that");
}

#[test]
fn editing_a_recalled_entry_stops_browsing() {
    let history = past(&["one", "two"]);
    let mut editor = Editor::new();
    editor.browse(&history.entries, true);
    editor.insert("!");
    assert_eq!(editor.text, "two!");
    // Up starts again from the newest entry, with the edit as the draft.
    editor.browse(&history.entries, true);
    assert_eq!(editor.text, "two");
    editor.browse(&history.entries, false);
    assert_eq!(editor.text, "two!");
}

#[test]
fn suggestions_complete_from_the_newest_matching_entry() {
    let history = past(&["git status", "git stash pop", "git st\nmulti", "echo hi"]);
    let at = |text: &str| typed(text).suggestion(&history, |_| true).map(str::to_owned);
    assert_eq!(at("git st").as_deref(), Some("ash pop"));
    assert_eq!(at("git stat").as_deref(), Some("us"));
    assert_eq!(at("git status"), None);
    assert_eq!(at("nothing"), None);
    assert_eq!(at("  "), None);
    assert_eq!(at("a\nb"), None);
    // Only with the caret at the end.
    let mut editor = typed("git st");
    editor.cursor = 2;
    assert_eq!(editor.suggestion(&history, |_| true), None);
    // An entry that doesn't fit gives way to an older one.
    let older = typed("git st").suggestion(&history, |entry| entry != "git stash pop").map(str::to_owned);
    assert_eq!(older.as_deref(), Some("atus"));
}

#[test]
fn history_file_escapes_come_back_exactly() {
    assert_eq!(unescape("plain"), "plain");
    assert_eq!(unescape(r"for x in a\nb"), "for x in a\nb");
    assert_eq!(unescape(r"echo \\n"), r"echo \n");
    assert_eq!(unescape(r"trailing\"), r"trailing\");
    assert_eq!(unescape(r"\t"), "t");
    // What save writes, unescape reads back.
    for entry in ["a\\b", "line\nnext", "\\n literal", "中文\\", ""] {
        let saved = entry.replace('\\', "\\\\").replace('\n', "\\n");
        assert_eq!(unescape(&saved), entry);
    }
}

#[test]
fn a_panes_history_comes_back_as_it_was_saved() {
    let path = std::env::temp_dir().join(format!("temino-pane-history-{}", std::process::id()));
    let path = path.to_str().unwrap();
    assert!(History::load_from(path).is_none());
    let mut history = History::local();
    for entry in ["ls", "cd src\nls", "ls", "for x in a\nb"] {
        history.push(entry);
    }
    history.save_to(path);
    assert_eq!(History::load_from(path).unwrap().entries, ["cd src\nls", "ls", "for x in a\nb"]);
    let _ = std::fs::remove_file(path);
}
