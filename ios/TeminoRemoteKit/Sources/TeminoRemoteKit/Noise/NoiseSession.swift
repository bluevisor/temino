import CryptoKit
import Foundation

/// A device's long-term X25519 key pair.
public struct DeviceKey: Sendable {
    public let privateKey: Curve25519.KeyAgreement.PrivateKey
    public var publicKey: Data { privateKey.publicKey.rawRepresentation }

    public init(_ privateKey: Curve25519.KeyAgreement.PrivateKey = .init()) { self.privateKey = privateKey }

    public init(raw: Data) throws { privateKey = try .init(rawRepresentation: raw) }

    public var raw: Data { privateKey.rawRepresentation }
}

/// One end of a Noise_XX_25519_AESGCM_SHA256 session, matching
/// relay/public/noise.js and src/e2e.rs:
///
///     -> e
///     <- e, ee, s, es
///     -> s, se
///
/// The payloads carry the values the six-digit code is drawn from, fixed
/// commit-then-reveal: the phone's first message holds only SHA-256 of
/// its random value and its long-term public key, the desktop's reply its
/// own value, the phone's last message its value. The code is the first
/// four bytes of SHA-256(handshake hash ‖ phone's value ‖ desktop's value),
/// big-endian, mod 10⁶.
///
/// After the handshake each message is sealed in pieces of at most
/// 65518 bytes, each led by a byte that says whether it's the last.
/// The phone initiates; `respond` is the desktop's end, for tests.
public final class NoiseSession {
    /// A piece of a message: a Noise frame's 65535 bytes, less the tag and the flag byte.
    public static let piece = 65535 - 16 - 1
    /// The largest message `openFrame` puts back together (src/e2e.rs keeps the same).
    public static let maxMessage = 16 << 20

    public let initiator: Bool
    /// The six digits both screens show, once the handshake is done.
    public private(set) var code: String?
    /// The other end's long-term public key, proven by the handshake.
    public private(set) var peer: Data?
    public var isOpen: Bool { code != nil }

    private let keys: DeviceKey
    private var sym: SymmetricState? = SymmetricState()
    private var e: Curve25519.KeyAgreement.PrivateKey?
    private var re: [UInt8] = []
    private var rs: [UInt8] = []
    private var mine: [UInt8]
    private var promise: [UInt8] = []
    private var step = 0
    private var sendCipher: CipherState?
    private var recvCipher: CipherState?
    private var partial: [UInt8] = []

    private init(keys: DeviceKey, initiator: Bool, value: [UInt8]) {
        self.keys = keys
        self.initiator = initiator
        mine = value
    }

    /// The phone's end: the session and its first handshake message.
    public static func initiate(_ keys: DeviceKey) throws -> (NoiseSession, Data) {
        let session = NoiseSession(keys: keys, initiator: true, value: randomBytes(32))
        let e = Curve25519.KeyAgreement.PrivateKey()
        session.e = e
        let ePub = Array(e.publicKey.rawRepresentation)
        session.sym!.mixHash(ePub)
        let promise = sha256(session.mine + Array(keys.publicKey))
        _ = try session.sym!.encryptAndHash(promise)
        session.step = 1
        return (session, Data(ePub + promise))
    }

    /// The desktop's end, waiting for the phone's first message.
    public static func respond(_ keys: DeviceKey) -> NoiseSession {
        NoiseSession(keys: keys, initiator: false, value: randomBytes(32))
    }

