import Testing
@testable import SwitchyardKit

@Suite struct ScrollbackSearchTests {
    /// A terminal of these rows: reading past the end reads all of it.
    private func row(_ needle: String, in rows: [String]) -> Int? {
        ScrollbackSearch.row(of: needle) { rows.prefix(min($0, rows.count - 1) + 1).joined(separator: "\n") }
    }

    private let screen = [
        "> fix the alarm",
        "⏺ I changed the module. Should I apply it to dev now?",
        "  (that was the first time)",
        "",
        "⏺ Both plans are clean.",
        "  Should I apply it to",
        "  dev now?",
        "",
        "> ",
    ]

    @Test func aQuestionIsFoundWhereItLastBegins() {
        #expect(row("Should I apply it to dev now?", in: screen) == 5)
    }

    @Test func wrappingIndentationAndMarkdownDoNotHideIt() {
        #expect(row("Both **plans** are `clean`. Should I apply it to dev now?", in: screen) == 4)
    }

    /// The CLI may print the end of a sentence another way (a link with its address, a table).
    @Test func theBeginningIsEnough() {
        #expect(row("Both plans are clean. Should I apply it to [the dev account](https://example.com/x) now?", in: screen) == 4)
    }

    @Test func whatIsNotThereIsNotFound() {
        #expect(row("Which region do you want?", in: screen) == nil)
        #expect(row("??", in: screen) == nil)
        #expect(row("Both plans", in: [""]) == nil)
    }

    @Test func aLongScrollbackIsReadOnlyAFewTimes() {
        var rows = (0..<20_000).map { "line \($0)" }
        rows[12_345] = "Is this the row?"
        var reads = 0
        let found = ScrollbackSearch.row(of: "Is this the row?") { reads += 1; return rows.prefix(min($0, rows.count - 1) + 1).joined(separator: "\n") }
        #expect(found == 12_345 && reads <= 32)
    }
}
