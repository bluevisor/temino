import SwiftUI
import TeminoRemoteKit

/// "2 panes · ~/src", leaving out what's empty.
private func joined(_ parts: String...) -> String { parts.filter { !$0.isEmpty }.joined(separator: " · ") }

/// Column widths for the zoomed-out grids: one column on a phone, more on an iPad.
private func columns(min: CGFloat) -> [GridItem] { [GridItem(.adaptive(minimum: min), spacing: 8)] }

/// The tab level: every pane of the tab, small and live. Tap one to open it.
struct TabLevelView: View {
    @Environment(Remote.self) private var remote
    @Environment(\.palette) private var palette

    var body: some View {
        ScrollView {
            if let w = remote.window, let tab = remote.tab {
                let row = TabRow.of(w).first { $0.tab.index == tab.index }
                LazyVGrid(columns: columns(min: 160), spacing: 8) {
                    ForEach(tab.panes) { pane in
                        Button { remote.go(.pane, pane: pane.id) } label: {
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 6) {
                                    if let item = row?.panes.first(where: { $0.pane.id == pane.id }), row?.group == true {
                                        NumberBadge(number: item.number, agent: pane.agent)
                                    } else {
                                        StateDot(state: pane.agent, hidden: pane.agent == nil)
                                    }
                                    Text(pane.title).font(.caption).foregroundStyle(palette.dim).lineLimit(1)
                                }
                                MiniScreen(pane: pane)
                            }
                            .padding(6)
                            .frame(height: 180)
                            .background(palette.bg, in: RoundedRectangle(cornerRadius: 8))
                            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(pane.id == remote.at?.pane ? palette.accent : palette.line))
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(12)
            }
        }
        .background(palette.bg)
    }
}

/// The window level: its tabs as the Mac's sidebar lists them, with color,
/// agent state and pane count. A tab opens to its panes; a split tab's row
/// to that pane.
struct WindowLevelView: View {
    @Environment(Remote.self) private var remote
    @Environment(\.palette) private var palette

    var body: some View {
        ScrollView {
            if let w = remote.window {
                LazyVGrid(columns: columns(min: 300), spacing: 8) {
                    ForEach(TabRow.of(w)) { row in
                        if row.group {
                            GroupCard(row: row, current: row.tab.index == w.active, lit: row.tab.focus, folders: true) { pane in
                                remote.go(.pane, tab: row.tab.index, pane: pane)
                            }
                        } else {
                            Button { remote.go(.tab, tab: row.tab.index) } label: {
                                TabCard(row: row, subtitle: joined("\(row.panes.count) pane\(row.panes.count == 1 ? "" : "s")", homePath(row.panes.first?.pane.cwd)))
                                    .card(current: row.tab.index == w.active)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                .padding(12)
                NewTabButtons(shells: w.shells).padding(.horizontal, 12)
            }
        }
        .background(palette.bg)
    }
}

/// The machine level: this Temino's windows. Tap one for its tabs.
struct MachineLevelView: View {
    @Environment(Remote.self) private var remote
    @Environment(\.palette) private var palette

    var body: some View {
        ScrollView {
            LazyVGrid(columns: columns(min: 300), spacing: 8) {
                ForEach(remote.windows) { w in
                    Button {
                        let tab = w.tab(w.active)
                        remote.go(.window, window: w.no, tab: tab?.index, pane: tab?.focus)
                    } label: {
                        HStack(spacing: 12) {
                            StateDot(state: w.agent, hidden: w.agent == nil)
                            TitleStack(title: "Window \(w.no)", subtitle: joined("\(w.tabs.count) tab\(w.tabs.count == 1 ? "" : "s")", w.title))
                        }
                        .card(current: w.no == remote.at?.window)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(12)
            Button("New Window", systemImage: "macwindow.badge.plus") { remote.newWindow() }
                .buttonStyle(.bordered)
                .padding(.horizontal, 12)
        }
        .background(palette.bg)
    }
}

/// A one-pane tab's card: its color, number and title, and `subtitle` under them.
struct TabCard: View {
    let row: TabRow
    var subtitle: String?

    var body: some View {
        HStack(spacing: 10) {
            RoundedRectangle(cornerRadius: 2)
                .fill(row.tab.color.flatMap(Color.init(css:)) ?? .clear)
                .frame(width: 4)
                .frame(maxHeight: .infinity)
            NumberBadge(number: row.number, agent: row.tab.agent)
            TitleStack(title: row.tab.title, subtitle: subtitle)
        }
        .fixedSize(horizontal: false, vertical: true)
    }
}

/// A split tab, as the Mac's sidebar draws it: its name over a card in its
/// color with a row per pane, pane `lit` lit while it's the current tab.
struct GroupCard: View {
    @Environment(\.palette) private var palette
    let row: TabRow
    let current: Bool
    let lit: Int?
    var folders = false
    let open: (Int) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(row.tab.title).font(.caption).foregroundStyle(palette.dim).padding(.horizontal, 4)
            VStack(spacing: 2) {
                ForEach(row.panes) { item in
                    Button { open(item.pane.id) } label: {
                        HStack(spacing: 10) {
                            NumberBadge(number: item.number, agent: item.pane.agent)
                            TitleStack(title: item.pane.title, subtitle: folders ? homePath(item.pane.cwd) : nil)
                        }
                        .padding(.horizontal, 9)
                        .padding(.vertical, 6)
                        .background(current && item.pane.id == lit ? palette.accent.opacity(0.1) : .clear, in: RoundedRectangle(cornerRadius: 7))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(3)
            .background(palette.panel, in: RoundedRectangle(cornerRadius: 10))
            .overlay(alignment: .leading) {
                RoundedRectangle(cornerRadius: 2).fill(row.tab.color.flatMap(Color.init(css:)) ?? .clear).frame(width: 3).padding(.vertical, 6)
            }
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(current ? palette.accent : palette.line))
        }
    }
}

/// New Tab: one button for the usual shell, or one per shell the Mac has.
struct NewTabButtons: View {
    @Environment(Remote.self) private var remote
    let shells: [String]

    var body: some View {
        HStack {
            if shells.count < 2 {
                Button("New Tab", systemImage: "plus") { remote.newTab() }
            } else {
                ForEach(shells, id: \.self) { shell in
                    Button("New \(shell) Tab", systemImage: "plus") { remote.newTab(shell: shell) }
                }
            }
        }
        .buttonStyle(.bordered)
    }
}
