import SwiftUI
import TeminoRemoteKit

/// Temino Remote: drives a desktop Temino from an iPhone or iPad, end to
/// end encrypted through the relay. TeminoRemoteKit does the work; these
/// are its views.
@main
struct TeminoRemoteApp: App {
    @State private var remote = Remote(vault: Vault(KeychainStore()))
    @State private var input = InputState()
    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(remote)
                .environment(input)
                .task { await launch() }
                // A Mac's QR link, once a universal link or the temino:// scheme carries it.
                .onOpenURL { remote.takeHint($0) }
                .onChange(of: scenePhase) { _, phase in remote.setVisible(phase == .active) }
        }
    }

    private func launch() async {
        #if DEBUG
        if await DevHooks.start(remote) { return }
        #endif
        remote.connect()
    }
}
