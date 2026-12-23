import Foundation
import Observation

public enum MarkdownCallout: String, Sendable, Equatable, CaseIterable { case info, note, warning, success, error }

public struct MarkdownBlock: Sendable, Equatable, Identifiable {
    public enum Kind: Sendable, Equatable {
        case paragraph(AttributedString)
        case heading(Int, AttributedString)
        case code(language: String?, text: String)
        case quote(MarkdownCallout?, [MarkdownBlock])
        case list([MarkdownListItem])
        case table(MarkdownTable)
        case rule
    }
    public var id: Int
    public var rightToLeft: Bool
    public var kind: Kind { didSet { (weight, length) = Self.measure(kind) } }
    /// About what it costs to draw it, see `partWeight`. Kept: counting it again for each drawing of a text
    /// of a megabyte takes seconds.
    public private(set) var weight: Int
    /// The characters of its own words.
    private(set) var length: Int

    public init(id: Int, rightToLeft: Bool, kind: Kind) {
        self.id = id
        self.rightToLeft = rightToLeft
        self.kind = kind
        (weight, length) = Self.measure(kind)
    }
}

public struct MarkdownListItem: Sendable, Equatable, Identifiable {
    public enum Marker: Sendable, Equatable { case bullet, number(Int), task(done: Bool) }
    public var id: Int
    public var marker: Marker
    public var rightToLeft: Bool
    public var blocks: [MarkdownBlock]
}

public struct MarkdownTable: Sendable, Equatable {
    /// Every row is filled up to the width of the table: thousands of columns would make millions of cells.
    public static let maxColumns = 64
    public enum Alignment: Sendable, Equatable { case leading, center, trailing }
    public var alignments: [Alignment]
    public var header: [AttributedString]
    public var rows: [[AttributedString]]
    /// The longest word of each column, of all rows, so that columns do not move when more rows are shown.
    public var longestWords: [Int]
    /// Columns after `maxColumns`, which are not kept.
    public var hiddenColumns: Int
}

/// What a part of a block leaves out, for the words under it.
public struct MarkdownHidden: Sendable, Equatable {
    public var items = 0
    public var rows = 0
    public var characters = 0
    public var isEmpty: Bool { items == 0 && rows == 0 && characters == 0 }
    public var summary: String {
        [(items, "list item"), (rows, "table row"), (characters, "character")]
            .filter { $0.0 > 0 }.map { "\($0.0.formatted()) more \($0.1)\($0.0 == 1 ? "" : "s")" }
            .joined(separator: ", ") + " not shown"
    }
}

/// A block can be as long as the whole text. Its weight is about what it costs to draw it: a table cell is 1,
/// a list item 3, and words are 1 for each 100 characters, 4 lines or 5 changes of style.
extension MarkdownBlock {
    /// Drawn at once. More takes long enough to be felt.
    public static let partWeight = 500

    private static func measure(_ kind: Kind) -> (weight: Int, length: Int) {
        switch kind {
        case .paragraph(let t), .heading(_, let t): measure(words: t.characters, styles: t.runs.count - 1)
        case .code(_, let code): measure(words: code, styles: 0)
        case .quote(_, let inner): (inner.reduce(1) { $0 + $1.weight }, 0)
        case .list(let items): (items.reduce(0) { $0 + $1.blocks.reduce(3) { $0 + $1.weight } }, 0)
        case .table(let table): ((table.rows.count + 1) * max(table.header.count, 1), 0)
        case .rule: (1, 0)
        }
    }

    private static func measure<C: Collection>(words: C, styles: Int) -> (weight: Int, length: Int) where C.Element == Character {
        var count = 0, lines = 0
        for character in words {
            count += 1
            if character.isNewline { lines += 1 }
        }
        return (1 + count / 100 + lines / 4 + max(styles, 0) / 5, count)
    }

    /// The start of the block, up to about this weight, and what is left out. At least its start is always there.
    public func cut(to budget: Int) -> (block: MarkdownBlock, hidden: MarkdownHidden) {
        var left = max(budget, 1)
        var hidden = MarkdownHidden()
        return (taken(&left, &hidden), hidden)
    }

