import Foundation

/// A message to the desktop, inside the session.
public enum ClientMessage: Equatable, Sendable {
    /// `[window, pane]` pairs whose screens to send; replaces the last watch.
    case watch([[Int]])
    /// Switch the desktop to that tab. `tab` is the tab's own id (`Tab.stable`),
    /// which the desktop goes by when it's given: the tab at `index` may be
    /// another by the time the message arrives.
    case tab(window: Int, index: Int, tab: Int? = nil)
    case focus(window: Int, pane: Int)
    case text(window: Int, pane: Int, text: String)
    case key(window: Int, pane: Int, key: String, mods: [Modifier])
    case newTab(window: Int, shell: String?)
    case closeTab(window: Int, index: Int, tab: Int? = nil)
    case newWindow(window: Int)

    public var json: String {
        var object: [String: Any]
        switch self {
        case .watch(let panes): object = ["type": "watch", "panes": panes]
        case .tab(let w, let index, let tab):
            object = ["type": "tab", "window": w, "index": index]
            if let tab { object["tab"] = tab }
        case .focus(let w, let pane): object = ["type": "focus", "window": w, "pane": pane]
        case .text(let w, let pane, let text): object = ["type": "text", "window": w, "pane": pane, "text": text]
        case .key(let w, let pane, let key, let mods):
            object = ["type": "key", "window": w, "pane": pane, "key": key, "mods": mods.map(\.rawValue)]
        case .newTab(let w, let shell):
            object = ["type": "new_tab", "window": w]
            if let shell { object["shell"] = shell }
        case .closeTab(let w, let index, let tab):
            object = ["type": "close_tab", "window": w, "index": index]
            if let tab { object["tab"] = tab }
        case .newWindow(let w): object = ["type": "new_window", "window": w]
        }
        let data = (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])) ?? Data()
        return String(decoding: data, as: UTF8.self)
    }

    /// Typing that moves the pane's tab forward on the desktop.
    public var isInput: Bool {
        switch self {
        case .text, .key: true
        default: false
        }
    }
}

public enum Modifier: String, Sendable, CaseIterable {
    case shift, ctrl, alt, cmd
}

/// The keys the desktop knows by name; anything else goes as one character.
public enum NamedKey: String, Sendable, CaseIterable {
    case up = "Up", down = "Down", left = "Left", right = "Right"
    case home = "Home", end = "End", pageUp = "PageUp", pageDown = "PageDown"
    case delete = "Delete", backspace = "Backspace", tab = "Tab", enter = "Enter", escape = "Escape"
}
