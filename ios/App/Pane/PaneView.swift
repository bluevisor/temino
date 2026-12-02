import SwiftUI
import TeminoRemoteKit

/// One pane, as the Mac draws it: a full-screen program's grid, or the
/// command blocks and the Mac's command line. A tap raises the keyboard;
/// a quick sideways flick goes to the next or previous row of the tab list.
struct PaneView: View {
    @Environment(Remote.self) private var remote
    @Environment(InputState.self) private var input
    @Environment(\.palette) private var palette
    let pane: Pane

    var body: some View {
        Group {
            if let screen = pane.screen {
                switch screen.mode {
                case .grid: GridScreen(screen: screen)
                case .blocks: BlocksScreen(screen: screen)
                }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(palette.bg)
        .contentShape(Rectangle())
        .onTapGesture { input.typing = true }
        .simultaneousGesture(
            DragGesture(minimumDistance: 40).onEnded { drag in
                let dx = drag.translation.width, dy = drag.translation.height
                // Only a clear sideways flick, so scrolling never switches tabs.
                guard abs(dx) > 90, abs(dy) < abs(dx) / 3, drag.predictedEndTranslation.width * dx > 0 else { return }
                remote.step(dx < 0 ? 1 : -1)
            }
        )
        .onAppear { if input.hardwareKeyboard { input.typing = true } }
        .accessibilityIdentifier("pane")
    }
}

/// A full-screen program (Claude Code, vim): its columns all fit across,
/// down to a floor, then it scrolls sideways.
struct GridScreen: View {
    @Environment(\.palette) private var palette
    let screen: Screen

    var body: some View {
        GeometryReader { geo in
            let columns = max(screen.columns, screen.lines.map(\.cells).max() ?? 0)
            let font = CellFont(size: CellFont.fitting(columns, in: geo.size.width - 8, floor: 7), lineSpacing: 1)
            ScrollView([.horizontal, .vertical]) {
                TerminalRows(lines: screen.lines, cursor: screen.cursor, font: font, columns: screen.columns, palette: palette)
                    .equatable()
                    .padding(4)
            }
            // The screen from the top, as on the Mac; taller than the phone, it opens on its bottom rows.
            .defaultScrollAnchor(.topLeading, for: .alignment)
            .defaultScrollAnchor(.bottomLeading, for: .initialOffset)
            .scrollIndicators(.hidden)
        }
    }
}

/// The last commands with their output, then the Mac's command line. The
/// type fits the longest line (at least 40 columns), so a wide desktop
/// pane stays readable; longer lines scroll sideways in their block.
struct BlocksScreen: View {
    @Environment(\.palette) private var palette
    let screen: Screen

    var body: some View {
        GeometryReader { geo in
            let longest = screen.blocks.flatMap(\.lines).map(\.cells).max() ?? 0
            let columns = max(40, min(screen.columns, longest))
            let font = CellFont(size: CellFont.fitting(columns, in: geo.size.width - 46, floor: 9), lineSpacing: 1.1)
            ScrollView(.vertical) {
                LazyVStack(alignment: .leading, spacing: 8) {
                    ForEach(screen.blocks) { block in
                        BlockView(block: block, font: font)
                    }
                    if let editor = screen.editor {
                        EditorBlock(editor: editor, font: font)
                    }
                }
                .padding(12)
            }
            .defaultScrollAnchor(.bottom)
            .defaultScrollAnchor(.bottom, for: .sizeChanges)
        }
    }
}
