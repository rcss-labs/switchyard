import SwiftUI
import SwitchyardKit

let codexBlue = Color(nsColor: .systemBlue)
func agentColor(_ a: AgentKind) -> Color {
    switch a {
    case .claude: Brand.signalOrange
    case .codex: codexBlue
    default: .teal
    }
}
/// Deleted and other agents are neutral grey, stacked last.
func bucketColor(_ b: UsageBucket) -> Color { b.tool.map(agentColor) ?? .gray }

/// A titled box in the same look as a grouped form section.
struct Panel<Content: View, Trailing: View>: View {
    let title: String
    @ViewBuilder var trailing: () -> Trailing
    @ViewBuilder var content: () -> Content
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack { Text(title).font(.headline); Spacer(minLength: 8); trailing() }.padding(.horizontal, 10)
            VStack(alignment: .leading, spacing: 0, content: content)
                .padding(10).frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 10).fill(.quinary))
        }
    }
}
extension Panel where Trailing == EmptyView {
    init(_ title: String, @ViewBuilder content: @escaping () -> Content) { self.init(title: title, trailing: { EmptyView() }, content: content) }
}

struct Figure: View {
    let label: String, value: String, note: String
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.callout).foregroundStyle(.secondary)
            Text(value).font(.title.weight(.semibold)).monospacedDigit().lineLimit(1).minimumScaleFactor(0.6)
            Text(note).font(.caption).foregroundStyle(.secondary).lineLimit(1)
        }
        .padding(10).frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 10).fill(.quinary))
        .accessibilityElement(children: .combine)
    }
}

/// Left and right side by side in a wide window, one above the other in a narrow one.
struct SideBySide<L: View, R: View>: View {
    var rightWidth: CGFloat = 380
    var threshold: CGFloat = 1350
    @ViewBuilder var left: () -> L
    @ViewBuilder var right: () -> R
    @State private var width: CGFloat = 0
    var body: some View {
        Group {
            if width > threshold {
                HStack(alignment: .top, spacing: 20) { VStack(spacing: 20, content: left); VStack(spacing: 20, content: right).frame(width: min(max(rightWidth, width * 0.28), 620)) }
            } else { VStack(spacing: 20) { left(); right() } }
        }
        .frame(maxWidth: .infinity)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    }
}

struct ShareRow: View {
    let name: String, value: String, note: String, share: Double, color: Color
    var body: some View {
        VStack(spacing: 4) {
            HStack { Text(name).lineLimit(1); Spacer(); Text(value).monospacedDigit(); Text(note).foregroundStyle(.secondary).monospacedDigit().frame(minWidth: 40, alignment: .trailing) }
            GeometryReader { g in
                ZStack(alignment: .leading) { Capsule().fill(.quaternary); Capsule().fill(color).frame(width: max(3, g.size.width * min(max(share, 0), 1))) }
            }.frame(height: 5)
        }.padding(.vertical, 5).accessibilityElement(children: .combine)
    }
}

struct FactRow: View {
    let name: String, value: String
    var body: some View {
        HStack { Text(name); Spacer(); Text(value).monospacedDigit().foregroundStyle(.secondary) }.padding(.vertical, 4).accessibilityElement(children: .combine)
    }
}

/// Core cannot answer, has nothing yet, or failed: one plain message for the screens of this family.
struct InsightMessage: View {
    let phase: InsightPhase
    let unsupportedTitle: String
    let unsupportedMessage: String
    let retry: () -> Void
    var body: some View {
        switch phase {
        case .unsupported:
            EmptyState(title: unsupportedTitle, symbol: "arrow.triangle.2.circlepath", message: unsupportedMessage)
        case .failed(let message):
            ContentUnavailableView {
                Label("Could not load", systemImage: "exclamationmark.triangle")
            } description: { Text(message) } actions: { Button("Try again", action: retry) }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        default:
            VStack(spacing: 10) { ProgressView().controlSize(.small); Text("Loading").foregroundStyle(.secondary) }.frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

/// A table with more columns than a narrow window can show leaves out its least needed one, instead of scrolling sideways
/// and cutting the last column off. What is left out is also in the details beside it.
enum TableRoom {
    /// Points a table needs for all its columns at their usual width.
    static let wideEnough: CGFloat = 740
    static func isNarrow(_ width: CGFloat) -> Bool { width < wideEnough }
}
