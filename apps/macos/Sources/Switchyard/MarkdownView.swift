import SwiftUI
import SwitchyardKit

/// Markdown from tickets, messages, briefs, rule files and release notes, drawn block by block.
/// Wide tables and code scroll sideways by themselves; each paragraph is aligned by its own direction.
struct MarkdownView: View {
    let text: String
    /// Off for text that came from outside (release notes): links are shown as plain text.
    var allowLinks = true
    /// Off for files wrapped by hand, where a line break only continues the sentence.
    var keepsLineBreaks = true
    @State private var loader = MarkdownLoader()

    var body: some View {
        let source = MarkdownSource(text, keepsLineBreaks: keepsLineBreaks, allowLinks: allowLinks)
        VStack(alignment: .leading, spacing: 0) {
            if let document = loader.document(for: source) {
                MarkdownBlocks(blocks: document.blocks, spacing: 10, top: true,
                               lazy: document.blocks.count > 80 || document.weight > 2 * MarkdownBlock.partWeight)
            } else {
                HStack(spacing: 7) {
                    ProgressView().controlSize(.small)
                    Text("Formatting a long text…").foregroundStyle(.secondary)
                }
            }
        }
        .textSelection(.enabled)
        .frame(maxWidth: .infinity, alignment: .leading)
        .task(id: source) { await loader.load(source) }
    }
}

private struct MarkdownBlocks: View {
    let blocks: [MarkdownBlock]
    let spacing: CGFloat
    /// Not inside another block: a very long one is shown in parts here.
    var top = false
    var lazy = false

    var body: some View {
        // Drawing every block of a very long ticket at once takes seconds: those are made as they are scrolled to.
        if lazy {
            LazyVStack(alignment: .leading, spacing: spacing) { rows }
        } else {
            VStack(alignment: .leading, spacing: spacing) { rows }
        }
    }

    private var rows: some View {
        ForEach(blocks) { block in
            Group {
                if top { MarkdownInParts(block: block, first: block.id == blocks.first?.id) }
                else { MarkdownBlockView(block: block, first: block.id == blocks.first?.id) }
            }
                // Inside the direction, so that "leading" is the side the paragraph starts on.
                .frame(maxWidth: .infinity, alignment: .leading)
                .environment(\.layoutDirection, block.rightToLeft ? .rightToLeft : .leftToRight)
        }
    }
}

/// A list, table or text too long to draw at once: its start, and a button for the next part.
private struct MarkdownInParts: View {
    let block: MarkdownBlock
    let first: Bool
    @State private var parts = 1