    private func taken(_ left: inout Int, _ hidden: inout MarkdownHidden) -> MarkdownBlock {
        var part = self
        switch kind {
        case .paragraph(let t):
            part.kind = .paragraph(AttributedString(t[t.startIndex..<end(of: t.characters, &left, &hidden)]))
        case .heading(let level, let t):
            part.kind = .heading(level, AttributedString(t[t.startIndex..<end(of: t.characters, &left, &hidden)]))
        case .code(let language, let code):
            part.kind = .code(language: language, text: String(code[..<end(of: code, &left, &hidden)]))
        case .quote(let callout, let inner):
            left -= 1
            part.kind = .quote(callout, Self.taken(inner, &left, &hidden))
        case .list(let items):
            var kept: [MarkdownListItem] = []
            for (index, item) in items.enumerated() {
                if left <= 0 && !kept.isEmpty {
                    Self.hide(items[index...], &hidden)
                    break
                }
                var item = item
                left -= 3
                item.blocks = Self.taken(item.blocks, &left, &hidden)
                kept.append(item)
            }
            part.kind = .list(kept)
        case .table(var table):
            let columns = max(table.header.count, 1)
            let count = min(table.rows.count, max(left / columns - 1, 1))
            hidden.rows += table.rows.count - count
            table.rows = Array(table.rows.prefix(count))
            left -= (count + 1) * columns
            part.kind = .table(table)
        case .rule:
            left -= 1
        }
        return part
    }

    private static func taken(_ blocks: [MarkdownBlock], _ left: inout Int, _ hidden: inout MarkdownHidden) -> [MarkdownBlock] {
        var kept: [MarkdownBlock] = []
        for block in blocks {
            if left <= 0 && !kept.isEmpty { block.hide(&hidden) }
            else { kept.append(block.taken(&left, &hidden)) }
        }
        return kept
    }

    /// Where the words are cut: the share of them that there is room for, at a line or a space when one is near.
    private func end<C: BidirectionalCollection>(of text: C, _ left: inout Int, _ hidden: inout MarkdownHidden) -> C.Index where C.Element == Character {
        guard weight > left else {
            left -= weight
            return text.endIndex
        }
        var count = max(length * max(left, 1) / weight, 1)
        var index = text.index(text.startIndex, offsetBy: count)
        var near = index
        for back in 0..<min(count / 2, 200) {
            text.formIndex(before: &near)
            if text[near].isWhitespace {
                index = text.index(after: near)
                count -= back
                break
            }
        }
        hidden.characters += length - count
        left = 0
        return index
    }

    private func hide(_ hidden: inout MarkdownHidden) {
        switch kind {
        case .paragraph, .heading, .code: hidden.characters += length
        case .quote(_, let inner): inner.forEach { $0.hide(&hidden) }
        case .list(let items): Self.hide(items[...], &hidden)
        case .table(let table): hidden.rows += table.rows.count
        case .rule: break
        }
    }

    /// The words of an item that is not shown are not counted again: the item is.
    private static func hide(_ items: ArraySlice<MarkdownListItem>, _ hidden: inout MarkdownHidden) {
        hidden.items += items.count
        for block in items.lazy.flatMap(\.blocks) {
            switch block.kind {
            case .list, .quote, .table: block.hide(&hidden)
            default: break
            }
        }
    }
}

public struct MarkdownDocument: Sendable, Equatable {
    /// Quotes and lists inside each other. Deeper ones stay as text in the last one: whatever walks the tree
    /// calls itself for each level, and a line of 30,000 `>` overflowed the stack.
    public static let maxNesting = 20

    public let blocks: [MarkdownBlock]
    /// Of all blocks, to know whether to draw them as they are scrolled to.
    public let weight: Int

    init(blocks: [MarkdownBlock]) {
        self.blocks = blocks
        weight = blocks.reduce(0) { $0 + $1.weight }
    }

