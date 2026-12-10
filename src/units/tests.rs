use super::*;

fn c(n: usize) -> Cells {
    Cells::columns(n)
}

#[test]
fn widths_are_cells_not_characters() {
    assert_eq!(Cells::of(""), c(0));
    assert_eq!(Cells::of("ls 中文"), c(7));
    assert_eq!(Cells::of("😀"), c(2));
    assert_eq!(Cells::of("\t"), c(1), "the editor draws a tab in one cell");
    assert_eq!(Cells::of("e\u{0301}"), c(1), "a combining mark takes no cell");
    assert_eq!(Cells::of("\x07"), c(0));
    // Emoji sequences, folded as on the grid.
    assert_eq!(Cells::of("❤\u{fe0f}"), c(2), "U+FE0F widens a one-cell character");
    assert_eq!(Cells::of("👍🏽"), c(2), "a skin tone joins the emoji");
    assert_eq!(Cells::of("👨\u{200d}👩\u{200d}👧"), c(2), "joined emoji share a cell");
    assert_eq!(Cells::of("1\u{fe0f}\u{20e3}"), c(2), "a keycap");
    assert_eq!(Cells::of("🇺🇸"), c(2), "a flag's two letters, one cell each");
    assert_eq!(Cells::of("a🏽"), c(3), "a skin tone after a narrow character takes room");
    // A line break ends a sequence: the skin tone starts afresh.
    assert_eq!(Cells::of("👍\n🏽"), c(4));
    // The char count is not the width.
    let family = "👨\u{200d}👩\u{200d}👧";
    assert_eq!(family.chars().count(), 5);
    assert_ne!(Cells::of(family), c(family.chars().count()));
}

#[test]
fn pieces_are_the_grid_cells() {
    let all: Vec<_> = pieces("a❤\u{fe0f}中👍🏽🇺🇸").collect();
    assert_eq!(all, vec![("a", c(1)), ("❤\u{fe0f}", c(2)), ("中", c(2)), ("👍🏽", c(2)), ("🇺", c(1)), ("🇸", c(1)),]);
    // Measuring from any piece boundary adds up to the whole.
    let text = "x👨\u{200d}👩\u{200d}👧 é\t中";
    let mut at = 0;
    let mut sum = Cells::ZERO;
    for (piece, cells) in pieces(text) {
        assert_eq!(Cells::of(piece), cells);
        assert_eq!(Cells::of(&text[..at]) + cells, Cells::of(&text[..at + piece.len()]));
        at += piece.len();
        sum += cells;
    }
    assert_eq!(sum, Cells::of(text));
}

#[test]
fn boundaries_keep_sequences_whole() {
    let text = "a👨\u{200d}👩\u{200d}👧🇺🇸b";
    let family = 1 + "👨\u{200d}👩\u{200d}👧".len();
    assert_eq!(next_boundary(text, 1), family);
    assert_eq!(prev_boundary(text, family), 1);
    assert_eq!(next_boundary(text, family), family + "🇺🇸".len(), "a flag is one character");
}

#[test]
fn points_to_pixels_and_back() {
    let pixels: Scale<Layout, Pixels> = Scale::new(2.0 * 1.1);
    for (x, y) in [(0.0, 0.0), (14.5, 60.25), (1023.7, 767.3)] {
        let at = Point::<Layout>::new(x, y);
        let back = pixels.inverse().to(pixels.to(at));
        assert!((back.x - x).abs() < 1e-3 && (back.y - y).abs() < 1e-3, "{at:?} came back as {back:?}");
    }
    // Window points to layout divides by the zoom exactly, and back.
    let unzoom = Scale::unzoom(1.1);
    let at = Point::<Points>::new(110.0, 33.0);
    assert_eq!(unzoom.to(at), Point::new(110.0 / 1.1, 33.0 / 1.1));
    assert_eq!(unzoom.inverse().to(Point::new(100.0, 30.0)), Point::new(100.0 * 1.1, 30.0 * 1.1));
}

#[test]
fn snapping_at_zoom_1_1_tiles_rows_evenly() {
    // Cells are whole pixels (10 x 25 at 1.1); from a snapped start every
    // row and column is exactly one cell's pixels from the last.
    let pixels: Scale<Layout, Pixels> = Scale::new(1.1);
    let (cell_w, cell_h) = (10.0 / 1.1, 25.0 / 1.1);
    for start in 0..400 {
        let origin = pixels.snap_point(Point::new(14.0, start as f32 + 0.5));
        let rows: Vec<Point<Pixels>> = (0..60)
            .map(|row| pixels.to(Point::new(origin.x + row as f32 * cell_w, origin.y + row as f32 * cell_h)))
            .map(|p| Point::new(p.x.round(), p.y.round()))
            .collect();
        for pair in rows.windows(2) {
            assert_eq!(pair[1].x - pair[0].x, 10.0, "columns apart from y {start}");
            assert_eq!(pair[1].y - pair[0].y, 25.0, "rows apart from y {start}");
        }
    }
}
