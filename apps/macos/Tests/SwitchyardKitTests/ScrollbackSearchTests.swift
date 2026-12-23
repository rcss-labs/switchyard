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

/// Not one of the critical suites: a time depends on the Mac.
@Suite struct ScrollbackSpeedTests {
    /// It runs on the main thread, so a full scrollback must not hold it up.
    /// This takes 0.7 s in a debug build; comparing the text as `String` took 1.7 s.
    @Test func aFullScrollbackIsSearchedQuickly() {
        var rows = (0..<200_000).map { "⏺ │ output number \($0), with some more words on it" }
        rows[199_900] = "Is this the row?"
        let everything = rows.joined(separator: "\n")
        let time = ContinuousClock().measure {
            let found = ScrollbackSearch.row(of: "Is this the row?", in: everything, height: 50) { top, count in
                let first = max(0, min(top, rows.count - 50))
                return rows[first..<min(rows.count, first + min(count, 50))].joined(separator: "\n")
            }
            #expect(found == 199_900)
        }
        #expect(time < .seconds(1.2), "\(time)")
    }
}