    public static func parse(_ text: String, keepsLineBreaks: Bool = true, allowLinks: Bool = true) -> MarkdownDocument {
        var builder = MarkdownBuilder(keepsLineBreaks: keepsLineBreaks, allowLinks: allowLinks)
        var blocks: [MarkdownBlock] = []
        var rest = text.replacingOccurrences(of: "\r\n", with: "\n")
        if let front = frontMatter(of: rest) {
            blocks.append(builder.block(.code(language: "yaml", text: front.matter), rightToLeft: false))
            rest = front.rest
        }
        return MarkdownDocument(blocks: blocks + builder.parse(rest))
    }

    /// The `---` lines at the top of a skill or rule file: read as Markdown they become a huge heading.
    private static func frontMatter(of text: String) -> (matter: String, rest: String)? {
        guard text.hasPrefix("---\n"), let end = text.range(of: "\n---\n", range: text.index(text.startIndex, offsetBy: 3)..<text.endIndex),
              end.lowerBound > text.index(text.startIndex, offsetBy: 3) else { return nil }
        let matter = String(text[text.index(text.startIndex, offsetBy: 4)..<end.lowerBound])
        let first = matter.prefix { $0 != "\n" }
        guard let colon = first.firstIndex(of: ":"), colon != first.startIndex,
              first[..<colon].allSatisfy({ $0.isLetter || $0 == "_" || $0 == "-" }) else { return nil }
        return (matter, String(text[end.upperBound...]))
    }

    /// One line of words for a list row: no Markdown signs, and no heading when there is other text.
    public static func preview(_ text: String) -> String {
        // The start is enough for one line.
        let blocks = parse(String(text.prefix(800)), allowLinks: false).blocks
        // Plain loops: `first` of a lazy map makes its element twice, which doubles for every level of nesting.
        func firstWords(_ blocks: [MarkdownBlock], headings: Bool) -> String? {
            for block in blocks {
                if let found = words(block, headings: headings) { return found }
            }
            return nil
        }
        func words(_ block: MarkdownBlock, headings: Bool) -> String? {
            let found: String?
            switch block.kind {
            case .paragraph(let t): found = String(t.characters)
            case .heading(_, let t): found = headings ? String(t.characters) : nil
            case .code(_, let code): found = code
            case .quote(_, let inner): found = firstWords(inner, headings: headings)
            case .list(let items): found = firstWords(items.flatMap(\.blocks), headings: headings)
            case .table(let table): found = table.header.map { String($0.characters) }.joined(separator: " ")
            case .rule: found = nil
            }
            let line = found?.split(whereSeparator: \.isNewline).joined(separator: " ").trimmingCharacters(in: .whitespaces)
            return line?.isEmpty == false ? line : nil
        }
        return firstWords(blocks, headings: false) ?? firstWords(blocks, headings: true) ?? ""
    }

    /// By the first letter that has a direction, as `dir="auto"` does.
    public static func isRightToLeft(_ text: String) -> Bool {
        for scalar in text.unicodeScalars {
            switch scalar.value {
            case 0x0590...0x08FF, 0xFB1D...0xFDFF, 0xFE70...0xFEFF:
                if scalar.properties.isAlphabetic { return true }
            default:
                if scalar.properties.isAlphabetic { return false }
            }
        }
        return false
    }
}

/// Turns what Foundation reads (runs, each with the blocks it is in) back into a tree of blocks.
private struct MarkdownBuilder {
    let keepsLineBreaks: Bool
    let allowLinks: Bool
    private var lastID = 0

    init(keepsLineBreaks: Bool, allowLinks: Bool) { self.keepsLineBreaks = keepsLineBreaks; self.allowLinks = allowLinks }

    private final class Node {
        let identity: Int
        let kind: PresentationIntent.Kind
        var children: [Node] = []
        var text = AttributedString()
        init(_ identity: Int, _ kind: PresentationIntent.Kind) { self.identity = identity; self.kind = kind }
    }

    private mutating func nextID() -> Int { lastID += 1; return lastID }

