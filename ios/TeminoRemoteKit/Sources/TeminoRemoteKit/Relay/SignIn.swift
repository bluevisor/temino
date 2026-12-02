import Foundation

/// What a sign-in leaves this device with: the relay it signed in to, its
/// device token there, and the device id the relay gave it.
public struct Credentials: Codable, Equatable, Sendable {
    public var relay: URL
    public var token: String
    public var device: String

    public init(relay: URL, token: String, device: String) {
        self.relay = relay
        self.token = token
        self.device = device
    }
}

/// Signing in through the relay (relay/src/index.js): `/login` picks Apple
/// or Google, and the relay sends the device token back to the app's
/// `temino://` scheme with `token`, `device` and `state` as query params.
public enum SignIn {
    public static let production = URL(string: "https://temino-relay.bluevisor.workers.dev")!
    public static let callbackScheme = "temino"
    public static let returnURL = "temino://signin"

    /// The relay's sign-in page for this device's public key. `account` is
    /// the Mac's "you@example.com (Google)", when known, so Google's chooser
    /// starts on it.
    public static func loginURL(relay: URL, state: String, publicKey: Data, name: String, account: String? = nil) -> URL {
        var parts = URLComponents(url: relay.appendingPathComponent("login"), resolvingAgainstBaseURL: false)!
        parts.queryItems = [
            URLQueryItem(name: "return", value: returnURL),
            URLQueryItem(name: "state", value: state),
            URLQueryItem(name: "pub", value: publicKey.hex),
            URLQueryItem(name: "name", value: name),
            URLQueryItem(name: "kind", value: "phone"),
        ]
        if let account, !account.isEmpty { parts.queryItems?.append(URLQueryItem(name: "for", value: account)) }
        return parts.url!
    }

    /// The token and device id from the relay's redirect back, if it's the
    /// one this sign-in started (`state` matches).
    public static func credentials(from callback: URL, relay: URL, state: String) -> Credentials? {
        let items = URLComponents(url: callback, resolvingAgainstBaseURL: false)?.queryItems ?? []
        let value = { (name: String) in items.first { $0.name == name }?.value }
        guard value("state") == state, let token = value("token"), !token.isEmpty, let device = value("device") else { return nil }
        return Credentials(relay: relay, token: token, device: device)
    }

    public static func newState() -> String { Data(randomBytes(12)).hex }

    public enum DevError: Error { case noDevSignIn, noRedirect, badRedirect }

    /// A local relay's dev sign-in (`wrangler dev` with DEV_LOGIN=1), the
    /// way relay/test/fake-desktop.mjs does it: fetch `/login`, follow its
    /// `/auth/dev` link, and read the token from the redirect's Location.
    public static func devSignIn(relay: URL, publicKey: Data, name: String) async throws -> Credentials {
        let state = newState()
        let login = loginURL(relay: relay, state: state, publicKey: publicKey, name: name)
        let (body, _) = try await URLSession.shared.data(from: login)
        let page = String(decoding: body, as: UTF8.self)
        guard let match = page.firstMatch(of: /href="(\/auth\/dev\?req=[^"]+)"/) else { throw DevError.noDevSignIn }
        let href = String(match.1).replacingOccurrences(of: "&amp;", with: "&")
        guard let dev = URL(string: relay.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/")) + href) else {
            throw DevError.noDevSignIn
        }
        let (_, response) = try await URLSession.shared.data(for: URLRequest(url: dev), delegate: NoRedirects())
        guard let location = (response as? HTTPURLResponse)?.value(forHTTPHeaderField: "Location"),
              let back = URL(string: location) else { throw DevError.noRedirect }
        guard let credentials = credentials(from: back, relay: relay, state: state) else { throw DevError.badRedirect }
        return credentials
    }
}

private final class NoRedirects: NSObject, URLSessionTaskDelegate, Sendable {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest) async -> URLRequest? {
        nil
    }
}
