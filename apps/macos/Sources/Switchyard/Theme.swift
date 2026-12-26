import SwiftUI
import SwitchyardKit

/// Brand palette (docs/design.md section 21). Text on Signal Orange is always Carbon Black.
enum Brand {
    static let signalOrange = Color(red: 0xF5 / 255, green: 0x74 / 255, blue: 0)
    static let carbonBlack = Color(red: 0x11 / 255, green: 0x11 / 255, blue: 0x11 / 255)
    static let graphite = Color(red: 0x24 / 255, green: 0x24 / 255, blue: 0x24 / 255)
    static let offWhite = Color(red: 0xFA / 255, green: 0xF9 / 255, blue: 0xF6 / 255)
    /// Orange text: A84F00 on light backgrounds (4.5:1); Signal Orange itself on dark ones.
    static let orangeText = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(srgbRed: 0xF5 / 255, green: 0x74 / 255, blue: 0, alpha: 1)
            : NSColor(srgbRed: 0xA8 / 255, green: 0x4F / 255, blue: 0, alpha: 1)
    })
    // The bar of a waiting agent and its dropdown: its own light or dark orange, with text that reads on it.
    // The side menu of Settings and the bar under a page, in the KDE app's colours.
    static let ink = dynamic(light: 0x1C1C1A, dark: 0xF3F2EF)
    static let line = dynamic(light: 0xE4E2DC, dark: 0x383836)
    static let side = dynamic(light: 0xF5F4F0, dark: 0x161615)
    static let menuHover = dynamic(light: 0xECEAE4, dark: 0x2C2C2A)
    static let menuPick = dynamic(light: 0xE2DFD7, dark: 0x383734)
    static let focusRing = dynamic(light: 0x2B6CB0, dark: 0x6FB1FF)
    /// The border of a text field: at least 3:1 against the field and the sheet.
    static let fieldEdge = dynamic(light: 0x85858A, dark: 0x808085)
    static let askFill = dynamic(light: 0xFDEEDF, dark: 0x34261A)
    static let askBox = dynamic(light: 0xFFFFFF, dark: 0x1F1812)
    static let askText = dynamic(light: 0x111111, dark: 0xFAF9F6)
    static let askQuietText = dynamic(light: 0x5A4636, dark: 0xD3C2AF)
    static let askAccentText = dynamic(light: 0x8F4300, dark: 0xFFA14D)
    static let askEdge = dynamic(light: 0xE8CDB0, dark: 0x5A4531)
    // The same for a finished turn, which asks nothing: teal.
    static let teal = Color(red: 0x14 / 255, green: 0xB8 / 255, blue: 0xA6 / 255)
    static let tealText = dynamic(light: 0x0F766E, dark: 0x2DD4BF)
    static let finishedFill = dynamic(light: 0xE3F6F3, dark: 0x15302C)
    static let finishedBox = dynamic(light: 0xFFFFFF, dark: 0x0E1F1C)
    static let finishedQuietText = dynamic(light: 0x35524E, dark: 0xB5D3CE)
    static let finishedEdge = dynamic(light: 0xB4DED8, dark: 0x2C554E)

    static func dynamic(light: Int, dark: Int) -> Color {
        func color(_ rgb: Int) -> NSColor {
            NSColor(srgbRed: CGFloat(rgb >> 16 & 0xFF) / 255, green: CGFloat(rgb >> 8 & 0xFF) / 255, blue: CGFloat(rgb & 0xFF) / 255, alpha: 1)
        }
        return Color(nsColor: NSColor(name: nil) { $0.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? color(dark) : color(light) })
    }
    static let nsCarbon = NSColor(srgbRed: 0x11 / 255, green: 0x11 / 255, blue: 0x11 / 255, alpha: 1)
    static let nsOffWhite = NSColor(srgbRed: 0xFA / 255, green: 0xF9 / 255, blue: 0xF6 / 255, alpha: 1)
    static let nsOrange = NSColor(srgbRed: 0xF5 / 255, green: 0x74 / 255, blue: 0, alpha: 1)
}

/// Primary action: Signal Orange fill, Carbon Black label.
struct SignalButtonStyle: ButtonStyle {
    var compact = false
    var tint = Brand.signalOrange
    @Environment(\.isEnabled) private var isEnabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(compact ? .callout.weight(.semibold) : .body.weight(.semibold))
            .foregroundStyle(Brand.carbonBlack)
            .padding(.horizontal, compact ? 9 : 14)
            .padding(.vertical, compact ? 3 : 6)
            .background(RoundedRectangle(cornerRadius: 6).fill(tint.opacity(configuration.isPressed ? 0.75 : 1)))
            .opacity(isEnabled ? 1 : 0.4)
    }
}

