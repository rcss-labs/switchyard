import Testing
@testable import SwitchyardKit

@MainActor @Suite struct PreviewCacheTests {
    @Test func aBodyIsReadOnceUntilItChanges() {
        var made: [String] = []
        let cache = PreviewCache { made.append($0); return $0.uppercased() }
        #expect(cache.line(for: "a") == "A" && cache.line(for: "a") == "A")
        #expect(cache.line(for: "b") == "B")
        #expect(made == ["a", "b"])
    }
}
