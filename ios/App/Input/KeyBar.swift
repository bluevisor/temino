import SwiftUI
import TeminoRemoteKit

/// The keys a phone's keyboard lacks, along the bottom of the pane: Esc,
/// Tab, Ctrl (for the next key), ^C, the arrows, ⌫ and ⏎. While the pane's
/// agent waits on you, Allow and Deny come first (Claude Code's prompt:
/// Return takes the first choice, Esc declines).
struct KeyBar: View {
    @Environment(Remote.self) private var remote
    @Environment(InputState.self) private var input
    @Environment(\.palette) private var palette

    var body: some View {
        @Bindable var input = input
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                key(systemImage: input.typing ? "keyboard.chevron.compact.down" : "keyboard", label: input.typing ? "Hide Keyboard" : "Keyboard") {
                    input.typing.toggle()
                }
                if remote.currentPane?.agent == .waiting {
                    key("Allow", tint: palette.done) { remote.key(.enter) }
                    key("Deny", tint: palette.error) { remote.key(.escape) }
                }
                key("Esc") { press(.escape) }
                key("Tab") { press(.tab) }
                Toggle(isOn: $input.ctrl) { Text("Ctrl").font(.system(.subheadline, design: .monospaced)) }
                    .toggleStyle(.button)
                    .tint(palette.accent)
                    .accessibilityHint("Applies to the next key")
                key("^C", label: "Control C") { remote.key("c", mods: [.ctrl]) }
                key(systemImage: "arrow.left", label: "Left") { press(.left) }
                key(systemImage: "arrow.up", label: "Up") { press(.up) }
                key(systemImage: "arrow.down", label: "Down") { press(.down) }
                key(systemImage: "arrow.right", label: "Right") { press(.right) }
                key(systemImage: "delete.left", label: "Backspace") { press(.backspace) }
                key(systemImage: "return", label: "Return") { press(.enter) }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
        }
        .background(palette.panel)
        .overlay(alignment: .top) { Rectangle().fill(palette.line).frame(height: 1) }
    }

    private func key(_ title: String, label: String? = nil, tint: Color? = nil, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title).font(.system(.subheadline, design: .monospaced)).frame(minWidth: 30)
        }
        .buttonStyle(.bordered)
        .tint(tint ?? palette.text)
        .accessibilityLabel(label ?? title)
    }

    private func key(systemImage: String, label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: systemImage).frame(minWidth: 24, minHeight: 20)
        }
        .buttonStyle(.bordered)
        .tint(palette.text)
        .accessibilityLabel(label)
    }

    /// A key from the bar, with Ctrl if it's waiting for one.
    private func press(_ key: NamedKey) {
        remote.key(key, mods: input.ctrl ? [.ctrl] : [])
        input.ctrl = false
    }
}
