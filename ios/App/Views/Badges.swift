import SwiftUI
import TeminoRemoteKit

/// A row's number, marked as the Mac marks it: plain at rest, a ring and a
/// dot going round while its agent works, amber while it waits on you,
/// green when it's done.
struct NumberBadge: View {
    @Environment(\.palette) private var palette
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let number: Int
    let agent: AgentState?

    var body: some View {
        ZStack {
            Circle().fill(fill)
            if agent == .running {
                Circle().strokeBorder(palette.accent.opacity(0.35), lineWidth: 1.5)
                if !reduceMotion {
                    TimelineView(.animation) { time in
                        let turn = time.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1.1) / 1.1
                        Circle().fill(palette.accent).frame(width: 5, height: 5)
                            .offset(y: -10)
                            .rotationEffect(.degrees(turn * 360))
                    }
                }
            }
            Text("\(number)")
                .font(.system(size: number > 9 ? 10.5 : 12, weight: .medium).monospacedDigit())
                .foregroundStyle(ink)
        }
        .frame(width: 22, height: 22)
        .accessibilityLabel(label)
    }

    private var fill: Color {
        switch agent {
        case .waiting: palette.waiting
        case .done: palette.done
        case .running: palette.accent.opacity(0.12)
        default: .clear
        }
    }

    private var ink: Color {
        switch agent {
        case .waiting, .done: Color(hex: "#1b1d22")
        case .running: palette.text
        default: palette.faint
        }
    }

    private var label: String {
        switch agent {
        case .running: "\(number), working"
        case .waiting: "\(number), waiting for you"
        case .done: "\(number), done"
        default: "\(number)"
        }
    }
}

/// A small dot in an agent's (or a machine's) state color.
struct StateDot: View {
    @Environment(\.palette) private var palette
    let state: AgentState?
    var hidden = false

    var body: some View {
        Circle()
            .fill(palette.color(state))
            .frame(width: 9, height: 9)
            .opacity(hidden ? 0 : 1)
    }
}

/// A card's look: the panel color, a hairline border, the accent when current.
struct CardStyle: ViewModifier {
    @Environment(\.palette) private var palette
    var current = false

    func body(content: Content) -> some View {
        content
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(palette.panel, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(current ? palette.accent : palette.line, lineWidth: 1))
            .contentShape(RoundedRectangle(cornerRadius: 10))
    }
}

extension View {
    func card(current: Bool = false) -> some View { modifier(CardStyle(current: current)) }
}

/// A title over a dimmer line, both kept to one line.
struct TitleStack: View {
    @Environment(\.palette) private var palette
    let title: String
    var subtitle: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.body.weight(.semibold)).foregroundStyle(palette.text).lineLimit(1)
            if let subtitle, !subtitle.isEmpty {
                Text(subtitle).font(.footnote).foregroundStyle(palette.faint).lineLimit(1).truncationMode(.head)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
