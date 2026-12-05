import SwiftUI
import TeminoRemoteKit

/// The iPad's sidebar: the window's tabs as the Mac's sidebar lists them,
/// a split tab's panes under its name, and New Tab.
struct Sidebar: View {
    @Environment(Remote.self) private var remote
    @Environment(\.palette) private var palette

    var body: some View {
        List {
            if let w = remote.window, let at = remote.at {
                ForEach(TabRow.of(w)) { row in
                    if row.group {
                        Section {
                            ForEach(row.panes) { item in
                                line(number: item.number, agent: item.pane.agent, title: item.pane.title, subtitle: homePath(item.pane.cwd),
                                     current: row.tab.index == at.tab && item.pane.id == at.pane) {
                                    remote.switchTab(row.tab.index, pane: item.pane.id)
                                }
                            }
                        } header: {
                            HStack(spacing: 6) {
                                if let color = row.tab.color.flatMap(Color.init(css:)) { Circle().fill(color).frame(width: 7, height: 7) }
                                Text(row.tab.title)
                            }
                        }
                    } else {
                        line(number: row.number, agent: row.tab.agent, title: row.tab.title, subtitle: homePath(row.panes.first?.pane.cwd),
                             current: row.tab.index == at.tab, color: row.tab.color) {
                            remote.switchTab(row.tab.index)
                        }
                    }
                }
                Section {
                    if w.shells.count < 2 {
                        Button("New Tab", systemImage: "plus") { remote.newTab() }
                    } else {
                        ForEach(w.shells, id: \.self) { shell in
                            Button("New \(shell) Tab", systemImage: "plus") { remote.newTab(shell: shell) }
                        }
                    }
                }
                .listRowBackground(palette.panel)
            }
        }
        .listStyle(.sidebar)
        .scrollContentBackground(.hidden)
        .background(palette.panel)
    }

    private func line(number: Int, agent: AgentState?, title: String, subtitle: String, current: Bool, color: String? = nil,
                      action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                NumberBadge(number: number, agent: agent)
                TitleStack(title: title, subtitle: subtitle)
                if let color = color.flatMap(Color.init(css:)) {
                    RoundedRectangle(cornerRadius: 1.5).fill(color).frame(width: 3, height: 22)
                }
            }
        }
        .buttonStyle(.plain)
        .listRowBackground(current ? palette.accent.opacity(0.16) : palette.panel)
        .accessibilityAddTraits(current ? .isSelected : [])
    }
}
