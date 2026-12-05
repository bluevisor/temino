#if DEBUG
import SwiftUI
import TeminoRemoteKit

/// Testing without tapping through OAuth, in DEBUG builds only:
///
///     -devRelay http://127.0.0.1:8789   sign in to that relay's dev sign-in
///                                       (DEV_LOGIN=1) with this device's real
///                                       Keychain key, and connect to it
///     -devTab 1                         then switch to that tab
///     -devType "echo hi"                then type that, and Return
///     -devLevel tab|window|machine|user then zoom out to that level
///
/// Run `npx wrangler dev --port 8789 --local` in relay/ and
/// `RELAY=http://127.0.0.1:8789 node test/fake-desktop.mjs` for a Mac.
enum DevHooks {
    static func string(_ name: String) -> String? { UserDefaults.standard.string(forKey: name) }

    /// Returns whether the dev relay took over the launch.
    @MainActor
    static func start(_ remote: Remote) async -> Bool {
        guard let relay = string("devRelay").flatMap(URL.init(string:)) else { return false }
        if remote.credentials?.relay == relay {
            remote.connect()
            // A relay restarted with fresh storage no longer knows the token.
            try? await Task.sleep(for: .seconds(2))
            if remote.phase == .signedOut { await signIn(remote, relay) }
        } else {
            await signIn(remote, relay)
        }
        await script(remote)
        return true
    }

    @MainActor
    static func signIn(_ remote: Remote, _ relay: URL) async {
        do {
            let credentials = try await SignIn.devSignIn(relay: relay, publicKey: remote.deviceKey.publicKey, name: UIDevice.current.name)
            print("devhook: signed in as device \(credentials.device)")
            remote.signedIn(credentials)
        } catch {
            print("devhook: dev sign-in failed: \(error)")
        }
    }

    /// The scripted steps, once the pane is on screen.
    @MainActor
    static func script(_ remote: Remote) async {
        for _ in 0..<200 where remote.at == nil || remote.currentPane?.screen == nil {
            try? await Task.sleep(for: .milliseconds(100))
        }
        print("devhook: at \(String(describing: remote.at)), crumbs \(remote.crumbs)")
        if let tab = string("devTab").flatMap(Int.init) {
            remote.switchTab(tab)
            try? await Task.sleep(for: .seconds(1))
        }
        if let text = string("devType") {
            remote.text(text)
            remote.key(.enter)
            print("devhook: typed \(text)")
        }
        if let level = string("devLevel").flatMap({ name in Level.allCases.first { "\($0)" == name } }) {
            try? await Task.sleep(for: .milliseconds(500))
            remote.go(level)
            print("devhook: level \(level)")
        }
    }
}
#endif
