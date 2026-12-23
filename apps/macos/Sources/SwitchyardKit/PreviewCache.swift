import Foundation

/// The list row's line of words for a body, made once: a row is drawn again at every change of an agent.
@MainActor public final class PreviewCache {
    public static let shared = PreviewCache()
    private let make: (String) -> String
    private var lines: [String: String] = [:]

    public init(make: @escaping (String) -> String = MarkdownDocument.preview) { self.make = make }

    public func line(for body: String) -> String {
        if let line = lines[body] { return line }
        // Bodies that left the list are not kept for ever.
        if lines.count >= 1000 { lines = [:] }
        let line = make(body)
        lines[body] = line
        return line
    }
}
