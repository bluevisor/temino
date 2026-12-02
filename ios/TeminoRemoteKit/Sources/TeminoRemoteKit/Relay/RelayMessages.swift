import Foundation

// What the relay's hub (relay/src/hub.js) says to a device, and what a
// device says back. Session frames ride inside as base64; the hub sees who
// talks to whom, never what.

/// A device on the account.
public struct Device: Equatable, Sendable, Decodable, Identifiable {
    public var id: String
    public var name: String
    /// "desktop" or "phone".
    public var kind: String
    /// Its long-term X25519 public key, 64 hex digits.
    public var pub: String
    public var online: Bool
    /// Who signed it in, and with which provider.
    public var person: String?
    public var email: String?
    public var provider: String?

    public var isDesktop: Bool { kind == "desktop" }

    public init(id: String, name: String, kind: String, pub: String, online: Bool, email: String? = nil, provider: String? = nil) {
        self.id = id
        self.name = name
        self.kind = kind
        self.pub = pub
        self.online = online
        self.email = email
        self.provider = provider
    }

    /// "you@example.com (Google)", as a Mac shows it in Settings.
    public var account: String {
        let suffix = ["apple": " (Apple)", "google": " (Google)"][provider ?? ""] ?? ""
        if let email, !email.isEmpty { return email + suffix }
        return person ?? ""
    }
}

/// A desktop showing its QR code lately: phones go to it.
public struct Beckon: Equatable, Sendable, Decodable {
    public var id: String
    public var at: Double
}

public enum RelayInbound: Sendable {
    case devices(you: String, devices: [Device], beckon: Beckon?)
    case recv(from: String, handshake: Bool, data: Data)

    private struct Raw: Decodable {
        var type: String
        var you: String?
        var devices: [Device]?
        var beckon: Beckon?
        var from: String?
        var kind: String?
        var data: String?
    }

    public init?(json: Data) {
        guard let raw = try? JSONDecoder().decode(Raw.self, from: json) else { return nil }
        switch raw.type {
        case "devices":
            self = .devices(you: raw.you ?? "", devices: raw.devices ?? [], beckon: raw.beckon)
        case "recv":
            guard let from = raw.from, let data = raw.data.flatMap({ Data(base64Encoded: $0) }) else { return nil }
            self = .recv(from: from, handshake: raw.kind == "hs", data: data)
        default:
            return nil
        }
    }
}

public enum RelayOutbound: Sendable {
    case send(to: String, handshake: Bool, data: Data)
    case forget(String)
    case visible(Bool)

    public var json: String {
        let object: [String: Any] = switch self {
        case .send(let to, let handshake, let data):
            ["type": "send", "to": to, "kind": handshake ? "hs" : "msg", "data": data.base64EncodedString()]
        case .forget(let id): ["type": "forget", "id": id]
        case .visible(let on): ["type": "visible", "on": on]
        }
        let data = (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])) ?? Data()
        return String(decoding: data, as: UTF8.self)
    }
}