    mutating func block(_ kind: MarkdownBlock.Kind, rightToLeft: Bool) -> MarkdownBlock {
        MarkdownBlock(id: nextID(), rightToLeft: rightToLeft, kind: kind)
    }

    mutating func parse(_ text: String) -> [MarkdownBlock] {
        if text.isEmpty { return [] }
        let options = AttributedString.MarkdownParsingOptions(allowsExtendedAttributes: false, interpretedSyntax: .full,
                                                             failurePolicy: .returnPartiallyParsedIfPossible)
        guard let parsed = try? AttributedString(markdown: text, options: options) else {
            return [block(.paragraph(AttributedString(text)), rightToLeft: MarkdownDocument.isRightToLeft(text))]
        }
        let root = Node(0, .paragraph)
        var loose = 0
        for run in parsed.runs {
            var parent = root
            if let intent = run.presentationIntent {
                var depth = 0
                for component in intent.components.reversed() {
                    switch component.kind {
                    case .blockQuote, .unorderedList, .orderedList: depth += 1
                    default: break
                    }
                    if depth > MarkdownDocument.maxNesting, let inner = intent.components.first {
                        // What is deeper stays where the last level is, as a paragraph of its own.
                        if parent.children.last?.identity != inner.identity { parent.children.append(Node(inner.identity, .paragraph)) }
                        parent = parent.children[parent.children.count - 1]
                        break
                    }
                    if parent.children.last?.identity != component.identity { parent.children.append(Node(component.identity, component.kind)) }
                    parent = parent.children[parent.children.count - 1]
                }
            } else {
                // A block of HTML has no place of its own.
                loose -= 1
                parent.children.append(Node(loose, .paragraph))
                parent = parent.children[parent.children.count - 1]
            }
            if let piece = piece(AttributedString(parsed[run.range])) { parent.text.append(piece) }
        }
        return blocks(root.children)
    }

    /// One run, ready to be shown: line breaks, pictures, HTML and links.
    private func piece(_ source: AttributedString) -> AttributedString? {
        guard let run = source.runs.first else { return nil }
        var text = source
        text.presentationIntent = nil
        let inline = run.inlinePresentationIntent ?? []
        if inline.contains(.softBreak) { return AttributedString(keepsLineBreaks ? "\n" : " ") }
        if inline.contains(.inlineHTML) || inline.contains(.blockHTML) {
            let raw = String(source.characters).trimmingCharacters(in: .newlines)
            if raw.lowercased().hasPrefix("<br") { return AttributedString("\n") }
            let shown = Self.withoutComments(raw)
            return shown.isEmpty ? nil : AttributedString(shown)
        }
        var link = run.link
        if let picture = run.imageURL {
            if String(text.characters) == "\u{FFFC}" { text = AttributedString("picture", attributes: run.attributes); text.presentationIntent = nil }
            text.imageURL = nil
            link = link ?? picture
        }
        // Text from outside: only links that pass the same check as every other link stay.
        text.link = allowLinks ? link.flatMap { ExternalLinks.safeURL($0.absoluteString) } : nil
        return text
    }

    /// A plain search: a regular expression tries every `<!--` to the end of the text, and takes half a minute
    /// for 140 KB of them.
    private static func withoutComments(_ text: String) -> String {
        var shown = ""
        var rest = text[...]
        while let open = rest.range(of: "<!--", options: .literal),
              let close = rest[open.upperBound...].range(of: "-->", options: .literal) {
            shown += rest[..<open.lowerBound]
            rest = rest[close.upperBound...]
        }
        return shown + rest
    }

    private func direction(_ blocks: [MarkdownBlock]) -> Bool {
        blocks.first?.rightToLeft ?? false
    }