/// The colours of a waiting agent: orange when it asks, teal when it only finished its turn.
struct AskPalette {
    var accent, fill, box, text, quietText, accentText, edge: Color
    static let asking = AskPalette(accent: Brand.signalOrange, fill: Brand.askFill, box: Brand.askBox, text: Brand.askText,
                                   quietText: Brand.askQuietText, accentText: Brand.askAccentText, edge: Brand.askEdge)
    static let finished = AskPalette(accent: Brand.teal, fill: Brand.finishedFill, box: Brand.finishedBox, text: Brand.askText,
                                     quietText: Brand.finishedQuietText, accentText: Brand.tealText, edge: Brand.finishedEdge)
    static func of(_ session: Session) -> AskPalette { session.isFinishedTurn ? finished : asking }
}

extension SessionState {
    var label: String {
        switch self {
        case .preparing: return "Preparing"
        case .waitingOnMe: return "Waiting for you"
        case .running: return "Running"
        case .review: return "Review"
        case .done: return "Done"
        case .failed: return "Failed"
        }
    }
    var color: Color {
        switch self {
        case .waitingOnMe: return Brand.signalOrange
        case .running: return .green
        case .preparing: return .blue
        case .review: return .purple
        case .done: return .secondary
        case .failed: return .red
        }
    }
}

extension SourceKind {
    var label: String { self == .github ? "GitHub" : self == .aws ? "AWS" : rawValue.capitalized }
    var symbol: String {
        switch self {
        case .jira: return "ticket"
        case .github: return "arrow.triangle.pull"
        case .slack: return "number"
        case .yumdrake: return "shippingbox"
        case .aws: return "cloud"
        }
    }
}
struct StateChip: View {
    let session: Session
    var body: some View {
        let waiting = session.state == .waitingOnMe
        HStack(spacing: 4) {
            if !waiting { Circle().fill(session.state.color).frame(width: 6, height: 6) }
            Text(waiting ? AgentAsk.shortWords(for: session) : session.state.label)
        }
        .font(.caption.weight(.semibold))
        .foregroundStyle(waiting ? Brand.carbonBlack : .primary)
        .padding(.horizontal, 8).padding(.vertical, 2)
        .background(Capsule().fill(waiting ? AskPalette.of(session).accent : session.state.color.opacity(0.16)))
        .accessibilityLabel("State: \(session.state.label)")
    }
}

struct Badge: View {
    let text: String
    var systemImage: String?
    var body: some View {
        HStack(spacing: 3) {
            if let systemImage { Image(systemName: systemImage) }
            Text(text)
        }
        .font(.caption)
        .padding(.horizontal, 6).padding(.vertical, 1.5)
        .background(RoundedRectangle(cornerRadius: 4).fill(.quaternary))
    }
}

struct CountBadge: View {
    let count: Int
    var highlighted = false
    var tint = Brand.signalOrange
    var body: some View {
        Text("\(count)")
            .font(.caption.weight(.semibold).monospacedDigit())
            .foregroundStyle(highlighted ? Brand.carbonBlack : .secondary)
            .padding(.horizontal, 6).padding(.vertical, 1)
            .background(Capsule().fill(highlighted ? AnyShapeStyle(tint) : AnyShapeStyle(.quaternary)))
    }
}

extension Date {
    var relative: String { formatted(.relative(presentation: .named, unitsStyle: .abbreviated)) }
}

func formatTokens(_ n: UInt64) -> String {
    n >= 1_000_000 ? String(format: "%.1fM", Double(n) / 1e6) : n >= 1000 ? String(format: "%.1fk", Double(n) / 1e3) : "\(n)"
}
func formatCost(_ usd: Double) -> String { usd.formatted(.currency(code: "USD").precision(.fractionLength(2))) }

/// Cost for display. Models without a known price count as zero in the total, so say so instead of showing a misleading figure.
func costText(_ usage: UsageSummary) -> String {
    let unpriced = usage.unpricedModels
    if unpriced.isEmpty { return formatCost(usage.total.estimatedCostUsd) }
    let names = unpriced.joined(separator: ", ")
    return usage.total.estimatedCostUsd > 0
        ? "\(formatCost(usage.total.estimatedCostUsd)) + cost unknown for \(names)"
        : "cost unknown for \(names)"
}

extension Session {
    /// The dot that says its state: orange asks, teal only finished.
    var dotColor: Color { state == .waitingOnMe ? AskPalette.of(self).accent : state.color }
}
