import AppKit
import CoreSpotlight
import SwitchyardKit
import UniformTypeIdentifiers

/// The app's own Spotlight index of agents and Inbox items. Only the signed app may write it.
struct SpotlightIndex: SearchIndexWriting {
    static let name = "switchyard-agents"

    func put(_ items: [SearchItem]) async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, any Error>) in
            CSSearchableIndex(name: Self.name).indexSearchableItems(items.map(Self.searchable)) { error in
                if let error { continuation.resume(throwing: error) } else { continuation.resume() }
            }
        }
    }

    func delete(ids: [String]) async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, any Error>) in
            CSSearchableIndex(name: Self.name).deleteSearchableItems(withIdentifiers: ids) { error in
                if let error { continuation.resume(throwing: error) } else { continuation.resume() }
            }
        }
    }

    func deleteAll() async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, any Error>) in
            CSSearchableIndex(name: Self.name).deleteAllSearchableItems { error in
                if let error { continuation.resume(throwing: error) } else { continuation.resume() }
            }
        }
    }

    /// `--clear-search-index`, for the uninstaller: no window and no Core. Ends with 0, or with 1 after
    /// an error or 5 seconds without an answer.
    static func clearAndExit() -> Never {
        CSSearchableIndex(name: name).deleteAllSearchableItems { error in
            exit(error == nil ? 0 : 1)
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 5) { exit(1) }
        dispatchMain()
    }

    /// The place that Return in Spotlight asks for; nil for an activity that is not one of an item.
    static func place(of activity: NSUserActivity) -> OpenPlace? {
        guard activity.activityType == CSSearchableItemActionType else { return nil }
        let id = activity.userInfo?[CSSearchableItemActivityIdentifier] as? String
        return id.flatMap { OpenPlace(place: $0) } ?? .show
    }

    private static func searchable(_ item: SearchItem) -> CSSearchableItem {
        let attributes = CSSearchableItemAttributeSet(contentType: UTType.text)
        attributes.title = item.title
        attributes.displayName = item.title
        attributes.contentDescription = item.detail
        attributes.keywords = [item.title]
        let domain = if case .item = item.place { "inbox" } else { "agents" }
        let made = CSSearchableItem(uniqueIdentifier: item.id, domainIdentifier: domain, attributeSet: attributes)
        // By itself macOS drops an item after a month, also one of an app that was not opened since.
        made.expirationDate = .distantFuture
        return made
    }
}