    var body: some View {
        if block.weight <= MarkdownBlock.partWeight {
            MarkdownBlockView(block: block, first: first)
        } else {
            let part = block.cut(to: parts * MarkdownBlock.partWeight)
            VStack(alignment: .leading, spacing: 8) {
                MarkdownBlockView(block: part.block, first: first)
                if !part.hidden.isEmpty {
                    HStack(spacing: 8) {
                        Button("Show more") { parts += 1 }
                        Text(part.hidden.summary).font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
        }
    }
}

private struct MarkdownBlockView: View {
    let block: MarkdownBlock
    let first: Bool

    var body: some View {
        switch block.kind {
        case .paragraph(let text):
            // A checklist item with no words: still a line high, or its box is drawn over what follows.
            Text(text.characters.isEmpty ? " " : styled(text)).lineSpacing(2.5).fixedSize(horizontal: false, vertical: true)
        case .heading(let level, let text):
            Text(styled(text))
                .font(level == 1 ? .system(size: 18, weight: .bold) : level == 2 ? .system(size: 15.5, weight: .semibold) : level == 3 ? .system(size: 13.5, weight: .semibold) : .system(size: 12, weight: .semibold))
                .foregroundStyle(level >= 4 ? .secondary : .primary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, first ? 0 : level <= 2 ? 8 : 4)
                .accessibilityAddTraits(.isHeader)
        case .code(let language, let code):
            MarkdownCode(language: language, code: code)
        case .quote(let callout, let inner):
            MarkdownQuote(callout: callout, blocks: inner)
        case .list(let items):
            MarkdownList(items: items)
        case .table(let table):
            MarkdownTableView(table: table)
        case .rule:
            Divider().padding(.vertical, 4)
        }
    }
}

/// Inline code gets the monospaced face and a quiet ground; bold, italic, strike and links come with the text.
private func styled(_ text: AttributedString) -> AttributedString {
    var result = text
    for run in text.runs where run.inlinePresentationIntent?.contains(.code) == true {
        result[run.range].font = .system(size: 12, design: .monospaced)
        result[run.range].backgroundColor = Color.primary.opacity(0.07)
    }
    return result
}

private struct MarkdownList: View {
    let items: [MarkdownListItem]

    /// Wide enough for the longest number of this list.
    private var markerWidth: CGFloat {
        let digits = items.reduce(0) { most, item in
            if case .number(let n) = item.marker { return max(most, String(n).count) }
            return most
        }
        return digits == 0 ? 14 : CGFloat(digits) * 8 + 6
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            ForEach(items) { item in
                // The marker is laid over the room left for it, not beside the text in an HStack: on macOS 26 such
                // rows inside each other take three times as long with every list, seconds at ten.
                MarkdownBlocks(blocks: item.blocks, spacing: 5)
                    .padding(.leading, markerWidth + 7)
                    .overlay(alignment: Alignment(horizontal: .leading, vertical: .firstTextBaseline)) {
                        marker(item.marker).frame(width: markerWidth, alignment: .trailing)
                    }
                    .environment(\.layoutDirection, item.rightToLeft ? .rightToLeft : .leftToRight)
            }
        }
        .padding(.leading, 2)
    }

    @ViewBuilder private func marker(_ marker: MarkdownListItem.Marker) -> some View {
        switch marker {
        case .bullet: Text("•").foregroundStyle(.secondary)
        case .number(let n): Text("\(n).").monospacedDigit().foregroundStyle(.secondary)
        case .task(let done):
            Image(systemName: done ? "checkmark.square.fill" : "square")
                .foregroundStyle(done ? ItemTone.good.ink : Color.secondary)
                .accessibilityLabel(done ? "Done" : "Not done")
        }
    }
}

private struct MarkdownQuote: View {
    let callout: MarkdownCallout?
    let blocks: [MarkdownBlock]

    var body: some View {
        if let callout {
            // The symbol beside it in an overlay, as in a list: callouts inside each other took seconds at six.
            VStack(alignment: .leading, spacing: 4) {
                Text(callout.rawValue.capitalized).fontWeight(.semibold).foregroundStyle(callout.tone.ink)
                MarkdownBlocks(blocks: blocks, spacing: 6)
            }
            .padding(.leading, 25)
            .overlay(alignment: .topLeading) {
                Image(systemName: callout.symbol).foregroundStyle(callout.tone.ink).frame(width: 16).padding(.top, 1)
            }
            .padding(.horizontal, 12).padding(.vertical, 10)
            .background(RoundedRectangle(cornerRadius: 8).fill(callout.tone.fill))
        } else {
            MarkdownBlocks(blocks: blocks, spacing: 6)
                .foregroundStyle(.secondary)
                .padding(.leading, 14)
                .overlay(alignment: .leading) { Capsule().fill(Color.secondary.opacity(0.35)).frame(width: 3) }
        }
    }
}

private extension MarkdownCallout {
    var tone: ItemTone {
        switch self {
        case .info, .note: .info
        case .warning: .attention
        case .success: .good
        case .error: .bad
        }
    }
    var symbol: String {
        switch self {
        case .info: "info.circle.fill"
        case .note: "note.text"
        case .warning: "exclamationmark.triangle.fill"
        case .success: "checkmark.circle.fill"
        case .error: "xmark.octagon.fill"
        }
    }
}

private struct MarkdownCode: View {
    let language: String?
    let code: String

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let language, !language.isEmpty {
                Text(language).font(.system(size: 10.5, weight: .medium, design: .monospaced)).foregroundStyle(.secondary)
                    .padding(.horizontal, 12).padding(.top, 7)
            }
            ScrollView(.horizontal) {
                Text(code).font(.system(size: 12, design: .monospaced)).lineSpacing(2)
                    .fixedSize()
                    .padding(.horizontal, 12).padding(.vertical, 9)
            }
        }
        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 8).fill(Color.primary.opacity(0.045)))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color.primary.opacity(0.08)))
    }
}

private struct MarkdownTableView: View {
    let table: MarkdownTable
    @State private var available: CGFloat = 0

    private var hasHeader: Bool { table.header.contains { !$0.characters.isEmpty } }
    private var rows: [[AttributedString]] { (hasHeader ? [table.header] : []) + table.rows }