    private mutating func blocks(_ nodes: [Node]) -> [MarkdownBlock] {
        nodes.compactMap { node -> MarkdownBlock? in
            switch node.kind {
            case .paragraph:
                if node.text.characters.isEmpty { return nil }
                return block(.paragraph(node.text), rightToLeft: MarkdownDocument.isRightToLeft(String(node.text.characters)))
            case .header(let level):
                return block(.heading(level, node.text), rightToLeft: MarkdownDocument.isRightToLeft(String(node.text.characters)))
            case .codeBlock(let language):
                var code = String(node.text.characters)
                if code.hasSuffix("\n") { code.removeLast() }
                return block(.code(language: language, text: code), rightToLeft: false)
            case .thematicBreak:
                return block(.rule, rightToLeft: false)
            case .blockQuote:
                var inner = blocks(node.children)
                let callout = callout(&inner)
                return block(.quote(callout, inner), rightToLeft: direction(inner))
            case .unorderedList, .orderedList:
                let ordered = if case .orderedList = node.kind { true } else { false }
                let items = node.children.map { item(of: $0, ordered: ordered) }
                return block(.list(items), rightToLeft: items.first?.rightToLeft ?? false)
            case .table(let columns):
                let table = table(node, columns: columns)
                let words = (table.header + (table.rows.first ?? [])).map { String($0.characters) }.joined(separator: " ")
                return block(.table(table), rightToLeft: MarkdownDocument.isRightToLeft(words))
            default:
                return nil
            }
        }
    }

    private mutating func item(of node: Node, ordered: Bool) -> MarkdownListItem {
        var content = blocks(node.children)
        var marker = MarkdownListItem.Marker.bullet
        if ordered, case .listItem(let ordinal) = node.kind { marker = .number(ordinal) }
        if let first = content.first, case .paragraph(var text) = first.kind {
            let start = String(text.characters.prefix(4))
            let ticked = start.hasPrefix("[x]") || start.hasPrefix("[X]")
            if ticked || start.hasPrefix("[ ]"), start.count == 3 || start.hasSuffix(" ") || start.hasSuffix("\n") {
                marker = .task(done: ticked)
                text.removeSubrange(text.startIndex..<text.index(text.startIndex, offsetByCharacters: start.count))
                content[0] = MarkdownBlock(id: first.id, rightToLeft: MarkdownDocument.isRightToLeft(String(text.characters)), kind: .paragraph(text))
            }
        }
        return MarkdownListItem(id: nextID(), marker: marker, rightToLeft: direction(content), blocks: content)
    }

    /// Jira's panels arrive as a quote that starts with their name in bold.
    private func callout(_ blocks: inout [MarkdownBlock]) -> MarkdownCallout? {
        guard let first = blocks.first, case .paragraph(var text) = first.kind, let run = text.runs.first,
              run.inlinePresentationIntent?.contains(.stronglyEmphasized) == true else { return nil }
        let word = String(text[run.range].characters).trimmingCharacters(in: CharacterSet(charactersIn: ": ")).lowercased()
        guard let callout = MarkdownCallout(rawValue: word) else { return nil }
        text.removeSubrange(run.range)
        let words = text.characters.firstIndex { !($0.isWhitespace || $0 == ":") } ?? text.endIndex
        text.removeSubrange(text.startIndex..<words)
        if text.characters.isEmpty { blocks.removeFirst() }
        else { blocks[0] = MarkdownBlock(id: first.id, rightToLeft: MarkdownDocument.isRightToLeft(String(text.characters)), kind: .paragraph(text)) }
        return callout
    }

    private func table(_ node: Node, columns: [PresentationIntent.TableColumn]) -> MarkdownTable {
        let count = min(columns.count, MarkdownTable.maxColumns)
        let empty = [AttributedString](repeating: AttributedString(), count: count)
        var longest = [Int](repeating: 0, count: count)
        var header = empty
        var rows: [[AttributedString]] = []
        for row in node.children {
            var cells = empty
            for cell in row.children {
                if case .tableCell(let column) = cell.kind, column < cells.count {
                    cells[column] = cell.text
                    longest[column] = max(longest[column], cell.text.characters.split(whereSeparator: \.isWhitespace).map(\.count).max() ?? 0)
                }
            }
            if case .tableRow(let index) = row.kind {
                // A row with no words at all is not reported; its place is.
                while rows.count < index - 1 { rows.append(empty) }
                rows.append(cells)
            } else {
                header = cells
            }
        }
        let alignments = columns.prefix(count).map { column -> MarkdownTable.Alignment in
            switch column.alignment {
            case .center: .center
            case .right: .trailing
            default: .leading
            }
        }
        return MarkdownTable(alignments: alignments, header: header, rows: rows, longestWords: longest, hiddenColumns: columns.count - count)
    }
}

