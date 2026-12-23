import SwiftUI
import SwitchyardKit

/// The colours of what a source says about an item. Each ink reads on its own light or dark fill (4.5:1).
extension ItemTone {
    var ink: Color {
        switch self {
        case .info: Brand.dynamic(light: 0x0B57B0, dark: 0x8FBBFF)
        case .good: Brand.dynamic(light: 0x1A6B34, dark: 0x6FD391)
        case .bad: Brand.dynamic(light: 0xAF241D, dark: 0xFF928B)
        case .attention: Brand.dynamic(light: 0x8F4300, dark: 0xFFA14D)
        case .neutral: Brand.dynamic(light: 0x47474C, dark: 0xC3C3C8)
        }
    }
    var fill: Color {
        switch self {
        case .info: Brand.dynamic(light: 0xE3EEFC, dark: 0x1B2D47)
        case .good: Brand.dynamic(light: 0xE0F2E4, dark: 0x18331F)
        case .bad: Brand.dynamic(light: 0xFCE6E4, dark: 0x45201E)
        case .attention: Brand.dynamic(light: 0xFDEBD7, dark: 0x40290F)
        case .neutral: Color.primary.opacity(0.08)
        }
    }
}

struct ToneChip: View {
    let chip: ItemChip
    var body: some View {
        Text(chip.text)
            .font(.system(size: 11, weight: .semibold))
            .lineLimit(1)
            .foregroundStyle(chip.tone.ink)
            .padding(.horizontal, 7).padding(.vertical, 2.5)
            .background(RoundedRectangle(cornerRadius: 5).fill(chip.tone.fill))
    }
}

/// Puts its parts next to each other and goes on to the next line when one does not fit.
struct WrapLayout: Layout {
    var spacing: CGFloat = 6

    private func lines(_ subviews: Subviews, width: CGFloat) -> [(index: Int, origin: CGPoint, size: CGSize)] {
        var x: CGFloat = 0, y: CGFloat = 0, line: CGFloat = 0
        return subviews.enumerated().map { index, view in
            var size = view.sizeThatFits(.unspecified)
            if size.width > width { size = view.sizeThatFits(ProposedViewSize(width: width, height: nil)) }
            if x > 0, x + size.width > width { x = 0; y += line + spacing; line = 0 }
            let origin = CGPoint(x: x, y: y)
            x += size.width + spacing
            line = max(line, size.height)
            return (index, origin, size)
        }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let placed = lines(subviews, width: proposal.width ?? .infinity)
        return CGSize(width: placed.map { $0.origin.x + $0.size.width }.max() ?? 0, height: placed.map { $0.origin.y + $0.size.height }.max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for part in lines(subviews, width: bounds.width) {
            subviews[part.index].place(at: CGPoint(x: bounds.minX + part.origin.x, y: bounds.minY + part.origin.y), proposal: ProposedViewSize(part.size))
        }
    }
}

extension View {
    /// Aligns a text from outside by its own direction.
    func followingDirection(of text: String) -> some View {
        frame(maxWidth: .infinity, alignment: .leading)
            .environment(\.layoutDirection, MarkdownDocument.isRightToLeft(text) ? .rightToLeft : .leftToRight)
    }
}
