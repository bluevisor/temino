import CryptoKit
import Foundation

// The pieces of Noise_XX_25519_AESGCM_SHA256 under the handshake: the
// cipher with its counter nonce, the symmetric state, and Noise's HKDF,
// byte for byte as relay/public/noise.js and src/e2e.rs make them.

let protocolName = "Noise_XX_25519_AESGCM_SHA256"
/// Both ends mix this in first, so a session can't be mistaken for another protocol's.
public let noisePrologue = Array("temino-remote-1".utf8)

func sha256(_ data: [UInt8]) -> [UInt8] { Array(SHA256.hash(data: data)) }

func hmac(_ key: [UInt8], _ data: [UInt8]) -> [UInt8] {
    Array(HMAC<SHA256>.authenticationCode(for: data, using: SymmetricKey(data: key)))
}

/// Noise's HKDF: two 32-byte outputs.
func hkdf(_ chainingKey: [UInt8], _ ikm: [UInt8]) -> ([UInt8], [UInt8]) {
    let temp = hmac(chainingKey, ikm)
    let one = hmac(temp, [1])
    let two = hmac(temp, one + [2])
    return (one, two)
}

/// X25519 between our private key and their raw public key.
func dh(_ privateKey: Curve25519.KeyAgreement.PrivateKey, _ publicBytes: [UInt8]) throws -> [UInt8] {
    let pub = try Curve25519.KeyAgreement.PublicKey(rawRepresentation: publicBytes)
    let shared = try privateKey.sharedSecretFromKeyAgreement(with: pub)
    return shared.withUnsafeBytes { Array($0) }
}

/// AES-256-GCM with Noise's nonce: four zero bytes, then the message
/// counter as a big-endian u64.
struct CipherState {
    let key: SymmetricKey
    var n: UInt64 = 0

    init(_ raw: [UInt8]) { key = SymmetricKey(data: raw) }

    static func nonce(_ n: UInt64) throws -> AES.GCM.Nonce {
        var bytes = [UInt8](repeating: 0, count: 12)
        for i in 0..<8 { bytes[4 + i] = UInt8(truncatingIfNeeded: n >> (56 - 8 * UInt64(i))) }
        return try AES.GCM.Nonce(data: bytes)
    }

    mutating func seal(ad: [UInt8], _ plain: [UInt8]) throws -> [UInt8] {
        let nonce = try Self.nonce(n)
        n += 1
        let box = try AES.GCM.seal(plain, using: key, nonce: nonce, authenticating: ad)
        return Array(box.ciphertext) + Array(box.tag)
    }

    mutating func open(ad: [UInt8], _ sealed: [UInt8]) throws -> [UInt8] {
        let nonce = try Self.nonce(n)
        n += 1
        guard sealed.count >= 16 else { throw NoiseError.decrypt }
        do {
            let box = try AES.GCM.SealedBox(nonce: nonce, ciphertext: sealed[..<(sealed.count - 16)], tag: sealed[(sealed.count - 16)...])
            return Array(try AES.GCM.open(box, using: key, authenticating: ad))
        } catch {
            throw NoiseError.decrypt
        }
    }
}

struct SymmetricState {
    var h: [UInt8]
    var ck: [UInt8]
    var cipher: CipherState?

    init() {
        let name = Array(protocolName.utf8)
        h = name.count <= 32 ? name + [UInt8](repeating: 0, count: 32 - name.count) : sha256(name)
        ck = h
        mixHash(noisePrologue)
    }

    mutating func mixHash(_ data: [UInt8]) { h = sha256(h + data) }

    mutating func mixKey(_ ikm: [UInt8]) {
        let (next, k) = hkdf(ck, ikm)
        ck = next
        cipher = CipherState(k)
    }

    mutating func encryptAndHash(_ plain: [UInt8]) throws -> [UInt8] {
        let out = cipher == nil ? plain : try cipher!.seal(ad: h, plain)
        mixHash(out)
        return out
    }

    mutating func decryptAndHash(_ data: [UInt8]) throws -> [UInt8] {
        let out = cipher == nil ? data : try cipher!.open(ad: h, data)
        mixHash(data)
        return out
    }

    func split() -> (CipherState, CipherState) {
        let (a, b) = hkdf(ck, [])
        return (CipherState(a), CipherState(b))
    }
}

public enum NoiseError: Error, Equatable {
    case unexpectedMessage
    case shortMessage
    case missingValue
    case brokenPromise
    case decrypt
    case emptyFrame
    case tooBig
    case notOpen
}
