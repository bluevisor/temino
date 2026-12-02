import Foundation
import Testing
@testable import TeminoRemoteKit

// Remote, the app's state, against a stand-in relay and a Swift desktop:
// sign-in to approval to driving a pane, as app.js does it.

@MainActor
final class FakeLink: RelayLink {
    var onEvent: ((RelayClient.Event) -> Void)?
    var queue: [RelayClient.Event] = []
    var sent: [RelayOutbound] = []
    let desktop: FakeDesktop

    init(_ desktop: FakeDesktop) { self.desktop = desktop }

    func start() {
        queue.append(.opened)
        queue.append(.message(.devices(you: "phone", devices: desktop.devices, beckon: nil)))
    }

    func stop() {}
    func check() {}

    func send(_ message: RelayOutbound) {
        sent.append(message)
        if case .send(_, let handshake, let data) = message {
            for (hs, reply) in desktop.receive(handshake: handshake, data: data) {
                queue.append(.message(.recv(from: "mac", handshake: hs, data: reply)))
            }
        }
    }

    /// Delivers what's queued, and what that brings, until it's quiet.
    func pump() {
        while !queue.isEmpty { onEvent?(queue.removeFirst()) }
    }
}

/// A Mac: answers the handshake, asks for approval until `approved`, then
/// says hello and sends states; it keeps what the phone sends.
@MainActor
final class FakeDesktop {
    let key = DeviceKey()
    var phoneKey: Data
    var session: NoiseSession?
    var approved = false
    /// The code to send while asking for approval; nil sends its own.
    var shownCode: String?
    var tabs = 3
    var received: [[String: Any]] = []
    var devices: [Device] {
        [Device(id: "mac", name: "Fake Mac", kind: "desktop", pub: key.publicKey.hex, online: true),
         Device(id: "phone", name: "iPhone", kind: "phone", pub: phoneKey.hex, online: true, email: "me@x.com", provider: "google")]
    }

    init(phoneKey: Data) { self.phoneKey = phoneKey }

