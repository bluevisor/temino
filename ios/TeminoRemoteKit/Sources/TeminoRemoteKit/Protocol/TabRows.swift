import Foundation

/// A window's tab list as the Mac's sidebar shows it (relay/public/rows.js):
/// a row per tab, or for a split tab, a group with a row per pane. Numbers
/// run straight down the list, a group's panes one apiece, as ⌘1…9 count
/// them on the Mac, which sends each one; an older Mac sends none, so they
/// are counted here, a split tab always a group.
public struct TabRow: Identifiable, Equatable, Sendable {
    public struct Item: Identifiable, Equatable, Sendable {
        public var pane: Pane
        public var number: Int
        public var id: Int { pane.id }
    }

    public var tab: Tab
    public var number: Int
    public var group: Bool
    public var panes: [Item]
    public var id: Int { tab.index }

    /// One per tab with a terminal (a Settings tab has none).
    public static func of(_ window: Window) -> [TabRow] {
        var next = 1
        return window.tabs.filter { !$0.panes.isEmpty }.map { t in
            let group = t.group ?? (t.panes.count > 1)
            let number = t.number ?? next
            let panes = t.panes.enumerated().map { i, p in Item(pane: p, number: p.number ?? (group ? number + i : number)) }
            next = number + (group ? t.panes.count : 1)
            return TabRow(tab: t, number: number, group: group, panes: panes)
        }
    }
}

/// A row in order down the list: where a sideways step goes next. A
/// one-pane tab's row is its focused pane.
public struct RowStop: Equatable, Sendable {
    public var tab: Int
    public var pane: Int?
    public var number: Int

    public static func inOrder(_ window: Window) -> [RowStop] {
        TabRow.of(window).flatMap { g in
            g.group ? g.panes.map { RowStop(tab: g.tab.index, pane: $0.pane.id, number: $0.number) }
                : [RowStop(tab: g.tab.index, pane: g.tab.focus, number: g.number)]
        }
    }
}
