import AppKit
import Testing
@testable import Switchyard

@MainActor @Suite struct IconBadgeTests {
    @Test func theIconSaysHowManyAgentsWaitAndNothingWhenNoneDoes() {
        _ = NSApplication.shared
        defer { NSApp.dockTile.badgeLabel = nil }
        IconBadge.show(waiting: 3)
        #expect(NSApp.dockTile.badgeLabel == "3")
        IconBadge.show(waiting: 0)
        #expect(NSApp.dockTile.badgeLabel == nil)
    }
}
