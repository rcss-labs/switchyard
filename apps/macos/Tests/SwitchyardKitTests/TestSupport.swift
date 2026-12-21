import Foundation
import FakeCoreKit
@testable import SwitchyardKit

/// Short socket path (sun_path is limited to about 100 bytes).
func tempSocketPath() -> String { "/tmp/sy-\(UUID().uuidString.prefix(8)).sock" }

@MainActor
func waitUntil(timeout: Duration = .seconds(5), _ condition: @MainActor () -> Bool) async -> Bool {
    let deadline = ContinuousClock.now + timeout
    while ContinuousClock.now < deadline {
        if condition() { return true }
        try? await Task.sleep(for: .milliseconds(20))
    }
    return condition()
}

extension AsyncStream where Element: Sendable {
    /// First element matching the predicate, or nil after the timeout.
    func first(timeout: Duration = .seconds(5), where predicate: @escaping @Sendable (Element) -> Bool) async -> Element? {
        await withTaskGroup(of: Element?.self) { group in
            group.addTask { for await e in self where predicate(e) { return e }; return nil }
            group.addTask { try? await Task.sleep(for: timeout); return nil }
            let r = await group.next() ?? nil
            group.cancelAll()
            return r
        }
    }
}

let fastPolicy = ReconnectPolicy(initialDelay: .milliseconds(50), maxDelay: .milliseconds(200), requestTimeout: .seconds(5))
