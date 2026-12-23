import Foundation

/// Finds where a question begins in a terminal's scrollback. A CLI wraps and indents what it prints and draws
/// Markdown its own way, so only letters and digits are compared.
public enum ScrollbackSearch {
    /// A row past the end: what is looked for is on the last screen.
    public static let bottom = Int(UInt32.max)

    /// The row where `needle` begins, the last time it shows in `everything`. `screen(top, rows)` reads the first
    /// `rows` rows of the screen that starts at row `top`; near the end it is the last screen instead.
    public static func row(of needle: String, in everything: String, height: Int, screen: (Int, Int) -> String) -> Int? {
        let wanted = plain(needle)
        guard wanted.unicodeScalars.count >= 4, height > 0 else { return nil }
        let all = plain(everything)
        // The end of a sentence may be printed another way (a link with its address), so its beginning will do.
        let lengths = [wanted.count, wanted.count * 3 / 5, 24].enumerated().filter { $0.offset == 0 || ($0.element >= 12 && $0.element < wanted.count) }
        guard let found = lengths.lazy.compactMap({ all.range(of: wanted.prefix($0.element), options: [.backwards, .literal]) }).first else { return nil }
        let before = all[..<found.lowerBound].unicodeScalars.count
        func length(_ top: Int, _ rows: Int) -> Int { plain(screen(top, rows)).unicodeScalars.count }
        if all.unicodeScalars.count - before <= length(bottom, height) { return bottom }
        // Screen by screen from the top, then row by row within the one that has it.
        var top = 0, passed = 0
        while top < rowLimit {
            let page = length(top, height)
            if passed + page > before { return top + ((0..<height).first { passed + length(top, $0 + 1) > before } ?? 0) }
            passed += page
            top += height
        }
        return nil
    }

    /// More rows than a scrollback holds.
    static let rowLimit = 1 << 22

    private static func plain(_ text: String) -> String {
        String(String.UnicodeScalarView(text.unicodeScalars.filter { CharacterSet.alphanumerics.contains($0) })).lowercased()
    }
}
