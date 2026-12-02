import Foundation
import Security

/// Where this device keeps its secrets: the Keychain in the app, memory in tests.
public protocol SecretStore: AnyObject, Sendable {
    func data(_ name: String) -> Data?
    func set(_ data: Data?, _ name: String)
}

/// Generic-password items for this app, readable only on this device
/// (never in a backup or another device's Keychain), and after the first
/// unlock so a reconnect in the background can still read them.
public final class KeychainStore: SecretStore {
    private let service: String

    public init(service: String = "com.bluevisor.temino.remote") { self.service = service }

    private func query(_ name: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: service,
         kSecAttrAccount as String: name]
    }

    public func data(_ name: String) -> Data? {
        var q = query(name)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess else { return nil }
        return out as? Data
    }

    public func set(_ data: Data?, _ name: String) {
        SecItemDelete(query(name) as CFDictionary)
        guard let data else { return }
        var q = query(name)
        q[kSecValueData as String] = data
        q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        SecItemAdd(q as CFDictionary, nil)
    }
}

public final class MemoryStore: SecretStore, @unchecked Sendable {
    private var items: [String: Data] = [:]
    private let lock = NSLock()

    public init() {}

    public func data(_ name: String) -> Data? { lock.withLock { items[name] } }
    public func set(_ data: Data?, _ name: String) { lock.withLock { items[name] = data } }
}

/// This device's key and sign-in, kept in a SecretStore.
public struct Vault: Sendable {
    public let store: SecretStore

    public init(_ store: SecretStore) { self.store = store }

    /// The device's long-term key: made once, then the same one every launch.
    /// The relay ties it to the account and each Mac approves it once.
    public func deviceKey() -> DeviceKey {
        if let raw = store.data("device-key"), let key = try? DeviceKey(raw: raw) { return key }
        let key = DeviceKey()
        store.set(key.raw, "device-key")
        return key
    }

    public var credentials: Credentials? {
        get { store.data("credentials").flatMap { try? JSONDecoder().decode(Credentials.self, from: $0) } }
        nonmutating set { store.set(newValue.flatMap { try? JSONEncoder().encode($0) }, "credentials") }
    }
}
