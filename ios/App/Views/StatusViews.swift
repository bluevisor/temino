import SwiftUI
import TeminoRemoteKit

/// A message in the middle of the screen, with an action under it.
struct CenterMessage<Actions: View>: View {
    @Environment(\.palette) private var palette
    let title: String
    let message: String
    @ViewBuilder var actions: Actions

    var body: some View {
        VStack(spacing: 14) {
            Text(title).font(.title2.bold()).foregroundStyle(palette.text)
            Text(message).multilineTextAlignment(.center).foregroundStyle(palette.dim)
            actions
        }
        .padding(28)
        .frame(maxWidth: 460)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(palette.bg)
    }
}

/// The Mac asks whether to let this device in: both screens show the same six digits.
struct ApprovalView: View {
    @Environment(Remote.self) private var remote
    @Environment(\.palette) private var palette
    let code: String

    var body: some View {
        CenterMessage(title: "Approve on \(remote.machineName)",
                      message: "Temino on your Mac is asking whether to let this device control it. Check that it shows the same code:") {
            Text(spaced)
                .font(.system(size: 44, weight: .semibold, design: .monospaced))
                .foregroundStyle(palette.text)
                .padding(.vertical, 8)
                .accessibilityLabel(code.map(String.init).joined(separator: " "))
                .accessibilityIdentifier("code")
            Text("Then choose Allow there.").foregroundStyle(palette.dim)
            ProgressView().padding(.top, 4)
        }
    }

    private var spaced: String { code.count == 6 ? "\(code.prefix(3)) \(code.suffix(3))" : code }
}

/// The Mac said no, or disconnected this device.
struct DeniedView: View {
    @Environment(Remote.self) private var remote

    var body: some View {
        CenterMessage(title: "Not connected",
                      message: "\(remote.machineName) said no, or disconnected this device. To control it again, ask, then allow it there.") {
            Button("Ask Again") { remote.askAgain() }.buttonStyle(.borderedProminent)
        }
    }
}

/// The Mac's six digits weren't this phone's: the session was dropped and no code is shown.
struct MismatchView: View {
    @Environment(Remote.self) private var remote

    var body: some View {
        CenterMessage(title: "Not connected", message: "The codes don't match: someone may be in between. Try again.") {
            Button("Try Again") { remote.askAgain() }.buttonStyle(.borderedProminent)
        }
    }
}

struct ConnectingView: View {
    @Environment(Remote.self) private var remote
    @Environment(\.palette) private var palette

    var body: some View {
        VStack(spacing: 12) {
            ProgressView()
            Text(remote.status ?? "Connecting to \(remote.machineName)…").foregroundStyle(palette.dim)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(palette.bg)
    }
}

/// Another connection with this device's sign-in took over.
struct PausedView: View {
    @Environment(Remote.self) private var remote

    var body: some View {
        CenterMessage(title: "Open somewhere else",
                      message: "Temino Remote connected again from another place with this device's sign-in.") {
            Button("Use Here") { remote.connect() }.buttonStyle(.borderedProminent)
        }
    }
}
