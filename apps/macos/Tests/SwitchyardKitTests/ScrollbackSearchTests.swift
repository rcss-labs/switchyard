import Testing
@testable import SwitchyardKit

@Suite struct ScrollbackSearchTests {
    /// A terminal of these rows and this height: the screen can start at any row, the last screen at the latest.
    private func row(_ needle: String, in rows: [String], height: Int = 3) -> Int? {
        ScrollbackSearch.row(of: needle, in: rows.joined(separator: "\n"), height: height) { top, count in
            let first = max(0, min(top, rows.count - height))
            return rows[first..<min(rows.count, first + min(count, height))].joined(separator: "\n")
        }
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

    @Test(arguments: [1, 2, 3]) func aQuestionIsFoundWhereItLastBegins(height: Int) {
        #expect(row("Should I apply it to dev now?", in: screen, height: height) == 5)
    }

    @Test func wrappingIndentationAndMarkdownDoNotHideIt() {
        #expect(row("Both **plans** are `clean`. Should I apply it to dev now?", in: screen) == 4)
    }

    /// The CLI may print the end of a sentence another way (a link with its address, a table).
    @Test func theBeginningIsEnough() {
        #expect(row("Both plans are clean. Should I apply it to [the dev account](https://example.com/x) now?", in: screen) == 4)
    }

    /// No screen can start below the last one, so its rows have no number; they are all at the bottom.
    @Test func whatIsOnTheLastScreenIsAtTheBottom() {
        #expect(row("Should I apply it to dev now?", in: screen, height: 6) == ScrollbackSearch.bottom)
        #expect(row("Should I apply it to dev now?", in: screen, height: 40) == ScrollbackSearch.bottom)
    }

    @Test func whatIsNotThereIsNotFound() {
        #expect(row("Which region do you want?", in: screen) == nil)
        #expect(row("??", in: screen) == nil)
        #expect(row("Both plans", in: [""]) == nil)
    }

    @Test func aLongScrollbackIsReadAScreenAtATime() {
        var rows = (0..<20_000).map { "line \($0)" }
        rows[12_345] = "Is this the row?"
        #expect(row("Is this the row?", in: rows, height: 50) == 12_345)
    }
}
