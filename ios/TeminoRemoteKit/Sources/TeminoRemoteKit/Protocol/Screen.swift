import Foundation

// A pane's screen as the Mac sends it (docs/remote-control.md, "Protocol"):
// a full-screen program's grid, or the last command blocks and the Mac's
// command line. Lines arrive by key (see LineCache); `lines` holds them
// once resolved.

/// A stretch of one line in one style: `[text, fg, bg, flags]`, the colors
/// already resolved through the Mac's theme.
public struct Run: Equatable, Hashable, Sendable, Decodable {
    public var text: String
    public var fg: String?
    public var bg: String?
    public var flags: Int

    public static let bold = 1, italic = 2, underline = 4, strikeout = 8, wide = 16

    public init(_ text: String, fg: String? = nil, bg: String? = nil, flags: Int = 0) {
        self.text = text
        self.fg = fg
        self.bg = bg
        self.flags = flags
    }

    public init(from decoder: Decoder) throws {
        var c = try decoder.unkeyedContainer()
        text = try c.decodeIfPresent(String.self) ?? ""
        fg = c.isAtEnd ? nil : try c.decodeIfPresent(String.self)
        bg = c.isAtEnd ? nil : try c.decodeIfPresent(String.self)
        flags = c.isAtEnd ? 0 : try c.decodeIfPresent(Int.self) ?? 0
    }

    public func has(_ flag: Int) -> Bool { flags & flag != 0 }
}

public typealias Line = [Run]

/// How a line stands in a state: whole (`{"k","v"}`), by key alone (`{"k"}`,
/// unchanged since the last state), or as bare runs from an older Mac.
public enum LineRef: Equatable, Sendable, Decodable {
    case keyed(String, Line?)
    case bare(Line)

    private enum Keys: String, CodingKey { case k, v }

    public init(from decoder: Decoder) throws {
        if let runs = try? decoder.singleValueContainer().decode(Line.self) {
            self = .bare(runs)
            return
        }
        let c = try decoder.container(keyedBy: Keys.self)
        let key = (try? c.decode(String.self, forKey: .k)) ?? (try? c.decode(Int.self, forKey: .k)).map(String.init) ?? ""
        self = .keyed(key, try c.decodeIfPresent(Line.self, forKey: .v))
    }
}

/// A finished or running command and its output.
public struct Block: Equatable, Sendable, Decodable, Identifiable {
    public var id: Int
    public var kind: String
    public var command: String
    public var cwd: String
    public var branch: String?
    public var exit: Int?
    public var running: Bool
    public var secs: Double
    public var refs: [LineRef]
    /// `[row, column]` in `lines`, for a running program that reads a line.
    public var cursor: [Int]?
    public var lines: [Line] = []

    private enum Keys: String, CodingKey { case id, kind, command, cwd, branch, exit, running, secs, lines, cursor }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        id = try c.decodeIfPresent(Int.self, forKey: .id) ?? 0
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? "command"
        command = try c.decodeIfPresent(String.self, forKey: .command) ?? ""
        cwd = try c.decodeIfPresent(String.self, forKey: .cwd) ?? ""
        branch = try c.decodeIfPresent(String.self, forKey: .branch)
        exit = try c.decodeIfPresent(Int.self, forKey: .exit)
        running = try c.decodeIfPresent(Bool.self, forKey: .running) ?? false
        secs = try c.decodeIfPresent(Double.self, forKey: .secs) ?? 0
        refs = try c.decodeIfPresent([LineRef].self, forKey: .lines) ?? []
        cursor = try c.decodeIfPresent([Int].self, forKey: .cursor)
    }
}

/// The Mac's completion menu: `items` of `[label, kind]`.
public struct Menu: Equatable, Sendable, Decodable {
    public var items: [[String]]
    public var selected: Int
}

/// The Mac's command line: what's typed, in its syntax colors, the cursor
/// (in code points), and the grey suggestion after it.
public struct Editor: Equatable, Sendable, Decodable {
    public var text: String
    public var runs: [Run]
    public var cursor: Int
    public var cwd: String
    public var branch: String?
    public var suggestion: String?
    public var ai: Bool
    public var menu: Menu?

    private enum Keys: String, CodingKey { case text, runs, cursor, cwd, branch, suggestion, ai, menu }

    public init(text: String, runs: [Run] = [], cursor: Int, cwd: String = "", branch: String? = nil, suggestion: String? = nil) {
        self.text = text
        self.runs = runs
        self.cursor = cursor
        self.cwd = cwd
        self.branch = branch
        self.suggestion = suggestion
        ai = false
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
        runs = try c.decodeIfPresent([Run].self, forKey: .runs) ?? []
        cursor = try c.decodeIfPresent(Int.self, forKey: .cursor) ?? 0
        cwd = try c.decodeIfPresent(String.self, forKey: .cwd) ?? ""
        branch = try c.decodeIfPresent(String.self, forKey: .branch)
        suggestion = try c.decodeIfPresent(String.self, forKey: .suggestion)
        ai = try c.decodeIfPresent(Bool.self, forKey: .ai) ?? false
        menu = try c.decodeIfPresent(Menu.self, forKey: .menu)
    }

    /// The command line in the Mac's colors: its runs when they spell the
    /// text, else the text plain (nil color: the theme's text).
    public var colored: [Run] {
        let have = runs.map(\.text).joined()
        if have == text { return runs }
        if !have.isEmpty, text.hasPrefix(have) { return runs + [Run(String(text.dropFirst(have.count)))] }
        return [Run(text)]
    }
}

public struct Screen: Equatable, Sendable, Decodable {
    public enum Mode: String, Sendable { case blocks, grid }

    public var mode: Mode
    public var columns: Int
    /// Grid mode: the screen's rows.
    public var refs: [LineRef]
    public var lines: [Line] = []
    /// Grid mode: `[row, column]`, or nil while the program hides it.
    public var cursor: [Int]?
    /// Blocks mode: the last commands, then the command line (nil while a command runs).
    public var blocks: [Block]
    public var editor: Editor?

    private enum Keys: String, CodingKey { case mode, columns, lines, cursor, blocks, editor }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        mode = Mode(rawValue: try c.decodeIfPresent(String.self, forKey: .mode) ?? "") ?? .blocks
        columns = try c.decodeIfPresent(Int.self, forKey: .columns) ?? 80
        refs = try c.decodeIfPresent([LineRef].self, forKey: .lines) ?? []
        cursor = try c.decodeIfPresent([Int].self, forKey: .cursor)
        blocks = try c.decodeIfPresent([Block].self, forKey: .blocks) ?? []
        editor = try c.decodeIfPresent(Editor.self, forKey: .editor)
    }
}
