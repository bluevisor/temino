import SwiftUI
import TeminoRemoteKit

/// The user level: every Mac signed in to your account. Tap an online one
/// to drive it; swipe a row to sign that Mac out (asked twice while it's
/// online, since that signs it out of Remote Control) or remove it.
struct MachinesView: View {
    @Environment(Remote.self) private var remote
    @Environment(\.palette) private var palette
    @State private var signingOut: Device?
    @State private var leaving = false

    var body: some View {
        List {
            if remote.wrongAccount, let mac = remote.macAccount {
                Section {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Wrong account").font(.headline)
                        Text("This device is signed in as **\(remote.phoneAccount)**, but your Mac is signed in as **\(mac)**. Sign out, then sign in with \(mac).")
                            .font(.callout).foregroundStyle(palette.dim)
                    }
                }
            }
            Section {
                if remote.phase == .connecting && remote.devices.isEmpty {
                    HStack { ProgressView(); Text(remote.status ?? "Connecting…").foregroundStyle(palette.dim) }
                } else if remote.desktops.isEmpty {
                    Text("No Mac on this account yet. In Temino, open Settings and sign in to Remote Control.")
                        .foregroundStyle(palette.dim)
                }
                ForEach(remote.desktops) { device in
                    Button { remote.open(device) } label: { row(device) }
                        .disabled(!device.online)
                        .swipeActions {
                            Button(device.online ? "Sign Out" : "Remove", role: .destructive) {
                                if device.online { signingOut = device } else { remote.forget(device) }
                            }
                        }
                        .contextMenu {
                            Button(device.online ? "Sign Out…" : "Remove", systemImage: "rectangle.portrait.and.arrow.right", role: .destructive) {
                                if device.online { signingOut = device } else { remote.forget(device) }
                            }
                        }
                }
            } header: {
                Text("Machines")
            }
            .listRowBackground(palette.panel)
            Section {
                Text(remote.phoneAccount.isEmpty ? "Signed in" : "Signed in as \(remote.phoneAccount)")
                    .font(.footnote).foregroundStyle(palette.faint)
                Button("Sign Out", role: .destructive) { leaving = true }
            }
            .listRowBackground(palette.panel)
        }
        .scrollContentBackground(.hidden)
        .background(palette.bg)
        .confirmationDialog("Sign \(signingOut?.name ?? "it") out of Remote Control?", isPresented: .init(
            get: { signingOut != nil }, set: { if !$0 { signingOut = nil } }), titleVisibility: .visible) {
            Button("Sign Out", role: .destructive) {
                if let signingOut { remote.forget(signingOut) }
            }
        } message: {
            Text("It's online. It will need to sign in again before you can control it.")
        }
        .confirmationDialog("Sign this device out?", isPresented: $leaving, titleVisibility: .visible) {
            Button("Sign Out", role: .destructive) { remote.signOut() }
        }
    }

    private func row(_ device: Device) -> some View {
        HStack(spacing: 12) {
            Circle().fill(device.online ? palette.done : palette.faint).frame(width: 9, height: 9)
            TitleStack(title: device.name, subtitle: device.online ? "Online" : "Offline")
            if device.id == remote.machine {
                Image(systemName: remote.secure ? "lock.fill" : "checkmark").foregroundStyle(palette.accent)
                    .accessibilityLabel(remote.secure ? "Connected, end to end encrypted" : "Current")
            }
        }
        .contentShape(Rectangle())
    }
}
