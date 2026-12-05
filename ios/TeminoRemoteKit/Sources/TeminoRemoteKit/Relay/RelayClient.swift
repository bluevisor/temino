import Foundation

/// The socket to the relay's hub for this account: `wss://{relay}/connect?token=…`.
/// It reconnects by itself, waiting longer after each failure (1 s up to
/// 30 s), except when the relay says this device is signed out or another
/// socket for the same device took over. A ping every 25 s keeps it from
/// idling out and finds a socket that died while the app was away.
@MainActor
public final class RelayClient {
    public enum Event: Sendable {
        /// The hub's first word arrived: the socket is up.
        case opened
        case message(RelayInbound)
        case closed(CloseReason)
    }

    public enum CloseReason: Sendable, Equatable {
        /// The relay no longer knows this device (close 4001, or HTTP 401 on connect).
        case signedOut
        /// Another socket for this device took over (close 4000).
        case replaced
        /// Dropped; trying again after `retry`.
        case dropped(retry: Duration)
    }

    public var onEvent: ((Event) -> Void)?
    public private(set) var isOpen = false

    private let url: URL
    private let session: URLSession
    private var task: URLSessionWebSocketTask?
    private var generation = 0
    private var failures = 0
    private var retry: Task<Void, Never>?
    private var pinger: Task<Void, Never>?

    public init(relay: URL, token: String, session: URLSession = .shared) {
        var parts = URLComponents(url: relay, resolvingAgainstBaseURL: false) ?? URLComponents()
        parts.scheme = relay.scheme == "http" ? "ws" : "wss"
        parts.path = "/connect"
        parts.queryItems = [URLQueryItem(name: "token", value: token)]
        url = parts.url ?? relay
        self.session = session
    }

    /// Connects now, if not connected or about to be.
    public func start() {
        guard task == nil else { return }
        retry?.cancel()
        retry = nil
        generation += 1
        let task = session.webSocketTask(with: url)
        task.maximumMessageSize = 4 << 20
        self.task = task
        task.resume()
        let gen = generation
        Task { await self.receive(task, gen) }
    }

    /// Closes for good (until `start`).
    public func stop() {
        generation += 1
        retry?.cancel()
        retry = nil
        pinger?.cancel()
        pinger = nil
        task?.cancel(with: .normalClosure, reason: nil)
        task = nil
        isOpen = false
    }

    public func send(_ message: RelayOutbound) {
        guard isOpen, let task else { return }
        task.send(.string(message.json)) { _ in }
    }

    /// Back from the background: a ping now finds a socket that died meanwhile
    /// (a failed one is cancelled, and the receive loop reconnects).
    public func check() {
        guard let task else { return start() }
        let gen = generation
        task.sendPing { [weak self] error in
            guard error != nil else { return }
            Task { @MainActor in
                guard let self, gen == self.generation else { return }
                task.cancel(with: .goingAway, reason: nil)
            }
        }
    }

    private func receive(_ task: URLSessionWebSocketTask, _ gen: Int) async {
        while gen == generation {
            let message: URLSessionWebSocketTask.Message
            do {
                message = try await task.receive()
            } catch {
                if gen == generation { closed(task) }
                return
            }
            guard gen == generation else { return }
            if !isOpen {
                isOpen = true
                failures = 0
                startPinging(task, gen)
                onEvent?(.opened)
            }
            let data: Data? = switch message {
            case .string(let text): Data(text.utf8)
            case .data(let data): data
            @unknown default: nil
            }
            if let data, let inbound = RelayInbound(json: data) {
                onEvent?(.message(inbound))
            }
        }
    }

    private func startPinging(_ task: URLSessionWebSocketTask, _ gen: Int) {
        pinger?.cancel()
        pinger = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(25))
                guard !Task.isCancelled else { return }
                task.sendPing { error in
                    guard error != nil else { return }
                    Task { @MainActor in
                        guard let self, gen == self.generation else { return }
                        task.cancel(with: .goingAway, reason: nil)
                    }
                }
            }
        }
    }

    private func closed(_ task: URLSessionWebSocketTask) {
        pinger?.cancel()
        pinger = nil
        self.task = nil
        isOpen = false
        let code = task.closeCode.rawValue
        let status = (task.response as? HTTPURLResponse)?.statusCode
        task.cancel()
        if code == 4001 || code == 1008 || status == 401 {
            onEvent?(.closed(.signedOut))
            return
        }
        if code == 4000 {
            onEvent?(.closed(.replaced))
            return
        }
        failures += 1
        let wait = Duration.seconds(min(30, 1 << min(failures - 1, 5)))
        onEvent?(.closed(.dropped(retry: wait)))
        retry = Task { [weak self] in
            try? await Task.sleep(for: wait)
            guard !Task.isCancelled else { return }
            self?.start()
        }
    }
}
