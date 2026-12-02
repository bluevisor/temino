import SwiftUI
import TeminoRemoteKit

/// A pane small and live, for the tab level: its last rows in tiny type,
/// the newest at the bottom.
struct MiniScreen: View {
    @Environment(\.palette) private var palette
    @Environment(Remote.self) private var remote
    let pane: Pane
    var rows = 30

    var body: some View {
        if let screen = pane.screen {
            // An overlay never sizes its host: the card keeps its size, the rows show their bottom.
            Color.clear
                .overlay(alignment: .bottomLeading) {
                    TerminalRows(lines: Array(lines(screen).suffix(rows)), cursor: nil, font: CellFont(size: 5), palette: palette)
                }
                .clipped()
        } else {
            Text("…").foregroundStyle(palette.faint).frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    /// A grid as it is; blocks as their command lines and output, then the command line.
    private func lines(_ screen: Screen) -> [Line] {
        if screen.mode == .grid { return screen.lines }
        var out: [Line] = []
        let accent = remote.window?.theme["accent"] ?? "#67b0e8"
        for block in screen.blocks {
            if !block.command.isEmpty { out.append([Run("❯ ", fg: accent), Run(block.command)]) }
            out += block.lines
        }
        if let editor = screen.editor { out.append([Run("❯ ", fg: accent)] + editor.colored) }
        return out
    }
}
