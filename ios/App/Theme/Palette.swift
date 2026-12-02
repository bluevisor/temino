import SwiftUI
import TeminoRemoteKit

/// The Mac's theme (each window's `theme`), so the app looks like the
/// terminal it drives. Until a state arrives, the web app's dark defaults.
struct Palette: Equatable {
    var bg = Color(hex: "#111317")
    var panel = Color(hex: "#1a1d23")
    var raised = Color(hex: "#22262e")
    var line = Color(hex: "#2c313a")
    var text = Color(hex: "#e6e8ec")
    var dim = Color(hex: "#9aa1ad")
    var faint = Color(hex: "#868e9c")
    var accent = Color(hex: "#67b0e8")
    var done = Color(hex: "#8ccf7e")
    var error = Color(hex: "#e06c75")
    var waiting = Color(hex: "#f0a35e")
    var string = Color(hex: "#98c379")
    var variable = Color(hex: "#c678dd")
    var cursor = Color(hex: "#e6e8ec")
    var isDark = true

    init() {}

    init(theme: [String: String]) {
        func pick(_ key: String, _ fallback: Color) -> Color { theme[key].flatMap(Color.init(css:)) ?? fallback }
        let base = Palette()
        bg = pick("background", base.bg)
        panel = pick("surface", base.panel)
        raised = pick("raised", base.raised)
        line = pick("divider", base.line)
        text = pick("text", base.text)
        dim = pick("dim", base.dim)
        faint = pick("faint", base.faint)
        accent = pick("accent", base.accent)
        done = pick("success", base.done)
        error = pick("error", base.error)
        waiting = pick("warning", base.waiting)
        string = pick("string", base.string)
        variable = pick("variable", base.variable)
        cursor = pick("cursor", base.cursor)
        isDark = theme["background"].flatMap(RGB.init(css:)).map { $0.luma < 0.5 } ?? true
    }

    /// An agent's color: accent while it works, amber while it waits on you, green when done.
    func color(_ agent: AgentState?) -> Color {
        switch agent {
        case .running: accent
        case .waiting: waiting
        case .done: done
        case .idle, nil: faint
        }
    }
}

struct RGB: Hashable {
    var r: Double, g: Double, b: Double

    init?(css: String) {
        guard css.count == 7, css.hasPrefix("#"), let v = UInt32(css.dropFirst(), radix: 16) else { return nil }
        r = Double(v >> 16 & 0xff) / 255
        g = Double(v >> 8 & 0xff) / 255
        b = Double(v & 0xff) / 255
    }

    var luma: Double { 0.2126 * r + 0.7152 * g + 0.0722 * b }
}

extension Color {
    /// "#rrggbb", as the Mac writes colors; cached, since every cell has two.
    init?(css: String) {
        guard let color = ColorCache.shared.color(css) else { return nil }
        self = color
    }

    init(hex: String) { self = Color(css: hex) ?? .gray }
}

final class ColorCache: @unchecked Sendable {
    static let shared = ColorCache()
    private var colors: [String: Color] = [:]
    private let lock = NSLock()

    func color(_ css: String) -> Color? {
        lock.withLock {
            if let known = colors[css] { return known }
            guard let rgb = RGB(css: css) else { return nil }
            let color = Color(.sRGB, red: rgb.r, green: rgb.g, blue: rgb.b)
            if colors.count > 4096 { colors.removeAll() }
            colors[css] = color
            return color
        }
    }
}

private struct PaletteKey: EnvironmentKey {
    static let defaultValue = Palette()
}

extension EnvironmentValues {
    var palette: Palette {
        get { self[PaletteKey.self] }
        set { self[PaletteKey.self] = newValue }
    }
}

/// "~/…" for the home folder, as the Mac's chips show it.
func homePath(_ cwd: String?) -> String {
    (cwd ?? "").replacing(/^\/Users\/[^\/]+/, with: "~")
}
