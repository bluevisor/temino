import SwiftUI
import TeminoRemoteKit

/// The window's tabs along the top on a phone, numbered as on the Mac: tap
/// to switch (a split tab's pane, to that pane), × closes the current tab,
/// + opens one (with a choice of shell when the Mac has several).
struct TabStrip: View {
    @Environment(Remote.self) private var remote
    @Environment(\.palette) private var palette

    var body: some View {
        if let w = remote.window, let at = remote.at {
            let rows = TabRow.of(w)
            ScrollViewReader { proxy in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(rows) { row in
                            if row.group { group(row, at: at, closable: rows.count > 1) } else { chip(row, at: at, closable: rows.count > 1) }
                        }
                        addButton(w.shells)
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                }
                // Center the current tab when it changes, not on every state.
                .onChange(of: at.tab, initial: true) { _, tab in
                    withAnimation { proxy.scrollTo(tab, anchor: .center) }
                }
            }
            .background(palette.panel)
            .overlay(alignment: .bottom) { Rectangle().fill(palette.line).frame(height: 1) }
        }
    }

    private func chip(_ row: TabRow, at: Location, closable: Bool) -> some View {
        let current = row.tab.index == at.tab
        return HStack(spacing: 6) {
            if let color = row.tab.color.flatMap(Color.init(css:)) {
                RoundedRectangle(cornerRadius: 1.5).fill(color).frame(width: 3, height: 16)
            }
            NumberBadge(number: row.number, agent: row.tab.agent)
            Text(row.tab.title).lineLimit(1).frame(maxWidth: 140)
            if current && closable { close(row.tab.index) }
        }
        .font(.subheadline)
        .foregroundStyle(current ? palette.text : palette.dim)
        .padding(.horizontal, 8)
        .frame(height: 34)
        .background(current ? palette.raised : .clear, in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(current ? palette.accent.opacity(0.6) : palette.line))
        .contentShape(Rectangle())
        .onTapGesture { remote.switchTab(row.tab.index) }
        .id(row.tab.index)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(current ? [.isButton, .isSelected] : .isButton)
    }

    private func group(_ row: TabRow, at: Location, closable: Bool) -> some View {
        let current = row.tab.index == at.tab
        return HStack(spacing: 4) {
            if let color = row.tab.color.flatMap(Color.init(css:)) {
                RoundedRectangle(cornerRadius: 1.5).fill(color).frame(width: 3, height: 16)
            }
            Text(row.tab.title).font(.caption).foregroundStyle(palette.faint).lineLimit(1).frame(maxWidth: 90)
                .onTapGesture { remote.switchTab(row.tab.index) }
            ForEach(row.panes) { item in
                let lit = current && item.pane.id == at.pane
                HStack(spacing: 5) {
                    NumberBadge(number: item.number, agent: item.pane.agent)
                    Text(item.pane.title).lineLimit(1).frame(maxWidth: 120)
                }
                .font(.subheadline)
                .foregroundStyle(lit ? palette.text : palette.dim)
                .padding(.horizontal, 6)
                .frame(height: 28)
                .background(lit ? palette.raised : .clear, in: RoundedRectangle(cornerRadius: 6))
                .contentShape(Rectangle())
                .onTapGesture { remote.switchTab(row.tab.index, pane: item.pane.id) }
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(lit ? [.isButton, .isSelected] : .isButton)
            }
            if current && closable { close(row.tab.index) }
        }
        .padding(.horizontal, 6)
        .frame(height: 34)
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(current ? palette.accent.opacity(0.6) : palette.line))
        .id(row.tab.index)
    }

    private func close(_ index: Int) -> some View {
        Button { remote.closeTab(index) } label: {
            Image(systemName: "xmark").font(.caption2.weight(.bold)).foregroundStyle(palette.faint).frame(width: 18, height: 18)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Close Tab")
    }

    @ViewBuilder private func addButton(_ shells: [String]) -> some View {
        let label = Image(systemName: "plus").frame(width: 34, height: 34)
            .background(RoundedRectangle(cornerRadius: 8).strokeBorder(palette.line))
            .foregroundStyle(palette.dim)
        if shells.count < 2 {
            Button { remote.newTab() } label: { label }.buttonStyle(.plain).accessibilityLabel("New Tab")
        } else {
            Menu {
                ForEach(Array(shells.enumerated()), id: \.offset) { i, shell in
                    Button(i == 0 ? "\(shell) (usual)" : shell) { remote.newTab(shell: shell) }
                }
            } label: { label }
            .accessibilityLabel("New Tab")
        }
    }
}
