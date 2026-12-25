import SwiftUI

// One of several that can be chosen. The chosen one is filled and has a mark: a tint alone is not seen.

struct ChoiceButtonStyle: ButtonStyle {
    let chosen: Bool

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.callout.weight(chosen ? .semibold : .regular))
            .lineLimit(1)
            .foregroundStyle(chosen ? Color.white : Color.primary)
            .padding(.horizontal, 10).padding(.vertical, 4)
            .background(RoundedRectangle(cornerRadius: 6).fill(chosen ? Color.accentColor : Color.primary.opacity(0.08)))
            .opacity(configuration.isPressed ? 0.7 : 1)
            .contentShape(Rectangle())
    }
}

/// A filter that is on or off.
struct ChoiceToggleStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        Button { configuration.isOn.toggle() } label: {
            HStack(spacing: 4) {
                if configuration.isOn { Image(systemName: "checkmark").font(.caption2.weight(.bold)) }
                configuration.label
            }
        }
        .buttonStyle(ChoiceButtonStyle(chosen: configuration.isOn))
        .accessibilityAddTraits(configuration.isOn ? .isSelected : [])
        .accessibilityValue(configuration.isOn ? "on" : "off")
    }
}
