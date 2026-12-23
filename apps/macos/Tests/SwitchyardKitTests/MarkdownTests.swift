import Foundation
import Testing
@testable import SwitchyardKit

private func plain(_ text: AttributedString) -> String { String(text.characters) }

/// The blocks as words, so that a test reads like the text it checks.
private func outline(_ blocks: [MarkdownBlock]) -> [String] {
    blocks.flatMap { block -> [String] in
        switch block.kind {
        case .paragraph(let t): return ["p \(plain(t))"]
        case .heading(let level, let t): return ["h\(level) \(plain(t))"]
        case .code(let language, let text): return ["code \(language ?? "-") \(text)"]
        case .quote(let callout, let inner): return ["quote \(callout?.rawValue ?? "-")"] + outline(inner).map { "  " + $0 }
        case .list(let items):
            return items.flatMap { item -> [String] in
                let marker: String
                switch item.marker {
                case .bullet: marker = "-"
                case .number(let n): marker = "\(n)."
                case .task(let done): marker = done ? "[x]" : "[ ]"
                }
                return [marker] + outline(item.blocks).map { "  " + $0 }
            }
        case .table(let t):
            return ["table " + t.header.map(plain).joined(separator: "|")] + t.rows.map { "  " + $0.map(plain).joined(separator: "|") }
        case .rule: return ["rule"]
        }
    }
}

private func parsed(_ text: String, keepsLineBreaks: Bool = true, allowLinks: Bool = true) -> [String] {
    outline(MarkdownDocument.parse(text, keepsLineBreaks: keepsLineBreaks, allowLinks: allowLinks).blocks)
}

private func links(_ text: String, allowLinks: Bool = true) -> [String] {
    guard case .paragraph(let t)? = MarkdownDocument.parse(text, allowLinks: allowLinks).blocks.first?.kind else { return ["no paragraph"] }
    return t.runs.compactMap { run in run.link.map { "\(String(t[run.range].characters)) -> \($0.absoluteString)" } }
}

@Suite struct MarkdownTests {
    @Test func listsNestAndKeepTheirNumbersAndTicks() {
        let text = "- [ ] open\n- [x] done\n  - nested\n    1. deep\n\n5. five\n6. six"
        #expect(parsed(text) == ["[ ]", "  p open", "[x]", "  p done", "  -", "    p nested", "    1.", "      p deep",
                                 "5.", "  p five", "6.", "  p six"])
    }

    @Test func aTableKeepsItsColumnsWhenCellsAreEmpty() throws {
        let text = "| Env | Count | Owner |\n|:--|:-:|--:|\n| dev |   | dana |\n|||\n| prod | 3 | |"
        #expect(parsed(text) == ["table Env|Count|Owner", "  dev||dana", "  ||", "  prod|3|"])
        guard case .table(let table)? = MarkdownDocument.parse(text).blocks.first?.kind else { Issue.record("no table"); return }
        #expect(table.alignments == [.leading, .center, .trailing])
    }

    @Test func headingsCodeRulesAndQuotes() {
        let text = "###### Six\n\n```swift\nlet a = 1\n\n# not a heading\n```\n\n---\n\n> said\n> > deeper"
        #expect(parsed(text) == ["h6 Six", "code swift let a = 1\n\n# not a heading", "rule", "quote -", "  p said", "  quote -", "    p deeper"])
    }

    /// Jira's panels arrive as a quote with a bold word first.
    @Test(arguments: [("> **Warning**\n> Do not touch prod.", "warning"), ("> **Info:** Do not touch prod.", "info")])
    func aPanelIsAQuoteWithItsKind(text: String, kind: String) {
        #expect(parsed(text) == ["quote \(kind)", "  p Do not touch prod."])
    }

    @Test func lineBreaksStayInTicketTextAndNotInFiles() {
        #expect(parsed("one\ntwo\n\nthree") == ["p one\ntwo", "p three"])
        #expect(parsed("wrapped\nby hand  \nbroken", keepsLineBreaks: false) == ["p wrapped by hand\nbroken"])
        #expect(parsed("a<br>b <!-- hidden --> c") == ["p a\nb  c"])
    }

    @Test func aPictureIsALinkWithItsName() {
        #expect(parsed("![diagram](https://img.example/a.png) and ![](https://img.example/b.png)") == ["p diagram and picture"])
        #expect(links("![diagram](https://img.example/a.png)") == ["diagram -> https://img.example/a.png"])
    }

    @Test func onlyCheckedLinksStay() {
        let text = "[a](https://ok.example) [b](file:///etc/passwd) [c](javascript:alert(1)) https://bare.example"
        #expect(links(text) == ["a -> https://ok.example", "https://bare.example -> https://bare.example"])
        #expect(links(text, allowLinks: false) == [])
    }

    @Test func frontMatterOfAFileIsNotAHeading() {
        #expect(parsed("---\nname: review\ndescription: checks\n---\n\n# Review") == ["code yaml name: review\ndescription: checks", "h1 Review"])
        #expect(parsed("---\n\nText") == ["rule", "p Text"])
    }

    @Test func textThatLooksLikeHtmlStays() {
        #expect(parsed("Use Vec<String> here") == ["p Use Vec<String> here"])
        #expect(parsed("<system>\nkeep this\n</system>") == ["p <system>\nkeep this\n</system>"])
    }

    @Test func eachParagraphHasItsOwnDirection() {
        let blocks = MarkdownDocument.parse("שלום, זה דחוף\n\nThis one is English\n\n- 1. בדיקה\n\n123 abc שלום").blocks
        #expect(blocks.map(\.rightToLeft) == [true, false, true, false])
        guard case .list(let items) = blocks[2].kind else { Issue.record("no list"); return }
        #expect(items.map(\.rightToLeft) == [true])
    }

    @Test func thePreviewIsWordsWithoutSigns() {
        #expect(MarkdownDocument.preview("## What is asked\n\n**Rotate** the `dev` [certificate](https://a.example) today.") == "Rotate the dev certificate today.")
        #expect(MarkdownDocument.preview("- [ ] first\n- second") == "first")
        #expect(MarkdownDocument.preview("") == "")
    }

    @Test func aLongTicketIsParsedQuicklyAndOnce() async {
        var text = ""
        while text.utf8.count < 100_000 {
            text += "## Heading\n\nSome **bold** text with `code` and a [link](https://a.example) that goes on.\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n"
        }
        await MainActor.run {
            let cache = MarkdownCache()
            let began = Date()
            let first = cache.document(text)
            #expect(Date().timeIntervalSince(began) < 2)
            #expect(first.blocks.count > 1000)
            #expect(cache.document(text) == first)
            #expect(cache.parseCount == 1)
            #expect(cache.document(text, keepsLineBreaks: false).blocks.count == first.blocks.count)
            #expect(cache.parseCount == 2)
        }
    }
}

