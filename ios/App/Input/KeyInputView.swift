import GameController
import SwiftUI
import TeminoRemoteKit
import UIKit

/// The typing state shared by the key bar and the input view: whether the
/// keyboard is up, and the key bar's Ctrl, which applies to the next key.
@Observable
@MainActor
final class InputState {
    var typing = false
    var ctrl = false

    /// An iPad with a hardware keyboard: keys go to the pane without the
    /// on-screen keyboard, so the pane takes them as soon as it's shown.
    var hardwareKeyboard: Bool { UIDevice.current.userInterfaceIdiom == .pad && GCKeyboard.coalesced != nil }
}

/// An invisible view that takes the keyboard. Typing goes straight to the
/// pane as the Mac's own editor expects it, a key or a run of text at a
/// time: text as `text`, Return, Tab and ⌫ as keys. A hardware keyboard's
/// arrows, Esc, and Ctrl and ⌘ combinations go as keys with their mods.
struct KeyInput: UIViewRepresentable {
    @Environment(Remote.self) private var remote
    @Environment(InputState.self) private var input

    func makeUIView(context: Context) -> KeyInputView {
        let view = KeyInputView()
        view.coordinator = context.coordinator
        return view
    }

    func updateUIView(_ view: KeyInputView, context: Context) {
        context.coordinator.remote = remote
        context.coordinator.input = input
        let typing = input.typing
        // After this update: a view can't take the keyboard while SwiftUI lays it out.
        DispatchQueue.main.async {
            if typing, !view.isFirstResponder { _ = view.becomeFirstResponder() }
            if !typing, view.isFirstResponder { _ = view.resignFirstResponder() }
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(remote: remote, input: input) }

    @MainActor
    final class Coordinator {
        var remote: Remote
        var input: InputState

        init(remote: Remote, input: InputState) {
            self.remote = remote
            self.input = input
        }

        func text(_ text: String) {
            // The key bar's Ctrl takes the next character as a Ctrl key.
            if input.ctrl, text.count == 1 {
                input.ctrl = false
                return remote.key(text.lowercased(), mods: [.ctrl])
            }
            remote.text(text)
        }

        func key(_ key: String, _ mods: [Modifier]) {
            var mods = mods
            if input.ctrl, !mods.contains(.ctrl) {
                input.ctrl = false
                mods.append(.ctrl)
            }
            remote.key(key, mods: mods)
        }

        func focused(_ on: Bool) {
            if input.typing != on { input.typing = on }
        }
    }
}

final class KeyInputView: UIView, UIKeyInput {
    weak var coordinator: KeyInput.Coordinator?

    // No autocorrection, capitals or smart punctuation: a shell wants what's typed.
    var autocorrectionType: UITextAutocorrectionType = .no
    var autocapitalizationType: UITextAutocapitalizationType = .none
    var spellCheckingType: UITextSpellCheckingType = .no
    var smartQuotesType: UITextSmartQuotesType = .no
    var smartDashesType: UITextSmartDashesType = .no
    var smartInsertDeleteType: UITextSmartInsertDeleteType = .no
    var inlinePredictionType: UITextInlinePredictionType = .no
    var keyboardAppearance: UIKeyboardAppearance = .dark
    var keyboardType: UIKeyboardType = .asciiCapable
    var returnKeyType: UIReturnKeyType = .default

    override var canBecomeFirstResponder: Bool { true }

    override func becomeFirstResponder() -> Bool {
        let done = super.becomeFirstResponder()
        if done { coordinator?.focused(true) }
        return done
    }

    override func resignFirstResponder() -> Bool {
        let done = super.resignFirstResponder()
        if done { coordinator?.focused(false) }
        return done
    }

    // Always "has text", so ⌫ reaches the pane even with nothing typed here.
    var hasText: Bool { true }

    func insertText(_ text: String) {
        switch text {
        case "\n", "\r": coordinator?.key(NamedKey.enter.rawValue, [])
        case "\t": coordinator?.key(NamedKey.tab.rawValue, [])
        default: coordinator?.text(text)
        }
    }

    func deleteBackward() { coordinator?.key(NamedKey.backspace.rawValue, []) }

    override func paste(_ sender: Any?) {
        if let text = UIPasteboard.general.string { coordinator?.text(text) }
    }

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        action == #selector(paste(_:)) ? UIPasteboard.general.hasStrings : false
    }

    // MARK: - hardware keys

    /// Presses this view sent as keys: their ends aren't passed on either.
    private var taken = Set<ObjectIdentifier>()

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        var rest = Set<UIPress>()
        for press in presses {
            if let key = press.key, send(key) { taken.insert(ObjectIdentifier(press)) } else { rest.insert(press) }
        }
        if !rest.isEmpty { super.pressesBegan(rest, with: event) }
    }

    override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        let rest = presses.filter { taken.remove(ObjectIdentifier($0)) == nil }
        if !rest.isEmpty { super.pressesEnded(rest, with: event) }
    }

    override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        let rest = presses.filter { taken.remove(ObjectIdentifier($0)) == nil }
        if !rest.isEmpty { super.pressesCancelled(rest, with: event) }
    }

    private static let named: [UIKeyboardHIDUsage: NamedKey] = [
        .keyboardUpArrow: .up, .keyboardDownArrow: .down, .keyboardLeftArrow: .left, .keyboardRightArrow: .right,
        .keyboardHome: .home, .keyboardEnd: .end, .keyboardPageUp: .pageUp, .keyboardPageDown: .pageDown,
        .keyboardDeleteForward: .delete, .keyboardDeleteOrBackspace: .backspace, .keyboardTab: .tab,
        .keyboardReturnOrEnter: .enter, .keypadEnter: .enter, .keyboardEscape: .escape,
    ]

    /// Sends a key that isn't plain text; false leaves it to be typed.
    private func send(_ key: UIKey) -> Bool {
        var mods: [Modifier] = []
        let flags = key.modifierFlags
        if flags.contains(.shift) { mods.append(.shift) }
        if flags.contains(.control) { mods.append(.ctrl) }
        if flags.contains(.alternate) { mods.append(.alt) }
        if flags.contains(.command) { mods.append(.cmd) }
        if let named = Self.named[key.keyCode] {
            coordinator?.key(named.rawValue, mods)
            return true
        }
        guard flags.contains(.control) || flags.contains(.command) else { return false }
        let char = key.charactersIgnoringModifiers.lowercased()
        guard char.count == 1 else { return false }
        if flags.contains(.command), char == "v", !flags.contains(.control) {
            paste(nil)
            return true
        }
        coordinator?.key(char, mods.filter { $0 != .shift })
        return true
    }
}
