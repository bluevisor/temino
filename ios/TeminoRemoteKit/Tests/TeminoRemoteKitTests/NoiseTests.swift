import Foundation
import Testing
@testable import TeminoRemoteKit

// The Swift sessions against each other, as relay/test/noise.mjs checks the
// JS ones: a handshake, messages both ways, and the reassembly limit.

func handshake() throws -> (phone: NoiseSession, mac: NoiseSession, phoneKey: DeviceKey, macKey: DeviceKey) {
    let phoneKey = DeviceKey(), macKey = DeviceKey()
    let (phone, first) = try NoiseSession.initiate(phoneKey)
    let mac = NoiseSession.respond(macKey)
    let second = try #require(try mac.handshake(first))
    let third = try #require(try phone.handshake(second))
    #expect(try mac.handshake(third) == nil)
    return (phone, mac, phoneKey, macKey)
}

@Test func handshakeAgreesOnCodeAndKeys() throws {
    let (phone, mac, phoneKey, macKey) = try handshake()
    #expect(phone.isOpen && mac.isOpen)
    #expect(phone.code == mac.code)
    #expect(phone.code?.count == 6)
    #expect(phone.peer == macKey.publicKey)
    #expect(mac.peer == phoneKey.publicKey)
    // Messages, as noise.js sizes them: 64, 128 and 96 bytes.
    let (_, first) = try NoiseSession.initiate(phoneKey)
    #expect(first.count == 64)
}

@Test func messagesBothWaysInPieces() throws {
    let (phone, mac, _, _) = try handshake()
    for frame in try phone.seal("hello") {
        #expect(try mac.openFrame(frame) == Data("hello".utf8))
    }
    let big = Data((0..<200_000).map { UInt8($0 % 251) })
    let frames = try mac.seal(big)
    #expect(frames.count == 4)
    var whole: Data?
    for frame in frames { whole = try phone.openFrame(frame) }
    #expect(whole == big)
    // An empty message is one frame.
    #expect(try mac.seal(Data()).count == 1)
}

@Test func overTheLimitIsRefusedAndTheSessionGoesOn() throws {
    let (phone, mac, _, _) = try handshake()
    let big = Data(count: NoiseSession.maxMessage + 1)
    var refused = false
    for frame in try mac.seal(big) {
        do {
            #expect(try phone.openFrame(frame) == nil)
        } catch {
            refused = true
            break
        }
    }
    #expect(refused)
    // One byte over is refused on the last piece, so every frame was read,
    // and the session is usable for the next message.
    for frame in try mac.seal("ls") { #expect(try phone.openFrame(frame) == Data("ls".utf8)) }
}

@Test func tamperedFramesAndOutOfTurnMessagesFail() throws {
    let (phone, mac, _, _) = try handshake()
    var frame = try phone.seal("hi")[0]
    frame[frame.startIndex] ^= 1
    #expect(throws: NoiseError.decrypt) { try mac.openFrame(frame) }
    #expect(throws: NoiseError.unexpectedMessage) { try phone.handshake(Data(count: 96)) }
}

@Test func aValueThatBreaksItsPromiseIsRefused() throws {
    // A third message from another phone session than the first one's promise.
    let macKey = DeviceKey()
    let (_, first) = try NoiseSession.initiate(DeviceKey())
    let mac = NoiseSession.respond(macKey)
    _ = try mac.handshake(first)
    let (other, otherFirst) = try NoiseSession.initiate(DeviceKey())
    let mac2 = NoiseSession.respond(macKey)
    let second = try #require(try mac2.handshake(otherFirst))
    let third = try #require(try other.handshake(second))
    #expect(throws: (any Error).self) { try mac.handshake(third) }
}

@Test func hexRoundTrips() {
    let key = DeviceKey()
    #expect(Data(hex: key.publicKey.hex) == key.publicKey)
    #expect(key.publicKey.hex.count == 64)
    #expect(Data(hex: "0g") == nil)
}
