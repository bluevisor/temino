import SwiftUI
import TeminoRemoteKit

/// A command and its output: the folder and branch it ran in, how it ended
/// and how long it took, the command, then its lines.
struct BlockView: View {
    @Environment(\.palette) private var palette
    let block: Block
    let font: CellFont

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if block.kind == "command", !block.command.isEmpty {
                HStack(spacing: 6) {
                    Chips(cwd: block.cwd, branch: block.branch)
                    Spacer(minLength: 4)
                    status
                }
                CommandText(prompt: "❯", command: block.command, color: palette.accent, size: font.size + 1)
            } else if block.kind == "ai", !block.command.isEmpty {
                CommandText(prompt: "✦", command: block.command, color: palette.variable, size: font.size + 1)
            }
            if !block.lines.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    TerminalRows(lines: block.lines, cursor: block.running ? block.cursor : nil, font: font, palette: palette)
                        .equatable()
                }
                .padding(.top, 2)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.panel, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(border, lineWidth: 1))
    }

    private var border: Color {
        if block.running { return palette.accent.opacity(0.55) }
        if let exit = block.exit, exit != 0 { return palette.error.opacity(0.55) }
        return palette.line
    }

    @ViewBuilder private var status: some View {
        Group {
            if block.running {
                Text("● \(seconds(block.secs))").foregroundStyle(palette.accent)
            } else if let exit = block.exit {
                if exit == 0 {
                    Text("✓ \(seconds(block.secs))").foregroundStyle(palette.done)
                } else {
                    Text("✗ \(exit) · \(seconds(block.secs))").foregroundStyle(palette.error)
                }
            }
        }
        .font(.caption)
        .lineLimit(1)
    }
}

/// "0.1s", or "2m 5s" past a minute.
func seconds(_ s: Double) -> String {
    if s < 60 { return String(format: "%.1fs", s) }
    let whole = Int(s.rounded())
    return "\(whole / 60)m \(whole % 60)s"
}

/// The folder (from ~) and git branch a command ran in.
struct Chips: View {
    @Environment(\.palette) private var palette
    let cwd: String
    let branch: String?
    var ai = false

    var body: some View {
        HStack(spacing: 6) {
            chip(homePath(cwd), palette.dim)
            if let branch, !branch.isEmpty { chip(branch, palette.variable) }
            if ai { chip("AI", palette.variable) }
        }
        .font(.caption)
    }

    private func chip(_ text: String, _ color: Color) -> some View {
        Text(text)
            .lineLimit(1)
            .truncationMode(.head)
            .foregroundStyle(color)
            .padding(.horizontal, 6)
            .padding(.vertical, 1)
            .background(palette.raised, in: RoundedRectangle(cornerRadius: 5))
    }
}

/// A command as it was typed: "❯ ls -la".
struct CommandText: View {
    @Environment(\.palette) private var palette
    let prompt: String
    let command: String
    let color: Color
    let size: CGFloat

    var body: some View {
        var text = AttributedString(prompt + " ")
        text.foregroundColor = color
        var rest = AttributedString(command)
        rest.foregroundColor = palette.text
        text.append(rest)
        return Text(text)
            .font(.system(size: size, design: .monospaced))
            .lineLimit(3)
            .textSelection(.enabled)
    }
}
