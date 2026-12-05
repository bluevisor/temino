import Foundation

/// Screen lines come whole once (`{"k","v"}`), then as just their key
/// while unchanged (`{"k"}`). The cache keeps exactly the lines the last
/// state used, as the Mac does, so it never grows past one state's worth.
public struct LineCache: Sendable {
    private var lines: [String: Line] = [:]

    public init() {}

    public var count: Int { lines.count }

    /// The windows with every screen's `lines` filled in from their refs.
    public mutating func resolve(_ windows: [Window]) -> [Window] {
        var next: [String: Line] = [:]
        func line(_ ref: LineRef) -> Line {
            switch ref {
            case .bare(let runs):
                return runs
            case .keyed(let key, let value):
                let runs = value ?? lines[key] ?? []
                next[key] = runs
                return runs
            }
        }
        var out = windows
        for w in out.indices {
            for t in out[w].tabs.indices {
                for p in out[w].tabs[t].panes.indices {
                    guard var screen = out[w].tabs[t].panes[p].screen else { continue }
                    screen.lines = screen.refs.map(line)
                    screen.refs = []
                    for b in screen.blocks.indices {
                        screen.blocks[b].lines = screen.blocks[b].refs.map(line)
                        screen.blocks[b].refs = []
                    }
                    out[w].tabs[t].panes[p].screen = screen
                }
            }
        }
        lines = next
        return out
    }

    public mutating func clear() { lines = [:] }
}