    func receive(handshake: Bool, data: Data) -> [(Bool, Data)] {
        if handshake {
            if session == nil || session!.isOpen { session = NoiseSession.respond(key) }
            let reply: Data?
            do { reply = try session!.handshake(data) } catch { return [] }
            if let reply { return [(true, reply)] }
            return approved ? say(#"{"type":"hello","device":"Fake Mac","version":"test"}"#) + say(stateJSON(tabs: tabs))
                : say(#"{"type":"pending","code":"\#(shownCode ?? session!.code!)"}"#)
        }
        guard let plain = try? session?.openFrame(data),
              let message = try? JSONSerialization.jsonObject(with: plain) as? [String: Any] else { return [] }
        received.append(message)
        return ["watch", "focus", "tab"].contains(message["type"] as? String) ? say(stateJSON(tabs: tabs)) : []
    }

    func say(_ json: String) -> [(Bool, Data)] {
        ((try? session?.seal(json)) ?? []).map { (false, $0) }
    }

    func last(_ type: String) -> [String: Any]? { received.last { $0["type"] as? String == type } }
}

@MainActor
func connected(approved: Bool = true) -> (Remote, FakeLink, FakeDesktop) {
    let vault = Vault(MemoryStore())
    vault.credentials = Credentials(relay: URL(string: "http://127.0.0.1:1")!, token: "t", device: "phone")
    let prefs = UserDefaults(suiteName: "remote-tests-\(UUID().uuidString)")!
    let desktop = FakeDesktop(phoneKey: vault.deviceKey().publicKey)
    desktop.approved = approved
    var link: FakeLink!
    let remote = Remote(vault: vault, prefs: prefs) { _ in
        link = FakeLink(desktop)
        return link
    }
    remote.connect()
    link.pump()
    return (remote, link, desktop)
}

@MainActor @Test func approvalThenThePaneInFront() throws {
    let (remote, link, desktop) = connected(approved: false)
    #expect(remote.phase == .online)
    #expect(remote.machine == "mac")
    #expect(remote.secure)
    #expect(remote.pending == desktop.session?.code)
    #expect(remote.pending == remote.session?.code)
    #expect(remote.pending?.count == 6)

    // Allowed on the Mac: the phone asks again and is let in.
    desktop.approved = true
    remote.askAgain()
    link.pump()
    #expect(remote.pending == nil)
    #expect(remote.at == Location(window: 1, tab: 0, pane: 1))
    #expect(remote.currentPane?.screen?.mode == .grid)
    #expect(desktop.last("watch")?["panes"] as? [[Int]] == [[1, 1]])
    #expect(remote.crumbs == ["You", "Fake Mac", "Window 1", "claude", "Claude Code"])
}

@MainActor @Test func typingGoesToThePane() throws {
    let (remote, link, desktop) = connected()
    remote.text("ls")
    remote.key(.enter)
    remote.key("c", mods: [.ctrl])
    link.pump()
    let typed = desktop.received.filter { ["text", "key"].contains($0["type"] as? String) }
    #expect(typed.count == 3)
    #expect(typed[0]["text"] as? String == "ls" && typed[0]["pane"] as? Int == 1)
    #expect(typed[1]["key"] as? String == "Enter")
    #expect(typed[2]["mods"] as? [String] == ["ctrl"])
}

@MainActor @Test func levelsWatchOnlyWhatTheyShow() throws {
    let (remote, link, desktop) = connected()
    remote.switchTab(1)
    link.pump()
    #expect(desktop.last("tab")?["index"] as? Int == 1)
    #expect(remote.at == Location(window: 1, tab: 1, pane: 2))
    remote.zoomOut()
    link.pump()
    #expect(remote.level == .tab)
    #expect(desktop.last("watch")?["panes"] as? [[Int]] == [[1, 2], [1, 3]])
    remote.zoomOut()
    link.pump()
    #expect(remote.level == .window)
    #expect(desktop.last("watch")?["panes"] as? [[Int]] == [])
    remote.go(.pane, tab: 2)
    link.pump()
    #expect(remote.at == Location(window: 1, tab: 2, pane: 4))
    #expect(desktop.last("focus")?["pane"] as? Int == 4)
}

@MainActor @Test func aNewTabIsFollowedAndTypingWaitsForIt() throws {
    let (remote, link, desktop) = connected()
    remote.newTab(shell: "zsh")
    remote.text("pwd")
    link.pump()
    #expect(desktop.last("new_tab")?["shell"] as? String == "zsh")
    #expect(desktop.last("text") == nil)
    // The Mac opens it and puts it in front.
    desktop.tabs = 4
    link.queue.append(.message(.recv(from: "mac", handshake: false, data: desktop.say(stateJSON(tabs: 4, active: 3))[0].1)))
    link.pump()
    #expect(remote.at?.tab == 3)
    #expect(remote.at?.pane == 13)
}

@MainActor @Test func agentAlertsAndAnswers() throws {
    let (remote, link, desktop) = connected()
    // Tab 3's agent was done; looking at tab 1, a change to waiting raises an alert.
    let waiting = stateJSON().replacingOccurrences(of: #""agent":"done","focus":4,"panes":[{"id":4,"number":4,"title":"~","agent":"done"}"#,
                                                   with: #""agent":"waiting","focus":4,"panes":[{"id":4,"number":4,"title":"~","agent":"waiting"}"#)
    link.queue.append(.message(.recv(from: "mac", handshake: false, data: desktop.say(waiting)[0].1)))
    link.pump()
    let alert = try #require(remote.alerts.first)
    #expect(alert.pane == 4 && alert.state == .waiting)
    remote.answer(alert, .allow)
    link.pump()
    #expect(remote.alerts.isEmpty)
    #expect(desktop.last("key")?["key"] as? String == "Enter")
    #expect(desktop.last("key")?["pane"] as? Int == 4)
}

@MainActor @Test func deniedAndSignedOut() throws {
    let (remote, link, desktop) = connected()
    link.queue.append(.message(.recv(from: "mac", handshake: false, data: desktop.say(#"{"type":"denied"}"#)[0].1)))
    link.pump()
    #expect(remote.denied)
    #expect(remote.at == nil)
    remote.onRelay(.closed(.signedOut))
    #expect(remote.phase == .signedOut)
    #expect(remote.credentials == nil)
}

@MainActor @Test func theCodeShownIsThePhonesOwn() throws {
    // Codes that match: the phone shows the one it worked out itself.
    let (remote, link, desktop) = connected(approved: false)
    let mine = try #require(remote.session?.code)
    #expect(remote.pending == mine)
    #expect(desktop.session?.code == mine)

    // A Mac that sends no code: the phone's own is still shown.
    desktop.shownCode = ""
    remote.askAgain()
    link.pump()
    #expect(remote.pending == remote.session?.code)
    #expect(!remote.mismatch)
}

@MainActor @Test func codesThatDontMatchDropTheSession() throws {
    let (remote, link, desktop) = connected(approved: false)
    // A relay in between would pass on the Mac's code from its other session.
    desktop.shownCode = "123456"
    remote.askAgain()
    link.pump()
    #expect(remote.session?.code != "123456")
    #expect(remote.mismatch)
    #expect(remote.pending == nil)
    #expect(remote.session == nil)
    #expect(!remote.secure)

    // The next device list doesn't quietly start over; Try Again does.
    link.queue.append(.message(.devices(you: "phone", devices: desktop.devices, beckon: nil)))
    link.pump()
    #expect(remote.session == nil && remote.mismatch)
    desktop.shownCode = nil
    remote.askAgain()
    link.pump()
    #expect(!remote.mismatch)
    #expect(remote.pending != nil && remote.pending == remote.session?.code)
}
