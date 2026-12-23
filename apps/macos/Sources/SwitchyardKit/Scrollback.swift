import Foundation

/// Finds where a question begins in a terminal's scrollback. A CLI wraps and indents what it prints and draws
/// Markdown its own way, so only letters and digits are compared.
public enum ScrollbackSearch {
    /// The row where `needle` begins, the last time it shows. `upTo(row)` reads rows 0 through `row` as plain
    /// text; a row past the end reads everything.
    public static func row(of needle: String, upTo: (Int) -> String) -> Int? {
        let wanted = plain(needle)
        guard wanted.unicodeScalars.count >= 4 else { return nil }
        let all = plain(upTo(rowLimit))
        // The end of a sentence may be printed another way (a link with its address), so its beginning will do.
        let lengths = [wanted.count, wanted.count * 3 / 5, 24].enumerated().filter { $0.offset == 0 || ($0.element >= 12 && $0.element < wanted.count) }
        guard let found = lengths.lazy.compactMap({ all.range(of: wanted.prefix($0.element), options: [.backwards, .literal]) }).first else { return nil }
        let before = all[..<found.lowerBound].unicodeScalars.count
        // The first row with which the reading gets past that place.
        var low = 0, high = rowLimit
        while low < high {
            let middle = (low + high) / 2
            if plain(upTo(middle)).unicodeScalars.count > before { high = middle } else { low = middle + 1 }
        }
        return low
    }

    /// More rows than a scrollback holds.
    static let rowLimit = 1 << 22

    private static func plain(_ text: String) -> String {
        String(String.UnicodeScalarView(text.unicodeScalars.filter { CharacterSet.alphanumerics.contains($0) })).lowercased()
    }
}