/// How many quotes and lists are inside each other at most.
private func depth(_ blocks: [MarkdownBlock]) -> Int {
    blocks.map { block in
        switch block.kind {
        case .quote(_, let inner): 1 + depth(inner)
        case .list(let items): 1 + (items.map { depth($0.blocks) }.max() ?? 0)
        default: 0
        }
    }.max() ?? 0
}

private func shownWords(_ blocks: [MarkdownBlock]) -> String { outline(blocks).joined(separator: "\n") }

private let deeplyNested: [String] = {
    let indented: [String] = (0..<400).map { (level: Int) -> String in String(repeating: "  ", count: level) + "- x" }
    let quoted: [String] = (1...400).map { (level: Int) -> String in String(repeating: ">", count: level) + " x" }
    var texts: [String] = [String(repeating: ">", count: 60_000) + "x"]
    texts.append(String(repeating: "- ", count: 60_000) + "x")
    texts.append(String(repeating: "1. ", count: 60_000) + "x")
    texts.append(String(repeating: "> - 1. ", count: 20_000) + "x")
    texts.append(indented.joined(separator: "\n"))
    texts.append(quoted.joined(separator: "\n\n"))
    return texts
}()

/// Text from GitHub, Jira and Slack can be made to hurt.
@Suite struct HostileMarkdownTests {
    /// 30,000 `>` on one line are 30 KB and killed the app: the Inbox opens its first item by itself.
    @Test(arguments: deeplyNested)
    func veryDeepNestingIsCutAndKeepsItsWords(text: String) async {
        // Off the main thread the stack is small, and that is where a long text is read.
        let document = await Task.detached { MarkdownDocument.parse(text) }.value
        #expect(depth(document.blocks) <= MarkdownDocument.maxNesting)
        #expect(shownWords(document.blocks).contains("x"))
        #expect(document == document)
        #expect(MarkdownDocument.preview(text).count < 2_000)
    }

    @Test func ordinaryNestingIsAsBefore() {
        let text = (0..<8).map { String(repeating: "  ", count: $0) + "- level \($0)" }.joined(separator: "\n")
        #expect(depth(MarkdownDocument.parse(text).blocks) == 8)
    }

    /// The regular expression that dropped comments needed half a minute for this.
    @Test func manyUnclosedCommentsAreReadQuickly() {
        let text = String(repeating: "<!--", count: 35_000)
        let began = Date()
        _ = MarkdownDocument.parse(text)
        #expect(Date().timeIntervalSince(began) < 5, "it took \(Date().timeIntervalSince(began)) s")
    }

    @Test func onlyClosedCommentsAreDropped() {
        #expect(parsed("a <!-- one --> b <!--> c <!-- two") == ["p a  b <!--> c <!-- two"])
        #expect(parsed("<!-- a\nb --> <!-- c -->d") == ["p  d"] || parsed("<!-- a\nb --> <!-- c -->d") == ["p d"])
    }

}