    /// Takes a handshake message and returns the reply, if there is one.
    /// `isOpen` turns true once the handshake is done.
    public func handshake(_ data: Data) throws -> Data? {
        let message = Array(data)
        guard var sym, !isOpen else { throw NoiseError.unexpectedMessage }
        defer { if self.sym != nil { self.sym = sym } }
        switch (initiator, step) {
        case (true, 1):
            // <- e, ee, s, es, and the desktop's value
            guard message.count >= 32 + 48 + 48, let e else { throw NoiseError.shortMessage }
            re = Array(message[0..<32])
            sym.mixHash(re)
            sym.mixKey(try dh(e, re))
            rs = try sym.decryptAndHash(Array(message[32..<80]))
            sym.mixKey(try dh(e, rs))
            let theirs = try sym.decryptAndHash(Array(message[80...]))
            guard theirs.count == 32 else { throw NoiseError.missingValue }
            // -> s, se, then the value promised
            let s = try sym.encryptAndHash(Array(keys.publicKey))
            sym.mixKey(try dh(keys.privateKey, re))
            let payload = try sym.encryptAndHash(mine)
            (sendCipher, recvCipher) = sym.split()
            finish(sym, phone: mine, desktop: theirs)
            return Data(s + payload)
        case (false, 0):
            // -> e, and the phone's promise
            guard message.count >= 32 else { throw NoiseError.shortMessage }
            re = Array(message[0..<32])
            sym.mixHash(re)
            promise = try sym.decryptAndHash(Array(message[32...]))
            guard promise.count == 32 else { throw NoiseError.missingValue }
            // <- e, ee, s, es, and this end's value
            let e = Curve25519.KeyAgreement.PrivateKey()
            self.e = e
            let ePub = Array(e.publicKey.rawRepresentation)
            sym.mixHash(ePub)
            sym.mixKey(try dh(e, re))
            let s = try sym.encryptAndHash(Array(keys.publicKey))
            sym.mixKey(try dh(keys.privateKey, re))
            let payload = try sym.encryptAndHash(mine)
            step = 2
            return Data(ePub + s + payload)
        case (false, 2):
            // -> s, se, and the value the phone promised
            guard message.count >= 48 + 16, let e else { throw NoiseError.shortMessage }
            rs = try sym.decryptAndHash(Array(message[0..<48]))
            sym.mixKey(try dh(e, rs))
            let theirs = try sym.decryptAndHash(Array(message[48...]))
            guard sha256(theirs + rs) == promise else { throw NoiseError.brokenPromise }
            (recvCipher, sendCipher) = sym.split()
            finish(sym, phone: theirs, desktop: mine)
            return nil
        default:
            throw NoiseError.unexpectedMessage
        }
    }

    private func finish(_ sym: SymmetricState, phone: [UInt8], desktop: [UInt8]) {
        let d = sha256(sym.h + phone + desktop)
        let n = UInt32(d[0]) << 24 | UInt32(d[1]) << 16 | UInt32(d[2]) << 8 | UInt32(d[3])
        code = String(format: "%06u", n % 1_000_000)
        peer = Data(rs)
        self.sym = nil
        e = nil
        mine = []
    }

    /// A message as the frames to send.
    public func seal(_ message: Data) throws -> [Data] {
        guard isOpen, sendCipher != nil else { throw NoiseError.notOpen }
        let bytes = Array(message)
        var frames: [Data] = []
        var at = 0
        repeat {
            let end = min(at + Self.piece, bytes.count)
            let last: UInt8 = at + Self.piece >= bytes.count ? 1 : 0
            frames.append(Data(try sendCipher!.seal(ad: [], [last] + bytes[at..<end])))
            at += Self.piece
        } while at < bytes.count
        return frames
    }

    public func seal(_ text: String) throws -> [Data] { try seal(Data(text.utf8)) }

    /// A frame in; the whole message once its last piece is.
    public func openFrame(_ frame: Data) throws -> Data? {
        guard isOpen, recvCipher != nil else { throw NoiseError.notOpen }
        let plain = try recvCipher!.open(ad: [], Array(frame))
        guard let flag = plain.first else { throw NoiseError.emptyFrame }
        if partial.count + plain.count - 1 > Self.maxMessage {
            // Drop what was gathered, so the next message starts clean.
            partial = []
            throw NoiseError.tooBig
        }
        partial += plain[1...]
        guard flag == 1 else { return nil }
        defer { partial = [] }
        return Data(partial)
    }
}
