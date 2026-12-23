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
        guard characters(wanted) >= 4, height > 0 else { return nil }
        let all = plain(everything)
        // The end of a sentence may be printed another way (a link with its address), so its beginning will do.
        let count = characters(wanted)
        let lengths = [count, count * 3 / 5, 24].enumerated().filter { $0.offset == 0 || ($0.element >= 12 && $0.element < count) }
        guard let before = lengths.lazy.compactMap({ last(prefix(wanted, characters: $0.element), in: all) }).first else { return nil }
        func length(_ top: Int, _ rows: Int) -> Int { plain(screen(top, rows)).count }
        if all.count - before <= length(bottom, height) { return bottom }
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

    /// The letters and digits, lower case, as UTF-8. This runs on the main thread over a whole scrollback, where
    /// comparing as `String` takes half a second; so ASCII, which is nearly all of it, is handled byte by byte.
    private static func plain(_ text: String) -> [UInt8] {
        var text = text
        return text.withUTF8 { bytes in
            var kept: [UInt8] = []
            kept.reserveCapacity(bytes.count)
            var i = 0
            while i < bytes.count {
                let byte = bytes[i]
                if byte < 0x80 {
                    switch byte {
                    case UInt8(ascii: "a")...UInt8(ascii: "z"), UInt8(ascii: "0")...UInt8(ascii: "9"): kept.append(byte)
                    case UInt8(ascii: "A")...UInt8(ascii: "Z"): kept.append(byte + 32)
                    default: break
                    }
                    i += 1
                } else {
                    let length = byte >= 0xF0 ? 4 : byte >= 0xE0 ? 3 : 2
                    let scalar = String(decoding: UnsafeBufferPointer(rebasing: bytes[i..<min(i + length, bytes.count)]), as: UTF8.self)
                    if let first = scalar.unicodeScalars.first, CharacterSet.alphanumerics.contains(first) { kept.append(contentsOf: scalar.lowercased().utf8) }
                    i += length
                }
            }
            return kept
        }
    }

    private static func startsCharacter(_ byte: UInt8) -> Bool { byte & 0xC0 != 0x80 }
    private static func characters(_ text: [UInt8]) -> Int { text.count(where: startsCharacter) }

    private static func prefix(_ text: [UInt8], characters count: Int) -> ArraySlice<UInt8> {
        var left = count
        let end = text.firstIndex { byte in
            guard startsCharacter(byte) else { return false }
            defer { left -= 1 }
            return left == 0
        }
        return text[..<(end ?? text.count)]
    }

    /// Where `needle` begins the last time it is in `text`.
    private static func last(_ needle: ArraySlice<UInt8>, in text: [UInt8]) -> Int? {
        guard let first = needle.first, needle.count <= text.count else { return nil }
        return stride(from: text.count - needle.count, through: 0, by: -1).first { text[$0] == first && text[$0..<($0 + needle.count)] == needle }
    }
}
