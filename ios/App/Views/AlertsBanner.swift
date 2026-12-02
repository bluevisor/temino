import SwiftUI
import TeminoRemoteKit

/// A tab whose agent started waiting on you, or finished, while you looked
/// elsewhere: a banner, newest three. A waiting one answers from here.
struct AlertsBanner: View {
    @Environment(Remote.self) private var remote
    @Environment(\.palette) private var palette

    var body: some View {
        VStack(spacing: 6) {
            ForEach(remote.alerts.suffix(3)) { alert in
                HStack(spacing: 10) {
                    StateDot(state: alert.state)
                    VStack(alignment: .leading, spacing: 1) {
                        Text("\(alert.tab + 1). \(alert.title) \(alert.state == .waiting ? "needs you" : "is done")")
                            .font(.subheadline.weight(.semibold)).lineLimit(1)
                        Text(alert.what).font(.caption).foregroundStyle(palette.faint).lineLimit(1)
                    }
                    Spacer(minLength: 4)
                    if alert.state == .waiting {
                        Button("Deny") { remote.answer(alert, .deny) }.buttonStyle(.bordered)
                        Button("Allow") { remote.answer(alert, .allow) }.buttonStyle(.borderedProminent).tint(palette.done)
                    }
                    Button("Open") { remote.answer(alert, .open) }.buttonStyle(.bordered)
                }
                .controlSize(.small)
                .padding(10)
                .background(palette.raised, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(palette.color(alert.state).opacity(0.6)))
                .shadow(color: .black.opacity(0.25), radius: 8, y: 3)
                .transition(.move(edge: .top).combined(with: .opacity))
                .gesture(DragGesture(minimumDistance: 20).onEnded { if $0.translation.height < -20 { remote.answer(alert, .dismiss) } })
            }
        }
        .padding(.horizontal, 10)
        .padding(.top, 4)
        .animation(.snappy, value: remote.alerts)
        .sensoryFeedback(.warning, trigger: remote.alerts.count) { old, new in new > old }
    }
}