    /// Room for the longest word of each column, so that a name is not broken in the middle.
    private var floors: [CGFloat] {
        table.longestWords.map { min(max(CGFloat($0) * 8 + 24, 64), 260) }
    }

    var body: some View {
        if table.hiddenColumns > 0 {
            VStack(alignment: .leading, spacing: 4) {
                grid
                Text("\(table.hiddenColumns.formatted()) more columns are not shown. The original has them.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        } else {
            grid
        }
    }

    private var grid: some View {
        let rows = rows
        return ScrollView(.horizontal) {
            TableLayout(floors: floors, available: available - 2) {
                ForEach(rows.indices, id: \.self) { row in
                    ForEach(table.alignments.indices, id: \.self) { column in
                        cell(rows[row][column], header: hasHeader && row == 0, last: row == rows.count - 1, alignment: table.alignments[column])
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color.primary.opacity(0.12)))
            .padding(1)
        }
        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { available = $0 }
    }

    private func cell(_ text: AttributedString, header: Bool, last: Bool, alignment: MarkdownTable.Alignment) -> some View {
        let horizontal: SwiftUI.Alignment = alignment == .center ? .top : alignment == .trailing ? .topTrailing : .topLeading
        return Text(styled(text))
            .font(header ? .system(size: 12, weight: .semibold) : .system(size: 12.5))
            .multilineTextAlignment(alignment == .center ? .center : alignment == .trailing ? .trailing : .leading)
            .padding(.horizontal, 10).padding(.vertical, 6)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: horizontal)
            .background(header ? Color.primary.opacity(0.06) : Color.clear)
            .overlay(alignment: .bottom) { if !last { Rectangle().fill(Color.primary.opacity(0.1)).frame(height: 1) } }
    }
}

/// Columns as wide as their words ask for, narrowed to the page while every word still fits; the cells come row by row.
private struct TableLayout: Layout {
    let floors: [CGFloat]
    let available: CGFloat
    private static let widest: CGFloat = 340

    /// Every cell is measured for the widths and again for the heights, and SwiftUI asks more than once.
    struct Cache { var sizes: (widths: [CGFloat], heights: [CGFloat])? }

    func makeCache(subviews: Subviews) -> Cache { Cache() }

    private func sizes(_ subviews: Subviews, _ cache: inout Cache) -> (widths: [CGFloat], heights: [CGFloat]) {
        if let known = cache.sizes { return known }
        let widths = widths(subviews)
        let sizes = (widths, heights(subviews, widths))
        cache.sizes = sizes
        return sizes
    }

    private func widths(_ subviews: Subviews) -> [CGFloat] {
        let columns = floors.count
        var ideal = [CGFloat](repeating: 0, count: columns)
        for (i, view) in subviews.enumerated() {
            ideal[i % columns] = max(ideal[i % columns], min(ceil(view.sizeThatFits(.unspecified).width), Self.widest))
        }
        let total = ideal.reduce(0, +)
        guard available > 0, total > available else { return ideal }
        let least = zip(ideal, floors).map { min($0, $1) }
        let needed = least.reduce(0, +)
        // Too many columns for the page: the table keeps comfortable columns and scrolls sideways.
        guard needed < available else { return zip(ideal, least).map { max(min($0, 220), $1) } }
        let share = (available - needed) / (total - needed)
        return zip(ideal, least).map { $1 + floor(($0 - $1) * share) }
    }

    private func heights(_ subviews: Subviews, _ widths: [CGFloat]) -> [CGFloat] {
        stride(from: 0, to: subviews.count, by: widths.count).map { start in
            widths.indices.reduce(0) { max($0, subviews[start + $1].sizeThatFits(ProposedViewSize(width: widths[$1], height: nil)).height) }
        }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize {
        guard !floors.isEmpty else { return .zero }
        let (widths, heights) = sizes(subviews, &cache)
        return CGSize(width: widths.reduce(0, +), height: heights.reduce(0, +))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) {
        guard !floors.isEmpty else { return }
        let (widths, heights) = sizes(subviews, &cache)
        var y = bounds.minY
        for (row, height) in heights.enumerated() {
            var x = bounds.minX
            for (column, width) in widths.enumerated() {
                subviews[row * widths.count + column].place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(width: width, height: height))
                x += width
            }
            y += height
        }
    }
}
