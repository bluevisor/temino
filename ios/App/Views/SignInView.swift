import AuthenticationServices
import SwiftUI
import TeminoRemoteKit

/// Signing in through the relay with Apple or Google, in a web
/// authentication session that comes back to the app's temino:// scheme.
struct SignInView: View {
    @Environment(Remote.self) private var remote
    @Environment(\.webAuthenticationSession) private var webAuthenticationSession
    @Environment(\.palette) private var palette
    @State private var working = false
    @State private var problem: String?

    var body: some View {
        VStack(spacing: 18) {
            Spacer()
            Image(systemName: "apple.terminal.on.rectangle")
                .font(.system(size: 56))
                .foregroundStyle(palette.accent)
            Text("Temino Remote").font(.title.bold())
            Group {
                if let mac = remote.macAccount {
                    Text("Your Mac is signed in as **\(mac)**. Sign in here with that same account.")
                } else {
                    Text("Sign in with the account you use in Temino on your Mac.")
                }
            }
            .multilineTextAlignment(.center)
            .foregroundStyle(palette.dim)
            Button {
                Task { await signIn() }
            } label: {
                Text(working ? "Signing In…" : "Sign In").frame(maxWidth: 280).padding(.vertical, 6)
            }
            .buttonStyle(.borderedProminent)
            .disabled(working)
            if let problem {
                Text(problem).font(.footnote).foregroundStyle(palette.error).multilineTextAlignment(.center)
            }
            Spacer()
        }
        .padding(24)
        .frame(maxWidth: 480)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(palette.bg)
    }

    private func signIn() async {
        working = true
        problem = nil
        defer { working = false }
        let relay = SignIn.production
        let state = SignIn.newState()
        let url = SignIn.loginURL(relay: relay, state: state, publicKey: remote.deviceKey.publicKey,
                                  name: UIDevice.current.name, account: remote.macAccount)
        do {
            let back = try await webAuthenticationSession.authenticate(using: url, callback: .customScheme(SignIn.callbackScheme),
                                                                       additionalHeaderFields: [:])
            guard let credentials = SignIn.credentials(from: back, relay: relay, state: state) else {
                problem = "The sign-in didn't finish. Try again."
                return
            }
            remote.signedIn(credentials)
        } catch ASWebAuthenticationSessionError.canceledLogin {
            // Closed by hand: nothing to say.
        } catch {
            problem = error.localizedDescription
        }
    }
}
