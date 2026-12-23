import AppKit
import SwiftUI
import SwitchyardKit

extension ProjectColor {
    var color: Color {
        switch self {
        case .blue: Brand.dynamic(light: 0x2563EB, dark: 0x60A5FA)
        case .purple: Brand.dynamic(light: 0x7C3AED, dark: 0xA78BFA)
        case .pink: Brand.dynamic(light: 0xDB2777, dark: 0xF472B6)
        case .yellow: Brand.dynamic(light: 0xCA9A04, dark: 0xFACC15)
        case .green: Brand.dynamic(light: 0x15803D, dark: 0x4ADE80)
        case .brown: Brand.dynamic(light: 0x7C5A3C, dark: 0xB08968)
        case .indigo: Brand.dynamic(light: 0x3730A3, dark: 0x6366F1)
        case .grey: Brand.dynamic(light: 0x6B7280, dark: 0x9CA3AF)
        }
    }
    var title: String { rawValue.capitalized }

    /// Menus draw a symbol in their own colour, so the swatch is a picture.
    var swatch: NSImage {
        let fill = NSColor(color)
        let image = NSImage(size: NSSize(width: 12, height: 12), flipped: false) { rect in
            fill.setFill()
            NSBezierPath(roundedRect: rect.insetBy(dx: 1, dy: 1), xRadius: 3, yRadius: 3).fill()
            return true
        }
        image.isTemplate = false
        return image
    }
}

/// The colours of one project, with the one it has marked.
struct ProjectColorMenu: View {
    @Environment(AppStore.self) private var store
    let path: String
    var body: some View {
        Picker("Colour", selection: Binding(get: { store.projectColors[path] }, set: { color in Task { await store.setColor(color, project: path) } })) {
            Text("None").tag(ProjectColor?.none)
            ForEach(ProjectColor.allCases) { color in
                Label { Text(color.title) } icon: { Image(nsImage: color.swatch) }.tag(ProjectColor?.some(color))
            }
        }
        .pickerStyle(.inline)
    }
}

/// The thin bar of a project's colour at the left of what belongs to it.
private struct ProjectBar: ViewModifier {
    @Environment(AppStore.self) private var store
    let path: String
    let inset: CGFloat
    func body(content: Content) -> some View {
        content.overlay(alignment: .leading) {
            if let color = store.projectColors[path] {
                RoundedRectangle(cornerRadius: 1.5).fill(color.color).frame(width: 3).padding(.vertical, 2).offset(x: inset)
                    .accessibilityHidden(true)
            }
        }
    }
}

extension View {
    /// `inset`: where the bar stands, from the leading edge.
    func projectBar(_ session: Session, inset: CGFloat = 0) -> some View { modifier(ProjectBar(path: session.projectPath, inset: inset)) }
}

/// "Group agents by", in the sidebar and in the View menu.
struct GroupingPicker: View {
    let store: AppStore
    var body: some View {
        Picker("Group agents by", selection: Binding(get: { store.agentGrouping }, set: { store.agentGrouping = $0 })) {
            ForEach(AgentGrouping.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.inline)
    }
}
