import Foundation

// The desktop's outline: windows, their tabs, the tabs' panes, and the
// screens of the watched panes. A full state goes out whenever anything in
// it changes, at most every 150 ms per window.

/// What an agent in a pane (or tab) is doing.
public enum AgentState: String, Sendable, Decodable {
    case idle, running, waiting, done

    /// How much it wants you, for a window's dot: waiting and done first.
    public var rank: Int {
        switch self {
        case .idle: 1
        case .running: 2
        case .waiting, .done: 3
        }
    }
}

public struct Pane: Equatable, Sendable, Decodable, Identifiable {
    public var id: Int
    public var number: Int?
    public var title: String
    public var cwd: String?
    public var agent: AgentState?
    public var screen: Screen?

    private enum Keys: String, CodingKey { case id, number, title, cwd, agent, screen }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        id = try c.decode(Int.self, forKey: .id)
        number = try c.decodeIfPresent(Int.self, forKey: .number)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        cwd = try c.decodeIfPresent(String.self, forKey: .cwd)
        agent = try? c.decodeIfPresent(AgentState.self, forKey: .agent)
        screen = try c.decodeIfPresent(Screen.self, forKey: .screen)
    }
}

public struct Tab: Equatable, Sendable, Decodable, Identifiable {
    public var index: Int
    /// The tab's own id on the desktop, the same wherever the tab moves to
    /// (nil from a desktop that doesn't send one).
    public var stable: Int?
    public var number: Int?
    /// A split tab the Mac's sidebar shows as a group, a row per pane.
    public var group: Bool?
    public var title: String
    public var color: String?
    public var agent: AgentState?
    /// The pane with the keyboard.
    public var focus: Int?
    public var panes: [Pane]
    public var id: Int { index }

    private enum Keys: String, CodingKey {
        case index, number, group, title, color, agent, focus, panes
        case stable = "id"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        index = try c.decode(Int.self, forKey: .index)
        stable = try c.decodeIfPresent(Int.self, forKey: .stable)
        number = try c.decodeIfPresent(Int.self, forKey: .number)
        group = try c.decodeIfPresent(Bool.self, forKey: .group)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        color = try c.decodeIfPresent(String.self, forKey: .color)
        agent = try? c.decodeIfPresent(AgentState.self, forKey: .agent)
        focus = try c.decodeIfPresent(Int.self, forKey: .focus)
        panes = try c.decodeIfPresent([Pane].self, forKey: .panes) ?? []
    }

    public func pane(_ id: Int?) -> Pane? { panes.first { $0.id == id } }
}

public struct Window: Equatable, Sendable, Decodable, Identifiable {
    public var no: Int
    public var title: String
    /// The tab in front on the Mac.
    public var active: Int
    /// The Mac's palette: background, surface, raised, divider, text, dim,
    /// faint, accent, success, error, warning, string, variable, cursor.
    public var theme: [String: String]
    /// Shells a new tab can start in, the usual one first.
    public var shells: [String]
    public var tabs: [Tab]
    public var id: Int { no }

    private enum Keys: String, CodingKey { case no, title, active, theme, shells, tabs }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        no = try c.decode(Int.self, forKey: .no)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        active = try c.decodeIfPresent(Int.self, forKey: .active) ?? 0
        theme = (try? c.decodeIfPresent([String: String].self, forKey: .theme)) ?? [:]
        shells = try c.decodeIfPresent([String].self, forKey: .shells) ?? []
        tabs = try c.decodeIfPresent([Tab].self, forKey: .tabs) ?? []
    }

    public func tab(_ index: Int?) -> Tab? { tabs.first { $0.index == index } }

    /// The most urgent agent state across its tabs.
    public var agent: AgentState? {
        tabs.compactMap(\.agent).max { $0.rank < $1.rank }
    }
}

/// A message from the desktop, inside the session.
public enum HostMessage: Sendable {
    /// Waiting for you to allow this device on the Mac; it shows `code`.
    case pending(code: String)
    /// The Mac said no, or disconnected this device.
    case denied
    case hello(device: String, version: String)
    case state([Window])
    case error(String)
    case other(String)

    private struct Head: Decodable {
        var type: String
        var code: String?
        var device: String?
        var version: String?
        var error: String?
    }

    private struct StateBody: Decodable { var windows: [Window] }

    public init(json: Data) throws {
        let head = try JSONDecoder().decode(Head.self, from: json)
        switch head.type {
        case "pending": self = .pending(code: head.code ?? "")
        case "denied": self = .denied
        case "hello": self = .hello(device: head.device ?? "", version: head.version ?? "")
        case "state": self = .state(try JSONDecoder().decode(StateBody.self, from: json).windows)
        case "error": self = .error(head.error ?? "")
        default: self = .other(head.type)
        }
    }
}
