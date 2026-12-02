import SwiftUI
import TeminoRemoteKit

/// The Mac's command line at the bottom of a pane: the folder and branch,
/// then what's typed in its syntax colors with the cursor, and the grey
/// suggestion after it that → or End would take.
struct EditorBlock: View {
    @Environment(\.palette) private var palette
    @Environment(InputState.self) private var input
    let editor: Editor
    let font: CellFont

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Chips(cwd: editor.cwd, branch: editor.branch, ai: editor.ai)
            Text(line)
                .font(.system(size: font.size + 1, design: .monospaced))
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityLabel(editor.text.isEmpty ? "Command line, empty" : "Command line: \(editor.text)")
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.raised, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(editor.ai ? palette.variable.opacity(0.5) : palette.line, lineWidth: 1))
    }

    /// The prompt, the runs split at the cursor (counted in code points, as
    /// the Mac counts it), the cursor, and the suggestion.
    private var line: AttributedString {
        var out = piece(editor.ai ? "✦ " : "❯ ", editor.ai ? palette.variable : palette.accent)
        var index = 0
        var placed = false
        for run in editor.colored {
            let fg = run.fg.flatMap(Color.init(css:)) ?? palette.text
            let scalars = Array(run.text.unicodeScalars)
            if !placed, editor.cursor >= index, editor.cursor < index + scalars.count {
                let i = editor.cursor - index
                out.append(piece(String(String.UnicodeScalarView(scalars[..<i])), fg))
                out.append(cursor(String(String.UnicodeScalarView(scalars[i...i]))))
                out.append(piece(String(String.UnicodeScalarView(scalars[(i + 1)...])), fg))
                placed = true
            } else {
                out.append(piece(run.text, fg))
            }
            index += scalars.count
        }
        if !placed { out.append(cursor(" ")) }
        if !placed, let suggestion = editor.suggestion, !suggestion.isEmpty {
            out.append(piece(suggestion, palette.faint))
        } else if editor.text.isEmpty {
            out.append(piece(" Tap to type", palette.faint))
        }
        return out
    }

    private func piece(_ text: String, _ color: Color) -> AttributedString {
        var a = AttributedString(text)
        a.foregroundColor = color
        return a
    }

    /// The cursor: solid while the keyboard is up, an outline's worth of
    /// dim otherwise, as the web app shows it.
    private func cursor(_ text: String) -> AttributedString {
        var a = AttributedString(text)
        a.foregroundColor = input.typing ? palette.bg : palette.text
        a.backgroundColor = input.typing ? palette.cursor : palette.cursor.opacity(0.35)
        return a
    }
}
