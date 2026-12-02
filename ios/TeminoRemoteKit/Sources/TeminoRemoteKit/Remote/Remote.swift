import Foundation
import Observation

/// How far out the phone looks, innermost first: one pane (the default),
/// its tab, the window, the machine, and you (every machine on the account).
public enum Level: Int, CaseIterable, Sendable {
    case pane, tab, window, machine, user

    public var out: Level? { Level(rawValue: rawValue + 1) }
    public var `in`: Level? { Level(rawValue: rawValue - 1) }
}

/// Where on the machine the phone is: a window, a tab of it, a pane of that.
public struct Location: Equatable, Sendable {
    public var window: Int
    public var tab: Int
    public var pane: Int?
}

/// A tab's agent that started waiting on you, or finished, while you
/// weren't looking at it.
public struct AgentAlert: Identifiable, Equatable, Sendable {
    public var id: String
    public var window: Int
    public var tab: Int
    public var pane: Int
    public var state: AgentState
    public var title: String
    public var what: String
}

/// The socket to the relay, as Remote uses it: RelayClient, or a stand-in in tests.
@MainActor
public protocol RelayLink: AnyObject {
    var onEvent: ((RelayClient.Event) -> Void)? { get set }
    func start()
    func stop()
    func send(_ message: RelayOutbound)
    func check()
}

extension RelayClient: RelayLink {}

/// Temino Remote's state, as relay/public/app.js keeps it: signs in, finds
/// the account's machines through the relay, and drives one end to end
/// encrypted. The views only draw this and call its methods.
@Observable
@MainActor
public final class Remote {
    public enum Phase: Equatable, Sendable {
        case signedOut
        /// Waiting for the relay's first word.
        case connecting
        case online
        /// Another socket for this device took over.
        case paused
    }

    public internal(set) var phase: Phase = .signedOut
    /// "Reconnecting…" while the relay is away.
    public internal(set) var status: String?
    public internal(set) var devices: [Device] = []
    public internal(set) var me: String?
    /// The desktop being driven.
    public internal(set) var machine: String?
    /// The six digits, while the desktop waits for you to allow this device.
    public internal(set) var pending: String?
    /// The desktop said no, or disconnected this device.
    public internal(set) var denied = false
    /// The Mac's six digits weren't the ones this phone worked out: something
    /// may sit in between, so the session was dropped until you try again.
    public internal(set) var mismatch = false
    /// The handshake is done: end to end encrypted.
    public internal(set) var secure = false
    public internal(set) var windows: [Window] = []
    public internal(set) var at: Location?
    public internal(set) var level: Level = .pane
    public internal(set) var alerts: [AgentAlert] = []

    @ObservationIgnored public let deviceKey: DeviceKey
    @ObservationIgnored let vault: Vault
    @ObservationIgnored let prefs: UserDefaults
    @ObservationIgnored let makeLink: (Credentials) -> RelayLink
    @ObservationIgnored var relay: RelayLink?
    @ObservationIgnored var session: NoiseSession?
    @ObservationIgnored var lineCache = LineCache()
    /// A tab opened from here: go to it once the Mac has it (its count before).
    @ObservationIgnored var follow = 0
    /// That tab's shell is starting: typing waits in `held` until its prompt.
    @ObservationIgnored var starting = false
    @ObservationIgnored var held: [Held] = []
    @ObservationIgnored var agents: [String: AgentState?] = [:]
    @ObservationIgnored var visible = true

    enum Held { case text(String), key(String, [Modifier]) }

    public init(vault: Vault, prefs: UserDefaults = .standard, makeLink: ((Credentials) -> RelayLink)? = nil) {
        self.vault = vault
        self.prefs = prefs
        deviceKey = vault.deviceKey()
        self.makeLink = makeLink ?? { RelayClient(relay: $0.relay, token: $0.token) }
    }

    public var credentials: Credentials? { vault.credentials }

    /// The account the Mac whose QR code opened the app is signed in with,
    /// "you@example.com (Google)": the sign-in screen says to use it.
    public var macAccount: String? {
        get { access(keyPath: \.macAccount); return prefs.string(forKey: "temino-for") }
        set { withMutation(keyPath: \.macAccount) { prefs.set(newValue, forKey: "temino-for") } }
    }

    // MARK: - the relay

    public func signedIn(_ credentials: Credentials) {
        vault.credentials = credentials
        connect()
    }

    /// Connects to the relay with the stored sign-in, or shows sign-in.
    public func connect() {
        relay?.stop()
        relay = nil
        reset()
        guard let credentials else {
            phase = .signedOut
            return
        }
        phase = .connecting
        let link = makeLink(credentials)
        link.onEvent = { [weak self] event in self?.onRelay(event) }
        relay = link
        link.start()
    }

    /// Signs this device out of the account, everywhere.
    public func signOut() {
        if let me { relay?.send(.forget(me)) }
        let link = relay
        relay = nil
        Task { try? await Task.sleep(for: .milliseconds(400)); link?.stop() }
        vault.credentials = nil
        reset()
        phase = .signedOut
    }

    /// Signs another device out of the account (a Mac that's gone, or online: asked twice in the UI).
    public func forget(_ device: Device) {
        if prefs.string(forKey: "temino-machine") == device.id { prefs.removeObject(forKey: "temino-machine") }
        relay?.send(.forget(device.id))
    }

