import Foundation
import Testing
@testable import TeminoRemoteKit

// The Swift Noise ends against relay/public/noise.js, the web client's,
// both ways round: the bytes on the wire and the six digits must match.
// Needs Node 22 or newer (X25519 in WebCrypto) on the PATH.

/// A Node script talking hex lines over stdin/stdout.
final class NodePeer {
    let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private var buffer = Data()

    static let repo = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().deletingLastPathComponent()

    init(_ script: String) throws {
        process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        process.arguments = ["node", Self.repo.appendingPathComponent(script).path]
        process.standardInput = input
        process.standardOutput = output
        try process.run()
    }

    func line() -> String {
        while true {
            if let newline = buffer.firstIndex(of: UInt8(ascii: "\n")) {
                let text = String(decoding: buffer[buffer.startIndex..<newline], as: UTF8.self)
                buffer = Data(buffer[(newline + 1)...])
                return text
            }
            let more = output.fileHandleForReading.availableData
            if more.isEmpty { return "" }
            buffer += more
        }
    }

    func bytes() -> Data { Data(hex: line()) ?? Data() }

    func say(_ text: String) { input.fileHandleForWriting.write(Data((text + "\n").utf8)) }

    func say(_ data: Data) { say(data.hex) }

    /// Sends a message's frames as noise-peer.mjs expects: a count, then each frame.
    func send(_ frames: [Data]) {
        say(String(frames.count))
        frames.forEach { say($0) }
    }

    /// Takes the frames of one message back through `session`.
    func receive(_ session: NoiseSession) throws -> Data? {
        let count = Int(line()) ?? 0
        var message: Data?
        for _ in 0..<count { message = try session.openFrame(bytes()) }
        return message
    }

    func finish(_ session: NoiseSession) throws -> Int32 {
        send(try session.seal(Data()))
        try input.fileHandleForWriting.close()
        process.waitUntilExit()
        return process.terminationStatus
    }
}

/// The messages both tests echo: one small, and one in three pieces.
let echoed: [Data] = [Data("hello".utf8), Data((0..<150_000).map { UInt8($0 % 253) })]

@Test func swiftDesktopAgainstTheWebClient() throws {
    // noise-peer.mjs initiates, as the web client does; Swift answers as the Mac.
    let node = try NodePeer("relay/test/noise-peer.mjs")
    let keys = DeviceKey()
    let mac = NoiseSession.respond(keys)
    let second = try #require(try mac.handshake(node.bytes()))
    node.say(second)
    #expect(try mac.handshake(node.bytes()) == nil)
    #expect(node.line() == mac.code)
    #expect(node.line() == keys.publicKey.hex)
    #expect(node.bytes() == mac.peer)
    for message in echoed {
        node.send(try mac.seal(message))
        #expect(try node.receive(mac) == Data(message.reversed()))
    }
    #expect(try node.finish(mac) == 0)
}

@Test func swiftPhoneAgainstTheWebDesktop() throws {
    // Swift initiates, as the app does; noise-desktop.mjs answers as the Mac.
    let node = try NodePeer("relay/test/noise-desktop.mjs")
    let keys = DeviceKey()
    let (phone, first) = try NoiseSession.initiate(keys)
    node.say(first)
    let third = try #require(try phone.handshake(node.bytes()))
    node.say(third)
    let code = node.line()
    #expect(code.count == 6)
    #expect(code == phone.code)
    #expect(node.line() == keys.publicKey.hex)
    #expect(node.bytes() == phone.peer)
    for message in echoed {
        node.send(try phone.seal(message))
        #expect(try node.receive(phone) == Data(message.reversed()))
    }
    #expect(try node.finish(phone) == 0)
}
