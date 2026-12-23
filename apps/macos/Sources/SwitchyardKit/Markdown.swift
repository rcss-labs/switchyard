import Foundation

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
    public var kind: Kind
}

public struct MarkdownListItem: Sendable, Equatable, Identifiable {
    public enum Marker: Sendable, Equatable { case bullet, number(Int), task(done: Bool) }
    public var id: Int
    public var marker: Marker
    public var rightToLeft: Bool
    public var blocks: [MarkdownBlock]
}

public struct MarkdownTable: Sendable, Equatable {
    public enum Alignment: Sendable, Equatable { case leading, center, trailing }
    public var alignments: [Alignment]
    public var header: [AttributedString]
    public var rows: [[AttributedString]]
}

public struct MarkdownDocument: Sendable, Equatable {
    /// Quotes and lists inside each other. Deeper ones stay as text in the last one: whatever walks the tree
    /// calls itself for each level, and a line of 30,000 `>` overflowed the stack.
    public static let maxNesting = 20

    public var blocks: [MarkdownBlock]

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
        while let c = text.characters.first, c.isWhitespace || c == ":" {
            text.removeSubrange(text.startIndex..<text.index(afterCharacter: text.startIndex))
        }
        if text.characters.isEmpty { blocks.removeFirst() }
        else { blocks[0] = MarkdownBlock(id: first.id, rightToLeft: MarkdownDocument.isRightToLeft(String(text.characters)), kind: .paragraph(text)) }
        return callout
    }

    private func table(_ node: Node, columns: [PresentationIntent.TableColumn]) -> MarkdownTable {
        let empty = [AttributedString](repeating: AttributedString(), count: columns.count)
        var header = empty
        var rows: [[AttributedString]] = []
        for row in node.children {
            var cells = empty
            for cell in row.children {
                if case .tableCell(let column) = cell.kind, column < cells.count { cells[column] = cell.text }
            }
            if case .tableRow(let index) = row.kind {
                // A row with no words at all is not reported; its place is.
                while rows.count < index - 1 { rows.append(empty) }
                rows.append(cells)
            } else {
                header = cells
            }
        }
        let alignments = columns.map { column -> MarkdownTable.Alignment in
            switch column.alignment {
            case .center: .center
            case .right: .trailing
            default: .leading
            }
        }
        return MarkdownTable(alignments: alignments, header: header, rows: rows)
    }
}

/// What was parsed, so that a long ticket is not read again each time the screen is drawn.
@MainActor
public final class MarkdownCache {
    public static let shared = MarkdownCache()
    private struct Key: Hashable { var text: String; var keepsLineBreaks: Bool; var allowLinks: Bool }
    private var documents: [Key: MarkdownDocument] = [:]
    private var bytes = 0
    public private(set) var parseCount = 0
    public init() {}

    public func document(_ text: String, keepsLineBreaks: Bool = true, allowLinks: Bool = true) -> MarkdownDocument {
        let key = Key(text: text, keepsLineBreaks: keepsLineBreaks, allowLinks: allowLinks)
        if let known = documents[key] { return known }
        parseCount += 1
        let document = MarkdownDocument.parse(text, keepsLineBreaks: keepsLineBreaks, allowLinks: allowLinks)
        // Forgetting everything now and then is enough: what is on screen is parsed again once.
        if bytes > 2_000_000 { documents = [:]; bytes = 0 }
        documents[key] = document
        bytes += text.utf8.count
        return document
    }
}
