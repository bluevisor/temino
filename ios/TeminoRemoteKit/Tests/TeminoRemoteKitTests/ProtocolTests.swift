import Foundation
import Testing
@testable import TeminoRemoteKit

// The host protocol as the Mac writes it (docs/remote-control.md), and as
// relay/test/fake-desktop.mjs stands in for it.

/// A state like fake-desktop.mjs sends: Claude Code full screen in tab 1, a
/// split tab of two shells, and a third tab. `whole` sends the lines' runs;
/// otherwise only their keys.
func stateJSON(whole: Bool = true, tabs: Int = 3, active: Int = 0) -> String {
    let line = { (k: String, text: String) in whole ? ##"{"k":"\##(k)","v":[["\##(text)","#e6e6e6",null,0]]}"## : #"{"k":"\#(k)"}"# }
    let grid = #"{"mode":"grid","columns":50,"cursor":[1,4],"lines":[\#(line("g0", "● Done")),\#(line("g1", "│ > hi"))]}"#
    let shell = #"""
    {"mode":"blocks","columns":80,"blocks":[{"id":3,"kind":"command","command":"ls","cwd":"/Users/me/portal","branch":"main",
     "exit":0,"running":false,"secs":0.02,"lines":[\#(line("b3.0", "README.md  client"))],"cursor":null}],
     "editor":{"text":"git st","runs":[["git","#7bd88f",null,0],[" st","#d8dee9",null,0]],"cursor":6,"cwd":"/Users/me/portal",
     "branch":"main","suggestion":"atus","ai":false,"menu":null}}
    """#
    var list = [
        #"{"index":0,"number":1,"group":false,"title":"claude","agent":"waiting","focus":1,"panes":[{"id":1,"number":1,"title":"Claude Code","agent":"waiting","screen":\#(grid)}]}"#,
        ##"{"index":1,"number":2,"group":true,"title":"portal","color":"#c678dd","agent":"running","focus":2,"panes":[{"id":2,"number":2,"title":"~/portal","cwd":"/Users/me/portal","agent":null,"screen":\##(shell)},{"id":3,"number":3,"title":"tests","agent":"running"}]}"##,
        #"{"index":2,"number":4,"group":false,"title":"zsh","agent":"done","focus":4,"panes":[{"id":4,"number":4,"title":"~","agent":"done"}]}"#,
    ]
    for i in 3..<max(3, tabs) {
        list.append(#"{"index":\#(i),"title":"new","agent":null,"focus":\#(10 + i),"panes":[{"id":\#(10 + i),"title":"~"}]}"#)
    }
    return #"""
    {"type":"state","windows":[{"no":1,"title":"~ — Temino","active":\#(active),"theme":{"background":"#0f1117","text":"#e6e8ec","accent":"#67b0e8"},
     "shells":["fish","zsh"],"tabs":[\#(list.prefix(tabs).joined(separator: ","))]}]}
    """#
}

@Test func decodesAStateAndResolvesItsLines() throws {
    guard case .state(let raw) = try HostMessage(json: Data(stateJSON().utf8)) else { Issue.record("not a state"); return }
    var cache = LineCache()
    let windows = cache.resolve(raw)
    let w = try #require(windows.first)
    #expect(w.theme["background"] == "#0f1117")
    #expect(w.shells == ["fish", "zsh"])
    #expect(w.agent == .waiting)
    let grid = try #require(w.tabs[0].panes[0].screen)
    #expect(grid.mode == .grid)
    #expect(grid.cursor == [1, 4])
    #expect(grid.lines.map { $0.map(\.text).joined() } == ["● Done", "│ > hi"])
    let shell = try #require(w.tabs[1].panes[0].screen)
    #expect(shell.mode == .blocks)
    #expect(shell.blocks[0].lines[0][0].text == "README.md  client")
    #expect(shell.blocks[0].exit == 0)
    let editor = try #require(shell.editor)
    #expect(editor.colored.map(\.fg) == ["#7bd88f", "#d8dee9"])
    #expect(editor.suggestion == "atus")
    #expect(w.tabs[1].panes[0].agent == nil)
    #expect(cache.count == 3)

    // The next state sends only keys: the lines come from the cache.
    guard case .state(let keyed) = try HostMessage(json: Data(stateJSON(whole: false).utf8)) else { return }
    let again = cache.resolve(keyed)
    #expect(again[0].tabs[0].panes[0].screen?.lines == grid.lines)
    #expect(again[0].tabs[1].panes[0].screen?.blocks[0].lines == shell.blocks[0].lines)
}

@Test func theCacheKeepsOnlyTheLinesTheLastStateUsed() throws {
    var cache = LineCache()
    guard case .state(let raw) = try HostMessage(json: Data(stateJSON().utf8)) else { return }
    _ = cache.resolve(raw)
    guard case .state(let fewer) = try HostMessage(json: Data(stateJSON(whole: false, tabs: 1).utf8)) else { return }
    _ = cache.resolve(fewer)
    #expect(cache.count == 2)
}

@Test func runsDecodeFlagsAndNullColors() throws {
    let runs = try JSONDecoder().decode([Run].self, from: Data(##"[["界","#fff",null,17],["x","#000","#111",12]]"##.utf8))
    #expect(runs[0].has(Run.wide) && runs[0].has(Run.bold) && runs[0].bg == nil)
    #expect(runs[1].has(Run.underline) && runs[1].has(Run.strikeout) && runs[1].bg == "#111")
}

@Test func tabRowsNumberAsTheMacDoes() throws {
    guard case .state(let raw) = try HostMessage(json: Data(stateJSON(tabs: 4).utf8)) else { return }
    let rows = TabRow.of(raw[0])
    #expect(rows.map(\.number) == [1, 2, 4, 5])
    #expect(rows[1].group && rows[1].panes.map(\.number) == [2, 3])
    let stops = RowStop.inOrder(raw[0])
    #expect(stops.map(\.pane) == [1, 2, 3, 4, 13])
}

@Test func clientMessagesAreTheProtocolsJSON() throws {
    func object(_ m: ClientMessage) throws -> NSDictionary {
        try #require(try JSONSerialization.jsonObject(with: Data(m.json.utf8)) as? NSDictionary)
    }
    #expect(try object(.watch([[1, 5]])) == ["type": "watch", "panes": [[1, 5]]])
    #expect(try object(.key(window: 1, pane: 5, key: "c", mods: [.ctrl])) == ["type": "key", "window": 1, "pane": 5, "key": "c", "mods": ["ctrl"]])
    #expect(try object(.newTab(window: 1, shell: nil)) == ["type": "new_tab", "window": 1])
    #expect(try object(.newTab(window: 1, shell: "zsh")) == ["type": "new_tab", "window": 1, "shell": "zsh"])
    #expect(try object(.text(window: 1, pane: 5, text: "ls")) == ["type": "text", "window": 1, "pane": 5, "text": "ls"])
}

@Test func relayMessagesBothWays() throws {
    let devices = #"{"type":"devices","you":"p1","devices":[{"id":"m1","name":"Mac","kind":"desktop","pub":"ab","online":true,"person":"","email":"me@x.com","provider":"google"}],"beckon":{"id":"m1","at":1733000000000}}"#
    guard case .devices(let you, let list, let beckon)? = RelayInbound(json: Data(devices.utf8)) else { Issue.record("devices"); return }
    #expect(you == "p1" && list[0].isDesktop && list[0].account == "me@x.com (Google)")
    #expect(beckon?.at == 1_733_000_000_000)
    let recv = #"{"type":"recv","from":"m1","kind":"hs","data":"AQID"}"#
    guard case .recv(let from, let hs, let data)? = RelayInbound(json: Data(recv.utf8)) else { Issue.record("recv"); return }
    #expect(from == "m1" && hs && data == Data([1, 2, 3]))
    #expect(RelayOutbound.send(to: "m1", handshake: false, data: Data([1, 2, 3])).json == #"{"data":"AQID","kind":"msg","to":"m1","type":"send"}"#)
}

@Test func signInURLsAndCallbacks() throws {
    let relay = URL(string: "https://relay.example")!
    let key = DeviceKey()
    let url = SignIn.loginURL(relay: relay, state: "abc", publicKey: key.publicKey, name: "iPhone", account: "me@x.com (Google)")
    let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
    #expect(url.path == "/login")
    #expect(items.first { $0.name == "return" }?.value == "temino://signin")
    #expect(items.first { $0.name == "pub" }?.value == key.publicKey.hex)
    #expect(items.first { $0.name == "kind" }?.value == "phone")
    let back = URL(string: "temino://signin?token=t.k&device=d1&state=abc")!
    #expect(SignIn.credentials(from: back, relay: relay, state: "abc") == Credentials(relay: relay, token: "t.k", device: "d1"))
    #expect(SignIn.credentials(from: back, relay: relay, state: "other") == nil)
}

@Test func theVaultKeepsOneDeviceKey() {
    let vault = Vault(MemoryStore())
    #expect(vault.deviceKey().publicKey == vault.deviceKey().publicKey)
    #expect(vault.credentials == nil)
    vault.credentials = Credentials(relay: SignIn.production, token: "t", device: "d")
    #expect(vault.credentials?.device == "d")
}
