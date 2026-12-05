import SwiftUI
import TeminoRemoteKit

/// Picks the screen: sign-in, the machines, approval, or the level being
/// looked at; on an iPad (regular width) the window's tabs in a sidebar.
struct RootView: View {
    @Environment(Remote.self) private var remote
    @Environment(\.horizontalSizeClass) private var sizeClass
    @State private var columns = NavigationSplitViewVisibility.all

    var body: some View {
        let palette = Palette(theme: remote.windows.first?.theme ?? [:])
        Group {
            switch remote.phase {
            case .signedOut: SignInView()
            case .paused: PausedView()
            case .connecting, .online:
                if sizeClass == .regular, remote.at != nil, remote.pending == nil, !remote.denied, !remote.mismatch,
                   remote.level != .user {
                    // Side by side in portrait too: the tabs stay in view, as on the Mac.
                    NavigationSplitView(columnVisibility: $columns) {
                        Sidebar().navigationTitle(remote.machineName)
                    } detail: {
                        MainStack(strip: false)
                    }
                    .navigationSplitViewStyle(.balanced)
                } else {
                    MainStack(strip: true)
                }
            }
        }
        .environment(\.palette, palette)
        .preferredColorScheme(palette.isDark ? .dark : .light)
        .tint(palette.accent)
    }
}

/// The level being looked at, under a bar with where it is and the zoom
/// button; the tab strip above the pane on a phone, the key bar below it.
/// Pinching in steps out a level, pinching out steps back in.
struct MainStack: View {
    @Environment(Remote.self) private var remote
    @Environment(\.palette) private var palette
    let strip: Bool

    var body: some View {
        NavigationStack {
            LevelContent()
                .safeAreaInset(edge: .top, spacing: 0) {
                    if strip, showsTabs { TabStrip() }
                }
                .safeAreaInset(edge: .bottom, spacing: 0) {
                    if showsKeys {
                        KeyBar().background(alignment: .topLeading) { KeyInput().frame(width: 1, height: 1).opacity(0.01) }
                    }
                }
                .overlay(alignment: .top) { AlertsBanner() }
                .simultaneousGesture(MagnifyGesture().onEnded { value in
                    if value.magnification < 0.7 { remote.zoomOut() } else if value.magnification > 1.4 { remote.zoomIn() }
                })
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .principal) { Crumbs() }
                    ToolbarItem(placement: .topBarTrailing) {
                        Button { remote.zoomOut() } label: {
                            Image(systemName: "arrow.down.right.and.arrow.up.left")
                        }
                        .disabled(remote.level == .user)
                        .accessibilityLabel("Zoom Out")
                    }
                }
                .toolbarBackground(palette.panel, for: .navigationBar)
                .toolbarBackground(.visible, for: .navigationBar)
                .background(palette.bg)
        }
    }

    private var connected: Bool {
        remote.level != .user && remote.machine != nil && !remote.denied && !remote.mismatch && remote.pending == nil
            && remote.at != nil
    }

    private var showsTabs: Bool { connected && (remote.level == .pane || remote.level == .tab) }
    private var showsKeys: Bool { connected && remote.level == .pane && remote.currentPane != nil }
}

/// The screen for the level, or what stands before it (approval, denied, codes that don't match, connecting).
struct LevelContent: View {
    @Environment(Remote.self) private var remote

    var body: some View {
        if remote.level == .user || remote.machine == nil {
            MachinesView()
        } else if remote.mismatch {
            MismatchView()
        } else if remote.denied {
            DeniedView()
        } else if let code = remote.pending {
            ApprovalView(code: code)
        } else if remote.at == nil {
            ConnectingView()
        } else {
            switch remote.level {
            case .pane:
                if let pane = remote.currentPane { PaneView(pane: pane).id(pane.id) } else { ConnectingView() }
            case .tab: TabLevelView()
            case .window: WindowLevelView()
            case .machine, .user: MachineLevelView()
            }
        }
    }
}

/// "You › Mac › Window 1 › tab › pane", the deepest part bold; the relay's
/// state while it reconnects; a lock once the session is end to end.
struct Crumbs: View {
    @Environment(Remote.self) private var remote
    @Environment(\.palette) private var palette

    var body: some View {
        HStack(spacing: 6) {
            if remote.secure, remote.level != .user {
                Image(systemName: "lock.fill").font(.caption2).foregroundStyle(palette.faint)
                    .accessibilityLabel("End to end encrypted")
            }
            if let status = remote.status {
                Text(status).foregroundStyle(palette.waiting)
            } else {
                Text(crumbs).lineLimit(1).truncationMode(.head)
            }
        }
        .font(.subheadline)
    }

    private var crumbs: AttributedString {
        let parts = remote.crumbs
        var out = AttributedString()
        for (i, part) in parts.enumerated() {
            var piece = AttributedString(part)
            piece.foregroundColor = i == parts.count - 1 ? palette.text : palette.dim
            if i == parts.count - 1 { piece.font = .subheadline.weight(.semibold) }
            out.append(piece)
            if i < parts.count - 1 {
                var sep = AttributedString(" › ")
                sep.foregroundColor = palette.faint
                out.append(sep)
            }
        }
        return out
    }
}
