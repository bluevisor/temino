import Foundation

// Typing goes straight to the pane, a key or a run of text at a time, like
// at the Mac: its own editor shows it, completes it, and runs it on Return.
// Text, keys and focus bring the pane's tab forward on the desktop.
extension Remote {
    /// A key by name (NamedKey) or one character, to the pane being looked at.
    public func key(_ key: String, mods: [Modifier] = []) {
        guard let at, let pane = at.pane else { return }
        if follow > 0 || starting { return held.append(.key(key, mods)) }
        send(.key(window: at.window, pane: pane, key: key, mods: mods))
    }

    public func key(_ key: NamedKey, mods: [Modifier] = []) { self.key(key.rawValue, mods: mods) }

    public func text(_ text: String) {
        guard let at, let pane = at.pane, !text.isEmpty else { return }
        if follow > 0 || starting { return held.append(.text(text)) }
        send(.text(window: at.window, pane: pane, text: text))
    }

    /// Sends what was typed while a new tab's shell started.
    func flushHeld() {
        starting = false
        let queued = held
        held = []
        Task { [weak self] in
            for item in queued {
                switch item {
                case .text(let text): self?.text(text)
                case .key(let key, let mods): self?.key(key, mods: mods)
                }
            }
        }
    }

    /// A tab whose agent goes from running to waiting or done gets an alert,
    /// unless you're already looking at it.
    func notice() {
        var seen = Set<String>()
        for w in windows {
            for t in w.tabs {
                for p in t.panes {
                    let id = "\(w.no):\(p.id)"
                    let was = agents[id] ?? nil
                    seen.insert(id)
                    agents[id] = p.agent
                    let looking = level == .pane && at?.window == w.no && at?.pane == p.id && visible
                    let wants = p.agent == .waiting || p.agent == .done
                    if wants, let agent = p.agent, was != nil, was != p.agent, !looking {
                        let alert = AgentAlert(id: id, window: w.no, tab: t.index, pane: p.id, state: agent, title: t.title, what: p.title)
                        if let i = alerts.firstIndex(where: { $0.id == id }) { alerts[i] = alert } else { alerts.append(alert) }
                    } else if !wants || looking {
                        alerts.removeAll { $0.id == id }
                    }
                }
            }
        }
        alerts.removeAll { !seen.contains($0.id) }
    }

    public enum Answer: Sendable { case allow, deny, open, dismiss }

    /// Answers an agent's alert. Claude Code's prompt: Return takes the
    /// first choice (yes), Esc declines.
    public func answer(_ alert: AgentAlert, _ answer: Answer) {
        alerts.removeAll { $0.id == alert.id }
        switch answer {
        case .allow: send(.key(window: alert.window, pane: alert.pane, key: NamedKey.enter.rawValue, mods: []))
        case .deny: send(.key(window: alert.window, pane: alert.pane, key: NamedKey.escape.rawValue, mods: []))
        case .open: go(.pane, window: alert.window, tab: alert.tab, pane: alert.pane)
        case .dismiss: break
        }
    }
}