    /// Whether the app is on screen: the relay pushes only to phones that aren't.
    public func setVisible(_ on: Bool) {
        visible = on
        relay?.send(.visible(on))
        if on { relay?.check() }
    }

    func reset() {
        devices = []
        me = nil
        machine = nil
        session = nil
        secure = false
        pending = nil
        denied = false
        mismatch = false
        windows = []
        at = nil
        alerts = []
        agents = [:]
        status = nil
        lineCache.clear()
    }

    func onRelay(_ event: RelayClient.Event) {
        switch event {
        case .opened:
            phase = .online
            status = nil
            relay?.send(.visible(visible))
        case .message(.devices(let you, let list, let beckon)):
            onDevices(you: you, list: list, beckon: beckon)
        case .message(.recv(let from, let handshake, let data)):
            onRecv(from: from, handshake: handshake, data: data)
        case .closed(.signedOut):
            relay = nil
            vault.credentials = nil
            reset()
            phase = .signedOut
        case .closed(.replaced):
            relay?.stop()
            relay = nil
            session = nil
            secure = false
            phase = .paused
        case .closed(.dropped):
            session = nil
            secure = false
            status = "Reconnecting…"
        }
    }

    func onDevices(you: String, list: [Device], beckon: Beckon?) {
        me = you
        devices = list
        // The account knows this device by another key: no Mac would let it
        // in, so sign in again.
        if let mine = list.first(where: { $0.id == you }), mine.pub != deviceKey.publicKey.hex {
            signOut()
            return
        }
        let desktops = list.filter(\.isDesktop)
        // A Mac showing its QR code calls the phones over, once per showing.
        var called: Device?
        if let beckon, String(Int64(beckon.at)) != prefs.string(forKey: "temino-beckon") {
            called = desktops.first { $0.id == beckon.id && $0.online }
        }
        if let called {
            prefs.set(String(Int64(beckon!.at)), forKey: "temino-beckon")
            prefs.set(called.id, forKey: "temino-machine")
            // Turned away by it before: showing the code again asks again.
            if denied || mismatch, called.id == machine {
                denied = false
                mismatch = false
                session = nil
            }
        }
        let wanted = prefs.string(forKey: "temino-machine")
        let pick = called ?? desktops.first { $0.id == machine && $0.online }
            ?? desktops.first { $0.id == wanted && $0.online } ?? desktops.first(where: \.online)
        // Turned away by this desktop, or its codes didn't match: wait to be
        // told to ask again.
        let away = (denied || mismatch) && pick?.id == machine
        if let pick, !away, pick.id != machine || session == nil { start(pick.id) }
        if pick == nil {
            machine = nil
            session = nil
            secure = false
        }
    }

    func onRecv(from: String, handshake: Bool, data: Data) {
        guard from == machine, let machine else { return }
        do {
            if handshake {
                guard let session else { return }
                if let reply = try session.handshake(data) {
                    relay?.send(.send(to: machine, handshake: true, data: reply))
                }
                secure = session.isOpen
            } else if let session, session.isOpen, let plain = try session.openFrame(data) {
                onMachine(try HostMessage(json: plain))
            }
        } catch {
            // A broken session: start over.
            start(machine)
        }
    }

    /// A session with desktop `id`: the handshake starts at once.
    public func start(_ id: String) {
        machine = id
        prefs.set(id, forKey: "temino-machine")
        windows = []
        at = nil
        pending = nil
        denied = false
        mismatch = false
        secure = false
        lineCache.clear()
        guard case let (fresh, first)? = try? NoiseSession.initiate(deviceKey) else { return }
        session = fresh
        relay?.send(.send(to: id, handshake: true, data: first))
    }

    /// Ask the desktop that said no to let this device in again.
    public func askAgain() {
        if let machine { start(machine) }
    }

    /// A message to the desktop, sealed. Only to the key the relay lists for it.
    func send(_ message: ClientMessage) {
        guard let session, session.isOpen, let machine, let relay else { return }
        guard let desktop = devices.first(where: { $0.id == machine }), session.peer?.hex == desktop.pub else { return }
        guard let frames = try? session.seal(message.json) else { return }
        for frame in frames { relay.send(.send(to: machine, handshake: false, data: frame)) }
    }

    /// The Mac's code isn't this phone's: possibly someone in the middle.
    /// Drop the session and show no code.
    func dropMismatched() {
        session = nil
        secure = false
        pending = nil
        mismatch = true
        windows = []
        at = nil
    }

    func onMachine(_ message: HostMessage) {
        switch message {
        case .pending(let theirs):
            // Show the code this phone worked out, never the one the Mac sends:
            // a relay in between, with a session to each side, could pass the
            // Mac's code along and both screens would match.
            guard let mine = session?.code else { return }
            if !theirs.isEmpty, theirs != mine { return dropMismatched() }
            pending = mine
        case .denied:
            pending = nil
            denied = true
            at = nil
            windows = []
        case .hello:
            pending = nil
            watch()
        case .state(let list):
            pending = nil
            windows = lineCache.resolve(list)
            settle()
            notice()
            if starting, let screen = currentPane?.screen, screen.editor != nil || screen.mode == .grid { flushHeld() }
        case .error, .other:
            break
        }
    }
}
