import SwiftUI
import TeminoRemoteKit
import UIKit

/// A monospace cell size: one column's advance and one row's height.
struct CellFont: Equatable {
    let size: CGFloat
    let width: CGFloat
    let height: CGFloat

    init(size: CGFloat, lineSpacing: CGFloat = 1) {
        self.size = size
        let font = UIFont.monospacedSystemFont(ofSize: size, weight: .regular)
        width = ("M" as NSString).size(withAttributes: [.font: font]).width
        height = (font.lineHeight * lineSpacing).rounded(.up)
    }

    /// One column's width per point of font size (about 0.6 for SF Mono).
    static let advance = CellFont(size: 100).width / 100

    /// The size that fits `columns` in `width`, between `floor` and `ceiling`.
    static func fitting(_ columns: Int, in width: CGFloat, floor: CGFloat, ceiling: CGFloat = 14) -> CGFloat {
        guard columns > 0, width > 0 else { return ceiling }
        return max(floor, min(ceiling, (width / (CGFloat(columns) * advance) * 4).rounded(.down) / 4))
    }

    func font(_ run: Run) -> Font {
        var font = Font.system(size: size, weight: run.has(Run.bold) ? .bold : .regular, design: .monospaced)
        if run.has(Run.italic) { font = font.italic() }
        return font
    }
}

extension Line {
    /// How many cells it takes: a character each, two for a wide one.
    var cells: Int { reduce(0) { $0 + $1.text.count * ($1.has(Run.wide) ? 2 : 1) } }
}

/// Terminal lines on a real cell grid, as the Mac draws them: each run in
/// its resolved colors, bold, italic, underline and strikeout, a wide
/// character over two cells, and the cursor as a block. ASCII runs are laid
/// out by the monospace font itself; anything else (box drawing, braille,
/// CJK, emoji) is placed cell by cell, so every line keeps its columns.
struct TerminalRows: View, Equatable {
    let lines: [Line]
    /// `[row, column]`.
    var cursor: [Int]?
    let font: CellFont
    /// The width in cells; the longest line's when nil.
    var columns: Int?
    let palette: Palette

    var body: some View {
        let cols = max(columns ?? 0, lines.map(\.cells).max() ?? 0)
        Canvas(rendersAsynchronously: false) { context, _ in
            for (row, line) in lines.enumerated() {
                draw(line, y: CGFloat(row) * font.height, cursor: cursor?.first == row ? cursor?.last : nil, in: &context)
            }
        }
        .frame(width: CGFloat(max(cols, 1)) * font.width, height: CGFloat(lines.count) * font.height, alignment: .topLeading)
        .accessibilityElement()
        .accessibilityLabel(lines.map { $0.map(\.text).joined() }.joined(separator: "\n"))
    }

    private func draw(_ line: Line, y: CGFloat, cursor: Int?, in context: inout GraphicsContext) {
        let w = font.width, h = font.height
        var col = 0
        var under: (char: String, column: Int, span: Int, run: Run)?
        for run in line {
            let chars = run.text.map(String.init)
            let span = run.has(Run.wide) ? 2 : 1
            let x0 = CGFloat(col) * w
            let width = CGFloat(chars.count * span) * w
            let fg = run.fg.flatMap(Color.init(css:)) ?? palette.text
            if let bg = run.bg.flatMap(Color.init(css:)) {
                context.fill(Path(CGRect(x: x0, y: y, width: width, height: h)), with: .color(bg))
            }
            let style = font.font(run)
            if span == 1, run.text.utf8.allSatisfy({ $0 >= 0x20 && $0 < 0x7f }) {
                context.draw(Text(run.text).font(style).foregroundStyle(fg), at: CGPoint(x: x0, y: y), anchor: .topLeading)
            } else {
                for (i, char) in chars.enumerated() where char != " " {
                    let x = x0 + (CGFloat(i * span) + CGFloat(span) / 2) * w
                    context.draw(Text(char).font(style).foregroundStyle(fg), at: CGPoint(x: x, y: y), anchor: .top)
                }
            }
            if run.has(Run.underline) {
                context.fill(Path(CGRect(x: x0, y: y + h - max(1, h / 14) - 1, width: width, height: max(1, h / 14))), with: .color(fg))
            }
            if run.has(Run.strikeout) {
                context.fill(Path(CGRect(x: x0, y: y + h * 0.52, width: width, height: max(1, h / 14))), with: .color(fg))
            }
            if let cursor, cursor >= col, cursor < col + chars.count * span {
                let i = (cursor - col) / span
                under = (chars[i], col + i * span, span, run)
            }
            col += chars.count * span
        }
        guard let cursor else { return }
        // The cursor: a block in the cursor color, the character on it in the background's.
        let span = under?.span ?? 1
        let x = CGFloat(under?.column ?? cursor) * w
        context.fill(Path(CGRect(x: x, y: y, width: CGFloat(span) * w, height: h)), with: .color(palette.cursor))
        if let under, under.char != " " {
            context.draw(Text(under.char).font(font.font(under.run)).foregroundStyle(palette.bg),
                         at: CGPoint(x: x + CGFloat(span) * w / 2, y: y), anchor: .top)
        }
    }
}