/// A text and how to read it.
public struct MarkdownSource: Hashable, Sendable {
    public var text: String
    public var keepsLineBreaks: Bool
    public var allowLinks: Bool

    public init(_ text: String, keepsLineBreaks: Bool = true, allowLinks: Bool = true) {
        self.text = text
        self.keepsLineBreaks = keepsLineBreaks
        self.allowLinks = allowLinks
    }

    /// Reading it can take longer than the screen may stand still.
    public var isLong: Bool { text.utf8.count > 16_000 }

    /// The same text, edited.
    fileprivate func isVersion(of other: MarkdownSource) -> Bool {
        keepsLineBreaks == other.keepsLineBreaks && allowLinks == other.allowLinks && text.utf8.prefix(200).elementsEqual(other.text.utf8.prefix(200))
    }

    fileprivate func parse() -> MarkdownDocument {
        MarkdownDocument.parse(text, keepsLineBreaks: keepsLineBreaks, allowLinks: allowLinks)
    }
}

/// What was parsed, so that a long ticket is not read again each time the screen is drawn.
@MainActor
public final class MarkdownCache {
    public static let shared = MarkdownCache()
    private var documents: [MarkdownSource: MarkdownDocument] = [:]
    private var bytes = 0
    public private(set) var parseCount = 0
    public init() {}

    public func known(_ source: MarkdownSource) -> MarkdownDocument? { documents[source] }

    public func document(_ text: String, keepsLineBreaks: Bool = true, allowLinks: Bool = true) -> MarkdownDocument {
        document(MarkdownSource(text, keepsLineBreaks: keepsLineBreaks, allowLinks: allowLinks))
    }

    public func document(_ source: MarkdownSource) -> MarkdownDocument {
        known(source) ?? keep(source.parse(), of: source)
    }

    /// Like `document`, but the text is read away from the main thread.
    public func read(_ source: MarkdownSource) async -> MarkdownDocument {
        if let known = known(source) { return known }
        let document = await Task.detached(priority: .userInitiated) { source.parse() }.value
        return keep(document, of: source)
    }

    private func keep(_ document: MarkdownDocument, of source: MarkdownSource) -> MarkdownDocument {
        parseCount += 1
        // Forgetting everything now and then is enough: what is on screen is parsed again once.
        if bytes > 2_000_000 { documents = [:]; bytes = 0 }
        documents[source] = document
        bytes += source.text.utf8.count
        return document
    }
}

/// What one view shows: a short text at once, a long one when it has been read.
@MainActor @Observable
public final class MarkdownLoader {
    private struct Result { var source: MarkdownSource; var document: MarkdownDocument }
    @ObservationIgnored public let cache: MarkdownCache
    @ObservationIgnored private(set) var wanted: MarkdownSource?
    private var result: Result?
    var readSource: MarkdownSource? { result?.source }

    public init(cache: MarkdownCache = .shared) { self.cache = cache }

    /// Nil while a long text is being read for the first time.
    public func document(for source: MarkdownSource) -> MarkdownDocument? {
        if let known = cache.known(source) { return known }
        if let result, result.source == source { return result.document }
        if !source.isLong { return cache.document(source) }
        // The older version of an edited text stays until the new one is read, and so does the place in it.
        if let result, result.source.isVersion(of: source) { return result.document }
        return nil
    }

    public func load(_ source: MarkdownSource) async {
        wanted = source
        guard source.isLong else { return }
        let document = await cache.read(source)
        // The text may have changed while this one was read.
        guard wanted == source else { return }
        result = Result(source: source, document: document)
    }
}
