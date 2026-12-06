import Foundation

// Where the phone looks, and what it asks the Mac to send: only the
// watched panes' screens go out, so zoomed out costs next to nothing.
extension Remote {
    public var window: Window? { at.flatMap { at in windows.first { $0.no == at.window } } }
    public var tab: Tab? { window?.tab(at?.tab) }
    public var currentPane: Pane? { tab?.pane(at?.pane) }
    public var machineName: String { devices.first { $0.id == machine }?.name ?? "Temino" }
    public var desktops: [Device] { devices.filter(\.isDesktop) }

    /// "You › Mac › Window 1 › tab › pane", as deep as the level shows.
    public var crumbs: [String] {
        guard level != .user, machine != nil else { return ["You"] }
        let all = ["You", machineName, window.map { "Window \($0.no)" }, tab?.title, currentPane?.title]
        let depth = Level.allCases.count - level.rawValue
        return all.prefix(depth).compactMap { $0 }
    }

    /// Who this phone is signed in as: "you@example.com (Google)".
    public var phoneAccount: String { devices.first { $0.id == me }?.account ?? "" }

    /// Signed in to another account than the Mac whose code was scanned: no
    /// Mac of this account is online, and its email isn't this one's. (Apple
    /// and Google with the same address share an account.)
    public var wrongAccount: Bool {
        guard let mac = macAccount, !mac.isEmpty, let mine = devices.first(where: { $0.id == me })?.email, !mine.isEmpty else {
            return false
        }
        let macEmail = mac.replacing(/\s\((Apple|Google)\)$/, with: "").lowercased()
        return mine.lowercased() != macEmail && !desktops.contains(where: \.online)
    }

    /// A Mac's QR code link (`…/app#for=…&mac=…`): the account that Mac is
    /// signed in with, for the sign-in screen, and the Mac to ask.
    public func takeHint(_ url: URL) {
        let items = URLComponents(string: "?" + (url.fragment ?? url.query ?? ""))?.queryItems ?? []
        if let account = items.first(where: { $0.name == "for" })?.value {
            macAccount = account.isEmpty ? nil : String(account.prefix(160))
        }
        if let mac = items.first(where: { $0.name == "mac" })?.value, !mac.isEmpty {
            prefs.set(String(mac.prefix(160)), forKey: "temino-machine")
            if mac != machine, devices.contains(where: { $0.id == mac && $0.online }) { start(mac) }
        }
    }

    /// Settles `at` on what's there: the window, tab and pane it was on if
    /// they still are, else the window's tab in front and its focused pane.
    func settle() {
        guard let w = window ?? windows.first else {
            at = nil
            return
        }
        var jumped = false
        if follow > 0, w.tabs.count > follow {
            follow = 0
            if let u = w.tab(w.active), !u.panes.isEmpty {
                at = Location(window: w.no, tab: u.index, pane: u.focus)
                jumped = true
            }
            starting = true
        }
        let here = at?.window == w.no ? at : nil
        var t = here.flatMap { w.tab($0.tab) } ?? w.tab(w.active) ?? w.tabs.first
        // A tab with no terminal (Settings) can't take input: use the first that has one.
        if let shown = t, shown.panes.isEmpty { t = w.tabs.first { !$0.panes.isEmpty } ?? shown }
        guard let t else {
            at = nil
            return
        }
        let p = here.flatMap { t.pane($0.pane) } ?? t.pane(t.focus) ?? t.panes.first
        let next = Location(window: w.no, tab: t.index, pane: p?.id)
        let moved = jumped || at != next
        at = next
        if moved { watch() }
    }

    /// Asks for the screens the level shows: the pane, or the tab's panes.
    func watch() {
        guard let at else { return send(.watch([])) }
        let panes: [[Int]] = switch level {
        case .pane: at.pane.map { [[at.window, $0]] } ?? []
        case .tab: tab?.panes.map { [at.window, $0.id] } ?? []
        default: []
        }
        send(.watch(panes))
    }

    /// Goes to `level`, at that window, tab and pane if given. A tab given
    /// without a pane means its focused pane. A pane opened here is the one
    /// in front on the Mac too.
    public func go(_ level: Level, window: Int? = nil, tab: Int? = nil, pane: Int? = nil) {
        self.level = level
        if let current = at ?? windows.first.map({ Location(window: $0.no, tab: $0.active, pane: nil) }) {
            var next = current
            if let window { next.window = window }
            if let tab {
                next.tab = tab
                next.pane = pane ?? windows.first { $0.no == next.window }?.tab(tab)?.focus
            } else if let pane {
                next.pane = pane
            }
            at = next
        }
        if level == .pane, let at, let pane = at.pane { send(.focus(window: at.window, pane: pane)) }
        watch()
    }

    public func zoomOut() {
        if let out = level.out { go(out) }
    }

    public func zoomIn() {
        if let inner = level.in, machine != nil { go(inner) }
    }

    /// A machine on the account: drive it (asking in, if it's another).
    public func open(_ device: Device) {
        guard device.online else { return }
        if device.id != machine || session == nil { start(device.id) }
        go(.machine)
    }

    /// Tab `index`, or with `pane` that pane of it: it opens here, and comes
    /// to the front on the Mac too.
    public func switchTab(_ index: Int, pane: Int? = nil) {
        guard let w = window, let u = w.tab(index) else { return }
        if pane == nil { send(.tab(window: w.no, index: index, tab: u.stable)) }
        go(pane == nil && level == .tab ? .tab : .pane, tab: u.index, pane: pane ?? u.focus)
    }

    /// The next or previous row down the tab list (a sideways swipe).
    public func step(_ by: Int) {
        guard let w = window, let at else { return }
        let rows = RowStop.inOrder(w)
        guard let i = rows.firstIndex(where: { $0.tab == at.tab && $0.pane == at.pane }) ?? rows.firstIndex(where: { $0.tab == at.tab }),
              rows.indices.contains(i + by) else { return }
        switchTab(rows[i + by].tab, pane: rows[i + by].pane)
    }

    /// A new tab in the usual shell, or `shell`. The phone goes to it once
    /// the Mac has it; what's typed meanwhile waits for its prompt.
    public func newTab(shell: String? = nil) {
        guard let w = window else { return }
        follow = w.tabs.count
        send(.newTab(window: w.no, shell: shell))
        if level == .tab { level = .pane }
        // No tab after all: type where you were.
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(6))
            guard let self, self.follow > 0 || self.starting else { return }
            self.follow = 0
            self.flushHeld()
        }
    }

    public func closeTab(_ index: Int) {
        guard let w = window else { return }
        send(.closeTab(window: w.no, index: index, tab: w.tab(index)?.stable))
    }

    public func newWindow() {
        guard let at else { return }
        send(.newWindow(window: at.window))
    }
}
